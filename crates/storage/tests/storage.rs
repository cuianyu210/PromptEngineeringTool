use forge_core::{Protocol, Provider, Settings};
use forge_storage::Store;
use rusqlite::{params, Connection};
use std::path::PathBuf;
use tempfile::TempDir;

fn database() -> (TempDir, PathBuf, Store) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("nested").join("store.sqlite3");
    let store = Store::open(&path).unwrap();
    (directory, path, store)
}

fn provider(id: &str, protocol: Protocol) -> Provider {
    Provider {
        id: id.into(),
        name: format!("站点 {id}"),
        protocol,
        base_url: "https://example.invalid/v1".into(),
        model: "model-a".into(),
        models: vec!["model-a".into(), "模型二".into()],
        path: "/custom/chat".into(),
        auth: "x-api-key".into(),
        stream: false,
        timeout_secs: 123,
        max_tokens: 4096,
        has_key: true,
    }
}

fn count(path: &std::path::Path, table: &str) -> i64 {
    assert!(matches!(table, "history" | "entry_versions"));
    Connection::open(path)
        .unwrap()
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
}

fn assert_send<T: Send>() {}

#[test]
fn store_is_send_and_works_under_a_host_mutex() {
    assert_send::<Store>();
    let (_directory, path, store) = database();
    let shared = std::sync::Arc::new(std::sync::Mutex::new(store));
    let threads: Vec<_> = (0..4)
        .map(|index| {
            let shared = shared.clone();
            std::thread::spawn(move || {
                for revision in 0..5 {
                    shared
                        .lock()
                        .unwrap()
                        .save_entry(None, &format!("{index}-{revision}"), "result")
                        .unwrap();
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    assert_eq!(count(&path, "history"), 20);
}

#[test]
fn independent_connections_serialize_writes_without_lost_entries() {
    let (_directory, path, store) = database();
    drop(store);
    let threads: Vec<_> = (0..4)
        .map(|index| {
            let path = path.clone();
            std::thread::spawn(move || {
                let store = Store::open(&path).unwrap();
                for revision in 0..8 {
                    store
                        .save_entry(None, &format!("{index}-{revision}"), "result")
                        .unwrap();
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    let reopened = Store::open(&path).unwrap();
    assert_eq!(reopened.list_history("").unwrap().len(), 32);
    let conn = Connection::open(&path).unwrap();
    let distinct: i64 = conn
        .query_row("SELECT COUNT(DISTINCT revision) FROM history", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(distinct, 32);
}

#[test]
fn opening_current_schema_does_not_take_an_unnecessary_writer_lock() {
    let (_directory, path, _store) = database();
    let writer = Connection::open(&path).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    let opened = Store::open(&path);
    writer.execute_batch("ROLLBACK").unwrap();
    let opened = opened.expect("opening a current schema only needs a read snapshot");
    assert_eq!(opened.get_settings().unwrap(), Settings::default());
    opened
        .save_entry(None, "after writer", "after writer")
        .unwrap();
}

#[test]
fn fresh_database_defaults_and_schema_survive_reopening() {
    let (_directory, path, store) = database();
    assert_eq!(store.get_settings().unwrap(), Settings::default());
    assert!(store.list_providers().unwrap().is_empty());
    assert!(store.list_history("").unwrap().is_empty());
    drop(store);
    for _ in 0..3 {
        let reopened = Store::open(&path).unwrap();
        assert_eq!(reopened.get_settings().unwrap(), Settings::default());
    }
    let conn = Connection::open(&path).unwrap();
    let version: i64 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 2);
    let integrity: String = conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");
}

#[test]
fn providers_roundtrip_all_protocols_and_opaque_blobs_across_restart() {
    let (_directory, path, store) = database();
    let blob: Vec<u8> = (0..=255).collect();
    let protocols = [
        Protocol::Chat,
        Protocol::Responses,
        Protocol::Claude,
        Protocol::Gemini,
    ];
    let providers: Vec<_> = protocols
        .into_iter()
        .enumerate()
        .map(|(index, protocol)| provider(&format!("p{index}"), protocol))
        .collect();
    for item in &providers {
        store.save_provider(item, &blob).unwrap();
    }
    assert_eq!(store.list_providers().unwrap(), providers);
    let visible = serde_json::to_string(&store.list_providers().unwrap()).unwrap();
    assert!(!visible.contains("ciphertext"));
    assert!(!visible.contains("headers"));
    drop(store);
    let store = Store::open(&path).unwrap();
    for item in providers {
        assert_eq!(store.get_provider(&item.id).unwrap(), (item, blob.clone()));
    }
    let conn = Connection::open(&path).unwrap();
    let kind: String = conn
        .query_row(
            "SELECT typeof(ciphertext) FROM providers LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(kind, "blob");
}

#[test]
fn provider_upsert_replaces_blob_and_does_not_mix_sites() {
    let (_directory, path, store) = database();
    let mut first = provider("a", Protocol::Chat);
    let second = provider("b", Protocol::Claude);
    store.save_provider(&first, b"first").unwrap();
    store.save_provider(&second, b"second").unwrap();
    first.name = "改名".into();
    store.save_provider(&first, &[0, 255, 0, 128]).unwrap();
    assert_eq!(
        store.get_provider("a").unwrap(),
        (first.clone(), vec![0, 255, 0, 128])
    );
    assert_eq!(
        store.get_provider("b").unwrap(),
        (second, b"second".to_vec())
    );
    first.has_key = false;
    store.save_provider(&first, &[]).unwrap();
    assert_eq!(store.get_provider("a").unwrap(), (first, vec![]));
    store.delete_provider("a").unwrap();
    store.delete_provider("a").unwrap();
    assert!(store.get_provider("a").is_err());
    drop(store);
    let reopened = Store::open(&path).unwrap();
    assert_eq!(reopened.list_providers().unwrap().len(), 1);
    assert_eq!(reopened.list_providers().unwrap()[0].id, "b");
}

#[test]
fn invalid_provider_and_bound_sql_are_safe() {
    let (_directory, _path, store) = database();
    assert!(store
        .save_provider(&Provider::default(), b"sensitive")
        .is_err());
    let mut item = provider("   ", Protocol::Chat);
    assert!(store.save_provider(&item, &[]).is_err());
    item.id = "'; DROP TABLE providers; --".into();
    store.save_provider(&item, b"opaque").unwrap();
    assert_eq!(store.get_provider(&item.id).unwrap().0, item);
    assert_eq!(store.list_providers().unwrap().len(), 1);
    assert!(store.get_provider("not-present").is_err());
}

#[test]
fn settings_roundtrip_and_invalid_themes_leave_prior_settings_unchanged() {
    let (_directory, path, store) = database();
    for theme in ["system", "light", "dark"] {
        let settings = Settings {
            theme: theme.into(),
            history: false,
            active_id: "站点".into(),
            model: "model-b".into(),
        };
        store.save_settings(&settings).unwrap();
        assert_eq!(store.get_settings().unwrap(), settings);
    }
    let previous = store.get_settings().unwrap();
    let mut invalid = previous.clone();
    invalid.theme = "SECRET-invalid-theme".into();
    let error = store.save_settings(&invalid).unwrap_err();
    assert!(!error.contains("SECRET"));
    assert_eq!(store.get_settings().unwrap(), previous);
    drop(store);
    let reopened = Store::open(&path).unwrap();
    assert_eq!(reopened.get_settings().unwrap(), previous);
}

#[test]
fn history_insert_update_and_restart_keep_input_favorite_and_versions() {
    let (_directory, path, store) = database();
    let entry = store.save_entry(None, "输入\n第一行", "第一版").unwrap();
    assert!(entry.id > 0);
    assert!(entry.updated_at > 0);
    assert_eq!(entry.versions, vec!["第一版"]);
    assert!(!entry.favorite);
    store.toggle_favorite(entry.id).unwrap();
    let updated = store
        .save_entry(Some(entry.id), "新输入", "第二版")
        .unwrap();
    assert_eq!(updated.id, entry.id);
    assert!(updated.favorite);
    assert!(updated.updated_at >= entry.updated_at);
    assert_eq!(updated.versions, vec!["第一版", "第二版"]);
    assert_eq!(updated.input, "新输入");
    drop(store);
    let reopened = Store::open(&path).unwrap();
    assert_eq!(reopened.list_history("").unwrap(), vec![updated]);
}

#[test]
fn repeated_and_empty_outputs_are_real_versions() {
    let (_directory, _path, store) = database();
    let entry = store.save_entry(None, "", "").unwrap();
    let entry = store.save_entry(Some(entry.id), "", "").unwrap();
    assert_eq!(entry.versions, vec!["", ""]);
    let entry = store.restore_version(entry.id, 1).unwrap();
    assert_eq!(entry.versions, vec!["", "", ""]);
}

#[test]
fn history_keeps_latest_100_nonfavorites_and_every_favorite() {
    let (_directory, path, store) = database();
    let favorites: Vec<_> = (0..105)
        .map(|index| {
            let entry = store
                .save_entry(None, &format!("fav-{index}"), "favorite")
                .unwrap();
            assert!(store.toggle_favorite(entry.id).unwrap());
            entry.id
        })
        .collect();
    let mut plain_ids = Vec::new();
    for index in 0..125 {
        plain_ids.push(
            store
                .save_entry(None, &format!("plain-{index}"), "normal")
                .unwrap()
                .id,
        );
    }
    let entries = store.list_history("").unwrap();
    assert_eq!(entries.len(), 205);
    let retained: Vec<_> = entries
        .iter()
        .filter(|entry| !entry.favorite)
        .map(|entry| entry.id)
        .collect();
    assert_eq!(
        retained,
        plain_ids[25..].iter().rev().copied().collect::<Vec<_>>()
    );
    assert!(favorites.iter().all(|id| entries
        .iter()
        .any(|entry| entry.id == *id && entry.favorite)));
    assert_eq!(count(&path, "entry_versions"), 205);
    drop(store);
    assert_eq!(
        Store::open(&path).unwrap().list_history("").unwrap(),
        entries
    );
}

#[test]
fn updating_an_old_entry_promotes_it_before_retention() {
    let (_directory, _path, store) = database();
    let oldest = store.save_entry(None, "old", "first").unwrap();
    let mut next_id = 0;
    for index in 0..99 {
        let item = store.save_entry(None, &index.to_string(), "new").unwrap();
        if index == 0 {
            next_id = item.id;
        }
    }
    store
        .save_entry(Some(oldest.id), "promoted", "second")
        .unwrap();
    let newest = store.save_entry(None, "newest", "third").unwrap();
    let entries = store.list_history("").unwrap();
    assert_eq!(entries.len(), 100);
    assert_eq!(entries[0].id, newest.id);
    assert_eq!(entries[1].id, oldest.id);
    assert!(!entries.iter().any(|entry| entry.id == next_id));
}

#[test]
fn unfavoriting_old_entry_immediately_enforces_retention_without_touching_recency() {
    let (_directory, path, store) = database();
    let oldest = store.save_entry(None, "old", "keep").unwrap();
    assert!(store.toggle_favorite(oldest.id).unwrap());
    for index in 0..100 {
        store.save_entry(None, &index.to_string(), "plain").unwrap();
    }
    let entries = store.list_history("").unwrap();
    assert_eq!(entries.last().unwrap().id, oldest.id);
    assert_eq!(entries.last().unwrap().updated_at, oldest.updated_at);
    assert!(!store.toggle_favorite(oldest.id).unwrap());
    assert_eq!(store.list_history("").unwrap().len(), 100);
    assert_eq!(count(&path, "entry_versions"), 100);
    assert!(store.toggle_favorite(oldest.id).is_err());
}

#[test]
fn at_most_ten_versions_are_retained_oldest_to_newest() {
    let (_directory, path, store) = database();
    let mut entry = store.save_entry(None, "input", "v0").unwrap();
    for index in 1..15 {
        entry = store
            .save_entry(Some(entry.id), "input", &format!("v{index}"))
            .unwrap();
    }
    let expected: Vec<_> = (5..15).map(|index| format!("v{index}")).collect();
    assert_eq!(entry.versions, expected);
    assert_eq!(entry.versions.last(), Some(&entry.output));
    assert_eq!(count(&path, "entry_versions"), 10);
    drop(store);
    assert_eq!(
        Store::open(&path).unwrap().list_history("").unwrap(),
        vec![entry]
    );
}

#[test]
fn restore_appends_a_version_preserves_input_and_favorite_and_survives_restart() {
    let (_directory, path, store) = database();
    let first = store.save_entry(None, "input", "original").unwrap();
    store
        .save_entry(Some(first.id), "updated input", "revised")
        .unwrap();
    store.toggle_favorite(first.id).unwrap();
    store.save_entry(None, "other", "other").unwrap();
    let restored = store.restore_version(first.id, 0).unwrap();
    assert_eq!(restored.output, "original");
    assert_eq!(restored.versions, vec!["original", "revised", "original"]);
    assert_eq!(restored.input, "updated input");
    assert!(restored.favorite);
    assert_eq!(store.list_history("").unwrap()[0], restored);
    drop(store);
    assert_eq!(
        Store::open(&path).unwrap().list_history("").unwrap()[0],
        restored
    );
}

#[test]
fn restore_selects_before_trimming_a_full_version_list() {
    let (_directory, _path, store) = database();
    let entry = store.save_entry(None, "input", "v0").unwrap();
    for index in 1..10 {
        store
            .save_entry(Some(entry.id), "input", &format!("v{index}"))
            .unwrap();
    }
    let restored = store.restore_version(entry.id, 0).unwrap();
    let mut expected: Vec<_> = (1..10).map(|index| format!("v{index}")).collect();
    expected.push("v0".into());
    assert_eq!(restored.versions, expected);
    assert_eq!(restored.output, "v0");
}

#[test]
fn invalid_ids_and_version_indices_do_not_modify_any_state() {
    let (_directory, path, store) = database();
    let entry = store.save_entry(None, "input", "output").unwrap();
    assert!(store.save_entry(Some(i64::MAX), "wrong", "wrong").is_err());
    assert!(store.restore_version(i64::MAX, 0).is_err());
    assert!(store.restore_version(entry.id, 1).is_err());
    assert!(store.restore_version(entry.id, usize::MAX).is_err());
    assert!(store.toggle_favorite(-1).is_err());
    assert_eq!(store.list_history("").unwrap(), vec![entry]);
    assert_eq!(count(&path, "entry_versions"), 1);
}

#[test]
fn search_matches_input_output_retained_versions_and_unicode_case_without_wildcards() {
    let (_directory, _path, store) = database();
    let a = store
        .save_entry(None, "Rust 中文 ÉCLAIR", "needle old")
        .unwrap();
    store
        .save_entry(Some(a.id), "Rust 中文 ÉCLAIR", "changed")
        .unwrap();
    let b = store.save_entry(None, "100%", "under_score").unwrap();
    let c = store.save_entry(None, "third", "current NEEDLE").unwrap();
    assert_eq!(
        store
            .list_history("nEeDlE")
            .unwrap()
            .iter()
            .map(|entry| entry.id)
            .collect::<Vec<_>>(),
        vec![c.id, a.id]
    );
    assert_eq!(store.list_history("中文").unwrap()[0].id, a.id);
    assert_eq!(store.list_history("éclair").unwrap()[0].id, a.id);
    assert_eq!(store.list_history("%").unwrap()[0].id, b.id);
    assert_eq!(store.list_history("%").unwrap().len(), 1);
    assert_eq!(store.list_history("_").unwrap().len(), 1);
    assert!(store.list_history("' OR 1=1 --").unwrap().is_empty());
    assert!(store.list_history("missing").unwrap().is_empty());
}

#[test]
fn clear_preserves_favorites_versions_providers_and_settings_across_restart() {
    let (_directory, path, store) = database();
    let item = provider("a", Protocol::Chat);
    store.save_provider(&item, b"encrypted").unwrap();
    let settings = Settings {
        theme: "dark".into(),
        ..Settings::default()
    };
    store.save_settings(&settings).unwrap();
    let saved = store.save_entry(None, "keep", "v1").unwrap();
    store.toggle_favorite(saved.id).unwrap();
    let saved = store.save_entry(Some(saved.id), "keep", "v2").unwrap();
    store.save_entry(None, "remove", "v0").unwrap();
    store.clear_history().unwrap();
    store.clear_history().unwrap();
    assert_eq!(store.list_history("").unwrap(), vec![saved.clone()]);
    assert_eq!(count(&path, "entry_versions"), 2);
    drop(store);
    let reopened = Store::open(&path).unwrap();
    assert_eq!(reopened.list_history("").unwrap(), vec![saved]);
    assert_eq!(reopened.get_settings().unwrap(), settings);
    assert_eq!(
        reopened.get_provider("a").unwrap(),
        (item, b"encrypted".to_vec())
    );
}

#[test]
fn explicit_delete_removes_favorite_and_versions_and_ids_are_never_reused() {
    let (_directory, path, store) = database();
    let first = store.save_entry(None, "input", "v1").unwrap();
    store.toggle_favorite(first.id).unwrap();
    store.save_entry(Some(first.id), "input", "v2").unwrap();
    store.delete_history(first.id).unwrap();
    store.delete_history(first.id).unwrap();
    assert_eq!(count(&path, "entry_versions"), 0);
    assert!(store.list_history("").unwrap().is_empty());
    drop(store);
    let reopened = Store::open(&path).unwrap();
    let next = reopened.save_entry(None, "next", "next").unwrap();
    assert!(next.id > first.id);
    reopened.clear_history().unwrap();
    assert_eq!(count(&path, "entry_versions"), 0);
    assert!(reopened.save_entry(None, "last", "last").unwrap().id > next.id);
}

#[test]
fn failed_save_rolls_back_content_versions_and_retention_and_redacts_sqlite_errors() {
    let (_directory, path, store) = database();
    let first = store.save_entry(None, "input", "original").unwrap();
    for index in 0..99 {
        store
            .save_entry(None, &index.to_string(), "normal")
            .unwrap();
    }
    let before = store.list_history("").unwrap();
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER fail_versions BEFORE INSERT ON entry_versions
        BEGIN SELECT RAISE(ABORT, 'CIPHER_DO_NOT_LOG'); END;",
    )
    .unwrap();
    let error = store
        .save_entry(Some(first.id), "changed", "secret")
        .unwrap_err();
    assert_eq!(error, "数据库操作失败");
    let error = store.save_entry(None, "new", "secret").unwrap_err();
    assert!(!error.contains("CIPHER_DO_NOT_LOG"));
    assert_eq!(store.list_history("").unwrap(), before);
    assert_eq!(count(&path, "entry_versions"), 100);
    conn.execute_batch("DROP TRIGGER fail_versions").unwrap();
    assert!(store.save_entry(None, "recovered", "normal").is_ok());
}

#[test]
fn failed_restore_rolls_back_current_output_and_version_append() {
    let (_directory, path, store) = database();
    let first = store.save_entry(None, "input", "v1").unwrap();
    let before = store.save_entry(Some(first.id), "input", "v2").unwrap();
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER fail_restore BEFORE INSERT ON entry_versions
        BEGIN SELECT RAISE(ABORT, 'hidden'); END;",
    )
    .unwrap();
    assert!(store.restore_version(first.id, 0).is_err());
    assert_eq!(store.list_history("").unwrap(), vec![before]);
    conn.execute_batch("DROP TRIGGER fail_restore").unwrap();
    assert_eq!(store.restore_version(first.id, 0).unwrap().output, "v1");
}

#[test]
fn failed_retention_rolls_back_insert_and_unfavorite() {
    let (_directory, path, store) = database();
    let favorite = store.save_entry(None, "favorite", "favorite").unwrap();
    store.toggle_favorite(favorite.id).unwrap();
    for index in 0..100 {
        store
            .save_entry(None, &index.to_string(), "normal")
            .unwrap();
    }
    let before = store.list_history("").unwrap();
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER fail_retention BEFORE DELETE ON history
        BEGIN SELECT RAISE(ABORT, 'hidden'); END;",
    )
    .unwrap();
    assert!(store.save_entry(None, "new", "new").is_err());
    assert!(store.toggle_favorite(favorite.id).is_err());
    assert_eq!(store.list_history("").unwrap(), before);
    assert_eq!(count(&path, "entry_versions"), 101);
}

#[test]
fn failed_clear_is_atomic_including_cascaded_versions() {
    let (_directory, path, store) = database();
    store.save_entry(None, "a", "a").unwrap();
    let last = store.save_entry(None, "b", "b").unwrap();
    let before = store.list_history("").unwrap();
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(&format!(
        "CREATE TRIGGER fail_clear BEFORE DELETE ON history
        WHEN OLD.id = {} BEGIN SELECT RAISE(ABORT, 'hidden'); END;",
        last.id
    ))
    .unwrap();
    assert!(store.clear_history().is_err());
    assert_eq!(store.list_history("").unwrap(), before);
    assert_eq!(count(&path, "entry_versions"), 2);
}

#[test]
fn provider_upsert_is_atomic_and_errors_do_not_echo_ciphertext_or_trigger_details() {
    let (_directory, path, store) = database();
    let original = provider("a", Protocol::Chat);
    store.save_provider(&original, b"old opaque").unwrap();
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER fail_profile BEFORE UPDATE ON providers
        BEGIN SELECT RAISE(ABORT, 'CIPHER_DO_NOT_LOG'); END;",
    )
    .unwrap();
    let changed = provider("a", Protocol::Claude);
    let error = store
        .save_provider(&changed, b"CIPHER_DO_NOT_LOG")
        .unwrap_err();
    assert_eq!(error, "数据库操作失败");
    assert_eq!(
        store.get_provider("a").unwrap(),
        (original, b"old opaque".to_vec())
    );
}

#[test]
fn corrupt_metadata_and_settings_return_redacted_errors() {
    let (_directory, path, store) = database();
    store
        .save_provider(&provider("a", Protocol::Chat), b"opaque")
        .unwrap();
    let conn = Connection::open(&path).unwrap();
    conn.execute(
        "UPDATE providers SET config = ?1",
        [r#"{"protocol":"SECRET_SENTINEL"}"#],
    )
    .unwrap();
    assert_eq!(store.list_providers().unwrap_err(), "站点配置数据无效");
    assert_eq!(store.get_provider("a").unwrap_err(), "站点配置数据无效");
    conn.execute(
        "INSERT INTO settings(id, config) VALUES (1, ?1)",
        [r#"{"history":"SECRET_SENTINEL"}"#],
    )
    .unwrap();
    assert_eq!(store.get_settings().unwrap_err(), "设置数据无效");
}

fn seed_v1(path: &std::path::Path) {
    // This is deliberately an independent fixture, not a copy of the migration
    // constant: changes to the migration must remain compatible with old files.
    Connection::open(path).unwrap().execute_batch("
        CREATE TABLE providers (id TEXT PRIMARY KEY NOT NULL, config TEXT NOT NULL, ciphertext BLOB NOT NULL);
        CREATE TABLE settings (id INTEGER PRIMARY KEY CHECK (id = 1), config TEXT NOT NULL);
        CREATE TABLE history (id INTEGER PRIMARY KEY AUTOINCREMENT, input TEXT NOT NULL,
            output TEXT NOT NULL, favorite INTEGER NOT NULL DEFAULT 0, updated_at INTEGER NOT NULL);
        CREATE TABLE entry_versions (id INTEGER PRIMARY KEY AUTOINCREMENT,
            entry_id INTEGER NOT NULL REFERENCES history(id) ON DELETE CASCADE, output TEXT NOT NULL);
        INSERT INTO history(id, input, output, favorite, updated_at) VALUES (7, 'legacy', 'v1', 1, 123);
        INSERT INTO entry_versions(entry_id, output) VALUES (7, 'v0'), (7, 'v1');
        PRAGMA user_version = 1;
    ").unwrap();
}

#[test]
fn v1_migration_preserves_all_data_and_is_idempotent() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("legacy.sqlite3");
    seed_v1(&path);
    let item = provider("legacy", Protocol::Gemini);
    let settings = Settings {
        theme: "dark".into(),
        ..Settings::default()
    };
    let conn = Connection::open(&path).unwrap();
    conn.execute(
        "INSERT INTO providers VALUES (?1, ?2, ?3)",
        params![
            item.id,
            serde_json::to_string(&item).unwrap(),
            vec![0_u8, 255, 19]
        ],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO settings VALUES (1, ?1)",
        [serde_json::to_string(&settings).unwrap()],
    )
    .unwrap();
    drop(conn);
    for _ in 0..3 {
        let store = Store::open(&path).unwrap();
        let entries = store.list_history("").unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, 7);
        assert_eq!(entries[0].updated_at, 123);
        assert!(entries[0].favorite);
        assert_eq!(entries[0].versions, vec!["v0", "v1"]);
        assert_eq!(store.get_settings().unwrap(), settings);
        assert_eq!(
            store.get_provider("legacy").unwrap(),
            (item.clone(), vec![0, 255, 19])
        );
    }
    let store = Store::open(&path).unwrap();
    assert_eq!(
        store.restore_version(7, 0).unwrap().versions,
        vec!["v0", "v1", "v0"]
    );
    assert!(store.save_entry(None, "new", "new").unwrap().id > 7);
}

#[test]
fn v1_migration_enforces_retention_and_cascades_only_old_nonfavorites() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("legacy.sqlite3");
    seed_v1(&path);
    let mut conn = Connection::open(&path).unwrap();
    let transaction = conn.transaction().unwrap();
    for index in 10..130 {
        transaction.execute("INSERT INTO history(id, input, output, favorite, updated_at) VALUES (?1, 'old', 'old', 0, ?1)", [index]).unwrap();
        transaction
            .execute(
                "INSERT INTO entry_versions(entry_id, output) VALUES (?1, 'old')",
                [index],
            )
            .unwrap();
    }
    transaction.commit().unwrap();
    drop(conn);
    let store = Store::open(&path).unwrap();
    let entries = store.list_history("").unwrap();
    assert_eq!(entries.len(), 101);
    assert!(entries.iter().any(|entry| entry.id == 7 && entry.favorite));
    assert!(!entries.iter().any(|entry| entry.id == 29));
    assert!(entries.iter().any(|entry| entry.id == 30));
    assert_eq!(count(&path, "entry_versions"), 102);
}

#[test]
fn migration_failure_rolls_back_ddl_and_version_then_can_retry() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("legacy.sqlite3");
    seed_v1(&path);
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("CREATE INDEX entry_versions_order ON entry_versions(output)")
        .unwrap();
    assert!(Store::open(&path).is_err());
    let version: i64 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 1);
    let revision_columns: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('history') WHERE name = 'revision'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(revision_columns, 0);
    let new_indexes: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name = 'history_recency'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(new_indexes, 0);
    assert_eq!(count(&path, "entry_versions"), 2);
    conn.execute_batch("DROP INDEX entry_versions_order")
        .unwrap();
    assert_eq!(
        Store::open(&path).unwrap().list_history("").unwrap()[0].output,
        "v1"
    );
}

#[test]
fn fresh_migration_failure_rolls_back_all_preceding_tables() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("conflict.sqlite3");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("CREATE TABLE entry_versions (marker TEXT); INSERT INTO entry_versions VALUES ('untouched');").unwrap();
    assert!(Store::open(&path).is_err());
    let version: i64 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 0);
    let tables: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name IN ('providers', 'settings', 'history')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(tables, 0);
    let marker: String = conn
        .query_row("SELECT marker FROM entry_versions", [], |row| row.get(0))
        .unwrap();
    assert_eq!(marker, "untouched");
}

#[test]
fn future_schema_is_rejected_without_mutation() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("future.sqlite3");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("CREATE TABLE sentinel (value TEXT); INSERT INTO sentinel VALUES ('unchanged'); PRAGMA user_version = 999;").unwrap();
    drop(conn);
    let before = std::fs::read(&path).unwrap();
    let error = Store::open(&path).err().unwrap();
    assert!(error.contains("版本"));
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn migration_trims_legacy_versions_to_ten_without_changing_current_content() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("legacy.sqlite3");
    seed_v1(&path);
    let conn = Connection::open(&path).unwrap();
    for index in 2..15 {
        conn.execute(
            "INSERT INTO entry_versions(entry_id, output) VALUES (7, ?1)",
            [format!("v{index}")],
        )
        .unwrap();
    }
    conn.execute("UPDATE history SET output = 'v14' WHERE id = 7", [])
        .unwrap();
    drop(conn);
    let store = Store::open(&path).unwrap();
    let entries = store.list_history("").unwrap();
    assert_eq!(entries[0].output, "v14");
    assert_eq!(
        entries[0].versions,
        (5..15).map(|index| format!("v{index}")).collect::<Vec<_>>()
    );
    assert_eq!(count(&path, "entry_versions"), 10);
}

#[test]
fn failed_migration_retention_rolls_back_version_trimming_and_schema_together() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("legacy.sqlite3");
    seed_v1(&path);
    let conn = Connection::open(&path).unwrap();
    for index in 2..15 {
        conn.execute(
            "INSERT INTO entry_versions(entry_id, output) VALUES (7, ?1)",
            [format!("v{index}")],
        )
        .unwrap();
    }
    for index in 10..111 {
        conn.execute(
            "INSERT INTO history(id, input, output, favorite, updated_at)
             VALUES (?1, 'legacy', 'current', 0, ?1)",
            [index],
        )
        .unwrap();
    }
    conn.execute_batch(
        "CREATE TRIGGER fail_cleanup BEFORE DELETE ON history
         BEGIN SELECT RAISE(ABORT, 'PRIVATE_MIGRATION_ERROR'); END;",
    )
    .unwrap();
    assert_eq!(Store::open(&path).err().unwrap(), "数据库操作失败");
    let version: i64 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 1);
    assert_eq!(count(&path, "entry_versions"), 15);
    assert_eq!(count(&path, "history"), 102);
    let columns: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('history') WHERE name = 'revision'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(columns, 0);
    conn.execute_batch("DROP TRIGGER fail_cleanup").unwrap();
    assert!(Store::open(&path).is_ok());
}

#[test]
fn content_order_is_stable_if_the_existing_clock_is_ahead() {
    let (_directory, path, store) = database();
    let first = store.save_entry(None, "first", "first").unwrap();
    let conn = Connection::open(&path).unwrap();
    conn.execute("UPDATE history SET updated_at = 4102444800", [])
        .unwrap();
    let second = store.save_entry(None, "second", "second").unwrap();
    assert_eq!(second.updated_at, 4102444800);
    assert_eq!(store.list_history("").unwrap()[0].id, second.id);
    let first = store
        .save_entry(Some(first.id), "edited", "edited")
        .unwrap();
    assert_eq!(store.list_history("").unwrap()[0], first);
}

#[test]
fn committed_data_survives_process_exit_and_restart() {
    const CHILD_DATABASE: &str = "FORGE_STORAGE_RESTART_TEST_DATABASE";
    if let Some(path) = std::env::var_os(CHILD_DATABASE) {
        let store = Store::open(std::path::Path::new(&path)).unwrap();
        let item = provider("restart", Protocol::Responses);
        store.save_provider(&item, &[0, 255, 128, 42]).unwrap();
        let settings = Settings {
            theme: "dark".into(),
            active_id: item.id,
            model: "restart-model".into(),
            history: true,
        };
        store.save_settings(&settings).unwrap();
        let first = store.save_entry(None, "restart input", "v1").unwrap();
        store.toggle_favorite(first.id).unwrap();
        store
            .save_entry(Some(first.id), "restart input", "v2")
            .unwrap();
        store.restore_version(first.id, 0).unwrap();
        // Exit the child without dropping Store: the parent must recover the
        // committed WAL, not depend on a graceful connection close/checkpoint.
        std::process::exit(0);
    }
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("restart.sqlite3");
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "committed_data_survives_process_exit_and_restart",
            "--test-threads=1",
        ])
        .env(CHILD_DATABASE, &path)
        .output()
        .unwrap();
    assert!(child.status.success(), "restart-test writer process failed");
    let store = Store::open(&path).unwrap();
    assert_eq!(
        store.get_provider("restart").unwrap(),
        (
            provider("restart", Protocol::Responses),
            vec![0, 255, 128, 42]
        )
    );
    let settings = store.get_settings().unwrap();
    assert_eq!(settings.theme, "dark");
    assert_eq!(settings.active_id, "restart");
    assert_eq!(settings.model, "restart-model");
    let entries = store.list_history("").unwrap();
    assert_eq!(entries.len(), 1);
    assert!(entries[0].favorite);
    assert_eq!(entries[0].input, "restart input");
    assert_eq!(entries[0].output, "v1");
    assert_eq!(entries[0].versions, vec!["v1", "v2", "v1"]);
}

#[test]
fn invalid_path_and_non_database_are_errors_not_panics() {
    assert!(Store::open(std::path::Path::new("")).is_err());
    let directory = tempfile::tempdir().unwrap();
    assert!(Store::open(directory.path()).is_err());
    let path = directory.path().join("not.sqlite3");
    std::fs::write(&path, b"not a database: SECRET_SENTINEL").unwrap();
    let error = Store::open(&path).err().unwrap();
    assert_eq!(error, "数据库操作失败");
    assert_eq!(
        std::fs::read(&path).unwrap(),
        b"not a database: SECRET_SENTINEL"
    );
}
