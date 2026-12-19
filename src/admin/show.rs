//! The page of one document: what its draft says, its state, and who saved it last.

use axum::{extract::State, http::StatusCode, response::Response};
use leptos::prelude::*;

use super::{
    Page,
    changes::problem_links,
    documents::{Document, FACTS, Site, path_of, saved_by, section_of},
    failed, page,
    page::no_access,
    revisions,
    table::{Column, column, table},
};
use crate::{
    App, answer,
    auth::{SignedIn, view_permission},
    content::{
        Body, DOCUMENTS, Fact, FactSource, Footer, FooterGroup, Link, Localized, StationFacts,
        TEXTS, Texts,
    },
    i18n::{day, t, tr},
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
    let section = section_of(document);
    let path = path_of(document);
    let back = match section {
        FACTS => tr("back.facts"),
        _ => tr("back.content"),
    };
    let problems = site.problems_of(document);
    let problems = (!problems.is_empty()).then(|| {
        view! {
            <details class="panel">
                <summary>{both(t("problems.title").with("n", problems.len()))}</summary>
                {problem_links(&problems, &format!("{path}/edit"))}
            </details>
        }
    });
    let content = match body {
        Body::Texts(texts) => texts_view(document, texts),
        Body::Links(links) if document == "app_links" => cards_view(links),
        Body::Links(links) => {
            link_table("links", t("entry.links"), &link_columns(|link| link), links)
        }
        Body::Order(chapters) => story_view(chapters),
        Body::Footer(footer) => footer_view(footer),
        Body::Station(station) => station_view(station),
    };
    let edit = if may.edit {
        view! { <a class="btn btn-primary" href=format!("{path}/edit")>{tr("show.edit")}</a> }
            .into_any()
    } else {
        view! { <p class="muted">{tr("editor.read_only")}</p> }.into_any()
    };
    let last = saved_by(saves.first());
    let recent = may.see_revisions.then(|| recent_view(document, saves));
    view! {
        <p class="back"><a href=section>{back}</a></p>
        <div class="title-row">
            <div>
                <h1>{tr(&format!("document.{document}"))}</h1>
                <p class="muted">{tr(&format!("where.{document}"))}</p>
                <p class="state">{site.state_of(document)} <span class="muted num">{last}</span></p>
            </div>
            {edit}
        </div>
        {problems}
        {content}
        {recent}
    }
    .into_any()
}

fn recent_view(document: &str, saves: Vec<Revision>) -> AnyView {
    let content = if saves.is_empty() {
        view! { <p class="panel">{tr("show.no_revisions")}</p> }.into_any()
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
            <section class="field">
                <div>
                    <h3>{tr(&format!("field.{key}"))}</h3>
                    <code>{key.to_owned()}</code>
                </div>
                {side("id", text.id)}
                {side("en", text.en)}
            </section>
        }
    };
    let fields = TEXTS.iter().filter(|field| field.document == document);
    view! { <div class="fields">{fields.map(|of| field(of.key)).collect_view()}</div> }.into_any()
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

fn shown(visible: bool) -> AnyView {
    match visible {
        true => tr("visible.yes"),
        false => view! { <span class="muted">{tr("visible.no")}</span> }.into_any(),
    }
}

/// Label, target and whether it is shown, of the link in a row.
fn link_columns<'a, R: 'a>(of: impl Fn(&R) -> &Link + Copy + 'a) -> Vec<Column<'a, R>> {
    vec![
        column(t("part.label"), move |row| text_or_empty(&of(row).label)),
        column(t("part.app"), move |row| target(of(row))),
        column(t("part.visible"), move |row| shown(of(row).visible)),
    ]
}

fn link_table<R>(id: &'static str, name: Localized, columns: &[Column<R>], rows: &[R]) -> AnyView {
    match rows {
        [] => view! { <p class="panel">{tr("rule.entries")}</p> }.into_any(),
        rows => table(id, name, columns, rows),
    }
}

fn cards_view(cards: &[Link]) -> AnyView {
    let mut columns = link_columns(|card| card);
    let description = column(t("part.description"), |card: &Link| {
        text_or_empty(&card.description.clone().unwrap_or_default())
    });
    columns.insert(1, description);
    link_table("cards", t("entry.cards"), &columns, cards)
}

fn story_view(chapters: &[String]) -> AnyView {
    let chapter = |chapter: &String| view! { <li>{tr(&format!("chapter.{chapter}"))}</li> };
    view! { <ol class="panel steps">{chapters.iter().map(chapter).collect_view()}</ol> }.into_any()
}

fn footer_view(footer: &Footer) -> AnyView {
    let groups = footer.groups.iter();
    let rows: Vec<_> = groups
        .flat_map(|group| group.links.iter().map(move |link| (group, link)))
        .collect();
    let mut columns = link_columns(|(_, link): &(&FooterGroup, &Link)| link);
    let group = column(t("column.group"), |(group, _): &(&FooterGroup, &Link)| {
        let hidden = (!group.visible).then(|| view! { " (" {tr("visible.no")} ")" });
        view! { {text_or_empty(&group.title)} {hidden} }.into_any()
    });
    columns.insert(1, group);
    view! {
        <p class="panel">{text_or_empty(&footer.note)}</p>
        <h2>{tr("entry.groups")}</h2>
        {link_table("links", t("entry.links"), &columns, &rows)}
    }
    .into_any()
}

fn station_view(station: &StationFacts) -> AnyView {
    let sources = &station.sources;
    let source = |key: &str| match sources.iter().find(|source| source.key == key) {
        Some(source) => link(&source.url, text_or_empty(&source.label)),
        None => view! { <span class="muted">{key.to_owned()}</span> }.into_any(),
    };
    let rows: Vec<_> = station
        .groups
        .iter()
        .flat_map(|group| group.facts.iter().map(move |fact| (&group.title, fact)))
        .collect();
    let of_facts = [
        column(t("part.label"), |(_, fact): &(&Localized, &Fact)| {
            text_or_empty(&fact.label)
        }),
        column(t("part.value"), |(_, fact): &(&Localized, &Fact)| {
            view! { <span class="value">{text_or_empty(&fact.value)}</span> }.into_any()
        }),
        column(t("column.group"), |(group, _): &(&Localized, &Fact)| {
            text_or_empty(group)
        }),
        column(t("part.source"), |(_, fact): &(&Localized, &Fact)| {
            source(&fact.source)
        }),
        column(t("column.note"), |(_, fact): &(&Localized, &Fact)| {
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
    let none = || view! { <p class="panel">{tr("rule.entries")}</p> }.into_any();
    view! {
        <h2>{tr("column.facts")}</h2>
        {if rows.is_empty() { none() } else { table("facts", t("column.facts"), &of_facts, &rows) }}
        <h2>{tr("station.sources")}</h2>
        {if sources.is_empty() { none() } else { table("sources", t("station.sources"), &of_sources, sources) }}
    }
    .into_any()
}
