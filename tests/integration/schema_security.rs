use forge_core::{
    Action, Delta, Entry, Generated, Messages, ProfileInput, PromptRequest, Protocol, Provider,
    Secrets, Settings,
};
use serde_json::{json, Value};

#[test]
fn protocols_actions_and_defaults_match_the_ipc_contract() {
    for (protocol, expected) in [
        (Protocol::Chat, "Chat"),
        (Protocol::Responses, "Responses"),
        (Protocol::Claude, "Claude"),
        (Protocol::Gemini, "Gemini"),
    ] {
        assert_eq!(serde_json::to_value(protocol).unwrap(), expected);
        assert_eq!(
            serde_json::from_value::<Protocol>(json!(expected)).unwrap(),
            protocol
        );
    }
    for (action, expected) in [
        (Action::Generate, "Generate"),
        (Action::Optimize, "Optimize"),
        (Action::Complete, "Complete"),
        (Action::Shorten, "Shorten"),
        (Action::Enhance, "Enhance"),
        (Action::Revise, "Revise"),
    ] {
        assert_eq!(serde_json::to_value(action).unwrap(), expected);
    }
    let provider: Provider = serde_json::from_value(json!({})).unwrap();
    assert_eq!(provider.protocol, Protocol::Chat);
    assert!(provider.stream);
    assert!(!provider.has_key);
    assert!(provider.timeout_secs > 0 && provider.max_tokens > 0);
    let settings: Settings = serde_json::from_value(json!({})).unwrap();
    assert_eq!(settings.theme, "system");
    assert!(settings.history);
}

fn no_secret_fields(value: &Value) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                assert!(
                    ![
                        "key",
                        "api_key",
                        "secrets",
                        "headers",
                        "cipher",
                        "ciphertext"
                    ]
                    .contains(&key.as_str()),
                    "public response exposes a credential field: {key}"
                );
                no_secret_fields(value);
            }
        }
        Value::Array(items) => items.iter().for_each(no_secret_fields),
        _ => {}
    }
}

#[test]
fn public_response_schemas_have_no_credential_fields() {
    let provider = Provider {
        has_key: true,
        ..Provider::default()
    };
    for value in [
        serde_json::to_value(provider).unwrap(),
        serde_json::to_value(Settings::default()).unwrap(),
        serde_json::to_value(Entry::default()).unwrap(),
        serde_json::to_value(Generated {
            text: "完整提示词".into(),
            history_id: Some(7),
            warning: None,
        })
        .unwrap(),
        serde_json::to_value(Delta {
            request_id: "qa-request-7".into(),
            text: "增量".into(),
        })
        .unwrap(),
    ] {
        no_secret_fields(&value);
    }
}

#[test]
fn credentials_are_an_explicit_write_only_input_not_an_inferred_blank_update() {
    let omitted: ProfileInput = serde_json::from_value(json!({"provider": {"id":"qa06"}})).unwrap();
    let null: ProfileInput =
        serde_json::from_value(json!({"provider": {"id":"qa06"}, "secrets":null})).unwrap();
    assert!(omitted.secrets.is_none() && null.secrets.is_none());
    let replacement: ProfileInput =
        serde_json::from_value(json!({"provider":{"id":"qa06"},"secrets":{"key":"","headers":{}}}))
            .unwrap();
    assert!(replacement.secrets.is_some());
    let secret: Secrets = replacement.secrets.unwrap();
    assert!(secret.key.is_empty() && secret.headers.is_empty());
    // Host-level preservation and OS encryption are intentionally manual/IPC
    // acceptance items: neither behavior belongs to Store or Provider itself.
}

#[test]
fn ipc_payload_shapes_preserve_request_id_and_complete_result() {
    let chunks = ["你好，", "世界！"];
    let events: Vec<Delta> = chunks
        .into_iter()
        .map(|text| Delta {
            request_id: "qa06-generation".into(),
            text: text.into(),
        })
        .collect();
    let terminal = Generated {
        text: events.iter().map(|e| e.text.as_str()).collect(),
        history_id: Some(42),
        warning: None,
    };
    let encoded = serde_json::to_value(&events[0]).unwrap();
    assert_eq!(
        encoded,
        json!({"request_id":"qa06-generation", "text":"你好，"})
    );
    assert_eq!(terminal.text, "你好，世界！");
    let decoded: Generated =
        serde_json::from_value(serde_json::to_value(&terminal).unwrap()).unwrap();
    assert_eq!(decoded.text, terminal.text);
    assert_eq!(decoded.history_id, Some(42));
    let envelope = json!({"data": PromptRequest::default()});
    assert!(envelope["data"].get("request_id").is_some());
    let restore = json!({"data": [42, 0]});
    assert_eq!(restore["data"], json!([42, 0]));
}

#[test]
fn message_and_entry_unicode_roundtrip_preserves_versions() {
    let messages = Messages {
        system: "自包含提示词".into(),
        user: "你好👩🏽‍💻\n第二行\t`代码`\r\n结尾".into(),
    };
    assert_eq!(
        serde_json::from_slice::<Messages>(&serde_json::to_vec(&messages).unwrap()).unwrap(),
        messages
    );
    let entry = Entry {
        id: 9,
        input: messages.user.clone(),
        output: "当前版本二".into(),
        versions: vec!["版本一".into(), "当前版本二".into()],
        ..Entry::default()
    };
    assert_eq!(
        serde_json::from_value::<Entry>(serde_json::to_value(&entry).unwrap()).unwrap(),
        entry
    );
}
