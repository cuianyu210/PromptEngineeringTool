#[path = "../support/mod.rs"]
mod support;
use forge_core::Protocol;
use serde_json::json;
use std::time::Duration;
use support::*;
use tokio_util::sync::CancellationToken;

async fn generate(
    p: &forge_core::Provider,
    out: &std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    token: CancellationToken,
) -> Result<String, String> {
    tokio::time::timeout(
        DEADLINE,
        forge_providers::generate(p, &secrets(), &messages(), token, callback(out)),
    )
    .await
    .expect("generation must finish within QA deadline")
}

fn assert_request(request: &Request, protocol: Protocol, stream: bool) {
    assert_eq!(request.method, "POST");
    let body = request.json();
    let wire = String::from_utf8(request.body.clone()).unwrap();
    assert_redacted(&wire);
    assert_redacted(&request.target);
    assert_eq!(
        request.headers.get("x-qa-secret").map(String::as_str),
        Some(FAKE_HEADER_SECRET)
    );
    let m = messages();
    assert!(wire.contains(&m.system), "system prompt lost");
    assert!(wire.contains(&m.user), "user prompt lost");
    match protocol {
        Protocol::Chat => {
            assert_eq!(request.target, "/v1/chat/completions");
            assert_eq!(body["model"], "qa-model");
            assert_eq!(body["stream"], stream);
            assert_eq!(body["messages"][0]["role"], "system");
            assert_eq!(body["messages"][1]["role"], "user");
            assert_eq!(
                request.headers["authorization"],
                format!("Bearer {FAKE_KEY}")
            );
        }
        Protocol::Responses => {
            assert_eq!(request.target, "/v1/responses");
            assert_eq!(body["model"], "qa-model");
            assert_eq!(body["stream"], stream);
            assert_eq!(
                request.headers["authorization"],
                format!("Bearer {FAKE_KEY}")
            );
            assert!(body.get("input").is_some());
        }
        Protocol::Claude => {
            assert_eq!(request.target, "/v1/messages");
            assert_eq!(body["model"], "qa-model");
            assert_eq!(body["stream"], stream);
            assert_eq!(body["max_tokens"], 256);
            assert_eq!(body["system"], m.system);
            assert_eq!(request.headers["x-api-key"], FAKE_KEY);
            assert!(request.headers.contains_key("anthropic-version"));
        }
        Protocol::Gemini => {
            let path = if stream {
                "/v1beta/models/qa-model:streamGenerateContent?alt=sse"
            } else {
                "/v1beta/models/qa-model:generateContent"
            };
            assert_eq!(request.target, path);
            assert!(body.get("contents").is_some());
            assert_eq!(request.headers["x-goog-api-key"], FAKE_KEY);
        }
    }
}

macro_rules! protocol_cases {
    ($test:ident; $($name:ident => $protocol:ident),+ $(,)?) => {$(
        #[tokio::test]
        async fn $name() { $test(Protocol::$protocol).await; }
    )+};
}

async fn nonstream(protocol: Protocol) {
    let mock = Mock::start(vec![Reply::json(normal(protocol, FULL))]).await;
    let p = provider(&mock, protocol, false);
    let out = capture();
    assert_eq!(
        generate(&p, &out, CancellationToken::new()).await.unwrap(),
        FULL
    );
    assert!(
        out.lock().unwrap().is_empty(),
        "non-streaming response must not invent delta events"
    );
    let requests = mock.requests();
    assert_eq!(requests.len(), 1);
    assert_request(&requests[0], protocol, false);
}
protocol_cases!(nonstream; chat_nonstream => Chat, responses_nonstream => Responses, claude_nonstream => Claude, gemini_nonstream => Gemini);

async fn chinese_stream(protocol: Protocol) {
    let mock = Mock::start(vec![Reply::sse(complete_stream(protocol))]).await;
    let p = provider(&mock, protocol, true);
    let out = capture();
    assert_eq!(
        generate(&p, &out, CancellationToken::new()).await.unwrap(),
        FULL
    );
    let chunks = out.lock().unwrap().clone();
    assert!(chunks.len() >= 2, "streaming must emit incrementally");
    assert!(chunks
        .iter()
        .all(|s| !s.is_empty() && !s.contains('\u{fffd}')));
    assert_eq!(
        chunks.concat(),
        FULL,
        "completion events must not re-emit full text"
    );
    assert_eq!(chunks.first().map(String::as_str), Some(FIRST));
    assert_request(&mock.requests()[0], protocol, true);
}
protocol_cases!(chinese_stream; chat_chinese_byte_fragments => Chat, responses_chinese_byte_fragments => Responses, claude_chinese_byte_fragments => Claude, gemini_chinese_byte_fragments => Gemini);

async fn precancel(protocol: Protocol) {
    let mock = Mock::start(vec![Reply::hanging()]).await;
    let p = provider(&mock, protocol, true);
    let token = CancellationToken::new();
    token.cancel();
    let out = capture();
    let error = generate(&p, &out, token).await.unwrap_err();
    assert_chinese_error(&error);
    assert!(
        mock.requests().is_empty(),
        "pre-cancelled job must not send HTTP"
    );
    assert!(out.lock().unwrap().is_empty());
}
protocol_cases!(precancel; chat_precancel => Chat, responses_precancel => Responses, claude_precancel => Claude, gemini_precancel => Gemini);

async fn cancel_headers(protocol: Protocol) {
    let mut mock = Mock::start(vec![Reply::hanging()]).await;
    let p = provider(&mock, protocol, true);
    let token = CancellationToken::new();
    let child = token.clone();
    let out = capture();
    let received = out.clone();
    let task = tokio::spawn(async move { generate(&p, &received, child).await });
    mock.received().await;
    token.cancel();
    let result = tokio::time::timeout(Duration::from_secs(1), task)
        .await
        .expect("cancel must beat HTTP timeout")
        .unwrap();
    let error = result.unwrap_err();
    assert_chinese_error(&error);
    assert!(error.contains("停止") || error.contains("取消"));
    assert!(out.lock().unwrap().is_empty());
}
protocol_cases!(cancel_headers; chat_cancel_waiting_headers => Chat, responses_cancel_waiting_headers => Responses, claude_cancel_waiting_headers => Claude, gemini_cancel_waiting_headers => Gemini);

async fn cancel_body(protocol: Protocol) {
    let mut reply = Reply::sse(stream_prelude(protocol) + &delta(protocol, FIRST));
    reply.finish = Finish::Hold;
    let mock = Mock::start(vec![reply]).await;
    let p = provider(&mock, protocol, true);
    let token = CancellationToken::new();
    let child = token.clone();
    let out = capture();
    let captured = out.clone();
    let (sent, mut received) = tokio::sync::mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        forge_providers::generate(&p, &secrets(), &messages(), child, move |text| {
            captured.lock().unwrap().push(text);
            let _ = sent.send(());
        })
        .await
    });
    tokio::time::timeout(DEADLINE, received.recv())
        .await
        .expect("first delta deadline")
        .expect("first delta missing");
    token.cancel();
    let error = tokio::time::timeout(Duration::from_secs(1), task)
        .await
        .expect("cancel stalled body promptly")
        .unwrap()
        .unwrap_err();
    assert_chinese_error(&error);
    assert!(error.contains("停止") || error.contains("取消"));
    assert_eq!(out.lock().unwrap().concat(), FIRST);
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(
        out.lock().unwrap().concat(),
        FIRST,
        "no late deltas after cancellation"
    );
}
protocol_cases!(cancel_body; chat_cancel_after_delta => Chat, responses_cancel_after_delta => Responses, claude_cancel_after_delta => Claude, gemini_cancel_after_delta => Gemini);

#[tokio::test]
async fn cancel_nonstream_stalled_body_all_protocols() {
    for protocol in PROTOCOLS {
        let mut reply = Reply::raw_json("{\"incomplete\":".into());
        reply.finish = Finish::Hold;
        let mut mock = Mock::start(vec![reply]).await;
        let p = provider(&mock, protocol, false);
        let token = CancellationToken::new();
        let child = token.clone();
        let task = tokio::spawn(async move {
            forge_providers::generate(&p, &secrets(), &messages(), child, |_| {
                panic!("nonstream delta")
            })
            .await
        });
        mock.received().await;
        // Let response headers and the partial JSON reach the client before cancelling.
        tokio::time::sleep(Duration::from_millis(40)).await;
        token.cancel();
        let error = tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .expect("nonstream cancel deadline")
            .unwrap()
            .unwrap_err();
        assert_chinese_error(&error);
        assert!(error.contains("取消") || error.contains("停止"));
    }
}

async fn interrupted(protocol: Protocol) {
    for abrupt in [false, true] {
        let mut reply = Reply::sse(stream_prelude(protocol) + &delta(protocol, FIRST));
        if abrupt {
            reply.finish = Finish::Abrupt;
        }
        let mock = Mock::start(vec![reply]).await;
        let out = capture();
        let error = generate(
            &provider(&mock, protocol, true),
            &out,
            CancellationToken::new(),
        )
        .await
        .expect_err("EOF before protocol terminal must not masquerade as success");
        assert_chinese_error(&error);
        assert_eq!(out.lock().unwrap().concat(), FIRST);
    }
}
protocol_cases!(interrupted; chat_eof_is_not_success => Chat, responses_eof_is_not_success => Responses, claude_eof_is_not_success => Claude, gemini_eof_is_not_success => Gemini);

async fn http_error(protocol: Protocol) {
    for stream in [false, true] {
        for status in [401, 429, 500] {
            let mut reply = Reply::json(
                json!({"error":{"message":format!("{FAKE_KEY}:{FAKE_HEADER_SECRET}"),"type":"rate_limit_error"}}),
            );
            reply.status = status;
            if status == 429 {
                reply.headers.push(("Retry-After".into(), "2".into()));
            }
            let mock = Mock::start(vec![reply]).await;
            let out = capture();
            let error = generate(
                &provider(&mock, protocol, stream),
                &out,
                CancellationToken::new(),
            )
            .await
            .unwrap_err();
            assert_chinese_error(&error);
            assert!(out.lock().unwrap().is_empty());
            if status == 429 {
                assert!(
                    ["429", "限流", "频繁", "配额", "次数", "速率"]
                        .iter()
                        .any(|s| error.contains(s)),
                    "rate limit must be actionable"
                );
            }
        }
    }
}
protocol_cases!(http_error; chat_http_errors_redacted => Chat, responses_http_errors_redacted => Responses, claude_http_errors_redacted => Claude, gemini_http_errors_redacted => Gemini);

async fn sse_error(protocol: Protocol) {
    let mock = Mock::start(vec![Reply::sse(stream_error(protocol))]).await;
    let out = capture();
    let error = generate(
        &provider(&mock, protocol, true),
        &out,
        CancellationToken::new(),
    )
    .await
    .unwrap_err();
    assert_chinese_error(&error);
    assert!(out.lock().unwrap().is_empty());
}
protocol_cases!(sse_error; chat_sse_error_redacted => Chat, responses_sse_error_redacted => Responses, claude_sse_error_redacted => Claude, gemini_sse_error_redacted => Gemini);

#[tokio::test]
async fn redirects_cannot_forward_credentials_to_another_origin() {
    for protocol in PROTOCOLS {
        let destination = Mock::start(vec![Reply::json(normal(protocol, FULL))]).await;
        let mut redirect = Reply::raw_json(String::new());
        redirect.status = 302;
        redirect
            .headers
            .push(("Location".into(), format!("{}/capture", destination.origin)));
        let source = Mock::start(vec![redirect]).await;
        let error = generate(
            &provider(&source, protocol, false),
            &capture(),
            CancellationToken::new(),
        )
        .await
        .expect_err("cross-origin redirect must not become a successful generation");
        assert_chinese_error(&error);
        assert!(
            destination.requests().is_empty(),
            "redirect destination must never receive credentials or prompt material"
        );
    }
}

#[tokio::test]
async fn malformed_secret_header_returns_redacted_error_before_network() {
    for protocol in PROTOCOLS {
        let mock = Mock::start(vec![Reply::hanging()]).await;
        let p = provider(&mock, protocol, false);
        let mut credentials = secrets();
        credentials.headers.insert(
            "x-invalid".into(),
            format!("{FAKE_HEADER_SECRET}\r\nInjected: {FAKE_KEY}"),
        );
        let result = tokio::time::timeout(
            DEADLINE,
            forge_providers::generate(
                &p,
                &credentials,
                &messages(),
                CancellationToken::new(),
                |_| {},
            ),
        )
        .await
        .unwrap();
        assert_chinese_error(&result.expect_err("invalid header must fail"));
        assert!(mock.requests().is_empty());
    }
}

#[tokio::test]
async fn timeout_is_bounded_and_redacted_all_protocols() {
    for protocol in PROTOCOLS {
        let mock = Mock::start(vec![Reply::hanging()]).await;
        let mut p = provider(&mock, protocol, false);
        p.timeout_secs = 1;
        let error = tokio::time::timeout(
            Duration::from_secs(4),
            generate(&p, &capture(), CancellationToken::new()),
        )
        .await
        .expect("configured timeout must be enforced")
        .unwrap_err();
        assert_chinese_error(&error);
    }
}

#[tokio::test]
async fn invalid_json_and_wrong_stream_content_type_are_errors() {
    for protocol in PROTOCOLS {
        for stream in [false, true] {
            let mock = Mock::start(vec![Reply::raw_json(format!(
                "{{malformed:{FAKE_KEY}:{FAKE_HEADER_SECRET}"
            ))])
            .await;
            let out = capture();
            assert_chinese_error(
                &generate(
                    &provider(&mock, protocol, stream),
                    &out,
                    CancellationToken::new(),
                )
                .await
                .unwrap_err(),
            );
            assert!(out.lock().unwrap().is_empty());
        }
    }
}

#[tokio::test]
async fn protocol_truncation_is_not_success() {
    for protocol in PROTOCOLS {
        let mut body = normal(protocol, FIRST);
        match protocol {
            Protocol::Chat => body["choices"][0]["finish_reason"] = json!("length"),
            Protocol::Responses => {
                body["status"] = json!("incomplete");
                body["incomplete_details"] = json!({"reason":"max_output_tokens"});
            }
            Protocol::Claude => body["stop_reason"] = json!("max_tokens"),
            Protocol::Gemini => body["candidates"][0]["finishReason"] = json!("MAX_TOKENS"),
        }
        let mock = Mock::start(vec![Reply::json(body)]).await;
        let error = generate(
            &provider(&mock, protocol, false),
            &capture(),
            CancellationToken::new(),
        )
        .await
        .expect_err("truncated content requires an explicit error");
        assert_chinese_error(&error);
    }
}

#[tokio::test]
async fn models_and_connection_use_public_api_all_protocols() {
    for protocol in PROTOCOLS {
        let models = if protocol == Protocol::Gemini {
            json!({"models":[{"name":"models/qa-model","supportedGenerationMethods":["generateContent"]},{"name":"models/qa-second","supportedGenerationMethods":["generateContent"]}]})
        } else {
            json!({"data":[{"id":"qa-model"},{"id":"qa-second"}]})
        };
        let mock = Mock::start(vec![
            Reply::json(models),
            Reply::json(normal(protocol, "OK")),
        ])
        .await;
        let mut p = provider(&mock, protocol, true);
        p.models = vec!["manual-only-model".into()];
        let names = tokio::time::timeout(DEADLINE, forge_providers::list_models(&p, &secrets()))
            .await
            .unwrap()
            .unwrap();
        assert!(names.contains(&"qa-model".into()) && names.contains(&"qa-second".into()));
        assert_eq!(names.iter().filter(|s| *s == "qa-model").count(), 1);
        assert_redacted(&serde_json::to_string(&names).unwrap());
        let connection =
            tokio::time::timeout(DEADLINE, forge_providers::test_connection(&p, &secrets()))
                .await
                .unwrap()
                .unwrap();
        assert_redacted(&connection);
        let requests = mock.requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].method, "GET");
        assert_eq!(requests[1].method, "POST");
        assert!(!requests[1].target.contains("streamGenerateContent"));
        if protocol != Protocol::Gemini {
            assert_eq!(requests[1].json()["stream"], false);
        }
    }
}
