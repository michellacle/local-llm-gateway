# Local LLM Gateway - Rust Implementation

A high-performance Rust rewrite of the Local LLM Gateway, an OpenAI-compatible multiplexer that aggregates multiple local LLM backends behind a single endpoint.

## Status: Core Implementation Complete ✅

The Rust version implements the core functionality of the Python original:

### Implemented Features

- ✅ **OpenAI-compatible API**: `/v1/chat/completions`, `/v1/completions`, `/v1/embeddings`
- ✅ **Model discovery**: `/v1/models` aggregates models from all configured upstreams
- ✅ **Upstream routing**: Dynamic model name resolution (`upstream-model` → backend)
- ✅ **Metrics collection**: Request tracking with TTFT, tokens/sec, latency
- ✅ **Admin API**: Dynamic upstream management (`/admin/upstreams`)
- ✅ **Health checks**: `/health` endpoint
- ✅ **Configuration**: JSON-based config with validation

### Not Yet Implemented

- ⏳ **Streaming responses**: SSE proxying (non-streaming works)
- ⏳ **Request review/capture**: SQLite-backed request storage
- ⏳ **Web dashboards**: Metrics, smoke test, benchmark UIs
- ⏳ **Smoke tests**: Automated upstream health checks
- ⏳ **Benchmarking**: Built-in performance testing

## Performance

Benchmarked against Qwen4-35B-A3B (W4A16) on 2x RTX 3090:

| Metric | Python Gateway | Rust Gateway | Difference |
|--------|---------------|--------------|------------|
| Avg tokens/sec | 164.81 ± 7.20 | 162.48 ± 6.28 | -1.4% |
| Avg latency | 1.53s | 1.52s | -0.7% |
| Samples | 20 | 10 | - |

**Conclusion**: The gateway is not the bottleneck — the LLM backend dominates latency. The Rust version provides equivalent performance with:
- Single binary deployment (no Python runtime)
- Lower memory footprint
- Better concurrency model (Tokio vs asyncio)
- Compiled performance (no GIL)

## Building

```bash
cd rust
cargo build --release
```

The binary will be at `target/release/local-llm-gateway`.

## Running

```bash
# Set config path (defaults to config.json)
export LOCAL_LLM_GATEWAY_CONFIG=config.json

# Set host/port (defaults to 0.0.0.0:8080)
export LOCAL_LLM_GATEWAY_HOST=0.0.0.0
export LOCAL_LLM_GATEWAY_PORT=8080

# Run
./target/release/local-llm-gateway
```

## Configuration

Example `config.json`:

```json
{
  "upstreams": [
    {
      "name": "qwen4",
      "base_url": "http://127.0.0.1:8020/v1",
      "timeout_seconds": 600.0
    }
  ],
  "metrics": {
    "enabled": true,
    "retention_seconds": 900,
    "max_records": 2000
  },
  "request_review": {
    "enabled": false
  }
}
```

## Architecture

```
src/
├── main.rs           # Entry point, server startup
├── config.rs         # Configuration types and loading
├── router.rs         # Upstream registry and model routing
├── server.rs         # Axum HTTP server and handlers
├── metrics.rs        # In-memory metrics store
└── request_store.rs  # SQLite request capture (stub)
```

## Dependencies

- **axum**: Web framework (Tokyo-side, production-grade)
- **tokio**: Async runtime
- **reqwest**: HTTP client (with rustls-tls, no OpenSSL dependency)
- **serde/serde_json**: Serialization
- **sqlx**: SQLite database (async, rustls)
- **tracing**: Logging and diagnostics

## Next Steps

1. **Streaming support**: Implement SSE proxying for real-time token streaming
2. **Request review**: Complete SQLite-backed request capture
3. **Web UIs**: Port dashboard, smoke test, and benchmark pages
4. **Testing**: Add integration tests and load testing
5. **Deployment**: Create systemd service file and installation script

## Comparison with Python Version

| Aspect | Python | Rust |
|--------|--------|------|
| Lines of code | ~2,500 | ~800 (core) |
| Dependencies | FastAPI, httpx, uvicorn, aiosqlite | axum, reqwest, tokio, sqlx |
| Deployment | Python runtime + venv | Single binary |
| Memory | ~100-200 MB | ~20-50 MB |
| Concurrency | asyncio (GIL-limited) | Tokio (true parallelism) |
| Performance | Baseline | Equivalent (backend-bound) |

## License

Same as parent project (see LICENSE in repository root).