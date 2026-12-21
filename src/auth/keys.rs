//! Checks access tokens with the public keys of `auth`, without a call for each request.

use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header, jwk::JwkSet};
use serde::Deserialize;
use tokio::task::spawn_blocking;
use ureq::Agent;

use super::User;
use crate::{ANSWER_TIMEOUT, config::Config};

const AUDIENCE: &str = "mrt3d-sim";
const TYPE: &str = "at+jwt";

/// After this the keys are fetched again, so that a key that was taken away stops counting.
const MAX_AGE: Duration = Duration::from_secs(5 * 60);
/// After this without an answer of `auth` the keys do not count any more: one of them may have been taken away.
const KEYS_LIFE: Duration = Duration::from_secs(15 * 60);
/// Between two fetches, whatever key ids people make up.
const PAUSE: Duration = Duration::from_secs(60);
/// The same until the first keys are there, when `auth` started later than this service.
const FIRST_PAUSE: Duration = Duration::from_secs(5);
/// Longer than the life of any token from before the change.
const FLOOR_LIFE: Duration = Duration::from_secs(15 * 60);

/// Why a request has no user.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NoUser {
    /// No token, or one that does not count (any more).
    SignedOut,
    /// No keys yet to check the token with: `auth` does not answer.
    Unavailable,
}

/// A random name of 22 characters of Base64url and `.jpg`, so it is safe in an address.
fn is_picture(file: &str) -> bool {
    file.strip_suffix(".jpg").is_some_and(|id| {
        id.len() == 22
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    })
}

#[derive(Deserialize)]
struct Claims {
    sub: String,
    ver: i32,
    login: String,
    perms: Vec<String>,
    iat: i64,
    /// For display only. A token of an older `auth` has neither.
    #[serde(default)]
    name: String,
    #[serde(default)]
    roles: Vec<String>,
    /// The file name of the picture below `/avatars/` of `auth`; display only.
    #[serde(default)]
    pic: String,
}

pub struct Tokens {
    agent: Agent,
    url: String,
    rules: Validation,
    cached: Mutex<Cached>,
    /// Held during a fetch, so there is only one at a time.
    turn: tokio::sync::Mutex<()>,
    /// The lowest `ver` that counts, by user id.
    floors: Mutex<HashMap<String, (i32, Instant)>>,
}

struct Cached {
    keys: JwkSet,
    fetched_at: Option<Instant>,
    tried_at: Option<Instant>,
}

impl Tokens {
    pub fn new(config: &Config) -> Self {
        let agent = Agent::config_builder()
            .timeout_global(Some(ANSWER_TIMEOUT))
            .max_redirects(0)
            .user_agent("mrt3d-sim-cms")
            .build();
        let mut rules = Validation::new(Algorithm::ES256);
        // As `auth` itself: a token that counts here must count there a moment later.
        rules.leeway = 0;
        rules.set_issuer(&[&config.auth_url]);
        rules.set_audience(&[AUDIENCE]);
        rules.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
        Self {
            agent: agent.into(),
            url: config.auth_jwks_url.clone(),
            rules,
            cached: Mutex::new(Cached {
                keys: JwkSet { keys: Vec::new() },
                fetched_at: None,
                tried_at: None,
            }),
            turn: tokio::sync::Mutex::new(()),
            floors: Mutex::new(HashMap::new()),
        }
    }

    pub async fn check(&self, token: &str) -> Result<User, NoUser> {
        let header = decode_header(token).map_err(|_| NoUser::SignedOut)?;
        // The crate does not look at the type.
        let kid = header.kid.filter(|_| header.typ.as_deref() == Some(TYPE));
        let key = self.key(&kid.ok_or(NoUser::SignedOut)?).await?;
        let claims = decode::<Claims>(token, &key, &self.rules)
            .map_err(|_| NoUser::SignedOut)?
            .claims;
        if self.is_under_floor(&claims) {
            return Err(NoUser::SignedOut);
        }
        Ok(User {
            id: claims.sub,
            name: match claims.name.is_empty() {
                true => claims.login.clone(),
                false => claims.name,
            },
            roles: claims.roles,
            login: claims.login,
            permissions: claims.perms,
            issued_at: claims.iat,
            picture: is_picture(&claims.pic).then_some(claims.pic),
            token: token.into(),
        })
    }

    /// From now on, tokens of this account with a lower `ver` do not count.
    pub fn raise_floor(&self, user: &str, version: i32) {
        let mut floors = self.floors.lock().unwrap_or_else(PoisonError::into_inner);
        floors.retain(|_, (_, since)| since.elapsed() < FLOOR_LIFE);
        let floor = floors.entry(user.into()).or_insert((0, Instant::now()));
        *floor = (floor.0.max(version), Instant::now());
    }

    fn is_under_floor(&self, claims: &Claims) -> bool {
        let floors = self.floors.lock().unwrap_or_else(PoisonError::into_inner);
        let floor = floors.get(&claims.sub);
        floor.is_some_and(|(version, since)| claims.ver < *version && since.elapsed() < FLOOR_LIFE)
    }

    async fn key(&self, kid: &str) -> Result<DecodingKey, NoUser> {
        if self.needs_fetch(kid) {
            // With a known key the others go on with the old set while one request fetches.
            let turn = if self.cached().keys.find(kid).is_some() {
                self.turn.try_lock().ok()
            } else {
                Some(self.turn.lock().await)
            };
            // Somebody else may have fetched while this one waited.
            if turn.is_some() && self.needs_fetch(kid) {
                self.fetch().await;
            }
        }
        let cached = self.cached();
        match cached.keys.find(kid) {
            Some(key) => DecodingKey::from_jwk(key).map_err(|_| NoUser::SignedOut),
            None if cached.fetched_at.is_none() => {
                tracing::error!("there are no keys of auth to check a token with");
                Err(NoUser::Unavailable)
            }
            None => Err(NoUser::SignedOut),
        }
    }

    fn needs_fetch(&self, kid: &str) -> bool {
        let cached = self.cached();
        let over = |at: Option<Instant>, limit| at.is_none_or(|at| at.elapsed() >= limit);
        let pause = match cached.fetched_at {
            Some(_) => PAUSE,
            None => FIRST_PAUSE,
        };
        let wanted = cached.keys.find(kid).is_none() || over(cached.fetched_at, MAX_AGE);
        wanted && over(cached.tried_at, pause)
    }

    /// Keeps the old keys when `auth` does not answer, until `KEYS_LIFE` is over.
    async fn fetch(&self) {
        let (agent, url) = (self.agent.clone(), self.url.clone());
        let keys = spawn_blocking(move || -> Result<JwkSet, String> {
            let mut response = agent.get(&url).call().map_err(|e| e.to_string())?;
            let body = response.body_mut().with_config().limit(64 * 1024);
            let body = body.read_to_vec().map_err(|e| e.to_string())?;
            serde_json::from_slice(&body).map_err(|e| e.to_string())
        });
        let keys = keys.await.unwrap_or_else(|e| Err(e.to_string()));
        let mut cached = self.cached();
        cached.tried_at = Some(Instant::now());
        match keys {
            Ok(keys) => {
                cached.keys = keys;
                cached.fetched_at = cached.tried_at;
            }
            Err(error) => tracing::error!(error, "cannot fetch the keys of auth"),
        }
    }

    fn cached(&self) -> MutexGuard<'_, Cached> {
        let mut cached = self.cached.lock().unwrap_or_else(PoisonError::into_inner);
        let is_over = |at: Instant| at.elapsed() >= KEYS_LIFE;
        if cached.fetched_at.is_some_and(is_over) {
            cached.keys.keys.clear();
            cached.fetched_at = None;
        }
        cached
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn old_keys_do_not_count_without_an_end() {
        let config = Config::new(|name| match name {
            "CMS_POSTGRES_DSN" => Some("postgres://cms@unused/cms".into()),
            // Port 1 refuses every connection.
            "CMS_AUTH_JWKS_URL" => Some("http://127.0.0.1:1".into()),
            _ => None,
        });
        let tokens = Tokens::new(&config.ok().unwrap());
        // The base point of P-256: a public key for a key id.
        let keys = r#"{"keys":[{"kty":"EC","crv":"P-256","alg":"ES256","kid":"a",
            "x":"axfR8uEsQkf4vOblY6RA8ncDfYEt6zOg9KE5RdiYwpY","y":"T-NC4v4af5uO5-tKfA-eFivOM1drMV7Oy7ZAaDe_UfU"}]}"#;
        for (minutes, found) in [(14, None), (15, Some(NoUser::Unavailable))] {
            *tokens.cached.lock().unwrap() = Cached {
                keys: serde_json::from_str(keys).unwrap(),
                fetched_at: Instant::now().checked_sub(Duration::from_secs(minutes * 60)),
                tried_at: None,
            };
            assert_eq!(tokens.key("a").await.err(), found, "{minutes}");
        }
    }
}
