use crate::config::Config;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

pub struct UpstreamClient {
    client: reqwest::Client,
    config: Arc<Config>,
    api_key_index: AtomicUsize,
}

impl UpstreamClient {
    pub fn new(config: Arc<Config>) -> Self {
        Self {
            client: reqwest::Client::new(),
            config,
            api_key_index: AtomicUsize::new(0),
        }
    }

    pub fn get_api_key(&self) -> String {
        let keys = &self.config.upstream.api_keys;
        if keys.is_empty() {
            return String::new();
        }
        let index = self.api_key_index.fetch_add(1, Ordering::SeqCst) % keys.len();
        keys[index].clone()
    }

    pub async fn call_chat_completions(
        &self,
        body: serde_json::Value,
    ) -> reqwest::Result<reqwest::Response> {
        let url = format!("{}{}", self.config.upstream.base_url, self.config.upstream.path);
        let api_key = self.get_api_key();

        self.client
            .post(url)
            .header("Authorization", format!("Bearer {}", api_key))
            .json(&body)
            .send()
            .await
    }
}
