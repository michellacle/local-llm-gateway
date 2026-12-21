use crate::config::{RoutingConfig, Upstream};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Instant;

/// Result of a routing decision
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RouteDecision {
    pub upstream: String,
    pub confidence: f64,
    pub probabilities: HashMap<String, f64>,
    pub source: DecisionSource,
    pub latency_ms: f64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum DecisionSource {
    Jev,
    Fallback,
    Timeout,
    Error,
}

/// Jev routing client
pub struct JevRouter {
    client: reqwest::Client,
    config: RoutingConfig,
    api_key: String,
}

impl JevRouter {
    pub fn new(config: RoutingConfig) -> Result<Self> {
        let api_key = std::env::var("TYPESAFE_API_KEY")
            .context("TYPESAFE_API_KEY environment variable not set")?;

        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_millis(config.timeout_ms))
            .build()?;

        Ok(Self {
            client,
            config,
            api_key,
        })
    }

    /// Route a request to the best upstream using Jev
    pub async fn route(
        &self,
        prompt: &str,
        upstreams: &[Upstream],
    ) -> RouteDecision {
        let start = Instant::now();

        // Build criteria map: upstream name -> routing description
        let mut criteria = HashMap::new();
        for upstream in upstreams {
            let description = upstream
                .routing_description
                .as_ref()
                .map(|s| s.as_str())
                .unwrap_or("General purpose model");
            criteria.insert(upstream.name.clone(), description);
        }

        // Build Jev request
        let request_body = json!({
            "model": self.config.model,
            "state": prompt,
            "questions": {
                "best_upstream": {
                    "type": "choice",
                    "instructions": self.config.instructions,
                    "criteria": criteria
                }
            }
        });

        // Call Jev with timeout
        let response = tokio::time::timeout(
            std::time::Duration::from_millis(self.config.timeout_ms),
            self.client
                .post(&self.config.api_url)
                .bearer_auth(&self.api_key)
                .json(&request_body)
                .send(),
        )
        .await;

        let latency_ms = start.elapsed().as_secs_f64() * 1000.0;

        let decision = match response {
            Ok(Ok(resp)) => {
                if !resp.status().is_success() {
                    let status = resp.status();
                    let body = resp.text().await.unwrap_or_default();
                    let body_preview: String = body.chars().take(300).collect();
                    self.fallback_decision(
                        upstreams,
                        latency_ms,
                        Some(format!("Jev API returned {}: {}", status, body_preview)),
                        DecisionSource::Error,
                    )
                } else {
                    match resp.json::<Value>().await {
                        Ok(json) => self.parse_response(json, upstreams, latency_ms),
                        Err(e) => self.fallback_decision(
                            upstreams,
                            latency_ms,
                            Some(format!("Failed to parse Jev response: {}", e)),
                            DecisionSource::Error,
                        ),
                    }
                }
            }
            Ok(Err(e)) => {
                // reqwest's own timeout fires before the tokio wrapper; classify it as Timeout
                if e.is_timeout() {
                    self.fallback_decision(
                        upstreams,
                        latency_ms,
                        Some("Jev request timed out".to_string()),
                        DecisionSource::Timeout,
                    )
                } else {
                    self.fallback_decision(
                        upstreams,
                        latency_ms,
                        Some(format!("Jev request failed: {}", e)),
                        DecisionSource::Error,
                    )
                }
            }
            Err(_) => self.fallback_decision(
                upstreams,
                latency_ms,
                Some("Jev request timed out".to_string()),
                DecisionSource::Timeout,
            ),
        };

        decision
    }

    fn parse_response(
        &self,
        json: Value,
        upstreams: &[Upstream],
        latency_ms: f64,
    ) -> RouteDecision {
        // Extract choice answer
        let answer = json
            .get("answers")
            .and_then(|a| a.get("best_upstream"));

        let choice = answer
            .and_then(|a| a.get("choice"))
            .and_then(|c| c.as_str())
            .map(|s| s.to_string());

        let confidence = answer
            .and_then(|a| a.get("confidence"))
            .and_then(|c| c.as_f64())
            .unwrap_or(0.0);

        let probabilities = answer
            .and_then(|a| a.get("probabilities"))
            .and_then(|p| p.as_object())
            .map(|obj| {
                obj.iter()
                    .filter_map(|(k, v)| v.as_f64().map(|f| (k.clone(), f)))
                    .collect()
            })
            .unwrap_or_default();

        // Check if choice is a valid upstream
        let valid_upstream = choice.as_ref().and_then(|c| {
            upstreams.iter().find(|u| &u.name == c)
        });

        match valid_upstream {
            Some(upstream) if confidence >= self.config.min_confidence => {
                RouteDecision {
                    upstream: upstream.name.clone(),
                    confidence,
                    probabilities,
                    source: DecisionSource::Jev,
                    latency_ms,
                    error: None,
                }
            }
            _ => {
                let reason = if confidence < self.config.min_confidence {
                    format!("Confidence {} below threshold {}", confidence, self.config.min_confidence)
                } else {
                    "Choice not a valid upstream".to_string()
                };
                self.fallback_decision(
                    upstreams,
                    latency_ms,
                    Some(reason),
                    DecisionSource::Fallback,
                )
            }
        }
    }

    fn fallback_decision(
        &self,
        upstreams: &[Upstream],
        latency_ms: f64,
        error: Option<String>,
        source: DecisionSource,
    ) -> RouteDecision {
        // Use the configured fallback if it exists; otherwise the first upstream.
        let fallback_name = if upstreams.iter().any(|u| u.name == self.config.fallback_upstream) {
            self.config.fallback_upstream.clone()
        } else {
            upstreams
                .first()
                .map(|u| u.name.clone())
                .unwrap_or_else(|| self.config.fallback_upstream.clone())
        };

        RouteDecision {
            upstream: fallback_name,
            confidence: 0.0,
            probabilities: HashMap::new(),
            source,
            latency_ms,
            error,
        }
    }

    /// Log a routing decision to JSONL file
    pub async fn log_decision(
        &self,
        decision: &RouteDecision,
        prompt: &str,
        request_id: &str,
    ) -> Result<()> {
        if !self.config.log_decisions {
            return Ok(());
        }

        let log_entry = json!({
            "timestamp": chrono::Utc::now().to_rfc3339(),
            "request_id": request_id,
            "prompt_preview": prompt.chars().take(200).collect::<String>(),
            // Full request text for data mining when enabled (user requirement:
            // "log all the data because we want to be able to mine the data")
            "state": if self.config.log_full_state {
                json!(prompt)
            } else {
                Value::Null
            },
            "chosen_upstream": decision.upstream,
            "confidence": decision.confidence,
            "probabilities": decision.probabilities,
            "source": format!("{:?}", decision.source),
            "latency_ms": decision.latency_ms,
            "error": decision.error,
        });

        let log_line = serde_json::to_string(&log_entry)?;
        
        // Append to log file
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.config.log_path)?;
        
        writeln!(file, "{}", log_line)?;

        Ok(())
    }
}