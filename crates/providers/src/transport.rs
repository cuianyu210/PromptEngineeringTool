use crate::{CANCELLED, INVALID};
use forge_core::{Protocol, Provider, Secrets};
use reqwest::{
    header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, CONTENT_TYPE},
    Client, Response, Url,
};
use serde_json::Value;
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

pub(crate) struct Transport {
    client: Client,
    headers: HeaderMap,
}

impl Transport {
    pub(crate) fn new(p: &Provider, secrets: &Secrets) -> Result<Self, String> {
        let base = base_url(p)?;
        let mut builder = Client::builder()
            .use_rustls_tls()
            .min_tls_version(reqwest::tls::Version::TLS_1_2)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(if p.timeout_secs == 0 {
                90
            } else {
                p.timeout_secs.min(3600)
            }));
        // Do not let a hosts-file or resolver override turn the HTTP testing exception remote.
        if base.host_str() == Some("localhost") {
            builder = builder.resolve(
                "localhost",
                SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            );
        }
        let client = builder
            .build()
            .map_err(|_| "无法初始化安全 HTTP 客户端".to_string())?;
        Ok(Self {
            client,
            headers: headers(p, secrets)?,
        })
    }

    pub(crate) async fn send(
        &self,
        url: Url,
        body: Option<&Value>,
        cancel: &CancellationToken,
    ) -> Result<Response, String> {
        let mut request = if body.is_some() {
            self.client.post(url)
        } else {
            self.client.get(url)
        };
        request = request
            .headers(self.headers.clone())
            .header(ACCEPT, "application/json, text/event-stream");
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(CANCELLED.into()),
            result = request.send() => result.map_err(network_error)?,
        };
        if !response.status().is_success() {
            return Err(status_error(response.status().as_u16()));
        }
        Ok(response)
    }
}

pub(crate) fn network_error(error: reqwest::Error) -> String {
    // reqwest Display/Debug may include URLs and keys. Only classify, never stringify it.
    if error.is_timeout() {
        "请求超时，请检查网络或增大超时时间"
    } else if error.is_connect() {
        "无法连接服务，请检查网络、地址和 TLS 证书"
    } else if error.is_body() || error.is_decode() {
        "读取服务响应失败，连接可能已中断"
    } else {
        "HTTP 请求失败，请检查网络与接口配置"
    }
    .into()
}

fn status_error(status: u16) -> String {
    let description = match status {
        300..=399 => "服务返回重定向；为防止凭据跨域泄露已拒绝跟随，请直接配置最终接口地址",
        400 | 422 => "请求参数不被服务接受，请检查模型、协议和输出长度",
        401 => "认证失败，请检查 API 密钥及认证方式",
        403 => "访问被拒绝，请检查密钥权限和模型访问权限",
        404 | 405 => "接口不存在或不支持该请求，请检查协议和自定义路径",
        408 | 504 => "服务处理超时，请稍后重试",
        413 => "请求内容过大，请缩短输入",
        429 => "请求过于频繁或额度不足，请稍后重试并检查额度",
        500..=599 => "服务暂时不可用，请稍后重试",
        _ => "服务拒绝请求，请检查配置",
    };
    format!("{description}（HTTP {status}）")
}

pub(crate) async fn read_body(
    response: &mut Response,
    cancel: &CancellationToken,
    limit: usize,
) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    loop {
        let chunk = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(CANCELLED.into()),
            result = response.chunk() => result.map_err(network_error)?,
        };
        let Some(chunk) = chunk else {
            return Ok(bytes);
        };
        if bytes.len().saturating_add(chunk.len()) > limit {
            return Err("服务响应过大，已停止读取".into());
        }
        bytes.extend_from_slice(&chunk);
    }
}

pub(crate) fn is_sse(response: &Response) -> bool {
    response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(';').next())
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("text/event-stream"))
}

fn forbidden_header(name: &str) -> bool {
    name.starts_with("proxy-")
        || matches!(
            name,
            "host"
                | "content-length"
                | "transfer-encoding"
                | "connection"
                | "upgrade"
                | "te"
                | "trailer"
                | "expect"
                | "cookie"
                | "referer"
                | "origin"
                | "forwarded"
                | "x-forwarded-host"
                | "x-forwarded-proto"
        )
}

fn sensitive_value(value: &str) -> Result<HeaderValue, String> {
    let mut header = HeaderValue::from_str(value)
        .map_err(|_| "认证信息或自定义请求头包含非法字符".to_string())?;
    header.set_sensitive(true);
    Ok(header)
}

pub(crate) fn headers(p: &Provider, s: &Secrets) -> Result<HeaderMap, String> {
    let mut headers = HeaderMap::new();
    for (key, value) in &s.headers {
        let name = HeaderName::from_bytes(key.as_bytes())
            .map_err(|_| "自定义请求头名称不合法".to_string())?;
        if forbidden_header(name.as_str()) {
            return Err("自定义请求头不能覆盖连接、路由或代理安全字段".into());
        }
        if headers.contains_key(&name) {
            return Err("自定义请求头名称重复（不区分大小写）".into());
        }
        headers.insert(name, sensitive_value(value)?);
    }
    let auth = p.auth.trim();
    let auth = if auth.is_empty() || auth.eq_ignore_ascii_case("auto") {
        match p.protocol {
            Protocol::Claude => "x-api-key",
            Protocol::Gemini => "x-goog-api-key",
            _ => "bearer",
        }
    } else {
        auth
    };
    if !s.key.is_empty() {
        if auth.eq_ignore_ascii_case("bearer") {
            headers.insert(
                reqwest::header::AUTHORIZATION,
                sensitive_value(&format!("Bearer {}", s.key))?,
            );
        } else {
            let name = HeaderName::from_bytes(auth.as_bytes())
                .map_err(|_| "认证请求头名称不合法".to_string())?;
            if forbidden_header(name.as_str()) || name == CONTENT_TYPE || name == ACCEPT {
                return Err("认证方式不能使用连接、路由或内容类型字段".into());
            }
            headers.insert(name, sensitive_value(&s.key)?);
        }
    } else if !auth.eq_ignore_ascii_case("bearer") {
        let name = HeaderName::from_bytes(auth.as_bytes())
            .map_err(|_| "认证请求头名称不合法".to_string())?;
        if forbidden_header(name.as_str()) || name == CONTENT_TYPE || name == ACCEPT {
            return Err("认证方式不合法".into());
        }
    }
    if p.protocol == Protocol::Claude && !headers.contains_key("anthropic-version") {
        headers.insert("anthropic-version", HeaderValue::from_static("2023-06-01"));
    }
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    Ok(headers)
}

fn validate_url(url: &Url) -> Result<(), String> {
    if url.port() == Some(0) {
        return Err("接口端口必须在 1 到 65535 之间".into());
    }
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        return Err("接口地址不能包含用户名、密码或片段".into());
    }
    let host = url.host_str().ok_or("接口地址缺少有效主机名")?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let loopback = host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|v| v.is_loopback());
    if url.scheme() != "https" && !(url.scheme() == "http" && loopback) {
        return Err("接口必须使用 HTTPS；仅回环地址允许 HTTP 测试".into());
    }
    for (key, _) in url.query_pairs() {
        if matches!(
            key.to_ascii_lowercase().as_str(),
            "key" | "api_key" | "apikey" | "api-key" | "token" | "access_token" | "authorization"
        ) {
            return Err("密钥不能放在接口 URL 中，请使用请求头认证".into());
        }
    }
    Ok(())
}

fn suspicious_path(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    value.contains('\\')
        || value.chars().any(char::is_control)
        || lower.contains("%2f")
        || lower.contains("%5c")
        || lower.contains("%2e")
        || value
            .split(['/', '?', '#'])
            .any(|part| part == "." || part == "..")
}

/// Decode URL escapes for comparison only; never include a decoded value in an error.
pub(crate) fn contains_url_secret(value: &str, key: &str) -> bool {
    if key.is_empty() {
        return false;
    }
    if value.contains(key) {
        return true;
    }
    let mut decoded = Vec::with_capacity(value.len());
    let mut bytes = value.as_bytes().iter().copied().peekable();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let mut lookahead = bytes.clone();
            if let (Some(a), Some(b)) = (lookahead.next(), lookahead.next()) {
                if let (Some(a), Some(b)) = ((a as char).to_digit(16), (b as char).to_digit(16)) {
                    decoded.push((a * 16 + b) as u8);
                    bytes = lookahead;
                    continue;
                }
            }
        }
        decoded.push(if byte == b'+' { b' ' } else { byte });
    }
    decoded
        .windows(key.len())
        .any(|part| part == key.as_bytes())
}

pub(crate) fn base_url(p: &Provider) -> Result<Url, String> {
    let raw = p.base_url.trim();
    let default = match p.protocol {
        Protocol::Chat | Protocol::Responses => "https://api.openai.com/v1",
        Protocol::Claude => "https://api.anthropic.com/v1",
        Protocol::Gemini => "https://generativelanguage.googleapis.com/v1beta",
    };
    let raw = if raw.is_empty() {
        default.to_string()
    } else if raw.contains("://") {
        raw.to_string()
    } else {
        format!("https://{raw}")
    };
    if suspicious_path(&raw) {
        return Err("接口地址包含不安全的路径字符".into());
    }
    let url = Url::parse(&raw).map_err(|_| "接口基础地址格式不正确".to_string())?;
    validate_url(&url)?;
    if url.query().is_some() {
        return Err("基础地址不能包含查询参数，请将参数放在自定义路径中".into());
    }
    Ok(url)
}

fn default_path(protocol: Protocol, stream: bool, model: &str) -> String {
    match protocol {
        Protocol::Chat => "chat/completions".into(),
        Protocol::Responses => "responses".into(),
        Protocol::Claude => "messages".into(),
        Protocol::Gemini => format!(
            "models/{}:{}",
            model.strip_prefix("models/").unwrap_or(model),
            if stream {
                "streamGenerateContent"
            } else {
                "generateContent"
            }
        ),
    }
}

fn root_path(base: &Url) -> String {
    let path = base.path().trim_matches('/');
    for suffix in ["/chat/completions", "/responses", "/messages"] {
        if let Some(prefix) = path.strip_suffix(suffix) {
            return prefix.to_string();
        }
    }
    if matches!(path, "chat/completions" | "responses" | "messages") {
        return String::new();
    }
    if let Some((prefix, rest)) = path.rsplit_once("/models/") {
        if rest.contains(":generateContent") || rest.contains(":streamGenerateContent") {
            return prefix.to_string();
        }
    }
    if path.starts_with("models/")
        && (path.contains(":generateContent") || path.contains(":streamGenerateContent"))
    {
        return String::new();
    }
    if let Some(prefix) = path.strip_suffix("/models") {
        return prefix.to_string();
    }
    if path == "models" {
        return String::new();
    }
    path.to_string()
}

fn join_path(root: &str, tail: &str) -> String {
    let root: Vec<_> = root.split('/').filter(|s| !s.is_empty()).collect();
    let tail: Vec<_> = tail.split('/').filter(|s| !s.is_empty()).collect();
    let overlap = (0..=root.len().min(tail.len()))
        .rev()
        .find(|n| root[root.len() - n..] == tail[..*n])
        .unwrap_or(0);
    format!(
        "/{}",
        root.into_iter()
            .chain(tail.into_iter().skip(overlap))
            .collect::<Vec<_>>()
            .join("/")
    )
}

/// Paths are appended to the API prefix, with overlapping segments deduplicated.
/// An absolute override is accepted only for the exact same scheme, host and effective port.
pub(crate) fn endpoint(p: &Provider, models: bool) -> Result<Url, String> {
    let base = base_url(p)?;
    let mut url = base.clone();
    let mut root = root_path(&base);
    let custom = p.path.trim();
    let default = default_path(p.protocol, p.stream, &p.model);
    if root.is_empty() && (models || custom.is_empty()) {
        root = if p.protocol == Protocol::Gemini {
            "v1beta"
        } else {
            "v1"
        }
        .into();
    }
    if models {
        url.set_path(&join_path(&root, "models"));
    } else if custom.is_empty() {
        url.set_path(&join_path(&root, &default));
    } else {
        if custom.contains("{model}") {
            crate::protocol::validate_model(p)?;
        }
        let model = p.model.strip_prefix("models/").unwrap_or(&p.model);
        let mut encoded =
            Url::parse("https://placeholder.invalid/").map_err(|_| INVALID.to_string())?;
        encoded
            .path_segments_mut()
            .map_err(|_| INVALID.to_string())?
            .clear()
            .push(model);
        let custom = custom.replace("{model}", encoded.path().trim_start_matches('/'));
        if suspicious_path(&custom) || custom.starts_with("//") {
            return Err("自定义接口路径不安全".into());
        }
        if custom.contains("://") {
            let candidate =
                Url::parse(&custom).map_err(|_| "自定义接口地址格式不正确".to_string())?;
            validate_url(&candidate)?;
            if candidate.origin() != base.origin() {
                return Err("自定义接口必须与基础地址同源，禁止跨域发送认证信息".into());
            }
            url = candidate;
        } else {
            if custom.contains('#') {
                return Err("自定义接口路径不能包含片段".into());
            }
            let (path, query) = custom
                .split_once('?')
                .map_or((custom.as_str(), None), |(p, q)| (p, Some(q)));
            url.set_path(&join_path(&root, path));
            url.set_query(query);
        }
    }
    if !models && p.protocol == Protocol::Gemini {
        let path = url
            .path()
            .replace(":streamGenerateContent", ":generateContent");
        url.set_path(&if p.stream {
            path.replace(":generateContent", ":streamGenerateContent")
        } else {
            path
        });
        if p.stream {
            let pairs: Vec<(String, String)> = url
                .query_pairs()
                .filter(|(k, _)| k != "alt")
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            url.set_query(None);
            url.query_pairs_mut()
                .extend_pairs(pairs)
                .append_pair("alt", "sse");
        }
    }
    validate_url(&url)?;
    Ok(url)
}
