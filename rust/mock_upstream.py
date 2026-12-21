#!/usr/bin/env python3
"""Mock OpenAI-compatible upstream that tags responses with the upstream path.

Lets the routing test verify WHICH upstream the gateway selected: each
upstream in the gateway config points at a different path on this server,
and the canned response embeds that path plus the requested model name.
"""
import json
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer


class Handler(BaseHTTPRequestHandler):
    def log_message(self, format, *args):
        pass

    def do_POST(self):
        length = int(self.headers.get("Content-Length", 0))
        body = json.loads(self.rfile.read(length) or b"{}")

        # Extract upstream tag from path like /upstream-coder/v1/chat/completions
        parts = [p for p in self.path.split("/") if p]
        tag = parts[0] if parts else "unknown"
        model = body.get("model", "unknown")
        is_stream = body.get("stream", False)

        content = f"[handled-by:{tag} model:{model}]"

        if is_stream:
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            chunk = {
                "id": "mock-1",
                "object": "chat.completion.chunk",
                "model": model,
                "choices": [{"index": 0, "delta": {"content": content}, "finish_reason": None}],
            }
            self.wfile.write(f"data: {json.dumps(chunk)}\n\ndata: [DONE]\n\n".encode())
            return

        resp = {
            "id": "mock-1",
            "object": "chat.completion",
            "model": model,
            "choices": [
                {
                    "index": 0,
                    "message": {"role": "assistant", "content": content},
                    "finish_reason": "stop",
                }
            ],
            "usage": {"prompt_tokens": 10, "completion_tokens": 12, "total_tokens": 22},
        }
        payload = json.dumps(resp).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    def do_GET(self):
        # /v1/models for discovery
        if self.path.endswith("/models"):
            resp = {"object": "list", "data": [{"id": "mock-model", "object": "model"}]}
            payload = json.dumps(resp).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)
        else:
            self.send_error(404)


if __name__ == "__main__":
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 9098
    server = HTTPServer(("127.0.0.1", port), Handler)
    print(f"Mock upstream listening on 127.0.0.1:{port}")
    server.serve_forever()