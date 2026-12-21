#!/usr/bin/env python3
"""Benchmark Rust vs Python gateway performance."""
import json
import time
import urllib.request
from statistics import mean, stdev

GATEWAY_URL = "http://127.0.0.1:9090/v1/chat/completions"
MODEL = "qwen4-qwen4-35b-a3b-w4a16"

PROMPTS = [
    "Explain the difference between supervised and unsupervised learning.",
    "Write a haiku about autumn.",
    "What are the main causes of the French Revolution?",
    "Describe the process of photosynthesis in detail.",
    "How does a neural network learn?",
    "What is the capital of Australia?",
    "Explain quantum entanglement to a 10-year-old.",
    "Write a short story about a robot discovering emotions.",
    "What are the pros and cons of remote work?",
    "Describe the water cycle.",
]

def measure_sample(prompt: str) -> dict:
    """Send one request and measure tokens/sec."""
    payload = {
        "model": MODEL,
        "messages": [{"role": "user", "content": prompt}],
        "max_tokens": 256,
        "temperature": 0.7,
        "stream": False,
    }
    data = json.dumps(payload).encode("utf-8")
    req = urllib.request.Request(
        GATEWAY_URL,
        data=data,
        headers={"Content-Type": "application/json"},
    )
    
    t0 = time.perf_counter()
    with urllib.request.urlopen(req, timeout=120) as resp:
        result = json.loads(resp.read().decode("utf-8"))
    t1 = time.perf_counter()
    
    # Extract token counts from response
    usage = result.get("usage", {})
    prompt_tokens = usage.get("prompt_tokens", 0)
    completion_tokens = usage.get("completion_tokens", 0)
    
    latency = t1 - t0
    tokens_per_sec = completion_tokens / latency if latency > 0 else 0
    
    return {
        "prompt_tokens": prompt_tokens,
        "completion_tokens": completion_tokens,
        "latency_sec": latency,
        "tokens_per_sec": tokens_per_sec,
    }

def main():
    print(f"Benchmarking Rust gateway at {GATEWAY_URL}")
    print(f"Running {len(PROMPTS)} samples...\n")
    
    results = []
    for i, prompt in enumerate(PROMPTS, 1):
        print(f"[{i:2d}/{len(PROMPTS)}] {prompt[:60]}...")
        try:
            result = measure_sample(prompt)
            results.append(result)
            print(f"      → {result['completion_tokens']} tokens in {result['latency_sec']:.2f}s = {result['tokens_per_sec']:.1f} tok/s")
        except Exception as e:
            print(f"      → ERROR: {e}")
    
    if not results:
        print("\nNo successful samples.")
        return
    
    # Aggregate stats
    tps_values = [r["tokens_per_sec"] for r in results]
    latency_values = [r["latency_sec"] for r in results]
    completion_tokens = [r["completion_tokens"] for r in results]
    
    print("\n" + "="*70)
    print("RUST GATEWAY RESULTS")
    print("="*70)
    print(f"Samples:           {len(results)}")
    print(f"Avg tokens/sec:    {mean(tps_values):.2f} ± {stdev(tps_values):.2f}")
    print(f"Min tokens/sec:    {min(tps_values):.2f}")
    print(f"Max tokens/sec:    {max(tps_values):.2f}")
    print(f"Avg latency:       {mean(latency_values):.2f}s")
    print(f"Avg completion:    {mean(completion_tokens):.1f} tokens")
    print(f"Total tokens:      {sum(completion_tokens)}")
    print("="*70)
    print("\nComparison with Python gateway (previous benchmark):")
    print("  Python: 164.81 ± 7.20 tok/s")
    print(f"  Rust:   {mean(tps_values):.2f} ± {stdev(tps_values):.2f} tok/s")
    print(f"  Speedup: {mean(tps_values) / 164.81:.2f}x")

if __name__ == "__main__":
    main()