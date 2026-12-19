//! The page with the form of one document.

use axum::{http::StatusCode, response::Response};
use leptos::prelude::*;

use super::{
    Page,
    changes::{self, advice_list, problem_links},
    documents::{complete, path_of, saved_by, section_of},
    page,
    page::{chip, notice, session_link},
};
use crate::{
    auth::User,
    content::{
        APPS, Body, Fact, FactGroup, FactSource, Footer, FooterGroup, Link, Localized,
        StationFacts, TEXTS,
    },
    diff::Change,
    i18n::{author, moment, same, t, tr},
    icons::{Icon, icon},
    islands::{Counter, Unsaved, both},
    store::Revision,
    validate::{
        CARD_DESCRIPTION, FACT_LABEL, FACT_NOTE, FACT_VALUE, FOOTER_LABEL, FOOTER_NOTE,
        GROUP_TITLE, LINK_LABEL, Problem, SOURCE_LABEL, length, problems, today,
    },
};

pub struct Draft {
    pub document: &'static str,
    /// The revision that a save replaces.
    pub rev: i32,
    pub body: Body,
    pub last: Option<Revision>,
}

pub enum Notice {
    None,
    Saved,
    /// A button changed a list. `change` is what it said and `place` what to show.
    Changed {
        change: String,
        place: String,
    },
    /// Somebody else saved; these are the differences between their text and this one.
    Conflict(Vec<Change>),
    SessionEnded,
    /// The account has no right to save this document.
    NotAllowed,
    AuthUnavailable,
    Unavailable,
}

pub async fn show(
    status: StatusCode,
    user: Option<&User>,
    draft: Draft,
    notice: Notice,
) -> Response {
    let of = Page {
        status,
        title: t(&format!("document.{}", draft.document)),
        section: section_of(draft.document),
        user,
    };
    // Without a user the form has to be sent again, after signing in.
    let may_save = user.is_none_or(|user| user.editor(draft.document).is_some());
    page(of, move || view(draft, notice, may_save)).await
}

fn view(draft: Draft, notice: Notice, may_save: bool) -> AnyView {
    let Draft {
        document,
        rev,
        body,
        last,
    } = draft;
    let form = FormView {
        problems: problems(document, &body, today()),
        focus: match &notice {
            Notice::Changed { change, place } => {
                let action = change.split(' ').next().unwrap_or_default();
                Some((action.to_owned(), place.clone()))
            }
            _ => None,
        },
    };
    let is_saved = matches!(notice, Notice::None | Notice::Saved);
    let conflict = matches!(notice, Notice::Conflict(_));
    let count = form.problems.len();
    let summary = (count > 0).then(|| {
        view! {
            <section class="notice" data-tone="crit" aria-labelledby="problems-title">
                {icon(Icon::Alert, 18, "")}
                <div>
                    <h2 class="notice-title" id="problems-title">{both(t("problems.title").with("n", count))}</h2>
                    <p>{tr("problems.body")}</p>
                    {problem_links(&form.problems, "")}
                </div>
            </section>
        }
    });
    let saved = (is_saved || conflict)
        .then(|| view! { <p class="muted num">{saved_by(last.as_ref())}</p> });
    let fields = match &body {
        Body::Texts(texts) => TEXTS
            .iter()
            .filter(|field| field.document == document)
            .map(|field| {
                let text = texts.0.get(field.key).cloned().unwrap_or_default();
                view! {
                    <div class="panel">
                        {form.text(field.key, t(&format!("field.{}", field.key)), Some(field.key), &text, field.max)}
                    </div>
                }
            })
            .collect_view()
            .into_any(),
        Body::Links(cards) if document == "app_links" => form.card_list(cards),
        Body::Links(links) => form.navbar(links),
        Body::Order(chapters) => form.story(chapters),
        Body::Footer(footer) => form.footer(footer),
        Body::Station(station) => form.station(station),
    };
    let save = if conflict {
        tr("editor.save_over")
    } else {
        tr("editor.save")
    };
    view! {
        <p class="back"><a href=path_of(document)>{tr("editor.back")}</a></p>
        <form id="editor" method="post" action=format!("{}/edit", path_of(document)) autocomplete="off" novalidate>
            <input type="hidden" name="rev" value=rev />
            // First in the form, so Enter in a field presses this button and none of a list.
            <div class="bar">
                <div>
                    <h1>{tr(&format!("document.{document}"))}</h1>
                    {saved}
                </div>
                <p class="chips">
                    {complete(count)}
                    <Unsaved unsaved=!is_saved>{chip("warn", Icon::Edit, t("editor.unsaved"))}</Unsaved>
                </p>
                {may_save.then(|| view! { <button class="btn btn-primary">{save}</button> })}
            </div>
            <p class="muted where">{tr(&format!("where.{document}"))}</p>
            {(!may_save).then(|| view! { <p class="muted">{tr("editor.read_only")}</p> })}
            {notice_view(notice, document, rev, last.as_ref())}
            {summary}
            {fields}
        </form>
    }.into_any()
}

fn notice_view(of: Notice, document: &str, rev: i32, last: Option<&Revision>) -> Option<AnyView> {
    Some(match of {
        Notice::None => return None,
        Notice::Saved => notice("ok", t("editor.saved").with("n", rev), ()).into_any(),
        Notice::Changed { .. } => notice("info", t("editor.changed"), ()).into_any(),
        Notice::SessionEnded => {
            let body = view! {
                <p>{tr("editor.session.body")}</p>
                {session_link()}
            };
            notice("crit", t("editor.session.title"), body).into_any()
        }
        Notice::NotAllowed => {
            let body = view! { <p>{tr("editor.not_allowed.body")}</p> };
            notice("crit", t("editor.not_allowed.title"), body).into_any()
        }
        Notice::AuthUnavailable => {
            let body = view! { <p>{tr("editor.unavailable.body")}</p> };
            notice("crit", t("editor.auth.title"), body).into_any()
        }
        Notice::Unavailable => {
            let body = view! { <p>{tr("editor.unavailable.body")}</p> };
            notice("crit", t("editor.unavailable.title"), body).into_any()
        }
        Notice::Conflict(differences) => {
            let title = t("editor.conflict.title").with("n", rev);
            let title = match last {
                Some(last) => title
                    .with("author", author(&last.author))
                    .with("time", moment(last.saved_at)),
                None => title,
            };
            let theirs = t("editor.conflict.theirs").with("n", rev);
            let body = view! {
                <p>{both(t("editor.conflict.body").with("n", rev))}</p>
                <p>
                    <a class="btn" href=format!("{}/edit", path_of(document))>
                        {both(t("editor.conflict.discard").with("n", rev))}
                    </a>
                </p>
            };
            view! {
                {notice("crit", title, body)}
                <section class="panel" id="differences">
                    {changes::list(differences, &theirs, &t("editor.conflict.mine"))}
                </section>
            }
            .into_any()
        }
    })
}

struct FormView {
    problems: Vec<Problem>,
    /// The action of the button that was pressed, and the place it names now.
    focus: Option<(String, String)>,
}

impl FormView {
    fn at(&self, key: &str, language: Option<&str>) -> Vec<&Problem> {
        let here = |p: &&Problem| p.key == key && p.language == language;
        self.problems.iter().filter(here).collect()
    }

    fn pressed(&self, action: &str, at: &str) -> bool {
        self.focus
            .as_ref()
            .is_some_and(|(a, place)| a == action && place == at)
    }

    /// A text with its two languages side by side, whatever the language of the interface.
    fn text(
        &self,
        name: &str,
        label: Localized,
        key: Option<&str>,
        value: &Localized,
        max: usize,
    ) -> AnyView {
        let key = key.map(|key| view! { " " <code>{key.to_owned()}</code> });
        let language = |language: &'static str, value: &String| {
            let problems = self.at(name, Some(language));
            let name = format!("{name}.{language}");
            let invalid = (!problems.is_empty()).then_some("true");
            let advice_id = format!("{name}-advice");
            let described_by = invalid.map(|_| advice_id.clone());
            let count = length(value);
            let value = value.clone();
            let control = if max <= 60 {
                view! {
                    <input
                        class="input"
                        type="text"
                        id=name.clone()
                        name=name.clone()
                        value=value
                        lang=language
                        aria-invalid=invalid
                        aria-describedby=described_by
                    />
                }
                .into_any()
            } else {
                // The parser drops one line break after the tag; this one is for it.
                let text = format!("\n{value}");
                view! {
                    <textarea
                        class="input"
                        id=name.clone()
                        name=name.clone()
                        rows=(count / 60 + 1).clamp(2, 8)
                        lang=language
                        aria-invalid=invalid
                        aria-describedby=described_by
                    >
                        {text}
                    </textarea>
                }
                .into_any()
            };
            view! {
                <div class="language">
                    <label for=name.clone()>{both(t(&format!("lang.{language}")))}</label>
                    <Counter max=max count=count over=t("editor.over")>{control}</Counter>
                    {advice_list(&problems, advice_id)}
                </div>
            }
        };
        view! {
            <fieldset class="text">
                <legend>{both(label)} {key}</legend>
                <div class="pair">{language("id", &value.id)} {language("en", &value.en)}</div>
            </fieldset>
        }
        .into_any()
    }

    /// A field without a language. `focus`: the page starts here.
    fn plain(&self, name: String, part: &str, value: &str, focus: bool) -> AnyView {
        let problems = self.at(&name, None);
        let invalid = (!problems.is_empty()).then_some("true");
        let advice_id = format!("{name}-advice");
        let described_by = invalid.map(|_| advice_id.clone());
        view! {
            <div class="plain" data-part=part.to_owned()>
                <label for=name.clone()>{tr(&format!("part.{part}"))}</label>
                <input
                    class="input"
                    type=if part == "accessed" { "date" } else { "text" }
                    inputmode=matches!(part, "url" | "href").then_some("url")
                    id=name.clone()
                    name=name
                    value=value.to_owned()
                    autofocus=focus
                    spellcheck="false"
                    autocapitalize="off"
                    aria-invalid=invalid
                    aria-describedby=described_by
                />
                {advice_list(&problems, advice_id)}
            </div>
        }
        .into_any()
    }

    fn source_choice(&self, name: String, value: &str, sources: &[FactSource]) -> AnyView {
        let options = sources.iter().filter(|source| !source.key.is_empty());
        let options = options.map(|source| {
            let text = format!("{} · {} / {}", source.key, source.label.id, source.label.en);
            (source.key.clone(), text)
        });
        self.choice(name, "source", value, options.collect())
    }

    /// One of the `options`, each with its value and its text.
    fn choice(
        &self,
        name: String,
        part: &str,
        value: &str,
        options: Vec<(String, String)>,
    ) -> AnyView {
        let problems = self.at(&name, None);
        let invalid = (!problems.is_empty()).then_some("true");
        let advice_id = format!("{name}-advice");
        let described_by = invalid.map(|_| advice_id.clone());
        // A value that is gone stays in the form, so that nothing changes without being asked.
        let gone = !options.iter().any(|(option, _)| option == value);
        let gone = gone.then(|| {
            let text = if value.is_empty() {
                "—".to_owned()
            } else {
                format!("{value} (?)")
            };
            view! { <option value=value.to_owned() selected=true>{text}</option> }
        });
        let options = options.into_iter().map(|(option, text)| {
            let selected = option == value;
            view! { <option value=option selected=selected>{text}</option> }
        });
        let options = options.collect_view();
        view! {
            <div class="plain" data-part=part.to_owned()>
                <label for=name.clone()>{tr(&format!("part.{part}"))}</label>
                <select class="input" id=name.clone() name=name aria-invalid=invalid aria-describedby=described_by>
                    {gone}
                    {options}
                </select>
                {advice_list(&problems, advice_id)}
            </div>
        }.into_any()
    }

    /// The hidden field is there for the box that is not ticked, which a browser does not send.
    fn visible(&self, at: &str, value: bool) -> AnyView {
        let name = format!("{at}.visible");
        view! {
            <label class="check">
                <input type="hidden" name=name.clone() value="no" />
                <input type="checkbox" id=name.clone() name=name value="yes" checked=value />
                <span>{tr("entry.visible")}</span>
            </label>
        }
        .into_any()
    }

    /// Up, down and remove for the entry at `at`, as buttons that send the form.
    fn tools(&self, at: &str, item: Localized, i: usize, count: usize) -> AnyView {
        self.buttons(at, item, i, count, true)
    }

    fn buttons(
        &self,
        at: &str,
        item: Localized,
        i: usize,
        count: usize,
        may_remove: bool,
    ) -> AnyView {
        let moved = self.pressed("up", at) || self.pressed("down", at);
        let (first, last) = (i == 0, i + 1 == count);
        // The button that was pressed keeps the focus, or the other one at the end of the list.
        let on_up = moved && !first && (last || self.pressed("up", at));
        let button = |action: &str, shape: Icon, name: Localized, disabled: bool, focus: bool| {
            view! {
                <button
                    class="icon-btn"
                    name="change"
                    value=format!("{action} {at}")
                    disabled=disabled
                    autofocus=focus
                >
                    {icon(shape, 18, "")}
                    <span class="tip">{both(name)}</span>
                </button>
            }
        };
        view! {
            <div class="tools">
                {button("up", Icon::Up, t("entry.up").with("item", item.clone()), first, on_up)}
                {button("down", Icon::Down, t("entry.down").with("item", item.clone()), last, moved && !on_up)}
                {may_remove.then(|| button("remove", Icon::Remove, t("entry.remove").with("item", item), false, false))}
            </div>
        }.into_any()
    }

    fn add(&self, list: &str, name: &str) -> AnyView {
        let removed = self.pressed("remove", list);
        view! {
            <button class="btn" name="change" value=format!("add {list}") autofocus=removed>
                {icon(Icon::Add, 16, "")}
                {tr(&format!("entry.add.{name}"))}
            </button>
        }
        .into_any()
    }

    /// One entry that opens and closes. It starts open when there is something to do in it.
    fn entry(
        &self,
        at: String,
        item: Localized,
        detail: Localized,
        place: (usize, usize),
        fields: AnyView,
    ) -> AnyView {
        let count = self
            .problems
            .iter()
            .filter(|p| p.key.starts_with(&at))
            .count();
        let state =
            (count > 0).then(|| chip("crit", Icon::Alert, t("status.problems").with("n", count)));
        let open = count > 0 || self.pressed("add", &at);
        let tools = self.tools(&at, item.clone(), place.0, place.1);
        view! {
            <li class="entry" id=at>
                <details open=open>
                    <summary>
                        {icon(Icon::Chevron, 16, "menu-chevron")}
                        <span><b>{both(item)}</b> " " {both(detail)} " " {state}</span>
                    </summary>
                    <div class="entry-fields">{fields}</div>
                </details>
                {tools}
            </li>
        }
        .into_any()
    }

    /// A link at `at`; with `description`, the card of an app.
    fn link(
        &self,
        at: String,
        place: (usize, usize),
        link: &Link,
        max: usize,
        is_card: bool,
    ) -> AnyView {
        let other = t("app.other");
        let other = ("".to_owned(), format!("{} / {}", other.id, other.en));
        let apps = APPS.into_iter().map(|app| {
            let name = t(&format!("app.{app}"));
            (app.to_owned(), format!("{} / {}", name.id, name.en))
        });
        let apps = apps.chain([other]).collect();
        let app = link.target.app.as_deref().unwrap_or_default();
        let href = link.target.href.as_deref().unwrap_or_default();
        let description = is_card.then(|| {
            let text = link.description.clone().unwrap_or_default();
            self.text(
                &format!("{at}.description"),
                t("part.description"),
                None,
                &text,
                CARD_DESCRIPTION,
            )
        });
        let fields = view! {
            <div class="plains">
                {self.plain(format!("{at}.key"), "key", &link.key, self.pressed("add", &at))}
                {self.choice(format!("{at}.app"), "app", app, apps)}
                {self.plain(format!("{at}.href"), "href", href, false)}
            </div>
            {self.text(&format!("{at}.label"), t("part.label"), None, &link.label, max)}
            {description}
            {self.visible(&at, link.visible)}
        };
        let item = if is_card {
            t("entry.card")
        } else {
            t("entry.link")
        };
        let detail = match link.visible {
            true => link.label.clone(),
            false => t("entry.hidden").with("label", link.label.clone()),
        };
        let item = item.with("n", place.0 + 1);
        self.entry(at, item, detail, place, fields.into_any())
    }

    fn links(&self, list: &str, links: &[Link], max: usize, is_card: bool) -> AnyView {
        let count = links.len();
        let entries = links
            .iter()
            .enumerate()
            .map(|(i, link)| self.link(format!("{list}[{i}]"), (i, count), link, max, is_card));
        view! {
            <ol class="entries" id=list.to_owned()>{entries.collect_view()}</ol>
            {advice_list(&self.at(list, None), format!("{list}-advice"))}
            {self.add(list, if is_card { "cards" } else { "links" })}
        }
        .into_any()
    }

    fn navbar(&self, links: &[Link]) -> AnyView {
        view! {
            <section class="panel">
                <h2>{tr("entry.links")}</h2>
                <p class="muted">{tr("entry.links_hint")}</p>
                {self.links("links", links, LINK_LABEL, false)}
            </section>
        }
        .into_any()
    }

    fn card_list(&self, cards: &[Link]) -> AnyView {
        view! {
            <section class="panel">
                <h2>{tr("entry.cards")}</h2>
                <p class="muted">{tr("entry.cards_hint")}</p>
                {self.links("cards", cards, LINK_LABEL, true)}
            </section>
        }
        .into_any()
    }

    /// The chapters only move: each is there exactly once.
    fn story(&self, chapters: &[String]) -> AnyView {
        let entries = chapters.iter().enumerate().map(|(i, chapter)| {
            let at = format!("chapters[{i}]");
            let name = t(&format!("chapter.{chapter}"));
            view! {
                <li class="entry" id=at.clone()>
                    <input type="hidden" name=format!("{at}.key") value=chapter.clone() />
                    <p class="entry-name">{both(name.clone())}</p>
                    {self.buttons(&at, name, i, chapters.len(), false)}
                </li>
            }
        });
        view! {
            <section class="panel">
                <h2>{tr("entry.chapters")}</h2>
                <p class="muted">{tr("entry.chapters_hint")}</p>
                <ol class="entries" id="chapters">{entries.collect_view()}</ol>
                {advice_list(&self.at("chapters", None), "chapters-advice".into())}
            </section>
        }
        .into_any()
    }

    fn footer(&self, footer: &Footer) -> AnyView {
        let group = |(i, group): (usize, &FooterGroup)| {
            let at = format!("groups[{i}]");
            let item = t("entry.group").with("n", i + 1);
            view! {
                <section class="panel group" id=at.clone()>
                    <div class="group-head">
                        <h3>{both(item.clone())} " " <span class="muted">{both(group.title.clone())}</span></h3>
                        {self.tools(&at, item, i, footer.groups.len())}
                    </div>
                    <div class="plains">
                        {self.plain(format!("{at}.key"), "key", &group.key, self.pressed("add", &at))}
                    </div>
                    {self.text(&format!("{at}.title"), t("part.title"), None, &group.title, GROUP_TITLE)}
                    {self.visible(&at, group.visible)}
                    {self.links(&format!("{at}.links"), &group.links, FOOTER_LABEL, false)}
                </section>
            }
        };
        view! {
            <div class="panel">
                {self.text("footer.note", t("field.footer.note"), None, &footer.note, FOOTER_NOTE)}
            </div>
            <section id="groups">
                <h2>{tr("entry.groups")}</h2>
                <p class="muted">{tr("entry.groups_hint")}</p>
                {footer.groups.iter().enumerate().map(group).collect_view()}
                {advice_list(&self.at("groups", None), "groups-advice".into())}
                {self.add("groups", "groups")}
            </section>
        }
        .into_any()
    }

    fn station(&self, station: &StationFacts) -> AnyView {
        let sources = &station.sources;
        let source = |(i, source): (usize, &FactSource)| {
            let at = format!("sources[{i}]");
            let fields = view! {
                <div class="plains">
                    {self.plain(format!("{at}.key"), "key", &source.key, self.pressed("add", &at))}
                    {self.plain(format!("{at}.url"), "url", &source.url, false)}
                    {self.plain(format!("{at}.accessed"), "accessed", &source.accessed, false)}
                </div>
                {self.text(&format!("{at}.label"), t("part.label"), None, &source.label, SOURCE_LABEL)}
            };
            let item = t("entry.source").with("n", i + 1);
            self.entry(
                at,
                item,
                source.label.clone(),
                (i, sources.len()),
                fields.into_any(),
            )
        };
        let group = |(i, group): (usize, &FactGroup)| {
            let at = format!("groups[{i}]");
            let item = t("entry.group").with("n", i + 1);
            let list = format!("{at}.facts");
            let facts = group.facts.iter().enumerate().map(|(j, fact)| {
                let place = (j, group.facts.len());
                self.fact(format!("{list}[{j}]"), place, fact, sources)
            });
            view! {
                <section class="panel group" id=at.clone()>
                    <div class="group-head">
                        <h3>{both(item.clone())} " " <span class="muted">{both(group.title.clone())}</span></h3>
                        {self.tools(&at, item, i, station.groups.len())}
                    </div>
                    <div class="plains">
                        {self.plain(format!("{at}.key"), "key", &group.key, self.pressed("add", &at))}
                    </div>
                    {self.text(&format!("{at}.title"), t("part.title"), None, &group.title, GROUP_TITLE)}
                    <ol class="entries" id=list.clone()>{facts.collect_view()}</ol>
                    {advice_list(&self.at(&list, None), format!("{list}-advice"))}
                    {self.add(&list, "facts")}
                </section>
            }
        };
        view! {
            <section class="panel" id="sources">
                <h2>{tr("station.sources")}</h2>
                <p class="muted">{tr("station.sources_hint")}</p>
                <ol class="entries">{sources.iter().enumerate().map(source).collect_view()}</ol>
                {advice_list(&self.at("sources", None), "sources-advice".into())}
                {self.add("sources", "sources")}
            </section>
            <section id="groups">
                <h2>{tr("station.groups")}</h2>
                <p class="muted">{tr("station.groups_hint")}</p>
                {station.groups.iter().enumerate().map(group).collect_view()}
                {advice_list(&self.at("groups", None), "groups-advice".into())}
                {self.add("groups", "groups")}
            </section>
        }
        .into_any()
    }

    fn fact(
        &self,
        at: String,
        place: (usize, usize),
        fact: &Fact,
        sources: &[FactSource],
    ) -> AnyView {
        let note = fact.note.clone().unwrap_or_default();
        let detail = match fact.label == Localized::default() {
            true => same(""),
            false => same("{label}: {value}")
                .with("label", fact.label.clone())
                .with("value", fact.value.clone()),
        };
        let fields = view! {
            <div class="plains">
                {self.plain(format!("{at}.key"), "key", &fact.key, self.pressed("add", &at))}
                {self.source_choice(format!("{at}.source"), &fact.source, sources)}
            </div>
            {self.text(&format!("{at}.label"), t("part.label"), None, &fact.label, FACT_LABEL)}
            {self.text(&format!("{at}.value"), t("part.value"), None, &fact.value, FACT_VALUE)}
            {self.text(&format!("{at}.note"), t("part.note"), None, &note, FACT_NOTE)}
        };
        self.entry(
            at,
            t("entry.fact").with("n", place.0 + 1),
            detail,
            place,
            fields.into_any(),
        )
    }
}
