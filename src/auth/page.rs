//! The sign-in page. It lives here because check-secrets allows the type of its second field only in this folder.

use std::collections::HashMap;

use axum::{extract::Query, http::StatusCode, response::Response};
use leptos::prelude::*;

use crate::{
    admin::{Page, notice, page},
    i18n::{t, tr},
};

pub async fn sign_in_page(Query(query): Query<HashMap<String, String>>) -> Response {
    let problem = match query.get("problem").map(String::as_str) {
        Some("credentials") => Some(t("sign_in.credentials")),
        Some("limit") => Some(t("sign_in.limit")),
        _ => None,
    };
    let of = Page {
        status: StatusCode::OK,
        title: t("sign_in.title"),
        section: "",
        user: None,
    };
    page(of, move || {
        view! {
            <div class="narrow">
                <h1>{tr("sign_in.title")}</h1>
                <p class="muted">{tr("sign_in.intro")}</p>
                {problem.map(|problem| notice("crit", problem, ()))}
                <form class="panel sign-in" method="post" action="/sign-in">
                    <label for="login">{tr("sign_in.login")}</label>
                    <input
                        class="input"
                        id="login"
                        name="login"
                        autocomplete="username"
                        autocapitalize="off"
                        spellcheck="false"
                        autofocus
                        required
                    />
                    <label for="passphrase">{tr("sign_in.passphrase")}</label>
                    <input
                        class="input"
                        id="passphrase"
                        name="passphrase"
                        type="password"
                        autocomplete="current-password"
                        required
                    />
                    <button class="btn btn-primary">{tr("sign_in.submit")}</button>
                </form>
                <p class="muted">{tr("sign_in.accounts")}</p>
            </div>
        }
    })
    .await
}
