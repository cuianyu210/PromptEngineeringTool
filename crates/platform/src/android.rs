use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use tauri::{plugin::PluginHandle, AppHandle, Manager, Wry};
use zeroize::Zeroizing;

use crate::envelope::{self, ANDROID_HEADER};

pub(crate) struct AndroidBridge {
    handle: PluginHandle<Wry>,
    setup_thread: std::thread::ThreadId,
}

impl AndroidBridge {
    pub(crate) fn new(handle: PluginHandle<Wry>) -> Self {
        Self {
            handle,
            setup_thread: std::thread::current().id(),
        }
    }
}

pub(crate) fn require_worker(app: &AppHandle) -> Result<(), String> {
    let bridge = app
        .try_state::<AndroidBridge>()
        .ok_or_else(|| "Android 安全存储插件尚未注册".to_string())?;
    if std::thread::current().id() == bridge.setup_thread {
        return Err("Android 原生调用必须在工作线程执行（使用 spawn_blocking）".into());
    }
    Ok(())
}

#[derive(Serialize)]
struct Request<'a> {
    data: &'a str,
}
#[derive(Deserialize)]
struct Response {
    data: String,
}

fn invoke(app: &AppHandle, command: &str, bytes: &[u8]) -> Result<Vec<u8>, String> {
    require_worker(app)?;
    let bridge = app
        .try_state::<AndroidBridge>()
        .ok_or_else(|| "Android 安全存储插件尚未注册".to_string())?;
    let encoded = Zeroizing::new(STANDARD.encode(bytes));
    let response: Response = bridge
        .handle
        .run_mobile_plugin(command, Request { data: &encoded })
        // Bridge errors may contain arguments: never relay their details to the UI/log.
        .map_err(|_| "Android 凭据操作失败：密文无效或 Keystore 密钥不可用".to_string())?;
    let encoded = Zeroizing::new(response.data);
    let max_encoded = (envelope::MAX_PLAINTEXT_BYTES + 28).div_ceil(3) * 4;
    if encoded.len() > max_encoded {
        return Err("Android 凭据返回数据超过大小限制".into());
    }
    STANDARD
        .decode(encoded.as_bytes())
        .map_err(|_| "Android 凭据返回数据格式无效".to_string())
}

pub(crate) fn protect(app: &AppHandle, plain: &[u8]) -> Result<Vec<u8>, String> {
    envelope::check_plaintext(plain)?;
    envelope::wrap(ANDROID_HEADER, &invoke(app, "protect", plain)?)
}

pub(crate) fn unprotect(app: &AppHandle, cipher: &[u8]) -> Result<Vec<u8>, String> {
    let payload = envelope::unwrap(ANDROID_HEADER, cipher)?;
    let plain = Zeroizing::new(invoke(app, "unprotect", payload)?);
    envelope::check_plaintext(&plain)?;
    Ok(plain.to_vec())
}
