use forge_core::{Action, ProfileInput, Protocol, Provider, Secrets};
use std::collections::BTreeMap;

pub const SCENES: [&str; 9] = [
    "自动识别",
    "通用任务",
    "编程开发",
    "游戏开发",
    "AI 智能体",
    "文案写作",
    "图像生成",
    "视频生成",
    "分析研究",
];

pub const LENGTHS: [(&str, &str); 4] = [
    ("极简", "极简（100～200 字）"),
    ("标准", "标准（200～500 字）"),
    ("专业", "专业（500～1000 字）"),
    ("自定义", "自定义"),
];

pub fn request_length(preset: &str, custom: &str) -> Result<String, String> {
    match preset {
        "极简" | "标准" | "专业" => Ok(preset.into()),
        "自定义" => {
            let value = custom.trim();
            if value.is_empty() || !value.bytes().all(|c| c.is_ascii_digit()) {
                return Err("请输入 50～5000 之间的整数字数".into());
            }
            match value.parse::<u16>() {
                Ok(count @ 50..=5000) => Ok(format!("{count}字")),
                _ => Err("自定义长度需为 50～5000 字".into()),
            }
        }
        _ => Err("请选择极简、标准、专业或自定义长度".into()),
    }
}

pub const EXAMPLES: [(&str, &str, &str); 3] = [
    ("产品与策划", "把一个想法，变成可执行的方案", "我想为一款面向自由职业者的时间管理应用写一份产品方案。请帮我梳理目标用户、核心痛点、最小可行功能和验证方法。"),
    ("写作与表达", "让文字更清晰，也更有温度", "帮我写一封项目延期说明邮件，发给合作客户。语气真诚、专业，说明原因，给出新的交付安排，并主动提出补救措施。"),
    ("编程与开发", "从需求出发，获得可靠的代码", "请作为资深 Rust 工程师，帮我设计一个读取 CSV 并汇总销售数据的命令行工具。先解释设计，再给出可运行代码、错误处理和单元测试。"),
];

pub fn action_label(action: Action) -> &'static str {
    match action {
        Action::Generate => "生成提示词",
        Action::Optimize => "优化表达",
        Action::Complete => "补全细节",
        Action::Shorten => "精简内容",
        Action::Enhance => "增强效果",
        Action::Revise => "按要求修改",
    }
}

pub fn protocol_name(protocol: Protocol) -> &'static str {
    match protocol {
        Protocol::Chat => "OpenAI Chat Completions",
        Protocol::Responses => "OpenAI Responses",
        Protocol::Claude => "Anthropic Claude",
        Protocol::Gemini => "Google Gemini",
    }
}

pub fn parse_protocol(value: &str) -> Protocol {
    match value {
        "Responses" => Protocol::Responses,
        "Claude" => Protocol::Claude,
        "Gemini" => Protocol::Gemini,
        _ => Protocol::Chat,
    }
}

pub fn models_for(provider: &Provider) -> Vec<String> {
    let mut models = Vec::new();
    for model in std::iter::once(&provider.model).chain(provider.models.iter()) {
        let model = model.trim();
        if !model.is_empty() && !models.iter().any(|m| m == model) {
            models.push(model.to_owned());
        }
    }
    models
}

pub fn profile_input(
    mut provider: Provider,
    replace_secrets: bool,
    key: &str,
    headers: &str,
) -> Result<ProfileInput, String> {
    provider.name = provider.name.trim().to_owned();
    provider.base_url = provider.base_url.trim().trim_end_matches('/').to_owned();
    provider.model = provider.model.trim().to_owned();
    if provider.name.is_empty() {
        return Err("请填写配置名称".into());
    }
    if !(provider.base_url.starts_with("https://") || provider.base_url.starts_with("http://")) {
        return Err("Base URL 必须以 https:// 或 http:// 开头".into());
    }
    if provider.timeout_secs == 0 || provider.max_tokens == 0 {
        return Err("超时时间和输出上限必须大于 0".into());
    }
    let secrets = if replace_secrets {
        let headers: BTreeMap<String, String> = if headers.trim().is_empty() {
            BTreeMap::new()
        } else {
            serde_json::from_str(headers).map_err(|_| "附加请求头须为 JSON 字符串对象")?
        };
        if headers
            .iter()
            .any(|(k, v)| k.contains(['\r', '\n']) || v.contains(['\r', '\n']))
        {
            return Err("请求头不能包含换行符".into());
        }
        Some(Secrets {
            key: key.trim().into(),
            headers,
        })
    } else {
        None
    };
    Ok(ProfileInput { provider, secrets })
}

pub fn credential_target_changed(original: &Provider, draft: &Provider) -> bool {
    !original.id.is_empty()
        && (original.protocol != draft.protocol
            || original.base_url != draft.base_url
            || original.path != draft.path
            || original.auth != draft.auth)
}

pub fn edited_profile_input(
    original: &Provider,
    draft: Provider,
    replace: bool,
    key: &str,
    headers: &str,
) -> Result<ProfileInput, String> {
    if credential_target_changed(original, &draft)
        && (!replace || (original.has_key && key.trim().is_empty()))
    {
        return Err("更改 API 协议、Base URL、路径或认证方式后，请重新输入 Key 和附加请求头，并勾选更新凭据。".into());
    }
    profile_input(draft, replace || original.id.is_empty(), key, headers)
}

pub fn word_count(text: &str) -> usize {
    text.chars().filter(|c| !c.is_whitespace()).count()
}

/// A deliberately labelled estimate, not a tokenizer or a billing calculation.
pub fn estimate_tokens(text: &str) -> usize {
    let (ascii, other) = text.chars().fold((0_usize, 0_usize), |(a, n), c| {
        if c.is_ascii() {
            (a + 1, n)
        } else {
            (a, n + 1)
        }
    });
    ascii.div_ceil(4) + other
}

pub fn editing_material(action: Action, input: &str, output: &str) -> String {
    if action == Action::Generate {
        String::new()
    } else if output.trim().is_empty() {
        input.to_owned()
    } else {
        output.to_owned()
    }
}

pub fn preview(text: &str, limit: usize) -> String {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut result: String = normalized.chars().take(limit).collect();
    if normalized.chars().count() > limit {
        result.push('…');
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use forge_core::{Delta, PromptRequest};
    fn provider() -> Provider {
        Provider {
            name: " Work ".into(),
            base_url: "https://api.example.com/".into(),
            model: "model-1".into(),
            ..Default::default()
        }
    }
    #[test]
    fn credentials_are_write_only_and_preserved_by_default() {
        let input = profile_input(provider(), false, "ignored", "invalid").unwrap();
        assert!(input.secrets.is_none());
        assert_eq!(input.provider.base_url, "https://api.example.com");
        assert_eq!(input.provider.name, "Work");
    }
    #[test]
    fn credentials_and_headers_replace_atomically() {
        let input = profile_input(provider(), true, "new-key", r#"{"X-Team":"design"}"#).unwrap();
        assert_eq!(input.secrets.as_ref().unwrap().key, "new-key");
        assert_eq!(input.secrets.unwrap().headers["X-Team"], "design");
        assert!(profile_input(provider(), true, "", r#"{"X":4}"#).is_err());
        assert!(profile_input(provider(), true, "", r#"{"X":"bad\nvalue"}"#).is_err());
    }
    #[test]
    fn invalid_endpoints_and_limits_are_rejected() {
        let mut p = provider();
        p.base_url = "file:///secrets".into();
        assert!(profile_input(p, false, "", "").is_err());
        let mut p = provider();
        p.timeout_secs = 0;
        assert!(profile_input(p, false, "", "").is_err());
    }
    #[test]
    fn model_options_are_nonempty_unique_and_include_manual_model() {
        let mut p = provider();
        p.models = vec!["model-1".into(), " ".into(), " model-2 ".into()];
        assert_eq!(models_for(&p), vec!["model-1", "model-2"]);
    }
    #[test]
    fn unicode_preview_and_counter_are_safe() {
        assert_eq!(preview("你好 世界 Rust", 4), "你好 世…");
        assert_eq!(word_count("你 好\nRust"), 6);
    }
    #[test]
    fn request_and_event_match_shared_contract() {
        let request = PromptRequest {
            request_id: "ui-123".into(),
            action: Action::Complete,
            history_id: Some(12),
            ..Default::default()
        };
        let args = serde_json::json!({"data": request});
        assert_eq!(args["data"]["action"], "Complete");
        assert_eq!(args["data"]["history_id"], 12);
        let delta: Delta =
            serde_json::from_str(r#"{"request_id":"ui-123","text":"片段"}"#).unwrap();
        assert_eq!(delta.request_id, "ui-123");
        assert_eq!(
            serde_json::json!({"data": (12_i64, 2_usize)})["data"],
            serde_json::json!([12, 2])
        );
    }
    #[test]
    fn examples_are_real_input_not_simulated_results() {
        assert!(EXAMPLES
            .iter()
            .all(|(_, title, input)| !title.is_empty() && input.chars().count() > 30));
    }

    #[test]
    fn direct_refinement_uses_input_without_requiring_generation() {
        for action in [
            Action::Optimize,
            Action::Complete,
            Action::Shorten,
            Action::Enhance,
            Action::Revise,
        ] {
            assert_eq!(editing_material(action, "旧提示词", ""), "旧提示词");
            assert_eq!(editing_material(action, "需求", "当前结果"), "当前结果");
        }
    }

    #[test]
    fn a_fresh_generation_never_carries_previous_output() {
        assert_eq!(
            editing_material(Action::Generate, "新需求", "无关旧结果"),
            ""
        );
    }

    #[test]
    fn token_estimate_handles_empty_ascii_and_multibyte_text() {
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(estimate_tokens("12345"), 2);
        assert_eq!(estimate_tokens("中文测试"), 4);
        assert_eq!(estimate_tokens("中文test"), 3);
    }

    #[test]
    fn scenes_match_the_engine_integration_labels() {
        assert_eq!(
            SCENES,
            [
                "自动识别",
                "通用任务",
                "编程开发",
                "游戏开发",
                "AI 智能体",
                "文案写作",
                "图像生成",
                "视频生成",
                "分析研究"
            ]
        );
    }

    #[test]
    fn lengths_send_only_engine_values_and_normalize_custom_counts() {
        for preset in ["极简", "标准", "专业"] {
            assert_eq!(request_length(preset, "not used").unwrap(), preset);
        }
        for (input, expected) in [
            ("50", "50字"),
            ("350", "350字"),
            ("5000", "5000字"),
            (" 00350 ", "350字"),
        ] {
            assert_eq!(request_length("自定义", input).unwrap(), expected);
        }
        for invalid in [
            "",
            "0",
            "49",
            "5001",
            "999999999",
            "350.5",
            "3e2",
            "-50",
            "350字",
            "三百五十",
        ] {
            assert!(request_length("自定义", invalid).is_err(), "{invalid}");
        }
        assert!(request_length("简洁", "350").is_err());
    }

    #[test]
    fn changing_protocol_requires_reentered_credentials_for_all_profile_operations() {
        let original = Provider {
            id: "saved".into(),
            has_key: true,
            ..provider()
        };
        for protocol in [Protocol::Responses, Protocol::Claude, Protocol::Gemini] {
            let draft = Provider {
                protocol,
                ..original.clone()
            };
            assert!(credential_target_changed(&original, &draft));
            assert!(edited_profile_input(&original, draft.clone(), false, "", "").is_err());
            assert!(edited_profile_input(&original, draft.clone(), true, "", "{}").is_err());
            let input =
                edited_profile_input(&original, draft, true, "fresh-key", r#"{"X-New":"value"}"#)
                    .unwrap();
            assert_eq!(input.secrets.unwrap().key, "fresh-key");
        }
        let unchanged = edited_profile_input(&original, original.clone(), false, "", "").unwrap();
        assert!(unchanged.secrets.is_none());
    }

    #[test]
    fn changes_to_endpoint_path_and_auth_also_require_credentials() {
        let original = Provider {
            id: "saved".into(),
            has_key: true,
            ..provider()
        };
        for draft in [
            Provider {
                base_url: "https://other.example".into(),
                ..original.clone()
            },
            Provider {
                path: "/messages".into(),
                ..original.clone()
            },
            Provider {
                auth: "x-api-key".into(),
                ..original.clone()
            },
        ] {
            assert!(edited_profile_input(&original, draft, false, "", "").is_err());
        }
    }
}
