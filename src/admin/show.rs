//! The page of one document: what its draft says, its state, and who saved it last.

use axum::{extract::State, http::StatusCode, response::Response};
use leptos::prelude::*;

use super::{
    Page,
    changes::{name_on_page, problem_links},
    documents::{Document, Site, index_crumb, path_of, saved_by, section_of},
    failed, page,
    page::no_access,
    revisions,
    table::{Column, column, grouped, table},
    ui::{Header, Kind, empty, header, link_button, section_head, shown_chip},
};
use crate::{
    App, answer,
    auth::{SignedIn, view_permission},
    content::{
        Body, DOCUMENTS, Fact, FactSource, Footer, FooterGroup, Link, Localized, StationFacts,
        TEXTS, Texts,
    },
    i18n::{day, t, tr},
    icons::Icon,
    islands::both,
    store::{self, Revision, RevisionFilter, RevisionSort, Slice},
    validate::date,
};

/// How many saves the page of a document lists.
const RECENT: i32 = 5;

pub async fn show(
    State(app): State<App>,
    SignedIn(user): SignedIn,
    Document(document): Document,
) -> Response {
    if !user.can_view(document) {
        return no_access(&user, &view_permission(document)).await;
    }
    let mut site = match Site::load(&app).await {
        Ok(site) => site,
        Err(failure) => return failure,
    };
    let filter = RevisionFilter {
        documents: vec![document],
        author: String::new(),
        from: None,
        before: None,
    };
    let newest = Slice {
        sort: RevisionSort::Saved,
        descending: true,
        limit: RECENT,
        offset: 0,
    };
    let Some(saves) = answer(store::list_revisions(&app.pool, &filter, newest)).await else {
        return failed("unavailable").await;
    };
    let place = DOCUMENTS.iter().position(|known| *known == document);
    let (_, body) = site.drafts.swap_remove(place.expect("a known document"));
    let of = Page {
        status: StatusCode::OK,
        title: t(&format!("document.{document}")),
        section: section_of(document),
        user: Some(&user),
    };
    let may = May {
        edit: user.editor(document).is_some(),
        see_revisions: user.can("revisions.view"),
    };
    page(of, move || view(document, &site, &body, saves, &may)).await
}

struct May {
    edit: bool,
    see_revisions: bool,
}

fn view(
    document: &'static str,
    site: &Site,
    body: &Body,
    saves: Vec<Revision>,
    may: &May,
) -> AnyView {
    let path = path_of(document);
    let problems = site.problems_of(document);
    let problems = (!problems.is_empty()).then(|| {
        view! {
            <details class="card">
                <summary>{both(t("problems.title").with("n", problems.len()))}</summary>
                {problem_links(&problems, &format!("{path}/edit"))}
            </details>
        }
    });
    let content = match body {
        Body::Texts(texts) => texts_view(document, texts),
        Body::Links(links) if document == "app_links" => cards_view(links),
        Body::Links(links) => link_table("links", t("entry.links"), links),
        Body::Order(chapters) => story_view(chapters),
        Body::Footer(footer) => footer_view(footer),
        Body::Station(station) => station_view(station),
    };
    let edit = may.edit.then(|| {
        let href = format!("{path}/edit");
        link_button(Kind::Primary, href, Some(Icon::Edit), t("show.edit"))
    });
    let lead = view! {
        <p>{tr(&format!("where.{document}"))}</p>
        <p class="num">{saved_by(saves.first())}</p>
        {(!may.edit).then(|| view! { <p>{tr("editor.read_only")}</p> })}
    };
    let recent = may.see_revisions.then(|| recent_view(document, saves));
    let head = Header {
        above: vec![index_crumb(document)],
        title: t(&format!("document.{document}")),
        badge: Some(site.state_of(document)),
        lead: Some(lead.into_any()),
        actions: edit,
        ..Default::default()
    };
    view! {
        {header(head)}
        {problems}
        {content}
        {recent}
    }
    .into_any()
}

fn recent_view(document: &str, saves: Vec<Revision>) -> AnyView {
    let content = if saves.is_empty() {
        empty(t("show.no_revisions"), None)
    } else {
        table("recent", t("show.recent"), &revisions::columns(), &saves)
    };
    view! {
        <h2>{tr("show.recent")}</h2>
        {content}
        <p class="more">
            <a href=format!("{}?document={document}", revisions::PATH)>{tr("show.all_revisions")}</a>
        </p>
    }
    .into_any()
}

fn text_or_empty(text: &Localized) -> AnyView {
    let empty = t("diff.empty");
    let side = |text: &str, empty: String| {
        if text.is_empty() {
            empty
        } else {
            text.to_owned()
        }
    };
    both(Localized {
        id: side(&text.id, empty.id),
        en: side(&text.en, empty.en),
    })
}

fn texts_view(document: &str, texts: &Texts) -> AnyView {
    let field = |key: &str| {
        let text = texts.0.get(key).cloned().unwrap_or_default();
        let side = |language: &'static str, text: String| {
            let text = match text.is_empty() {
                true => view! { <span class="muted">{tr("diff.empty")}</span> }.into_any(),
                false => view! { <span lang=language>{text}</span> }.into_any(),
            };
            view! {
                <p>
                    <span class="sr-only">{tr(&format!("lang.{language}"))} ": "</span>
                    <span class="language-tag" aria-hidden="true">{language.to_uppercase()}</span>
                    {text}
                </p>
            }
        };
        view! {
            <section class="text-row">
                <div>
                    <h3>{both(name_on_page(document, key))}</h3>
                    <code>{key.to_owned()}</code>
                </div>
                {side("id", text.id)}
                {side("en", text.en)}
            </section>
        }
    };
    let fields = TEXTS.iter().filter(|field| field.document == document);
    view! { <div class="texts card">{fields.map(|of| field(of.key)).collect_view()}</div> }
        .into_any()
}

/// The address of a draft can be any text, so only an `https` one becomes a link.
fn link(url: &str, text: AnyView) -> AnyView {
    if url.starts_with("https://") {
        view! { <a href=url.to_owned()>{text}</a> }.into_any()
    } else {
        text
    }
}

fn target(link: &Link) -> AnyView {
    if let Some(app) = &link.target.app {
        return tr(&format!("app.{app}"));
    }
    let href = link.target.href.clone().unwrap_or_default();
    self::link(&href, view! { <code>{href.clone()}</code> }.into_any())
}

fn link_columns() -> [Column<'static, Link>; 3] {
    [
        column(t("part.label"), |link: &Link| text_or_empty(&link.label)),
        column(t("part.app"), target),
        column(t("part.visible"), |link: &Link| shown_chip(link.visible)),
    ]
}

fn no_entries() -> AnyView {
    empty(t("rule.entries"), None)
}

fn link_table(id: &'static str, name: Localized, rows: &[Link]) -> AnyView {
    match rows {
        [] => no_entries(),
        rows => table(id, name, &link_columns(), rows),
    }
}

/// As on the landing page: one card for each app.
fn cards_view(cards: &[Link]) -> AnyView {
    if cards.is_empty() {
        return no_entries();
    }
    let card = |card: &Link| {
        let description = card.description.clone().unwrap_or_default();
        view! {
            <li class="card">
                <div class="section-head">
                    <h2>{text_or_empty(&card.label)}</h2>
                    {shown_chip(card.visible)}
                </div>
                <p>{text_or_empty(&description)}</p>
                <p class="muted">{tr("part.app")} ": " {target(card)}</p>
            </li>
        }
    };
    view! { <ol class="card-grid">{cards.iter().map(card).collect_view()}</ol> }.into_any()
}

fn story_view(chapters: &[String]) -> AnyView {
    let chapter = |chapter: &String| view! { <li>{tr(&format!("chapter.{chapter}"))}</li> };
    view! { <ol class="card steps">{chapters.iter().map(chapter).collect_view()}</ol> }.into_any()
}

/// As on the landing page: one block for each group, with its links below its title.
fn footer_view(footer: &Footer) -> AnyView {
    let link = |link: &Link| {
        let hidden = (!link.visible).then(|| shown_chip(false));
        view! {
            <li>
                <b>{text_or_empty(&link.label)}</b>
                <span class="muted">{target(link)}</span>
                {hidden}
            </li>
        }
    };
    let group = |group: &FooterGroup| {
        let links = match group.links.is_empty() {
            true => view! { <p class="muted">{tr("rule.entries")}</p> }.into_any(),
            false => {
                view! { <ul class="link-list">{group.links.iter().map(link).collect_view()}</ul> }
                    .into_any()
            }
        };
        view! {
            <li class="card">
                <div class="section-head">
                    <h3>{text_or_empty(&group.title)}</h3>
                    {shown_chip(group.visible)}
                </div>
                {links}
            </li>
        }
    };
    let groups = match footer.groups.is_empty() {
        true => no_entries(),
        false => {
            let groups = footer.groups.iter().map(group);
            view! { <ol class="card-grid">{groups.collect_view()}</ol> }.into_any()
        }
    };
    let profiles = footer.profiles.entries().into_iter();
    let profiles = profiles.filter(|(_, address)| !address.is_empty());
    let profile = |(network, address): (&str, &String)| {
        let shown = view! { {address.clone()} }.into_any();
        view! {
            <li>
                <b>{both(name_on_page("footer", &format!("footer.{network}")))}</b>
                " "
                {self::link(address, shown)}
            </li>
        }
    };
    view! {
        <p class="card">
            <span class="muted">{both(name_on_page("footer", "footer.note"))}</span>
            <br />
            {text_or_empty(&footer.note)}
        </p>
        <ul class="card link-list">{profiles.map(profile).collect_view()}</ul>
        {section_head(t("entry.groups"), None, None)}
        {groups}
    }
    .into_any()
}

fn station_view(station: &StationFacts) -> AnyView {
    let sources = &station.sources;
    let source = |key: &str| match sources.iter().find(|source| source.key == key) {
        Some(source) => link(&source.url, text_or_empty(&source.label)),
        None => view! { <span class="muted">{key.to_owned()}</span> }.into_any(),
    };
    let facts = station
        .groups
        .iter()
        .filter(|group| !group.facts.is_empty());
    let facts: Vec<_> = facts
        .map(|group| (Some(group.title.clone()), &group.facts[..]))
        .collect();
    let of_facts = [
        column(t("part.label"), |fact: &Fact| text_or_empty(&fact.label)),
        column(t("part.value"), |fact: &Fact| {
            view! { <span class="value">{text_or_empty(&fact.value)}</span> }.into_any()
        }),
        column(t("part.source"), |fact: &Fact| source(&fact.source)),
        column(t("column.note"), |fact: &Fact| {
            let note = fact.note.clone().map(both);
            note.map(|note| view! { <span class="note">{note}</span> })
                .into_any()
        }),
    ];
    let of_sources = [
        column(t("part.label"), |source: &FactSource| {
            text_or_empty(&source.label)
        }),
        column(t("part.key"), |source: &FactSource| {
            source.key.clone().into_any()
        }),
        column(t("part.url"), |source: &FactSource| {
            link(&source.url, source.url.clone().into_any())
        }),
        column(t("part.accessed"), |source: &FactSource| {
            match date(&source.accessed) {
                Some(date) => view! { <span class="when">{both(day(date))}</span> }.into_any(),
                None => source.accessed.clone().into_any(),
            }
        }),
    ];
    view! {
        {section_head(t("column.facts"), None, None)}
        {match facts.is_empty() {
            true => no_entries(),
            false => grouped("facts", t("column.facts"), &of_facts, &facts),
        }}
        {section_head(t("station.sources"), None, None)}
        {match sources.is_empty() {
            true => no_entries(),
            false => table("sources", t("station.sources"), &of_sources, sources),
        }}
    }
    .into_any()
}
