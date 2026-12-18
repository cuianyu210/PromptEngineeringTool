//! HTTP providers for the shared native contract. Errors never contain remote bodies or secrets.
mod protocol;
mod sse;
mod transport;

use forge_core::{Messages, Protocol, Provider, Secrets};
use serde_json::Value;
use std::collections::BTreeSet;
use tokio_util::sync::CancellationToken;

const CANCELLED: &str = "已停止生成";
const TRUNCATED: &str = "输出已达到长度限制，内容可能不完整；请增大最大输出长度后重试";
const INVALID: &str = "服务返回的数据格式不正确或不受支持";
const MAX_BODY: usize = 8 * 1024 * 1024;

/// Validates a profile without building a client, resolving DNS, or making requests.
/// An empty selected model is allowed while setting up discovery; generation requires one.
pub fn validate_profile(p: &Provider, s: &Secrets) -> Result<(), String> {
    if !s.key.is_empty() && s.key.trim().is_empty() {
        return Err("API 密钥不能仅包含空白字符".into());
    }
    if p.base_url.len() > 16_384 || p.path.len() > 16_384 {
        return Err("接口地址或自定义路径过长".into());
    }
    if !(1..=3600).contains(&p.timeout_secs) {
        return Err("请求超时必须在 1 到 3600 秒之间".into());
    }
    if !(1..=1_048_576).contains(&p.max_tokens) {
        return Err("最大输出长度必须在 1 到 1048576 之间".into());
    }
    if p.models.len() > 10_000 {
        return Err("配置的模型数量过多，最多允许 10000 个".into());
    }
    if !p.model.is_empty() {
        protocol::validate_model(p)?;
    }
    let mut candidate = p.clone();
    for model in &p.models {
        candidate.model.clone_from(model);
        protocol::validate_model(&candidate)?;
    }
    transport::headers(p, s)?;
    let base = transport::base_url(p)?;
    // Discovery-only profiles do not yet have a model for the generation URL placeholder.
    if candidate.model.is_empty() {
        candidate.model = "validation-model".into();
    } else if !p.model.is_empty() {
        candidate.model.clone_from(&p.model);
    }
    let generation = transport::endpoint(&candidate, false)?;
    let discovery = transport::endpoint(p, true)?;
    let mut credentials = vec![s.key.as_str()];
    for (name, value) in &s.headers {
        if ["authorization", "x-api-key", "x-goog-api-key"]
            .iter()
            .any(|known| name.eq_ignore_ascii_case(known))
            || name.eq_ignore_ascii_case(p.auth.trim())
        {
            credentials.push(value);
            if name.eq_ignore_ascii_case("authorization") {
                if let Some((scheme, token)) = value.split_once(' ') {
                    if scheme.eq_ignore_ascii_case("bearer") {
                        credentials.push(token);
                    }
                }
            }
        }
    }
    for value in [
        p.base_url.as_str(),
        p.path.as_str(),
        base.as_str(),
        generation.as_str(),
        discovery.as_str(),
    ] {
        if credentials
            .iter()
            .any(|key| transport::contains_url_secret(value, key))
        {
            return Err("接口 URL 不能包含 API 密钥，请使用请求头认证".into());
        }
    }
    Ok(())
}

/// Stream increments are emitted at most once; the returned string is the complete final text.
/// Cancellation drops the in-flight request/body. Already emitted increments are not rolled back.
pub async fn generate(
    p: &Provider,
    s: &Secrets,
    m: &Messages,
    cancel: CancellationToken,
    on_delta: impl Fn(String) + Send + Sync + 'static,
) -> Result<String, String> {
    if cancel.is_cancelled() {
        return Err(CANCELLED.into());
    }
    validate_profile(p, s)?;
    protocol::validate_model(p)?;
    let transport = transport::Transport::new(p, s)?;
    let url = transport::endpoint(p, false)?;
    let body = protocol::request(p, m);
    let mut response = transport.send(url, Some(&body), &cancel).await?;
    if !p.stream {
        let data = transport::read_body(&mut response, &cancel, MAX_BODY).await?;
        let value: Value = serde_json::from_slice(&data).map_err(|_| INVALID.to_string())?;
        let text = protocol::parse_normal(p.protocol, &value)?;
        if cancel.is_cancelled() {
            return Err(CANCELLED.into());
        }
        return Ok(text);
    }
    if !transport::is_sse(&response) {
        return Err("服务未返回 SSE 流，请关闭流式输出或检查接口路径".into());
    }
    let mut decoder = sse::Decoder::default();
    let mut state = protocol::StreamState::new(p.protocol);
    loop {
        let chunk = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(CANCELLED.into()),
            result = response.chunk() => result.map_err(transport::network_error)?,
        };
        let Some(chunk) = chunk else {
            return Err("流式响应意外中断，未收到完成标记；请重试".into());
        };
        for event in decoder.feed(&chunk)? {
            if cancel.is_cancelled() {
                return Err(CANCELLED.into());
            }
            for delta in state.event(&event)? {
                on_delta(delta);
            }
            if state.done() {
                if cancel.is_cancelled() {
                    return Err(CANCELLED.into());
                }
                return state.finish();
            }
        }
    }
}

/// Discovers remote models (including pagination) and adds explicitly configured models.
/// Authentication/network failures are never hidden by the configured list.
pub async fn list_models(p: &Provider, s: &Secrets) -> Result<Vec<String>, String> {
    validate_profile(p, s)?;
    let transport = transport::Transport::new(p, s)?;
    let base = transport::endpoint(p, true)?;
    let cancel = CancellationToken::new();
    let mut models = Vec::new();
    let mut seen = BTreeSet::new();
    let mut cursors = BTreeSet::new();
    let mut url = base.clone();
    for page in 0..20 {
        let mut response = transport.send(url, None, &cancel).await?;
        let bytes = transport::read_body(&mut response, &cancel, MAX_BODY).await?;
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| INVALID.to_string())?;
        if value.get("error").is_some_and(|v| !v.is_null()) {
            return Err("服务拒绝了模型列表请求，请检查权限与配置".into());
        }
        let items = match p.protocol {
            Protocol::Gemini => value.get("models"),
            _ => value.get("data"),
        }
        .and_then(Value::as_array)
        .ok_or_else(|| INVALID.to_string())?;
        for item in items {
            if p.protocol == Protocol::Gemini {
                if let Some(methods) = item
                    .get("supportedGenerationMethods")
                    .and_then(Value::as_array)
                {
                    if !methods
                        .iter()
                        .any(|v| v.as_str() == Some("generateContent"))
                    {
                        continue;
                    }
                }
            }
            let id = if p.protocol == Protocol::Gemini {
                item.get("name")
                    .and_then(Value::as_str)
                    .map(|v| v.strip_prefix("models/").unwrap_or(v))
            } else {
                item.get("id").and_then(Value::as_str)
            };
            if let Some(id) = id.filter(|v| valid_model_label(v)) {
                if seen.insert(id.to_string()) {
                    models.push(id.to_string());
                }
            }
            if models.len() > 10_000 {
                return Err("模型列表过大，请缩小服务端查询范围".into());
            }
        }
        let next = if p.protocol == Protocol::Gemini {
            value
                .get("nextPageToken")
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty())
        } else if value.get("has_more").and_then(Value::as_bool) == Some(true) {
            Some(
                value
                    .get("last_id")
                    .and_then(Value::as_str)
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| INVALID.to_string())?,
            )
        } else {
            None
        };
        let Some(next) = next else {
            for id in p
                .models
                .iter()
                .chain(std::iter::once(&p.model))
                .filter(|v| valid_model_label(v))
            {
                if seen.insert(id.to_string()) {
                    models.push(id.to_string());
                }
            }
            return Ok(models);
        };
        if page == 19 || next.len() > 4096 || !cursors.insert(next.to_string()) {
            return Err("模型列表分页异常，请检查服务端接口".into());
        }
        url = base.clone();
        url.query_pairs_mut().append_pair(
            match p.protocol {
                Protocol::Gemini => "pageToken",
                Protocol::Claude => "after_id",
                _ => "after",
            },
            next,
        );
    }
    unreachable!()
}

fn valid_model_label(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 1024 && !value.chars().any(char::is_control)
}

/// Uses the selected generation route, not the model-list permission, for a real connection test.
pub async fn test_connection(p: &Provider, s: &Secrets) -> Result<String, String> {
    validate_profile(p, s)?;
    let mut test = p.clone();
    if test.model.trim().is_empty() {
        test.model = list_models(p, s)
            .await?
            .into_iter()
            .next()
            .ok_or("服务未返回可用模型，请手动填写模型名称")?;
    }
    test.stream = false;
    test.max_tokens = 16;
    let message = Messages {
        system: "Reply briefly.".into(),
        user: "Reply OK.".into(),
    };
    match generate(&test, s, &message, CancellationToken::new(), |_| {}).await {
        Ok(_) => Ok("连接成功，模型接口可用".into()),
        Err(error) if error == TRUNCATED => Ok("连接成功，测试输出达到长度限制".into()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests;
