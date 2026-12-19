//! Accounts and sessions (CMS-07).
//!
//! `User` comes only from a live session and `Owner` only from a `User` with that role. The functions in `store` take
//! them as arguments, so a caller cannot forget the check.

mod hash;
mod http;
mod limit;
mod page;

use std::hint::black_box;

use axum::http::{HeaderMap, header::COOKIE};
use sha2::{Digest, Sha256};
use sqlx::PgPool;

pub(crate) use http::{no_store, own_origin, sign_in, sign_out};
pub(crate) use limit::Limiter;
pub(crate) use page::sign_in_page;

/// The name is in the contract.
const SESSION: &str = "cms_session";
const MIN_PASSPHRASE: usize = 15;
const MAX_PASSPHRASE: usize = 256;

/// 12 hours without a request, or 7 days in any case. A macro, because a query is put together from literals.
/// `s` is `cms.sessions`.
macro_rules! alive {
    () => {
        "(s.last_seen_at > now() - interval '12 hours' AND s.created_at > now() - interval '7 days')"
    };
}
use alive;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Role {
    Owner,
    Editor,
}

impl Role {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "owner" => Some(Self::Owner),
            "editor" => Some(Self::Editor),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Editor => "editor",
        }
    }
}

/// Somebody who is signed in.
#[derive(Debug)]
pub struct User {
    login: String,
    role: Role,
}

impl User {
    /// The user of the session cookie, which this extends.
    pub async fn from_session(
        pool: &PgPool,
        headers: &HeaderMap,
    ) -> Result<Option<Self>, sqlx::Error> {
        let Some(token) = cookie(headers, SESSION) else {
            return Ok(None);
        };
        let row: Option<(String, String)> = sqlx::query_as(concat!(
            "UPDATE cms.sessions s SET last_seen_at = now() FROM cms.users u
             WHERE token_hash = $1 AND u.id = s.user_id AND ",
            alive!(),
            " RETURNING u.login, u.role"
        ))
        .bind(sha256(token))
        .fetch_optional(pool)
        .await?;
        Ok(row.and_then(|(login, role)| {
            let role = Role::parse(&role)?;
            Some(Self { login, role })
        }))
    }

    pub fn login(&self) -> &str {
        &self.login
    }

    pub fn role(&self) -> Role {
        self.role
    }

    /// What publishing and restoring need; `None` for an editor.
    pub fn into_owner(self) -> Option<Owner> {
        (self.role == Role::Owner).then_some(Owner(self))
    }
}

#[derive(Debug)]
pub struct Owner(User);

impl Owner {
    /// Only for the command line: who can run the binary with its DSN owns the database anyway.
    pub fn of_the_command_line() -> Self {
        Self(User {
            login: "command line".into(),
            role: Role::Owner,
        })
    }

    pub fn user(&self) -> &User {
        &self.0
    }
}

/// Adds an account. The messages are for the command line.
pub async fn create_user(
    pool: &PgPool,
    login: &str,
    role: Role,
    passphrase: String,
) -> Result<(), String> {
    let login = normal_login(login)
        .ok_or("a login is 1 to 64 letters (a-z), digits, dots, hyphens or underscores")?;
    let hash = new_hash(passphrase).await?;
    let created = sqlx::query(
        "INSERT INTO cms.users (login, role, hash) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
    )
    .bind(&login)
    .bind(role.as_str())
    .bind(hash)
    .execute(pool)
    .await
    .map_err(|e| e.to_string())?;
    match created.rows_affected() {
        0 => Err(format!("login {login} exists already")),
        _ => Ok(()),
    }
}

/// Replaces a lost passphrase and signs the user out everywhere.
pub async fn reset_passphrase(
    pool: &PgPool,
    login: &str,
    passphrase: String,
) -> Result<(), String> {
    let hash = new_hash(passphrase).await?;
    let reset = async {
        let mut tx = pool.begin().await?;
        let id: Option<i32> =
            sqlx::query_scalar("UPDATE cms.users SET hash = $2 WHERE login = $1 RETURNING id")
                .bind(normal_login(login))
                .bind(hash)
                .fetch_optional(&mut *tx)
                .await?;
        sqlx::query("DELETE FROM cms.sessions WHERE user_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok::<_, sqlx::Error>(id)
    };
    match reset.await.map_err(|e| e.to_string())? {
        Some(_) => Ok(()),
        None => Err("there is no such login".into()),
    }
}

async fn new_hash(passphrase: String) -> Result<String, String> {
    if !(MIN_PASSPHRASE..=MAX_PASSPHRASE).contains(&passphrase.chars().count())
        || passphrase.contains(char::is_control)
    {
        return Err(format!(
            "a passphrase is one line of {MIN_PASSPHRASE} to {MAX_PASSPHRASE} characters"
        ));
    }
    hash::create(passphrase).await
}

/// As stored; `None` when no account can have this login.
fn normal_login(text: &str) -> Option<String> {
    let login = text.trim().to_ascii_lowercase();
    let valid = (1..=64).contains(&login.len())
        && login
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b));
    valid.then_some(login)
}

fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value)
}

/// 256 random bits as text.
fn random_text() -> Result<String, getrandom::Error> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes)?;
    Ok(hex(&bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn sha256(text: &str) -> Vec<u8> {
    Sha256::digest(text).to_vec()
}

/// Takes the same time wherever the first difference is, so that a key cannot be guessed byte by byte.
pub(crate) fn same(a: &str, b: &str) -> bool {
    let pairs = a.bytes().zip(b.bytes());
    a.len() == b.len() && pairs.fold(0, |d, (a, b)| black_box(d | (a ^ b))) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_compares_every_byte() {
        assert!(same("key", "key"));
        for other in ["", "ke", "keys", "xey", "kex"] {
            assert!(!same("key", other), "{other}");
        }
    }

    #[test]
    fn logins() {
        assert_eq!(normal_login(" Dida.P ").as_deref(), Some("dida.p"));
        for text in ["", " ", "a b", "a\0", "é", &"x".repeat(65)] {
            assert_eq!(normal_login(text), None, "{text:?}");
        }
    }

    #[test]
    fn cookies() {
        let mut headers = HeaderMap::new();
        assert_eq!(cookie(&headers, SESSION), None);
        headers.append(COOKIE, "xcms_session=1; a=b".parse().unwrap());
        assert_eq!(cookie(&headers, SESSION), None);
        headers.append(COOKIE, "a=b; cms_session=2;c".parse().unwrap());
        assert_eq!(cookie(&headers, SESSION), Some("2"));
    }
}
