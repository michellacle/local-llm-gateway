mod config;
mod metrics;
mod streaming;
mod request_store;
mod router;
mod routing;
mod server;

use crate::config::AppConfig;
use crate::metrics::MetricsStore;
use crate::request_store::RequestStore;
use crate::router::UpstreamRegistry;
use crate::routing::JevRouter;
use crate::server::create_router;
use anyhow::Result;
use std::sync::Arc;
use tokio::sync::RwLock;

#[tokio::main]
async fn main() -> Result<()> {
    // Initialize tracing
    tracing_subscriber::fmt::init();

    // Load config
    let config_path = std::env::var("LOCAL_LLM_GATEWAY_CONFIG").unwrap_or_else(|_| "config.json".to_string());
    let config = AppConfig::from_file(&config_path)?;

    tracing::info!("Loaded config with {} upstreams", config.upstreams.len());

    // Create registry
    let registry = Arc::new(RwLock::new(UpstreamRegistry::new(config.upstreams.clone())));

    // Create metrics store
    let metrics_store = if config.metrics.enabled {
        Some(MetricsStore::new(
            config.metrics.retention_seconds,
            config.metrics.max_records,
        ))
    } else {
        None
    };

    // Create request store
    let request_store = if config.request_review.enabled {
        match RequestStore::new(&config.request_review).await {
            Ok(store) => Some(store),
            Err(e) => {
                tracing::warn!("Failed to initialize request store: {}", e);
                None
            }
        }
    } else {
        None
    };

    // Create HTTP client
    let http_client = reqwest::Client::builder()
        .build()?;

    // Create Jev router if routing is enabled
    let jev_router = if config.routing.enabled {
        match JevRouter::new(config.routing.clone()) {
            Ok(router) => {
                tracing::info!("Jev routing enabled");
                Some(Arc::new(router))
            }
            Err(e) => {
                tracing::warn!("Failed to initialize Jev router: {}", e);
                None
            }
        }
    } else {
        tracing::info!("Jev routing disabled");
        None
    };

    // Create app state
    let state = Arc::new(server::AppState {
        config,
        registry,
        metrics_store,
        request_store,
        http_client,
        jev_router,
    });

    // Create router
    let app = create_router(state);

    // Bind to address
    let host = std::env::var("LOCAL_LLM_GATEWAY_HOST").unwrap_or_else(|_| "0.0.0.0".to_string());
    let port = std::env::var("LOCAL_LLM_GATEWAY_PORT").unwrap_or_else(|_| "8080".to_string());
    let addr = format!("{}:{}", host, port);

    tracing::info!("Starting server on {}", addr);

    let listener = tokio::net::TcpListener::bind(&addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}