# Jev Semantic Routing

The Rust Local LLM Gateway supports **semantic routing** using TypeSafe AI's Jev decision model. Instead of requiring clients to specify `<upstream>-<model>` explicitly, requests can be routed based on content analysis.

## How It Works

1. **Client sends request** with any model name (e.g., `"auto"` or `"smart-routing"`)
2. **Gateway extracts text** from the request (messages, prompt, or input)
3. **Jev decision model** evaluates the text against each upstream's `routing_description`
4. **Gateway routes** to the chosen upstream using its `default_model`
5. **Decision logged** to JSONL for audit and data mining

## Configuration

```json
{
  "upstreams": [
    {
      "name": "qwen4",
      "base_url": "http://127.0.0.1:8020/v1",
      "routing_description": "Fast general-purpose chat model. Best for conversation, creative writing, simple factual questions.",
      "default_model": "qwen4-35b-a3b-w4a16"
    },
    {
      "name": "coder",
      "base_url": "http://127.0.0.1:8001/v1",
      "routing_description": "Specialized for code generation, debugging, and technical questions.",
      "default_model": "qwen2.5-coder-32b"
    }
  ],
  "routing": {
    "enabled": true,
    "api_url": "https://api.typesafe.ai/v1/systemone",
    "model": "jev-latest",
    "timeout_ms": 250,
    "min_confidence": 0.5,
    "fallback_upstream": "qwen4",
    "instructions": "Which upstream should handle this request? Choose based on the request content and each option's description.",
    "log_decisions": true,
    "log_path": "logs/routing-decisions.jsonl",
    "log_full_state": true
  }
}
```

## Key Configuration Fields

### Per-Upstream
- `routing_description`: Plain-text description presented to Jev as routing criteria
- `default_model`: Backend model to use when this upstream is chosen by routing

### Routing Config
- `enabled`: Enable/disable semantic routing (default: `false`)
- `api_url`: Jev API endpoint (default: `https://api.typesafe.ai/v1/systemone`)
- `model`: Jev model name (default: `jev-latest`)
- `timeout_ms`: Latency budget for decision call (default: `250`, decided 2026-12-21 after live measurement)
- `min_confidence`: Minimum confidence threshold (default: `0.5`)
- `fallback_upstream`: Upstream to use on timeout/error/low confidence
- `instructions`: Question asked to Jev (default: "Which upstream should handle this request?...")
- `log_decisions`: Log routing decisions to JSONL (default: `true`)
- `log_path`: Log file path (default: `logs/routing-decisions.jsonl`)
- `log_full_state`: Log full request text, not just preview (default: `true`)

## Environment Variables

Set the Jev API key:

```bash
export TYPESAFE_API_KEY=***
```

## Routing Logic

1. **Explicit prefix takes precedence**: If model matches `<upstream>-<model>`, route directly (bypasses Jev)
2. **Semantic routing**: If no prefix match and routing enabled, call Jev with request text
3. **Confidence check**: If Jev confidence < `min_confidence`, use `fallback_upstream`
4. **Timeout/error fallback**: If Jev times out or errors, use `fallback_upstream`
5. **Decision logged**: All decisions (Jev, fallback, timeout, error) logged to JSONL

## Logging

Routing decisions are logged as JSONL with:

```json
{
  "timestamp": "2026-12-21T14:30:00Z",
  "request_id": "uuid",
  "prompt_preview": "Write a Python function to parse JSON...",
  "state": "Write a Python function to parse JSON...",
  "chosen_upstream": "coder",
  "confidence": 0.92,
  "probabilities": {"qwen4": 0.08, "coder": 0.92},
  "source": "Jev",
  "latency_ms": 45.2,
  "error": null
}
```

- `source`: `Jev` (successful decision), `Fallback` (low confidence), `Timeout`, or `Error`
- `state`: Full request text when `log_full_state: true` (for data mining)
- `prompt_preview`: First 200 chars (always logged)

## Testing

Run the end-to-end test suite:

```bash
cd rust
python3 test-routing-e2e.py
```

This starts mock Jev and upstream servers, then verifies:
- Semantic routing picks correct upstream per request content
- Routing decisions logged to JSONL
- Timeout triggers fallback upstream
- Low confidence triggers fallback
- Explicit `<upstream>-<model>` prefix bypasses Jev

## Performance

- **Jev latency (measured live, Dec 21 2026, api.typesafe.ai from this host)**:
  min 94.6ms, median 107.4ms, p95 147.8ms (5 samples)
- **100ms budget check**: only 1/5 rounds completed under 100ms — the median
  exceeds a strict 100ms budget once network round-trip is included
- **Fallback latency**: <1ms (immediate)
- **Overhead**: negligible for explicit `<upstream>-<model>` requests (prefix bypasses Jev)

### Budget implications

At `timeout_ms=100`, most Jev decisions would time out and fall back, largely
defeating semantic routing. At `timeout_ms=250` (p95 + headroom), real
decisions complete in ~110-150ms and route correctly — verified end-to-end:
code request → coder upstream, chat request → qwen4 upstream, both at
confidence 1.0, logged with `source=Jev` and full state (hybrid test: 9/9).

**Decision (2026-12-21): `timeout_ms=250`** — now the code default in
`config.rs`. Explicit-prefix requests are unaffected by the routing budget.

Jev cost is negligible ($42 per billion input tokens, output free).

## Examples

### Semantic Routing
```bash
curl http://localhost:8080/v1/chat/completions \
  -H "Content-Type: application/json" \
  -d '{
    "model": "auto",
    "messages": [{"role": "user", "content": "Write a Python function to parse JSON"}]
  }'
```
→ Jev evaluates text, routes to `coder` upstream

### Explicit Routing (bypasses Jev)
```bash
curl http://localhost:8080/v1/chat/completions \
  -H "Content-Type: application/json" \
  -d '{
    "model": "qwen4-qwen4-35b-a3b-w4a16",
    "messages": [{"role": "user", "content": "Write a haiku about autumn"}]
  }'
```
→ Routes directly to `qwen4` upstream, no Jev call

## Data Mining

The `log_full_state` option enables mining routing decisions to:
- Analyze which upstreams handle which request types
- Identify routing mismatches (requests routed to wrong upstream)
- Train better routing criteria
- A/B test different routing strategies
- Optimize `min_confidence` threshold

Example: Find all code-related requests routed to qwen4:
```bash
jq -c 'select(.chosen_upstream == "qwen4" and .state | test("code|python|function|debug"; "i"))' \
  logs/routing-decisions.jsonl
```

## Troubleshooting

**Routing not working?**
- Check `TYPESAFE_API_KEY*** is set
- Verify `routing.enabled: true` in config
- Check gateway logs for Jev API errors
- Test Jev API directly: `curl https://api.typesafe.ai/v1/systemone ...`

**Always falling back?**
- Check `min_confidence` threshold (may be too high)
- Verify `routing_description` fields are descriptive
- Review routing logs for confidence values
- Test with explicit `<upstream>-<model>` to isolate routing issues

**High latency?**
- Increase `timeout_ms` if Jev is slow
- Check network latency to `api.typesafe.ai`
- Consider local Jev deployment for lower latency

## References

- [TypeSafe AI](https://typesafe.ai)
- [Jev API Docs](https://docs.typesafe.ai)
- [Jev Choice Primitive](https://docs.typesafe.ai/primitives/choice)