#!/usr/bin/env python3
"""Live test of the real TypeSafe Jev API from this host.

Run after placing the key in ~/.hermes/secrets/typesafe.env
(line: TYPESAFE_API_KEY=***

What it does:
  1. Loads the key (file or TYPESAFE_API_KEY env var); refuses to run on
     the redacted placeholder.
  2. Latency test: N rounds of a Choice-primitive call against
     https://api.typesafe.ai/v1/systemone; reports min/median/p95/max
     and checks against the 100ms budget.
  3. Routing sanity: shows which upstream Jev picks for three sample
     prompts (code / chat / ambiguous) with confidence + probabilities.

Usage: python3 test-jev-live.py [--rounds N]
"""
import json
import os
import statistics
import sys
import time
import urllib.error
import urllib.request

KEY_FILE = os.path.expanduser("~/.hermes/secrets/typesafe.env")
API_URL = "https://api.typesafe.ai/v1/systemone"
MODEL = "jev-latest"
BUDGET_MS = 100.0

INSTRUCTIONS = (
    "Which upstream should handle this request? Choose based on the request "
    "content and each option's description."
)
CRITERIA = {
    "qwen4": (
        "Fast general-purpose chat model. Best for conversation, creative "
        "writing, simple factual questions, and everyday tasks."
    ),
    "coder": (
        "Specialized for code generation, debugging, and technical questions. "
        "Excellent at Python, JavaScript, Rust, APIs, and parsing data formats "
        "like JSON."
    ),
}

SAMPLES = [
    ("code", "Write a Python function that parses a JSON config file and validates its schema."),
    ("chat", "Write a short poem about morning coffee."),
    ("ambiguous", "What's the capital of France?"),
]


def load_key() -> str:
    key = None
    if os.path.exists(KEY_FILE):
        with open(KEY_FILE) as f:
            for line in f:
                line = line.strip()
                if line.startswith("TYPESAFE_API_KEY="):
                    key = line.split("=", 1)[1].strip()
    key = key or os.environ.get("TYPESAFE_API_KEY", "").strip()
    if not key or "\u2026" in key or len(key) < 40:
        sys.exit(
            "KEY NOT SET: the file still holds the redacted placeholder or is missing.\n"
            f"Expected {KEY_FILE} to contain: TYPESAFE_API_KEY=***\n"
            "Save it with:  umask 077; read -rs -p 'Jev key: ' K; echo; "
            "printf 'TYPESAFE_API_KEY=%s\\n' \"$K\" > ~/.hermes/secrets/typesafe.env; "
            "chmod 600 ~/.hermes/secrets/typesafe.env; unset K"
        )
    return key


def jev_request(key: str, state: str):
    body = json.dumps(
        {
            "model": MODEL,
            "state": state,
            "questions": {"best_upstream": {"type": "choice", "instructions": INSTRUCTIONS, "criteria": CRITERIA}},
        }
    ).encode()
    req = urllib.request.Request(
        API_URL,
        data=body,
        headers={
            "Authorization": f"Bearer {key}",
            "Content-Type": "application/json",
        },
    )
    t0 = time.perf_counter()
    with urllib.request.urlopen(req, timeout=15) as resp:
        payload = json.loads(resp.read().decode())
    ms = (time.perf_counter() - t0) * 1000.0
    return payload, ms


def main():
    rounds = 5
    if "--rounds" in sys.argv:
        rounds = int(sys.argv[sys.argv.index("--rounds") + 1])

    key = load_key()
    print(f"Key loaded ({len(key)} chars, from {'env' if os.environ.get('TYPESAFE_API_KEY') else KEY_FILE})")

    # --- Latency test ---
    print(f"\n=== Latency: {rounds} rounds against {API_URL} (budget {BUDGET_MS:.0f}ms) ===")
    latencies = []
    first_answer = None
    for i in range(rounds):
        try:
            payload, ms = jev_request(key, SAMPLES[0][1])
            latencies.append(ms)
            if first_answer is None:
                first_answer = payload
            ans = payload.get("answers", {}).get("best_upstream", {})
            print(f"  round {i+1}: {ms:7.1f} ms  choice={ans.get('choice')}  confidence={ans.get('confidence')}")
        except urllib.error.HTTPError as e:
            detail = e.read().decode()[:300]
            print(f"  round {i+1}: HTTP {e.code} — {detail}")
            if e.code == 401:
                sys.exit("\nAUTH FAILED: key rejected by api.typesafe.ai. Check/rotate the key.")
            if e.code == 429:
                print("Rate limited — continuing with remaining rounds...")
            continue
        except Exception as e:
            print(f"  round {i+1}: ERROR — {e}")
            continue

    if latencies:
        latencies.sort()
        med = statistics.median(latencies)
        p95 = latencies[min(int(len(latencies) * 0.95), len(latencies) - 1)]
        print(f"\n  min={latencies[0]:.1f}ms  median={med:.1f}ms  p95={p95:.1f}ms  max={latencies[-1]:.1f}ms")
        print(f"  rounds under {BUDGET_MS:.0f}ms budget: {sum(1 for x in latencies if x <= BUDGET_MS)}/{len(latencies)}")
        verdict = "WITHIN" if med <= BUDGET_MS else "OVER"
        print(f"  verdict: median {verdict} the {BUDGET_MS:.0f}ms budget")
    else:
        print("\n  No successful rounds — cannot assess latency.")
        sys.exit(1)

    # --- Routing sanity ---
    print("\n=== Routing sanity (single call per sample) ===")
    for label, state in SAMPLES:
        try:
            payload, ms = jev_request(key, state)
            ans = payload.get("answers", {}).get("best_upstream", {})
            probs = ans.get("probabilities", {})
            print(f"  [{label:9s}] {ms:6.1f}ms -> {ans.get('choice')} (confidence {ans.get('confidence')}) probs={probs}")
        except Exception as e:
            print(f"  [{label:9s}] ERROR — {e}")

    print("\nDone. If latency and choices look right, next step is the hybrid gateway test")
    print("(real Jev decisions + mock upstreams), then real upstreams.")


if __name__ == "__main__":
    main()