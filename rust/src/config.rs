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
}

fn default_timeout() -> f64 {
    600.0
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