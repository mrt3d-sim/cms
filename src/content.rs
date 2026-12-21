//! The content types. They live in code: a new text key is a contract change first, then a line here.

use std::{collections::BTreeMap, mem::take};

use serde::{
    Deserialize, Deserializer, Serialize, Serializer,
    de::{Error, MapAccess, Visitor},
};
use time::Date;

use crate::validate::{Problem, Rule, problems};

/// Every document that has a draft; each one is edited and saved on its own.
/// `station.<id>` holds the facts of one station; `navbar`, `story_order`, `app_links` and `footer` are parts of a
/// bundle with the same name; the others hold texts. From the top of the landing page to its end.
pub const DOCUMENTS: [&str; 11] = [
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
    "station.BHI",
];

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

    /// What a document holds before its first save.
    pub fn empty(document: &str) -> Self {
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

/// `Bundle` in the contract: everything the landing page takes from the cms.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    schema_version: u32,
    texts: Texts,
    navbar: Vec<Link>,
    story_order: Vec<String>,
    app_links: Vec<Link>,
    footer: Footer,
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
        mut facts,
    } = serde_json::from_slice(json).map_err(|e| format!("the bundle is not valid: {e}"))?;
    if schema_version != SCHEMA_VERSION {
        return Err(format!("schema_version must be {SCHEMA_VERSION}"));
    }
    let documents = DOCUMENTS
        .iter()
        .map(|&document| {
            let body = match document {
                "navbar" => Body::Links(take(&mut navbar)),
                "story_order" => Body::Order(take(&mut story_order)),
                "app_links" => Body::Links(take(&mut app_links)),
                "footer" => Body::Footer(take(&mut footer)),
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

    #[test]
    fn every_text_belongs_to_a_document() {
        for document in DOCUMENTS {
            let has_texts = TEXTS.iter().any(|f| f.document == document);
            let is_texts = matches!(Body::empty(document), Body::Texts(_));
            assert_eq!(has_texts, is_texts, "{document}");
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
