#![allow(dead_code)]

use forge_core::{Messages, Protocol, Provider, Secrets};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    task::JoinHandle,
};

pub const FAKE_KEY: &str = "qa06-NOT-A-REAL-KEY-93e4c1";
pub const FAKE_HEADER_SECRET: &str = "qa06-NOT-A-REAL-HEADER-7db029";
pub const FIRST: &str = "你好，";
pub const SECOND: &str = "世界！";
pub const FULL: &str = "你好，世界！";
pub const DEADLINE: Duration = Duration::from_secs(8);
pub const PROTOCOLS: [Protocol; 4] = [
    Protocol::Chat,
    Protocol::Responses,
    Protocol::Claude,
    Protocol::Gemini,
];

#[derive(Clone)]
pub struct Request {
    pub method: String,
    pub target: String,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}
impl Request {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).expect("request is JSON")
    }
}

pub struct Chunk {
    pub bytes: Vec<u8>,
    pub delay: Duration,
}
pub enum Finish {
    Complete,
    Abrupt,
    Hold,
}
pub struct Reply {
    pub status: u16,
    pub content_type: &'static str,
    pub headers: Vec<(String, String)>,
    pub chunks: Vec<Chunk>,
    pub before_headers: Duration,
    pub finish: Finish,
}
impl Reply {
    pub fn json(value: Value) -> Self {
        Self::raw_json(value.to_string())
    }
    pub fn raw_json(body: String) -> Self {
        Self {
            status: 200,
            content_type: "application/json",
            headers: vec![],
            chunks: vec![Chunk {
                bytes: body.into_bytes(),
                delay: Duration::ZERO,
            }],
            before_headers: Duration::ZERO,
            finish: Finish::Complete,
        }
    }
    pub fn sse(body: String) -> Self {
        // Split every non-ASCII UTF-8 byte into its own HTTP chunk. Delays force
        // fragmentation at the transport boundary, not only at SSE event boundaries.
        let mut chunks = Vec::new();
        let bytes = body.into_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let start = i;
            if bytes[i].is_ascii() {
                while i < bytes.len() && bytes[i].is_ascii() && i - start < 17 {
                    i += 1;
                }
                chunks.push(Chunk {
                    bytes: bytes[start..i].to_vec(),
                    delay: Duration::ZERO,
                });
            } else {
                i += 1;
                chunks.push(Chunk {
                    bytes: bytes[start..i].to_vec(),
                    delay: Duration::from_millis(2),
                });
            }
        }
        Self {
            status: 200,
            content_type: "text/event-stream; charset=utf-8",
            headers: vec![],
            chunks,
            before_headers: Duration::ZERO,
            finish: Finish::Complete,
        }
    }
    pub fn hanging() -> Self {
        let mut reply = Self::sse(String::new());
        reply.before_headers = Duration::from_secs(30);
        reply.finish = Finish::Hold;
        reply
    }
}

pub struct Mock {
    pub origin: String,
    requests: Arc<Mutex<Vec<Request>>>,
    receiver: mpsc::UnboundedReceiver<()>,
    task: JoinHandle<()>,
}
impl Mock {
    pub async fn start(replies: Vec<Reply>) -> Self {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("bind loopback");
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let captured = requests.clone();
        let (sender, receiver) = mpsc::unbounded_channel();
        let task = tokio::spawn(async move {
            for reply in replies {
                let (mut stream, peer) = listener.accept().await.expect("accept mock request");
                assert!(peer.ip().is_loopback());
                stream.set_nodelay(true).unwrap();
                let request = read_request(&mut stream).await;
                captured.lock().unwrap().push(request);
                let _ = sender.send(());
                if !reply.before_headers.is_zero() {
                    tokio::time::sleep(reply.before_headers).await;
                }
                let reason = match reply.status {
                    200 => "OK",
                    401 => "Unauthorized",
                    429 => "Too Many Requests",
                    _ => "Error",
                };
                let mut header = format!("HTTP/1.1 {} {}\r\nContent-Type: {}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n", reply.status, reason, reply.content_type);
                for (key, value) in reply.headers {
                    header.push_str(&format!("{key}: {value}\r\n"));
                }
                header.push_str("\r\n");
                if stream.write_all(header.as_bytes()).await.is_err() {
                    continue;
                }
                for chunk in reply.chunks {
                    if !chunk.delay.is_zero() {
                        tokio::time::sleep(chunk.delay).await;
                    }
                    if stream
                        .write_all(format!("{:x}\r\n", chunk.bytes.len()).as_bytes())
                        .await
                        .is_err()
                    {
                        break;
                    }
                    if stream.write_all(&chunk.bytes).await.is_err() {
                        break;
                    }
                    if stream.write_all(b"\r\n").await.is_err() {
                        break;
                    }
                    let _ = stream.flush().await;
                }
                match reply.finish {
                    Finish::Complete => {
                        let _ = stream.write_all(b"0\r\n\r\n").await;
                    }
                    Finish::Abrupt => {}
                    Finish::Hold => std::future::pending::<()>().await,
                }
            }
        });
        Self {
            origin,
            requests,
            receiver,
            task,
        }
    }
    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }
    pub async fn received(&mut self) {
        tokio::time::timeout(DEADLINE, self.receiver.recv())
            .await
            .expect("request deadline")
            .expect("mock ended without request");
    }
}
impl Drop for Mock {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn read_request(stream: &mut TcpStream) -> Request {
    let mut buffer = Vec::new();
    let mut byte = [0; 4096];
    let end = loop {
        let n = tokio::time::timeout(DEADLINE, stream.read(&mut byte))
            .await
            .expect("request read timeout")
            .expect("read request");
        assert!(n > 0, "incomplete request headers");
        buffer.extend_from_slice(&byte[..n]);
        assert!(buffer.len() <= 1024 * 1024, "mock request exceeds 1 MiB");
        if let Some(i) = buffer.windows(4).position(|v| v == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let text = std::str::from_utf8(&buffer[..end]).expect("UTF-8 request headers");
    let mut lines = text.split("\r\n");
    let mut first = lines.next().unwrap().split_whitespace();
    let method = first.next().unwrap().to_owned();
    let target = first.next().unwrap().to_owned();
    let headers: BTreeMap<String, String> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.to_ascii_lowercase(), value.trim().into()))
        .collect();
    assert!(
        !headers.contains_key("transfer-encoding"),
        "test mock accepts Content-Length requests only"
    );
    let length: usize = headers
        .get("content-length")
        .map(|s| s.parse().unwrap())
        .unwrap_or(0);
    assert!(length <= 1024 * 1024);
    while buffer.len() - end < length {
        let n = tokio::time::timeout(DEADLINE, stream.read(&mut byte))
            .await
            .expect("body deadline")
            .expect("read body");
        assert!(n > 0, "incomplete request body");
        buffer.extend_from_slice(&byte[..n]);
    }
    Request {
        method,
        target,
        headers,
        body: buffer[end..end + length].to_vec(),
    }
}

pub fn provider(mock: &Mock, protocol: Protocol, stream: bool) -> Provider {
    Provider {
        id: "qa06-profile".into(),
        name: "独立 QA（假密钥）".into(),
        protocol,
        base_url: format!(
            "{}/{}",
            mock.origin,
            if protocol == Protocol::Gemini {
                "v1beta"
            } else {
                "v1"
            }
        ),
        model: "qa-model".into(),
        stream,
        timeout_secs: 3,
        max_tokens: 256,
        has_key: true,
        ..Provider::default()
    }
}
pub fn secrets() -> Secrets {
    Secrets {
        key: FAKE_KEY.into(),
        headers: BTreeMap::from([("x-qa-secret".into(), FAKE_HEADER_SECRET.into())]),
    }
}
pub fn messages() -> Messages {
    Messages {
        system: "你是中文写作助手；输出可独立使用的提示词。".into(),
        user: "为社区读书活动写邀请函，不得编造日期。".into(),
    }
}
pub fn normal(protocol: Protocol, text: &str) -> Value {
    match protocol {
        Protocol::Chat => {
            json!({"id":"qa-chat","object":"chat.completion","choices":[{"index":0,"message":{"role":"assistant","content":text},"finish_reason":"stop"}]})
        }
        Protocol::Responses => {
            json!({"id":"qa-response","object":"response","status":"completed","output":[{"type":"message","id":"qa-msg","role":"assistant","status":"completed","content":[{"type":"output_text","text":text,"annotations":[]}]}]})
        }
        Protocol::Claude => {
            json!({"id":"qa-message","type":"message","role":"assistant","content":[{"type":"text","text":text}],"stop_reason":"end_turn","usage":{"input_tokens":1,"output_tokens":6}})
        }
        Protocol::Gemini => {
            json!({"candidates":[{"content":{"role":"model","parts":[{"text":text}]},"finishReason":"STOP","index":0}]})
        }
    }
}
fn event(name: Option<&str>, data: Value) -> String {
    let prefix = name
        .map(|name| format!("event: {name}\r\n"))
        .unwrap_or_default();
    format!("{prefix}data: {data}\r\n\r\n")
}
pub fn delta(protocol: Protocol, text: &str) -> String {
    match protocol {
        Protocol::Chat => event(
            None,
            json!({"choices":[{"index":0,"delta":{"content":text},"finish_reason":null}]}),
        ),
        Protocol::Responses => event(
            Some("response.output_text.delta"),
            json!({"type":"response.output_text.delta","item_id":"qa-msg","output_index":0,"content_index":0,"delta":text}),
        ),
        Protocol::Claude => event(
            Some("content_block_delta"),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":text}}),
        ),
        Protocol::Gemini => event(
            None,
            json!({"candidates":[{"content":{"role":"model","parts":[{"text":text}]},"index":0}]}),
        ),
    }
}
pub fn stream_prelude(protocol: Protocol) -> String {
    let mut out = ": QA heartbeat\r\n\r\n".to_owned();
    if protocol == Protocol::Chat {
        out += &event(
            None,
            json!({"choices":[{"index":0,"delta":{"role":"assistant","content":""},"finish_reason":null}]}),
        );
    }
    if protocol == Protocol::Responses {
        out += &event(
            Some("response.created"),
            json!({"type":"response.created","response":{"id":"qa-response","status":"in_progress","output":[]}}),
        );
        out += &event(
            Some("response.output_item.added"),
            json!({"type":"response.output_item.added","output_index":0,"item":{"id":"qa-msg","type":"message","role":"assistant","status":"in_progress","content":[]}}),
        );
        out += &event(
            Some("response.content_part.added"),
            json!({"type":"response.content_part.added","item_id":"qa-msg","output_index":0,"content_index":0,"part":{"type":"output_text","text":"","annotations":[]}}),
        );
    }
    if protocol == Protocol::Claude {
        out += &event(
            Some("message_start"),
            json!({"type":"message_start","message":{"id":"qa-message","role":"assistant","content":[],"type":"message","usage":{"input_tokens":1,"output_tokens":0}}}),
        );
        out += &event(
            Some("content_block_start"),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
        );
    }
    out
}
pub fn complete_stream(protocol: Protocol) -> String {
    let mut out = stream_prelude(protocol);
    out += &delta(protocol, FIRST);
    if protocol == Protocol::Gemini {
        out += &event(
            None,
            json!({"candidates":[{"content":{"role":"model","parts":[{"text":SECOND}]},"finishReason":"STOP","index":0}]}),
        );
        return out;
    }
    out += &delta(protocol, SECOND);
    match protocol {
        Protocol::Chat => {
            out += &event(
                None,
                json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}),
            );
            out += "data: [DONE]\r\n\r\n";
        }
        Protocol::Responses => {
            out += &event(
                Some("response.output_text.done"),
                json!({"type":"response.output_text.done","text":FULL,"item_id":"qa-msg","output_index":0,"content_index":0}),
            );
            out += &event(
                Some("response.completed"),
                json!({"type":"response.completed","response":normal(protocol, FULL)}),
            );
        }
        Protocol::Claude => {
            out += &event(
                Some("content_block_stop"),
                json!({"type":"content_block_stop","index":0}),
            );
            out += &event(
                Some("message_delta"),
                json!({"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":6}}),
            );
            out += &event(Some("message_stop"), json!({"type":"message_stop"}));
        }
        Protocol::Gemini => unreachable!(),
    }
    out
}
pub fn stream_error(protocol: Protocol) -> String {
    let reflected = format!("credential={FAKE_KEY}; private-header={FAKE_HEADER_SECRET}");
    match protocol {
        Protocol::Chat => event(
            None,
            json!({"error":{"type":"rate_limit_error","code":"rate_limit_exceeded","message":reflected}}),
        ),
        Protocol::Responses => event(
            Some("error"),
            json!({"type":"error","code":"rate_limit_exceeded","message":reflected}),
        ),
        Protocol::Claude => event(
            Some("error"),
            json!({"type":"error","error":{"type":"rate_limit_error","message":reflected}}),
        ),
        Protocol::Gemini => event(
            None,
            json!({"error":{"code":429,"status":"RESOURCE_EXHAUSTED","message":reflected}}),
        ),
    }
}
pub fn assert_redacted(text: &str) {
    assert!(!text.contains(FAKE_KEY), "fake API key leaked");
    assert!(
        !text.contains(FAKE_HEADER_SECRET),
        "fake secret header leaked"
    );
}
pub fn assert_chinese_error(text: &str) {
    assert!(!text.trim().is_empty());
    assert!(
        text.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
        "error must contain a Chinese explanation"
    );
    assert_redacted(text);
}
pub fn capture() -> Arc<Mutex<Vec<String>>> {
    Arc::new(Mutex::new(Vec::new()))
}
pub fn callback(out: &Arc<Mutex<Vec<String>>>) -> impl Fn(String) + Send + Sync + 'static {
    let out = out.clone();
    move |text| {
        out.lock().unwrap().push(text);
    }
}
pub fn tempdir() -> tempfile::TempDir {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".tmp");
    std::fs::create_dir_all(&root).expect("create test-only temp root");
    tempfile::Builder::new()
        .prefix("qa06-")
        .tempdir_in(root)
        .expect("create isolated temp directory")
}
