Native Tauri IPC: command arguments exactly {data: T} for one input, {} for none. Promise rejects with Chinese string. window.__TAURI__.core.invoke and event.listen available. serde snake_case fields, PascalCase enums. Event `prompt-delta` payload Delta (increment only); command Promise is ONLY terminal result, use returned full text. Concurrency 1 in UI, unique request_id from UI. No secrets returned.
generate_prompt, refine_prompt: PromptRequest -> Generated (same backend, use refine for edits). Complete means fill useful omissions without inventing facts; missing critical info may use clearly marked placeholders. Optional user clarification can be handled via instruction.
cancel_generation: String (request_id) -> ()
list_providers: () -> Vec<Provider>
save_provider: ProfileInput -> Provider (blank id=new; remember credentials only if base_url, protocol and auth/path unchanged; when secrets Some replace key AND extra headers, otherwise preserve both)
test_connection: ProfileInput -> String
list_models: ProfileInput -> Vec<String>
delete_provider: String (id) -> ()
get_settings: () -> Settings; save_settings: Settings -> () (theme system/light/dark)
list_history: String (query, empty for all) -> Vec<Entry> newest first; Entry.updated_at Unix seconds; versions ordered oldest to newest includes current
restore_version: (i64,usize) JSON [id,index] -> Entry (appends restored version)
toggle_favorite: i64 -> bool (new value)
delete_history: i64 -> (); clear_history: () -> () (keeps favorites)
copy_text: String -> ()
Native Rust module contracts (all errors String):
forge_prompt_engine::build(req:&PromptRequest)->Result<Messages,String>
forge_providers::generate(p:&Provider,s:&Secrets,m:&Messages,cancel:tokio_util::sync::CancellationToken,on_delta:impl Fn(String)+Send+Sync+'static)->async Result<String,String>; list_models(p:&Provider,s:&Secrets)->async Result<Vec<String>,String>; test_connection(p:&Provider,s:&Secrets)->async Result<String,String>
forge_storage::Store::open(path:&std::path::Path)->Result<Self,String>; all instance methods &self -> Result<T,String>: save_provider(&Provider,&[u8])->(), list_providers()->Vec<Provider>, get_provider(&str)->(Provider,Vec<u8>), delete_provider(&str)->(), get_settings()->Settings, save_settings(&Settings)->(), save_entry(Option<i64>,&str,&str)->Entry, list_history(&str)->Vec<Entry>, restore_version(i64,usize)->Entry, toggle_favorite(i64)->bool, delete_history(i64)->(), clear_history()->(). Native host assigns profile ID. Store must be Send, host wraps in Mutex. Host checks history enabled.
forge_platform::init()->tauri::plugin::TauriPlugin<tauri::Wry>; protect(app:&tauri::AppHandle,plain:&[u8])->Result<Vec<u8>,String>; unprotect(app:&tauri::AppHandle,cipher:&[u8])->Result<Vec<u8>,String>; copy_text(app:&tauri::AppHandle,text:&str)->Result<(),String>. Host registers tauri_plugin_clipboard_manager::init() separately if needed.
