mod profiles;
use forge_core::{Action, Delta, Entry, Generated, PromptRequest, Provider, Settings};
use forge_storage::Store;
use std::sync::{Mutex, MutexGuard};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio_util::sync::CancellationToken;

type Res<T> = Result<T, String>;
struct Database(Mutex<Store>);
impl Database {
    fn lock(&self) -> Res<MutexGuard<'_, Store>> {
        self.0.lock().map_err(|_| "数据库不可用，请重启应用".into())
    }
}
async fn worker<T: Send + 'static>(f: impl FnOnce() -> Res<T> + Send + 'static) -> Res<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|_| "后台任务异常，请重试")?
}
#[derive(Default)]
struct Running(Mutex<Option<(String, CancellationToken)>>);
impl Running {
    fn begin(&self, id: &str) -> Res<CancellationToken> {
        if id.is_empty() {
            return Err("请求编号为空".into());
        }
        let mut slot = self.0.lock().map_err(|_| "生成任务不可用")?;
        if slot.is_some() {
            return Err("已有生成任务正在运行".into());
        }
        let token = CancellationToken::new();
        *slot = Some((id.into(), token.clone()));
        Ok(token)
    }
    fn cancel(&self, id: &str) -> Res<()> {
        if let Some((active, token)) = self.0.lock().map_err(|_| "生成任务不可用")?.as_ref()
        {
            if active == id {
                token.cancel()
            }
        }
        Ok(())
    }
    fn finish(&self) -> Res<()> {
        let task = self.0.lock().map_err(|_| "生成任务不可用")?.take();
        if task.is_some_and(|(_, t)| t.is_cancelled()) {
            return Err("已停止生成".into());
        }
        Ok(())
    }
}
#[tauri::command]
fn cancel_generation(tasks: State<'_, Running>, data: String) -> Res<()> {
    tasks.cancel(&data)
}
async fn execute(app: AppHandle, req: PromptRequest) -> Res<Generated> {
    let messages = forge_prompt_engine::build(&req)?;
    let tasks = app.state::<Running>();
    let cancel = tasks.begin(&req.request_id)?;
    let request_id = req.request_id.clone();
    let id = req.provider_id.clone();
    let native = app.clone();
    let emit = app.clone();
    // The caller sees one terminal promise only. No DB lock crosses network I/O.
    let result = async {
        let (mut p, s) = worker(move || profiles::load(&native, &id)).await?;
        if !req.model.trim().is_empty() {
            p.model = req.model.trim().into()
        }
        let watch = cancel.clone();
        forge_providers::generate(&p, &s, &messages, cancel, move |text| {
            if !watch.is_cancelled() {
                let _ = emit.emit_to(
                    "main",
                    "prompt-delta",
                    Delta {
                        request_id: request_id.clone(),
                        text,
                    },
                );
            }
        })
        .await
    }
    .await;
    tasks.finish()?;
    let text = result?;
    let db = app.state::<Database>();
    let persisted = (|| -> Res<Option<i64>> {
        let store = db.lock()?;
        if !store.get_settings()?.history {
            return Ok(None);
        }
        Ok(Some(
            store.save_entry(req.history_id, &req.input, &text)?.id,
        ))
    })();
    let (history_id, warning) = match persisted {
        Ok(id) => (id, None),
        Err(_) => (None, Some("已生成，但未能写入历史，请先复制结果".into())),
    };
    Ok(Generated {
        text,
        history_id,
        warning,
    })
}
#[tauri::command]
async fn generate_prompt(app: AppHandle, mut data: PromptRequest) -> Res<Generated> {
    data.action = Action::Generate;
    execute(app, data).await
}
#[tauri::command]
async fn refine_prompt(app: AppHandle, data: PromptRequest) -> Res<Generated> {
    execute(app, data).await
}
#[tauri::command]
async fn copy_text(app: AppHandle, data: String) -> Res<()> {
    worker(move || forge_platform::copy_text(&app, &data)).await
}
#[tauri::command]
fn list_providers(db: State<'_, Database>) -> Res<Vec<Provider>> {
    db.lock()?.list_providers()
}
#[tauri::command]
fn delete_provider(db: State<'_, Database>, data: String) -> Res<()> {
    db.lock()?.delete_provider(&data)
}
#[tauri::command]
fn get_settings(db: State<'_, Database>) -> Res<Settings> {
    db.lock()?.get_settings()
}
#[tauri::command]
fn save_settings(db: State<'_, Database>, data: Settings) -> Res<()> {
    db.lock()?.save_settings(&data)
}
#[tauri::command]
fn list_history(db: State<'_, Database>, data: String) -> Res<Vec<Entry>> {
    db.lock()?.list_history(&data)
}
#[tauri::command]
fn toggle_favorite(db: State<'_, Database>, data: i64) -> Res<bool> {
    db.lock()?.toggle_favorite(data)
}
#[tauri::command]
fn delete_history(db: State<'_, Database>, data: i64) -> Res<()> {
    db.lock()?.delete_history(data)
}
#[tauri::command]
fn clear_history(db: State<'_, Database>) -> Res<()> {
    db.lock()?.clear_history()
}
#[tauri::command]
fn restore_version(db: State<'_, Database>, data: (i64, usize)) -> Res<Entry> {
    db.lock()?.restore_version(data.0, data.1)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(forge_platform::init())
        .manage(Running::default())
        .setup(|app| {
            let path = app.path().app_local_data_dir()?.join("promptforge.sqlite3");
            app.manage(Database(Mutex::new(
                Store::open(&path).map_err(std::io::Error::other)?,
            )));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            generate_prompt,
            refine_prompt,
            cancel_generation,
            copy_text,
            profiles::save_provider,
            profiles::list_models,
            profiles::test_connection,
            list_providers,
            delete_provider,
            get_settings,
            save_settings,
            list_history,
            toggle_favorite,
            restore_version,
            delete_history,
            clear_history
        ])
        .run(tauri::generate_context!())
        .expect("无法启动 PromptForge");
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_current_id_can_cancel() {
        let r = Running::default();
        let t = r.begin("one").unwrap();
        assert!(r.begin("two").is_err());
        r.cancel("old").unwrap();
        assert!(!t.is_cancelled());
        r.cancel("one").unwrap();
        r.cancel("one").unwrap();
        assert!(t.is_cancelled());
        assert!(r.finish().is_err());
        r.begin("two").unwrap();
        r.cancel("one").unwrap();
        r.finish().unwrap();
    }
}
