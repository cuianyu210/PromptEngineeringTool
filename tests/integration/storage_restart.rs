#[path = "../support/mod.rs"]
mod support;
use forge_core::{Entry, Provider, Settings};
use forge_storage::Store;
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use support::{assert_redacted, tempdir};

const OPAQUE_CIPHER: &[u8] = b"\x00\xffqa06-test-cipher-not-a-real-secret\x00";

fn example_provider() -> Provider {
    Provider {
        id: "qa06-persisted-provider".into(),
        name: "本地测试服务".into(),
        base_url: "http://127.0.0.1:9/v1".into(),
        model: "qa-model".into(),
        has_key: true,
        ..Provider::default()
    }
}
fn settings() -> Settings {
    Settings {
        theme: "dark".into(),
        history: true,
        active_id: "qa06-persisted-provider".into(),
        model: "qa-model".into(),
    }
}

#[test]
fn store_is_send_and_methods_only_require_shared_reference() {
    fn require_send<T: Send>() {}
    require_send::<Store>();
    let dir = tempdir();
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    let shared = &store;
    assert!(shared.list_providers().unwrap().is_empty());
    assert!(shared.list_history("").unwrap().is_empty());
    assert_eq!(shared.get_settings().unwrap(), Settings::default());
}

#[test]
fn provider_settings_unicode_and_cipher_survive_close_and_reopen() {
    let dir = tempdir();
    let path = dir.path().join("state.db");
    let provider = example_provider();
    {
        let store = Store::open(&path).unwrap();
        store.save_provider(&provider, OPAQUE_CIPHER).unwrap();
        store.save_settings(&settings()).unwrap();
        let entry = store
            .save_entry(
                None,
                "中文查询词：读书👩🏽‍💻",
                "可独立使用的完整提示词\n[活动日期待确认]",
            )
            .unwrap();
        assert_eq!(entry.versions, vec![entry.output.clone()]);
    }
    let store = Store::open(&path).unwrap();
    assert_eq!(store.list_providers().unwrap(), vec![provider.clone()]);
    assert_eq!(
        store.get_provider(&provider.id).unwrap(),
        (provider, OPAQUE_CIPHER.to_vec())
    );
    assert_eq!(store.get_settings().unwrap(), settings());
    let entries = store.list_history("读书👩🏽‍💻").unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0].output,
        "可独立使用的完整提示词\n[活动日期待确认]"
    );
    let public = serde_json::to_string(&store.list_providers().unwrap()).unwrap();
    assert_redacted(&public);
    assert!(!public.contains("test-cipher"));
}

#[test]
fn versions_restore_by_appending_and_favorites_survive_clear() {
    let dir = tempdir();
    let path = dir.path().join("state.db");
    let store = Store::open(&path).unwrap();
    let first = store
        .save_entry(None, "唯一输入甲", "版本一-输出命中词")
        .unwrap();
    assert!(first.id > 0);
    let second = store
        .save_entry(Some(first.id), "唯一输入甲", "版本二")
        .unwrap();
    assert_eq!(second.id, first.id);
    assert_eq!(second.versions, vec!["版本一-输出命中词", "版本二"]);
    let restored = store.restore_version(first.id, 0).unwrap();
    assert_eq!(restored.output, "版本一-输出命中词");
    assert_eq!(
        restored.versions,
        vec!["版本一-输出命中词", "版本二", "版本一-输出命中词"]
    );
    assert_eq!(store.list_history("输出命中词").unwrap().len(), 1);
    assert!(store.toggle_favorite(first.id).unwrap());
    let disposable = store.save_entry(None, "可删除的乙", "非收藏内容").unwrap();
    assert_ne!(disposable.id, first.id);
    store.clear_history().unwrap();
    let remaining = store.list_history("").unwrap();
    assert_eq!(remaining.len(), 1);
    assert!(remaining[0].favorite);
    assert_eq!(remaining[0].id, first.id);
    drop(store);
    let store = Store::open(&path).unwrap();
    assert_eq!(store.list_history("").unwrap(), remaining);
    assert!(!store.toggle_favorite(first.id).unwrap());
    store.delete_history(first.id).unwrap();
    assert!(store.list_history("").unwrap().is_empty());
}

#[test]
fn history_is_newest_first_and_timestamps_are_unix_seconds() {
    let dir = tempdir();
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    let before = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let first = store.save_entry(None, "旧记录", "旧输出").unwrap();
    // Public timestamps have one-second precision; avoid ambiguous ties.
    std::thread::sleep(Duration::from_millis(1100));
    let second = store.save_entry(None, "新记录", "新输出").unwrap();
    let after = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let entries = store.list_history("").unwrap();
    assert_eq!(
        entries.iter().map(|e| e.id).collect::<Vec<_>>(),
        vec![second.id, first.id]
    );
    assert!(entries
        .windows(2)
        .all(|pair| pair[0].updated_at >= pair[1].updated_at));
    for entry in &entries {
        assert!(
            (before..=after).contains(&entry.updated_at),
            "timestamp not current Unix seconds"
        );
    }
}

#[test]
fn invalid_restore_does_not_mutate_history() {
    let dir = tempdir();
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    let entry = store.save_entry(None, "原始输入", "保持内容").unwrap();
    assert!(store.restore_version(entry.id, usize::MAX).is_err());
    assert!(store.restore_version(i64::MAX, 0).is_err());
    assert_eq!(store.list_history("").unwrap(), vec![entry]);
}

#[test]
fn update_delete_provider_do_not_disturb_history() {
    let dir = tempdir();
    let path = dir.path().join("state.db");
    let store = Store::open(&path).unwrap();
    let mut p = example_provider();
    store.save_provider(&p, OPAQUE_CIPHER).unwrap();
    p.name = "更新后的配置".into();
    p.model = "qa-replacement".into();
    store.save_provider(&p, b"replacement-cipher").unwrap();
    assert_eq!(store.list_providers().unwrap(), vec![p.clone()]);
    assert_eq!(
        store.get_provider(&p.id).unwrap().1,
        b"replacement-cipher".to_vec()
    );
    let history = store
        .save_entry(None, "应保留历史", "不依赖配置存在")
        .unwrap();
    store.delete_provider(&p.id).unwrap();
    assert!(store.get_provider(&p.id).is_err());
    assert!(store.list_providers().unwrap().is_empty());
    drop(store);
    let store = Store::open(&path).unwrap();
    assert!(store.list_providers().unwrap().is_empty());
    assert_eq!(store.list_history("").unwrap(), vec![history]);
}

fn run_child(path: &Path, mode: &str, id: Option<i64>) -> std::process::Output {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "restart_child_process",
            "--ignored",
            "--nocapture",
        ])
        .env("FORGE_QA06_CHILD_DB", path)
        .env("FORGE_QA06_CHILD_MODE", mode)
        .env("FORGE_QA06_CHILD_ID", id.unwrap_or_default().to_string())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("launch fresh DB process");
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if child.try_wait().unwrap().is_some() {
            return child.wait_with_output().unwrap();
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("fresh-process database test exceeded 15 seconds");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn database_reopens_in_a_new_process_and_recovers_a_committed_write() {
    let dir = tempdir();
    let path = dir.path().join("state.db");
    let id = {
        let store = Store::open(&path).unwrap();
        store
            .save_provider(&example_provider(), OPAQUE_CIPHER)
            .unwrap();
        store.save_settings(&settings()).unwrap();
        let entry = store
            .save_entry(None, "跨进程中文输入", "跨进程初稿")
            .unwrap();
        store
            .save_entry(Some(entry.id), "跨进程中文输入", "跨进程终稿")
            .unwrap();
        assert!(store.toggle_favorite(entry.id).unwrap());
        entry.id
    };
    let output = run_child(&path, "verify-and-commit", Some(id));
    assert!(
        output.status.success(),
        "restart child failed: {} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    // The second child deliberately exits without Store::drop after a successful
    // API commit. This is a process-death durability test, not power-loss proof.
    let output = run_child(&path, "commit-and-exit", Some(id));
    assert_eq!(
        output.status.code(),
        Some(23),
        "intentional exit must be observed"
    );
    let store = Store::open(&path).unwrap();
    assert_eq!(store.list_history("子进程已提交").unwrap().len(), 1);
    assert_eq!(store.list_history("无析构已提交").unwrap().len(), 1);
}

#[test]
#[ignore = "helper is launched explicitly by database_reopens_in_a_new_process_and_recovers_a_committed_write"]
fn restart_child_process() {
    let Some(path) = std::env::var_os("FORGE_QA06_CHILD_DB") else {
        panic!("helper requires QA parent process");
    };
    let path = PathBuf::from(path).canonicalize().unwrap();
    let allowed = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(".tmp")
        .canonicalize()
        .unwrap();
    assert!(
        path.starts_with(allowed),
        "child may only open tests/.tmp databases"
    );
    let store = Store::open(&path).unwrap();
    if std::env::var("FORGE_QA06_CHILD_MODE").unwrap() == "commit-and-exit" {
        store
            .save_entry(None, "无析构已提交", "已成功返回后退出进程")
            .unwrap();
        std::process::exit(23);
    }
    assert_eq!(
        store.get_provider(&example_provider().id).unwrap(),
        (example_provider(), OPAQUE_CIPHER.to_vec())
    );
    assert_eq!(store.get_settings().unwrap(), settings());
    let id: i64 = std::env::var("FORGE_QA06_CHILD_ID")
        .unwrap()
        .parse()
        .unwrap();
    let entries: Vec<Entry> = store.list_history("跨进程中文输入").unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].id, id);
    assert!(entries[0].favorite);
    assert_eq!(entries[0].versions, vec!["跨进程初稿", "跨进程终稿"]);
    store
        .save_entry(None, "子进程已提交", "主进程应可再次读取")
        .unwrap();
}
