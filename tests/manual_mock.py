#!/usr/bin/env python3
"""Loopback-only, fake-key-only fixture for manual UI/clipboard acceptance."""
import argparse
import json
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

TEXT = (
    "你是一名社区活动策划。\n"
    "任务：为首次参与的居民撰写读书活动邀请函。\n"
    "已知信息：活动日期尚未确定。\n"
    "要求：说明参与方式与无障碍支持；不得编造时间、地点或联系方式。\n"
    "待补充：[活动日期]、[地点]、[报名方式]。\n"
    "输出：标题、正文、行动指引。"
)
FAKE_KEY = "qa06-NOT-A-REAL-KEY-93e4c1"


def event(value, name=None):
    prefix = f"event: {name}\r\n" if name else ""
    return f"{prefix}data: {json.dumps(value, ensure_ascii=False)}\r\n\r\n"


def normal(protocol, text):
    if protocol == "chat":
        return {"choices": [{"index": 0, "message": {"role": "assistant", "content": text}, "finish_reason": "stop"}]}
    if protocol == "responses":
        return {"id": "qa-response", "status": "completed", "output": [{"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": text}]}]}
    if protocol == "claude":
        return {"type": "message", "role": "assistant", "content": [{"type": "text", "text": text}], "stop_reason": "end_turn"}
    return {"candidates": [{"index": 0, "content": {"role": "model", "parts": [{"text": text}]}, "finishReason": "STOP"}]}


def delta(protocol, text, done=False):
    if protocol == "chat":
        return event({"choices": [{"index": 0, "delta": {"content": text}, "finish_reason": None}]})
    if protocol == "responses":
        return event({"type": "response.output_text.delta", "delta": text, "item_id": "qa-message", "output_index": 0, "content_index": 0}, "response.output_text.delta")
    if protocol == "claude":
        return event({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": text}}, "content_block_delta")
    value = {"candidates": [{"index": 0, "content": {"role": "model", "parts": [{"text": text}]}}]}
    if done:
        value["candidates"][0]["finishReason"] = "STOP"
    return event(value)


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_args):
        # Never log request headers/body/path, even when a user misconfigures UI.
        pass

    def send_json(self, value, status=200):
        data = json.dumps(value, ensure_ascii=False).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        if status == 429:
            self.send_header("Retry-After", "2")
        self.end_headers()
        self.wfile.write(data)

    def authenticated(self):
        keys = [self.headers.get("Authorization", "").removeprefix("Bearer "), self.headers.get("x-api-key", ""), self.headers.get("x-goog-api-key", "")]
        return FAKE_KEY in keys

    def do_GET(self):
        if not self.authenticated():
            self.send_json({"error": {"message": "Only the documented QA fake key is accepted"}}, 401)
            return
        if self.server.scenario == "rate-limit":
            self.send_json({"error": {"type": "rate_limit_error", "message": "QA fixture limit"}}, 429)
            return
        if self.path.split("?")[0] == "/v1beta/models":
            self.send_json({"models": [{"name": "models/qa-model", "supportedGenerationMethods": ["generateContent"]}]})
        elif self.path.split("?")[0] == "/v1/models":
            self.send_json({"data": [{"id": "qa-model"}]})
        else:
            self.send_json({"error": {"message": "Unknown QA path"}}, 404)

    def do_POST(self):
        try:
            self.handle_post()
        except (BrokenPipeError, ConnectionResetError, TimeoutError):
            self.close_connection = True

    def handle_post(self):
        length = int(self.headers.get("Content-Length", "0"))
        if not 0 < length <= 1024 * 1024:
            self.send_json({"error": {"message": "Bad request size"}}, 400)
            return
        try:
            body = json.loads(self.rfile.read(length))
        except (ValueError, UnicodeError):
            self.send_json({"error": {"message": "Bad JSON"}}, 400)
            return
        if not self.authenticated():
            self.send_json({"error": {"message": "Only the documented QA fake key is accepted"}}, 401)
            return
        path = self.path.split("?")[0]
        protocol = {"/v1/chat/completions": "chat", "/v1/responses": "responses", "/v1/messages": "claude"}.get(path)
        if path.startswith("/v1beta/models/qa-model:"):
            protocol = "gemini"
        if protocol is None:
            self.send_json({"error": {"message": "Unknown QA path"}}, 404)
            return
        if self.server.scenario == "rate-limit":
            self.send_json({"error": {"type": "rate_limit_error", "message": "QA fixture limit"}}, 429)
            return
        streaming = bool(body.get("stream")) or ":streamGenerateContent" in path
        if not streaming:
            if self.server.scenario == "slow":
                time.sleep(10)
            self.send_json(normal(protocol, TEXT))
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream; charset=utf-8")
        self.send_header("Transfer-Encoding", "chunked")
        self.send_header("Connection", "close")
        self.end_headers()
        self.close_connection = True

        def write(frame):
            data = frame.encode("utf-8")
            # Seven-byte chunks deliberately split some UTF-8 code points.
            for index in range(0, len(data), 7):
                chunk = data[index:index + 7]
                self.wfile.write(f"{len(chunk):x}\r\n".encode("ascii") + chunk + b"\r\n")
                self.wfile.flush()

        if protocol == "claude":
            write(event({"type": "message_start", "message": {"id": "qa-message", "type": "message", "role": "assistant", "content": [], "usage": {"input_tokens": 1, "output_tokens": 0}}}, "message_start"))
            write(event({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}, "content_block_start"))
        elif protocol == "responses":
            write(event({"type": "response.created", "response": {"id": "qa-response", "status": "in_progress", "output": []}}, "response.created"))

        parts = [TEXT[index:index + 16] for index in range(0, len(TEXT), 16)]
        for index, part in enumerate(parts):
            write(delta(protocol, part, done=index == len(parts) - 1))
            if self.server.scenario == "interrupt":
                return  # No terminal event or closing HTTP chunk: intentional truncation.
            time.sleep(1 if self.server.scenario == "slow" else 0.08)
        if protocol == "chat":
            write(event({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]}))
            write("data: [DONE]\r\n\r\n")
        elif protocol == "responses":
            write(event({"type": "response.completed", "response": normal(protocol, TEXT)}, "response.completed"))
        elif protocol == "claude":
            write(event({"type": "message_delta", "delta": {"stop_reason": "end_turn"}}, "message_delta"))
            write(event({"type": "message_stop"}, "message_stop"))
        self.wfile.write(b"0\r\n\r\n")
        self.wfile.flush()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=8765)
    parser.add_argument("--scenario", choices=["normal", "rate-limit", "interrupt", "slow"], default="normal")
    args = parser.parse_args()
    with ThreadingHTTPServer(("127.0.0.1", args.port), Handler) as server:
        server.daemon_threads = True
        server.scenario = args.scenario
        print(f"QA fixture listening on 127.0.0.1:{server.server_port}; scenario={args.scenario}; fake key only", flush=True)
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass


if __name__ == "__main__":
    main()
