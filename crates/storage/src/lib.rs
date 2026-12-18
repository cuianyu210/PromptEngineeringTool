//! SQLite persistence for the native host.
//!
//! The host encrypts credentials before calling this crate. Ciphertext is opaque:
//! it is neither decoded, formatted, logged, nor included in error messages.
//! `Store` is `Send`, not `Sync`; the host serializes access with its own mutex.

use forge_core::{Entry, Provider, Settings};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SCHEMA_VERSION: i64 = 2;
const HISTORY_LIMIT: i64 = 100;
const VERSION_LIMIT: i64 = 10;

const SCHEMA_V1: &str = "
CREATE TABLE providers (
    id TEXT PRIMARY KEY NOT NULL,
    config TEXT NOT NULL,
    ciphertext BLOB NOT NULL CHECK (typeof(ciphertext) = 'blob')
);
CREATE TABLE settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    config TEXT NOT NULL
);
CREATE TABLE history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    input TEXT NOT NULL,
    output TEXT NOT NULL,
    favorite INTEGER NOT NULL DEFAULT 0 CHECK (favorite IN (0, 1)),
    updated_at INTEGER NOT NULL
);
CREATE TABLE entry_versions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    entry_id INTEGER NOT NULL REFERENCES history(id) ON DELETE CASCADE,
    output TEXT NOT NULL
);
";

const SCHEMA_V2: &str = "
ALTER TABLE history ADD COLUMN revision INTEGER NOT NULL DEFAULT 0;
UPDATE history SET revision = id;
CREATE INDEX history_recency ON history(updated_at DESC, revision DESC, id DESC);
CREATE INDEX entry_versions_order ON entry_versions(entry_id, id);
";

/// A single database connection. Use a host-side `Mutex<Store>` for shared access.
pub struct Store {
    connection: Connection,
}

impl Store {
    /// Opens (or creates) the database, applying all pending migrations atomically.
    /// Newer schemas are rejected without attempting a downgrade.
    pub fn open(path: &Path) -> Result<Self, String> {
        if path.as_os_str().is_empty() {
            return Err("数据库路径不能为空".into());
        }
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent).map_err(|_| "创建数据库目录失败".to_string())?;
        }
        let mut connection = Connection::open(path).map_err(database_error)?;
        connection
            .busy_timeout(Duration::from_secs(5))
            .map_err(database_error)?;
        connection
            .pragma_update(None, "foreign_keys", true)
            .map_err(database_error)?;
        migrate(&mut connection)?;
        // Keep SQLite's default durable synchronization, but avoid repeated
        // rollback-journal creation and reader/writer contention on desktop I/O.
        // Do this after migration so rejecting a future schema changes no bytes.
        connection
            .pragma_update(None, "journal_mode", "WAL")
            .map_err(database_error)?;
        Ok(Self { connection })
    }

    /// Replaces metadata and the opaque credential blob in one statement.
    /// Credential preservation and `has_key` are the host's responsibility.
    pub fn save_provider(&self, provider: &Provider, ciphertext: &[u8]) -> Result<(), String> {
        if provider.id.trim().is_empty() {
            return Err("站点 ID 不能为空".into());
        }
        let config = serde_json::to_string(provider).map_err(|_| "站点配置编码失败".to_string())?;
        self.connection
            .execute(
                "INSERT INTO providers(id, config, ciphertext) VALUES (?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET config = excluded.config,
                                               ciphertext = excluded.ciphertext",
                params![provider.id, config, ciphertext],
            )
            .map_err(database_error)?;
        Ok(())
    }

    /// Lists public metadata only, in stable ID order.
    pub fn list_providers(&self) -> Result<Vec<Provider>, String> {
        let mut statement = self
            .connection
            .prepare("SELECT config FROM providers ORDER BY id")
            .map_err(database_error)?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(database_error)?;
        rows.map(|row| {
            let config = row.map_err(database_error)?;
            serde_json::from_str(&config).map_err(|_| "站点配置数据无效".to_string())
        })
        .collect()
    }

    /// Returns credentials only to the native host, never through the list API.
    pub fn get_provider(&self, id: &str) -> Result<(Provider, Vec<u8>), String> {
        let (config, ciphertext): (String, Vec<u8>) = self
            .connection
            .query_row(
                "SELECT config, ciphertext FROM providers WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(database_error)?
            .ok_or_else(|| "站点不存在".to_string())?;
        let provider = serde_json::from_str(&config).map_err(|_| "站点配置数据无效".to_string())?;
        Ok((provider, ciphertext))
    }

    /// Deleting an already absent profile is idempotent.
    pub fn delete_provider(&self, id: &str) -> Result<(), String> {
        self.connection
            .execute("DELETE FROM providers WHERE id = ?1", [id])
            .map_err(database_error)?;
        Ok(())
    }

    pub fn get_settings(&self) -> Result<Settings, String> {
        let config: Option<String> = self
            .connection
            .query_row("SELECT config FROM settings WHERE id = 1", [], |row| {
                row.get(0)
            })
            .optional()
            .map_err(database_error)?;
        let settings = match config {
            Some(config) => {
                serde_json::from_str(&config).map_err(|_| "设置数据无效".to_string())?
            }
            None => Settings::default(),
        };
        validate_settings(&settings)?;
        Ok(settings)
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<(), String> {
        validate_settings(settings)?;
        let config = serde_json::to_string(settings).map_err(|_| "设置编码失败".to_string())?;
        self.connection
            .execute(
                "INSERT INTO settings(id, config) VALUES (1, ?1)
                 ON CONFLICT(id) DO UPDATE SET config = excluded.config",
                [config],
            )
            .map_err(database_error)?;
        Ok(())
    }

    /// Inserts an entry, or appends a version to an existing entry.
    /// Retention is enforced inside the same transaction as the save.
    pub fn save_entry(&self, id: Option<i64>, input: &str, output: &str) -> Result<Entry, String> {
        let transaction = self.write_transaction()?;
        let (updated_at, revision) = next_order(&transaction)?;
        let id = match id {
            Some(id) => {
                let changed = transaction
                    .execute(
                        "UPDATE history SET input = ?1, output = ?2, updated_at = ?3,
                                            revision = ?4 WHERE id = ?5",
                        params![input, output, updated_at, revision, id],
                    )
                    .map_err(database_error)?;
                if changed == 0 {
                    return Err("历史记录不存在".into());
                }
                id
            }
            None => {
                transaction
                    .execute(
                        "INSERT INTO history(input, output, updated_at, revision)
                         VALUES (?1, ?2, ?3, ?4)",
                        params![input, output, updated_at, revision],
                    )
                    .map_err(database_error)?;
                transaction.last_insert_rowid()
            }
        };
        append_version(&transaction, id, output)?;
        trim_history(&transaction)?;
        let entry = read_entry(&transaction, id)?;
        transaction.commit().map_err(database_error)?;
        Ok(entry)
    }

    /// Searches literal, Unicode-lowercased substrings of input, current output,
    /// and retained versions. SQL wildcard characters have no special meaning.
    /// Results are newest first, with deterministic ordering within one second.
    pub fn list_history(&self, query: &str) -> Result<Vec<Entry>, String> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT h.id, h.input, h.output, h.favorite, h.updated_at, v.output
                 FROM history h LEFT JOIN entry_versions v ON v.entry_id = h.id
                 ORDER BY h.updated_at DESC, h.revision DESC, h.id DESC, v.id ASC",
            )
            .map_err(database_error)?;
        let mut rows = statement.query([]).map_err(database_error)?;
        let mut entries: Vec<Entry> = Vec::new();
        while let Some(row) = rows.next().map_err(database_error)? {
            let id: i64 = row.get(0).map_err(database_error)?;
            if entries.last().map(|entry| entry.id) != Some(id) {
                entries.push(Entry {
                    id,
                    input: row.get(1).map_err(database_error)?,
                    output: row.get(2).map_err(database_error)?,
                    favorite: row.get(3).map_err(database_error)?,
                    updated_at: row.get(4).map_err(database_error)?,
                    versions: Vec::new(),
                });
            }
            let output: String = row
                .get::<_, Option<String>>(5)
                .map_err(database_error)?
                .ok_or_else(|| "历史版本数据无效".to_string())?;
            if let Some(entry) = entries.last_mut() {
                entry.versions.push(output);
            }
        }
        let query = query.to_lowercase();
        entries.retain(|entry| {
            entry.input.to_lowercase().contains(&query)
                || entry.output.to_lowercase().contains(&query)
                || entry
                    .versions
                    .iter()
                    .any(|version| version.to_lowercase().contains(&query))
        });
        Ok(entries)
    }

    /// Restores a zero-based retained version by appending it as a new version.
    pub fn restore_version(&self, id: i64, index: usize) -> Result<Entry, String> {
        let transaction = self.write_transaction()?;
        let entry = read_entry(&transaction, id)?;
        let output = entry
            .versions
            .get(index)
            .ok_or_else(|| "历史版本不存在".to_string())?;
        let (updated_at, revision) = next_order(&transaction)?;
        transaction
            .execute(
                "UPDATE history SET output = ?1, updated_at = ?2, revision = ?3 WHERE id = ?4",
                params![output, updated_at, revision, id],
            )
            .map_err(database_error)?;
        append_version(&transaction, id, output)?;
        trim_history(&transaction)?;
        let entry = read_entry(&transaction, id)?;
        transaction.commit().map_err(database_error)?;
        Ok(entry)
    }

    /// Favoriting does not change content recency. Unfavoriting may evict an old
    /// entry immediately when more than 100 non-favorites would otherwise remain.
    pub fn toggle_favorite(&self, id: i64) -> Result<bool, String> {
        let transaction = self.write_transaction()?;
        let changed = transaction
            .execute(
                "UPDATE history SET favorite = 1 - favorite WHERE id = ?1",
                [id],
            )
            .map_err(database_error)?;
        if changed == 0 {
            return Err("历史记录不存在".into());
        }
        let favorite = transaction
            .query_row("SELECT favorite FROM history WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .map_err(database_error)?;
        trim_history(&transaction)?;
        transaction.commit().map_err(database_error)?;
        Ok(favorite)
    }

    /// Explicit deletion removes even a favorite and cascades to its versions.
    pub fn delete_history(&self, id: i64) -> Result<(), String> {
        self.connection
            .execute("DELETE FROM history WHERE id = ?1", [id])
            .map_err(database_error)?;
        Ok(())
    }

    /// Clears only non-favorites; foreign keys remove their versions atomically.
    pub fn clear_history(&self) -> Result<(), String> {
        self.connection
            .execute("DELETE FROM history WHERE favorite = 0", [])
            .map_err(database_error)?;
        Ok(())
    }

    fn write_transaction(&self) -> Result<Transaction<'_>, String> {
        // The API intentionally uses &self. BEGIN IMMEDIATE also serializes
        // independent connections before calculating retention/order metadata.
        Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)
            .map_err(database_error)
    }
}

// Never format SQLite errors: triggers and malformed JSON can contain secrets.
fn database_error(_: rusqlite::Error) -> String {
    "数据库操作失败".into()
}

fn validate_settings(settings: &Settings) -> Result<(), String> {
    if matches!(settings.theme.as_str(), "system" | "light" | "dark") {
        Ok(())
    } else {
        Err("主题必须为 system、light 或 dark".into())
    }
}

fn migrate(connection: &mut Connection) -> Result<(), String> {
    // Opening an up-to-date database must not compete for the writer lock.
    // Recheck inside the transaction below when a migration really is needed:
    // another process may finish the migration between these two reads.
    let current_version: i64 = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(database_error)?;
    if current_version == SCHEMA_VERSION {
        return Ok(());
    }
    if !(0..=SCHEMA_VERSION).contains(&current_version) {
        return Err("数据库版本不受支持，请使用兼容版本的应用".into());
    }
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(database_error)?;
    let version: i64 = transaction
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(database_error)?;
    if !(0..=SCHEMA_VERSION).contains(&version) {
        return Err("数据库版本不受支持，请使用兼容版本的应用".into());
    }
    if version < 1 {
        transaction
            .execute_batch(SCHEMA_V1)
            .map_err(database_error)?;
    }
    if version < 2 {
        transaction
            .execute_batch(SCHEMA_V2)
            .map_err(database_error)?;
        transaction
            .execute(
                "DELETE FROM entry_versions WHERE id NOT IN
                 (SELECT v.id FROM entry_versions v
                  WHERE v.entry_id = entry_versions.entry_id
                  ORDER BY v.id DESC LIMIT ?1)",
                [VERSION_LIMIT],
            )
            .map_err(database_error)?;
        trim_history(&transaction)?;
    }
    transaction
        .pragma_update(None, "user_version", SCHEMA_VERSION)
        .map_err(database_error)?;
    transaction.commit().map_err(database_error)
}

fn next_order(connection: &Connection) -> Result<(i64, i64), String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_secs()).ok())
        .ok_or_else(|| "系统时间无效".to_string())?;
    let (last_time, last_revision): (i64, i64) = connection
        .query_row(
            "SELECT COALESCE(MAX(updated_at), 0), COALESCE(MAX(revision), 0) FROM history",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(database_error)?;
    let revision = last_revision
        .checked_add(1)
        .ok_or_else(|| "历史记录序号已耗尽".to_string())?;
    // Clamp to existing time so an OS clock adjustment cannot evict a new save.
    Ok((now.max(last_time), revision))
}

fn append_version(transaction: &Transaction<'_>, id: i64, output: &str) -> Result<(), String> {
    transaction
        .execute(
            "INSERT INTO entry_versions(entry_id, output) VALUES (?1, ?2)",
            params![id, output],
        )
        .map_err(database_error)?;
    transaction
        .execute(
            "DELETE FROM entry_versions WHERE entry_id = ?1 AND id NOT IN
             (SELECT id FROM entry_versions WHERE entry_id = ?1 ORDER BY id DESC LIMIT ?2)",
            params![id, VERSION_LIMIT],
        )
        .map_err(database_error)?;
    Ok(())
}

fn trim_history(transaction: &Transaction<'_>) -> Result<(), String> {
    transaction
        .execute(
            "DELETE FROM history WHERE favorite = 0 AND id NOT IN
             (SELECT id FROM history WHERE favorite = 0
              ORDER BY updated_at DESC, revision DESC, id DESC LIMIT ?1)",
            [HISTORY_LIMIT],
        )
        .map_err(database_error)?;
    Ok(())
}

fn read_entry(connection: &Connection, id: i64) -> Result<Entry, String> {
    let mut entry = connection
        .query_row(
            "SELECT id, input, output, favorite, updated_at FROM history WHERE id = ?1",
            [id],
            |row| {
                Ok(Entry {
                    id: row.get(0)?,
                    input: row.get(1)?,
                    output: row.get(2)?,
                    favorite: row.get(3)?,
                    updated_at: row.get(4)?,
                    versions: Vec::new(),
                })
            },
        )
        .optional()
        .map_err(database_error)?
        .ok_or_else(|| "历史记录不存在".to_string())?;
    let mut statement = connection
        .prepare("SELECT output FROM entry_versions WHERE entry_id = ?1 ORDER BY id")
        .map_err(database_error)?;
    entry.versions = statement
        .query_map([id], |row| row.get(0))
        .map_err(database_error)?
        .collect::<Result<Vec<String>, _>>()
        .map_err(database_error)?;
    Ok(entry)
}
