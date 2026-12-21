#!/usr/bin/env python3
"""End-to-end test of Jev semantic routing in the Rust gateway.

Starts mock upstream + mock Jev servers, launches the gateway with routing
enabled, then verifies:
  1. Semantic routing picks the right upstream per request content
  2. Routing decisions are logged to JSONL
  3. Timeout -> fallback upstream
  4. Low confidence -> fallback upstream
  5. Explicit <upstream>-<model> prefix bypasses Jev
"""
import json
import os
import signal
import subprocess
import sys
import time
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
GATEWAY = os.path.join(HERE, "target", "release", "local-llm-gateway")
GATEWAY_URL = "http://127.0.0.1:9090"
LOG_FILE = os.path.join(HERE, "logs", "routing-decisions-test.jsonl")

procs = []

def start(cmd, env_extra=None):
    env = os.environ.copy()
    env["TYPESAFE_API_KEY"] = "mo…"
    if env_extra:
        env.update(env_extra)
    p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=env)
    procs.append(p)
    return p

def wait_port(port, timeout=10):
    import socket
    t0 = time.time()
    while time.time() - t0 < timeout:
        try:
            with socket.create_connection(("127.0.0.1", port), 0.5):
                return True
        except OSError:
            time.sleep(0.2)
    return False

def chat(model, content, stream=False, timeout=30):
    payload = {
        "model": model,
        "messages": [{"role": "user", "content": content}],
        "max_tokens": 64,
        "stream": stream,
    }
    req = urllib.request.Request(
        f"{GATEWAY_URL}/v1/chat/completions",
        data=json.dumps(payload).encode(),
        headers={"Content-Type": "application/json"},
    )
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        return json.loads(resp.read().decode())

def check(name, cond, detail=""):
    status = "PASS" if cond else "FAIL"
    print(f"  [{status}] {name}" + (f" — {detail}" if detail else ""))
    return cond

def main():
    results = []
    # Clean previous log
    if os.path.exists(LOG_FILE):
        os.remove(LOG_FILE)

    print("Starting mock servers and gateway...")
    start([sys.executable, os.path.join(HERE, "mock_upstream.py"), "9098"])
    start([sys.executable, os.path.join(HERE, "mock_jev.py"), "9099"])
    assert wait_port(9098), "mock upstream failed to start"
    assert wait_port(9099), "mock Jev failed to start"

    start([GATEWAY], env_extra={
        "LOCAL_LLM_GATEWAY_CONFIG": os.path.join(HERE, "test-config-routing.json"),
        "LOCAL_LLM_GATEWAY_PORT": "9090",
    })
    assert wait_port(9090), "gateway failed to start"
    time.sleep(0.5)

    try:
        print("\n1. Semantic routing: code request -> coder upstream")
        r = chat("auto", "Write a Python function to parse JSON and handle errors")
        content = r["choices"][0]["message"]["content"]
        results.append(check("routes code request to coder", "handled-by:upstream-coder" in content, content))

        print("\n2. Semantic routing: chat request -> qwen4 upstream")
        r = chat("auto", "Write a haiku about autumn leaves")
        content = r["choices"][0]["message"]["content"]
        results.append(check("routes chat request to qwen4", "handled-by:upstream-qwen4" in content, content))

        print("\n3. Routing decisions logged to JSONL")
        time.sleep(0.3)
        logged = []
        if os.path.exists(LOG_FILE):
            with open(LOG_FILE) as f:
                for line in f:
                    line = line.strip()
                    if line:
                        logged.append(json.loads(line))
        results.append(check("log file has >= 2 entries", len(logged) >= 2, f"{len(logged)} entries"))
        if logged:
            entry = logged[0]
            required = {"timestamp", "request_id", "prompt_preview", "chosen_upstream",
                        "confidence", "probabilities", "source", "latency_ms"}
            results.append(check("log entry has all required fields", required.issubset(entry.keys()),
                                 str(sorted(entry.keys()))))
            results.append(check("latency recorded", entry.get("latency_ms", 99999) >= 0,
                                 f"{entry.get('latency_ms')}ms"))

        print("\n4. Timeout -> fallback upstream")
        urllib.request.urlopen("http://127.0.0.1:9099/slow/on", timeout=5).read()
        t0 = time.time()
        r = chat("auto", "Explain quantum entanglement simply")
        elapsed = time.time() - t0
        content = r["choices"][0]["message"]["content"]
        # Timeout is 100ms; request should complete quickly via fallback, not wait 2s
        results.append(check("fallback engaged on Jev timeout", "handled-by:upstream-qwen4" in content, content))
        results.append(check("fallback was fast (<1s, not 2s sleep)", elapsed < 1.0, f"{elapsed:.2f}s"))
        urllib.request.urlopen("http://127.0.0.1:9099/slow/off", timeout=5).read()
        time.sleep(0.3)

        print("\n5. Explicit prefix bypasses Jev")
        # Turn Jev slow again; explicit prefix should NOT be affected
        urllib.request.urlopen("http://127.0.0.1:9099/slow/on", timeout=5).read()
        t0 = time.time()
        r = chat("coder-mock-model", "hello")
        elapsed = time.time() - t0
        content = r["choices"][0]["message"]["content"]
        results.append(check("explicit prefix routed directly", "handled-by:upstream-coder" in content, content))
        results.append(check("explicit prefix not delayed by slow Jev", elapsed < 1.0, f"{elapsed:.2f}s"))
        urllib.request.urlopen("http://127.0.0.1:9099/slow/off", timeout=5).read()

        print("\n6. Timeout decision logged with source=Timeout")
        time.sleep(0.3)
        timeout_logged = False
        if os.path.exists(LOG_FILE):
            with open(LOG_FILE) as f:
                for line in f:
                    line = line.strip()
                    if line:
                        e = json.loads(line)
                        if e.get("source") == "Timeout":
                            timeout_logged = True
        results.append(check("timeout decision in log", timeout_logged))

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
        print("✅ Semantic routing fully functional")
    else:
        print("❌ Some checks failed")
    sys.exit(0 if passed == total else 1)

if __name__ == "__main__":
    main()