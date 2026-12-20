//! Calls to `auth` in the name of a signed-in person, over gRPC. `auth` decides; this only carries the question.

use std::time::Duration;

use tokio::time::timeout;
use tonic::{
    Code, Request, Response, Status,
    metadata::{Ascii, MetadataValue},
    transport::{Channel, Endpoint},
};

use super::User;
use crate::{ANSWER_TIMEOUT, config::Config, log};

/// Why `auth` did not do it: the trailer `x-reason`, as listed in the proto.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reason {
    Unauthenticated,
    SessionEnded,
    PermissionDenied,
    PermissionNotHeld,
    TargetHoldsMore,
    NotFound,
    LoginTaken,
    EmailTaken,
    CodeTaken,
    ReservedCode,
    LastOwner,
    SelfForbidden,
    RoleLocked,
    RoleInUse,
    NotActive,
    InvalidLogin,
    InvalidEmail,
    InvalidDisplayName,
    InvalidCode,
    InvalidName,
    InvalidPage,
    InvalidQuery,
    UnknownRole,
    UnknownPermission,
    NoRole,
    TooManyRoles,
    /// No answer in time, or one that this version does not know.
    Unavailable,
}

const REASONS: [(&str, Reason); 26] = [
    ("unauthenticated", Reason::Unauthenticated),
    ("session_ended", Reason::SessionEnded),
    ("permission_denied", Reason::PermissionDenied),
    ("permission_not_held", Reason::PermissionNotHeld),
    ("target_holds_more", Reason::TargetHoldsMore),
    ("not_found", Reason::NotFound),
    ("login_taken", Reason::LoginTaken),
    ("email_taken", Reason::EmailTaken),
    ("code_taken", Reason::CodeTaken),
    ("reserved_code", Reason::ReservedCode),
    ("last_owner", Reason::LastOwner),
    ("self_forbidden", Reason::SelfForbidden),
    ("role_locked", Reason::RoleLocked),
    ("role_in_use", Reason::RoleInUse),
    ("not_active", Reason::NotActive),
    ("invalid_login", Reason::InvalidLogin),
    ("invalid_email", Reason::InvalidEmail),
    ("invalid_display_name", Reason::InvalidDisplayName),
    ("invalid_code", Reason::InvalidCode),
    ("invalid_name", Reason::InvalidName),
    ("invalid_page", Reason::InvalidPage),
    ("invalid_query", Reason::InvalidQuery),
    ("unknown_role", Reason::UnknownRole),
    ("unknown_permission", Reason::UnknownPermission),
    ("no_role", Reason::NoRole),
    ("too_many_roles", Reason::TooManyRoles),
];

impl Reason {
    fn of(status: &Status) -> Self {
        let reason = status.metadata().get("x-reason");
        let reason = reason.and_then(|reason| reason.to_str().ok());
        let known = REASONS.iter().find(|(name, _)| Some(*name) == reason);
        match (known, status.code()) {
            (Some((_, reason)), _) => *reason,
            (None, Code::Unauthenticated) => Self::Unauthenticated,
            (None, Code::PermissionDenied) => Self::PermissionDenied,
            _ => Self::Unavailable,
        }
    }

    /// As in the proto.
    pub(crate) fn name(self) -> &'static str {
        let known = REASONS.iter().find(|(_, reason)| *reason == self);
        known.map_or("unavailable", |(name, _)| *name)
    }
}

pub struct Client {
    channel: Channel,
}

impl Client {
    /// Connects at the first call, and again whenever the connection is gone.
    pub fn new(config: &Config) -> Self {
        let endpoint = Endpoint::from_shared(config.auth_grpc_url.clone())
            .expect("the config has checked it")
            .connect_timeout(ANSWER_TIMEOUT);
        Self {
            channel: endpoint.connect_lazy(),
        }
    }

    /// Sends `message` with the token of `user` and the id of the request that is being answered.
    pub async fn call<T, R>(
        &self,
        user: &User,
        message: T,
        limit: Duration,
        send: impl AsyncFnOnce(Channel, Request<T>) -> Result<Response<R>, Status>,
    ) -> Result<R, Reason> {
        let mut request = Request::new(message);
        let bearer: MetadataValue<Ascii> = format!("Bearer {}", user.token)
            .parse()
            .expect("a token that was checked is ASCII");
        request.metadata_mut().insert("authorization", bearer);
        if let Some(Ok(id)) = log::current_request_id().map(|id| id.parse()) {
            request.metadata_mut().insert("x-request-id", id);
        }
        let status = match timeout(limit, send(self.channel.clone(), request)).await {
            Ok(Ok(response)) => return Ok(response.into_inner()),
            Ok(Err(status)) => status,
            Err(_) => Status::deadline_exceeded(format!("no answer within {limit:?}")),
        };
        let reason = Reason::of(&status);
        if reason == Reason::Unavailable {
            let (code, error) = (status.code().description(), status.message());
            tracing::error!(code, error, "auth does not answer");
        }
        Err(reason)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every reason in the proto has a value of its own.
    #[test]
    fn reasons() {
        let proto = include_str!("../../proto/mrt3d/auth/v1/auth.proto");
        let (_, list) = proto.split_once("in the trailer `x-reason`").unwrap();
        let (list, _) = list.split_once("//   UNAVAILABLE").unwrap();
        let words = list.split(|c: char| !c.is_ascii_lowercase() && c != '_');
        let names: Vec<_> = words
            .filter(|w| w.len() > 5 && *w != "snake_case")
            .collect();
        assert_eq!(names.len(), 26, "{names:?}");
        let mut seen = Vec::new();
        for name in names {
            let mut status = Status::internal("");
            status
                .metadata_mut()
                .insert("x-reason", name.parse().unwrap());
            let reason = Reason::of(&status);
            assert!(
                reason != Reason::Unavailable && !seen.contains(&reason),
                "{name}"
            );
            assert_eq!(reason.name(), name);
            let key = format!("reason.{name}");
            assert_ne!(crate::i18n::t(&key).id, key);
            seen.push(reason);
        }
        assert_eq!(Reason::of(&Status::unknown("")), Reason::Unavailable);
        assert_eq!(
            Reason::of(&Status::unauthenticated("")),
            Reason::Unauthenticated
        );
    }
}
