//! The content types. They live in code: a new text key is a contract change first, then a line here.

use std::{collections::BTreeMap, mem::take, sync::LazyLock};

use serde::{
    Deserialize, Deserializer, Serialize, Serializer,
    de::{Error, MapAccess, Visitor},
};
use time::Date;

use crate::{
    rich::RichText,
    validate::{META_DESCRIPTION, META_TITLE, PAGE_TITLE, Problem, Rule, problems},
};

/// Every document that has a draft; each one is edited and saved on its own.
/// `station.<id>` holds the facts of one station; `navbar`, `story_order`, `app_links` and `footer` are parts of a
/// bundle with the same name; `page.<name>` is a page of its own; the others hold texts. From the top of the landing
/// page to its end, and then the other pages.
pub const DOCUMENTS: [&str; 13] = [
    "navbar",
    "hero",
    "story_order",
    "story",
    "about",
    "facts",
    "links",
    "app_links",
    "page",
    "footer",
    "page.about",
    "page.accessibility",
    "station.BHI",
];

/// The sections of the pages of their own, from the top of each page to its end.
const SECTIONS: [(&str, [&str; 5]); 2] = [
    (
        "page.about",
        ["built", "state", "differences", "sources", "changes"],
    ),
    (
        "page.accessibility",
        ["panel", "works", "missing", "aim", "report"],
    ),
];

/// The sections of a page of its own; every other document has none.
pub fn sections(document: &str) -> &'static [&'static str] {
    let page = SECTIONS.iter().find(|(page, _)| *page == document);
    page.map_or(&[], |(_, sections)| sections)
}

/// The apps that `web` knows the address of.
pub const APPS: [&str; 4] = ["viewer", "dashboard", "api-docs", "cms"];

/// The cards of the story, each once in `story_order`.
pub const CHAPTERS: [&str; 4] = ["view", "clock", "incident", "dashboard"];

pub struct TextField {
    pub key: &'static str,
    pub document: &'static str,
    /// Longest text in characters, for Indonesian and for English.
    pub max: usize,
}

const fn text(document: &'static str, key: &'static str, max: usize) -> TextField {
    TextField { key, document, max }
}

/// All texts in the order of `SiteTexts` in the contract, which is also their order in a bundle.
pub const TEXTS: [TextField; 63] = [
    text("page", "meta.title", 60),
    text("page", "meta.description", 160),
    text("page", "meta.ogAlt", 160),
    text("hero", "hero.lede", 220),
    text("hero", "hero.title", 60),
    text("hero", "hero.primary", 24),
    text("hero", "hero.secondary", 24),
    text("hero", "hero.local", 120),
    text("hero", "hero.chip", 28),
    text("hero", "hero.caption", 320),
    text("hero", "hero.still.alt", 300),
    text("hero", "hero.pause", 20),
    text("hero", "hero.play", 20),
    text("hero", "hero.runGuide", 28),
    text("hero", "hero.and", 8),
    text("hero", "hero.source", 28),
    text("hero", "hero.onGithub", 28),
    text("story", "story.view.title", 30),
    text("story", "story.view.body", 280),
    text("story", "story.view.alt", 300),
    text("story", "story.clock.title", 30),
    text("story", "story.clock.body", 280),
    text("story", "story.clock.now", 60),
    text("story", "story.clock.modes", 90),
    text("story", "story.clock.chip.sim", 20),
    text("story", "story.clock.chip.paused", 20),
    text("story", "story.clock.chip.recording", 20),
    text("story", "story.incident.title", 30),
    text("story", "story.incident.body", 280),
    text("story", "story.incident.alt", 300),
    text("story", "story.dashboard.title", 30),
    text("story", "story.dashboard.body", 280),
    text("story", "story.dashboard.alt", 300),
    text("story", "story.clock.daylight", 110),
    text("story", "story.clock.dawn", 12),
    text("story", "story.clock.noon", 12),
    text("story", "story.clock.dusk", 12),
    text("story", "story.clock.night", 12),
    text("story", "story.dashboard.altPhone", 300),
    text("story", "story.incident.altPhone", 300),
    text("story", "story.shot.view", 30),
    text("story", "story.shot.dash", 30),
    text("about", "what.title", 40),
    text("about", "what.body", 120),
    text("about", "why.title", 40),
    text("about", "why.body", 320),
    text("about", "how.title", 40),
    text("about", "how.body", 320),
    text("page", "jump.label", 30),
    text("page", "jump.about", 30),
    text("page", "jump.facts", 30),
    text("page", "jump.links", 30),
    text("about", "architecture.title", 40),
    text("about", "architecture.intro", 500),
    text("facts", "facts.title", 40),
    text("facts", "facts.intro", 120),
    text("links", "links.title", 30),
    text("links", "links.howToRun", 28),
    text("links", "links.note", 120),
    text("links", "links.localHint", 40),
    text("page", "notFound.title", 40),
    text("page", "notFound.body", 160),
    text("page", "notFound.home", 30),
];

/// A text in both languages. A missing field is read as empty, so a draft can be incomplete.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Localized {
    pub id: String,
    pub en: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StationFacts {
    pub station_id: String,
    pub sources: Vec<FactSource>,
    pub groups: Vec<FactGroup>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FactSource {
    pub key: String,
    pub label: Localized,
    pub url: String,
    pub accessed: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FactGroup {
    pub key: String,
    pub title: Localized,
    pub facts: Vec<Fact>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Fact {
    pub key: String,
    pub label: Localized,
    pub value: Localized,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<Localized>,
}

/// A link of the navbar or the footer, or a card of an app; only a card has a description.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Link {
    pub key: String,
    pub label: Localized,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<Localized>,
    pub target: Target,
    pub visible: bool,
}

impl Default for Link {
    fn default() -> Self {
        Self {
            key: String::new(),
            label: Localized::default(),
            description: None,
            target: Target::default(),
            visible: true,
        }
    }
}

/// One of `APPS` or an address. A draft can have none or both.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Target {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Footer {
    pub note: Localized,
    pub groups: Vec<FooterGroup>,
    /// Added inside version 2 (contract 0.5.0): a bundle without it is still whole.
    #[serde(skip_serializing_if = "Profiles::is_empty")]
    pub profiles: Profiles,
}

/// `Profiles` in the contract. An empty address is not shown and not written.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Profiles {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub github_org: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub github: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub linkedin: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub threads: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub instagram: String,
}

impl Profiles {
    pub fn is_empty(&self) -> bool {
        self.entries().iter().all(|(_, address)| address.is_empty())
    }

    /// Each network with its address, in the order of the page.
    pub fn entries(&self) -> [(&'static str, &String); 5] {
        [
            ("github_org", &self.github_org),
            ("github", &self.github),
            ("linkedin", &self.linkedin),
            ("threads", &self.threads),
            ("instagram", &self.instagram),
        ]
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FooterGroup {
    pub key: String,
    pub title: Localized,
    pub links: Vec<Link>,
    pub visible: bool,
}

impl Default for FooterGroup {
    fn default() -> Self {
        Self {
            key: String::new(),
            title: Localized::default(),
            links: Vec::new(),
            visible: true,
        }
    }
}

/// `AboutPage` and `AccessibilityPage` in the contract. One that was read has every section.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SitePage {
    pub title: Localized,
    pub meta_title: Localized,
    pub meta_description: Localized,
    pub intro: RichText,
    /// By their names in `sections`.
    pub sections: BTreeMap<String, Section>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Section {
    pub title: Localized,
    pub body: RichText,
}

/// One text of a page of its own.
pub enum PageText<'a> {
    /// With its longest length in characters.
    Plain(&'a Localized, usize),
    Rich(&'a RichText),
}

impl SitePage {
    /// Every text with its path, from the top of the page to its end.
    pub fn texts(&self, document: &str) -> Vec<(String, PageText<'_>)> {
        let plain = |path: &str, text, max| (path.to_owned(), PageText::Plain(text, max));
        let mut texts = vec![
            plain("title", &self.title, PAGE_TITLE),
            plain("meta_title", &self.meta_title, META_TITLE),
            plain("meta_description", &self.meta_description, META_DESCRIPTION),
            ("intro".to_owned(), PageText::Rich(&self.intro)),
        ];
        for name in sections(document) {
            if let Some(section) = self.sections.get(*name) {
                let title = format!("sections.{name}.title");
                texts.push(plain(&title, &section.title, PAGE_TITLE));
                let body = PageText::Rich(&section.body);
                texts.push((format!("sections.{name}.body"), body));
            }
        }
        texts
    }

    /// Adds the missing sections of `document` as empty ones. `None` when it is no page, or has no such section.
    fn whole(mut self, document: &str) -> Option<Self> {
        let known = sections(document);
        for name in known {
            self.sections.entry((*name).into()).or_default();
        }
        (!known.is_empty() && self.sections.len() == known.len()).then_some(self)
    }
}

/// The section and the part of a path in `SitePage::texts`: "built" and "title", or no section and "intro".
pub fn split_section(path: &str) -> (Option<&str>, &str) {
    let in_section = path.strip_prefix("sections.");
    match in_section.and_then(|rest| rest.split_once('.')) {
        Some((section, part)) => (Some(section), part),
        None => (None, path),
    }
}

/// The texts of the pages in `web`, which it shows for as long as a release has no other: a copy of its
/// `src/content/pages.json`.
static OF_WEB: LazyLock<BTreeMap<String, SitePage>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../seed/pages.json")).expect("a test reads the pages")
});

/// Texts by key. Reading rejects unknown and repeated keys; writing uses the order of `TEXTS`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Texts(pub BTreeMap<&'static str, Localized>);

impl Serialize for Texts {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(
            TEXTS
                .iter()
                .filter_map(|field| self.0.get_key_value(field.key)),
        )
    }
}

impl<'de> Deserialize<'de> for Texts {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Entries;
        impl<'de> Visitor<'de> for Entries {
            type Value = Texts;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("texts by key")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Texts, A::Error> {
                let mut texts = BTreeMap::new();
                while let Some(key) = map.next_key::<String>()? {
                    let field = TEXTS
                        .iter()
                        .find(|field| field.key == key)
                        .ok_or_else(|| A::Error::custom(format!("unknown text key {key:?}")))?;
                    if texts.insert(field.key, map.next_value()?).is_some() {
                        return Err(A::Error::custom(format!("text key {key:?} appears twice")));
                    }
                }
                Ok(Texts(texts))
            }
        }
        deserializer.deserialize_map(Entries)
    }
}

/// The content of one document.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Body {
    Texts(Texts),
    /// The navbar, or the cards of the apps.
    Links(Vec<Link>),
    /// The chapters of the story.
    Order(Vec<String>),
    Footer(Footer),
    Page(SitePage),
    Station(StationFacts),
}

impl Body {
    /// Checks the shape only: a draft may be incomplete, but it holds nothing that its document does not know.
    pub fn parse(document: &str, json: &str) -> Result<Self, Problem> {
        let shape = |message: String| Problem {
            document: document.into(),
            key: String::new(),
            language: None,
            rule: Rule::Shape(message),
        };
        if !DOCUMENTS.contains(&document) {
            return Err(shape("there is no such document".into()));
        }
        if let Some(station) = document.strip_prefix("station.") {
            let facts: StationFacts =
                serde_json::from_str(json).map_err(|e| shape(e.to_string()))?;
            if facts.station_id != station {
                return Err(shape(format!("station_id must be {station:?}")));
            }
            return Ok(Self::Station(facts));
        }
        let body = match document {
            "navbar" | "app_links" => serde_json::from_str(json).map(Self::Links),
            "story_order" => serde_json::from_str(json).map(Self::Order),
            "footer" => serde_json::from_str(json).map(Self::Footer),
            page if page.starts_with("page.") => {
                let page: SitePage =
                    serde_json::from_str(json).map_err(|e| shape(e.to_string()))?;
                // So `store` writes one that says the same as `web`. A form always has the sections.
                if page == SitePage::default() {
                    return Ok(Self::empty(document));
                }
                let page = page.whole(document);
                return page
                    .map(Self::Page)
                    .ok_or_else(|| shape("there is no such section".into()));
            }
            _ => serde_json::from_str(json).map(Self::Texts),
        };
        let body = body.map_err(|e| shape(e.to_string()))?;
        let Self::Texts(texts) = &body else {
            return Ok(body);
        };
        for field in TEXTS.iter().filter(|field| field.document != document) {
            if texts.0.contains_key(field.key) {
                return Err(shape(format!(
                    "{} belongs to {}",
                    field.key, field.document
                )));
            }
        }
        Ok(body)
    }

    /// What a document holds before its first save. A page has the texts that `web` shows.
    pub fn empty(document: &str) -> Self {
        let page = document.strip_prefix("page.");
        if let Some(page) = page.and_then(|name| OF_WEB.get(name)) {
            return Self::Page(page.clone());
        }
        match document {
            "navbar" | "app_links" => Self::Links(Vec::new()),
            "story_order" => Self::Order(CHAPTERS.map(String::from).into()),
            "footer" => Self::Footer(Footer::default()),
            _ => match document.strip_prefix("station.") {
                Some(station) => Self::Station(StationFacts {
                    station_id: station.into(),
                    ..Default::default()
                }),
                None => Self::Texts(Texts::default()),
            },
        }
    }
}

/// `Bundle` in the contract: everything that `web` takes from the cms.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    schema_version: u32,
    texts: Texts,
    navbar: Vec<Link>,
    story_order: Vec<String>,
    app_links: Vec<Link>,
    footer: Footer,
    /// Added inside version 2 (contract 0.7.0): only the pages that have other texts than `web` itself, by their names
    /// after `page.`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pages: BTreeMap<String, SitePage>,
    facts: Vec<StationFacts>,
}

/// Of a bundle, and so of the documents that make one.
pub const SCHEMA_VERSION: u32 = 2;

/// Validates all documents and joins them into the exact bytes of a release, or returns every problem.
/// Indented and with a final newline, because the same bytes become a file in git.
pub fn to_bundle(documents: &[(&'static str, Body)], today: Date) -> Result<Vec<u8>, Vec<Problem>> {
    let mut found = Vec::new();
    let mut bundle = Bundle {
        schema_version: SCHEMA_VERSION,
        texts: Texts::default(),
        navbar: Vec::new(),
        story_order: Vec::new(),
        app_links: Vec::new(),
        footer: Footer::default(),
        pages: BTreeMap::new(),
        facts: Vec::new(),
    };
    for (document, body) in documents {
        found.extend(problems(document, body, today));
        match body.clone() {
            Body::Texts(texts) => bundle.texts.0.extend(texts.0),
            Body::Links(links) if *document == "navbar" => bundle.navbar = links,
            Body::Links(links) => bundle.app_links = links,
            Body::Order(chapters) => bundle.story_order = chapters,
            Body::Footer(footer) => bundle.footer = footer,
            Body::Page(page) => {
                let name = document.trim_start_matches("page.");
                if *body != Body::empty(document) {
                    bundle.pages.insert(name.into(), page);
                }
            }
            Body::Station(facts) => bundle.facts.push(facts),
        }
    }
    if !found.is_empty() {
        return Err(found);
    }
    let mut bytes = serde_json::to_vec_pretty(&bundle).expect("a bundle has only string keys");
    bytes.push(b'\n');
    Ok(bytes)
}

/// Splits a bundle into all documents. Checks the shape, not the rules.
pub fn from_bundle(json: &[u8]) -> Result<Vec<(&'static str, Body)>, String> {
    let Bundle {
        schema_version,
        mut texts,
        mut navbar,
        mut story_order,
        mut app_links,
        mut footer,
        pages,
        mut facts,
    } = serde_json::from_slice(json).map_err(|e| format!("the bundle is not valid: {e}"))?;
    if schema_version != SCHEMA_VERSION {
        return Err(format!("schema_version must be {SCHEMA_VERSION}"));
    }
    let page = |(name, page): (String, SitePage)| {
        let document = format!("page.{name}");
        let page = page.whole(&document);
        page.map(|page| (document, page))
            .ok_or_else(|| format!("page {name:?} or one of its sections is unknown"))
    };
    let mut pages: BTreeMap<_, _> = pages.into_iter().map(page).collect::<Result<_, _>>()?;
    let documents = DOCUMENTS
        .iter()
        .map(|&document| {
            let body = match document {
                "navbar" => Body::Links(take(&mut navbar)),
                "story_order" => Body::Order(take(&mut story_order)),
                "app_links" => Body::Links(take(&mut app_links)),
                "footer" => Body::Footer(take(&mut footer)),
                page if page.starts_with("page.") => {
                    let page = pages.remove(page).map(Body::Page);
                    page.unwrap_or_else(|| Body::empty(document))
                }
                _ => match document.strip_prefix("station.") {
                    Some(station) => facts
                        .iter()
                        .position(|entry| entry.station_id == station)
                        .map_or_else(
                            || Body::empty(document),
                            |index| Body::Station(facts.remove(index)),
                        ),
                    None => Body::Texts(Texts(
                        TEXTS
                            .iter()
                            .filter(|field| field.document == document)
                            .filter_map(|field| texts.0.remove_entry(field.key))
                            .collect(),
                    )),
                },
            };
            (document, body)
        })
        .collect();
    match facts.first() {
        None => Ok(documents),
        Some(entry) => Err(format!(
            "station {:?} is unknown or appears twice",
            entry.station_id
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rich::{read, write};

    #[test]
    fn every_text_belongs_to_a_document() {
        for document in DOCUMENTS {
            let has_texts = TEXTS.iter().any(|f| f.document == document);
            let empty = Body::empty(document);
            assert_eq!(has_texts, matches!(empty, Body::Texts(_)), "{document}");
            let is_page = matches!(empty, Body::Page(_));
            assert_eq!(!sections(document).is_empty(), is_page, "{document}");
        }
        assert!(TEXTS.iter().all(|f| DOCUMENTS.contains(&f.document)));
    }

    #[test]
    fn a_draft_may_be_incomplete_but_not_of_another_shape() {
        for (document, json) in [
            ("hero", "{}"),
            ("hero", r#"{"hero.title":{"id":"Judul"}}"#),
            ("station.BHI", r#"{"station_id":"BHI"}"#),
            (
                "station.BHI",
                r#"{"station_id":"BHI","groups":[{"facts":[{}]}]}"#,
            ),
            ("navbar", "[{}]"),
            ("app_links", r#"[{"target":{"app":"x","href":"y"}}]"#),
            ("story_order", "[]"),
            ("footer", r#"{"groups":[{"links":[{}]}]}"#),
            ("page.about", r#"{"sections":{"built":{}}}"#),
        ] {
            assert!(Body::parse(document, json).is_ok(), "{json}");
        }
        for (document, json, message) in [
            ("nope", "{}", "no such document"),
            ("station.DKA", "{}", "no such document"),
            ("hero", "[]", "texts by key"),
            ("hero", r#"{"hero.nope":{}}"#, "unknown text key"),
            ("hero", r#"{"what.title":{}}"#, "belongs to about"),
            ("hero", r#"{"hero.title":"x"}"#, "invalid type"),
            ("hero", r#"{"hero.title":{"fr":"x"}}"#, "unknown field"),
            (
                "hero",
                r#"{"hero.title":{},"hero.title":{}}"#,
                "appears twice",
            ),
            ("station.BHI", "{}", "station_id"),
            (
                "station.BHI",
                r#"{"station_id":"BHI","x":1}"#,
                "unknown field",
            ),
            ("navbar", "{}", "expected a sequence"),
            ("navbar", r#"[{"url":"/"}]"#, "unknown field"),
            ("app_links", r#"[{"target":"viewer"}]"#, "invalid type"),
            ("story_order", r#"[1]"#, "invalid type"),
            ("footer", r#"{"links":[]}"#, "unknown field"),
            (
                "page.about",
                r#"{"sections":{"panel":{}}}"#,
                "no such section",
            ),
            (
                "page.about",
                r#"{"intro":{"id":"x"}}"#,
                "expected a sequence",
            ),
        ] {
            let problem = Body::parse(document, json).unwrap_err().to_string();
            assert!(problem.contains(message), "{json}: {problem}");
        }
    }

    #[test]
    fn the_seed_keeps_its_bytes() {
        let seed = include_bytes!("../seed/bundle.json");
        let documents = from_bundle(seed).unwrap();
        assert!(documents.iter().map(|(d, _)| *d).eq(DOCUMENTS));
        assert!(to_bundle(&documents, crate::validate::today()).unwrap() == seed);
    }

    /// What the editor makes of the texts of `web` is the same text, and they break no rule.
    #[test]
    fn the_pages_of_web_survive_the_form() {
        for (document, _) in SECTIONS {
            let body = Body::empty(document);
            assert_eq!(problems(document, &body, crate::validate::today()), []);
            let Body::Page(page) = &body else {
                panic!("a page")
            };
            for (path, text) in page.texts(document) {
                if let PageText::Rich(RichText { id, en }) = text {
                    for blocks in [id, en] {
                        assert_eq!(read(&write(blocks)), *blocks, "{document} {path}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_bundle_has_only_the_pages_that_somebody_changed() {
        let mut documents = from_bundle(include_bytes!("../seed/bundle.json")).unwrap();
        let day = crate::validate::today();
        for (document, body) in &mut documents {
            if let (Body::Page(page), "page.about") = (body, *document) {
                page.title.en = "Another title".into();
            }
        }
        let bytes = to_bundle(&documents, day).unwrap();
        let bundle: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let pages = bundle["pages"].as_object().unwrap();
        assert_eq!(pages.keys().collect::<Vec<_>>(), ["about"]);
        assert_eq!(pages["about"]["title"]["en"], "Another title");
        assert!(from_bundle(&bytes).unwrap() == documents);

        for (page, sections) in [("about", r#"{"panel":{}}"#), ("other", "{}")] {
            let mut bundle = bundle.clone();
            let sections: serde_json::Value = serde_json::from_str(sections).unwrap();
            bundle["pages"] = serde_json::json!({ page: { "sections": sections } });
            let error = from_bundle(bundle.to_string().as_bytes()).unwrap_err();
            assert!(error.contains("unknown"), "{error}");
        }
    }

    #[test]
    fn a_bundle_has_every_part_and_known_stations_once() {
        let bundle = |version: u32, facts: &str| {
            format!(
                r#"{{"schema_version":{version},"texts":{{}},"navbar":[],"story_order":[],"app_links":[],"footer":{{}},"facts":{facts}}}"#
            )
        };
        assert!(from_bundle(bundle(2, "[]").as_bytes()).is_ok());
        for (json, message) in [
            (bundle(1, "[]"), "schema_version"),
            (bundle(3, "[]"), "schema_version"),
            (bundle(2, r#"[{"station_id":"DKA"}]"#), "DKA"),
            (
                bundle(2, r#"[{"station_id":"BHI"},{"station_id":"BHI"}]"#),
                "twice",
            ),
            (bundle(2, "[]").replace(r#""navbar":[],"#, ""), "navbar"),
            (bundle(2, "[]").replace(r#""footer":{},"#, ""), "footer"),
        ] {
            let error = from_bundle(json.as_bytes()).unwrap_err();
            assert!(error.contains(message), "{error}");
        }
    }
}
