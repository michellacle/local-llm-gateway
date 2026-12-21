#!/usr/bin/env python3
"""Mock TypeSafe Jev API for testing the gateway's semantic routing.

Mimics POST /v1/systemone with the Choice primitive. Selects the option
whose criteria keywords best match the state text (deliberately simple,
so tests are deterministic). Supports:
  - normal decision (high confidence)
  - ambiguous state -> low confidence (tests min_confidence fallback)
  - /slow mode -> delays past the gateway timeout (tests timeout fallback)
"""
import json
import re
import time
from http.server import BaseHTTPRequestHandler, HTTPServer

SLOW = False

# Keyword hints per upstream name, used only by the mock to pick deterministically.
HINTS = {
    "qwen4": ["conversation", "creative", "write", "story", "chat", "simple", "question", "explain", "haiku", "general"],
    "coder": ["code", "python", "function", "debug", "program", "rust", "javascript", "bug", "implement", "script", "api", "json"],
}

def pick(state: str):
    text = state.lower()
    scores = {}
    for name, keywords in HINTS.items():
        scores[name] = sum(1 for kw in keywords if kw in text)
    best = max(scores.keys(), key=lambda k: scores[k])
    best_score = scores[best]
    total = sum(scores.values()) or 1
    if best_score == 0:
        # Nothing matched: spread probability, low confidence
        probs = {name: round(1.0 / len(scores), 3) for name in scores}
        confidence = 0.1
        choice = best
    else:
        probs = {name: round(s / total, 3) for name, s in scores.items()}
        confidence = round(min(1.0, best_score / 3.0), 3)
        choice = best
    return choice, probs, confidence

class Handler(BaseHTTPRequestHandler):
    def log_message(self, format, *args):
        pass  # quiet

    def do_POST(self):
        if self.path != "/v1/systemone":
            self.send_error(404)
            return
        length = int(self.headers.get("Content-Length", 0))
        body = json.loads(self.rfile.read(length) or b"{}")

        # Auth check mirrors the real API shape
        auth = self.headers.get("Authorization", "")
        if not auth.startswith("Bearer "):
            self.send_response(401)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(json.dumps({"error": "missing bearer token"}).encode())
            return

        if SLOW:
            time.sleep(2)  # exceed the gateway's 100ms budget

        state = body.get("state", "")
        questions = body.get("questions", {})
        answers = {}
        for qid, q in questions.items():
            if q.get("type") == "choice":
                criteria = q.get("criteria", {})
                # Map mock upstream names onto whatever criteria keys were sent
                choice, probs, confidence = pick(state)
                if choice not in criteria:
                    choice = next(iter(criteria), "unknown")
                    probs = {k: round(1.0 / max(len(criteria), 1), 3) for k in criteria}
                    confidence = 0.9 if len(criteria) == 1 else 0.4
                answers[qid] = {
                    "type": "choice",
                    "choice": choice,
                    "confidence": confidence,
                    "probabilities": probs,
                }
            elif q.get("type") == "noul":
                answers[qid] = {"type": "noul", "noul": 0.9}

        resp = {
            "model": body.get("model", "jev-mock"),
            "answers": answers,
            "usage": {"input_tokens": 100, "output_tokens": 10},
        }
        payload = json.dumps(resp).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    def do_GET(self):
        global SLOW
        if self.path == "/slow/on":
            SLOW = True
            self.send_response(200); self.end_headers(); self.wfile.write(b"slow on")
        elif self.path == "/slow/off":
            SLOW = False
            self.send_response(200); self.end_headers(); self.wfile.write(b"slow off")
        else:
            self.send_error(404)

if __name__ == "__main__":
    import sys
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 9099
    server = HTTPServer(("127.0.0.1", port), Handler)
    print(f"Mock Jev listening on 127.0.0.1:{port}")
    server.serve_forever()