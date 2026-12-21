use crate::config::RequestReviewConfig;
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use sqlx::Row;
use std::sync::Arc;
use uuid::Uuid;

/// A captured request/response pair
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequestCapture {
    pub id: String,
    pub timestamp: f64,
    pub public_model: String,
    pub backend_model: String,
    pub backend_name: String,
    pub prompt: String,
    pub response: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_effort: Option<String>,
    pub pinned: bool,
}

/// SQLite-backed request store
pub struct RequestStore {
    pool: SqlitePool,
    retention_seconds: f64,
    max_pinned: usize,
}

impl RequestStore {
    pub async fn new(config: &RequestReviewConfig) -> Result<Self> {
        let pool = SqlitePoolOptions::new()
            .max_connections(5)
            .connect(&format!("sqlite:{}", config.db_path))
            .await?;

        // Create tables
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS captures (
                id TEXT PRIMARY KEY,
                timestamp REAL NOT NULL,
                public_model TEXT NOT NULL,
                backend_model TEXT NOT NULL,
                backend_name TEXT NOT NULL,
                prompt TEXT NOT NULL,
                response TEXT NOT NULL,
                temperature REAL,
                thinking_effort TEXT,
                pinned INTEGER NOT NULL DEFAULT 0
            )
            "#,
        )
        .execute(&pool)
        .await?;

        sqlx::query("CREATE INDEX IF NOT EXISTS idx_timestamp ON captures(timestamp)")
            .execute(&pool)
            .await?;

        Ok(Self {
            pool,
            retention_seconds: config.retention_seconds,
            max_pinned: config.max_pinned,
        })
    }

    pub async fn add(
        &self,
        public_model: &str,
        backend_model: &str,
        backend_name: &str,
        prompt: &str,
        response: &str,
        temperature: Option<f64>,
        thinking_effort: Option<&str>,
    ) -> Result<String> {
        let id = Uuid::new_v4().to_string();
        let timestamp = Utc::now().timestamp() as f64;

        sqlx::query(
            r#"
            INSERT INTO captures (id, timestamp, public_model, backend_model, backend_name, prompt, response, temperature, thinking_effort, pinned)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 0)
            "#,
        )
        .bind(&id)
        .bind(timestamp)
        .bind(public_model)
        .bind(backend_model)
        .bind(backend_name)
        .bind(prompt)
        .bind(response)
        .bind(temperature)
        .bind(thinking_effort)
        .execute(&self.pool)
        .await?;

        // Cleanup old entries
        self.cleanup_old_entries().await?;

        Ok(id)
    }

    pub async fn list_captures(
        &self,
        limit: i64,
        offset: i64,
        pinned_only: bool,
        model: Option<&str>,
    ) -> Result<Vec<RequestCapture>> {
        let mut query = String::from("SELECT * FROM captures");
        let mut conditions = Vec::new();

        if pinned_only {
            conditions.push("pinned = 1".to_string());
        }
        if let Some(m) = model {
            conditions.push(format!("public_model = '{}'", m));
        }

        if !conditions.is_empty() {
            query.push_str(" WHERE ");
            query.push_str(&conditions.join(" AND "));
        }

        query.push_str(" ORDER BY timestamp DESC LIMIT ");
        query.push_str(&limit.to_string());
        query.push_str(" OFFSET ");
        query.push_str(&offset.to_string());

        let rows = sqlx::query(&query).fetch_all(&self.pool).await?;

        let captures = rows
            .iter()
            .map(|row| RequestCapture {
                id: row.get("id"),
                timestamp: row.get("timestamp"),
                public_model: row.get("public_model"),
                backend_model: row.get("backend_model"),
                backend_name: row.get("backend_name"),
                prompt: row.get("prompt"),
                response: row.get("response"),
                temperature: row.get("temperature"),
                thinking_effort: row.get("thinking_effort"),
                pinned: row.get::<i32, _>("pinned") == 1,
            })
            .collect();

        Ok(captures)
    }

    pub async fn count_captures(&self, pinned_only: bool) -> Result<i64> {
        let query = if pinned_only {
            "SELECT COUNT(*) as count FROM captures WHERE pinned = 1"
        } else {
            "SELECT COUNT(*) as count FROM captures"
        };

        let row = sqlx::query(query).fetch_one(&self.pool).await?;
        Ok(row.get("count"))
    }

    pub async fn pin(&self, id: &str) -> Result<bool> {
        // Check max pinned
        let count: i64 = sqlx::query("SELECT COUNT(*) as count FROM captures WHERE pinned = 1")
            .fetch_one(&self.pool)
            .await?
            .get("count");

        if count >= self.max_pinned as i64 {
            return Ok(false);
        }

        let result = sqlx::query("UPDATE captures SET pinned = 1 WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;

        Ok(result.rows_affected() > 0)
    }

    pub async fn unpin(&self, id: &str) -> Result<bool> {
        let result = sqlx::query("UPDATE captures SET pinned = 0 WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;

        Ok(result.rows_affected() > 0)
    }

    pub async fn delete(&self, id: &str) -> Result<bool> {
        let result = sqlx::query("DELETE FROM captures WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;

        Ok(result.rows_affected() > 0)
    }

    async fn cleanup_old_entries(&self) -> Result<()> {
        let cutoff = Utc::now().timestamp() as f64 - self.retention_seconds;
        sqlx::query("DELETE FROM captures WHERE timestamp < ? AND pinned = 0")
            .bind(cutoff)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn close(&self) {
        self.pool.close().await;
    }
}