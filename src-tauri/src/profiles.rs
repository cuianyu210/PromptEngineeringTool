//! Credentials are write-only across IPC. Bind each encrypted envelope to the
//! original route, so a changed profile cannot redirect existing credentials.
use crate::{Database, Res};
use forge_core::{ProfileInput, Protocol, Provider, Secrets};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use zeroize::Zeroizing;

#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct Route {
    id: String,
    base_url: String,
    path: String,
    protocol: Protocol,
    auth: String,
}
impl From<&Provider> for Route {
    fn from(p: &Provider) -> Self {
        Self {
            id: p.id.clone(),
            base_url: p.base_url.clone(),
            path: p.path.clone(),
            protocol: p.protocol,
            auth: p.auth.clone(),
        }
    }
}
const REENTER: &str = "连接地址、协议或认证方式已变化，请重新输入 Key 和附加请求头";
const UNLOCK: &str = "无法解密凭据，请重新填写 Key 和附加请求头后保存";
fn decode(app: &AppHandle, p: &Provider, blob: &[u8]) -> Res<Secrets> {
    let plain = Zeroizing::new(forge_platform::unprotect(app, blob).map_err(|_| UNLOCK)?);
    let (bound, secrets): (Route, Secrets) = serde_json::from_slice(&plain).map_err(|_| UNLOCK)?;
    if bound != Route::from(p) {
        return Err(REENTER.into());
    }
    Ok(secrets)
}
fn resolve(app: &AppHandle, input: ProfileInput) -> Res<(Provider, Secrets)> {
    let p = input.provider;
    if p.base_url.trim().is_empty() {
        return Err("请填写中转站 Base URL".into());
    }
    let secrets = match input.secrets {
        Some(s) => s,
        None if p.id.is_empty() => return Err("请填写连接凭据".into()),
        None => {
            let (old, blob) = app.state::<Database>().lock()?.get_provider(&p.id)?;
            if Route::from(&old) != Route::from(&p) {
                return Err(REENTER.into());
            }
            decode(app, &p, &blob)?
        }
    };
    guard_metadata(&p, &secrets)?;
    Ok((p, secrets))
}
// A relay may echo a submitted credential as a model ID. Never save it as
// public profile data or send it back to the webview.
fn guard_metadata(p: &Provider, s: &Secrets) -> Res<()> {
    let leaked = [&p.name, &p.model, &p.id, &p.auth]
        .into_iter()
        .chain(p.models.iter())
        .any(|field| {
            !s.key.is_empty() && (field == &s.key || (s.key.len() >= 8 && field.contains(&s.key)))
        });
    if leaked {
        return Err("公开配置字段或模型名包含密钥，请检查配置".into());
    }
    Ok(())
}
pub(crate) fn load(app: &AppHandle, id: &str) -> Res<(Provider, Secrets)> {
    let (p, blob) = app.state::<Database>().lock()?.get_provider(id)?;
    let s = decode(app, &p, &blob)?;
    Ok((p, s))
}
fn save(app: &AppHandle, data: ProfileInput) -> Res<Provider> {
    let (mut p, s) = resolve(app, data)?;
    if p.name.trim().is_empty() {
        return Err("请填写配置名称".into());
    }
    if p.id.is_empty() {
        p.id = uuid::Uuid::new_v4().to_string()
    }
    p.has_key = !s.key.is_empty() || !s.headers.is_empty();
    forge_providers::validate_profile(&p, &s)?;
    let payload =
        Zeroizing::new(serde_json::to_vec(&(Route::from(&p), &s)).map_err(|_| "凭据编码失败")?);
    let cipher = forge_platform::protect(app, &payload)?;
    app.state::<Database>().lock()?.save_provider(&p, &cipher)?;
    Ok(p)
}
#[tauri::command]
pub async fn save_provider(app: AppHandle, data: ProfileInput) -> Res<Provider> {
    crate::worker(move || save(&app, data)).await
}
#[tauri::command]
pub async fn list_models(app: AppHandle, data: ProfileInput) -> Res<Vec<String>> {
    let (p, s) = crate::worker(move || resolve(&app, data)).await?;
    let mut result = p.clone();
    result.models = forge_providers::list_models(&p, &s).await?;
    guard_metadata(&result, &s)?;
    Ok(result.models)
}
#[tauri::command]
pub async fn test_connection(app: AppHandle, data: ProfileInput) -> Res<String> {
    let (p, s) = crate::worker(move || resolve(&app, data)).await?;
    forge_providers::test_connection(&p, &s).await
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn key_echo_is_not_a_model_name() {
        let s = Secrets {
            key: "sample-local-credential".into(),
            ..Default::default()
        };
        let mut p = Provider::default();
        assert!(guard_metadata(&p, &s).is_ok());
        p.models.push(format!("model-{}", s.key));
        let err = guard_metadata(&p, &s).unwrap_err();
        assert!(!err.contains(&s.key));
    }
    #[test]
    fn credentials_bound_to_destination_not_model() {
        let mut p = Provider {
            base_url: "https://example.net/v1".into(),
            ..Default::default()
        };
        let route = Route::from(&p);
        p.model = "new".into();
        assert_eq!(route, Route::from(&p));
        p.base_url = "https://elsewhere.example/v1".into();
        assert_ne!(route, Route::from(&p));
        p.base_url = route.base_url.clone();
        p.path = "/other".into();
        assert_ne!(route, Route::from(&p));
    }
}
