//! The pages about accounts, roles, invitations and the audit log: which right each needs, what they ask `auth`, and
//! what they do with a refusal. The rules of `auth` itself are tested there, and together in `e2e/`.

mod common;

use axum::{
    Router,
    http::{HeaderMap, header},
};
use cms::auth::proto::{InvitationStatus, UserStatus};
use common::{
    Log,
    accounts::{LINK_CODE, codes},
    auth::{FakeAuth, ISSUER, claims, cookie, permissions, session, signed},
    http::{Answer, check_page, fields, get, post},
};
use sqlx::PgPool;

const MATRIX: &str = "/admin/roles/matrix";
const APPLY: &str = "/admin/roles/matrix/apply";

/// These pages never ask the database.
async fn site() -> (FakeAuth, Router, HeaderMap) {
    let pool = PgPool::connect_lazy("postgres://cms@127.0.0.1:1/cms").unwrap();
    let auth = FakeAuth::start().await;
    let app = cms::router(pool, auth.config(&[]));
    (auth, app, session("tester-a", "owner"))
}

fn holding(permissions: &[&str]) -> HeaderMap {
    cookie(&signed("test", &claims("ana", permissions)))
}

fn shown(page: &Answer, id: &str, en: &str) {
    assert!(page.has(id), "{id} is not in {}", page.body);
    assert!(page.has(en), "{en} is not in {}", page.body);
}

/// Every page and every action, with the rights that it needs.
const NEEDS: &[(&str, &str, &[&str])] = &[
    ("GET", "/admin/users", &["users.view"]),
    (
        "GET",
        "/admin/users/new",
        &["users.create", "users.assign_roles"],
    ),
    (
        "POST",
        "/admin/users/new",
        &["users.create", "users.assign_roles"],
    ),
    ("GET", "/admin/users/tester-b", &["users.view"]),
    ("GET", "/admin/users/tester-b/edit", &["users.view"]),
    ("POST", "/admin/users/tester-b/edit", &["users.update"]),
    (
        "POST",
        "/admin/users/tester-b/roles",
        &["users.assign_roles"],
    ),
    (
        "GET",
        "/admin/users/tester-b/setup-link",
        &["users.view", "users.update"],
    ),
    (
        "POST",
        "/admin/users/tester-b/setup-link",
        &["users.update"],
    ),
    (
        "GET",
        "/admin/users/tester-b/end-sessions",
        &["users.view", "users.update"],
    ),
    (
        "POST",
        "/admin/users/tester-b/end-sessions",
        &["users.update"],
    ),
    (
        "GET",
        "/admin/users/tester-b/disable",
        &["users.view", "users.update"],
    ),
    ("POST", "/admin/users/tester-b/disable", &["users.update"]),
    (
        "GET",
        "/admin/users/tester-b/enable",
        &["users.view", "users.update"],
    ),
    ("POST", "/admin/users/tester-b/enable", &["users.update"]),
    (
        "GET",
        "/admin/users/tester-b/delete",
        &["users.view", "users.delete"],
    ),
    ("POST", "/admin/users/tester-b/delete", &["users.delete"]),
    ("GET", "/admin/roles", &["roles.view"]),
    ("GET", "/admin/roles/new", &["roles.view", "roles.create"]),
    ("POST", "/admin/roles/new", &["roles.create"]),
    ("GET", "/admin/roles/editor", &["roles.view"]),
    (
        "GET",
        "/admin/roles/editor/edit",
        &["roles.view", "roles.update"],
    ),
    ("POST", "/admin/roles/editor/edit", &["roles.update"]),
    (
        "GET",
        "/admin/roles/editor/delete",
        &["roles.view", "roles.delete"],
    ),
    ("POST", "/admin/roles/editor/delete", &["roles.delete"]),
    ("GET", MATRIX, &["roles.view"]),
    ("POST", MATRIX, &["roles.update"]),
    ("POST", APPLY, &["roles.update"]),
    ("GET", "/admin/invitations", &["invitations.view"]),
    ("GET", "/admin/invitations/new", &["invitations.invite"]),
    ("POST", "/admin/invitations/new", &["invitations.invite"]),
    ("GET", "/admin/invitations/inv-1", &["invitations.view"]),
    (
        "GET",
        "/admin/invitations/inv-1/revoke",
        &["invitations.view", "invitations.revoke"],
    ),
    (
        "POST",
        "/admin/invitations/inv-1/revoke",
        &["invitations.revoke"],
    ),
    ("GET", "/admin/audit", &["audit.view"]),
    ("GET", "/admin/audit/7", &["audit.view"]),
];

#[tokio::test]
async fn every_page_and_every_action_has_its_own_right() {
    let (auth, app, owner) = site().await;
    let all = permissions("owner");
    let ask = async |method: &str, path: &str, who: &HeaderMap| match method {
        "GET" => get(&app, path, who).await,
        _ => {
            post(
                &app,
                path,
                who,
                &fields(&[
                    ("was", "editor"),
                    ("box", "editor a.b"),
                    ("add", "editor a.b"),
                ]),
            )
            .await
        }
    };
    for (method, path, needs) in NEEDS {
        for missing in *needs {
            let others: Vec<_> = all.iter().copied().filter(|p| p != missing).collect();
            let refused = ask(method, path, &holding(&others)).await;
            assert_eq!(refused.status, 403, "{method} {path} without {missing}");
            check_page(&refused, path);
            if *method == "GET" {
                assert!(refused.has(missing), "{path} names {missing}");
            }
            // It did not even ask.
            assert!(auth.state().accounts.calls.is_empty(), "{method} {path}");
        }
        let nobody = ask(method, path, &HeaderMap::new()).await;
        let status = if *method == "GET" { 303 } else { 401 };
        assert_eq!(nobody.status, status, "{method} {path}");
        assert!(auth.state().accounts.calls.is_empty(), "{method} {path}");

        let allowed = ask(method, path, &owner).await;
        assert!(
            [200, 303].contains(&allowed.status),
            "{method} {path}: {}",
            allowed.status
        );
        let writes = auth.state().accounts.writes();
        match *method {
            "GET" => {
                check_page(&allowed, path);
                assert!(writes.is_empty(), "{path} changed something: {writes:?}");
            }
            // The first step of the matrix only shows what would change.
            _ => assert_eq!(writes.len(), usize::from(*path != MATRIX), "{path}"),
        }
    }
    // Who holds only what the page needs can open it: nothing on it needs another right.
    for (_, path, needs) in NEEDS.iter().filter(|(method, ..)| *method == "GET") {
        let mut needs = needs.to_vec();
        if path.ends_with("/edit") && path.contains("users") {
            needs.push("users.update");
        }
        assert_eq!(
            get(&app, path, &holding(&needs)).await.status,
            200,
            "{path}"
        );
    }
}

#[tokio::test]
async fn unknown_things_are_not_found() {
    let (_auth, app, owner) = site().await;
    for path in [
        "/admin/users/nobody",
        "/admin/users/nobody/edit",
        "/admin/users/nobody/delete",
        "/admin/users/tester-b/promote",
        "/admin/roles/nothing",
        "/admin/roles/nothing/delete",
        "/admin/invitations/nothing",
        "/admin/audit/8",
        "/admin/audit/x",
    ] {
        assert_eq!(get(&app, path, &owner).await.status, 404, "{path}");
    }
    let action = post(&app, "/admin/users/tester-b/promote", &owner, &[]).await;
    assert_eq!(action.status, 404);
}

#[tokio::test]
async fn a_list_asks_for_what_its_address_says() {
    let (auth, app, owner) = site().await;
    let asked = async |path: &str, call: &str| -> Vec<String> {
        assert_eq!(get(&app, path, &owner).await.status, 200, "{path}");
        let calls = std::mem::take(&mut auth.state().accounts.calls);
        let of_call = calls.into_iter().filter(|(name, _)| *name == call);
        of_call.map(|(_, request)| request).collect()
    };
    let has = |request: &str, parts: &[&str]| {
        for part in parts {
            assert!(request.contains(part), "{part} is not in {request}");
        }
    };
    let path = "/admin/users?q=Ed&status=disabled&role=editor&sort=signed_in&dir=desc&size=50";
    let users = asked(path, "list_users").await;
    has(
        &users[0],
        &[
            r#"query: "Ed""#,
            "status: Disabled",
            r#"role_code: "editor""#,
        ],
    );
    has(
        &users[0],
        &[
            "sort: LastSignInAt",
            "descending: true",
            "page: 1",
            "page_size: 50",
        ],
    );
    let users = asked("/admin/users?status=x&sort=x&page=0", "list_users").await;
    has(
        &users[0],
        &[
            "status: Unspecified",
            "sort: Login",
            "descending: false",
            "page: 1",
        ],
    );

    let roles = asked("/admin/roles?q=ed&sort=accounts&dir=desc", "list_roles").await;
    has(
        &roles[0],
        &["sort: MemberCount", "descending: true", r#"query: "ed""#],
    );
    let path = "/admin/invitations?q=x&status=expired&sort=email";
    let invitations = asked(path, "list_invitations").await;
    has(
        &invitations[0],
        &["status: Expired", "sort: Email", "descending: false"],
    );
    let default = asked("/admin/invitations", "list_invitations").await;
    has(&default[0], &["sort: CreatedAt", "descending: true"]);

    let path =
        "/admin/audit?kind=role&actor=TESTER-A&from=2026-12-19&to=2026-12-19&sort=at&dir=asc";
    let events = asked(path, "list_audit_events").await;
    has(
        &events[0],
        &[
            "ascending: true",
            r#"action_prefix: "role.""#,
            r#"actor_login: "tester-a""#,
        ],
    );
    // The whole day in Jakarta.
    has(&events[0], &["seconds: 1797613200", "seconds: 1797699600"]);
    let events = asked("/admin/audit?kind=x&from=x", "list_audit_events").await;
    has(
        &events[0],
        &["ascending: false", r#"action_prefix: """#, "since: None"],
    );

    // A page after the last one means the last one.
    auth.state().accounts.total = Some(60);
    let users = asked("/admin/users?page=9", "list_users").await;
    assert_eq!(users.len(), 2);
    has(&users[1], &["page: 3"]);
    assert!(
        get(&app, "/admin/users?page=9", &owner)
            .await
            .has("3 dari 3")
    );

    // What nobody could choose on the page matches nothing.
    for reason in ["unknown_role", "invalid_query"] {
        auth.state().accounts.refuse = Some(("list_users", reason));
        let page = get(&app, "/admin/users?role=gone", &owner).await;
        assert_eq!(page.status, 200);
        assert!(page.has("No row matches this filter."));
    }
}

/// `form` is sent to `path`, and `call` is refused with each reason of `auth` in turn.
#[tokio::test]
async fn a_refusal_says_why_and_keeps_what_was_typed() {
    let (auth, app, owner) = site().await;
    let typed = [
        ("login", "Zed \"><b>"),
        ("name", "Zed & co"),
        ("email", "zed@"),
        ("role", "viewer"),
    ];
    let invited = [typed[0], typed[2], typed[3]];
    let role = [
        ("code", "Zed \"><b>"),
        ("name", "Zed & co"),
        ("permission", "users.view"),
    ];
    type Reason = (&'static str, u16, &'static str, &'static str);
    type Case<'a> = (
        &'static str,
        &'static str,
        &'a [(&'static str, &'static str)],
        &'static [Reason],
    );
    let cases: [Case; 7] = [
        (
            "/admin/users/new",
            "create_user",
            &typed,
            &[
                (
                    "login_taken",
                    409,
                    "sudah dipakai",
                    "This username is in use already.",
                ),
                (
                    "email_taken",
                    409,
                    "sudah dipakai akun lain",
                    "Another user has this email already.",
                ),
                ("invalid_login", 400, "Gunakan 1 sampai 64", "Use 1 to 64"),
                (
                    "invalid_email",
                    400,
                    "email yang lengkap",
                    "a complete email address",
                ),
                (
                    "invalid_display_name",
                    400,
                    "paling banyak 80",
                    "at most 80",
                ),
                (
                    "no_role",
                    400,
                    "paling sedikit satu peran",
                    "at least one role",
                ),
                (
                    "unknown_role",
                    400,
                    "tidak ada lagi",
                    "does not exist any more",
                ),
                (
                    "too_many_roles",
                    400,
                    "paling banyak punya 32 peran",
                    "at most 32 roles",
                ),
                (
                    "permission_not_held",
                    403,
                    "tidak Anda miliki sendiri",
                    "You do not hold",
                ),
            ],
        ),
        (
            "/admin/users/tester-b/edit",
            "update_user",
            &typed[1..3],
            &[
                (
                    "target_holds_more",
                    403,
                    "izin yang tidak Anda miliki",
                    "permissions that you do not",
                ),
                (
                    "not_active",
                    409,
                    "sudah tidak aktif",
                    "not active any more",
                ),
            ],
        ),
        (
            "/admin/users/tester-b/roles",
            "set_user_roles",
            &typed[3..],
            &[
                (
                    "last_owner",
                    409,
                    "pemilik aktif terakhir",
                    "the last active owner",
                ),
                (
                    "too_many_roles",
                    400,
                    "paling banyak punya 32 peran",
                    "at most 32 roles",
                ),
                (
                    "permission_not_held",
                    403,
                    "tidak Anda miliki sendiri",
                    "You do not hold",
                ),
            ],
        ),
        (
            "/admin/invitations/new",
            "create_invitation",
            &invited,
            &[(
                "email_taken",
                409,
                "sudah dipakai akun lain",
                "Another user has this email already.",
            )],
        ),
        (
            "/admin/roles/new",
            "create_role",
            &role,
            &[
                (
                    "code_taken",
                    409,
                    "Kode ini sudah dipakai",
                    "This code is in use already.",
                ),
                ("invalid_code", 400, "Gunakan 2 sampai 32", "Use 2 to 32"),
                (
                    "reserved_code",
                    400,
                    "dipakai di alamat halaman admin",
                    "used in an address of the admin",
                ),
                ("invalid_name", 400, "paling banyak 60", "at most 60"),
                ("unknown_permission", 400, "tidak dikenal", "is not known"),
            ],
        ),
        (
            "/admin/roles/editor/edit",
            "update_role",
            &role[1..2],
            &[
                (
                    "role_locked",
                    409,
                    "Peran ini terkunci",
                    "This role is locked",
                ),
                ("invalid_name", 400, "paling banyak 60", "at most 60"),
            ],
        ),
        (
            "/admin/users/tester-b/disable",
            "disable_user",
            &[],
            &[
                (
                    "self_forbidden",
                    409,
                    "akun Anda sendiri",
                    "your own account",
                ),
                (
                    "last_owner",
                    409,
                    "pemilik aktif terakhir",
                    "the last active owner",
                ),
            ],
        ),
    ];
    for (path, call, form, reasons) in cases {
        for (reason, status, id, en) in reasons {
            auth.state().accounts.refuse = Some((call, reason));
            let page = post(&app, path, &owner, &fields(form)).await;
            assert_eq!(page.status, *status, "{path} {reason}");
            check_page(&page, path);
            shown(&page, id, en);
            assert!(page.has(r#"role="alert""#), "{path} {reason}");
            for (name, value) in form {
                let value = value
                    .replace('&', "&amp;")
                    .replace('"', "&quot;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                let kept = match *name {
                    "role" | "permission" => format!(r#"name="{name}" value="{value}" checked"#),
                    _ => format!(r#"value="{value}""#),
                };
                assert!(page.has(&kept), "{path} {reason}: {kept}");
            }
        }
    }
    // The sentence stands at its field too, and the field refers to it.
    auth.state().accounts.refuse = Some(("create_user", "login_taken"));
    let page = post(&app, "/admin/users/new", &owner, &fields(&typed)).await;
    assert!(page.has(r##"href="#login""##) && page.has(r#"id="login-advice""#));
    assert!(page.has(r#"aria-invalid="true" aria-describedby="login-hint login-advice""#));
}

#[tokio::test]
async fn a_form_stays_when_auth_is_away_or_the_session_ended() {
    let (auth, app, owner) = site().await;
    let form = fields(&[
        ("email", "zed@example.com"),
        ("role", "viewer"),
        ("role", "editor"),
    ]);
    let path = "/admin/invitations/new";
    for (reason, status, text) in [
        ("unavailable", 503, "the change may not be saved"),
        ("session_ended", 401, "Your session ended"),
    ] {
        auth.state().accounts.refuse = Some(("create_invitation", reason));
        let page = post(&app, path, &owner, &form).await;
        assert_eq!(page.status, status);
        check_page(&page, path);
        assert!(page.has(text) && page.has(&format!(r#"action="{path}""#)));
        for value in ["zed@example.com", "viewer", "editor"] {
            let hidden = format!(r#"value="{value}""#);
            assert!(page.has(&hidden), "{hidden}");
        }
    }
    auth.state().accounts.refuse = Some(("create_invitation", "permission_denied"));
    assert_eq!(post(&app, path, &owner, &form).await.status, 403);

    // A page that only shows something.
    for path in [
        "/admin/users?q=x",
        "/admin/users/tester-b",
        "/admin/users/tester-b/delete",
    ] {
        let call = if path.contains('?') {
            "list_users"
        } else {
            "get_user"
        };
        auth.state().accounts.refuse = Some((call, "unavailable"));
        let page = get(&app, path, &owner).await;
        assert_eq!(page.status, 503);
        check_page(&page, path);
        shown(&page, "Coba lagi", "Try again");
        assert!(page.has(&format!(r#"href="{path}""#)), "{path}");
        auth.state().accounts.refuse = Some((call, "session_ended"));
        let page = get(&app, path, &owner).await;
        assert_eq!(page.status, 401);
        check_page(&page, path);
        assert!(page.has("/v1/session/resume?return_to="));
    }
}

/// `auth` waits for the mail server in these three calls, and in no other.
#[tokio::test]
async fn only_a_call_that_sends_mail_may_take_long() {
    let (auth, app, owner) = site().await;
    auth.state().accounts.slow = &[
        "create_user",
        "create_setup_link",
        "create_invitation",
        "list_users",
    ];
    let user = fields(&[
        ("login", "zed"),
        ("email", "zed@example.com"),
        ("role", "viewer"),
    ]);
    let (user, invitation, link, list) = tokio::join!(
        post(&app, "/admin/users/new", &owner, &user),
        post(&app, "/admin/invitations/new", &owner, &user),
        post(&app, "/admin/users/tester-b/setup-link", &owner, &[]),
        get(&app, "/admin/users", &owner),
    );
    for page in [user, invitation, link] {
        assert_eq!(page.status, 200);
        assert!(page.has(LINK_CODE));
    }
    assert_eq!(list.status, 503);
    shown(&list, "Coba lagi", "Try again");
}

#[tokio::test]
async fn a_link_is_in_one_answer_and_nowhere_else() {
    let (auth, app, owner) = site().await;
    let log = {
        let (log, _guard) = Log::start();
        let user = fields(&[
            ("login", "zed"),
            ("email", "zed@example.com"),
            ("role", "viewer"),
        ]);
        for (path, form) in [
            ("/admin/users/new", user.as_slice()),
            ("/admin/invitations/new", user.as_slice()),
            ("/admin/users/tester-b/setup-link", &[]),
        ] {
            for email_sent in [true, false] {
                auth.state().accounts.email_sent = email_sent;
                let page = post(&app, path, &owner, form).await;
                assert_eq!(page.status, 200);
                check_page(&page, path);
                assert_eq!(page.body.matches(LINK_CODE).count(), 1, "{path}");
                assert!(
                    page.has(r#"readonly value="http://localhost:8083/"#),
                    "{path}"
                );
                assert!(!format!("{:?}", page.headers).contains(LINK_CODE), "{path}");
                assert_eq!(
                    page.has("An email with this link went to"),
                    email_sent,
                    "{path}"
                );
                assert_eq!(page.has("No email was sent."), !email_sent, "{path}");
            }
        }
        for path in [
            "/admin/users/tester-b",
            "/admin/invitations/inv-1",
            "/admin/users",
        ] {
            assert!(!get(&app, path, &owner).await.has(LINK_CODE), "{path}");
        }
        log
    };
    // `take` fails when a line has the code.
    log.take();
}

#[tokio::test]
async fn an_action_asks_first_and_then_does_one_thing() {
    let (auth, app, owner) = site().await;
    for (path, call, title, to) in [
        (
            "/admin/users/tester-b/disable",
            "disable_user",
            "Disable user tester-b?",
            "/admin/users/tester-b?done=disable",
        ),
        (
            "/admin/users/tester-b/delete",
            "delete_user",
            "Delete user tester-b?",
            "/admin/users/tester-b?done=delete",
        ),
        (
            "/admin/users/tester-b/end-sessions",
            "revoke_user_sessions",
            "End all sessions of tester-b?",
            "/admin/users/tester-b?done=end-sessions",
        ),
        (
            "/admin/roles/editor/delete",
            "delete_role",
            "Delete role editor?",
            "/admin/roles?done=delete",
        ),
        (
            "/admin/invitations/inv-1/revoke",
            "revoke_invitation",
            "Revoke the invitation for new?",
            "/admin/invitations/inv-1?done=revoke",
        ),
    ] {
        if call == "delete_role" {
            auth.state().accounts.roles[1].member_count = 0;
        }
        let question = get(&app, path, &owner).await;
        assert!(
            question.has(title) && question.has(&format!(r#"action="{path}""#)),
            "{path}"
        );
        assert!(auth.state().accounts.writes().is_empty());
        let done = post(&app, path, &owner, &[]).await;
        assert_eq!((done.status, done.header(header::LOCATION)), (303, to));
        let writes = auth.state().accounts.writes();
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].0, call);
        // The page after it says so only while it is so.
        assert_eq!(get(&app, to, &owner).await.status, 200);
    }
    assert!(
        !get(&app, "/admin/users/tester-b?done=disable", &owner)
            .await
            .has("This user is disabled and")
    );
    auth.state().accounts.users[1].status = UserStatus::Disabled.into();
    let page = get(&app, "/admin/users/tester-b?done=disable", &owner).await;
    assert!(page.has("This user is disabled and") && page.has("/admin/users/tester-b/enable"));
}

/// What `auth` would refuse has no button, and its page says why.
#[tokio::test]
async fn what_would_be_refused_is_not_offered() {
    let (auth, app, owner) = site().await;
    let own = get(&app, "/admin/users/tester-a", &owner).await;
    assert!(
        own.has("/tester-a/edit") && !own.has("/tester-a/disable") && !own.has("/tester-a/delete")
    );
    // Their address and credentials are changed at `auth`; the form only sends the address that is stored.
    let account = "You change your own email and way of signing in on your account page.";
    let link = format!(
        r#"{ISSUER}/account?return_to=http%3A%2F%2Flocalhost%3A8082%2Fadmin%2Fusers%2Ftester-a""#
    );
    assert!(own.has(&link));
    assert!(own.has(account) && !own.has("/tester-a/setup-link"));
    let edit = get(&app, "/admin/users/tester-a/edit", &owner).await;
    check_page(&own, "/admin/users/tester-a");
    check_page(&edit, "/admin/users/tester-a/edit");
    assert!(edit.has(account) && !edit.has(r#"id="email""#) && edit.has(r#"id="name""#));
    assert_eq!(edit.hidden("email"), "tester-a@example.com");
    auth.state().accounts.refuse = Some(("update_user", "self_forbidden"));
    let form = fields(&[("name", "Nama Baru"), ("email", "other@example.com")]);
    let page = post(&app, "/admin/users/tester-a/edit", &owner, &form).await;
    assert_eq!(page.status, 409);
    assert!(page.has(r#"value="Nama Baru""#) && page.hidden("email") == "tester-a@example.com");
    auth.state().accounts.refuse = None;
    assert!(
        !get(&app, "/admin/users/tester-b/edit", &owner)
            .await
            .has(account)
    );
    let held: Vec<_> = permissions("owner")
        .iter()
        .copied()
        .filter(|p| *p != "sim.control")
        .collect();
    let limited = holding(&held);
    let other = get(&app, "/admin/users/tester-a", &limited).await;
    assert!(!other.has("/tester-a/edit") && !other.has("/tester-a/setup-link"));
    assert!(other.has("This user holds permissions that you do not"));
    {
        let accounts = &mut auth.state().accounts;
        accounts.invitations[0].status = InvitationStatus::Accepted.into();
        accounts.roles[2].member_count = 0;
    }
    let refused = |page: &Answer, en: &str| {
        assert_eq!(page.status, 200);
        assert!(
            page.has(en) && !page.has(r#"<form class="confirm""#),
            "{en}"
        );
    };
    refused(
        &get(&app, "/admin/users/tester-a/delete", &owner).await,
        "You cannot do this to your own account.",
    );
    refused(
        &get(&app, "/admin/users/tester-a/setup-link", &limited).await,
        "This user holds permissions",
    );
    refused(
        &get(&app, "/admin/roles/owner/delete", &owner).await,
        "This role is locked",
    );
    refused(
        &get(&app, "/admin/roles/editor/delete", &owner).await,
        "This role is still in use.",
    );
    refused(
        &get(&app, "/admin/roles/operator/delete", &limited).await,
        "You do not hold one of these",
    );
    refused(
        &get(&app, "/admin/invitations/inv-1/revoke", &owner).await,
        "It is not active any more",
    );
    let locked = get(&app, "/admin/roles/owner/edit", &owner).await;
    assert!(locked.has("This role is locked") && !locked.has(r#"class="panel form"#));

    // What `auth` refuses all the same keeps the page.
    auth.state().accounts.refuse = Some(("delete_role", "permission_not_held"));
    let page = post(&app, "/admin/roles/operator/delete", &owner, &[]).await;
    assert_eq!(page.status, 403);
    assert!(page.has("Delete role operator?") && page.has("You do not hold one of these"));
}

/// The tag of one box of the matrix.
fn tick<'a>(page: &'a Answer, value: &str) -> &'a str {
    let at = page.body.find(&format!(r#"value="{value}""#)).expect(value);
    let start = page.body[..at].rfind('<').unwrap();
    let end = page.body[at..].find('>').unwrap();
    &page.body[start..at + end]
}

#[tokio::test]
async fn the_matrix_is_drawn_from_what_auth_lists() {
    let (auth, app, owner) = site().await;
    {
        let accounts = &mut auth.state().accounts;
        accounts.roles[0]
            .permission_codes
            .push("trains.teleport".into());
        accounts.roles[3].code = "guest_9".into();
    }
    let mut held = permissions("owner").to_vec();
    held.push("trains.teleport");
    let page = get(&app, MATRIX, &holding(&held)).await;
    assert_eq!(page.body.matches(r#"type="checkbox""#).count(), 23 * 4);
    assert_eq!(page.body.matches(r#"scope="rowgroup""#).count(), 10);
    assert_eq!(page.body.matches(r#"scope="col""#).count(), 5);
    // Codes without a word show as they are.
    assert!(page.has(">trains<") && page.has(">teleport<") && page.has(">guest_9<"));
    let name =
        r#"<span class="sr-only">editor: <span data-lang="id" lang="id">Rilis, Terbitkan</span>"#;
    assert!(
        page.has(name) || page.body.replace("<!>", "").contains(name),
        "{}",
        page.body
    );

    let locked = tick(&page, "owner releases.publish");
    assert!(locked.contains("checked") && locked.contains("disabled"));
    assert!(locked.contains(r#"aria-describedby="locked-note""#) && page.has("Terkunci"));
    assert!(!tick(&page, "editor releases.publish").contains("checked"));
    assert!(!tick(&page, "editor releases.publish").contains("disabled"));
    assert!(tick(&page, "editor releases.view").contains("checked"));

    // Without `releases.view` and `releases.publish`: neither given nor taken away.
    let held: Vec<_> = held
        .into_iter()
        .filter(|p| !p.starts_with("releases."))
        .collect();
    let page = get(&app, MATRIX, &holding(&held)).await;
    for value in ["editor releases.publish", "editor releases.view"] {
        assert!(
            tick(&page, value).contains(r#"disabled aria-describedby="not-held""#),
            "{value}"
        );
    }
    assert!(page.has(r#"id="not-held""#));
    let was = r#"name="was" value="editor content.view content.update station_facts.view station_facts.update revisions.view""#;
    assert!(page.has(was), "{was}");
    assert!(!page.has(r#"name="was" value="owner"#));

    // Who may only look gets no button and nothing to change.
    let page = get(&app, MATRIX, &holding(&["roles.view"])).await;
    assert_eq!(page.body.matches(" disabled").count(), 23 * 4);
    assert!(page.has("Your account may only view this matrix.") && !page.has("Review changes"));
    assert!(get(&app, MATRIX, &owner).await.has("Review changes"));
}

#[tokio::test]
async fn the_matrix_is_saved_in_one_call_after_a_look() {
    let (auth, app, owner) = site().await;
    // The editor gets one permission and loses one; the viewer stays.
    let form = fields(&[
        ("was", "editor content.view revisions.view"),
        ("was", "viewer content.view"),
        ("box", "editor content.view"),
        ("box", "editor releases.publish"),
        ("box", "viewer content.view"),
    ]);
    let review = post(&app, MATRIX, &owner, &form).await;
    assert_eq!(review.status, 200);
    check_page(&review, MATRIX);
    assert!(review.has("Releases, Publish") && review.has("Revisions, View"));
    assert!(review.has(r#"name="add" value="editor releases.publish""#));
    assert!(review.has(r#"name="remove" value="editor revisions.view""#));
    assert!(!review.has(r#"value="viewer "#) && !review.has("You will lose"));
    assert!(auth.state().accounts.writes().is_empty());

    let confirm = fields(&[
        ("add", "editor releases.publish"),
        ("remove", "editor revisions.view"),
        ("remove", "viewer content.view"),
    ]);
    let saved = post(&app, APPLY, &owner, &confirm).await;
    assert_eq!(saved.status, 303);
    assert_eq!(
        saved.header(header::LOCATION),
        "/admin/roles/matrix?saved=1234"
    );
    let writes = auth.state().accounts.writes();
    let [(call, request)] = writes.as_slice() else {
        panic!("{writes:?}");
    };
    assert_eq!(*call, "update_role_permissions");
    for part in [
        r#"role_code: "editor", add_permission_codes: ["releases.publish"], remove_permission_codes: ["revisions.view"]"#,
        r#"role_code: "viewer", add_permission_codes: [], remove_permission_codes: ["content.view"]"#,
    ] {
        assert!(request.contains(part), "{request}");
    }
    let page = get(&app, "/admin/roles/matrix?saved=1234", &owner).await;
    shown(&page, "Akun yang terkena: 1.234", "Users affected: 1,234");

    // Nothing to do, also when somebody else did it in between.
    let same = fields(&[
        ("was", "editor content.view"),
        ("box", "editor content.view"),
    ]);
    let done = fields(&[("was", "editor"), ("box", "editor content.view")]);
    for form in [same, done] {
        let page = post(&app, MATRIX, &owner, &form).await;
        assert_eq!(page.status, 200);
        shown(&page, "Tidak ada perubahan.", "There are no changes.");
    }
    for path in [MATRIX, APPLY] {
        assert_eq!(post(&app, path, &owner, &[]).await.status, 400, "{path}");
    }
    assert!(auth.state().accounts.writes().is_empty());

    // Refused: the same question again, with the reason.
    for (reason, status, en) in [
        (
            "permission_not_held",
            403,
            "You do not hold one of these permissions",
        ),
        ("role_locked", 409, "This role is locked"),
    ] {
        auth.state().accounts.refuse = Some(("update_role_permissions", reason));
        let page = post(&app, APPLY, &owner, &confirm).await;
        assert_eq!(page.status, status);
        assert!(page.has(en) && page.has(r#"name="add" value="editor releases.publish""#));
    }
    auth.state().accounts.refuse = Some(("update_role_permissions", "unavailable"));
    let page = post(&app, APPLY, &owner, &confirm).await;
    assert_eq!(page.status, 503);
    assert!(page.has(r#"name="remove" value="viewer content.view""#));
}

#[tokio::test]
async fn the_matrix_warns_before_somebody_loses_rights_of_their_own() {
    let (auth, app, _) = site().await;
    {
        let accounts = &mut auth.state().accounts;
        let mut own = accounts.users[1].clone();
        own.id = "ana".into();
        own.role_codes = codes(&["editor", "viewer"]);
        accounts.users.push(own);
    }
    let who = holding(permissions("owner"));
    let form = fields(&[("was", "editor content.view content.update")]);
    let review = post(&app, MATRIX, &who, &form).await;
    shown(
        &review,
        "Anda sendiri akan kehilangan izin",
        "You will lose permissions of your own",
    );
    // `content.view` also comes from the role viewer.
    assert!(
        review.has("<b><span data-lang=\"id\" lang=\"id\">Konten, Ubah</span>"),
        "{}",
        review.body
    );
}

#[tokio::test]
async fn the_audit_log_has_words_and_shows_the_rest_as_it_is() {
    let (auth, app, owner) = site().await;
    let page = get(&app, "/admin/audit/7", &owner).await;
    shown(&page, "Izin peran diubah", "Permissions of a role changed");
    shown(&page, "Rilis, Terbitkan", "Releases, Publish");
    assert!(page.has("role.permissions_changed") && page.has("req-7"));
    assert!(page.has(r#"href="/admin/roles/editor""#));
    assert!(
        !get(&app, "/admin/audit/7", &holding(&["audit.view"]))
            .await
            .has("/admin/roles")
    );
    {
        let event = &mut auth.state().accounts.events[0];
        event.action = "train.launched".into();
        event.actor_login = String::new();
        event.target_type = "train".into();
        event.target_label = String::new();
        event.target_id = "<t1>".into();
    }
    let page = get(&app, "/admin/audit", &owner).await;
    assert!(page.has("train.launched") && page.has("&lt;t1&gt;") && !page.has("<t1>"));
    shown(&page, "baris perintah", "command line");
}
