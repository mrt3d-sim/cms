//! How fields, problems and changes look and what they are called, on every page alike.

use std::collections::HashSet;

use leptos::prelude::*;

use crate::{
    content::{Body, Localized, TEXTS, split_section},
    diff::{Change, diff},
    i18n::{join, t, tr},
    islands::both,
    rich::{self, Block, Kind, Row},
    validate::{Problem, Rule},
};

use super::{
    form::split_index,
    ui::{address, shown_chip},
};

/// What to do about a problem.
pub fn advice(rule: &Rule) -> Localized {
    match rule {
        Rule::Shape(_) => t("rule.shape"),
        Rule::Empty => t("rule.empty"),
        Rule::TooLong { max } => t("rule.too_long").with("max", *max),
        Rule::NotPlainText => t("rule.plain"),
        Rule::OfficialClaim(word) => t("rule.claim").with("word", *word),
        Rule::Denied(words) => t("rule.denied").with("word", words.as_ref()),
        Rule::LiveClaim(words) => t("rule.live").with("word", *words),
        Rule::SignIn(words) => t("rule.sign_in").with("word", *words),
        Rule::PageCode(part) => t("rule.page_code").with("word", *part),
        Rule::SpaceBeforeMark => t("rule.space"),
        Rule::Headway => t("rule.headway"),
        Rule::Placeholders => t("rule.placeholders"),
        Rule::FactTime => t("rule.time"),
        Rule::Superseded(size) => t("rule.superseded").with("word", *size),
        Rule::NoEntries => t("rule.entries"),
        Rule::KeyFormat => t("rule.key"),
        Rule::KeyRepeated => t("rule.repeated"),
        Rule::UnknownSource => t("rule.source"),
        Rule::SourceUrl => t("rule.url"),
        Rule::AccessDate => t("rule.date"),
        Rule::TooMany { max } => t("rule.too_many").with("max", *max),
        Rule::OneTarget => t("rule.target"),
        Rule::UnknownApp => t("rule.app"),
        Rule::Address => t("rule.address"),
        Rule::LinkAddress(address) => t("rule.link").with("word", address.as_str()),
        Rule::NoneVisible => t("rule.visible"),
        Rule::Labels {
            language,
            length,
            max,
        } => t("rule.labels")
            .with("language", t(&format!("lang.{language}")))
            .with("n", *length)
            .with("max", *max),
        Rule::Chapters => t("rule.chapters"),
        Rule::Profile(site) => t("rule.profile").with("site", *site),
    }
}

/// The name of the form field of a problem, which is also its id in the editor.
pub fn field_id(problem: &Problem) -> String {
    match problem.language {
        Some(language) => format!("{}.{language}", problem.key),
        None => problem.key.clone(),
    }
}

/// A field with a name of its own, such as `hero.title`; the others are paths.
fn is_text(key: &str) -> bool {
    key.starts_with("footer.") || TEXTS.iter().any(|field| field.key == key)
}

/// What the editor calls the field of a problem: "Hero — judul", or "Kelompok 1, Fakta 2 — Nilai".
fn name_of_field(problem: &Problem) -> Localized {
    if is_text(&problem.key) {
        return t(&format!("field.{}", problem.key));
    }
    if let (Some(section), part) = split_section(&problem.key) {
        return name_in_section(section, part);
    }
    let (at, part) = match problem.key.rsplit_once('.') {
        Some((at, part)) if split_index(at).is_some() => (at, Some(part)),
        _ => (problem.key.as_str(), None),
    };
    let steps = at.split('.').map(|step| match split_index(step) {
        Some((list, i)) => {
            let one = match list {
                "sources" => t("entry.source"),
                "groups" => t("entry.group"),
                "links" => t("entry.link"),
                "cards" => t("entry.card"),
                _ => t("entry.fact"),
            };
            one.with("n", i + 1)
        }
        None => t(&format!("part.{step}")),
    });
    let steps: Vec<_> = steps.collect();
    let name = join(&steps, ", ");
    match part {
        Some(part) => join(&[name, t(&format!("part.{part}"))], " — "),
        None => name,
    }
}

/// A text of a page of its own: "Riwayat perubahan — Judul".
fn name_in_section(section: &str, part: &str) -> Localized {
    let section = t(&format!("section.{section}"));
    join(&[section, t(&format!("part.{part}"))], " — ")
}

/// A text on the page of its own document, whose title says "Hero" already: "Judul".
pub fn name_on_page(document: &str, key: &str) -> Localized {
    let page = t(&format!("document.{document}"));
    let side = |name: String, page: &str| {
        let rest = name.strip_prefix(page).and_then(|s| s.strip_prefix(" — "));
        match rest.and_then(|rest| rest.split_at_checked(1)) {
            Some((first, rest)) => first.to_uppercase() + rest,
            None => name,
        }
    };
    let name = t(&format!("field.{key}"));
    Localized {
        id: side(name.id, &page.id),
        en: side(name.en, &page.en),
    }
}

/// Links to every field with a problem. On the page of the document itself, `page` is empty.
pub fn problem_links(problems: &[Problem], page: &str) -> AnyView {
    let link = |problem: &Problem| {
        let language = problem
            .language
            .map(|l| view! { " (" {l.to_uppercase()} ")" });
        view! {
            <li>
                <a href=format!("{page}#{}", field_id(problem))>{both(name_of_field(problem))} {language}</a>
                ": "
                {both(advice(&problem.rule))}
            </li>
        }
    };
    view! { <ul class="problems">{problems.iter().map(link).collect_view()}</ul> }.into_any()
}

/// The documents in which two states of the site differ, with their changes.
pub type Changes = Vec<(&'static str, Vec<Change>)>;

pub fn compare(old: &[(&'static str, Body)], new: &[(&'static str, Body)]) -> Changes {
    let pairs = old.iter().zip(new);
    pairs
        .map(|((document, old), (_, new))| (*document, diff(document, old, new)))
        .filter(|(_, changes)| !changes.is_empty())
        .collect()
}

/// Every change, with the two sides under the names of what is compared.
pub fn changes_view(changes: Changes, old: Localized, new: Localized) -> AnyView {
    let of_document = |(document, changes): (&'static str, Vec<Change>)| {
        view! {
            <section class="card" data-document=document>
                <h3>{tr(&format!("document.{document}"))}</h3>
                {list(changes, &old, &new)}
            </section>
        }
    };
    let count: usize = changes.iter().map(|(_, changes)| changes.len()).sum();
    view! {
        <p class="muted count-line">{both(t("diff.count").with("n", count))}</p>
        {changes.into_iter().map(of_document).collect_view()}
    }
    .into_any()
}

pub fn list(changes: Vec<Change>, old: &Localized, new: &Localized) -> AnyView {
    let mut fields: Vec<(String, Vec<Change>)> = Vec::new();
    for change in changes {
        match fields
            .last_mut()
            .filter(|(field, _)| *field == change.field)
        {
            Some((_, changes)) => changes.push(change),
            None => fields.push((change.field.clone(), vec![change])),
        }
    }
    let side = |tone: &'static str,
                name: &Localized,
                language: Option<&'static str>,
                (text, other): (Option<&str>, Option<&str>),
                field: &str| {
        let text = match text {
            None => view! { <p class="muted">{tr("diff.none")}</p> }.into_any(),
            Some("") => view! { <p class="muted">{tr("diff.empty")}</p> }.into_any(),
            Some(text) if field.ends_with(".visible") => shown_chip(text == "yes"),
            Some(text) if is_rich(field) => {
                let other = rich::read(other.unwrap_or_default());
                let text = formatted(&rich::read(text), Some(&other));
                view! { <div lang=language>{text}</div> }.into_any()
            }
            Some(text) => view! { <p lang=language>{text.to_owned()}</p> }.into_any(),
        };
        let language = language.map(|l| view! { " · " {l.to_uppercase()} });
        view! { <div class="side" data-tone=tone><h5>{both(name.clone())} {language}</h5> {text}</div> }
    };
    let views = fields.into_iter().map(|(field, changes)| {
        let pairs = changes.iter().map(|change| {
            let (before, after) = (change.old.as_deref(), change.new.as_deref());
            view! {
                <div class="pair">
                    {side("old", old, change.language, (before, after), &field)}
                    {side("new", new, change.language, (after, before), &field)}
                </div>
            }
        });
        let pairs = pairs.collect_view();
        view! {
            <div class="change">
                <h4>{both(name_of_change(&field))} " " <code>{field}</code></h4>
                {pairs}
            </div>
        }
    });
    views.collect_view().into_any()
}

/// The fields of `PageText::Rich`, whose value is Markdown in a `Change`.
fn is_rich(field: &str) -> bool {
    field == "intro" || matches!(split_section(field), (Some(_), "body"))
}

/// A formatted text as the site shows it, with the address of every link in words. `other` is the same text on the other
/// side of a comparison: a row that is not there is marked.
pub fn formatted(text: &[Block], other: Option<&[Block]>) -> AnyView {
    let other = other.map(|other| rich::rows(other).into_iter().collect::<HashSet<_>>());
    let is_changed = |row: &Row| other.as_ref().is_some_and(|other| !other.contains(row));
    let words = |row: &Row| {
        let mark = is_changed(row).then(|| {
            view! { <span class="sr-only">{tr("diff.changed")} ": "</span> }
        });
        let links = rich::links(&row.text).map(|(href, spans)| {
            let spans = spans.iter().map(|span| {
                let text = span.text.clone();
                match (span.bold, span.italic) {
                    (true, true) => view! { <strong><em>{text}</em></strong> }.into_any(),
                    (true, false) => view! { <strong>{text}</strong> }.into_any(),
                    (false, true) => view! { <em>{text}</em> }.into_any(),
                    (false, false) => text.into_any(),
                }
            });
            let spans = spans.collect_view().into_any();
            match href {
                None => spans,
                Some(href) => view! {
                    {address(href, spans)}
                    " "
                    <span class="address">"(" {href.to_owned()} ")"</span>
                }
                .into_any(),
            }
        });
        view! { {mark} {links.collect_view()} }.into_any()
    };
    let class = |row: &Row| is_changed(row).then_some("changed");
    let rows = rich::rows(text);
    let blocks = rows.chunk_by(|a, b| a.kind == b.kind && a.kind.is_list());
    let blocks = blocks.map(|rows| {
        let (row, class_of_row) = (&rows[0], class(&rows[0]));
        let items = || {
            let item = |row: &Row| view! { <li class=class(row)>{words(row)}</li> };
            rows.iter().map(item).collect_view()
        };
        match row.kind {
            Kind::Bullet => view! { <ul>{items()}</ul> }.into_any(),
            Kind::Number => view! { <ol>{items()}</ol> }.into_any(),
            Kind::Paragraph => view! { <p class=class_of_row>{words(row)}</p> }.into_any(),
            Kind::Quote => {
                view! { <blockquote class=class_of_row>{words(row)}</blockquote> }.into_any()
            }
            // Below every heading of the admin that can stand above it.
            Kind::Heading(level) => {
                view! { <h6 class=class_of_row data-level=level>{words(row)}</h6> }.into_any()
            }
        }
    });
    view! { <div class="rich">{blocks.collect_view()}</div> }.into_any()
}

/// `Change::field` in words: a text key, the order of a list, or `facts.<key>.<part>`.
fn name_of_change(field: &str) -> Localized {
    // `facts.title` is a text of the landing page, not a fact.
    if is_text(field) {
        return t(&format!("field.{field}"));
    }
    if let (Some(section), part) = split_section(field) {
        return name_in_section(section, part);
    }
    let Some((list, rest)) = field.split_once('.') else {
        return t(&format!("part.{field}"));
    };
    let (key, part) = rest.rsplit_once('.').unwrap_or((rest, ""));
    t(&format!("diff.of.{list}"))
        .with("key", key)
        .with("part", t(&format!("part.{part}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(document: &str, key: &str) -> String {
        name_of_field(&Problem {
            document: document.into(),
            key: key.into(),
            language: None,
            rule: Rule::Empty,
        })
        .en
    }

    #[test]
    fn fields_have_names() {
        assert_eq!(name("hero", "hero.title"), "Hero — title");
        assert_eq!(name_on_page("hero", "hero.title").id, "Judul");
        assert_eq!(name_on_page("hero", "hero.title").en, "Title");
        assert_eq!(
            name_on_page("facts", "facts.title").en,
            "Station facts — title"
        );
        for (key, text) in [
            ("sources", "Order of sources"),
            ("groups[0].facts", "Group 1 — Order of facts"),
            ("sources[1].url", "Source 2 — Page address"),
            ("groups[0].facts[2].value", "Group 1, Fact 3 — Value"),
        ] {
            assert_eq!(name("station.BHI", key), text);
        }
        for (document, key, text) in [
            ("navbar", "links[0].href", "Link 1 — Address"),
            ("app_links", "cards[1].description", "Card 2 — Description"),
            ("app_links", "cards", "Order of cards"),
            ("story_order", "chapters", "Order of chapters"),
            ("footer", "footer.note", "Footer — what the project is"),
            (
                "footer",
                "footer.github_org",
                "Footer — GitHub of the project",
            ),
            (
                "footer",
                "groups[0].links[2].app",
                "Group 1, Link 3 — Goes to",
            ),
            ("page.about", "intro", "Introduction"),
            (
                "page.about",
                "sections.built.body",
                "How it was built — Text",
            ),
        ] {
            assert_eq!(name(document, key), text);
        }
        for (field, text) in [
            ("hero.title", "Hero — title"),
            ("facts.title", "Station facts — title"),
            ("facts.first-last.value", "Fact first-last — Value"),
            ("groups.access.facts", "Group access — Order of facts"),
            ("sources", "Order of sources"),
            ("links.title", "Open the apps — title"),
            ("links", "Order of links"),
            ("links.viewer.href", "Link viewer — Address"),
            (
                "links.apps/cms.visible",
                "Link apps/cms — Shown on the page",
            ),
            ("cards.cms.description", "Card cms — Description"),
            ("chapters", "Order of chapters"),
            ("footer.note", "Footer — what the project is"),
            ("footer.linkedin", "Footer — LinkedIn of the author"),
            ("title", "Title"),
            ("sections.aim.title", "The aim — Title"),
        ] {
            assert_eq!(name_of_change(field).en, text);
        }
    }

    #[test]
    fn a_formatted_text_shows_its_marks_and_addresses() {
        let old = "# A\n\n- one\n- two";
        let new = "# A\n\n- one\n- **two** [<b>](https://example.org/a \"b) [c](/d)";
        let html = formatted(&rich::read(new), Some(&rich::read(old))).to_html();
        // Only what is different has the mark of a change.
        assert_eq!(html.matches("changed").count(), 1, "{html}");
        for part in [
            r#"data-level="1""#,
            "<strong>two</strong>",
            r#"<a href="https://example.org/a &quot;b""#,
            "&lt;b&gt;",
            "/d",
        ] {
            assert!(html.contains(part), "{part}: {html}");
        }
        // A path would lead to a page of this service.
        assert_eq!(html.matches("<a ").count(), 1, "{html}");
        assert!(!html.contains("<b>"), "{html}");
        let alone = formatted(&rich::read(new), None).to_html();
        assert!(!alone.contains("changed"), "{alone}");
    }
}
