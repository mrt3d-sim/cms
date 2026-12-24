//! The check against robots: Cloudflare says whether the token that its widget gave to a visitor is good.

use std::{sync::Arc, time::Duration};

use serde_json::{Value, json};
use tokio::{sync::OwnedSemaphorePermit, task::spawn_blocking};
use ureq::Agent;

use crate::config::Config;

/// For one whole request. It comes on top of the 2 s for the database.
const TIMEOUT: Duration = Duration::from_secs(5);

/// Not `Debug`: it holds the key.
pub struct Turnstile {
    agent: Agent,
    url: String,
    pub site_key: String,
    key: String,
}

impl Turnstile {
    /// `None` without the two keys: the form is closed.
    pub fn new(config: &Config) -> Option<Arc<Self>> {
        let (site_key, key) = config.turnstile_keys.clone()?;
        let agent = Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            // The key goes to no other host.
            .max_redirects(0)
            .http_status_as_error(false)
            .user_agent("mrt3d-sim-cms")
            .build();
        Some(Arc::new(Self {
            agent: agent.into(),
            url: format!("{}/turnstile/v0/siteverify", config.turnstile_url),
            site_key,
            key,
        }))
    }

    /// Whether the token is good; `None` (the cause is logged) when nobody can say so now.
    pub async fn check(self: Arc<Self>, token: String, turn: OwnedSemaphorePermit) -> Option<bool> {
        let ask = move || {
            // The question goes on when its sender hangs up, so the turn belongs to it and not to the request.
            let _turn = turn;
            self.ask(&token)
        };
        let answer = match spawn_blocking(ask).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(error)) => {
                tracing::error!(error, "Turnstile does not answer");
                return None;
            }
            Err(error) => {
                tracing::error!(%error, "the check with Turnstile ended early");
                return None;
            }
        };
        let codes = answer["error-codes"].as_array().into_iter().flatten();
        let mut codes = codes.filter_map(Value::as_str);
        // These have `success: false` too, and the visitor cannot do anything about them.
        let fault = codes.find_map(|code| match code {
            "missing-input-secret" | "invalid-input-secret" => Some("refuses CMS_TURNSTILE_KEY"),
            "internal-error" => Some("has a fault of its own"),
            _ => None,
        });
        if let Some(fault) = fault {
            tracing::error!("Turnstile {fault}");
            return None;
        }
        let good = answer["success"].as_bool();
        if good.is_none() {
            tracing::error!("Turnstile gave an answer that is not one of its own");
        }
        good
    }

    /// The address of the visitor could go along (`remoteip`); it does not, because Cloudflare needs no more than this.
    fn ask(&self, token: &str) -> Result<Value, String> {
        let question = json!({ "secret": self.key, "response": token });
        let post = self.agent.post(&self.url).content_type("application/json");
        let mut answer = post.send(question.to_string()).map_err(|e| e.to_string())?;
        let body = answer.body_mut().with_config().limit(16 * 1024);
        let body = body.read_to_vec().map_err(|e| e.to_string())?;
        // Not the error of the parser: it can quote the answer.
        serde_json::from_slice(&body).map_err(|_| "the answer is not JSON".into())
    }
}
