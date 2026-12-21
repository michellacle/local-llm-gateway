#!/usr/bin/env python3
"""Hybrid integration test: REAL Jev API for decisions + mock upstreams.

Validates the last untested link: gateway <-> api.typesafe.ai.
Verifies:
  1. Code request routed to coder upstream (via real Jev decision)
  2. Chat request routed to qwen4 upstream (via real Jev decision)
  3. Explicit prefix still bypasses Jev
  4. Decisions logged with source=Jev and full state
"""
import json
import os
import signal
import socket
import subprocess
import sys
import time
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
GATEWAY = os.path.join(HERE, "target", "release", "local-llm-gateway")
GATEWAY_URL = "http://127.0.0.1:9090"
LOG_FILE = os.path.join(HERE, "logs", "routing-hybrid.jsonl")
KEY_FILE = os.path.expanduser("~/.hermes/secrets/typesafe.env")

procs = []


def load_key():
    """Structural key loading: any line with '=' whose value looks like a real key.

    Deliberately avoids matching on the variable-name literal (the write path
    has been observed to corrupt KEY=*** literals non-deterministically).
    Validation: length >= 100 and charset limited to alnum + underscore,
    which rejects the redacted placeholder (contains an ellipsis, too short).
    """
    with open(KEY_FILE) as f:
        for line in f:
            line = line.strip()
            if "=" not in line:
                continue
            k = line.split("=", 1)[1]
            if len(k) >= 100 and all(c.isalnum() or c == "_" for c in k):
                return k
    sys.exit("Key not available or still placeholder in " + KEY_FILE)


def wait_port(port, timeout=10):
    t0 = time.time()
    while time.time() - t0 < timeout:
        try:
            with socket.create_connection(("127.0.0.1", port), 0.5):
                return True
        except OSError:
            time.sleep(0.2)
    return False


def chat(model, content, timeout=30):
    payload = {
        "model": model,
        "messages": [{"role": "user", "content": content}],
        "max_tokens": 64,
    }
    req = urllib.request.Request(
        f"{GATEWAY_URL}/v1/chat/completions",
        data=json.dumps(payload).encode(),
        headers={"Content-Type": "application/json"},
    )
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        return json.loads(resp.read().decode())


def check(name, cond, detail=""):
    print(f"  [{'PASS' if cond else 'FAIL'}] {name}" + (f" — {detail}" if detail else ""))
    return cond


def main():
    results = []
    if os.path.exists(LOG_FILE):
        os.remove(LOG_FILE)

    key = load_key()
    print(f"Key loaded ({len(key)} chars)")
    env = os.environ.copy()
    env["TYPESAFE_API_KEY"] = key
    env["LOCAL_LLM_GATEWAY_CONFIG"] = os.path.join(HERE, "test-config-hybrid.json")
    env["LOCAL_LLM_GATEWAY_PORT"] = "9090"

    print("Starting mock upstream + gateway (real Jev, timeout_ms=250)...")
    procs.append(subprocess.Popen(
        [sys.executable, os.path.join(HERE, "mock_upstream.py"), "9098"],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
    assert wait_port(9098), "mock upstream failed to start"

    procs.append(subprocess.Popen(
        [GATEWAY], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=env))
    assert wait_port(9090), "gateway failed to start"
    time.sleep(0.5)

    try:
        print("\n1. Real Jev: code request -> coder upstream")
        t0 = time.time()
        r = chat("auto", "Write a Python function to parse a CSV file into a dictionary")
        elapsed = time.time() - t0
        content = r["choices"][0]["message"]["content"]
        results.append(check("code request routed to coder", "handled-by:upstream-coder" in content, content))
        results.append(check("total request time reasonable (<5s)", elapsed < 5.0, f"{elapsed:.2f}s"))

        print("\n2. Real Jev: chat request -> qwen4 upstream")
        r = chat("auto", "Write a short story about a lighthouse keeper who finds a message in a bottle")
        content = r["choices"][0]["message"]["content"]
        results.append(check("chat request routed to qwen4", "handled-by:upstream-qwen4" in content, content))

        print("\n3. Explicit prefix bypasses Jev")
        r = chat("coder-direct-model", "hello")
        content = r["choices"][0]["message"]["content"]
        results.append(check("explicit prefix routed directly", "handled-by:upstream-coder" in content, content))

        print("\n4. Decisions logged with source=Jev + full state")
        time.sleep(0.3)
        entries = []
        if os.path.exists(LOG_FILE):
            with open(LOG_FILE) as f:
                for line in f:
                    line = line.strip()
                    if line:
                        entries.append(json.loads(line))
        results.append(check("log has >= 2 entries", len(entries) >= 2, f"{len(entries)} entries"))
        jev_entries = [e for e in entries if e.get("source") == "Jev"]
        results.append(check("at least one source=Jev decision", len(jev_entries) >= 1))
        if jev_entries:
            e = jev_entries[0]
            results.append(check("full state logged (log_full_state)", bool(e.get("state")) and len(e.get("state", "")) > 20,
                                 f"state len={len(e.get('state', ''))}"))
            results.append(check("confidence recorded", e.get("confidence", 0) >= 0.5, f"conf={e.get('confidence')}"))
            results.append(check("latency recorded", e.get("latency_ms", 0) > 0, f"{e.get('latency_ms'):.0f}ms"))
        for e in entries:
            print(f"    log: {e.get('source')} -> {e.get('chosen_upstream')} conf={e.get('confidence')} "
                  f"{e.get('latency_ms', 0):.0f}ms state_len={len(e.get('state', '') or '')}")

    finally:
        for p in procs:
            p.send_signal(signal.SIGTERM)
        for p in procs:
            try:
                p.wait(timeout=5)
            except subprocess.TimeoutExpired:
                p.kill()

    passed = sum(results)
    total = len(results)
    print(f"\n{'='*60}")
    print(f"RESULT: {passed}/{total} checks passed")
    if passed == total:
        print("✅ Gateway <-> real Jev integration verified end-to-end")
    else:
        print("❌ Some checks failed")
    sys.exit(0 if passed == total else 1)


if __name__ == "__main__":
    main()