use crate::{sse::Event, INVALID, MAX_BODY, TRUNCATED};
use forge_core::{Messages, Protocol, Provider};
use serde_json::{json, Value};

pub(crate) fn validate_model(p: &Provider) -> Result<(), String> {
    let model = p.model.as_str();
    if model.trim().is_empty()
        || model != model.trim()
        || model.len() > 1024
        || model.chars().any(char::is_control)
    {
        return Err("请填写有效的模型名称".into());
    }
    if p.protocol == Protocol::Gemini {
        let model = model.strip_prefix("models/").unwrap_or(model);
        if model.is_empty()
            || matches!(model, "." | "..")
            || !model
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err("Gemini 模型名称包含非法路径字符".into());
        }
    }
    Ok(())
}

pub(crate) fn request(p: &Provider, m: &Messages) -> Value {
    let tokens = if p.max_tokens == 0 {
        2048
    } else {
        p.max_tokens
    };
    match p.protocol {
        Protocol::Chat => {
            let mut messages = Vec::new();
            if !m.system.is_empty() {
                messages.push(json!({"role":"system", "content":m.system}));
            }
            messages.push(json!({"role":"user", "content":m.user}));
            json!({"model":p.model, "messages":messages, "max_tokens":tokens, "stream":p.stream})
        }
        Protocol::Responses => {
            let mut value = json!({"model":p.model, "input":[{"role":"user", "content":m.user}], "max_output_tokens":tokens, "stream":p.stream});
            if !m.system.is_empty() {
                value["instructions"] = json!(m.system);
            }
            value
        }
        Protocol::Claude => {
            let mut value = json!({"model":p.model, "messages":[{"role":"user", "content":m.user}], "max_tokens":tokens, "stream":p.stream});
            if !m.system.is_empty() {
                value["system"] = json!(m.system);
            }
            value
        }
        Protocol::Gemini => {
            let mut value = json!({"contents":[{"role":"user", "parts":[{"text":m.user}]}], "generationConfig":{"maxOutputTokens":tokens}});
            if !m.system.is_empty() {
                value["systemInstruction"] = json!({"parts":[{"text":m.system}]});
            }
            value
        }
    }
}

fn remote_error(value: &Value) -> Result<(), String> {
    if value.get("error").is_some_and(|v| !v.is_null()) {
        return Err("服务返回错误，请检查模型、认证权限和额度后重试".into());
    }
    Ok(())
}

fn reason(protocol: Protocol, value: Option<&str>) -> Result<(), String> {
    match (protocol, value) {
        (Protocol::Chat, Some("stop"))
        | (Protocol::Claude, Some("end_turn" | "stop_sequence"))
        | (Protocol::Gemini, Some("STOP")) => Ok(()),
        (
            _,
            Some(
                "length"
                | "max_tokens"
                | "MAX_TOKENS"
                | "max_output_tokens"
                | "model_context_window_exceeded",
            ),
        ) => Err(TRUNCATED.into()),
        (
            _,
            Some(
                "content_filter" | "refusal" | "SAFETY" | "RECITATION" | "BLOCKLIST"
                | "PROHIBITED_CONTENT" | "SPII" | "IMAGE_SAFETY",
            ),
        ) => Err("模型未生成可用文本，内容被服务端安全规则拦截".into()),
        (
            _,
            Some(
                "tool_calls"
                | "function_call"
                | "tool_use"
                | "pause_turn"
                | "MALFORMED_FUNCTION_CALL"
                | "UNEXPECTED_TOOL_CALL",
            ),
        ) => Err("模型要求工具调用或继续会话，当前文本接口不支持此结果".into()),
        _ => Err("服务响应缺少有效完成标记，内容可能不完整".into()),
    }
}

fn response_status(value: &Value) -> Result<(), String> {
    remote_error(value)?;
    match value.get("status").and_then(Value::as_str) {
        Some("completed") => Ok(()),
        Some("incomplete") => reason(
            Protocol::Responses,
            value
                .pointer("/incomplete_details/reason")
                .and_then(Value::as_str),
        ),
        Some("cancelled") => Err("服务端已取消生成".into()),
        Some("failed") => Err("服务端生成失败，请稍后重试".into()),
        _ => Err("服务响应尚未完成，内容可能不完整".into()),
    }
}

fn first_candidate<'a>(value: &'a Value, key: &str) -> Result<&'a Value, String> {
    let values = value
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| INVALID.to_string())?;
    values
        .iter()
        .find(|v| v.get("index").and_then(Value::as_u64) == Some(0))
        .or_else(|| values.iter().find(|v| v.get("index").is_none()))
        .ok_or_else(|| INVALID.to_string())
}

fn content_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter(|p| {
                matches!(
                    p.get("type").and_then(Value::as_str),
                    Some("text" | "output_text") | None
                )
            })
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect(),
        _ => String::new(),
    }
}

fn responses_text(value: &Value) -> String {
    if let Some(text) = value.get("output_text").and_then(Value::as_str) {
        return text.into();
    }
    value
        .get("output")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter(|item| item.get("type").and_then(Value::as_str) == Some("message"))
                .map(|item| content_text(item.get("content")))
                .collect()
        })
        .unwrap_or_default()
}

fn gemini_text(candidate: &Value) -> String {
    candidate
        .pointer("/content/parts")
        .and_then(Value::as_array)
        .map(|parts| {
            parts
                .iter()
                .filter(|p| p.get("thought").and_then(Value::as_bool) != Some(true))
                .filter_map(|p| p.get("text").and_then(Value::as_str))
                .collect()
        })
        .unwrap_or_default()
}

fn gemini_blocked(value: &Value) -> Result<(), String> {
    if value
        .pointer("/promptFeedback/blockReason")
        .and_then(Value::as_str)
        .is_some_and(|s| s != "BLOCK_REASON_UNSPECIFIED")
    {
        return Err("输入被服务端安全规则拦截，未生成可用文本".into());
    }
    Ok(())
}

fn useful(text: String) -> Result<String, String> {
    if text.trim().is_empty() {
        Err("服务未返回可用文本，请检查模型或稍后重试".into())
    } else if text.len() > MAX_BODY {
        Err("模型输出过大，已停止读取".into())
    } else {
        Ok(text)
    }
}

pub(crate) fn parse_normal(protocol: Protocol, value: &Value) -> Result<String, String> {
    remote_error(value)?;
    let text = match protocol {
        Protocol::Chat => {
            let choice = first_candidate(value, "choices")?;
            reason(
                protocol,
                choice.get("finish_reason").and_then(Value::as_str),
            )?;
            content_text(choice.pointer("/message/content"))
        }
        Protocol::Responses => {
            response_status(value)?;
            responses_text(value)
        }
        Protocol::Claude => {
            reason(protocol, value.get("stop_reason").and_then(Value::as_str))?;
            content_text(value.get("content"))
        }
        Protocol::Gemini => {
            gemini_blocked(value)?;
            let candidate = first_candidate(value, "candidates")?;
            reason(
                protocol,
                candidate.get("finishReason").and_then(Value::as_str),
            )?;
            gemini_text(candidate)
        }
    };
    useful(text)
}

pub(crate) struct StreamState {
    protocol: Protocol,
    text: String,
    done: bool,
    stop_seen: bool,
}

impl StreamState {
    pub(crate) fn new(protocol: Protocol) -> Self {
        Self {
            protocol,
            text: String::new(),
            done: false,
            stop_seen: false,
        }
    }
    pub(crate) fn done(&self) -> bool {
        self.done
    }
    pub(crate) fn finish(self) -> Result<String, String> {
        useful(self.text)
    }

    fn append(&mut self, text: &str, deltas: &mut Vec<String>) -> Result<(), String> {
        if !text.is_empty() {
            if self.text.len().saturating_add(text.len()) > MAX_BODY {
                return Err("模型输出过大，已停止读取".into());
            }
            self.text.push_str(text);
            deltas.push(text.to_string());
        }
        Ok(())
    }

    fn snapshot(&mut self, full: &str, deltas: &mut Vec<String>) -> Result<(), String> {
        if full.is_empty() {
            return Ok(());
        }
        let remaining = full
            .strip_prefix(&self.text)
            .ok_or("服务端最终文本与流式片段不一致，请重试")?
            .to_string();
        self.append(&remaining, deltas)
    }

    pub(crate) fn event(&mut self, event: &Event) -> Result<Vec<String>, String> {
        let mut deltas = Vec::new();
        if self.done {
            return Ok(deltas);
        }
        if event.name == "error" {
            return Err("流式服务返回错误，请检查模型、权限与额度后重试".into());
        }
        if event.data.trim() == "[DONE]" {
            if self.protocol != Protocol::Chat {
                return Err("流式协议的完成标记不匹配".into());
            }
            self.done = true;
            return Ok(deltas);
        }
        if event.data.trim().is_empty()
            || (self.protocol == Protocol::Claude && event.name == "ping")
        {
            return Ok(deltas);
        }
        let value: Value = serde_json::from_str(&event.data).map_err(|_| INVALID.to_string())?;
        remote_error(&value)?;
        match self.protocol {
            Protocol::Chat => {
                if value
                    .get("choices")
                    .and_then(Value::as_array)
                    .is_some_and(Vec::is_empty)
                {
                    return Ok(deltas);
                }
                let choice = first_candidate(&value, "choices")?;
                self.append(&content_text(choice.pointer("/delta/content")), &mut deltas)?;
                if let Some(stop) = choice.get("finish_reason").and_then(Value::as_str) {
                    reason(self.protocol, Some(stop))?;
                    self.stop_seen = true;
                }
            }
            Protocol::Responses => {
                let kind = value
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or(&event.name);
                match kind {
                    "response.output_text.delta" => {
                        self.append(
                            value
                                .get("delta")
                                .and_then(Value::as_str)
                                .ok_or_else(|| INVALID.to_string())?,
                            &mut deltas,
                        )?;
                    }
                    "response.completed" => {
                        let response = value.get("response").ok_or_else(|| INVALID.to_string())?;
                        response_status(response)?;
                        self.snapshot(&responses_text(response), &mut deltas)?;
                        self.done = true;
                    }
                    "response.incomplete" => {
                        return Err(value
                            .get("response")
                            .map(response_status)
                            .unwrap_or_else(|| Err(TRUNCATED.into()))
                            .err()
                            .unwrap_or_else(|| TRUNCATED.into()))
                    }
                    "response.failed" | "error" => {
                        return Err("流式生成失败，请检查模型、权限与额度后重试".into())
                    }
                    _ => {}
                }
            }
            Protocol::Claude => {
                let kind = value
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or(&event.name);
                match kind {
                    "content_block_start"
                        if value.pointer("/content_block/type").and_then(Value::as_str)
                            == Some("text") =>
                    {
                        self.append(
                            value
                                .pointer("/content_block/text")
                                .and_then(Value::as_str)
                                .unwrap_or(""),
                            &mut deltas,
                        )?;
                    }
                    "content_block_delta"
                        if value.pointer("/delta/type").and_then(Value::as_str)
                            == Some("text_delta") =>
                    {
                        self.append(
                            value
                                .pointer("/delta/text")
                                .and_then(Value::as_str)
                                .ok_or_else(|| INVALID.to_string())?,
                            &mut deltas,
                        )?;
                    }
                    "message_delta" => {
                        if let Some(stop) =
                            value.pointer("/delta/stop_reason").and_then(Value::as_str)
                        {
                            reason(self.protocol, Some(stop))?;
                            self.stop_seen = true;
                        }
                    }
                    "message_stop" => {
                        if !self.stop_seen {
                            return Err("流式响应缺少停止原因，内容可能不完整".into());
                        }
                        self.done = true;
                    }
                    "error" => return Err("流式服务返回错误，请稍后重试".into()),
                    _ => {}
                }
            }
            Protocol::Gemini => {
                gemini_blocked(&value)?;
                if value.get("candidates").is_none() {
                    return Ok(deltas);
                }
                let candidate = first_candidate(&value, "candidates")?;
                self.append(&gemini_text(candidate), &mut deltas)?;
                if let Some(stop) = candidate.get("finishReason").and_then(Value::as_str) {
                    reason(self.protocol, Some(stop))?;
                    self.done = true;
                }
            }
        }
        Ok(deltas)
    }
}
