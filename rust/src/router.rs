use crate::config::Upstream;
use std::collections::HashMap;

/// Error when a model is not found in the registry
#[derive(Debug, Clone)]
pub struct UnknownModelError {
    pub model: String,
    pub available_upstreams: Vec<String>,
}

impl std::fmt::Display for UnknownModelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Model '{}' not found. Available upstreams: {:?}",
            self.model, self.available_upstreams
        )
    }
}

impl std::error::Error for UnknownModelError {}

/// Registry of upstream LLM backends
pub struct UpstreamRegistry {
    upstreams: Vec<Upstream>,
}

impl UpstreamRegistry {
    pub fn new(upstreams: Vec<Upstream>) -> Self {
        Self { upstreams }
    }

    pub fn list_upstreams(&self) -> Vec<String> {
        self.upstreams.iter().map(|u| u.name.clone()).collect()
    }

    /// Resolve a public model name (e.g., "host1-model") to (upstream, backend_model)
    pub fn get_upstream(&self, public_model: &str) -> Result<(&Upstream, String), UnknownModelError> {
        // Find the first upstream whose name is a prefix of the model
        for upstream in &self.upstreams {
            let prefix = format!("{}-", upstream.name);
            if public_model.starts_with(&prefix) {
                let backend_model = &public_model[prefix.len()..];
                if !backend_model.is_empty() {
                    return Ok((upstream, backend_model.to_string()));
                }
            }
        }

        Err(UnknownModelError {
            model: public_model.to_string(),
            available_upstreams: self.list_upstreams(),
        })
    }

    pub fn add_upstream(&mut self, upstream: Upstream) {
        self.upstreams.push(upstream);
    }

    pub fn remove_upstream(&mut self, name: &str) -> bool {
        let before = self.upstreams.len();
        self.upstreams.retain(|u| u.name != name);
        self.upstreams.len() < before
    }

    pub fn reload(&mut self, upstreams: Vec<Upstream>) {
        self.upstreams = upstreams;
    }

    pub fn upstreams(&self) -> &[Upstream] {
        &self.upstreams
    }
}