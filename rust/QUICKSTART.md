# Local LLM Gateway - Rust Conversion

## Quick Start

```bash
cd rust
cargo build --release
./target/release/local-llm-gateway
```

## Status

**Core implementation complete** — OpenAI-compatible proxy with model discovery, metrics, and admin API.

**Performance**: ~162 tok/s (equivalent to Python version, backend-bound)

**Not yet implemented**: Streaming (SSE), request review, web dashboards

See `CONVERSION_STATUS.md` for full details and roadmap.

## Architecture

- **Web framework**: Axum 0.7 + Tokio
- **HTTP client**: reqwest (rustls, no OpenSSL)
- **Database**: SQLite via sqlx (async)
- **Config**: JSON with serde validation

## Benchmark Comparison

| Metric | Python | Rust |
|--------|--------|------|
| Avg tok/s | 164.81 ± 7.20 | 162.48 ± 6.28 |
| Avg latency | 1.53s | 1.52s |
| Binary size | N/A | ~15 MB |
| Memory | ~150 MB | ~30 MB |

**Conclusion**: Gateway is not the bottleneck — LLM backend dominates. Rust provides equivalent performance with simpler deployment.

## Next Steps

1. Implement streaming SSE proxy (highest priority)
2. Wire up request review capture
3. Port web dashboards
4. Add smoke tests and CLI

## Testing

```bash
# Run benchmark
python3 bench-gateway.py

# Manual test
curl http://127.0.0.1:8080/health
curl http://127.0.0.1:8080/v1/models
```

## License

Same as parent project.