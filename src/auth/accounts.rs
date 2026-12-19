//! The calls for the pages about accounts, roles, invitations and the audit log. `auth` applies every rule itself.

use super::{Auth, Reason, User, proto};

macro_rules! calls {
    ($($module:ident::$client:ident { $($call:ident: $request:ident => $answer:ident,)* })*) => {
        impl Auth {
            $($(
                pub(crate) async fn $call(
                    &self,
                    user: &User,
                    request: proto::$request,
                ) -> Result<proto::$answer, Reason> {
                    let send = async |channel, request| {
                        proto::$module::$client::new(channel).$call(request).await
                    };
                    self.client.call(user, request, send).await
                }
            )*)*
        }
    };
}

calls! {
    user_service_client::UserServiceClient {
        list_users: ListUsersRequest => ListUsersResponse,
        get_user: GetUserRequest => GetUserResponse,
        create_user: CreateUserRequest => CreateUserResponse,
        update_user: UpdateUserRequest => UpdateUserResponse,
        set_user_roles: SetUserRolesRequest => SetUserRolesResponse,
        create_setup_link: CreateSetupLinkRequest => CreateSetupLinkResponse,
        disable_user: DisableUserRequest => DisableUserResponse,
        enable_user: EnableUserRequest => EnableUserResponse,
        delete_user: DeleteUserRequest => DeleteUserResponse,
        list_user_sessions: ListUserSessionsRequest => ListUserSessionsResponse,
        revoke_user_sessions: RevokeUserSessionsRequest => RevokeUserSessionsResponse,
    }
    role_service_client::RoleServiceClient {
        list_permissions: ListPermissionsRequest => ListPermissionsResponse,
        list_roles: ListRolesRequest => ListRolesResponse,
        get_role: GetRoleRequest => GetRoleResponse,
        create_role: CreateRoleRequest => CreateRoleResponse,
        update_role: UpdateRoleRequest => UpdateRoleResponse,
        delete_role: DeleteRoleRequest => DeleteRoleResponse,
        update_role_permissions: UpdateRolePermissionsRequest => UpdateRolePermissionsResponse,
    }
    invitation_service_client::InvitationServiceClient {
        list_invitations: ListInvitationsRequest => ListInvitationsResponse,
        get_invitation: GetInvitationRequest => GetInvitationResponse,
        create_invitation: CreateInvitationRequest => CreateInvitationResponse,
        revoke_invitation: RevokeInvitationRequest => RevokeInvitationResponse,
    }
    audit_service_client::AuditServiceClient {
        list_audit_events: ListAuditEventsRequest => ListAuditEventsResponse,
        get_audit_event: GetAuditEventRequest => GetAuditEventResponse,
    }
}
