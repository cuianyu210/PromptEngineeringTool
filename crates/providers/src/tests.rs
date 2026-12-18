use super::*;
use serde_json::json;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
};

fn provider(protocol: Protocol) -> Provider {
    Provider {
        protocol,
        model: if protocol == Protocol::Gemini {
            "gemini-test"
        } else {
            "model-test"
        }
        .into(),
        base_url: "https://example.test/v1".into(),
        ..Default::default()
    }
}

fn message() -> Messages {
    Messages {
        system: "请使用中文".into(),
        user: "你好".into(),
    }
}

fn normal(protocol: Protocol, text: &str) -> Value {
    match protocol {
        Protocol::Chat => {
            json!({"choices":[{"index":0,"message":{"content":text},"finish_reason":"stop"}]})
        }
        Protocol::Responses => {
            json!({"status":"completed","output":[{"type":"message","content":[{"type":"output_text","text":text}]}]})
        }
        Protocol::Claude => {
            json!({"content":[{"type":"text","text":text}],"stop_reason":"end_turn"})
        }
        Protocol::Gemini => {
            json!({"candidates":[{"index":0,"content":{"parts":[{"text":text}]},"finishReason":"STOP"}]})
        }
    }
}

fn event(value: Value) -> String {
    format!("data: {value}\n\n")
}

fn stream(protocol: Protocol) -> String {
    match protocol {
        Protocol::Chat => [event(json!({"choices":[{"index":0,"delta":{"role":"assistant"}}]})), event(json!({"choices":[{"index":0,"delta":{"content":"你"}}]})),event(json!({"choices":[{"index":0,"delta":{"content":"好"},"finish_reason":"stop"}]})),"data: [DONE]\n\n".into()].concat(),
        Protocol::Responses => [event(json!({"type":"response.created","response":{"status":"in_progress"}})), event(json!({"type":"response.output_text.delta","delta":"你"})),event(json!({"type":"response.output_text.delta","delta":"好"})),event(json!({"type":"response.completed","response":normal(protocol,"你好")}))].concat(),
        Protocol::Claude => [event(json!({"type":"message_start","message":{"role":"assistant"}})), event(json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}})),event(json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"你"}})),event(json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"好"}})),event(json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}})),event(json!({"type":"message_stop"}))].concat(),
        Protocol::Gemini => [event(json!({"candidates":[{"content":{"parts":[{"text":"你"}]}}]})),event(json!({"candidates":[{"content":{"parts":[{"text":"好"}]},"finishReason":"STOP"}]}))].concat(),
    }
}

const PROTOCOLS: [Protocol; 4] = [
    Protocol::Chat,
    Protocol::Responses,
    Protocol::Claude,
    Protocol::Gemini,
];

#[test]
fn request_shapes_and_system_messages() {
    for protocol in PROTOCOLS {
        let p = provider(protocol);
        let value = protocol::request(&p, &message());
        match protocol {
            Protocol::Chat => {
                assert_eq!(value["messages"][0]["content"], "请使用中文");
                assert_eq!(value["messages"][1]["content"], "你好");
                assert_eq!(value["max_tokens"], 2048);
            }
            Protocol::Responses => {
                assert_eq!(value["instructions"], "请使用中文");
                assert_eq!(value["input"][0]["role"], "user");
                assert_eq!(value["max_output_tokens"], 2048);
            }
            Protocol::Claude => {
                assert_eq!(value["system"], "请使用中文");
                assert_eq!(value["messages"].as_array().unwrap().len(), 1);
            }
            Protocol::Gemini => {
                assert_eq!(value["systemInstruction"]["parts"][0]["text"], "请使用中文");
                assert_eq!(value["contents"][0]["parts"][0]["text"], "你好");
                assert_eq!(value["generationConfig"]["maxOutputTokens"], 2048);
                assert!(value.get("stream").is_none());
            }
        }
    }
}

#[test]
fn empty_system_is_omitted() {
    for protocol in PROTOCOLS {
        let value = protocol::request(
            &provider(protocol),
            &Messages {
                system: String::new(),
                user: "x".into(),
            },
        );
        assert!(value.get("system").is_none());
        assert!(value.get("instructions").is_none());
        assert!(value.get("systemInstruction").is_none());
        if protocol == Protocol::Chat {
            assert_eq!(value["messages"].as_array().unwrap().len(), 1);
        }
    }
}

#[test]
fn zero_token_limit_has_a_default() {
    let mut p = provider(Protocol::Chat);
    p.max_tokens = 0;
    assert_eq!(protocol::request(&p, &message())["max_tokens"], 2048);
}

#[test]
fn parses_all_normal_protocols() {
    for protocol in PROTOCOLS {
        assert_eq!(
            protocol::parse_normal(protocol, &normal(protocol, "你好\n世界")).unwrap(),
            "你好\n世界"
        );
    }
}

#[test]
fn rejects_empty_or_unfinished_normal_outputs() {
    for protocol in PROTOCOLS {
        assert!(protocol::parse_normal(protocol, &normal(protocol, "")).is_err());
        assert!(protocol::parse_normal(protocol, &json!({})).is_err());
    }
}

#[test]
fn respects_primary_choice_not_other_candidates() {
    let v = json!({"choices":[{"index":1,"message":{"content":"wrong"},"finish_reason":"stop"},{"index":0,"message":{"content":"correct"},"finish_reason":"stop"}]});
    assert_eq!(
        protocol::parse_normal(Protocol::Chat, &v).unwrap(),
        "correct"
    );
}

#[test]
fn keeps_text_blocks_ignores_reasoning() {
    let v = json!({"status":"completed","output":[{"type":"reasoning","content":[{"text":"private"}]},{"type":"message","content":[{"type":"output_text","text":"中文"},{"type":"output_text","text":"文本"}]}]});
    assert_eq!(
        protocol::parse_normal(Protocol::Responses, &v).unwrap(),
        "中文文本"
    );
    let v = json!({"candidates":[{"content":{"parts":[{"thought":true,"text":"private"},{"text":"正文"}]},"finishReason":"STOP"}]});
    assert_eq!(
        protocol::parse_normal(Protocol::Gemini, &v).unwrap(),
        "正文"
    );
}

#[test]
fn detects_truncation_for_all_protocols() {
    let cases = [
        (
            Protocol::Chat,
            json!({"choices":[{"message":{"content":"partial"},"finish_reason":"length"}]}),
        ),
        (
            Protocol::Responses,
            json!({"status":"incomplete","incomplete_details":{"reason":"max_output_tokens"}}),
        ),
        (
            Protocol::Claude,
            json!({"content":[{"type":"text","text":"partial"}],"stop_reason":"max_tokens"}),
        ),
        (
            Protocol::Gemini,
            json!({"candidates":[{"finishReason":"MAX_TOKENS"}]}),
        ),
    ];
    for (protocol, value) in cases {
        assert_eq!(
            protocol::parse_normal(protocol, &value).unwrap_err(),
            TRUNCATED
        );
    }
}

#[test]
fn safety_refusal_and_tool_calls_are_not_success() {
    for stop in ["content_filter", "tool_calls", "unknown"] {
        let v = json!({"choices":[{"message":{"content":"not complete"},"finish_reason":stop}]});
        assert!(protocol::parse_normal(Protocol::Chat, &v).is_err());
    }
    assert!(protocol::parse_normal(
        Protocol::Gemini,
        &json!({"promptFeedback":{"blockReason":"SAFETY"}})
    )
    .is_err());
}

#[test]
fn arbitrary_error_body_is_never_returned() {
    for protocol in PROTOCOLS {
        let error = protocol::parse_normal(
            protocol,
            &json!({"error":{"message":"SECRET_BODY api_key=DO_NOT_ECHO"}}),
        )
        .unwrap_err();
        assert!(!error.contains("SECRET_BODY"));
        assert!(!error.contains("DO_NOT_ECHO"));
    }
}

#[test]
fn default_and_custom_url_joining() {
    let mut p = provider(Protocol::Chat);
    let cases = [
        (
            "https://example.test",
            "",
            "https://example.test/v1/chat/completions",
        ),
        (
            "https://example.test/v1/",
            "",
            "https://example.test/v1/chat/completions",
        ),
        (
            "https://example.test/v1/chat/completions",
            "",
            "https://example.test/v1/chat/completions",
        ),
        (
            "https://example.test/proxy/v1/",
            "/v1/custom?api-version=2026-01",
            "https://example.test/proxy/v1/custom?api-version=2026-01",
        ),
        (
            "example.test/v1",
            "custom",
            "https://example.test/v1/custom",
        ),
        (
            "https://example.test/v1",
            "https://example.test/other",
            "https://example.test/other",
        ),
    ];
    for (base, path, expected) in cases {
        p.base_url = base.into();
        p.path = path.into();
        assert_eq!(transport::endpoint(&p, false).unwrap().as_str(), expected);
    }
}

#[test]
fn protocol_endpoints_and_discovery() {
    for (protocol, tail) in [
        (Protocol::Chat, "chat/completions"),
        (Protocol::Responses, "responses"),
        (Protocol::Claude, "messages"),
        (Protocol::Gemini, "models/gemini-test:generateContent"),
    ] {
        let mut p = provider(protocol);
        p.stream = false;
        assert_eq!(
            transport::endpoint(&p, false).unwrap().as_str(),
            format!("https://example.test/v1/{tail}")
        );
        p.base_url = format!("https://example.test/v1/{tail}");
        assert_eq!(
            transport::endpoint(&p, true).unwrap().as_str(),
            "https://example.test/v1/models"
        );
    }
}

#[test]
fn gemini_url_switches_action_and_adds_sse_query() {
    let mut p = provider(Protocol::Gemini);
    p.path = "/models/{model}:generateContent?custom=1&alt=json".into();
    let url = transport::endpoint(&p, false).unwrap();
    assert_eq!(
        url.as_str(),
        "https://example.test/v1/models/gemini-test:streamGenerateContent?custom=1&alt=sse"
    );
    p.stream = false;
    p.path = "/models/{model}:streamGenerateContent?custom=1".into();
    assert_eq!(
        transport::endpoint(&p, false).unwrap().as_str(),
        "https://example.test/v1/models/gemini-test:generateContent?custom=1"
    );
}

#[test]
fn no_cross_origin_or_unsafe_urls() {
    let mut p = provider(Protocol::Chat);
    for path in [
        "https://other.test/v1/chat/completions",
        "http://example.test/v1",
        "https://example.test:444/v1",
        "//other.test/x",
        "../x",
        "%2e%2e/x",
        "\\other.test",
        "x#fragment",
        "x?api_key=TOP_SECRET",
    ] {
        p.path = path.into();
        let error = transport::endpoint(&p, false).unwrap_err();
        assert!(!error.contains("TOP_SECRET"));
    }
    p.path.clear();
    for base in [
        "http://example.test/v1",
        "http://192.168.1.2",
        "http://localhost.evil.test",
        "https://name:TOP_SECRET@example.test",
        "https://example.test?key=TOP_SECRET",
        "https://example.test/#x",
        "file:///tmp/key",
    ] {
        p.base_url = base.into();
        let error = transport::endpoint(&p, false).unwrap_err();
        assert!(!error.contains("TOP_SECRET"));
    }
}

#[test]
fn loopback_http_only_and_https_default() {
    let mut p = provider(Protocol::Chat);
    for base in [
        "http://127.0.0.1:1234/v1",
        "http://127.20.30.40/v1",
        "http://[::1]:1234/v1",
        "http://localhost:1234/v1",
    ] {
        p.base_url = base.into();
        assert!(transport::endpoint(&p, false).is_ok());
    }
    p.base_url.clear();
    assert!(transport::endpoint(&p, false)
        .unwrap()
        .as_str()
        .starts_with("https://api.openai.com/"));
}

#[test]
fn validates_model_path_before_interpolation() {
    let mut p = provider(Protocol::Gemini);
    for model in [
        "../secret",
        "models/../secret",
        "a/b",
        "a?key=x",
        "a%2fb",
        "",
        " ",
    ] {
        p.model = model.into();
        assert!(protocol::validate_model(&p).is_err());
    }
    p.model = "models/gemini-2.5-flash".into();
    assert!(protocol::validate_model(&p).is_ok());
    assert!(transport::endpoint(&p, false)
        .unwrap()
        .as_str()
        .contains("/models/gemini-2.5-flash:"));
}

#[test]
fn automatic_auth_and_sensitive_headers() {
    for (protocol, key) in [
        (Protocol::Chat, "authorization"),
        (Protocol::Responses, "authorization"),
        (Protocol::Claude, "x-api-key"),
        (Protocol::Gemini, "x-goog-api-key"),
    ] {
        let headers = transport::headers(
            &provider(protocol),
            &Secrets {
                key: "FIXTURE_KEY".into(),
                headers: BTreeMap::new(),
            },
        )
        .unwrap();
        assert_eq!(
            headers[key].to_str().unwrap(),
            if key == "authorization" {
                "Bearer FIXTURE_KEY"
            } else {
                "FIXTURE_KEY"
            }
        );
        assert!(headers[key].is_sensitive());
        if protocol == Protocol::Claude {
            assert_eq!(headers["anthropic-version"], "2023-06-01");
        }
    }
}

#[test]
fn custom_auth_and_header_overrides() {
    let mut p = provider(Protocol::Claude);
    p.auth = "x-custom-key".into();
    let s = Secrets {
        key: "new".into(),
        headers: BTreeMap::from([
            ("X-Custom-Key".into(), "old".into()),
            ("anthropic-version".into(), "2023-06-01".into()),
            ("X-Extra".into(), "extra".into()),
        ]),
    };
    let headers = transport::headers(&p, &s).unwrap();
    assert_eq!(headers["x-custom-key"], "new");
    assert!(headers["x-extra"].is_sensitive());
}

#[test]
fn rejects_header_injection_and_transport_overrides() {
    for (name, value) in [
        ("X-Api-Key", "SECRET\r\nHost: elsewhere"),
        ("Bad Name", "secret"),
        ("Host", "elsewhere"),
        ("Proxy-Authorization", "secret"),
        ("Content-Length", "0"),
        ("Cookie", "secret"),
        ("Connection", "close"),
    ] {
        let s = Secrets {
            key: String::new(),
            headers: BTreeMap::from([(name.into(), value.into())]),
        };
        let error = transport::headers(&provider(Protocol::Chat), &s).unwrap_err();
        assert!(!error.contains("SECRET"));
    }
    let s = Secrets {
        key: "SECRET\nINJECT".into(),
        headers: BTreeMap::new(),
    };
    assert!(transport::headers(&provider(Protocol::Chat), &s).is_err());
}

#[test]
fn rejects_case_insensitive_duplicate_headers() {
    let s = Secrets {
        key: String::new(),
        headers: BTreeMap::from([("X-Key".into(), "a".into()), ("x-key".into(), "b".into())]),
    };
    assert!(transport::headers(&provider(Protocol::Chat), &s).is_err());
}

#[test]
fn sse_chinese_split_at_every_byte_for_every_protocol() {
    for protocol in PROTOCOLS {
        let text = stream(protocol);
        for split in 0..=text.len() {
            let mut decoder = sse::Decoder::default();
            let mut state = protocol::StreamState::new(protocol);
            let mut output = String::new();
            for bytes in [&text.as_bytes()[..split], &text.as_bytes()[split..]] {
                for e in decoder.feed(bytes).unwrap() {
                    output.extend(state.event(&e).unwrap());
                }
            }
            assert!(state.done());
            assert_eq!(output, "你好");
            assert_eq!(state.finish().unwrap(), output);
        }
    }
}

#[test]
fn sse_bytewise_bom_crlf_comments_multiline_and_field_spacing() {
    let text="\u{feff}: keepalive\r\nid: 1\r\nretry: 10\r\nevent: message\r\ndata: {\r\ndata: \"text\": \"中文\"}\r\n\r\n";
    let mut decoder = sse::Decoder::default();
    let mut events = Vec::new();
    for byte in text.as_bytes() {
        events.extend(decoder.feed(&[*byte]).unwrap());
    }
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].name, "message");
    assert_eq!(
        serde_json::from_str::<Value>(&events[0].data).unwrap()["text"],
        "中文"
    );
}

#[test]
fn sse_lone_cr_is_supported() {
    let mut decoder = sse::Decoder::default();
    assert_eq!(
        decoder.feed(b"data: one\r\rdata: two\r\r").unwrap().len(),
        2
    );
}

#[test]
fn sse_partial_event_is_not_dispatched() {
    let mut decoder = sse::Decoder::default();
    assert!(decoder.feed(b"data: [DONE]\n").unwrap().is_empty());
}

#[test]
fn sse_rejects_invalid_utf8_and_overlarge_events() {
    assert!(sse::Decoder::default().feed(b"data: \xff\n\n").is_err());
    assert!(sse::Decoder::default()
        .feed(&vec![b'x'; 1024 * 1024 + 1])
        .is_err());
}

#[test]
fn stream_truncation_and_remote_errors_are_not_success() {
    let cases = [
        (
            Protocol::Chat,
            json!({"choices":[{"delta":{},"finish_reason":"length"}]}),
        ),
        (
            Protocol::Responses,
            json!({"type":"response.incomplete","response":{"status":"incomplete","incomplete_details":{"reason":"max_output_tokens"}}}),
        ),
        (
            Protocol::Claude,
            json!({"type":"message_delta","delta":{"stop_reason":"max_tokens"}}),
        ),
        (
            Protocol::Gemini,
            json!({"candidates":[{"finishReason":"MAX_TOKENS"}]}),
        ),
    ];
    for (protocol, value) in cases {
        let e = sse::Event {
            name: String::new(),
            data: value.to_string(),
        };
        assert_eq!(
            protocol::StreamState::new(protocol).event(&e).unwrap_err(),
            TRUNCATED
        );
    }
    for protocol in PROTOCOLS {
        let e = sse::Event {
            name: "error".into(),
            data: "SECRET_BODY".into(),
        };
        assert!(!protocol::StreamState::new(protocol)
            .event(&e)
            .unwrap_err()
            .contains("SECRET_BODY"));
    }
}

#[test]
fn responses_terminal_snapshot_is_not_duplicated() {
    let mut state = protocol::StreamState::new(Protocol::Responses);
    let first = sse::Event {
        name: String::new(),
        data: json!({"type":"response.output_text.delta","delta":"你"}).to_string(),
    };
    assert_eq!(state.event(&first).unwrap(), vec!["你"]);
    let last = sse::Event {
        name: String::new(),
        data: json!({"type":"response.completed","response":normal(Protocol::Responses,"你好")})
            .to_string(),
    };
    assert_eq!(state.event(&last).unwrap(), vec!["好"]);
    assert_eq!(state.finish().unwrap(), "你好");
}

#[test]
fn responses_inconsistent_terminal_snapshot_fails() {
    let mut state = protocol::StreamState::new(Protocol::Responses);
    state
        .event(&sse::Event {
            name: String::new(),
            data: json!({"type":"response.output_text.delta","delta":"你"}).to_string(),
        })
        .unwrap();
    assert!(state.event(&sse::Event{name:String::new(),data:json!({"type":"response.completed","response":normal(Protocol::Responses,"different")}).to_string()}).is_err());
}

#[test]
fn claude_requires_stop_reason_before_message_stop() {
    assert!(protocol::StreamState::new(Protocol::Claude)
        .event(&sse::Event {
            name: String::new(),
            data: json!({"type":"message_stop"}).to_string()
        })
        .is_err());
}

async fn read_request(socket: &mut TcpStream) -> String {
    let mut data = Vec::new();
    let mut buffer = [0u8; 4096];
    let end = loop {
        let n = socket.read(&mut buffer).await.unwrap();
        assert!(n > 0);
        data.extend_from_slice(&buffer[..n]);
        assert!(data.len() < 128 * 1024);
        if let Some(i) = data.windows(4).position(|v| v == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let header = String::from_utf8_lossy(&data[..end]);
    let length = header
        .lines()
        .find_map(|v| {
            let (k, v) = v.split_once(':')?;
            if k.eq_ignore_ascii_case("content-length") {
                v.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    while data.len() < end + length {
        let n = socket.read(&mut buffer).await.unwrap();
        assert!(n > 0);
        data.extend_from_slice(&buffer[..n]);
    }
    String::from_utf8(data).unwrap()
}

async fn mock(status: u16, content_type: &str, body: String) -> (String, JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let content_type = content_type.to_string();
    let server = tokio::spawn(async move {
        tokio::time::timeout(Duration::from_secs(5),async move {
        let(mut socket,_)=listener.accept().await.unwrap();let request=read_request(&mut socket).await;
        let response=format!("HTTP/1.1 {status} Test\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len());socket.write_all(response.as_bytes()).await.unwrap();request
    }).await.unwrap()
    });
    (format!("http://{address}/v1"), server)
}

fn request_body(request: &str) -> Value {
    serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap()
}

#[tokio::test]
async fn public_generate_all_normal_modes_with_auth() {
    for protocol in PROTOCOLS {
        let (url, server) = mock(
            200,
            "application/json",
            normal(protocol, "你好").to_string(),
        )
        .await;
        let mut p = provider(protocol);
        p.base_url = url;
        p.stream = false;
        let output = generate(
            &p,
            &Secrets {
                key: "FIXTURE_SECRET".into(),
                headers: BTreeMap::new(),
            },
            &message(),
            CancellationToken::new(),
            |_| panic!("nonstream must not emit deltas"),
        )
        .await
        .unwrap();
        assert_eq!(output, "你好");
        let request = server.await.unwrap();
        let lower = request.to_ascii_lowercase();
        assert!(lower.contains(if protocol == Protocol::Claude {
            "x-api-key: fixture_secret"
        } else if protocol == Protocol::Gemini {
            "x-goog-api-key: fixture_secret"
        } else {
            "authorization: bearer fixture_secret"
        }));
        assert!(!request.lines().next().unwrap().contains("FIXTURE_SECRET"));
        assert!(request_body(&request).is_object());
    }
}

#[tokio::test]
async fn public_generate_all_stream_modes_and_increment_only() {
    for protocol in PROTOCOLS {
        let (url, server) = mock(200, "text/event-stream; charset=utf-8", stream(protocol)).await;
        let mut p = provider(protocol);
        p.base_url = url;
        let deltas = Arc::new(Mutex::new(Vec::<String>::new()));
        let copy = deltas.clone();
        let output = generate(
            &p,
            &Secrets::default(),
            &message(),
            CancellationToken::new(),
            move |s| copy.lock().unwrap().push(s),
        )
        .await
        .unwrap();
        assert_eq!(output, "你好");
        assert_eq!(*deltas.lock().unwrap(), vec!["你", "好"]);
        server.await.unwrap();
    }
}

#[tokio::test]
async fn abrupt_eof_is_not_success_even_after_deltas() {
    let body = event(json!({"choices":[{"delta":{"content":"部分"},"finish_reason":null}]}));
    let (url, server) = mock(200, "text/event-stream", body).await;
    let mut p = provider(Protocol::Chat);
    p.base_url = url;
    assert!(generate(
        &p,
        &Secrets::default(),
        &message(),
        CancellationToken::new(),
        |_| {}
    )
    .await
    .unwrap_err()
    .contains("中断"));
    server.await.unwrap();
}

#[tokio::test]
async fn rejects_json_response_for_requested_stream() {
    let (url, server) = mock(
        200,
        "application/json",
        normal(Protocol::Chat, "你好").to_string(),
    )
    .await;
    let mut p = provider(Protocol::Chat);
    p.base_url = url;
    assert!(generate(
        &p,
        &Secrets::default(),
        &message(),
        CancellationToken::new(),
        |_| {}
    )
    .await
    .unwrap_err()
    .contains("SSE"));
    server.await.unwrap();
}

#[tokio::test]
async fn cancellation_before_validation_is_immediate() {
    let mut p = provider(Protocol::Chat);
    p.base_url = "not a url".into();
    let cancel = CancellationToken::new();
    cancel.cancel();
    assert_eq!(
        generate(&p, &Secrets::default(), &message(), cancel, |_| panic!())
            .await
            .unwrap_err(),
        CANCELLED
    );
}

#[tokio::test]
async fn cancellation_interrupts_waiting_response_headers() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (ready, wait) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        read_request(&mut socket).await;
        ready.send(()).unwrap();
        let mut byte = [0u8; 1];
        tokio::time::timeout(Duration::from_secs(2), socket.read(&mut byte))
            .await
            .unwrap()
            .unwrap()
    });
    let mut p = provider(Protocol::Chat);
    p.base_url = format!("http://{address}/v1");
    let cancel = CancellationToken::new();
    let trigger = cancel.clone();
    let task =
        tokio::spawn(
            async move { generate(&p, &Secrets::default(), &message(), cancel, |_| {}).await },
        );
    wait.await.unwrap();
    trigger.cancel();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err(),
        CANCELLED
    );
    assert_eq!(server.await.unwrap(), 0);
}

#[tokio::test]
async fn cancellation_from_delta_stops_without_terminal_success() {
    let (url, server) = mock(200, "text/event-stream", stream(Protocol::Chat)).await;
    let mut p = provider(Protocol::Chat);
    p.base_url = url;
    let cancel = CancellationToken::new();
    let trigger = cancel.clone();
    let deltas = Arc::new(Mutex::new(Vec::new()));
    let copy = deltas.clone();
    assert_eq!(
        generate(&p, &Secrets::default(), &message(), cancel, move |s| {
            copy.lock().unwrap().push(s);
            trigger.cancel();
        })
        .await
        .unwrap_err(),
        CANCELLED
    );
    assert_eq!(deltas.lock().unwrap().len(), 1);
    server.await.unwrap();
}

#[tokio::test]
async fn http_errors_are_chinese_and_redacted() {
    for status in [400, 401, 403, 404, 408, 413, 429, 500, 502, 504] {
        let (url, server) = mock(
            status,
            "text/plain",
            "SECRET_BODY <html>raw arbitrary</html>".into(),
        )
        .await;
        let mut p = provider(Protocol::Chat);
        p.base_url = url;
        let err = generate(
            &p,
            &Secrets {
                key: "SECRET_KEY".into(),
                headers: BTreeMap::new(),
            },
            &message(),
            CancellationToken::new(),
            |_| {},
        )
        .await
        .unwrap_err();
        assert!(err.contains(&format!("HTTP {status}")));
        assert!(!err.contains("SECRET"));
        assert!(!err.contains("html"));
        server.await.unwrap();
    }
}

#[tokio::test]
async fn rejects_redirect_without_touching_second_origin() {
    let second = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = second.local_addr().unwrap();
    let first = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = first.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = first.accept().await.unwrap();
        read_request(&mut socket).await;
        socket.write_all(format!("HTTP/1.1 302 Found\r\nLocation: http://{target}/steal\r\nContent-Length: 0\r\n\r\n").as_bytes()).await.unwrap();
    });
    let mut p = provider(Protocol::Chat);
    p.base_url = format!("http://{addr}/v1");
    assert!(generate(
        &p,
        &Secrets {
            key: "SECRET_KEY".into(),
            headers: BTreeMap::new()
        },
        &message(),
        CancellationToken::new(),
        |_| {}
    )
    .await
    .unwrap_err()
    .contains("重定向"));
    assert!(
        tokio::time::timeout(Duration::from_millis(100), second.accept())
            .await
            .is_err()
    );
    server.await.unwrap();
}

#[tokio::test]
async fn connection_test_uses_custom_generation_path_and_no_stream() {
    let (url, server) = mock(
        200,
        "application/json",
        normal(Protocol::Chat, "OK").to_string(),
    )
    .await;
    let mut p = provider(Protocol::Chat);
    p.base_url = url;
    p.path = "custom/test".into();
    assert!(test_connection(&p, &Secrets::default())
        .await
        .unwrap()
        .contains("连接成功"));
    let request = server.await.unwrap();
    assert!(request.starts_with("POST /v1/custom/test "));
    assert_eq!(request_body(&request)["stream"], false);
    assert_eq!(request_body(&request)["max_tokens"], 16);
}

#[tokio::test]
async fn connection_test_accepts_small_probe_truncation() {
    let (url, server) = mock(
        200,
        "application/json",
        json!({"choices":[{"message":{"content":"partial"},"finish_reason":"length"}]}).to_string(),
    )
    .await;
    let mut p = provider(Protocol::Chat);
    p.base_url = url;
    assert!(test_connection(&p, &Secrets::default())
        .await
        .unwrap()
        .contains("连接成功"));
    server.await.unwrap();
}

#[tokio::test]
async fn list_models_all_protocols_deduplicates_and_keeps_configured_models() {
    for protocol in PROTOCOLS {
        let body = if protocol == Protocol::Gemini {
            json!({"models":[{"name":"models/remote","supportedGenerationMethods":["generateContent"]},{"name":"models/embed","supportedGenerationMethods":["embedContent"]},{"name":"models/remote"}]})
        } else {
            json!({"data":[{"id":"remote"},{"id":"remote"}]})
        };
        let (url, server) = mock(200, "application/json", body.to_string()).await;
        let mut p = provider(protocol);
        p.base_url = url;
        p.model = "selected".into();
        p.models = vec!["manual".into(), "remote".into()];
        p.path = "custom/generate".into();
        assert_eq!(
            list_models(&p, &Secrets::default()).await.unwrap(),
            vec!["remote", "manual", "selected"]
        );
        assert!(server.await.unwrap().starts_with("GET /v1/models "));
    }
}

#[tokio::test]
async fn list_models_does_not_hide_auth_errors_with_configured_values() {
    let (url, server) = mock(401, "application/json", "SECRET_BODY".into()).await;
    let mut p = provider(Protocol::Chat);
    p.base_url = url;
    p.models = vec!["manual".into()];
    assert!(list_models(&p, &Secrets::default())
        .await
        .unwrap_err()
        .contains("401"));
    server.await.unwrap();
}

#[tokio::test]
async fn model_pagination_uses_escaped_tokens_for_all_protocols() {
    for protocol in PROTOCOLS {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for page in 0..2 {
                let (mut socket, _) = listener.accept().await.unwrap();
                requests.push(read_request(&mut socket).await);
                let body = if protocol == Protocol::Gemini {
                    if page == 0 {
                        json!({"models":[{"name":"models/one"}],"nextPageToken":"a&b=x"})
                    } else {
                        json!({"models":[{"name":"models/two"}]})
                    }
                } else if page == 0 {
                    json!({"data":[{"id":"one"}],"has_more":true,"last_id":"a&b=x"})
                } else {
                    json!({"data":[{"id":"two"}],"has_more":false})
                };
                let text = body.to_string();
                socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",text.len()).as_bytes()).await.unwrap();
            }
            requests
        });
        let mut p = provider(protocol);
        p.base_url = format!("http://{addr}/v1");
        p.model = String::new();
        assert_eq!(
            list_models(&p, &Secrets::default()).await.unwrap(),
            vec!["one", "two"]
        );
        let requests = server.await.unwrap();
        assert!(requests[1]
            .lines()
            .next()
            .unwrap()
            .contains(match protocol {
                Protocol::Gemini => "pageToken=a%26b%3Dx",
                Protocol::Claude => "after_id=a%26b%3Dx",
                _ => "after=a%26b%3Dx",
            }));
    }
}

#[tokio::test]
async fn normal_body_cancellation_and_limit() {
    let (url, server) = mock(200, "application/json", "x".repeat(MAX_BODY + 1)).await;
    let mut p = provider(Protocol::Chat);
    p.base_url = url;
    p.stream = false;
    assert!(generate(
        &p,
        &Secrets::default(),
        &message(),
        CancellationToken::new(),
        |_| {}
    )
    .await
    .unwrap_err()
    .contains("过大"));
    let _ = server.await;
}

#[tokio::test]
async fn cancellation_interrupts_both_json_and_stream_body_reads() {
    for streaming in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (ready, wait) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            read_request(&mut socket).await;
            let content = if streaming {
                "text/event-stream"
            } else {
                "application/json"
            };
            socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: {content}\r\nTransfer-Encoding: chunked\r\n\r\n").as_bytes()).await.unwrap();
            ready.send(()).unwrap();
            let mut buffer = [0u8; 1];
            let result = tokio::time::timeout(Duration::from_secs(2), socket.read(&mut buffer))
                .await
                .unwrap();
            assert!(matches!(result, Ok(0) | Err(_)));
        });
        let mut p = provider(Protocol::Chat);
        p.base_url = format!("http://{address}/v1");
        p.stream = streaming;
        let cancel = CancellationToken::new();
        let trigger = cancel.clone();
        let task = tokio::spawn(async move {
            generate(&p, &Secrets::default(), &message(), cancel, |_| {}).await
        });
        wait.await.unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        trigger.cancel();
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(2), task)
                .await
                .unwrap()
                .unwrap()
                .unwrap_err(),
            CANCELLED
        );
        server.await.unwrap();
    }
}

#[tokio::test]
async fn timeout_has_chinese_error_without_sensitive_details() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        read_request(&mut socket).await;
        tokio::time::sleep(Duration::from_secs(3)).await;
    });
    let mut p = provider(Protocol::Chat);
    p.base_url = format!("http://{address}/v1");
    p.path = "SECRET_PATH".into();
    p.timeout_secs = 1;
    let error = generate(
        &p,
        &Secrets {
            key: "SECRET_KEY".into(),
            headers: BTreeMap::new(),
        },
        &message(),
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap_err();
    assert!(error.contains("超时"));
    assert!(!error.contains("SECRET"));
    assert!(!error.contains(&address.to_string()));
    server.abort();
}

#[test]
fn responses_can_recover_text_from_completed_snapshot_alone() {
    let mut state = protocol::StreamState::new(Protocol::Responses);
    let e = sse::Event {
        name: "response.completed".into(),
        data: json!({"response":normal(Protocol::Responses,"你好")}).to_string(),
    };
    assert_eq!(state.event(&e).unwrap(), vec!["你好"]);
    assert!(state.done());
    assert_eq!(state.finish().unwrap(), "你好");
}

#[test]
fn stream_errors_and_empty_done_never_return_remote_content() {
    let mut state = protocol::StreamState::new(Protocol::Chat);
    let error = state
        .event(&sse::Event {
            name: String::new(),
            data: json!({"error":{"message":"SECRET_REMOTE_MESSAGE"}}).to_string(),
        })
        .unwrap_err();
    assert!(!error.contains("SECRET"));
    state
        .event(&sse::Event {
            name: String::new(),
            data: "[DONE]".into(),
        })
        .unwrap();
    assert!(state.finish().is_err());
}

#[test]
fn profile_validator_has_public_synchronous_signature_and_does_not_connect() {
    let validator: fn(&Provider, &Secrets) -> Result<(), String> = crate::validate_profile;
    let mut p = provider(Protocol::Chat);
    p.base_url = "http://127.0.0.1:9/v1".into();
    assert!(validator(&p, &Secrets::default()).is_ok());
    p.model.clear();
    assert!(validator(&p, &Secrets::default()).is_ok());
    for protocol in PROTOCOLS {
        assert!(validator(
            &provider(protocol),
            &Secrets {
                key: "sk-fixture-private-12345".into(),
                headers: BTreeMap::new()
            }
        )
        .is_ok());
    }
}

#[test]
fn profile_validator_rejects_invalid_timeouts_tokens_and_models() {
    let base = provider(Protocol::Chat);
    for timeout_secs in [0, 3601, u64::MAX] {
        let p = Provider {
            timeout_secs,
            ..base.clone()
        };
        assert!(validate_profile(&p, &Secrets::default()).is_err());
    }
    for max_tokens in [0, 1_048_577, u32::MAX] {
        let p = Provider {
            max_tokens,
            ..base.clone()
        };
        assert!(validate_profile(&p, &Secrets::default()).is_err());
    }
    for model in [" ", " padded", "bad\nmodel"] {
        let p = Provider {
            model: model.into(),
            ..base.clone()
        };
        assert!(validate_profile(&p, &Secrets::default()).is_err());
    }
    let p = Provider {
        models: vec!["good".into(), "invalid\n".into()],
        ..base.clone()
    };
    assert!(validate_profile(&p, &Secrets::default()).is_err());
    let p = Provider {
        models: vec!["good".into(); 10_001],
        ..base
    };
    assert!(validate_profile(&p, &Secrets::default()).is_err());
    let p = Provider {
        models: vec!["models/../../key".into()],
        ..provider(Protocol::Gemini)
    };
    assert!(validate_profile(&p, &Secrets::default()).is_err());
}

#[test]
fn profile_validator_rejects_key_in_raw_or_encoded_urls() {
    let s = Secrets {
        key: "sk-private-123".into(),
        headers: BTreeMap::new(),
    };
    let mut p = provider(Protocol::Chat);
    for path in [
        "custom/sk-private-123",
        "custom?token=sk-private-123",
        "custom?value=sk-private-123",
        "custom?value=%73%6b%2dprivate-123",
    ] {
        p.path = path.into();
        let error = validate_profile(&p, &s).unwrap_err();
        assert!(!error.contains(&s.key));
        assert!(!error.contains("%73"));
    }
    p.path.clear();
    p.base_url = "https://example.test/sk-private-123".into();
    assert!(validate_profile(&p, &s).is_err());
    p.base_url = "https://example.test/%73%6b%2dprivate-123".into();
    assert!(validate_profile(&p, &s).is_err());
}

#[test]
fn profile_validator_checks_credentials_supplied_only_as_headers() {
    let mut p = provider(Protocol::Chat);
    p.path = "custom/PRIVATE_TOKEN".into();
    for (name, value) in [
        ("Authorization", "Bearer PRIVATE_TOKEN"),
        ("x-api-key", "PRIVATE_TOKEN"),
        ("x-goog-api-key", "PRIVATE_TOKEN"),
        ("X-Custom-Auth", "PRIVATE_TOKEN"),
    ] {
        p.auth = if name == "X-Custom-Auth" {
            "X-Custom-Auth"
        } else {
            "auto"
        }
        .into();
        let s = Secrets {
            key: String::new(),
            headers: BTreeMap::from([(name.into(), value.into())]),
        };
        let error = validate_profile(&p, &s).unwrap_err();
        assert!(!error.contains("PRIVATE_TOKEN"));
    }
}

#[test]
fn profile_validator_rejects_unsafe_headers_paths_and_ports() {
    let mut p = provider(Protocol::Chat);
    for path in [
        "https://elsewhere.test/request",
        "//elsewhere.test/request",
        "../request",
        "x?key=not-the-active-key",
    ] {
        p.path = path.into();
        assert!(validate_profile(&p, &Secrets::default()).is_err());
    }
    p.path.clear();
    p.base_url = "http://127.0.0.1:0/v1".into();
    assert!(validate_profile(&p, &Secrets::default()).is_err());
    p = provider(Protocol::Chat);
    p.auth = "Bad Header Name".into();
    assert!(validate_profile(&p, &Secrets::default()).is_err());
    p.auth = "auto".into();
    for s in [
        Secrets {
            key: " \t".into(),
            headers: BTreeMap::new(),
        },
        Secrets {
            key: String::new(),
            headers: BTreeMap::from([("Host".into(), "SECRET".into())]),
        },
    ] {
        let error = validate_profile(&p, &s).unwrap_err();
        assert!(!error.contains("SECRET"));
    }
}
