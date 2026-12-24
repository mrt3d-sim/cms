//! Feedback of visitors (CMS-16): the API for the form of the landing page, and the table behind it.
//!
//! Nothing here takes the lock of `store`: a form that everybody can send must never keep an editor waiting. No log line
//! has a message, a name, an address or the code of an entry.

use std::time::Duration;

use axum::{
    Json,
    extract::{FromRequest, Path, Request, State, rejection::PathRejection},
    http::{
        HeaderMap, HeaderValue, Method, StatusCode,
        header::{
            ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS,
            ACCESS_CONTROL_ALLOW_ORIGIN, ACCESS_CONTROL_EXPOSE_HEADERS, ORIGIN, RETRY_AFTER, VARY,
        },
    },
    middleware::Next,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use sqlx::{AssertSqlSafe, PgPool};
use time::OffsetDateTime;
use tokio::time::{interval, timeout};

use crate::{
    App, answer,
    auth::{Moderator, Reader},
    delivery::{error, not_found, unavailable},
    limit::{Place, random},
    store::Slice,
    validate::{jakarta, length},
};

pub const KINDS: [&str; 6] = ["looks_wrong", "bug", "idea", "criticism", "praise", "other"];
pub const APPS: [&str; 5] = ["web", "viewer", "dashboard", "api-docs", "other"];
pub const STATES: [&str; 5] = ["new", "read", "planned", "done", "declined"];

/// Of a request.
pub const BODY_LIMIT: usize = 16 * 1024;
/// For the body to arrive.
const BODY_TIMEOUT: Duration = Duration::from_secs(10);
/// Of a message and of a note, in characters.
pub const TEXT_LIMIT: usize = 2000;

/// The letters of a code, without those that look like another one.
const LETTERS: &[u8; 31] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ";

/// `Feedback` in the contract.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sent {
    kind: String,
    app: String,
    message: String,
    #[serde(default, deserialize_with = "some")]
    rating: Option<i16>,
    #[serde(default, deserialize_with = "some")]
    name: Option<String>,
    #[serde(default, deserialize_with = "some")]
    email: Option<String>,
    public: bool,
    lang: String,
    #[serde(default, deserialize_with = "some")]
    view: Option<Map<String, Value>>,
    #[serde(default, deserialize_with = "some")]
    website: Option<String>,
    turnstile: String,
}

/// A field may be left out, but it is never null.
fn some<'de, D: Deserializer<'de>, T: Deserialize<'de>>(field: D) -> Result<Option<T>, D::Error> {
    T::deserialize(field).map(Some)
}

/// Serde takes a list for a struct too. The contract does not, so what is sent is read as a map first.
fn object<T: DeserializeOwned>(fields: Map<String, Value>) -> Result<T, String> {
    T::deserialize(Value::Object(fields)).map_err(|problem| problem.to_string())
}

/// `FeedbackView` in the contract: what the 3D view showed.
#[derive(Clone, Default, Deserialize, sqlx::FromRow)]
#[serde(deny_unknown_fields)]
pub struct View {
    #[serde(default, deserialize_with = "some")]
    pub floor: Option<String>,
    #[serde(default, deserialize_with = "some")]
    pub camera: Option<String>,
    #[serde(default, deserialize_with = "some")]
    pub sim_time: Option<i64>,
    #[serde(default, deserialize_with = "some")]
    pub version: Option<String>,
}

/// An entry that keeps to the contract.
#[derive(Clone)]
pub struct New {
    pub kind: String,
    pub app: String,
    pub message: String,
    pub rating: Option<i16>,
    pub name: Option<String>,
    pub email: Option<String>,
    pub public_ok: bool,
    pub lang: String,
    pub view: View,
}

/// Checks everything again, whatever the page did. The entry and the token for Turnstile, or what is wrong.
fn checked(sent: Map<String, Value>) -> Result<(New, String), String> {
    let sent: Sent = object(sent)?;
    let one_of = |field: &str, value: String, all: &[&str]| match all.contains(&value.as_str()) {
        true => Ok(value),
        false => Err(format!("{field}: not one of {all:?}")),
    };
    let fits = |field: &str, fits: bool| match fits {
        true => Ok(()),
        false => Err(format!("{field}: not as the contract describes it")),
    };
    let new = New {
        kind: one_of("kind", sent.kind, &KINDS)?,
        app: one_of("app", sent.app, &APPS)?,
        message: text("message", &sent.message, TEXT_LIMIT)?,
        rating: sent.rating,
        name: sent.name.map(|name| text("name", &name, 80)).transpose()?,
        email: sent.email,
        public_ok: sent.public,
        lang: one_of("lang", sent.lang, &["id", "en"])?,
        view: sent.view.map(object).transpose()?.unwrap_or_default(),
    };
    fits("rating", new.rating.is_none_or(|r| (1..=5).contains(&r)))?;
    fits("email", new.email.as_deref().is_none_or(is_email))?;
    let View {
        floor,
        camera,
        sim_time,
        version,
    } = &new.view;
    let small = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    let floor = floor
        .as_ref()
        .is_none_or(|floor| is_made_of(floor, 20, small));
    fits("view.floor", floor)?;
    fits("view.camera", camera.as_deref().is_none_or(is_camera))?;
    let time = sim_time.is_none_or(|time| (0..=4_102_444_800).contains(&time));
    fits("view.sim_time", time)?;
    let any = |b: u8| b.is_ascii_alphanumeric() || b == b'.' || b == b'-';
    let version = version.as_ref().is_none_or(|v| is_made_of(v, 40, any));
    fits("view.version", version)?;
    fits("turnstile", (1..=2048).contains(&length(&sent.turnstile)))?;
    fits("website", sent.website.is_none_or(|field| field.is_empty()))?;
    Ok((new, sent.turnstile))
}

/// Plain text as it is stored: without spaces at both ends, and a line break is one character. The marks that turn the
/// direction of text go too, because they show the words after them backwards; some apps add them to what people copy.
fn text(field: &str, sent: &str, max: usize) -> Result<String, String> {
    let turns = |c| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let text = sent.replace("\r\n", "\n").replace(turns, "");
    let text = text.trim();
    if text.is_empty() {
        return Err(format!("{field}: empty"));
    }
    if length(text) > max {
        return Err(format!("{field}: longer than {max} characters"));
    }
    if text.contains(|c: char| c.is_control() && c != '\n') {
        return Err(format!(
            "{field}: has a control character that is not a line break"
        ));
    }
    Ok(text.into())
}

/// Printable ASCII around one "@": enough to answer. In a `mailto:` link it could still bring a subject and a text.
fn is_email(text: &str) -> bool {
    let part = |part| is_made_of(part, 254, |b| b.is_ascii_graphic());
    text.len() <= 254 && text.split('@').count() == 2 && text.split('@').all(part)
}

/// One to `max` letters that `may` allows; for those, a byte is a character.
fn is_made_of(text: &str, max: usize, may: impl Fn(u8) -> bool) -> bool {
    (1..=max).contains(&text.len()) && text.bytes().all(may)
}

/// Six numbers, each with up to four digits before the point and up to two after it.
fn is_camera(text: &str) -> bool {
    let digits = |text: &str, max| is_made_of(text, max, |b| b.is_ascii_digit());
    let number = |text: &str| {
        let text = text.strip_prefix('-').unwrap_or(text);
        match text.split_once('.') {
            Some((whole, part)) => digits(whole, 4) && digits(part, 2),
            None => digits(text, 4),
        }
    };
    text.split(',').count() == 6 && text.split(',').all(number)
}

/// "K7QM-3XWD-9FHT"
pub fn new_reference() -> String {
    let mut code = String::new();
    while code.len() < 14 {
        // Five bits make 32 numbers; the one without a letter is drawn again, so that every letter is as likely.
        let [byte] = random();
        let Some(letter) = LETTERS.get(usize::from(byte % 32)) else {
            continue;
        };
        if matches!(code.len(), 4 | 9) {
            code.push('-');
        }
        code.push(char::from(*letter));
    }
    code
}

fn is_reference(text: &str) -> bool {
    let part = |part: &str| part.len() == 4 && part.bytes().all(|b| LETTERS.contains(&b));
    text.split('-').count() == 3 && text.split('-').all(part)
}

/// The code as it is stored, from what somebody typed: small letters, spaces and missing hyphens are fine. It takes
/// what `readReference` of `web` takes.
pub fn read_reference(typed: &str) -> Option<String> {
    let typed = typed.to_uppercase();
    let mut code = String::new();
    for letter in typed.chars().filter(char::is_ascii_alphanumeric) {
        if matches!(code.len(), 4 | 9) {
            code.push('-');
        }
        code.push(letter);
    }
    is_reference(&code).then_some(code)
}

/// Middleware for these routes. The landing page is the only other origin that may read an answer, also a refusal.
pub async fn for_landing_page(State(app): State<App>, request: Request, next: Next) -> Response {
    let origin = landing_origin(&app, request.headers()).cloned();
    let mut response = match *request.method() {
        // A browser asks before it sends JSON to another origin.
        Method::OPTIONS => {
            let allowed = [
                (ACCESS_CONTROL_ALLOW_METHODS, "GET, POST"),
                (ACCESS_CONTROL_ALLOW_HEADERS, "Content-Type"),
            ];
            (StatusCode::NO_CONTENT, allowed).into_response()
        }
        _ => next.run(request).await,
    };
    let headers = response.headers_mut();
    headers.insert(VARY, HeaderValue::from_static("Origin"));
    if let Some(origin) = origin {
        headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        let exposed = HeaderValue::from_static("Retry-After, X-Request-ID");
        headers.insert(ACCESS_CONTROL_EXPOSE_HEADERS, exposed);
    }
    response
}

/// The `Origin` of a request from the landing page.
fn landing_origin<'a>(app: &App, headers: &'a HeaderMap) -> Option<&'a HeaderValue> {
    let origin = headers.get(ORIGIN);
    origin.filter(|origin| **origin == *app.config.landing_origin)
}

pub async fn page(State(app): State<App>) -> Response {
    let load = async { Ok((rating(&app.pool).await?, published(&app.pool).await?)) };
    let Some((rating, entries)) = answer(load).await else {
        return unavailable();
    };
    let entry = |entry: &Entry| {
        json!({
            "kind": entry.kind,
            "app": entry.app,
            "message": entry.message,
            "rating": entry.rating,
            "name": entry.name,
            "lang": entry.lang,
            "status": entry.status,
            "sent_on": sent_on(entry.sent_at),
        })
    };
    let entries: Vec<Value> = entries.iter().map(entry).collect();
    let site_key = app.turnstile.as_ref().map(|check| &check.site_key);
    Json(json!({
        "open": site_key.is_some(),
        "site_key": site_key,
        "rating": rating.map(|(average, count)| json!({ "average": average, "count": count })),
        "entries": entries,
    }))
    .into_response()
}

/// The date in Jakarta.
fn sent_on(at: OffsetDateTime) -> String {
    jakarta(at).date().to_string()
}

/// The checks that cost nothing come before the question to Cloudflare.
pub async fn send(State(app): State<App>, place: Place, request: Request) -> Response {
    let Some(turnstile) = app.turnstile.clone() else {
        let status = StatusCode::SERVICE_UNAVAILABLE;
        return error(status, "feedback_closed", "the form is closed");
    };
    if landing_origin(&app, request.headers()).is_none() {
        let message = "only the landing page may send feedback";
        return error(StatusCode::FORBIDDEN, "forbidden_origin", message);
    }
    if let Err(wait) = app.limits.send(place, today()) {
        return too_many(wait);
    }
    let Some(turn) = app.limits.start() else {
        return too_many(BODY_TIMEOUT);
    };
    let sent = match timeout(BODY_TIMEOUT, Json::from_request(request, &app)).await {
        Ok(Ok(Json(sent))) => sent,
        Ok(Err(refused)) if refused.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            let message = "the body has more than 16 KB";
            return error(refused.status(), "too_large", message);
        }
        Ok(Err(refused)) => return invalid(&refused.body_text()),
        Err(_) => return invalid("the body did not arrive within 10 s"),
    };
    let (new, token) = match checked(sent) {
        Ok(checked) => checked,
        Err(problem) => return invalid(&problem),
    };
    match turnstile.check(token, turn).await {
        Some(true) => {}
        Some(false) => {
            let message = "the check against robots was not passed";
            return error(StatusCode::FORBIDDEN, "challenge_failed", message);
        }
        None => {
            let message = "the check against robots does not answer";
            return error(StatusCode::SERVICE_UNAVAILABLE, "unavailable", message);
        }
    }
    if let Err(wait) = app.limits.store(today()) {
        return too_many(wait);
    }
    let Some((id, reference)) = answer(insert(&app.pool, &new, new_reference)).await else {
        return unavailable();
    };
    tracing::info!(id, "feedback came in");
    let receipt = Json(json!({ "reference": reference }));
    (StatusCode::CREATED, receipt).into_response()
}

pub async fn state(
    State(app): State<App>,
    place: Place,
    path: Result<Path<String>, PathRejection>,
) -> Response {
    const UNKNOWN: &str = "no entry has this code";
    let reference = path.ok().map(|Path(reference)| reference);
    let Some(reference) = reference.filter(|reference| is_reference(reference)) else {
        return not_found(UNKNOWN);
    };
    if let Err(wait) = app.limits.read(place, today()) {
        return too_many(wait);
    }
    match answer(by_reference(&app.pool, &reference)).await {
        Some(Some(entry)) => Json(json!({
            "reference": entry.reference,
            "status": entry.status,
            "sent_on": sent_on(entry.sent_at),
            "published": entry.published_at.is_some(),
        }))
        .into_response(),
        Some(None) => not_found(UNKNOWN),
        None => unavailable(),
    }
}

/// In UTC, for the limits.
fn today() -> time::Date {
    OffsetDateTime::now_utc().date()
}

fn invalid(problem: &str) -> Response {
    error(StatusCode::BAD_REQUEST, "feedback_invalid", problem)
}

fn too_many(wait: Duration) -> Response {
    let seconds = wait.as_secs_f64().ceil().to_string();
    let message = "too many from one place or altogether, try again later";
    let refused = error(StatusCode::TOO_MANY_REQUESTS, "too_many", message);
    ([(RETRY_AFTER, seconds)], refused).into_response()
}

/// An entry as it is stored.
#[derive(sqlx::FromRow)]
pub struct Entry {
    pub id: i32,
    pub reference: String,
    pub kind: String,
    pub app: String,
    pub message: String,
    pub rating: Option<i16>,
    pub name: Option<String>,
    pub has_email: bool,
    /// Only from `entry`, and only for a `Reader` who may see it.
    #[sqlx(default)]
    pub email: Option<String>,
    pub public_ok: bool,
    pub lang: String,
    #[sqlx(flatten)]
    pub view: View,
    pub status: String,
    pub note: String,
    /// Of the state and the note, to notice that somebody else changed them.
    pub seen: String,
    pub sent_at: OffsetDateTime,
    pub published_at: Option<OffsetDateTime>,
}

/// Of an entry, for everybody who reads one: that there is an address, but not which.
const COLUMNS: &str = "id, reference, kind, app, message, rating, name, email IS NOT NULL AS has_email, public_ok, lang,
     floor, camera, sim_time, version, status, note, md5(status || note) AS seen, sent_at, published_at";

/// Its number and its code. `reference` makes a code, and another one when an entry has that already.
pub async fn insert(
    pool: &PgPool,
    new: &New,
    mut reference: impl FnMut() -> String,
) -> Result<(i32, String), sqlx::Error> {
    loop {
        let stored = sqlx::query_as(
            "INSERT INTO cms.feedback (reference, kind, app, message, rating, name, email, public_ok, lang,
                                       floor, camera, sim_time, version)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
             ON CONFLICT (reference) DO NOTHING RETURNING id, reference",
        )
        .bind(reference())
        .bind(&new.kind)
        .bind(&new.app)
        .bind(&new.message)
        .bind(new.rating)
        .bind(&new.name)
        .bind(&new.email)
        .bind(new.public_ok)
        .bind(&new.lang)
        .bind(&new.view.floor)
        .bind(&new.view.camera)
        .bind(new.view.sim_time)
        .bind(&new.view.version)
        .fetch_optional(pool)
        .await?;
        if let Some(stored) = stored {
            return Ok(stored);
        }
    }
}

/// The average of all ratings, with one decimal, and their number; nothing below ten.
async fn rating(pool: &PgPool) -> Result<Option<(f64, i64)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT round(avg(rating), 1)::float8, count(rating) FROM cms.feedback HAVING count(rating) >= 10",
    )
    .fetch_optional(pool)
    .await
}

async fn published(pool: &PgPool) -> Result<Vec<Entry>, sqlx::Error> {
    sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM cms.feedback WHERE published_at IS NOT NULL ORDER BY sent_at DESC, id DESC LIMIT 50"
    )))
    .fetch_all(pool)
    .await
}

async fn by_reference(pool: &PgPool, reference: &str) -> Result<Option<Entry>, sqlx::Error> {
    let query = format!("SELECT {COLUMNS} FROM cms.feedback WHERE reference = $1");
    sqlx::query_as(AssertSqlSafe(query))
        .bind(reference)
        .fetch_optional(pool)
        .await
}

/// What the list of the admin shows. An empty text is no choice; one that no entry has matches nothing.
pub struct Filter {
    pub kind: String,
    pub app: String,
    pub status: String,
    pub published: Option<bool>,
    pub reference: String,
}

/// The code has a condition of its own: with `$5 IN ('', reference)`, PostgreSQL would read the whole table as soon as it
/// keeps one plan for all values of the statement.
fn filtered(filter: &Filter) -> String {
    let code = match filter.reference.is_empty() {
        true => "$5 = ''",
        false => "reference = $5",
    };
    format!(
        " FROM cms.feedback
         WHERE $1 IN ('', kind) AND $2 IN ('', app) AND $3 IN ('', status)
           AND ($4::boolean IS NULL OR (published_at IS NOT NULL) = $4) AND {code}"
    )
}

pub async fn count(pool: &PgPool, filter: &Filter, _: &Reader) -> Result<i64, sqlx::Error> {
    let filtered = filtered(filter);
    sqlx::query_scalar(AssertSqlSafe(format!("SELECT count(*){filtered}")))
        .bind(&filter.kind)
        .bind(&filter.app)
        .bind(&filter.status)
        .bind(filter.published)
        .bind(&filter.reference)
        .fetch_one(pool)
        .await
}

/// By the time they were sent.
pub async fn list<S>(
    pool: &PgPool,
    filter: &Filter,
    slice: Slice<S>,
    _: &Reader,
) -> Result<Vec<Entry>, sqlx::Error> {
    let (filtered, direction) = (filtered(filter), slice.direction());
    sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {COLUMNS}{filtered} ORDER BY sent_at {direction}, id {direction} LIMIT $6 OFFSET $7"
    )))
    .bind(&filter.kind)
    .bind(&filter.app)
    .bind(&filter.status)
    .bind(filter.published)
    .bind(&filter.reference)
    .bind(slice.limit)
    .bind(slice.offset)
    .fetch_all(pool)
    .await
}

pub async fn entry(pool: &PgPool, id: i32, reader: &Reader) -> Result<Option<Entry>, sqlx::Error> {
    let email = if reader.sees_addresses() {
        ", email"
    } else {
        ""
    };
    let query = format!("SELECT {COLUMNS}{email} FROM cms.feedback WHERE id = $1");
    sqlx::query_as(AssertSqlSafe(query))
        .bind(id)
        .fetch_optional(pool)
        .await
}

/// `false`: the entry is gone, or it no longer has the state and the note that were `seen`.
pub async fn save(
    pool: &PgPool,
    id: i32,
    seen: &str,
    status: &str,
    note: &str,
    _: &Reader,
) -> Result<bool, sqlx::Error> {
    let saved = sqlx::query(
        "UPDATE cms.feedback SET status = $3, note = $4 WHERE id = $1 AND md5(status || note) = $2",
    )
    .bind(id)
    .bind(seen)
    .bind(status)
    .bind(note)
    .execute(pool)
    .await?;
    Ok(saved.rows_affected() == 1)
}

/// `false`: the entry is gone, or its sender did not agree.
pub async fn publish(pool: &PgPool, id: i32, _: &Moderator) -> Result<bool, sqlx::Error> {
    let published = sqlx::query(
        "UPDATE cms.feedback SET published_at = coalesce(published_at, now()) WHERE id = $1 AND public_ok",
    )
    .bind(id)
    .execute(pool)
    .await?;
    Ok(published.rows_affected() == 1)
}

pub async fn take_back(pool: &PgPool, id: i32, _: &Moderator) -> Result<bool, sqlx::Error> {
    let taken = sqlx::query("UPDATE cms.feedback SET published_at = NULL WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(taken.rows_affected() == 1)
}

pub async fn delete(pool: &PgPool, id: i32, _: &Moderator) -> Result<bool, sqlx::Error> {
    let deleted = sqlx::query("DELETE FROM cms.feedback WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(deleted.rows_affected() == 1)
}

/// Whatever was sent more than twelve months ago; how many that were.
pub async fn delete_old(pool: &PgPool) -> Result<u64, sqlx::Error> {
    let old = "DELETE FROM cms.feedback WHERE sent_at < now() - interval '12 months'";
    Ok(sqlx::query(old).execute(pool).await?.rows_affected())
}

/// Now, and then once a day for as long as the service runs.
pub async fn clean_up(pool: PgPool) {
    let mut day = interval(Duration::from_secs(24 * 60 * 60));
    loop {
        day.tick().await;
        if let Some(deleted) = answer(delete_old(&pool)).await {
            tracing::info!(deleted, "feedback older than twelve months is deleted");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn codes_are_long_enough_to_be_a_secret_and_easy_to_read() {
        let codes: HashSet<_> = (0..1000).map(|_| new_reference()).collect();
        assert_eq!(codes.len(), 1000);
        assert!(codes.iter().all(|code| is_reference(code)), "{codes:?}");
        // Every letter comes, the last one too.
        let used: HashSet<_> = codes.iter().flat_map(|code| code.bytes()).collect();
        assert_eq!(used.len(), LETTERS.len() + 1);
        for wrong in [
            "",
            "K7QM3XWD9FHT",
            "k7qm-3xwd-9fht",
            "K7QM-3XWD-9FH",
            "K7QM-3XWD-9FHTT",
            "K7QM-3XWD-9FH0",
            "K7QM-3XWD-9FHI",
            "K7QM-3XWD-9FHT-",
            "K7QM-3XWD-9FHT\n",
            "-K7QM-3XWD-9FHT",
        ] {
            assert!(!is_reference(wrong), "{wrong:?}");
        }
    }

    #[test]
    fn a_text_is_trimmed_first_and_then_measured() {
        let sent = |sent: &str| text("message", sent, 5);
        assert_eq!(sent("  a\r\nb \n").unwrap(), "a\nb");
        assert_eq!(sent(" 😀😀😀😀😀 ").unwrap(), "😀😀😀😀😀");
        assert_eq!(
            sent("\u{202e}ab\u{202c} \u{2066}שלום\u{2069}").unwrap_err(),
            "message: longer than 5 characters"
        );
        assert_eq!(sent("\u{202e}ab\u{202c}\u{2066}ש\u{2069}").unwrap(), "abש");
        assert_eq!(sent(" \u{2067} ").unwrap_err(), "message: empty");
        for (wrong, problem) in [
            ("", "message: empty"),
            (" \r\n ", "message: empty"),
            ("123456", "message: longer than 5 characters"),
            ("a\tb", "message: has a control"),
            ("a\rb", "message: has a control"),
            ("a\0b", "message: has a control"),
            ("a\u{85}b", "message: has a control"),
        ] {
            let found = sent(wrong).unwrap_err();
            assert!(found.starts_with(problem), "{wrong:?}: {found}");
        }
    }
}
