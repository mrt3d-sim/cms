//! An `auth` made here: its public keys over HTTP, its gRPC server from the proto, and the tokens it would give.

use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json, Router,
    http::{HeaderMap, StatusCode, header::COOKIE},
    routing::get,
};
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use cms::{
    auth::{
        Auth, Editor, Publisher, Restorer, User,
        proto::{
            CheckPermissionRequest, CheckPermissionResponse,
            access_service_server::{AccessService, AccessServiceServer},
            audit_service_server::AuditServiceServer,
            invitation_service_server::InvitationServiceServer,
            role_service_server::RoleServiceServer,
            user_service_server::UserServiceServer,
        },
    },
    config::Config,
};
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use serde_json::{Value, json};
use tokio::{net::TcpListener, time::sleep};
use tonic::{
    Code, Request, Response, Status,
    metadata::MetadataMap,
    transport::{Server, server::TcpIncoming},
};

use super::accounts::Accounts;

/// The issuer of the fixtures too. Only a name here: the fake listens on free ports.
pub const ISSUER: &str = "http://localhost:8083";

pub const KID: &str = "test";

/// What the roles of `auth` may do here.
pub fn permissions(role: &str) -> &'static [&'static str] {
    match role {
        "owner" => &[
            "content.view",
            "content.update",
            "station_facts.view",
            "station_facts.update",
            "releases.view",
            "releases.publish",
            "releases.restore",
            "revisions.view",
            "users.view",
            "users.create",
            "users.update",
            "users.delete",
            "users.assign_roles",
            "roles.view",
            "roles.create",
            "roles.update",
            "roles.delete",
            "invitations.view",
            "invitations.invite",
            "invitations.revoke",
            "audit.view",
            "sim.control",
        ],
        "editor" => &[
            "content.view",
            "content.update",
            "station_facts.view",
            "station_facts.update",
            "releases.view",
            "revisions.view",
        ],
        "viewer" => &[
            "content.view",
            "station_facts.view",
            "releases.view",
            "revisions.view",
        ],
        "operator" => &["sim.control"],
        _ => panic!("{role} is not a role"),
    }
}

pub struct State {
    pub keys: Value,
    /// How often the keys were read.
    pub fetches: usize,
    /// Answers with a fault, instead of the keys.
    pub down: bool,
    /// Before each answer to a permission question.
    pub delay: Duration,
    /// The rights in the tokens are gone since.
    pub rights_gone: bool,
    pub security_version: i32,
    /// Instead of an answer.
    pub error: Option<(Code, &'static str)>,
    /// What came with each question, and the permission in it.
    pub questions: Vec<(MetadataMap, String)>,
    /// Behind the pages about accounts.
    pub accounts: Accounts,
}

#[derive(Clone)]
pub struct FakeAuth {
    state: Arc<Mutex<State>>,
    jwks_url: String,
    grpc_url: String,
}

fn key() -> SigningKey {
    SigningKey::from_slice(&[7; 32]).unwrap()
}

fn jwks() -> Value {
    let point = key().verifying_key().to_sec1_point(false);
    let part = |bytes: &[u8]| BASE64_URL_SAFE_NO_PAD.encode(bytes);
    let (x, y) = (part(point.x().unwrap()), part(point.y().unwrap()));
    json!({ "keys": [{ "kty": "EC", "crv": "P-256", "use": "sig", "alg": "ES256", "kid": KID, "x": x, "y": y }] })
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    since.as_secs()
}

/// What a token says, with the name as the id, so that tests can name an account.
pub fn claims(login: &str, permissions: &[&str]) -> Value {
    json!({
        "iss": ISSUER,
        "aud": "mrt3d-sim",
        "sub": login,
        "sid": "a",
        "ver": 1,
        "login": login,
        "perms": permissions,
        "iat": now(),
        "exp": now() + 600,
    })
}

pub fn signed(kid: &str, claims: &Value) -> String {
    let header = json!({ "typ": "at+jwt", "alg": "ES256", "kid": kid });
    let part = |json: &Value| BASE64_URL_SAFE_NO_PAD.encode(json.to_string());
    let text = format!("{}.{}", part(&header), part(claims));
    let signature: Signature = key().sign(text.as_bytes());
    let signature = BASE64_URL_SAFE_NO_PAD.encode(signature.to_bytes());
    format!("{text}.{signature}")
}

pub fn cookie(jwt: &str) -> HeaderMap {
    HeaderMap::from_iter([(COOKIE, format!("mrt3d_access={jwt}").parse().unwrap())])
}

/// The cookie of somebody who is signed in.
pub fn session(login: &str, role: &str) -> HeaderMap {
    cookie(&signed(KID, &claims(login, permissions(role))))
}

impl FakeAuth {
    pub async fn start() -> Self {
        let http = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let grpc = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let state = State {
            keys: jwks(),
            fetches: 0,
            down: false,
            delay: Duration::ZERO,
            rights_gone: false,
            security_version: 1,
            error: None,
            questions: Vec::new(),
            accounts: Accounts::new(),
        };
        let auth = Self {
            state: Arc::new(Mutex::new(state)),
            jwks_url: format!("http://{}/keys", http.local_addr().unwrap()),
            grpc_url: format!("http://{}", grpc.local_addr().unwrap()),
        };
        let keys = auth.clone();
        let keys = Router::new().route("/keys", get(async move || keys.keys()));
        tokio::spawn(async move { axum::serve(http, keys).await });
        let server = Server::builder()
            .add_service(AccessServiceServer::new(auth.clone()))
            .add_service(UserServiceServer::new(auth.clone()))
            .add_service(RoleServiceServer::new(auth.clone()))
            .add_service(InvitationServiceServer::new(auth.clone()))
            .add_service(AuditServiceServer::new(auth.clone()));
        tokio::spawn(server.serve_with_incoming(TcpIncoming::from(grpc)));
        auth
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn keys(&self) -> (StatusCode, Json<Value>) {
        let mut state = self.state();
        state.fetches += 1;
        let status = if state.down {
            StatusCode::INTERNAL_SERVER_ERROR
        } else {
            StatusCode::OK
        };
        (status, Json(state.keys.clone()))
    }

    /// The defaults, this `auth`, and `variables`. The DSN in it is not used.
    pub fn config(&self, variables: &[(&str, &str)]) -> Config {
        let own = [
            ("CMS_POSTGRES_DSN", "postgres://cms@unused/cms"),
            ("CMS_AUTH_JWKS_URL", &self.jwks_url),
            ("CMS_AUTH_GRPC_URL", &self.grpc_url),
        ];
        let find = |name: &str| {
            let mut all = variables.iter().chain(&own);
            all.find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        };
        Config::new(find).ok().unwrap()
    }

    pub async fn user(&self, login: &str, role: &str) -> User {
        let auth = Auth::new(&self.config(&[]));
        auth.user(&session(login, role)).await.unwrap()
    }

    pub async fn editor(&self, login: &str, document: &str) -> Editor {
        let user = self.user(login, "editor").await;
        user.editor(document).unwrap()
    }

    pub async fn publisher(&self, login: &str) -> Publisher {
        let auth = Auth::new(&self.config(&[]));
        let user = self.user(login, "owner").await;
        auth.publisher(&user).await.unwrap()
    }

    pub async fn restorer(&self, login: &str) -> Restorer {
        let auth = Auth::new(&self.config(&[]));
        let user = self.user(login, "owner").await;
        auth.restorer(&user).await.unwrap()
    }
}

pub fn refusal(code: Code, reason: &str) -> Status {
    let mut status = Status::new(code, "no");
    let reason = reason.parse().unwrap();
    status.metadata_mut().insert("x-reason", reason);
    status
}

#[tonic::async_trait]
impl AccessService for FakeAuth {
    async fn check_permission(
        &self,
        request: Request<CheckPermissionRequest>,
    ) -> Result<Response<CheckPermissionResponse>, Status> {
        let (metadata, _, question) = request.into_parts();
        let bearer = metadata.get("authorization").unwrap().to_str().unwrap();
        let claims = bearer.split('.').nth(1).unwrap().to_owned();
        let claims = BASE64_URL_SAFE_NO_PAD.decode(claims).unwrap();
        let claims: Value = serde_json::from_slice(&claims).unwrap();
        let holds = claims["perms"].as_array().unwrap();
        let holds = holds.contains(&json!(question.permission));
        let delay = self.state().delay;
        sleep(delay).await;
        let mut state = self.state();
        state.questions.push((metadata, question.permission));
        if let Some((code, reason)) = state.error {
            return Err(refusal(code, reason));
        }
        Ok(Response::new(CheckPermissionResponse {
            allowed: holds && !state.rights_gone,
            security_version: state.security_version,
        }))
    }
}
