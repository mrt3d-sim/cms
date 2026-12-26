//! Commits the latest release to the `web` repo (CMS-10), with GitHub's contents API.
//!
//! It is always the latest release, never the one that started the push, so a late or repeated push cannot bring an old
//! text back.

use std::{fmt, sync::Arc, thread, time::Duration};

use axum::http::HeaderMap;
use base64::{Engine, prelude::BASE64_STANDARD};
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use tokio::{
    sync::{Mutex, oneshot},
    time::{sleep, timeout},
};
use ureq::Agent;

use crate::{ANSWER_TIMEOUT, App, config::Config, store, upgrade};

pub const REPO: &str = "mrt3d-sim/web";
const BRANCH: &str = "main";
const PATH: &str = "src/content/bundle.json";
/// Without a name of its own, a commit would show the address of the key's account in a public repo.
const NAME: &str = "MRT3D Sim cms";
const EMAIL: &str = "cms@mrt3d-sim.invalid";

/// For one whole request, from the name lookup to the last byte.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const WAITS: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(4),
    Duration::from_secs(15),
];
/// When GitHub asks for more, the push ends.
const LONGEST_WAIT: Duration = Duration::from_secs(300);

/// Not `Debug`: it holds the key.
pub struct Pusher {
    agent: Agent,
    url: String,
    key: String,
    /// Held during a push, so there is only one at a time.
    turn: Mutex<()>,
}

/// Why a release is not in `web`, and what to do about it.
#[derive(Debug)]
pub struct Error {
    pub release: Option<i32>,
    /// What GitHub answered, if it did.
    pub status: Option<u16>,
    cause: String,
    advice: String,
    /// The shortest wait before another try; `None` when that would not help.
    retry: Option<Duration>,
}

impl std::error::Error for Error {}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self.release {
            Some(release) => write!(f, "release {release} is not in {REPO}: ")?,
            None => write!(f, "nothing was pushed to {REPO}: ")?,
        }
        write!(f, "{}; {}", self.cause, self.advice)
    }
}

struct Answer {
    status: u16,
    headers: HeaderMap,
    body: Value,
}

/// The last line says where the commit came from, also when GitHub shows a person as its author.
fn message(release: i32) -> String {
    format!("chore(content): release {release}\n\nPublished from MRT3D Sim CMS, release {release}")
}

/// Pushes in the background. Without a key the release is only stored.
pub fn start(app: &App, release: i32) {
    let Some(pusher) = app.pusher.clone() else {
        tracing::info!(release, "nothing is pushed: CMS_GITHUB_KEY is not set");
        return;
    };
    let pool = app.pool.clone();
    tokio::spawn(async move {
        if let Err(error) = pusher.push(&pool).await {
            let (release, status) = (error.release.unwrap_or(release), error.status);
            tracing::error!(release, status, %error, "push failed");
        }
    });
}

impl Pusher {
    /// `None` without a key.
    pub fn new(config: &Config) -> Option<Arc<Self>> {
        let agent = Agent::config_builder()
            .timeout_global(Some(REQUEST_TIMEOUT))
            // The key goes to no other host. A redirect means that the repo has moved.
            .max_redirects(0)
            .http_status_as_error(false)
            .user_agent("mrt3d-sim-cms")
            .build();
        Some(Arc::new(Self {
            agent: agent.into(),
            url: format!("{}/repos/{REPO}/contents/{PATH}", config.github_api_url),
            key: config.github_key.clone()?,
            turn: Mutex::new(()),
        }))
    }

    /// Returns when the latest release is in `web`, or when trying again makes no sense.
    pub async fn push(&self, pool: &PgPool) -> Result<(), Error> {
        let _turn = self.turn.lock().await;
        let mut waits = WAITS.into_iter();
        loop {
            let Err(error) = self.attempt(pool).await else {
                return Ok(());
            };
            let at_least = error.retry.filter(|wait| *wait <= LONGEST_WAIT);
            let (Some(at_least), Some(wait)) = (at_least, waits.next()) else {
                return Err(error);
            };
            let wait = wait.max(at_least);
            let (release, status, wait_s) = (error.release, error.status, wait.as_secs());
            tracing::warn!(release, status, %error, wait_s, "push is repeated");
            sleep(wait).await;
        }
    }

    async fn attempt(&self, pool: &PgPool) -> Result<(), Error> {
        let latest = query(None, store::latest_push(pool)).await?;
        let Some((release, pushed)) = latest else {
            return Err(Error {
                release: None,
                status: None,
                cause: "there is no release".into(),
                advice: "publish or import one first".into(),
                retry: None,
            });
        };
        if pushed {
            tracing::info!(release, "this release was pushed before");
            return Ok(());
        }

        let file = self.request(release, None).await?;
        let (Some(old), Some(sha)) = (file["content"].as_str(), file["sha"].as_str()) else {
            return Err(self.refused(release, 200, "no file in the answer", None));
        };
        // Read again, after the file: if another process pushes a newer release from here on, GitHub answers 409.
        let latest = query(Some(release), store::latest_release(pool)).await?;
        let bundle = latest.expect("there is always a latest release");
        let release = bundle.id;
        if upgrade::is_earlier(&bundle.bundle) {
            return Err(Error {
                release: Some(release),
                status: None,
                cause: "it has an earlier version of the bundle, which web cannot read".into(),
                advice: "publish once in the admin".into(),
                retry: None,
            });
        }
        let new = BASE64_STANDARD.encode(&bundle.bundle);
        let author = query(Some(release), store::commit_author(pool, release)).await?;

        // GitHub breaks the lines of its Base64.
        let commit = if old.replace('\n', "") == new {
            None
        } else {
            let committer = json!({ "name": NAME, "email": EMAIL });
            let author = match author {
                Some(author) => json!({ "name": author.name, "email": author.email }),
                None => committer.clone(),
            };
            let change = json!({
                "message": message(release),
                "content": new,
                "sha": sha,
                "branch": BRANCH,
                "author": author,
                "committer": committer,
            });
            let answer = self.request(release, Some(change)).await?;
            let Some(commit) = answer["commit"]["sha"].as_str() else {
                return Err(self.refused(release, 200, "no commit in the answer", None));
            };
            Some(commit.to_owned())
        };
        let record = store::record_push(pool, release, commit.as_deref());
        query(Some(release), record).await?;
        match commit {
            Some(commit) => tracing::info!(release, commit, "pushed"),
            None => tracing::info!(release, "the file in web is the same, nothing to commit"),
        }
        Ok(())
    }

    /// Reads the file, or with `change` writes it. The JSON of the answer when GitHub accepts it.
    async fn request(&self, release: i32, change: Option<Value>) -> Result<Value, Error> {
        let (agent, url) = (self.agent.clone(), self.url.clone());
        let authorization = format!("Bearer {}", self.key);
        let (send, receive) = oneshot::channel();
        // Not `spawn_blocking`: at the end the runtime waits for those threads, and a stop must not wait for GitHub.
        thread::spawn(move || send.send(send_request(&agent, &url, &authorization, change)));
        let answer = match receive.await {
            Ok(Ok(answer)) => answer,
            Ok(Err(error)) => return Err(unreachable(release, &error.to_string())),
            Err(_) => return Err(unreachable(release, "the request ended early")),
        };
        if (200..300).contains(&answer.status) {
            return Ok(answer.body);
        }
        let message = answer.body["message"].as_str().unwrap_or_default();
        let now = OffsetDateTime::now_utc().unix_timestamp();
        let retry = retry_after(answer.status, &answer.headers, message, now);
        Err(self.refused(release, answer.status, message, retry))
    }

    fn refused(&self, release: i32, status: u16, message: &str, retry: Option<Duration>) -> Error {
        let advice = match status {
            401 => "put a valid key in CMS_GITHUB_KEY".into(),
            403 | 429 if retry.is_some() => "wait until GitHub's rate limit ends".into(),
            403 => format!("give the key read and write access to the contents of {REPO}"),
            404 => format!("check that {PATH} is on {BRANCH} and that the key may read {REPO}"),
            409 | 500.. => "wait a while".into(),
            _ => format!("check {REPO}, {BRANCH} and {PATH}"),
        };
        let message: String = message.chars().take(200).collect();
        Error {
            release: Some(release),
            status: Some(status),
            // Nothing should repeat the key to us, but what comes from outside goes into a log.
            cause: format!(
                "GitHub answered {status} ({})",
                message.replace(&self.key, "***")
            ),
            advice: format!("{advice}, then run `cms push`"),
            retry,
        }
    }
}

fn send_request(
    agent: &Agent,
    url: &str,
    authorization: &str,
    change: Option<Value>,
) -> Result<Answer, ureq::Error> {
    const HEADERS: [(&str, &str); 2] = [
        ("Accept", "application/vnd.github+json"),
        ("X-GitHub-Api-Version", "2026-03-10"),
    ];
    let mut response = match change {
        None => {
            let mut get = agent.get(url).query("ref", BRANCH);
            for (name, value) in HEADERS {
                get = get.header(name, value);
            }
            get.header("Authorization", authorization).call()?
        }
        Some(change) => {
            let mut put = agent.put(url).content_type("application/json");
            for (name, value) in HEADERS {
                put = put.header(name, value);
            }
            put.header("Authorization", authorization)
                .send(change.to_string())?
        }
    };
    Ok(Answer {
        status: response.status().as_u16(),
        headers: response.headers().clone(),
        body: serde_json::from_slice(&response.body_mut().read_to_vec()?).unwrap_or_default(),
    })
}

/// GitHub's rules for another try. `None`: it would get the same answer.
fn retry_after(status: u16, headers: &HeaderMap, message: &str, now: i64) -> Option<Duration> {
    let number = |name: &str| headers.get(name)?.to_str().ok()?.parse::<i64>().ok();
    let asked = number("retry-after");
    let seconds = match status {
        409 | 500..=599 => asked.unwrap_or(0),
        403 | 429 if asked.is_some() => asked?,
        403 | 429 if number("x-ratelimit-remaining") == Some(0) => {
            number("x-ratelimit-reset")? - now + 1
        }
        429 => 60,
        403 if message.contains("rate limit") => 60,
        _ => return None,
    };
    Some(Duration::from_secs(seconds.max(0).unsigned_abs()))
}

fn unreachable(release: i32, cause: &str) -> Error {
    Error {
        release: Some(release),
        status: None,
        cause: format!("GitHub cannot be reached ({cause})"),
        advice: "check the network, then run `cms push`".into(),
        retry: Some(Duration::ZERO),
    }
}

async fn query<T>(
    release: Option<i32>,
    query: impl Future<Output = Result<T, sqlx::Error>>,
) -> Result<T, Error> {
    let cause = match timeout(ANSWER_TIMEOUT, query).await {
        Ok(Ok(value)) => return Ok(value),
        Ok(Err(error)) => error.to_string(),
        Err(_) => format!("no answer within {ANSWER_TIMEOUT:?}"),
    };
    Err(Error {
        release,
        status: None,
        cause: format!("the database does not answer ({cause})"),
        advice: "check the database, then run `cms push`".into(),
        retry: Some(Duration::ZERO),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn when_to_try_again() {
        const NOW: i64 = 1_000;
        for (status, headers, message, seconds) in [
            (409, &[][..], "", Some(0)),
            (500, &[], "", Some(0)),
            (503, &[("retry-after", "7")], "", Some(7)),
            (429, &[], "", Some(60)),
            (403, &[("retry-after", "30")], "", Some(30)),
            (
                403,
                &[
                    ("x-ratelimit-remaining", "0"),
                    ("x-ratelimit-reset", "1020"),
                ],
                "",
                Some(21),
            ),
            (
                403,
                &[],
                "You have exceeded a secondary rate limit.",
                Some(60),
            ),
            (
                403,
                &[
                    ("x-ratelimit-remaining", "4999"),
                    ("x-ratelimit-reset", "1020"),
                ],
                "Resource not accessible by personal access token",
                None,
            ),
            (401, &[("retry-after", "1")], "", None),
            (404, &[], "", None),
            (422, &[], "", None),
            (301, &[], "", None),
        ] {
            let pair = |(name, value): &(&'static str, &str)| {
                let name = axum::http::HeaderName::from_static(name);
                (name, value.parse().unwrap())
            };
            let headers = headers.iter().map(pair).collect();
            let wait = retry_after(status, &headers, message, NOW);
            assert_eq!(wait, seconds.map(Duration::from_secs), "{status} {message}");
        }
    }
}
