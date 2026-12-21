use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum ConfigError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Config must contain a non-empty 'upstreams' array")]
    EmptyUpstreams,
    #[error("Duplicate upstream name '{0}'")]
    DuplicateUpstream(String),
}

/// Configuration for an upstream LLM backend
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Upstream {
    pub name: String,
    pub base_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    #[serde(default = "default_timeout")]
    pub timeout_seconds: f64,
    /// Plain-text description of this upstream's strengths, presented to the
    /// decision model (Jev) as routing criteria. Optional; falls back to a
    /// generic description when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub routing_description: Option<String>,
    /// Backend model requested when this upstream is chosen by semantic routing.
    /// Required for routable upstreams; ignored for explicit `<upstream>-<model>` requests.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
}

fn default_timeout() -> f64 {
    600.0
}

/// Semantic routing configuration (TypeSafe Jev decision model)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutingConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_jev_api_url")]
   pub api_url: String,
    #[serde(default = "default_jev_model")]
    pub model: String,
    /// Latency budget for the decision call, in milliseconds.
    #[serde(default = "default_routing_timeout")]
    pub timeout_ms: u64,
    /// Decisions with confidence below this fall back to `fallback_upstream`.
    #[serde(default = "default_min_confidence")]
    pub min_confidence: f64,
    #[serde(default = "default_fallback_upstream")]
    pub fallback_upstream: String,
    #[serde(default = "default_routing_instructions")]
    pub instructions: String,
    #[serde(default = "default_true")]
    pub log_decisions: bool,
    #[serde(default = "default_routing_log_path")]
    pub log_path: String,
    /// Log the full request text (not just a preview) for data mining.
    /// Default true per user requirement: "log all the data".
    #[serde(default = "default_true")]
    pub log_full_state: bool,
}

fn default_jev_api_url() -> String {
    "https://api.typesafe.ai/v1/systemone".to_string()
}
fn default_jev_model() -> String {
    "jev-latest".to_string()
}
fn default_routing_timeout() -> u64 {
    // Decided 2026-12-21: measured live Jev latency median 107ms / p95 148ms
    // (incl. network); 250ms covers p95 with headroom. A 100ms budget timed
    // out ~80% of decisions, disabling semantic routing.
    250
}
fn default_min_confidence() -> f64 {
    0.5
}
fn default_fallback_upstream() -> String {
    "default".to_string()
}
fn default_routing_instructions() -> String {
    "Which upstream should handle this request? Choose based on the request content and each option's description."
        .to_string()
}
fn default_routing_log_path() -> String {
    "logs/routing-decisions.jsonl".to_string()
}

impl Default for RoutingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            api_url: default_jev_api_url(),
            model: default_jev_model(),
            timeout_ms: default_routing_timeout(),
            min_confidence: default_min_confidence(),
            fallback_upstream: default_fallback_upstream(),
            instructions: default_routing_instructions(),
            log_decisions: true,
            log_path: default_routing_log_path(),
            log_full_state: true,
        }
    }
}

impl Upstream {
    pub fn normalized_base_url(&self) -> &str {
        self.base_url.trim_end_matches('/')
    }
}

/// Metrics configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetricsConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_retention")]
    pub retention_seconds: f64,
    #[serde(default = "default_max_records")]
    pub max_records: usize,
}

fn default_true() -> bool {
    true
}
fn default_retention() -> f64 {
    900.0
}
fn default_max_records() -> usize {
    2000
}

impl Default for MetricsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            retention_seconds: 900.0,
            max_records: 2000,
        }
    }
}

/// Request review configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequestReviewConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_review_retention")]
    pub retention_seconds: f64,
    #[serde(default = "default_max_pinned")]
    pub max_pinned: usize,
    #[serde(default = "default_db_path")]
    pub db_path: String,
}

fn default_review_retention() -> f64 {
    3600.0
}
fn default_max_pinned() -> usize {
    500
}
fn default_db_path() -> String {
    "request_review.db".to_string()
}

impl Default for RequestReviewConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            retention_seconds: 3600.0,
            max_pinned: 500,
            db_path: default_db_path(),
        }
    }
}

/// Main application configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub upstreams: Vec<Upstream>,
    #[serde(default)]
    pub metrics: MetricsConfig,
    #[serde(default)]
    pub request_review: RequestReviewConfig,
    #[serde(default)]
    pub routing: RoutingConfig,
}

impl AppConfig {
    pub fn from_file(path: &str) -> Result<Self, ConfigError> {
        let content = std::fs::read_to_string(path)?;
        let config: AppConfig = serde_json::from_str(&content)?;

        if config.upstreams.is_empty() {
            return Err(ConfigError::EmptyUpstreams);
        }

        // Check for duplicate names
        let mut seen = std::collections::HashSet::new();
        for up in &config.upstreams {
            if !seen.insert(&up.name) {
                return Err(ConfigError::DuplicateUpstream(up.name.clone()));
            }
        }

        Ok(config)
    }
}