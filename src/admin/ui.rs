//! The shared controls of every page ("Shared controls" in `platform/docs/DESIGN.md`), drawn here and in `app.css` only.

use leptos::prelude::*;

use crate::{
    content::Localized,
    i18n::{t, tr},
    icons::{Icon, icon},
    islands::{DateField, both},
    validate::today,
};

/// The top of a page.
#[derive(Default)]
pub struct Header {
    /// The pages above this one, from the index down, each with its address.
    pub above: Vec<(String, Localized)>,
    pub title: Localized,
    pub badge: Option<AnyView>,
    pub lead: Option<AnyView>,
    pub actions: Option<AnyView>,
    /// Title and actions stay in sight while the page scrolls.
    pub sticky: bool,
}

pub fn header(of: Header) -> AnyView {
    let class = if of.sticky {
        "page-head bar"
    } else {
        "page-head"
    };
    let above = of
        .above
        .into_iter()
        .map(|(href, name)| view! { <li><a href=href>{both(name)}</a></li> });
    let above = above.collect_view();
    let crumbs = (!above.is_empty()).then(|| {
        view! {
            <nav class="crumbs" aria-labelledby="crumbs-name">
                <span class="sr-only" id="crumbs-name">{tr("crumbs.name")}</span>
                <ol>
                    {above}
                    <li><span aria-current="page">{both(of.title.clone())}</span></li>
                </ol>
            </nav>
        }
    });
    view! {
        {crumbs}
        <div class=class>
            <div class="page-title">
                <h1>{both(of.title)}</h1>
                {of.badge}
            </div>
            {of.actions.map(|actions| view! { <div class="actions">{actions}</div> })}
        </div>
        {of.lead.map(|lead| view! { <div class="lead">{lead}</div> })}
    }
    .into_any()
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// One in a view.
    Primary,
    Secondary,
    /// Takes something away; filled only where the question is asked.
    Danger,
    DangerFilled,
}

impl Kind {
    fn class(self) -> &'static str {
        match self {
            Self::Primary => "btn btn-primary",
            Self::Secondary => "btn",
            Self::Danger => "btn btn-danger",
            Self::DangerFilled => "btn btn-danger btn-filled",
        }
    }
}

/// Sends the form it is in.
pub fn button(kind: Kind, shape: Option<Icon>, label: Localized) -> AnyView {
    let shape = shape.map(|shape| icon(shape, 16, ""));
    view! { <button class=kind.class()>{shape} {both(label)}</button> }.into_any()
}

pub fn link_button(
    kind: Kind,
    href: impl Into<String>,
    shape: Option<Icon>,
    label: Localized,
) -> AnyView {
    let (href, shape) = (href.into(), shape.map(|shape| icon(shape, 16, "")));
    // Every address of this service starts with a slash. What another app gets: decision 580.
    let app = (!href.starts_with('/')).then_some("");
    view! { <a class=kind.class() href=href data-app=app>{shape} {both(label)}</a> }.into_any()
}

/// A draft can have any text as an address, so only an `https` one becomes a link.
pub fn address(url: &str, text: AnyView) -> AnyView {
    if url.starts_with("https://") {
        view! { <a href=url.to_owned()>{text}</a> }.into_any()
    } else {
        text
    }
}

/// Leads to a page that asks first; with scripts that question opens here.
pub fn asking_link(kind: Kind, href: String, label: Localized) -> AnyView {
    view! { <a class=kind.class() href=href data-confirm="">{both(label)}</a> }.into_any()
}

/// One line of a menu.
pub struct Item {
    pub href: String,
    pub shape: Icon,
    pub label: Localized,
    /// As `asking_link`.
    pub asks: bool,
    pub danger: bool,
}

/// The other actions of a row or a page, behind `⋯`. It opens without scripts too; those add the keys of a menu. "Bacakan" leaves it
/// out, or it would say its name in every row.
pub fn more_menu(name: Localized, items: Vec<Item>) -> Option<AnyView> {
    if items.is_empty() {
        return None;
    }
    let item = |item: Item| {
        view! {
            <a
                class="menu-item"
                href=item.href
                data-tone=item.danger.then_some("crit")
                data-confirm=item.asks.then_some("")
            >
                {icon(item.shape, 16, "")}
                {both(item.label)}
            </a>
        }
    };
    Some(
        view! {
            <details class="more-menu" data-menu="more" data-silent="">
                <summary class="icon-btn">
                    {icon(Icon::More, 18, "")}
                    <span class="tip">{both(name)}</span>
                </summary>
                <div class="menu" data-items="">{items.into_iter().map(item).collect_view()}</div>
            </details>
        }
        .into_any(),
    )
}

/// The head of a card or a section: the title, a line about it, and its actions at the end.
pub fn section_head(
    title: Localized,
    lead: Option<Localized>,
    actions: Option<AnyView>,
) -> AnyView {
    view! {
        <div class="section-head">
            <div>
                <h2>{both(title)}</h2>
                {lead.map(|lead| view! { <p class="muted">{both(lead)}</p> })}
            </div>
            {actions.map(|actions| view! { <div class="actions">{actions}</div> })}
        </div>
    }
    .into_any()
}

/// In the place of a list without rows: what will be here, and the action that makes the first one.
pub fn empty(sentence: Localized, action: Option<AnyView>) -> AnyView {
    view! { <div class="card empty"><p>{both(sentence)}</p> {action}</div> }.into_any()
}

/// Status as icon, word and colour (NFR-22). `tone` is `ok`, `warn`, `crit`, `info` or `neutral`.
pub fn chip(tone: &'static str, shape: Icon, text: Localized) -> AnyView {
    view! { <span class="chip" data-tone=tone>{icon(shape, 14, "")} <span>{both(text)}</span></span> }.into_any()
}

pub fn shown_chip(visible: bool) -> AnyView {
    match visible {
        true => chip("ok", Icon::Eye, t("visible.yes")),
        false => chip("neutral", Icon::EyeOff, t("visible.no")),
    }
}

/// A message above the content. `role="alert"` is read out at once, also right after the page has loaded.
pub fn notice(tone: &'static str, title: Localized, body: impl IntoView) -> AnyView {
    let shape = match tone {
        "ok" => Icon::Ok,
        "info" => Icon::Info,
        _ => Icon::Alert,
    };
    let role = if tone == "crit" { "alert" } else { "status" };
    view! {
        <div class="notice" data-tone=tone role=role>
            {icon(shape, 18, "")}
            <div>
                <p class="notice-title">{both(title)}</p>
                {body.into_any()}
            </div>
        </div>
    }
    .into_any()
}

/// What was just done. Without scripts it is the first line of the page.
pub fn toast(text: Localized) -> AnyView {
    view! {
        <div class="notice toast" data-tone="ok" role="status">
            {icon(Icon::Ok, 18, "")}
            <p class="notice-title">{both(text)}</p>
            <button type="button" class="icon-btn" data-close="toast">
                {icon(Icon::Close, 16, "")}
                <span class="sr-only">{tr("toast.close")}</span>
            </button>
        </div>
    }
    .into_any()
}

/// The fields that nobody fills in.
pub fn hidden<N: Into<String>>(fields: impl IntoIterator<Item = (N, String)>) -> AnyView {
    let fields = fields.into_iter().map(|(name, value)| {
        let name: String = name.into();
        view! { <input type="hidden" name=name value=value /> }
    });
    fields.collect_view().into_any()
}

/// A field with its label above, and its help and its errors below. `control` refers to them by `described_by`.
pub fn field(
    id: String,
    label: Localized,
    help: Option<Localized>,
    errors: &[Localized],
    control: AnyView,
) -> AnyView {
    let help = help.map(|help| {
        view! { <p class="hint" id=format!("{id}-hint")>{both(help)}</p> }
    });
    let advice = advice(&id, errors);
    view! {
        <div class="field">
            <label id=format!("{id}-label") for=id>{both(label)}</label>
            {control}
            {help}
            {advice}
        </div>
    }
    .into_any()
}

/// A date, for `field`. `until_today`: the last one to choose is today in Jakarta.
pub fn date_control(
    id: String,
    name: String,
    value: String,
    until_today: bool,
    errors: &[Localized],
) -> AnyView {
    view! {
        <DateField
            described_by=described_by(&id, false, errors)
            id=id
            name=name
            value=value
            today=today().to_string()
            until_today=until_today
            wrong=!errors.is_empty()
            choose=t("date.choose")
            previous=t("date.previous")
            next=t("date.next")
        />
    }
    .into_any()
}

/// The errors under a field or a list.
pub fn advice(id: &str, errors: &[Localized]) -> Option<AnyView> {
    let line = |error: &Localized| {
        view! { <p>{icon(Icon::Alert, 14, "")} <span>{both(error.clone())}</span></p> }
    };
    let lines = errors.iter().map(line).collect_view();
    (!errors.is_empty())
        .then(|| view! { <div class="advice" id=format!("{id}-advice")>{lines}</div> }.into_any())
}

pub fn described_by(id: &str, help: bool, errors: &[Localized]) -> Option<String> {
    let help = help.then(|| format!("{id}-hint"));
    let errors = (!errors.is_empty()).then(|| format!("{id}-advice"));
    let ids: Vec<_> = help.into_iter().chain(errors).collect();
    (!ids.is_empty()).then(|| ids.join(" "))
}

/// The text of a `<textarea>`, which Leptos does not escape, unlike every other text. The parser drops one line break after
/// the tag; the one here is for it.
pub fn in_textarea(text: &str) -> String {
    let text = text.replace('&', "&amp;").replace('<', "&lt;");
    format!("\n{text}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::same;

    #[test]
    fn the_last_crumb_is_the_page() {
        let html = header(Header {
            above: vec![("/admin/content".into(), same("Content"))],
            title: same("Hero"),
            ..Default::default()
        })
        .to_html();
        let (links, page) = html.split_once(r#"aria-current="page""#).unwrap();
        assert!(links.contains(r#"href="/admin/content""#) && page.contains("Hero"));
        let index = header(Header {
            title: same("Content"),
            ..Default::default()
        });
        assert!(!index.to_html().contains("<nav"));
    }

    #[test]
    fn a_field_names_its_help_and_its_errors() {
        let errors = [same("Wrong")];
        let ids = |help, errors: &[_]| described_by("a", help, errors);
        assert_eq!(ids(true, &errors).unwrap(), "a-hint a-advice");
        assert_eq!(ids(false, &errors).unwrap(), "a-advice");
        assert_eq!(ids(false, &[]), None);
        let help = Some(same("Help"));
        let html = field("a".into(), same("A"), help, &errors, ().into_any()).to_html();
        for id in ["a-hint", "a-advice"] {
            assert!(html.contains(&format!(r#"id="{id}""#)), "{html}");
        }
    }
}
