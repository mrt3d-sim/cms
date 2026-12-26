//! Pushing releases to `web` (CMS-10): the real router and PostgreSQL, and a GitHub made here.

#![allow(clippy::disallowed_methods)] // The tests import as the command line does.

mod common;

use std::{
    collections::VecDeque,
    process::Output,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::{HeaderMap, Method, Request, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, prelude::BASE64_STANDARD};
use cms::{
    auth::Publisher,
    push::Pusher,
    store::{self, Seen},
};
use common::{
    Log, SEED, TestDb,
    auth::{FakeAuth, session},
};
use serde_json::{Value, json};
use sqlx::{ConnectOptions, PgPool};
use tokio::{
    net::TcpListener,
    time::{Instant, sleep},
};
use tower::ServiceExt;

/// `Log::take` fails when a line has "hunter2".
const KEY: &str = "key-hunter2";
const FILE: &str = "/repos/mrt3d-sim/web/contents/src/content/bundle.json";

/// The repo `web` with one file.
#[derive(Default)]
struct Repo {
    file: Vec<u8>,
    /// The bodies of the accepted writes.
    commits: Vec<Value>,
    requests: Vec<String>,
    /// Answers that come first, instead of the right ones.
    failures: VecDeque<(u16, HeaderMap)>,
    /// Somebody else writes the file after it was read.
    intruder: Option<Vec<u8>>,
}

impl Repo {
    fn sha(&self) -> String {
        format!("blob-{}-{}", self.commits.len(), self.file.len())
    }
}

#[derive(Clone)]
struct GitHub {
    repo: Arc<Mutex<Repo>>,
    url: String,
}

impl GitHub {
    async fn start(file: &[u8]) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let github = Self {
            url: format!("http://{}", listener.local_addr().unwrap()),
            repo: Arc::new(Mutex::new(Repo {
                file: file.into(),
                ..Default::default()
            })),
        };
        let app = Router::new().fallback(answer).with_state(github.clone());
        tokio::spawn(async move { axum::serve(listener, app).await });
        github
    }

    fn repo(&self) -> MutexGuard<'_, Repo> {
        self.repo.lock().unwrap()
    }

    fn fail(&self, statuses: &[u16]) {
        let failures = statuses.iter().map(|status| (*status, HeaderMap::new()));
        self.repo().failures.extend(failures);
    }
}

async fn answer(
    State(github): State<GitHub>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: String,
) -> Response {
    let mut repo = github.repo();
    repo.requests.push(format!("{method} {uri}"));
    assert_eq!(headers[header::AUTHORIZATION], format!("Bearer {KEY}"));
    assert_eq!(headers["x-github-api-version"], "2026-03-10");
    assert!(headers.contains_key(header::USER_AGENT));
    assert_eq!(uri.path(), FILE);
    if let Some((status, headers)) = repo.failures.pop_front() {
        let status = StatusCode::from_u16(status).unwrap();
        // GitHub would not say the key; a log line must not have it even then.
        let body = json!({ "message": format!("no {KEY}") });
        return (status, headers, Json(body)).into_response();
    }
    if method == Method::GET {
        assert_eq!(uri.query(), Some("ref=main"));
        // Lines of 60 characters, as GitHub sends them.
        let mut content = String::new();
        for line in BASE64_STANDARD.encode(&repo.file).as_bytes().chunks(60) {
            content += std::str::from_utf8(line).unwrap();
            content.push('\n');
        }
        let answer =
            json!({ "type": "file", "encoding": "base64", "content": content, "sha": repo.sha() });
        if let Some(file) = repo.intruder.take() {
            repo.file = file;
        }
        return Json(answer).into_response();
    }
    let change: Value = serde_json::from_str(&body).unwrap();
    if change["sha"] != repo.sha() {
        let body = json!({ "message": "src/content/bundle.json does not match" });
        return (StatusCode::CONFLICT, Json(body)).into_response();
    }
    let content = change["content"].as_str().unwrap();
    repo.file = BASE64_STANDARD.decode(content).unwrap();
    repo.commits.push(change);
    let sha = format!("commit-{}", repo.commits.len());
    Json(json!({ "content": {}, "commit": { "sha": sha } })).into_response()
}

struct Site {
    db: TestDb,
    pool: PgPool,
    app: Router,
    auth: FakeAuth,
    owner: HeaderMap,
    log: Log,
    _guard: tracing::subscriber::DefaultGuard,
}

/// The landing page as release 1, and an owner who is signed in.
async fn site(test: &str, api_url: &str, key: &str) -> Option<Site> {
    let db = TestDb::create(test).await?;
    let pool = db.pool().await;
    cms::migrate(&pool).await.unwrap();
    store::import(&pool, SEED, &Publisher::of_the_command_line())
        .await
        .unwrap();
    let auth = FakeAuth::start().await;
    let config = auth.config(&[("CMS_GITHUB_KEY", key), ("CMS_GITHUB_API_URL", api_url)]);
    let (log, _guard) = Log::start();
    Some(Site {
        owner: session("tester-a", "owner"),
        app: cms::router(pool.clone(), config),
        auth,
        pool,
        db,
        log,
        _guard,
    })
}

impl Site {
    async fn edit(&self, title: &str) {
        let drafts = store::load_drafts(&self.pool).await.unwrap();
        let draft = drafts.into_iter().find(|d| d.document == "facts").unwrap();
        let mut body = serde_json::to_value(&draft.body).unwrap();
        body["facts.title"]["id"] = title.into();
        let editor = self.auth.editor("tester-b", "facts").await;
        store::save_draft(&self.pool, draft.rev, &body.to_string(), &editor)
            .await
            .unwrap();
    }

    async fn post(&self, path: &str, body: String) {
        let mut request = Request::post(path)
            .header(header::ORIGIN, "http://localhost:8082")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(body))
            .unwrap();
        request.headers_mut().extend(self.owner.clone());
        let response = self.app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), 303, "{path}");
        let to = response.headers()[header::LOCATION].to_str().unwrap();
        assert!(to.starts_with("/admin/releases?"), "{to}");
    }

    /// The form of the admin interface. Returns the new release.
    async fn publish(&self) -> i32 {
        let latest = self.latest().await.0;
        let bundle = store::draft_bundle(&self.pool).await.unwrap();
        let sha256 = Seen::new(latest, &bundle).sha256;
        let form = format!("latest={latest}&sha256={sha256}&confirmed=yes");
        self.post("/admin/publish", form).await;
        latest + 1
    }

    async fn latest(&self) -> (i32, Vec<u8>) {
        let latest = store::latest_release(&self.pool).await.unwrap().unwrap();
        (latest.id, latest.bundle)
    }

    /// The releases that the database knows to be in `web`.
    async fn pushes(&self) -> Vec<(i32, Option<String>)> {
        sqlx::query_as("SELECT release_id, commit_sha FROM cms.pushes ORDER BY release_id")
            .fetch_all(&self.pool)
            .await
            .unwrap()
    }

    /// All lines up to the end of a push of `release`, with how it ended.
    async fn wait(&self, release: i32) -> (Vec<Value>, String) {
        const ENDS: [&str; 5] = [
            "pushed",
            "push failed",
            "this release was pushed before",
            "the file in web is the same, nothing to commit",
            "nothing is pushed: CMS_GITHUB_KEY is not set",
        ];
        let (start, mut lines) = (Instant::now(), Vec::new());
        loop {
            lines.extend(self.log.take());
            let end = lines.iter().find_map(|line: &Value| {
                let msg = line["msg"].as_str().unwrap();
                (line["release"] == release && ENDS.contains(&msg)).then(|| msg.to_owned())
            });
            if let Some(end) = end {
                return (lines, end);
            }
            assert!(start.elapsed() < Duration::from_secs(60), "{lines:?}");
            sleep(Duration::from_millis(10)).await;
        }
    }
}

fn level<'a>(lines: &'a [Value], level: &str) -> Vec<&'a Value> {
    lines.iter().filter(|line| line["level"] == level).collect()
}

#[tokio::test]
async fn only_a_change_is_committed_and_a_restore_too() {
    let github = GitHub::start(SEED).await;
    let Some(site) = site("push", &github.url, KEY).await else {
        return;
    };
    // The import.
    sleep(Duration::from_millis(200)).await;
    assert_eq!(github.repo().requests, [""; 0]);

    // Without an edit.
    assert_eq!(site.publish().await, 2);
    let (_, end) = site.wait(2).await;
    assert_eq!(end, "the file in web is the same, nothing to commit");
    assert_eq!(site.latest().await, (2, github.repo().file.clone()));
    assert_eq!(github.repo().requests, [format!("GET {FILE}?ref=main")]);
    assert_eq!(site.pushes().await, [(2, None)]);

    site.edit("Judul lain").await;
    let sha = github.repo().sha();
    assert_eq!(site.publish().await, 3);
    assert_eq!(site.wait(3).await.1, "pushed");
    let (_, bytes) = site.latest().await;
    assert_ne!(bytes, SEED);
    {
        let repo = github.repo();
        assert_eq!(repo.file, bytes);
        let who = json!({ "name": "MRT3D Sim cms", "email": "cms@mrt3d-sim.invalid" });
        let commit = json!({
            "message": "chore(content): release 3\n\nPublished from MRT3D Sim CMS, release 3",
            "branch": "main",
            "sha": sha,
            "content": BASE64_STANDARD.encode(&bytes),
            "author": who,
            "committer": who,
        });
        assert_eq!(repo.commits, [commit]);
    }

    site.post("/admin/releases/1/restore", "latest=3".into())
        .await;
    assert_eq!(site.wait(4).await.1, "pushed");
    assert_eq!(github.repo().file, SEED);
    assert_eq!(github.repo().commits.len(), 2);
    let pushes = [
        (2, None),
        (3, Some("commit-1".into())),
        (4, Some("commit-2".into())),
    ];
    assert_eq!(site.pushes().await, pushes);
    site.db.drop().await;
}

/// `cms fresh` while a push waits for its next try: it goes on with release 1, which has the same bytes.
#[tokio::test]
async fn a_push_goes_on_when_the_history_starts_again() {
    let github = GitHub::start(SEED).await;
    let Some(site) = site("push_fresh", &github.url, KEY).await else {
        return;
    };
    site.edit("Judul lain").await;
    github.fail(&[500]);
    assert_eq!(site.publish().await, 2);
    while github.repo().requests.is_empty() {
        sleep(Duration::from_millis(10)).await;
    }
    let seen = store::history(&site.pool).await.unwrap();
    let command_line = Publisher::of_the_command_line();
    let again = store::start_again(&site.pool, &seen, &command_line);
    again.await.unwrap();
    // As when GitHub had answered just before.
    let late = store::record_push(&site.pool, 2, Some("commit-0")).await;
    assert!(late.is_err());

    assert_eq!(site.wait(1).await.1, "pushed");
    assert_eq!(site.latest().await, (1, github.repo().file.clone()));
    assert_eq!(site.pushes().await, [(1, Some("commit-1".into()))]);
    site.db.drop().await;
}

/// GitHub shows the person who published as the author, by the noreply address of their account; the cms stays the
/// committer. A restore names who restored.
#[tokio::test]
async fn the_commit_names_who_published() {
    const EMAIL: &str = "12345+tester-a@users.noreply.github.com";
    let github = GitHub::start(SEED).await;
    let Some(site) = site("push_author", &github.url, KEY).await else {
        return;
    };
    site.auth.state().accounts.users[0].commit_email = EMAIL.into();
    site.edit("Judul lain").await;
    assert_eq!(site.publish().await, 2);
    assert_eq!(site.wait(2).await.1, "pushed");
    site.post("/admin/releases/1/restore", "latest=2".into())
        .await;
    assert_eq!(site.wait(3).await.1, "pushed");
    let commits = github.repo().commits.clone();
    assert_eq!(commits.len(), 2);
    for (commit, release) in commits.iter().zip([2, 3]) {
        let author = json!({ "name": "Name of tester-a", "email": EMAIL });
        let committer = json!({ "name": "MRT3D Sim cms", "email": "cms@mrt3d-sim.invalid" });
        assert_eq!(commit["author"], author);
        assert_eq!(commit["committer"], committer);
        let message = commit["message"].as_str().unwrap();
        let last = format!("Published from MRT3D Sim CMS, release {release}");
        assert_eq!(message.lines().last(), Some(&*last));
    }
    site.db.drop().await;
}

#[tokio::test]
async fn without_a_key_the_release_is_only_stored() {
    let github = GitHub::start(b"old").await;
    let Some(site) = site("push_no_key", &github.url, "").await else {
        return;
    };
    site.edit("Judul lain").await;
    assert_eq!(site.publish().await, 2);
    let (lines, end) = site.wait(2).await;
    assert_eq!(end, "nothing is pushed: CMS_GITHUB_KEY is not set");
    assert_eq!(level(&lines, "INFO").len(), lines.len());
    sleep(Duration::from_millis(200)).await;
    assert_eq!(github.repo().requests, [""; 0]);
    assert_eq!(site.latest().await.0, 2);
    assert_eq!(site.pushes().await, []);
    site.db.drop().await;
}

#[tokio::test]
async fn two_quick_publishes_end_with_the_newest_bytes() {
    let github = GitHub::start(SEED).await;
    let Some(site) = site("push_twice", &github.url, KEY).await else {
        return;
    };
    // The first push has to wait, and release 3 is there when it goes on.
    github.fail(&[500]);
    site.edit("Judul dua").await;
    assert_eq!(site.publish().await, 2);
    site.edit("Judul tiga").await;
    assert_eq!(site.publish().await, 3);
    site.wait(3).await;
    // The second push finds nothing to do.
    sleep(Duration::from_millis(500)).await;
    assert_eq!(site.latest().await.1, github.repo().file);
    assert_eq!(github.repo().commits.len(), 1);
    assert_eq!(github.repo().requests.len(), 3);
    assert_eq!(site.pushes().await, [(3, Some("commit-1".into()))]);
    site.db.drop().await;
}

#[tokio::test]
async fn a_conflict_and_a_fault_of_github_are_tried_again() {
    let github = GitHub::start(SEED).await;
    let Some(site) = site("push_again", &github.url, KEY).await else {
        return;
    };
    // Somebody commits another file between our read and our write.
    github.repo().intruder = Some(b"by hand".into());
    site.edit("Judul dua").await;
    assert_eq!(site.publish().await, 2);
    let (lines, end) = site.wait(2).await;
    assert_eq!(end, "pushed");
    assert_eq!(level(&lines, "WARN").len(), 1);
    assert_eq!(level(&lines, "WARN")[0]["status"], 409);
    assert_eq!(github.repo().requests.len(), 4);
    assert_eq!(site.latest().await.1, github.repo().file);

    github.fail(&[500, 503]);
    site.edit("Judul tiga").await;
    assert_eq!(site.publish().await, 3);
    let (lines, end) = site.wait(3).await;
    assert_eq!(end, "pushed");
    assert_eq!(level(&lines, "WARN").len(), 2);
    assert!(level(&lines, "ERROR").is_empty());
    assert_eq!(site.latest().await.1, github.repo().file);
    site.db.drop().await;
}

#[tokio::test]
async fn a_refusal_is_one_error_line_and_the_release_stays() {
    let github = GitHub::start(SEED).await;
    let Some(site) = site("push_refused", &github.url, KEY).await else {
        return;
    };
    let to = |location: &str| HeaderMap::from_iter([(header::LOCATION, location.parse().unwrap())]);
    let wait = HeaderMap::from_iter([(header::RETRY_AFTER, "3600".parse().unwrap())]);
    let elsewhere = GitHub::start(SEED).await;
    for (status, headers, advice) in [
        (401, HeaderMap::new(), "CMS_GITHUB_KEY"),
        (403, HeaderMap::new(), "read and write access"),
        (404, HeaderMap::new(), "src/content/bundle.json is on main"),
        (422, HeaderMap::new(), "check mrt3d-sim/web"),
        // More than a push waits for.
        (429, wait, "rate limit"),
        // The key must not follow.
        (
            301,
            to(&format!("{}/x", elsewhere.url)),
            "check mrt3d-sim/web",
        ),
    ] {
        site.edit(&format!("Judul {status}")).await;
        github.repo().requests.clear();
        github.repo().failures.push_back((status, headers));
        let release = site.publish().await;
        let (lines, end) = site.wait(release).await;
        assert_eq!(end, "push failed");
        assert!(level(&lines, "WARN").is_empty());
        let errors = level(&lines, "ERROR");
        assert_eq!(errors.len(), 1, "{lines:?}");
        assert_eq!(errors[0]["release"], release);
        assert_eq!(errors[0]["status"], status);
        let text = errors[0]["err"].as_str().unwrap();
        assert!(
            text.contains(advice) && text.contains("run `cms push`"),
            "{text}"
        );
        assert!(text.contains("no ***"), "{text}");
        assert_eq!(github.repo().requests.len(), 1);
        assert_eq!(site.latest().await.0, release);
    }
    assert_eq!(elsewhere.repo().requests, [""; 0]);
    assert_eq!(site.pushes().await, []);
    site.db.drop().await;
}

#[tokio::test]
async fn publishing_does_not_wait_for_github() {
    // Takes every connection and never answers.
    let silent = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", silent.local_addr().unwrap());
    let Some(site) = site("push_silent", &url, KEY).await else {
        return;
    };
    site.edit("Judul dua").await;
    let start = Instant::now();
    assert_eq!(site.publish().await, 2);
    assert!(start.elapsed() < Duration::from_secs(5));
    site.db.drop().await;
}

#[tokio::test]
async fn a_push_gives_up_with_one_error_when_github_stays_away() {
    // Port 1 refuses: every try fails at once.
    let Some(site) = site("push_away", "http://127.0.0.1:1", KEY).await else {
        return;
    };
    site.edit("Judul dua").await;
    assert_eq!(site.publish().await, 2);
    let (lines, end) = site.wait(2).await;
    assert_eq!(end, "push failed");
    assert_eq!(level(&lines, "WARN").len(), 3);
    let errors = level(&lines, "ERROR");
    assert_eq!(errors.len(), 1);
    assert!(
        errors[0]["err"]
            .as_str()
            .unwrap()
            .contains("cannot be reached")
    );
    assert!(errors[0].get("status").is_none());
    site.db.drop().await;
}

/// `cms push` as a process. Its output never has the key.
async fn push(db: &TestDb, github: &GitHub, key: &'static str) -> (bool, String) {
    let mut command = common::cms(db.options.to_url_lossy().as_ref());
    command
        .arg("push")
        .env("CMS_GITHUB_API_URL", &github.url)
        .env("CMS_GITHUB_KEY", key)
        .stderr(std::process::Stdio::piped());
    // Away from this thread, where the GitHub of the test answers.
    let output: Output = tokio::task::spawn_blocking(move || command.output().unwrap())
        .await
        .unwrap();
    let text = [output.stdout, output.stderr].concat();
    let text = String::from_utf8(text).unwrap();
    assert!(!text.contains("hunter2"), "{text}");
    (output.status.success(), text)
}

#[tokio::test]
async fn the_command_pushes_the_latest_release() {
    let github = GitHub::start(b"old").await;
    let Some(db) = TestDb::create("push_command").await else {
        return;
    };
    let (ok, log) = push(&db, &github, "").await;
    assert!(!ok && log.contains("CMS_GITHUB_KEY is not set"), "{log}");
    let (ok, log) = push(&db, &github, KEY).await;
    assert!(!ok && log.contains("there is no release"), "{log}");

    let pool = db.pool().await;
    store::import(&pool, SEED, &Publisher::of_the_command_line())
        .await
        .unwrap();
    github.fail(&[401]);
    let (ok, log) = push(&db, &github, KEY).await;
    assert!(
        !ok && log.contains("release 1 is not in mrt3d-sim/web: GitHub answered 401"),
        "{log}"
    );
    assert_eq!(github.repo().file, b"old");

    let (ok, log) = push(&db, &github, KEY).await;
    assert!(ok && log.contains(r#""commit":"commit-1""#), "{log}");
    assert_eq!(github.repo().file, SEED);

    let requests = github.repo().requests.len();
    let (ok, log) = push(&db, &github, KEY).await;
    assert!(ok && log.contains("pushed before"), "{log}");
    assert_eq!(github.repo().requests.len(), requests);
    db.drop().await;
}

/// `web` cannot read it, so its build would fail.
#[tokio::test]
async fn a_release_of_version_1_is_not_pushed() {
    let Some(db) = TestDb::create("push_old").await else {
        return;
    };
    let pool = db.pool().await;
    common::fill_as_version_1(&pool, common::OLD_SEED).await;
    cms::migrate(&pool).await.unwrap();
    let github = GitHub::start(SEED).await;
    let config = FakeAuth::start()
        .await
        .config(&[("CMS_GITHUB_KEY", KEY), ("CMS_GITHUB_API_URL", &github.url)]);
    let pusher = Pusher::new(&config).unwrap();
    let error = pusher.push(&pool).await.unwrap_err().to_string();
    assert!(error.contains("publish once in the admin"), "{error}");
    assert!(github.repo().commits.is_empty());

    let publisher = FakeAuth::start().await.publisher("tester-a").await;
    store::publish(&pool, None, &publisher).await.unwrap();
    pusher.push(&pool).await.unwrap();
    assert_eq!(github.repo().commits.len(), 1);
    db.drop().await;
}
