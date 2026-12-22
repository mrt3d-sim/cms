//! How fields, problems and changes look and what they are called, on every page alike.

use leptos::prelude::*;

use crate::{
    content::{Body, Localized, TEXTS},
    diff::{Change, diff},
    i18n::{join, t, tr},
    islands::both,
    validate::{Problem, Rule},
};

use super::{form::split_index, ui::shown_chip};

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
                text: Option<String>,
                is_visible: bool| {
        let text = match text {
            None => view! { <p class="muted">{tr("diff.none")}</p> }.into_any(),
            Some(text) if text.is_empty() => {
                view! { <p class="muted">{tr("diff.empty")}</p> }.into_any()
            }
            Some(text) if is_visible => shown_chip(text == "yes"),
            Some(text) => view! { <p lang=language>{text}</p> }.into_any(),
        };
        let language = language.map(|l| view! { " · " {l.to_uppercase()} });
        view! { <div class="side" data-tone=tone><h5>{both(name.clone())} {language}</h5> {text}</div> }
    };
    let views = fields.into_iter().map(|(field, changes)| {
        let is_visible = field.ends_with(".visible");
        let pairs = changes.into_iter().map(|change| {
            view! {
                <div class="pair">
                    {side("old", old, change.language, change.old, is_visible)}
                    {side("new", new, change.language, change.new, is_visible)}
                </div>
            }
        });
        view! {
            <div class="change">
                <h4>{both(name_of_change(&field))} " " <code>{field}</code></h4>
                {pairs.collect_view()}
            </div>
        }
    });
    views.collect_view().into_any()
}

/// `Change::field` in words: a text key, the order of a list, or `facts.<key>.<part>`.
fn name_of_change(field: &str) -> Localized {
    // `facts.title` is a text of the landing page, not a fact.
    if is_text(field) {
        return t(&format!("field.{field}"));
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
        ] {
            assert_eq!(name_of_change(field).en, text);
        }
    }
}
