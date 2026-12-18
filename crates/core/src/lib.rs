//! Shared IPC schema. No platform or networking dependency.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Protocol {
    #[default]
    Chat,
    Responses,
    Claude,
    Gemini,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub protocol: Protocol,
    pub base_url: String,
    pub model: String,
    pub models: Vec<String>,
    pub path: String,
    /// auto, bearer, x-api-key, x-goog-api-key or a custom header name
    pub auth: String,
    pub stream: bool,
    pub timeout_secs: u64,
    pub max_tokens: u32,
    pub has_key: bool,
}
impl Default for Provider {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            protocol: Protocol::Chat,
            base_url: String::new(),
            model: String::new(),
            models: vec![],
            path: String::new(),
            auth: "auto".into(),
            stream: true,
            timeout_secs: 90,
            max_tokens: 2048,
            has_key: false,
        }
    }
}
/// Write-only. None means reuse ciphertext for this profile, never expose saved values to UI.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Secrets {
    pub key: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct ProfileInput {
    pub provider: Provider,
    #[serde(default)]
    pub secrets: Option<Secrets>,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Action {
    #[default]
    Generate,
    Optimize,
    Complete,
    Shorten,
    Enhance,
    Revise,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PromptRequest {
    pub request_id: String,
    pub provider_id: String,
    pub model: String,
    pub history_id: Option<i64>,
    pub action: Action,
    pub input: String,
    pub current: String,
    pub instruction: String,
    /// Chinese UI labels; empty = 自动 / 标准 / 跟随输入
    pub scene: String,
    pub length: String,
    pub language: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Messages {
    pub system: String,
    pub user: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    pub id: i64,
    pub input: String,
    pub output: String,
    pub favorite: bool,
    pub updated_at: i64,
    pub versions: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub theme: String,
    pub history: bool,
    pub active_id: String,
    pub model: String,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            history: true,
            active_id: String::new(),
            model: String::new(),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Delta {
    pub request_id: String,
    pub text: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Generated {
    pub text: String,
    pub history_id: Option<i64>,
    pub warning: Option<String>,
}
