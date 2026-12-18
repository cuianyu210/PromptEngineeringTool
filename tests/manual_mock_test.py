"""Tests of the manual fixture itself, NOT substitutes for Rust product tests."""
import http.client
import json
import threading
import unittest
from http.server import ThreadingHTTPServer

from manual_mock import FAKE_KEY, TEXT, Handler


class ManualFixtureTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        cls.server.daemon_threads = True
        cls.thread = threading.Thread(target=cls.server.serve_forever, daemon=True)
        cls.thread.start()

    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown()
        cls.server.server_close()
        cls.thread.join(timeout=3)

    def setUp(self):
        self.server.scenario = "normal"

    def exchange(self, path, body=None, authorized=True):
        connection = http.client.HTTPConnection("127.0.0.1", self.server.server_port, timeout=3)
        headers = {"Content-Type": "application/json"}
        if authorized:
            headers["Authorization"] = f"Bearer {FAKE_KEY}"
        try:
            connection.request("POST" if body is not None else "GET", path, json.dumps(body) if body is not None else None, headers)
            response = connection.getresponse()
            return response.status, dict(response.getheaders()), response.read()
        finally:
            connection.close()

    def test_all_protocols_stream_and_nonstream(self):
        for protocol, path in [("chat", "/v1/chat/completions"), ("responses", "/v1/responses"), ("claude", "/v1/messages"), ("gemini", "/v1beta/models/qa-model:generateContent")]:
            for streaming in (False, True):
                with self.subTest(protocol=protocol, streaming=streaming):
                    target = path.replace(":generateContent", ":streamGenerateContent?alt=sse") if streaming else path
                    status, headers, data = self.exchange(target, {"stream": streaming})
                    self.assertEqual(status, 200)
                    decoded = data.decode("utf-8", errors="strict")
                    self.assertNotIn("\ufffd", decoded)
                    if streaming:
                        self.assertIn("text/event-stream", headers["Content-Type"])
                        pieces = []
                        for line in decoded.splitlines():
                            if not line.startswith("data: ") or line == "data: [DONE]":
                                continue
                            value = json.loads(line[6:])
                            if protocol == "chat":
                                pieces.append(value["choices"][0]["delta"].get("content", ""))
                            elif protocol == "responses" and value["type"] == "response.output_text.delta":
                                pieces.append(value["delta"])
                            elif protocol == "claude" and value["type"] == "content_block_delta":
                                pieces.append(value["delta"]["text"])
                            elif protocol == "gemini":
                                pieces.append(value["candidates"][0]["content"]["parts"][0]["text"])
                        self.assertEqual("".join(pieces), TEXT)
                    else:
                        value = json.loads(decoded)
                        if protocol == "chat":
                            result = value["choices"][0]["message"]["content"]
                        elif protocol == "responses":
                            result = value["output"][0]["content"][0]["text"]
                        elif protocol == "claude":
                            result = value["content"][0]["text"]
                        else:
                            result = value["candidates"][0]["content"]["parts"][0]["text"]
                        self.assertEqual(result, TEXT)

    def test_only_documented_fake_key_is_accepted(self):
        status, _, _ = self.exchange("/v1/chat/completions", {}, authorized=False)
        self.assertEqual(status, 401)

    def test_rate_limit_has_retry_after(self):
        self.server.scenario = "rate-limit"
        status, headers, data = self.exchange("/v1/chat/completions", {})
        self.assertEqual(status, 429)
        self.assertEqual(headers["Retry-After"], "2")
        self.assertNotIn(FAKE_KEY, data.decode())

    def test_models(self):
        for path, field in [("/v1/models", "data"), ("/v1beta/models", "models")]:
            status, _, data = self.exchange(path)
            self.assertEqual(status, 200)
            self.assertTrue(json.loads(data)[field])

    def test_interrupt_has_no_complete_http_body(self):
        self.server.scenario = "interrupt"
        with self.assertRaises(http.client.IncompleteRead):
            self.exchange("/v1/chat/completions", {"stream": True})


if __name__ == "__main__":
    unittest.main(verbosity=2)
