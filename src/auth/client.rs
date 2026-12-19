//! Calls to `auth` in the name of a signed-in person, over gRPC. `auth` decides; this only carries the question.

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
    /// No answer in time, or one that this version does not know.
    Unavailable,
}

impl Reason {
    fn of(status: &Status) -> Self {
        let reason = status.metadata().get("x-reason");
        match reason.and_then(|reason| reason.to_str().ok()) {
            Some("unauthenticated") => Self::Unauthenticated,
            Some("session_ended") => Self::SessionEnded,
            Some("permission_denied") => Self::PermissionDenied,
            Some("permission_not_held") => Self::PermissionNotHeld,
            Some("target_holds_more") => Self::TargetHoldsMore,
            Some("not_found") => Self::NotFound,
            Some("login_taken") => Self::LoginTaken,
            Some("email_taken") => Self::EmailTaken,
            Some("code_taken") => Self::CodeTaken,
            Some("last_owner") => Self::LastOwner,
            Some("self_forbidden") => Self::SelfForbidden,
            Some("role_locked") => Self::RoleLocked,
            Some("role_in_use") => Self::RoleInUse,
            Some("not_active") => Self::NotActive,
            Some("invalid_login") => Self::InvalidLogin,
            Some("invalid_email") => Self::InvalidEmail,
            Some("invalid_display_name") => Self::InvalidDisplayName,
            Some("invalid_code") => Self::InvalidCode,
            Some("invalid_name") => Self::InvalidName,
            Some("invalid_page") => Self::InvalidPage,
            Some("invalid_query") => Self::InvalidQuery,
            Some("unknown_role") => Self::UnknownRole,
            Some("unknown_permission") => Self::UnknownPermission,
            Some("no_role") => Self::NoRole,
            _ => match status.code() {
                Code::Unauthenticated => Self::Unauthenticated,
                Code::PermissionDenied => Self::PermissionDenied,
                _ => Self::Unavailable,
            },
        }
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
        let status = match timeout(ANSWER_TIMEOUT, send(self.channel.clone(), request)).await {
            Ok(Ok(response)) => return Ok(response.into_inner()),
            Ok(Err(status)) => status,
            Err(_) => Status::deadline_exceeded(format!("no answer within {ANSWER_TIMEOUT:?}")),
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
        let (list, _) = list.split_once("//   The message text").unwrap();
        let words = list.split(|c: char| !c.is_ascii_lowercase() && c != '_');
        let names: Vec<_> = words
            .filter(|w| w.len() > 5 && *w != "snake_case")
            .collect();
        assert_eq!(names.len(), 24, "{names:?}");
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
            seen.push(reason);
        }
        assert_eq!(Reason::of(&Status::unknown("")), Reason::Unavailable);
        assert_eq!(
            Reason::of(&Status::unauthenticated("")),
            Reason::Unauthenticated
        );
    }
}
