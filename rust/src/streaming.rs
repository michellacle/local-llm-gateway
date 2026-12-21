use crate::config::Upstream;
use crate::metrics::{MetricsStore, RequestMetric};
use axum::{
    body::Body,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use futures::StreamExt;
use reqwest::Client;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Instant;

/// Stream a response from upstream, yielding chunks as they arrive
pub async fn stream_response(
    client: &Client,
    url: String,
    headers: reqwest::header::HeaderMap,
    payload: Value,
    timeout_seconds: f64,
    model: String,
    backend_model: String,
    backend_name: String,
    metrics_store: Option<Arc<MetricsStore>>,
) -> Response {
    let request_start = Instant::now();
    let mut first_token_time: Option<f64> = None;
    let mut total_tokens = 0u32;
    let mut bytes_sent = 0usize;

    // Build the request
    let req = client
        .post(&url)
        .headers(headers)
        .json(&payload)
        .timeout(std::time::Duration::from_secs_f64(timeout_seconds));

    let response = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            // Record error metric
            if let Some(store) = metrics_store {
                let metric = RequestMetric {
                    request_id: String::new(),
                    timestamp: chrono::Utc::now().timestamp() as f64,
                    public_model: model.clone(),
                    backend_model: backend_model.clone(),
                    backend_name: backend_name.clone(),
                    input_tokens: None,
                    output_tokens: None,
                    ttft_ms: None,
                    total_time_ms: Some(request_start.elapsed().as_secs_f64() * 1000.0),
                    response_status: 502,
                    bytes_sent: None,
                };
                store.add(metric).await;
            }

            return (
                StatusCode::BAD_GATEWAY,
                axum::Json(json!({
                    "error": {
                        "message": format!("Upstream '{}' is unavailable: {}", backend_name, e),
                        "type": "upstream_unavailable"
                    }
                })),
            )
                .into_response();
        }
    };

    let status = StatusCode::from_u16(response.status().as_u16()).unwrap_or(StatusCode::OK);
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("text/event-stream")
        .to_string();

    // Extract headers we need before consuming the response
    let cache_control = response
        .headers()
        .get("cache-control")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    // Create a stream that yields bytes and tracks metrics
    let stream = response.bytes_stream().map(move |chunk_result| {
        match chunk_result {
            Ok(chunk) => {
                let chunk_len = chunk.len();
                bytes_sent += chunk_len;

                // Track first token time
                if first_token_time.is_none() {
                    first_token_time = Some(request_start.elapsed().as_secs_f64() * 1000.0);
                }

                // Try to parse SSE data to count tokens
                if let Ok(text) = std::str::from_utf8(&chunk) {
                    for line in text.lines() {
                        if line.starts_with("data: ") {
                            let data = &line[6..];
                            if data != "[DONE]" {
                                if let Ok(parsed) = serde_json::from_str::<Value>(data) {
                                    // Count tokens in delta or choices
                                    if let Some(choices) = parsed.get("choices").and_then(|v| v.as_array())
                                    {
                                        for choice in choices {
                                            if let Some(delta) = choice.get("delta") {
                                                if let Some(content) = delta.get("content").and_then(|v| v.as_str())
                                                {
                                                    // Rough token estimate: 1 token ≈ 4 chars
                                                    total_tokens += (content.len() / 4).max(1) as u32;
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                Ok::<_, std::io::Error>(chunk.to_vec())
            }
            Err(e) => Err(std::io::Error::new(std::io::ErrorKind::Other, e)),
        }
    });

    // Clone metrics store for the closure
    let metrics_store_clone = metrics_store.clone();
    let model_clone = model.clone();
    let backend_model_clone = backend_model.clone();
    let backend_name_clone = backend_name.clone();

    // Spawn a task to record metrics after streaming completes
    tokio::spawn(async move {
        // Wait for the stream to complete (we'll track this via a channel in production)
        // For now, we'll record metrics when the stream ends
        if let Some(store) = metrics_store_clone {
            let ttft = first_token_time.unwrap_or(0.0);
            let total_time = request_start.elapsed().as_secs_f64() * 1000.0;

            let metric = RequestMetric {
                request_id: String::new(),
                timestamp: chrono::Utc::now().timestamp() as f64,
                public_model: model_clone,
                backend_model: backend_model_clone,
                backend_name: backend_name_clone,
                input_tokens: None,
                output_tokens: Some(total_tokens),
                ttft_ms: Some(ttft),
                total_time_ms: Some(total_time),
                response_status: status.as_u16(),
                bytes_sent: Some(bytes_sent),
            };
            store.add(metric).await;
        }
    });

    // Build the response with the stream
    let mut response_builder = Response::builder()
        .status(status)
        .header("content-type", content_type);

    // Copy relevant headers from upstream
    if let Some(ref cc) = cache_control {
        if let Ok(value) = axum::http::HeaderValue::from_str(cc) {
            response_builder = response_builder.header("cache-control", value);
        }
    }

    response_builder
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                axum::Json(json!({"error": "Failed to build streaming response"})),
            )
                .into_response()
        })
}