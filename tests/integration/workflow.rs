#[path = "../support/mod.rs"]
mod support;
use forge_core::{Action, PromptRequest};
use forge_storage::Store;
use support::*;
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn real_builder_provider_and_store_interoperate_for_all_protocols_and_modes() {
    for protocol in PROTOCOLS {
        for streaming in [false, true] {
            let directory = tempdir();
            let database = directory.path().join("workflow.db");
            let request = PromptRequest {
                request_id: "qa06-workflow".into(),
                action: Action::Generate,
                input: "为首次参加活动的居民写读书邀请，日期未知，不得编造。".into(),
                ..PromptRequest::default()
            };
            let messages = forge_prompt_engine::build(&request).unwrap();
            let reply = if streaming {
                Reply::sse(complete_stream(protocol))
            } else {
                Reply::json(normal(protocol, FULL))
            };
            let mock = Mock::start(vec![reply]).await;
            let p = provider(&mock, protocol, streaming);
            let output = capture();
            let generated = tokio::time::timeout(
                DEADLINE,
                forge_providers::generate(
                    &p,
                    &secrets(),
                    &messages,
                    CancellationToken::new(),
                    callback(&output),
                ),
            )
            .await
            .unwrap()
            .unwrap();
            assert_eq!(generated, FULL);
            // JSON escaping is decoded structurally rather than assuming quotes
            // and newlines in the builder's user material are unescaped on wire.
            fn contains_text(value: &serde_json::Value, text: &str) -> bool {
                match value {
                    serde_json::Value::String(s) => s.contains(text),
                    serde_json::Value::Array(items) => items.iter().any(|v| contains_text(v, text)),
                    serde_json::Value::Object(map) => map.values().any(|v| contains_text(v, text)),
                    _ => false,
                }
            }
            let body = mock.requests()[0].json();
            assert!(contains_text(&body, &messages.system));
            assert!(contains_text(&body, &messages.user));
            let id = {
                let store = Store::open(&database).unwrap();
                let first = store.save_entry(None, &request.input, &generated).unwrap();
                let mut refine = request.clone();
                refine.action = Action::Revise;
                refine.current = generated.clone();
                refine.instruction = "保留完整要求，添加报名占位符".into();
                let next = forge_prompt_engine::build(&refine).unwrap();
                assert!(next.user.contains(&generated));
                store
                    .save_entry(Some(first.id), &request.input, "完整修订稿：[报名方式]")
                    .unwrap();
                first.id
            };
            let store = Store::open(&database).unwrap();
            let saved = store.list_history(&request.input).unwrap();
            assert_eq!(saved.len(), 1);
            assert_eq!(saved[0].id, id);
            assert_eq!(saved[0].versions, vec![FULL, "完整修订稿：[报名方式]"]);
            assert_redacted(&serde_json::to_string(&saved).unwrap());
        }
    }
}
