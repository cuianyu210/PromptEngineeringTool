//! Native credential protection and clipboard integration for PromptForge.
//!
//! Register both `forge_platform::init()` and
//! `tauri_plugin_clipboard_manager::init()` in the host. On Android call the
//! synchronous functions from a worker (e.g. `spawn_blocking`), never the UI thread.

#[cfg(target_os = "android")]
mod android;
mod envelope;
#[cfg(target_os = "windows")]
mod windows;

use tauri::{plugin::TauriPlugin, AppHandle, Manager, Wry};

pub use envelope::MAX_PLAINTEXT_BYTES;

const NATIVE_ONLY: &str = "凭据保护仅允许由原生应用调用";

fn deny_webview_crypto<R: tauri::Runtime>(invoke: tauri::ipc::Invoke<R>) -> bool {
    // Returning false would allow Tauri's Android command fallback.
    invoke.resolver.reject(NATIVE_ONLY);
    true
}

/// Registers the native bridge; deliberately exposes no WebView crypto commands.
pub fn init() -> TauriPlugin<Wry> {
    tauri::plugin::Builder::new("forge-platform")
        .invoke_handler(deny_webview_crypto)
        .setup(|_app, _api| {
            #[cfg(target_os = "android")]
            {
                let handle = _api.register_android_plugin(
                    "com.promptforge.app.platform",
                    "ForgePlatformPlugin",
                )?;
                _app.manage(android::AndroidBridge::new(handle));
            }
            Ok(())
        })
        .build()
}

/// Protects bytes using current-user DPAPI or this app's Android Keystore key.
/// No plaintext, portable-key, or unsupported-platform fallback exists.
pub fn protect(_app: &AppHandle, plain: &[u8]) -> Result<Vec<u8>, String> {
    envelope::check_plaintext(plain)?;
    #[cfg(target_os = "windows")]
    {
        windows::protect(plain)
    }
    #[cfg(target_os = "android")]
    {
        android::protect(_app, plain)
    }
    #[cfg(not(any(target_os = "windows", target_os = "android")))]
    {
        Err("当前平台不支持安全凭据保护".into())
    }
}

/// Authenticates and decrypts an envelope; corruption is always an error.
pub fn unprotect(_app: &AppHandle, cipher: &[u8]) -> Result<Vec<u8>, String> {
    #[cfg(target_os = "windows")]
    {
        windows::unprotect(cipher)
    }
    #[cfg(target_os = "android")]
    {
        android::unprotect(_app, cipher)
    }
    #[cfg(not(any(target_os = "windows", target_os = "android")))]
    {
        let _ = cipher;
        Err("当前平台不支持安全凭据保护".into())
    }
}

/// Copies user-requested text through the host's native clipboard plugin.
pub fn copy_text(app: &AppHandle, text: &str) -> Result<(), String> {
    #[cfg(target_os = "android")]
    android::require_worker(app)?;
    copy_text_native(app, text)
}

fn copy_text_native<R: tauri::Runtime>(app: &AppHandle<R>, text: &str) -> Result<(), String> {
    // ClipboardExt::clipboard() panics if the host forgot registration.
    let clipboard = app
        .try_state::<tauri_plugin_clipboard_manager::Clipboard<R>>()
        .ok_or_else(|| "原生剪贴板插件尚未注册".to_string())?;
    clipboard
        .write_text(text)
        .map_err(|_| "无法写入系统剪贴板".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::test::{mock_builder, mock_context, noop_assets};

    #[test]
    fn public_signatures_match_core_contract() {
        let _: fn() -> TauriPlugin<Wry> = init;
        let _: fn(&AppHandle, &[u8]) -> Result<Vec<u8>, String> = protect;
        let _: fn(&AppHandle, &[u8]) -> Result<Vec<u8>, String> = unprotect;
        let _: fn(&AppHandle, &str) -> Result<(), String> = copy_text;
    }

    #[test]
    fn missing_clipboard_registration_returns_error_not_panic() {
        let app = mock_builder().build(mock_context(noop_assets())).unwrap();
        assert_eq!(
            copy_text_native(app.handle(), "text").unwrap_err(),
            "原生剪贴板插件尚未注册"
        );
    }

    #[test]
    fn webview_cannot_invoke_native_crypto_even_without_acl() {
        let app = mock_builder()
            // Host routing avoids plugin ACL so the deny-handler itself is tested.
            .invoke_handler(deny_webview_crypto)
            .build(mock_context(noop_assets()))
            .unwrap();
        let view = tauri::WebviewWindowBuilder::new(&app, "test", Default::default())
            .build()
            .unwrap();
        for command in ["protect", "unprotect", "unknown"] {
            tauri::test::assert_ipc_response(
                &view,
                tauri::webview::InvokeRequest {
                    cmd: command.to_string(),
                    callback: tauri::ipc::CallbackFn(0),
                    error: tauri::ipc::CallbackFn(1),
                    url: "http://tauri.localhost".parse().unwrap(),
                    body: Default::default(),
                    headers: Default::default(),
                    invoke_key: tauri::test::INVOKE_KEY.to_string(),
                },
                Err(NATIVE_ONLY),
            );
        }
    }
}
