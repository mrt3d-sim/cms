//! Who is asking, and what they may do (CMS-07, ADR 0014).
//!
//! People sign in at `auth`, which gives their browser an access token. `User` comes only from a token that counts. The
//! functions in `store` ask for an `Editor`, a `Publisher` or a `Restorer`, those in `feedback` for a `Reader` or a
//! `Moderator`, and all of them come only from a `User` with the right, so a caller cannot forget the check.

mod accounts;
mod client;
mod events;
mod http;
mod keys;

use std::{hint::black_box, sync::Arc};

use axum::http::{HeaderMap, header::COOKIE};

use crate::{
    ANSWER_TIMEOUT,
    config::{Config, is_noreply},
};
use client::Client;
use keys::Tokens;

pub use client::Reason;
pub(crate) use http::{SignedIn, no_store, own_origin, sign_in};
pub use keys::NoUser;

/// Messages, client and server of the gRPC interface of `auth`; the server is for the tests.
#[allow(clippy::all, clippy::pedantic)]
pub mod proto {
    tonic::include_proto!("mrt3d.auth.v1");
}

/// The access token. The name is in the contract.
const ACCESS: &str = "mrt3d_access";

/// Of the cookies with that name, so many are checked.
const COOKIES: usize = 8;

/// The author of what the command line did. No account can have this name.
pub(crate) const COMMAND_LINE: &str = "command line";

pub struct Auth {
    tokens: Tokens,
    client: Client,
    owner_github_email: Option<String>,
}

impl Auth {
    /// Listens for account events when there is a broker. Needs the Tokio runtime.
    pub fn new(config: &Config) -> Arc<Self> {
        let auth = Arc::new(Self {
            tokens: Tokens::new(config),
            client: Client::new(config),
            owner_github_email: config.owner_github_email.clone(),
        });
        if let Some(broker) = config.amqp_url.clone() {
            tokio::spawn(events::listen(broker, auth.clone()));
        }
        auth
    }

    /// The person whose access token came with the request. A page on a neighbouring sub-domain can add a cookie of the
    /// same name, so one that does not count must not hide the right one.
    pub async fn user(&self, headers: &HeaderMap) -> Result<User, NoUser> {
        let mut refused = NoUser::SignedOut;
        for token in cookies(headers, ACCESS).take(COOKIES) {
            match self.tokens.check(token).await {
                Ok(user) => return Ok(user),
                Err(NoUser::Unavailable) => refused = NoUser::Unavailable,
                Err(NoUser::SignedOut) => {}
            }
        }
        Err(refused)
    }

    /// Asks `auth`, because a release goes to the public site and a token can be ten minutes old.
    pub async fn publisher(&self, user: &User) -> Result<Publisher, Reason> {
        self.check_now(user, "releases.publish").await?;
        let author = self.author(user).await;
        Ok(Publisher(user.login.clone(), author))
    }

    /// As `publisher`.
    pub async fn restorer(&self, user: &User) -> Result<Restorer, Reason> {
        self.check_now(user, "releases.restore").await?;
        let author = self.author(user).await;
        Ok(Restorer(user.login.clone(), author))
    }

    /// As `publisher`: what is published there is on the public site too, and what is deleted is gone.
    pub async fn moderator(&self, user: &User) -> Result<Moderator, Reason> {
        self.check_now(user, "releases.publish").await?;
        Ok(Moderator(user.login.clone()))
    }

    /// The author of the commit in `web`. Without an answer of `auth` the cms itself: a release does not wait for that.
    async fn author(&self, user: &User) -> Option<Author> {
        let request = proto::GetUserRequest {
            user_id: user.id.clone(),
        };
        match self.get_user(user, request).await {
            Ok(answer) => author_of(&answer.user?, self.owner_github_email.as_deref()),
            Err(reason) => {
                tracing::warn!(
                    ?reason,
                    "the commit names the cms: the account was not read"
                );
                None
            }
        }
    }

    async fn check_now(&self, user: &User, permission: &str) -> Result<(), Reason> {
        let question = proto::CheckPermissionRequest {
            permission: permission.into(),
        };
        let ask = async |channel, request| {
            let mut access = proto::access_service_client::AccessServiceClient::new(channel);
            access.check_permission(request).await
        };
        let answer = self
            .client
            .call(user, question, ANSWER_TIMEOUT, ask)
            .await?;
        self.tokens.raise_floor(&user.id, answer.security_version);
        if answer.allowed {
            Ok(())
        } else {
            Err(Reason::PermissionDenied)
        }
    }
}

/// Somebody who is signed in. Not `Debug`: it holds the access token.
#[derive(Clone)]
pub struct User {
    id: String,
    login: String,
    name: String,
    /// Codes.
    roles: Vec<String>,
    /// As `<module>.<action>`.
    permissions: Vec<String>,
    /// Unix time.
    issued_at: i64,
    /// The file name below `/avatars/` of `auth`, as of the token.
    picture: Option<String>,
    token: String,
}

impl User {
    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    pub fn login(&self) -> &str {
        &self.login
    }

    /// What people call the person: only to show, like `roles`. The login where the token has no name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The codes of the roles, as of the token. What they allow is in `can`.
    pub fn roles(&self) -> &[String] {
        &self.roles
    }

    /// As of the token, so up to ten minutes ago. Enough to show a page, not to publish.
    pub fn can(&self, permission: &str) -> bool {
        self.permissions.iter().any(|p| p == permission)
    }

    /// Has something to do here: `sim.control` alone is for the dashboard.
    pub fn can_admin(&self) -> bool {
        self.permissions.iter().any(|p| p != "sim.control")
    }

    /// May read the drafts of this document.
    pub fn can_view(&self, document: &str) -> bool {
        self.can(&view_permission(document))
    }

    /// Also needs the right to read it: a refused save shows the text of somebody else.
    pub fn editor(&self, document: &str) -> Option<Editor> {
        let may = self.can_view(document) && self.can(&format!("{}.update", module(document)));
        may.then(|| Editor {
            login: self.login.clone(),
            document: document.into(),
        })
    }

    pub fn reader(&self) -> Option<Reader> {
        self.can("content.update").then(|| Reader {
            login: self.login.clone(),
            sees_addresses: self.can("releases.publish"),
        })
    }

    pub fn picture(&self) -> Option<&str> {
        self.picture.as_deref()
    }

    pub(crate) fn issued_at(&self) -> i64 {
        self.issued_at
    }
}

pub(crate) fn view_permission(document: &str) -> String {
    format!("{}.view", module(document))
}

/// The module of the permissions for a document.
fn module(document: &str) -> &'static str {
    if document.starts_with("station.") {
        "station_facts"
    } else {
        "content"
    }
}

/// May save drafts of one document.
pub struct Editor {
    login: String,
    document: String,
}

impl Editor {
    pub fn login(&self) -> &str {
        &self.login
    }

    pub fn document(&self) -> &str {
        &self.document
    }
}

/// Whom a commit in `web` names as its author, so that GitHub shows their picture. The committer stays the cms.
#[derive(Clone, Debug, PartialEq)]
pub struct Author {
    pub name: String,
    /// A GitHub noreply address, never another one: the repo is public.
    pub email: String,
}

/// The address of the account, or for an owner without one the address of the config; otherwise none.
fn author_of(account: &proto::User, owner_github_email: Option<&str>) -> Option<Author> {
    let owner = account.role_codes.iter().any(|role| role == "owner");
    let email = match &*account.commit_email {
        "" if owner => owner_github_email?,
        email => email,
    };
    is_noreply(email).then(|| Author {
        name: account.display_name.clone(),
        email: email.into(),
    })
}

/// May publish: `auth` said so a moment ago.
pub struct Publisher(String, Option<Author>);

impl Publisher {
    /// Only for the command line: who can run the binary with its DSN owns the database anyway.
    pub fn of_the_command_line() -> Self {
        Self(COMMAND_LINE.into(), None)
    }

    pub fn login(&self) -> &str {
        &self.0
    }

    pub fn author(&self) -> Option<&Author> {
        self.1.as_ref()
    }
}

/// May restore a release: `auth` said so a moment ago.
pub struct Restorer(String, Option<Author>);

impl Restorer {
    pub fn login(&self) -> &str {
        &self.0
    }

    pub fn author(&self) -> Option<&Author> {
        self.1.as_ref()
    }
}

/// May read what visitors sent, and answer it with a state and a note.
pub struct Reader {
    login: String,
    sees_addresses: bool,
}

impl Reader {
    pub fn login(&self) -> &str {
        &self.login
    }

    /// The e-mail address of a visitor is only for who may publish (decision 632).
    pub fn sees_addresses(&self) -> bool {
        self.sees_addresses
    }
}

/// May publish, take back and delete what visitors sent: `auth` said so a moment ago.
pub struct Moderator(String);

impl Moderator {
    pub fn login(&self) -> &str {
        &self.0
    }
}

fn cookies<'a>(headers: &'a HeaderMap, name: &str) -> impl Iterator<Item = &'a str> {
    headers
        .get_all(COOKIE)
        .iter()
        // Each on its own: another site can set one with any byte in it, and that must not hide the rest.
        .flat_map(|value| value.as_bytes().split(|byte| *byte == b';'))
        // ASCII blanks only: a browser lets any site set a name with `__Host-` behind another kind of blank.
        .filter_map(|pair| str::from_utf8(pair.trim_ascii()).ok()?.split_once('='))
        .filter(move |(key, value)| *key == name && !value.is_empty())
        .map(|(_, value)| value)
}

/// Takes the same time wherever the first difference is, so that a key cannot be guessed byte by byte.
pub(crate) fn same(a: &str, b: &str) -> bool {
    let pairs = a.bytes().zip(b.bytes());
    a.len() == b.len() && pairs.fold(0, |d, (a, b)| black_box(d | (a ^ b))) == 0
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    #[test]
    fn same_compares_every_byte() {
        assert!(same("key", "key"));
        for other in ["", "ke", "keys", "xey", "kex"] {
            assert!(!same("key", other), "{other}");
        }
    }

    #[test]
    fn cookies_of_one_name() {
        let mut headers = HeaderMap::new();
        assert_eq!(cookies(&headers, ACCESS).count(), 0);
        headers.append(COOKIE, "xmrt3d_access=1; mrt3d_access=".parse().unwrap());
        assert_eq!(cookies(&headers, ACCESS).count(), 0);
        let two = "a=b; mrt3d_access=2;c; mrt3d_access=3";
        headers.append(COOKIE, two.parse().unwrap());
        assert!(cookies(&headers, ACCESS).eq(["2", "3"]));
    }

    #[test]
    fn a_cookie_with_other_letters_hides_only_itself() {
        // "café" in UTF-8 and in Latin-1, and a name that begins with a blank from Unicode.
        for other in [
            &b"other=caf\xc3\xa9"[..],
            b"other=caf\xe9",
            b"\xe2\x80\x80mrt3d_access=1",
        ] {
            let sent = [other, b"; mrt3d_access=2"].concat();
            let mut headers = HeaderMap::new();
            headers.append(COOKIE, HeaderValue::from_bytes(&sent).unwrap());
            assert!(cookies(&headers, ACCESS).eq(["2"]));
        }
    }

    #[test]
    fn the_author_of_a_commit() {
        const OWN: &str = "1+own@users.noreply.github.com";
        const CONFIG: &str = "2+config@users.noreply.github.com";
        let account = |role: &str, email: &str| proto::User {
            display_name: "Sample Person".into(),
            role_codes: vec![role.into()],
            commit_email: email.into(),
            ..Default::default()
        };
        let author = |email: &str| {
            Some(Author {
                name: "Sample Person".into(),
                email: email.into(),
            })
        };
        assert_eq!(
            author_of(&account("editor", OWN), Some(CONFIG)),
            author(OWN)
        );
        assert_eq!(author_of(&account("owner", OWN), Some(CONFIG)), author(OWN));
        assert_eq!(
            author_of(&account("owner", ""), Some(CONFIG)),
            author(CONFIG)
        );
        assert_eq!(author_of(&account("owner", ""), None), None);
        assert_eq!(author_of(&account("editor", ""), Some(CONFIG)), None);
        // `auth` takes no other address; if one came, it would not reach the public repo.
        assert_eq!(
            author_of(&account("owner", "me@example.org"), Some(CONFIG)),
            None
        );
    }

    #[test]
    fn a_document_needs_the_rights_of_its_module() {
        let user = |permissions: &[&str]| User {
            id: "1".into(),
            login: "a".into(),
            name: "a".into(),
            roles: Vec::new(),
            permissions: permissions.iter().map(|p| (*p).to_owned()).collect(),
            issued_at: 0,
            picture: None,
            token: String::new(),
        };
        let content = user(&["content.view", "content.update"]);
        assert!(content.editor("hero").is_some());
        assert!(content.editor("station.BHI").is_none() && !content.can_view("station.BHI"));
        let facts = user(&["station_facts.view", "station_facts.update"]);
        assert!(facts.editor("station.BHI").is_some() && facts.editor("hero").is_none());
        for too_little in [&["content.view"][..], &["content.update"], &[]] {
            assert!(user(too_little).editor("hero").is_none());
        }
    }
}
