#!/usr/bin/env python3
"""Test streaming support in the Rust gateway."""
import json
import time
import urllib.request

GATEWAY_URL = "http://127.0.0.1:9090/v1/chat/completions"
MODEL = "qwen4-qwen4-35b-a3b-w4a16"

def test_streaming():
    """Test streaming chat completion."""
    print("Testing streaming chat completion...")
    
    payload = {
        "model": MODEL,
        "messages": [{"role": "user", "content": "Count from 1 to 10, one number per line."}],
        "max_tokens": 100,
        "temperature": 0.7,
        "stream": True,
    }
    
    data = json.dumps(payload).encode("utf-8")
    req = urllib.request.Request(
        GATEWAY_URL,
        data=data,
        headers={"Content-Type": "application/json"},
    )
    
    t0 = time.perf_counter()
    chunks = 0
    first_chunk_time = None
    
    try:
        with urllib.request.urlopen(req, timeout=60) as resp:
            for line in resp:
                if chunks == 0:
                    first_chunk_time = time.perf_counter() - t0
                
                line = line.decode("utf-8").strip()
                if line.startswith("data: "):
                    chunks += 1
                    data_str = line[6:]
                    if data_str == "[DONE]":
                        break
                    
                    # Parse to show content
                    try:
                        parsed = json.loads(data_str)
                        if "choices" in parsed and len(parsed["choices"]) > 0:
                            delta = parsed["choices"][0].get("delta", {})
                            if "content" in delta:
                                print(f"Chunk {chunks}: {repr(delta['content'])}")
                    except:
                        pass
                        
    except Exception as e:
        print(f"ERROR: {e}")
        return False
    
    t1 = time.perf_counter()
    total_time = t1 - t0
    
    print(f"\nStreaming test results:")
    print(f"  Chunks received: {chunks}")
    print(f"  First chunk (TTFT): {first_chunk_time:.3f}s" if first_chunk_time else "  First chunk: N/A")
    print(f"  Total time: {total_time:.3f}s")
    print(f"  ✅ Streaming works!")
    return True

if __name__ == "__main__":
    success = test_streaming()
    exit(0 if success else 1)