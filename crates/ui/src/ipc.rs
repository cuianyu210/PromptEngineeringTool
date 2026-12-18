use serde::de::DeserializeOwned;
use serde_json::Value;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/src/ipc.js")]
extern "C" {
    #[wasm_bindgen(catch, js_name = invoke)]
    async fn invoke_js(command: &str, args: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = listenDeltas)]
    pub async fn listen_deltas(callback: &js_sys::Function) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_name = applyTheme)]
    pub fn apply_theme(theme: &str);
    #[wasm_bindgen(js_name = bindShortcuts)]
    pub fn bind_shortcuts(callback: &js_sys::Function);
    #[wasm_bindgen(js_name = revealResult)]
    pub fn reveal_result();
    #[wasm_bindgen(js_name = toEditor)]
    pub fn to_editor();
    #[wasm_bindgen(js_name = scheduleDismiss)]
    pub fn schedule_dismiss(error: bool);
    #[wasm_bindgen(js_name = isNative)]
    pub fn is_native() -> bool;
    #[wasm_bindgen(js_name = confirmAction)]
    pub fn confirm_action(message: &str) -> bool;
    #[wasm_bindgen(js_name = formatDate)]
    pub fn format_date(seconds: f64) -> String;
}

pub async fn call<T: DeserializeOwned>(command: &str, args: Value) -> Result<T, String> {
    let result = invoke_js(command, &args.to_string()).await.map_err(|e| {
        e.as_string()
            .unwrap_or_else(|| "调用失败，请检查桌面服务是否正常运行".into())
    })?;
    serde_json::from_str(&result.as_string().unwrap_or_default())
        .map_err(|e| format!("响应格式错误：{e}"))
}
