use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::Arc;
use tokio::sync::RwLock;

/// A single request metric
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequestMetric {
    pub request_id: String,
    pub timestamp: f64,
    pub public_model: String,
    pub backend_model: String,
    pub backend_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttft_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_time_ms: Option<f64>,
    pub response_status: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes_sent: Option<usize>,
}

/// Aggregated metrics
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetricsAggregate {
    pub total_requests: usize,
    pub avg_ttft_ms: Option<f64>,
    pub avg_total_time_ms: Option<f64>,
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub avg_tokens_per_sec: Option<f64>,
}

/// In-memory metrics store with retention
#[derive(Clone)]
pub struct MetricsStore {
    metrics: Arc<RwLock<VecDeque<RequestMetric>>>,
    retention_seconds: f64,
    max_records: usize,
}

impl MetricsStore {
    pub fn new(retention_seconds: f64, max_records: usize) -> Self {
        Self {
            metrics: Arc::new(RwLock::new(VecDeque::new())),
            retention_seconds,
            max_records,
        }
    }

    pub async fn add(&self, metric: RequestMetric) {
        let mut metrics = self.metrics.write().await;

        // Add to front
        metrics.push_front(metric);

        // Enforce max records
        while metrics.len() > self.max_records {
            metrics.pop_back();
        }

        // Enforce retention (remove old entries)
        let now = chrono::Utc::now().timestamp() as f64;
        let cutoff = now - self.retention_seconds;
        while let Some(front) = metrics.back() {
            if front.timestamp < cutoff {
                metrics.pop_back();
            } else {
                break;
            }
        }
    }

    pub async fn aggregate(&self) -> MetricsAggregate {
        let metrics = self.metrics.read().await;

        if metrics.is_empty() {
            return MetricsAggregate {
                total_requests: 0,
                avg_ttft_ms: None,
                avg_total_time_ms: None,
                total_input_tokens: 0,
                total_output_tokens: 0,
                avg_tokens_per_sec: None,
            };
        }

        let total_requests = metrics.len();
        let ttft_values: Vec<f64> = metrics.iter().filter_map(|m| m.ttft_ms).collect();
        let time_values: Vec<f64> = metrics.iter().filter_map(|m| m.total_time_ms).collect();
        let input_tokens: u64 = metrics.iter().filter_map(|m| m.input_tokens).map(|x| x as u64).sum();
        let output_tokens: u64 = metrics.iter().filter_map(|m| m.output_tokens).map(|x| x as u64).sum();

        let avg_ttft_ms = if ttft_values.is_empty() {
            None
        } else {
            Some(ttft_values.iter().sum::<f64>() / ttft_values.len() as f64)
        };

        let avg_total_time_ms = if time_values.is_empty() {
            None
        } else {
            Some(time_values.iter().sum::<f64>() / time_values.len() as f64)
        };

        let avg_tokens_per_sec = if output_tokens > 0 && !time_values.is_empty() {
            let avg_time_sec = time_values.iter().sum::<f64>() / time_values.len() as f64 / 1000.0;
            Some(output_tokens as f64 / avg_time_sec)
        } else {
            None
        };

        MetricsAggregate {
            total_requests,
            avg_ttft_ms,
            avg_total_time_ms,
            total_input_tokens: input_tokens,
            total_output_tokens: output_tokens,
            avg_tokens_per_sec,
        }
    }

    pub async fn get_latest(&self, limit: usize) -> Vec<RequestMetric> {
        let metrics = self.metrics.read().await;
        metrics.iter().take(limit).cloned().collect()
    }
}