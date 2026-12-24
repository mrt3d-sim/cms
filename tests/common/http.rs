//! Requests to the router, as a browser would send them.

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{HeaderMap, Request, header},
};
use form_urlencoded::byte_serialize;
use serde_json::Value;
use tower::ServiceExt;

use super::auth::ISSUER;

pub const ORIGIN: &str = "http://localhost:8082";

pub struct Answer {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: String,
}

impl Answer {
    pub fn header(&self, name: impl header::AsHeaderName) -> &str {
        self.headers.get(name).map_or("", |v| v.to_str().unwrap())
    }

    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap()
    }

    pub fn has(&self, text: &str) -> bool {
        self.body.contains(text)
    }

    /// The value of a hidden field.
    pub fn hidden(&self, name: &str) -> &str {
        let start = format!(r#"name="{name}" value=""#);
        let (_, rest) = self
            .body
            .split_once(&start)
            .expect("the page has the field");
        rest.split('"').next().unwrap()
    }
}

pub async fn send(app: &Router, request: Request<Body>) -> Answer {
    let response = app.clone().oneshot(request).await.unwrap();
    let (parts, body) = response.into_parts();
    let body = to_bytes(body, usize::MAX).await.unwrap();
    Answer {
        status: parts.status.as_u16(),
        headers: parts.headers,
        body: String::from_utf8(body.to_vec()).unwrap(),
    }
}

pub async fn get(app: &Router, path: &str, who: &HeaderMap) -> Answer {
    let mut request = Request::get(path).body(Body::empty()).unwrap();
    request.headers_mut().extend(who.clone());
    send(app, request).await
}

pub async fn post(
    app: &Router,
    path: &str,
    who: &HeaderMap,
    fields: &[(String, String)],
) -> Answer {
    let body: Vec<_> = fields
        .iter()
        .map(|(name, value)| format!("{}={}", encoded(name), encoded(value)))
        .collect();
    let mut request = Request::post(path)
        .header(header::ORIGIN, ORIGIN)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(body.join("&")))
        .unwrap();
    request.headers_mut().extend(who.clone());
    send(app, request).await
}

fn encoded(text: &str) -> String {
    text.bytes().map(|byte| format!("%{byte:02X}")).collect()
}

pub fn fields(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    let owned = |(name, value): &(&str, &str)| ((*name).to_owned(), (*value).to_owned());
    pairs.iter().map(owned).collect()
}

/// The page of `auth` that refreshes the session and sends the browser back to `back`.
pub fn resume(back: &str) -> String {
    let back: String = byte_serialize(format!("{ORIGIN}{back}").as_bytes()).collect();
    format!("{ISSUER}/v1/session/resume?return_to={back}")
}

/// The pages that the rail opens. Every other page has the way back to one of them.
const INDEXES: [&str; 10] = [
    "content",
    "station-facts",
    "releases",
    "revisions",
    "feedback",
    "access",
    "users",
    "roles",
    "invitations",
    "audit",
];

pub fn check_page(page: &Answer, path: &str) {
    assert_eq!(page.header(header::CACHE_CONTROL), "no-store", "{path}");
    assert_eq!(page.header(header::X_CONTENT_TYPE_OPTIONS), "nosniff");
    assert_eq!(page.header(header::REFERRER_POLICY), "strict-origin");
    assert_eq!(
        page.header(header::ACCESS_CONTROL_ALLOW_ORIGIN),
        "",
        "{path}"
    );
    let policy = page.header(header::CONTENT_SECURITY_POLICY);
    assert!(policy.contains("frame-ancestors 'none'") && !policy.contains("unsafe-inline"));
    assert!(policy.contains(&format!("form-action 'self' {ISSUER};")));
    assert!(policy.contains(&format!("connect-src 'self' {ISSUER};")));
    let (_, nonce) = policy.split_once("'nonce-").unwrap();
    let nonce = format!(r#"nonce="{}""#, nonce.split('\'').next().unwrap());
    for script in page.body.split("<script").skip(1) {
        assert!(script.split('>').next().unwrap().contains(&nonce), "{path}");
    }
    // What leads to another app takes the language and the theme along (decision 580).
    for tag in page.body.split('<').filter_map(|tag| tag.split('>').next()) {
        let leads = |to| ["href", "action"].map(|name| format!(r#" {name}="{to}"#));
        let mut away = [ISSUER, "http://localhost:4321/"]
            .into_iter()
            .flat_map(leads);
        let is_away = away.any(|address| tag.contains(&address));
        assert!(!is_away || tag.contains(" data-app"), "{path}: {tag}");
    }
    let name = path
        .split('?')
        .next()
        .unwrap()
        .trim_start_matches("/admin/");
    let has_crumbs = page.has(r#"class="crumbs">"#);
    // A page that only says what went wrong has a button instead.
    let is_page = page.has(r#"<div class="page-head"#);
    assert_eq!(has_crumbs, is_page && !INDEXES.contains(&name), "{path}");
    if has_crumbs {
        let last = page.body.split(r#"<span aria-current="page">"#).nth(1);
        let title = page.body.split("<h1>").nth(1);
        let text = |part: Option<&str>, end| part.unwrap().split(end).next().unwrap().to_owned();
        assert_eq!(text(last, "</li>"), text(title, "</h1>") + "</span>");
    }
    assert!(page.has("bukan produk resmi MRT Jakarta; data disimulasikan."));
    assert!(page.has("not an official MRT Jakarta product; data simulated."));
}
