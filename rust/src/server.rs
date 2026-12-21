use crate::config::AppConfig;
use crate::metrics::{MetricsStore, RequestMetric};
use crate::request_store::RequestStore;
use crate::router::UpstreamRegistry;
use crate::routing::JevRouter;
use crate::streaming::stream_response;
use anyhow::Result;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use reqwest::Client;
use reqwest::header::{HeaderMap as ReqwestHeaderMap, HeaderName, HeaderValue};
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::RwLock;

/// Extract a text representation of the request for the decision model.
/// Handles chat/completions (messages), completions (prompt), and embeddings (input).
fn extract_request_text(payload: &Value) -> String {
    // chat/completions: concatenate message contents
    if let Some(messages) = payload.get("messages").and_then(|v| v.as_array()) {
        let mut parts = Vec::new();
        for msg in messages {
            if let Some(content) = msg.get("content").and_then(|v| v.as_str()) {
                parts.push(content.to_string());
            }
        }
        if !parts.is_empty() {
            return parts.join("\n");
        }
    }
    // completions: prompt (string or array)
    if let Some(prompt) = payload.get("prompt") {
        if let Some(s) = prompt.as_str() {
            return s.to_string();
        }
        if let Some(arr) = prompt.as_array() {
            let parts: Vec<String> = arr.iter().filter_map(|v| v.as_str()).map(|s| s.to_string()).collect();
            if !parts.is_empty() {
                return parts.join("\n");
            }
        }
    }
    // embeddings: input (string or array)
    if let Some(input) = payload.get("input") {
        if let Some(s) = input.as_str() {
            return s.to_string();
        }
        if let Some(arr) = input.as_array() {
            let parts: Vec<String> = arr.iter().filter_map(|v| v.as_str()).map(|s| s.to_string()).collect();
            if !parts.is_empty() {
                return parts.join("\n");
            }
        }
    }
    String::new()
}

/// Shared application state
pub struct AppState {
    pub config: AppConfig,
    pub registry: Arc<RwLock<UpstreamRegistry>>,
    pub metrics_store: Option<MetricsStore>,
    pub request_store: Option<RequestStore>,
    pub http_client: Client,
    pub jev_router: Option<Arc<JevRouter>>,
}

/// Create the Axum router
pub fn create_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/v1/models", get(list_models))
        .route("/metrics", get(get_metrics))
        .route("/v1/chat/completions", post(chat_completions))
        .route("/v1/completions", post(completions))
        .route("/v1/embeddings", post(embeddings))
        .route("/admin/upstreams", get(admin_list_upstreams).post(admin_add_upstream))
        .route("/admin/upstreams/:name", delete(admin_delete_upstream))
        .route("/admin/reload", post(admin_reload))
        .with_state(state)
}

/// Health check endpoint
async fn health(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let registry = state.registry.read().await;
    Json(json!({
        "status": "ok",
        "upstreams": registry.list_upstreams()
    }))
}

/// List all models from all upstreams
async fn list_models(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let registry = state.registry.read().await;
    let upstreams = registry.upstreams().to_vec();
    drop(registry);

    let mut data = Vec::new();
    let mut errors = Vec::new();

    for upstream in &upstreams {
        let url = format!("{}/models", upstream.normalized_base_url());
        let mut headers = ReqwestHeaderMap::new();
        if let Some(ref key) = upstream.api_key {
            if let Ok(value) = HeaderValue::from_str(key) {
                headers.insert("authorization", value);
            }
        }

        match state
            .http_client
            .get(&url)
            .headers(headers)
            .timeout(std::time::Duration::from_secs_f64(upstream.timeout_seconds))
            .send()
            .await
        {
            Ok(resp) => {
                if let Ok(body) = resp.json::<Value>().await {
                    if let Some(models) = body.get("data").and_then(|v| v.as_array()) {
                        for model in models {
                            if let Some(model_id) = model.get("id").and_then(|v| v.as_str()) {
                                let mut public_model = model.clone();
                                public_model["id"] = json!(format!("{}-{}", upstream.name, model_id));
                                public_model["owned_by"] = json!(upstream.name);
                                data.push(public_model);
                            }
                        }
                    }
                }
            }
            Err(e) => {
                errors.push(json!({
                    "upstream": upstream.name,
                    "message": e.to_string()
                }));
            }
        }
    }

    let mut result = json!({
        "object": "list",
        "data": data
    });

    if !errors.is_empty() {
        result["warnings"] = json!(errors);
    }

    Json(result)
}

/// Chat completions proxy
async fn chat_completions(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Response {
    proxy_openai_request(&state, headers, payload, "/chat/completions").await
}

/// Completions proxy
async fn completions(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Response {
    proxy_openai_request(&state, headers, payload, "/completions").await
}

/// Embeddings proxy
async fn embeddings(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Response {
    proxy_openai_request(&state, headers, payload, "/embeddings").await
}

/// Core proxy logic
async fn proxy_openai_request(
    state: &Arc<AppState>,
    headers: HeaderMap,
    mut payload: Value,
    upstream_path: &str,
) -> Response {
    let model = match payload.get("model").and_then(|v| v.as_str()) {
        Some(m) => m.to_string(),
        None => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "Request body must include a string 'model'"})),
            )
                .into_response();
        }
    };

    let is_stream = payload.get("stream").and_then(|v| v.as_bool()).unwrap_or(false);

    // Resolve upstream: explicit `<upstream>-<model>` prefix first, then Jev semantic routing.
    let (upstream, backend_model) = {
        let registry = state.registry.read().await;
        match registry.get_upstream(&model) {
            Ok(result) => (
                crate::config::Upstream {
                    name: result.0.name.clone(),
                    base_url: result.0.base_url.clone(),
                    api_key: result.0.api_key.clone(),
                    timeout_seconds: result.0.timeout_seconds,
                    routing_description: result.0.routing_description.clone(),
                    default_model: result.0.default_model.clone(),
                },
                result.1.clone(),
            ),
            Err(_) => {
                // No explicit prefix match. Try Jev semantic routing if available.
                let request_text = extract_request_text(&payload);
                let routing_available = state.jev_router.is_some() && !request_text.trim().is_empty();
                if routing_available {
                    let router = state.jev_router.as_ref().unwrap();
                    let request_id = uuid::Uuid::new_v4().to_string();
                    let decision = router.route(&request_text, registry.upstreams()).await;

                    // Log the decision for audit/mining (fire-and-forget)
                    if let Err(e) = router.log_decision(&decision, &request_text, &request_id).await {
                        tracing::warn!("Failed to log routing decision: {}", e);
                    }

                    // Find the chosen upstream and use its default_model
                    match registry.upstreams().iter().find(|u| u.name == decision.upstream) {
                        Some(u) => {
                            let bm = u.default_model.clone().unwrap_or_else(|| model.clone());
                            tracing::info!(
                                "Jev routed '{}' -> upstream '{}' (confidence {:.2}, source {:?}, {:.0}ms)",
                                model, decision.upstream, decision.confidence, decision.source, decision.latency_ms
                            );
                            (
                                crate::config::Upstream {
                                    name: u.name.clone(),
                                    base_url: u.base_url.clone(),
                                    api_key: u.api_key.clone(),
                                    timeout_seconds: u.timeout_seconds,
                                    routing_description: u.routing_description.clone(),
                                    default_model: u.default_model.clone(),
                                },
                                bm,
                            )
                        }
                        None => {
                            return (
                                StatusCode::NOT_FOUND,
                                Json(json!({
                                    "error": {
                                        "message": format!("Jev chose upstream '{}' which is not configured", decision.upstream),
                                        "available_upstreams": registry.list_upstreams()
                                    }
                                })),
                            )
                                .into_response();
                        }
                    }
                } else {
                    // No routing available: return the original not-found error
                    return (
                        StatusCode::NOT_FOUND,
                        Json(json!({
                            "error": {
                                "message": format!("Model '{}' not found. Use '<upstream>-<model>' format or enable Jev routing.", model),
                                "expected_format": "<upstream>-<model>",
                                "available_upstreams": registry.list_upstreams()
                            }
                        })),
                    )
                        .into_response();
                }
            }
        }
    };

    // Rewrite model name
    payload["model"] = json!(backend_model);

    // Build request
    let url = format!("{}{}", upstream.normalized_base_url(), upstream_path);
    let mut req_headers = ReqwestHeaderMap::new();

    // Copy non-hop-by-hop headers
    for (name, value) in headers.iter() {
        let name_str = name.as_str().to_lowercase();
        if !matches!(
            name_str.as_str(),
            "connection" | "keep-alive" | "proxy-authenticate" | "proxy-authorization" | "te" | "trailer" | "transfer-encoding" | "upgrade" | "host" | "content-length"
        ) {
            if let (Ok(header_name), Ok(header_value)) = (
                HeaderName::from_bytes(name.as_str().as_bytes()),
                HeaderValue::from_bytes(value.as_bytes()),
            ) {
                req_headers.insert(header_name, header_value);
            }
        }
    }

    // Set upstream API key if present
    if let Some(ref key) = upstream.api_key {
        if let Ok(value) = HeaderValue::from_str(&format!("Bearer {}", key)) {
            req_headers.insert("authorization", value);
        }
    }

    // Handle streaming requests
    if is_stream {
        return stream_response(
            &state.http_client,
            url,
            req_headers,
            payload,
            upstream.timeout_seconds,
            model.clone(),
            backend_model.clone(),
            upstream.name.clone(),
            state.metrics_store.clone(),
        )
        .await;
    }

    let request_start = std::time::Instant::now();

    // Make request
    let client = &state.http_client;
    let req = client
        .post(&url)
        .headers(req_headers)
        .json(&payload)
        .timeout(std::time::Duration::from_secs_f64(upstream.timeout_seconds));

    let response = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            // Record error metric
            if let Some(ref store) = state.metrics_store {
                let metric = RequestMetric {
                    request_id: String::new(),
                    timestamp: chrono::Utc::now().timestamp() as f64,
                    public_model: model.clone(),
                    backend_model: backend_model.clone(),
                    backend_name: upstream.name.clone(),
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
                Json(json!({
                    "error": {
                        "message": format!("Upstream '{}' is unavailable: {}", upstream.name, e),
                        "type": "upstream_unavailable"
                    }
                })),
            )
                .into_response();
        }
    };

    let status = response.status();
    let elapsed = request_start.elapsed().as_secs_f64();

    // For now, just return the response body (streaming to be added)
    match response.text().await {
        Ok(body) => {
            let bytes_sent = body.len();

            // Parse response for metrics
            let mut input_tokens = None;
            let mut output_tokens = None;

            if let Ok(parsed) = serde_json::from_str::<Value>(&body) {
                if let Some(usage) = parsed.get("usage") {
                    input_tokens = usage.get("prompt_tokens").and_then(|v| v.as_u64()).map(|x| x as u32);
                    output_tokens = usage.get("completion_tokens").and_then(|v| v.as_u64()).map(|x| x as u32);
                }
            }

            // Record metric
            if let Some(ref store) = state.metrics_store {
                let metric = RequestMetric {
                    request_id: String::new(),
                    timestamp: chrono::Utc::now().timestamp() as f64,
                    public_model: model.clone(),
                    backend_model: backend_model.clone(),
                    backend_name: upstream.name.clone(),
                    input_tokens,
                    output_tokens,
                    ttft_ms: Some(elapsed * 1000.0),
                    total_time_ms: Some(elapsed * 1000.0),
                    response_status: status.as_u16(),
                    bytes_sent: Some(bytes_sent),
                };
                store.add(metric).await;
            }

            // Return response
            (
                StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                [(axum::http::header::CONTENT_TYPE, "application/json".to_string())],
                body,
            )
                .into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": format!("Failed to read response: {}", e)})),
        )
            .into_response(),
    }
}

/// Get metrics
async fn get_metrics(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    match &state.metrics_store {
        Some(store) => {
            let aggregate = store.aggregate().await;
            let latest = store.get_latest(500).await;

            Json(json!({
                "aggregate": aggregate,
                "recent_metrics": latest
            }))
        }
        None => Json(json!({"error": "Metrics are disabled"})),
    }
}

/// Admin: list upstreams
async fn admin_list_upstreams(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let registry = state.registry.read().await;
    Json(json!({
        "upstreams": registry.upstreams()
    }))
}

/// Admin: add upstream
async fn admin_add_upstream(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<Value>,
) -> impl IntoResponse {
    let name = match payload.get("name").and_then(|v| v.as_str()) {
        Some(n) => n.to_string(),
        None => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "'name' is required"})),
            )
                .into_response();
        }
    };

    let base_url = payload
        .get("base_url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    if base_url.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "'base_url' is required"})),
        )
            .into_response();
    }

    let api_key = payload
        .get("api_key")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let timeout_seconds = payload
        .get("timeout_seconds")
        .and_then(|v| v.as_f64())
        .unwrap_or(600.0);

    let upstream = crate::config::Upstream {
        name: name.clone(),
        base_url,
        api_key,
        timeout_seconds,
        routing_description: payload
            .get("routing_description")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        default_model: payload
            .get("default_model")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
    };

    let mut registry = state.registry.write().await;

    // Check for duplicates
    if registry.list_upstreams().contains(&name) {
        return (
            StatusCode::CONFLICT,
            Json(json!({"error": format!("Upstream '{}' already exists", name)})),
        )
            .into_response();
    }

    registry.add_upstream(upstream.clone());

    Json(json!({
        "status": "added",
        "upstream": upstream
    }))
    .into_response()
}

/// Admin: delete upstream
async fn admin_delete_upstream(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(name): axum::extract::Path<String>,
) -> impl IntoResponse {
    let mut registry = state.registry.write().await;

    if !registry.list_upstreams().contains(&name) {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": format!("Upstream '{}' not found", name)})),
        )
            .into_response();
    }

    if registry.list_upstreams().len() <= 1 {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "Cannot remove the last upstream"})),
        )
            .into_response();
    }

    registry.remove_upstream(&name);

    Json(json!({
        "status": "removed",
        "upstream": name
    }))
    .into_response()
}

/// Admin: reload config
async fn admin_reload(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    // For now, just return current state
    // Full reload implementation would re-read config file
    let registry = state.registry.read().await;
    Json(json!({
        "status": "reloaded",
        "upstreams": registry.list_upstreams()
    }))
}