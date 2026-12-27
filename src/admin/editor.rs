//! The page with the form of one document.

use axum::{http::StatusCode, response::Response};
use leptos::prelude::*;

use super::{
    Page,
    changes::{self, advice, name_on_page, problem_links},
    documents::{complete, index_crumb, path_of, saved_by, section_of},
    page,
    page::session_link,
    ui::{
        self, Header, Kind, button, chip, described_by, header, in_textarea, link_button, notice,
        section_head, toast,
    },
};
use crate::{
    auth::User,
    content::{
        APPS, Body, Fact, FactGroup, FactSource, Footer, FooterGroup, Link, Localized, PageText,
        SitePage, StationFacts, TEXTS, split_section,
    },
    diff::Change,
    i18n::{author, moment, same, t, tr},
    icons::{Icon, icon},
    islands::{Counter, RichField, Select, TOOLS, Unsaved, both},
    rich::{self, RichText},
    store::Revision,
    validate::{
        CARD_DESCRIPTION, FACT_LABEL, FACT_NOTE, FACT_VALUE, FOOTER_LABEL, FOOTER_NOTE,
        GROUP_TITLE, LINK_LABEL, Problem, RICH_TEXT, SOURCE_LABEL, length, problems, today,
    },
};

/// Facts whose value, source or note a decision of the owner pins: `pinned_facts` in the shared content rules, which a
/// test of `web` compares with the released values.
const PINNED: [(&str, &str, i32); 5] = [
    ("BHI", "street-concourse", 87),
    ("BHI", "concourse-platform", 87),
    ("BHI", "dimensions", 88),
    ("BHI", "concourse-depth", 89),
    ("BHI", "platform-depth", 89),
];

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
        title: title_of(draft.document),
        section: section_of(draft.document),
        user,
    };
    // Without a user the form has to be sent again, after signing in.
    let may_save = user.is_none_or(|user| user.editor(draft.document).is_some());
    page(of, move || view(draft, notice, may_save)).await
}

fn title_of(document: &str) -> Localized {
    t("editor.title").with("document", t(&format!("document.{document}")))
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
    let fields = match &body {
        Body::Texts(texts) => TEXTS
            .iter()
            .filter(|field| field.document == document)
            .map(|field| {
                let text = texts.0.get(field.key).cloned().unwrap_or_default();
                let name = name_on_page(document, field.key);
                form.text(field.key, name, Some(field.key), &text, field.max)
            })
            .collect_view()
            .into_any(),
        Body::Links(cards) if document == "app_links" => form.card_list(cards),
        Body::Links(links) => form.navbar(links),
        Body::Order(chapters) => form.story(chapters),
        Body::Footer(footer) => form.footer(footer),
        Body::Page(page) => form.page(document, page),
        Body::Station(station) => form.station(station),
    };
    let fields = match &body {
        Body::Texts(_) => view! { <div class="card texts">{fields}</div> }.into_any(),
        _ => fields,
    };
    let save = if conflict {
        t("editor.save_over")
    } else {
        t("editor.save")
    };
    let badge = view! {
        <span class="chips">
            {complete(count)}
            <Unsaved unsaved=!is_saved>{chip("warn", Icon::Edit, t("editor.unsaved"))}</Unsaved>
        </span>
    };
    let lead = view! {
        <p>{tr(&format!("where.{document}"))}</p>
        {(is_saved || conflict).then(|| view! { <p class="num">{saved_by(last.as_ref())}</p> })}
        {(!may_save).then(|| view! { <p>{tr("editor.read_only")}</p> })}
    };
    let name = t(&format!("document.{document}"));
    let head = Header {
        above: vec![index_crumb(document), (path_of(document), name)],
        title: title_of(document),
        badge: Some(badge.into_any()),
        lead: Some(lead.into_any()),
        // First in the form, so Enter in a field presses this button and none of a list.
        actions: may_save.then(|| button(Kind::Primary, None, save)),
        sticky: true,
    };
    view! {
        <form id="editor" method="post" action=format!("{}/edit", path_of(document)) autocomplete="off" novalidate>
            <input type="hidden" name="rev" value=rev />
            {header(head)}
            {notice_view(notice, document, rev, last.as_ref())}
            // The names of the rows and some advice repeat a field. Not saved, that is what somebody typed, and that is
            // never read aloud.
            <div class="parts" data-silent=(!is_saved).then_some("")>
                {summary}
                {fields}
            </div>
        </form>
    }.into_any()
}

fn notice_view(of: Notice, document: &str, rev: i32, last: Option<&Revision>) -> Option<AnyView> {
    Some(match of {
        Notice::None => return None,
        Notice::Saved => toast(t("editor.saved").with("n", rev)),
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
            let discard = t("editor.conflict.discard").with("n", rev);
            let body = view! {
                <p>{both(t("editor.conflict.body").with("n", rev))}</p>
                <div class="actions">
                    {link_button(Kind::Secondary, format!("{}/edit", path_of(document)), None, discard)}
                </div>
            };
            view! {
                {notice("crit", title, body)}
                // Half of it is what somebody typed, and that is never read aloud.
                <section class="card" id="differences" data-silent="">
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

/// One row of a list.
#[derive(Default)]
struct Row {
    at: String,
    /// Its place, and how many there are.
    place: (usize, usize),
    /// What the row shows.
    title: Localized,
    /// Beside the title.
    detail: Option<Localized>,
    /// In the names of its buttons, and in what is said when it moves.
    name: Localized,
    /// `None` for what the landing page always shows.
    visible: Option<bool>,
    may_remove: bool,
    /// `None` for a row that only moves.
    fields: Option<AnyView>,
    /// The hidden field of such a row.
    key: Option<AnyView>,
    /// A row with a list of its own inside is a card, and starts open.
    is_group: bool,
}

impl FormView {
    fn errors(&self, key: &str, language: Option<&str>) -> Vec<Localized> {
        let here = |p: &&Problem| p.key == key && p.language == language;
        let problems = self.problems.iter().filter(here);
        problems.map(|problem| advice(&problem.rule)).collect()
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
        self.text_about(name, both(label), key, value, max, None)
    }

    /// `about`: the id of a help text that is not under the field.
    fn text_about(
        &self,
        name: &str,
        label: AnyView,
        key: Option<&str>,
        value: &Localized,
        max: usize,
        about: Option<&str>,
    ) -> AnyView {
        let key = key.map(|key| view! { " " <code>{key.to_owned()}</code> });
        let language = |language: &'static str, value: &String| {
            let errors = self.errors(name, Some(language));
            let name = format!("{name}.{language}");
            let invalid = (!errors.is_empty()).then_some("true");
            let described_by = join_ids(about, described_by(&name, false, &errors));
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
                        {in_textarea(&value)}
                    </textarea>
                }
                .into_any()
            };
            let control =
                view! { <Counter max=max count=count over=t("editor.over")>{control}</Counter> };
            let label = t(&format!("lang.{language}"));
            ui::field(name, label, None, &errors, control.into_any())
        };
        view! {
            <fieldset class="text">
                <legend>{label} {key}</legend>
                <div class="pair">{language("id", &value.id)} {language("en", &value.en)}</div>
            </fieldset>
        }
        .into_any()
    }

    /// A formatted text with its two languages side by side: as Markdown, until its editor runs.
    fn rich(&self, name: &str, label: AnyView, text: &RichText) -> AnyView {
        let language = |language: &'static str, blocks: &[rich::Block], markdown: &str| {
            let errors = self.errors(name, Some(language));
            let name = format!("{name}.{language}");
            let lines: usize = markdown.lines().map(|line| length(line) / 60 + 1).sum();
            let described_by = described_by(&name, false, &errors);
            let field = view! {
                <textarea
                    class="input"
                    id=name.clone()
                    name=name.clone()
                    rows=lines.clamp(3, 30)
                    lang=language
                    aria-invalid=(!errors.is_empty()).then_some("true")
                    aria-describedby=join_ids(Some("rich-hint"), described_by.clone())
                >
                    {in_textarea(markdown)}
                </textarea>
            };
            let names = TOOLS.map(|(_, key, ..)| t(&format!("rich.{key}")));
            let control = view! {
                <RichField
                    id=name.clone()
                    lang=language.to_owned()
                    wrong=!errors.is_empty()
                    described_by=described_by
                    max=RICH_TEXT
                    count=rich::length(&rich::rows(blocks))
                    over=t("editor.over")
                    toolbar=t("rich.toolbar")
                    names=names.to_vec()
                    address=t("rich.address")
                    apply=t("rich.apply")
                    remove=t("rich.remove")
                    cancel=t("form.cancel")
                    wrong_address=t("rich.wrong_address")
                >
                    {field}
                </RichField>
            };
            let label = t(&format!("lang.{language}"));
            ui::field(name, label, None, &errors, control.into_any())
        };
        let Localized { id, en } = text.markdown();
        view! {
            <fieldset class="text">
                <legend>{label}</legend>
                <div class="pair">
                    {language("id", &text.id, &id)} {language("en", &text.en, &en)}
                </div>
            </fieldset>
        }
        .into_any()
    }

    /// The texts of the whole page, and one card for each section.
    fn page(&self, document: &str, page: &SitePage) -> AnyView {
        let field = |(path, text): &(String, PageText)| {
            let (section, part) = split_section(path);
            // Who goes from field to field does not hear the title of the section above it.
            let section = section.map(|name| {
                view! { <span class="sr-only">{tr(&format!("section.{name}"))} " — "</span> }
            });
            let label = view! { {section} {tr(&format!("part.{part}"))} }.into_any();
            match text {
                PageText::Plain(text, max) => self.text_about(path, label, None, text, *max, None),
                PageText::Rich(text) => self.rich(path, label, text),
            }
        };
        let texts = page.texts(document);
        let sections = texts.chunk_by(|(a, _), (b, _)| split_section(a).0 == split_section(b).0);
        let sections = sections.map(|texts| {
            let head = split_section(&texts[0].0).0.map(|name| {
                // What the site adds by itself.
                let hint = match name {
                    "sources" => Some(t("hint.sources")),
                    "changes" => Some(t("hint.changes")),
                    "panel" => Some(t("hint.panel")),
                    _ => None,
                };
                section_head(t(&format!("section.{name}")), hint, None)
            });
            view! {
                <section>
                    {head}
                    <div class="card texts">{texts.iter().map(field).collect_view()}</div>
                </section>
            }
        });
        view! {
            <p class="hint" id="rich-hint">{tr("hint.markdown")}</p>
            {sections.collect_view()}
        }
        .into_any()
    }

    /// A field without a language. `focus`: the page starts here.
    fn plain(&self, name: String, part: &str, value: &str, focus: bool) -> AnyView {
        let errors = self.errors(&name, None);
        let control = view! {
            <input
                class="input"
                type="text"
                inputmode=matches!(part, "url" | "href" | "github_org" | "github" | "linkedin" | "threads" | "instagram").then_some("url")
                id=name.clone()
                name=name.clone()
                value=value.to_owned()
                autofocus=focus
                spellcheck="false"
                autocapitalize="off"
                aria-invalid=(!errors.is_empty()).then_some("true")
                aria-describedby=described_by(&name, false, &errors)
            />
        };
        self.part(name, part, &errors, control.into_any())
    }

    fn accessed(&self, name: String, value: &str) -> AnyView {
        let errors = self.errors(&name, None);
        let control = ui::date_control(name.clone(), name.clone(), value.into(), true, &errors);
        self.part(name, "accessed", &errors, control)
    }

    fn part(&self, name: String, part: &str, errors: &[Localized], control: AnyView) -> AnyView {
        let label = t(&format!("part.{part}"));
        let field = ui::field(name, label, None, errors, control);
        view! { <div class="plain" data-part=part.to_owned()>{field}</div> }.into_any()
    }

    fn source_choice(
        &self,
        name: String,
        value: &str,
        sources: &[FactSource],
        about: Option<&str>,
    ) -> AnyView {
        let options = sources.iter().filter(|source| !source.key.is_empty());
        let options = options.map(|source| {
            let text = same("{key} · {label}").with("key", source.key.as_str());
            (source.key.clone(), text.with("label", source.label.clone()))
        });
        self.choice(name, "source", value, options.collect(), about)
    }

    /// One of the `options`, each with its value and its text.
    fn choice(
        &self,
        name: String,
        part: &str,
        value: &str,
        mut options: Vec<(String, Localized)>,
        about: Option<&str>,
    ) -> AnyView {
        let errors = self.errors(&name, None);
        // A value that is gone stays in the form, so that nothing changes without being asked.
        if !options.iter().any(|(option, _)| option == value) {
            let text = match value {
                "" => same("—"),
                value => same(format!("{value} (?)")),
            };
            options.insert(0, (value.to_owned(), text));
        }
        let control = view! {
            <Select
                id=name.clone()
                name=name.clone()
                value=value.to_owned()
                options=options
                wrong=!errors.is_empty()
                described_by=join_ids(about, described_by(&name, false, &errors))
            />
        };
        self.part(name, part, &errors, control.into_any())
    }

    /// A row with the one set of controls that every list with an order has.
    fn row(&self, row: Row) -> AnyView {
        let Row {
            at, name, place, ..
        } = row;
        let of_row = self.problems.iter().filter(|p| {
            let rest = p.key.strip_prefix(&at);
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
        });
        let count = of_row.count();
        let state =
            (count > 0).then(|| chip("crit", Icon::Alert, t("status.problems").with("n", count)));
        let open = row.is_group || count > 0 || self.pressed("add", &at);
        let toggle = row
            .visible
            .map(|visible| toggle(&at, visible, name.clone()));
        let tools = self.tools(&at, &name, place, row.may_remove);
        let head = view! {
            <span class="row-name">
                <b>{both(row.title)}</b>
                {row.detail.map(|detail| view! { " " <span class="muted">{both(detail)}</span> })}
                " "
                {state}
            </span>
        };
        let content = match row.fields {
            None => view! { <div class="row-head">{head}</div> }.into_any(),
            Some(fields) => view! {
                <details open=open>
                    <summary class="row-head">
                        {icon(Icon::Chevron, 16, "menu-chevron")}
                        {head}
                    </summary>
                    <div class="row-fields">{fields}</div>
                </details>
            }
            .into_any(),
        };
        view! {
            <li
                class=if row.is_group { "row card" } else { "row" }
                id=at
                data-name-id=name.id
                data-name-en=name.en
            >
                {row.key}
                <span class="handle" aria-hidden="true">{icon(Icon::Grip, 18, "")}</span>
                {content}
                <div class="row-tools">{toggle} {tools}</div>
            </li>
        }
        .into_any()
    }

    /// Up, down and remove for the entry at `at`, as buttons that send the form. A script moves the row by itself
    /// (`src/islands/rows.rs`).
    fn tools(
        &self,
        at: &str,
        item: &Localized,
        (i, count): (usize, usize),
        may_remove: bool,
    ) -> AnyView {
        let button = |action: &str, shape: Icon, name: Localized, at_end: bool| {
            view! {
                <button
                    class="icon-btn"
                    name="change"
                    value=format!("{action} {at}")
                    aria-disabled=at_end.then_some("true")
                    autofocus=self.pressed(action, at) && action != "remove"
                    data-tone=(action == "remove").then_some("crit")
                >
                    {icon(shape, 18, "")}
                    <span class="tip">{both(name)}</span>
                </button>
            }
        };
        let of_item = |name: Localized| name.with("item", item.clone());
        view! {
            {button("up", Icon::Up, of_item(t("entry.up")), i == 0)}
            {button("down", Icon::Down, of_item(t("entry.down")), i + 1 == count)}
            {may_remove.then(|| button("remove", Icon::Remove, of_item(t("entry.remove")), false))}
        }
        .into_any()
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

    /// The rows with what is wrong with their number, and the button for one more.
    fn list(&self, path: &str, rows: Vec<AnyView>, add: Option<&str>) -> AnyView {
        view! {
            <ol class="rows" id=path.to_owned()>{rows}</ol>
            {ui::advice(path, &self.errors(path, None))}
            {add.map(|name| self.add(path, name))}
        }
        .into_any()
    }

    /// A link at `at`; with `is_card`, the card of an app.
    fn link(
        &self,
        at: String,
        place: (usize, usize),
        link: &Link,
        max: usize,
        is_card: bool,
    ) -> AnyView {
        let apps = APPS.map(|app| (app.to_owned(), t(&format!("app.{app}"))));
        let apps = apps.into_iter().chain([(String::new(), t("app.other"))]);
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
            {self.text(&format!("{at}.label"), t("part.label"), None, &link.label, max)}
            {description}
            <div class="plains">
                {self.choice(format!("{at}.app"), "app", app, apps.collect(), None)}
                {self.plain(format!("{at}.href"), "href", href, false)}
                {self.plain(format!("{at}.key"), "key", &link.key, self.pressed("add", &at))}
            </div>
        };
        let kind = if is_card { "entry.card" } else { "entry.link" };
        let target = match link.target.app.as_deref() {
            Some(app) if APPS.contains(&app) => t(&format!("app.{app}")),
            _ => same(href),
        };
        self.row(Row {
            at,
            place,
            title: title_or(&link.label, kind, place.0),
            detail: (target != link.label).then_some(target),
            name: title_or(&link.label, kind, place.0),
            visible: Some(link.visible),
            may_remove: true,
            fields: Some(fields.into_any()),
            ..Default::default()
        })
    }

    fn links(&self, list: &str, links: &[Link], max: usize, is_card: bool) -> AnyView {
        let count = links.len();
        let rows = links
            .iter()
            .enumerate()
            .map(|(i, link)| self.link(format!("{list}[{i}]"), (i, count), link, max, is_card));
        let add = if is_card { "cards" } else { "links" };
        self.list(list, rows.collect(), Some(add))
    }

    fn navbar(&self, links: &[Link]) -> AnyView {
        card(
            section_head(t("entry.links"), Some(t("entry.links_hint")), None),
            self.links("links", links, LINK_LABEL, false),
        )
    }

    fn card_list(&self, cards: &[Link]) -> AnyView {
        card(
            section_head(t("entry.cards"), Some(t("entry.cards_hint")), None),
            self.links("cards", cards, LINK_LABEL, true),
        )
    }

    /// The chapters only move: each is there exactly once.
    fn story(&self, chapters: &[String]) -> AnyView {
        let rows = chapters.iter().enumerate().map(|(i, chapter)| {
            let at = format!("chapters[{i}]");
            let name = t(&format!("chapter.{chapter}"));
            let key = [(format!("{at}.key"), chapter.clone())];
            self.row(Row {
                at,
                place: (i, chapters.len()),
                title: name.clone(),
                name,
                key: Some(ui::hidden(key)),
                ..Default::default()
            })
        });
        card(
            section_head(t("entry.chapters"), Some(t("entry.chapters_hint")), None),
            self.list("chapters", rows.collect(), None),
        )
    }

    /// A group with a list of its own.
    fn group(
        &self,
        place: (usize, usize),
        (key, title): (&str, &Localized),
        visible: Option<bool>,
        list: AnyView,
    ) -> AnyView {
        let at = format!("groups[{}]", place.0);
        let fields = view! {
            {self.text(&format!("{at}.title"), t("part.title"), None, title, GROUP_TITLE)}
            <div class="plains">
                {self.plain(format!("{at}.key"), "key", key, self.pressed("add", &at))}
            </div>
            {list}
        };
        let name = title_or(title, "entry.group", place.0);
        self.row(Row {
            at,
            place,
            title: name.clone(),
            name,
            visible,
            may_remove: true,
            fields: Some(fields.into_any()),
            is_group: true,
            ..Default::default()
        })
    }

    fn footer(&self, footer: &Footer) -> AnyView {
        let group = |(i, group): (usize, &FooterGroup)| {
            let links = self.links(
                &format!("groups[{i}].links"),
                &group.links,
                FOOTER_LABEL,
                false,
            );
            self.group(
                (i, footer.groups.len()),
                (&group.key, &group.title),
                Some(group.visible),
                links,
            )
        };
        let groups = footer.groups.iter().enumerate().map(group);
        let profiles = footer.profiles.entries().into_iter();
        let profile = |(network, address): (&str, &String)| {
            self.plain(format!("footer.{network}"), network, address, false)
        };
        view! {
            <div class="card">
                {self.text("footer.note", name_on_page("footer", "footer.note"), None, &footer.note, FOOTER_NOTE)}
            </div>
            <section>
                {section_head(t("entry.profiles"), Some(t("entry.profiles_hint")), None)}
                <div class="card plains">{profiles.map(profile).collect_view()}</div>
            </section>
            <section>
                {section_head(t("entry.groups"), Some(t("entry.groups_hint")), None)}
                {self.list("groups", groups.collect(), Some("groups"))}
            </section>
        }
        .into_any()
    }

    fn station(&self, station: &StationFacts) -> AnyView {
        let sources = &station.sources;
        let source = |(i, source): (usize, &FactSource)| {
            let at = format!("sources[{i}]");
            let fields = view! {
                {self.text(&format!("{at}.label"), t("part.label"), None, &source.label, SOURCE_LABEL)}
                <div class="plains">
                    {self.plain(format!("{at}.url"), "url", &source.url, false)}
                    {self.accessed(format!("{at}.accessed"), &source.accessed)}
                    {self.plain(format!("{at}.key"), "key", &source.key, self.pressed("add", &at))}
                </div>
            };
            let name = title_or(&source.label, "entry.source", i);
            self.row(Row {
                at,
                place: (i, sources.len()),
                title: name.clone(),
                name,
                may_remove: true,
                fields: Some(fields.into_any()),
                ..Default::default()
            })
        };
        let group = |(i, group): (usize, &FactGroup)| {
            let list = format!("groups[{i}].facts");
            let facts = group.facts.iter().enumerate().map(|(j, fact)| {
                let place = (j, group.facts.len());
                self.fact(format!("{list}[{j}]"), place, fact, station)
            });
            self.group(
                (i, station.groups.len()),
                (&group.key, &group.title),
                None,
                self.list(&list, facts.collect(), Some("facts")),
            )
        };
        let groups = station.groups.iter().enumerate().map(group);
        view! {
            {card(
                section_head(t("station.sources"), Some(t("station.sources_hint")), None),
                self.list("sources", sources.iter().enumerate().map(source).collect(), Some("sources")),
            )}
            <section>
                {section_head(t("station.groups"), Some(t("station.groups_hint")), None)}
                {self.list("groups", groups.collect(), Some("groups"))}
            </section>
        }
        .into_any()
    }

    fn fact(
        &self,
        at: String,
        place: (usize, usize),
        fact: &Fact,
        station: &StationFacts,
    ) -> AnyView {
        let note = fact.note.clone().unwrap_or_default();
        let is_this = |pin: &&(&str, &str, i32)| (pin.0, pin.1) == (&station.station_id, &fact.key);
        let pin = PINNED.iter().find(is_this).map(|pin| pin.2);
        let pin_id = format!("{at}-pinned");
        let about = pin.is_some().then_some(pin_id.as_str());
        let fields = view! {
            {pin.map(|decision| {
                view! { <p class="hint" id=pin_id.clone()>{both(t("station.pinned").with("n", decision))}</p> }
            })}
            {self.text(&format!("{at}.label"), t("part.label"), None, &fact.label, FACT_LABEL)}
            {self.text_about(&format!("{at}.value"), tr("part.value"), None, &fact.value, FACT_VALUE, about)}
            {self.text_about(&format!("{at}.note"), tr("part.note"), None, &note, FACT_NOTE, about)}
            <div class="plains">
                {self.source_choice(format!("{at}.source"), &fact.source, &station.sources, about)}
                {self.plain(format!("{at}.key"), "key", &fact.key, self.pressed("add", &at))}
            </div>
        };
        let name = title_or(&fact.label, "entry.fact", place.0);
        self.row(Row {
            at,
            place,
            title: name.clone(),
            detail: Some(fact.value.clone()),
            name,
            may_remove: true,
            fields: Some(fields.into_any()),
            ..Default::default()
        })
    }
}

fn join_ids(one: Option<&str>, other: Option<String>) -> Option<String> {
    let ids: Vec<_> = one.into_iter().chain(other.as_deref()).collect();
    (!ids.is_empty()).then(|| ids.join(" "))
}

fn card(head: AnyView, content: AnyView) -> AnyView {
    view! { <section class="card">{head} {content}</section> }.into_any()
}

/// What people call a row: its label, or its number while it has none.
fn title_or(label: &Localized, kind: &str, i: usize) -> Localized {
    let number = t(kind).with("n", i + 1);
    let side = |text: &str, number: String| match text.trim() {
        "" => number,
        text => text.to_owned(),
    };
    Localized {
        id: side(&label.id, number.id),
        en: side(&label.en, number.en),
    }
}

/// Whether the landing page shows it. The hidden field is there for a box that is not ticked, which a browser does not
/// send.
fn toggle(at: &str, visible: bool, item: Localized) -> AnyView {
    let name = format!("{at}.visible");
    view! {
        <label class="switch">
            <input type="hidden" name=name.clone() value="no" />
            <input type="checkbox" role="switch" id=name.clone() name=name value="yes" checked=visible />
            <span class="sr-only">{both(t("entry.visible").with("item", item))}</span>
            <span class="switch-state" aria-hidden="true">
                <span data-for="yes">{tr("visible.yes")}</span>
                <span data-for="no">{tr("visible.no")}</span>
            </span>
        </label>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pinned_facts_are_those_of_the_shared_rules() {
        let shared = include_str!("../../tests/fixtures/content-rules.json");
        let shared: serde_json::Value = serde_json::from_str(shared).unwrap();
        let pinned = PINNED.map(|(station, key, decision)| {
            serde_json::json!({ "station": station, "key": key, "decision": decision })
        });
        assert_eq!(shared["pinned_facts"]["facts"], serde_json::json!(pinned));
    }
}
