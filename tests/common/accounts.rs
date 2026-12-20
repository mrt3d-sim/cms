//! The services of the fake `auth` behind the pages about accounts. They keep no rules: a test says what is refused, and
//! looks at what was asked.

use std::{fmt::Debug, time::Duration};

use cms::auth::proto::{
    audit_service_server::AuditService, invitation_service_server::InvitationService,
    role_service_server::RoleService, user_service_server::UserService, *,
};
use prost_types::Timestamp;
use tokio::time::sleep;
use tonic::{Code, Request, Response, Status};

use super::auth::{FakeAuth, permissions, refusal};

/// The links that `auth` gives once. A test looks for the code in them.
pub const LINK_CODE: &str = "hunter2-code";

pub struct Accounts {
    pub users: Vec<User>,
    pub roles: Vec<Role>,
    pub invitations: Vec<Invitation>,
    pub events: Vec<AuditEvent>,
    /// The rows that a list has in all, when that is more than it gives here.
    pub total: Option<i32>,
    pub email_sent: bool,
    /// The call to refuse, and why. `unavailable` for an answer without a reason.
    pub refuse: Option<(&'static str, &'static str)>,
    /// The calls that take 3 s.
    pub slow: &'static [&'static str],
    /// What was asked, without its metadata.
    pub calls: Vec<(&'static str, String)>,
}

impl Accounts {
    pub fn new() -> Self {
        let role = |code: &str| Role {
            code: code.into(),
            name: code.to_uppercase(),
            locked: code == "owner",
            permission_codes: codes(permissions(code)),
            member_count: 1,
        };
        let user = |login: &str, role: &str| User {
            id: login.into(),
            login: login.into(),
            display_name: format!("Name of {login}"),
            email: format!("{login}@example.com"),
            status: UserStatus::Active.into(),
            role_codes: vec![role.into()],
            permission_codes: codes(permissions(role)),
            credentials_set: true,
            created_at: Some(at(1)),
            ..Default::default()
        };
        Self {
            users: vec![user("tester-a", "owner"), user("tester-b", "editor")],
            roles: ["owner", "editor", "operator", "viewer"].map(role).into(),
            invitations: vec![Invitation {
                id: "inv-1".into(),
                email: "new@example.com".into(),
                login: "new".into(),
                role_codes: vec!["viewer".into()],
                status: InvitationStatus::Pending.into(),
                created_at: Some(at(1)),
                expires_at: Some(at(2)),
                ..Default::default()
            }],
            events: vec![AuditEvent {
                id: 7,
                at: Some(at(1)),
                actor_login: "tester-a".into(),
                action: "role.permissions_changed".into(),
                target_type: "role".into(),
                target_id: "editor".into(),
                target_label: "editor".into(),
                request_id: "req-7".into(),
                detail_json: r#"{"added":["releases.publish"],"removed":[]}"#.into(),
            }],
            total: None,
            email_sent: true,
            refuse: None,
            slow: &[],
            calls: Vec::new(),
        }
    }

    /// The calls that change something, since the last time.
    pub fn writes(&mut self) -> Vec<(&'static str, String)> {
        let calls = std::mem::take(&mut self.calls);
        let reads = ["list_", "get_"];
        let is_read = |name: &str| reads.iter().any(|read| name.starts_with(read));
        calls.into_iter().filter(|(n, _)| !is_read(n)).collect()
    }

    fn user(&self, id: &str) -> Result<User, Status> {
        let found = self.users.iter().find(|user| user.id == id);
        found.cloned().ok_or_else(not_found)
    }

    fn role(&self, code: &str) -> Result<Role, Status> {
        let found = self.roles.iter().find(|role| role.code == code);
        found.cloned().ok_or_else(not_found)
    }

    fn invitation(&self, id: &str) -> Result<Invitation, Status> {
        let found = self.invitations.iter().find(|found| found.id == id);
        found.cloned().ok_or_else(not_found)
    }

    /// One page of `rows`. There are no rows after the last page.
    fn page<R: Clone>(&self, rows: &[R], page: Option<PageRequest>) -> (Vec<R>, Option<PageInfo>) {
        let total = self.total.unwrap_or(rows.len() as i32);
        let PageRequest { page, page_size } = page.unwrap_or_default();
        let (page, page_size) = (page.max(1), page_size.max(25));
        let there = (page - 1) * page_size < total;
        let rows = if there { rows.to_vec() } else { Vec::new() };
        let info = PageInfo {
            page,
            page_size,
            total,
        };
        (rows, Some(info))
    }

    fn link(&self) -> Option<SetupLink> {
        Some(SetupLink {
            url: format!("http://localhost:8083/setup/{LINK_CODE}"),
            expires_at: Some(at(2)),
            email_sent: self.email_sent,
        })
    }
}

pub fn at(seconds: i64) -> Timestamp {
    Timestamp { seconds, nanos: 0 }
}

pub fn codes(codes: &[&str]) -> Vec<String> {
    codes.iter().map(|code| (*code).to_owned()).collect()
}

fn not_found() -> Status {
    refusal(Code::NotFound, "not_found")
}

impl FakeAuth {
    fn answer<T: Debug, A>(
        &self,
        name: &'static str,
        request: Request<T>,
        answer: impl FnOnce(&Accounts, T) -> Result<A, Status>,
    ) -> Result<Response<A>, Status> {
        assert!(request.metadata().contains_key("authorization"), "{name}");
        let accounts = &mut self.state().accounts;
        let request = request.into_inner();
        accounts.calls.push((name, format!("{request:?}")));
        match accounts.refuse {
            Some((call, "unavailable")) if call == name => Err(Status::unavailable("away")),
            Some((call, reason)) if call == name => Err(refusal(Code::InvalidArgument, reason)),
            _ => answer(accounts, request).map(Response::new),
        }
    }
}

macro_rules! service {
    ($service:ident { $($call:ident: $request:ident => $answer:ident = $how:expr;)* }) => {
        #[tonic::async_trait]
        impl $service for FakeAuth {
            $(
                async fn $call(
                    &self,
                    request: Request<$request>,
                ) -> Result<Response<$answer>, Status> {
                    let is_slow = self.state().accounts.slow.contains(&stringify!($call));
                    if is_slow {
                        sleep(Duration::from_secs(3)).await;
                    }
                    self.answer(stringify!($call), request, $how)
                }
            )*
        }
    };
}

service! {
    UserService {
        list_users: ListUsersRequest => ListUsersResponse = |all, request| {
            let (users, page) = all.page(&all.users, request.page);
            Ok(ListUsersResponse { users, page })
        };
        get_user: GetUserRequest => GetUserResponse = |all, request| {
            Ok(GetUserResponse { user: Some(all.user(&request.user_id)?) })
        };
        create_user: CreateUserRequest => CreateUserResponse = |all, request| {
            let user = User {
                id: "new-id".into(),
                login: request.login,
                email: request.email,
                ..Default::default()
            };
            Ok(CreateUserResponse { user: Some(user), setup_link: all.link() })
        };
        update_user: UpdateUserRequest => UpdateUserResponse = |all, request| {
            Ok(UpdateUserResponse { user: Some(all.user(&request.user_id)?) })
        };
        set_user_roles: SetUserRolesRequest => SetUserRolesResponse = |all, request| {
            Ok(SetUserRolesResponse { user: Some(all.user(&request.user_id)?) })
        };
        create_setup_link: CreateSetupLinkRequest => CreateSetupLinkResponse = |all, _| {
            Ok(CreateSetupLinkResponse { setup_link: all.link() })
        };
        disable_user: DisableUserRequest => DisableUserResponse = |all, request| {
            Ok(DisableUserResponse { user: Some(all.user(&request.user_id)?) })
        };
        enable_user: EnableUserRequest => EnableUserResponse = |all, request| {
            Ok(EnableUserResponse { user: Some(all.user(&request.user_id)?) })
        };
        delete_user: DeleteUserRequest => DeleteUserResponse = |all, request| {
            Ok(DeleteUserResponse { user: Some(all.user(&request.user_id)?) })
        };
        list_user_sessions: ListUserSessionsRequest => ListUserSessionsResponse = |_, _| {
            let session = Session {
                id: "a".into(),
                method: SignInMethod::Link.into(),
                user_agent: "Browser <1>".into(),
                current: true,
                ..Default::default()
            };
            Ok(ListUserSessionsResponse { sessions: vec![session] })
        };
        revoke_user_sessions: RevokeUserSessionsRequest => RevokeUserSessionsResponse =
            |_, _| Ok(RevokeUserSessionsResponse { revoked: 1 });
    }
}

service! {
    RoleService {
        list_permissions: ListPermissionsRequest => ListPermissionsResponse = |all, _| {
            let permission = |code: &String| {
                let (module, action) = code.split_once('.').unwrap();
                Permission { code: code.clone(), module: module.into(), action: action.into() }
            };
            let permissions = all.roles[0].permission_codes.iter().map(permission);
            Ok(ListPermissionsResponse { permissions: permissions.collect() })
        };
        list_roles: ListRolesRequest => ListRolesResponse = |all, request| {
            let (roles, page) = all.page(&all.roles, request.page);
            Ok(ListRolesResponse { roles, page })
        };
        get_role: GetRoleRequest => GetRoleResponse = |all, request| {
            Ok(GetRoleResponse { role: Some(all.role(&request.role_code)?) })
        };
        create_role: CreateRoleRequest => CreateRoleResponse = |_, request| {
            Ok(CreateRoleResponse { role: Some(Role { code: request.code, ..Default::default() }) })
        };
        update_role: UpdateRoleRequest => UpdateRoleResponse = |all, request| {
            Ok(UpdateRoleResponse { role: Some(all.role(&request.role_code)?) })
        };
        delete_role: DeleteRoleRequest => DeleteRoleResponse = |_, _| Ok(DeleteRoleResponse {});
        update_role_permissions: UpdateRolePermissionsRequest => UpdateRolePermissionsResponse =
            |_, _| Ok(UpdateRolePermissionsResponse { roles: Vec::new(), users_affected: 1234 });
    }
}

service! {
    InvitationService {
        list_invitations: ListInvitationsRequest => ListInvitationsResponse = |all, request| {
            let (invitations, page) = all.page(&all.invitations, request.page);
            Ok(ListInvitationsResponse { invitations, page })
        };
        get_invitation: GetInvitationRequest => GetInvitationResponse = |all, request| {
            let invitation = Some(all.invitation(&request.invitation_id)?);
            Ok(GetInvitationResponse { invitation })
        };
        create_invitation: CreateInvitationRequest => CreateInvitationResponse = |all, request| {
            let invitation = Invitation {
                id: "inv-2".into(),
                email: request.email,
                login: request.login,
                ..Default::default()
            };
            Ok(CreateInvitationResponse {
                invitation: Some(invitation),
                accept_url: format!("http://localhost:8083/invitation/{LINK_CODE}"),
                email_sent: all.email_sent,
            })
        };
        revoke_invitation: RevokeInvitationRequest => RevokeInvitationResponse = |all, request| {
            let invitation = Some(all.invitation(&request.invitation_id)?);
            Ok(RevokeInvitationResponse { invitation })
        };
    }
}

service! {
    AuditService {
        list_audit_events: ListAuditEventsRequest => ListAuditEventsResponse = |all, request| {
            let (events, page) = all.page(&all.events, request.page);
            Ok(ListAuditEventsResponse { events, page })
        };
        get_audit_event: GetAuditEventRequest => GetAuditEventResponse = |all, request| {
            let found = all.events.iter().find(|event| event.id == request.id);
            Ok(GetAuditEventResponse { event: Some(found.cloned().ok_or_else(not_found)?) })
        };
    }
}
