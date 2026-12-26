//! Content of version 1 of the contract, read as content of today.
//!
//! Version 2 made lists of the app cards and the footer and added the navbar, the order of the story and a few texts.
//! The drafts were rewritten once (`store::upgrade_drafts`); revisions and releases keep their bytes and are read here
//! every time. What version 1 does not have comes from the present drafts, or from the seed where they have problems.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, from_slice, from_str, to_value};
use time::Date;

use crate::{
    content::{
        Body, DOCUMENTS, Link, Localized, SCHEMA_VERSION, StationFacts, TEXTS, Texts, from_bundle,
    },
    validate::problems,
};

pub type Documents = Vec<(&'static str, Body)>;

type OldTexts = BTreeMap<String, Localized>;

/// The apps of version 1: the start of their two text keys, and their name today.
const CARDS: [(&str, &str); 3] = [
    ("links.viewer", "viewer"),
    ("links.dashboard", "dashboard"),
    ("links.apiDocs", "api-docs"),
];

/// The texts that version 1 does not have.
const ADDED: [&str; 8] = [
    "meta.title",
    "jump.label",
    "jump.about",
    "jump.facts",
    "jump.links",
    "architecture.title",
    "architecture.intro",
    "links.localHint",
];

fn seed() -> Documents {
    from_bundle(include_bytes!("../seed/bundle.json")).expect("a test reads the seed")
}

/// Whether a bundle has an earlier version than `SCHEMA_VERSION`.
pub fn is_earlier(bundle: &[u8]) -> bool {
    #[derive(Deserialize)]
    struct Version {
        schema_version: u32,
    }
    from_slice::<Version>(bundle).is_ok_and(|bundle| bundle.schema_version < SCHEMA_VERSION)
}

/// The documents of a bundle of any version.
pub fn read_bundle(json: &[u8], present: &[(&'static str, Body)]) -> Result<Documents, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Earlier {
        #[serde(rename = "schema_version")]
        _schema_version: u32,
        texts: OldTexts,
        facts: Vec<StationFacts>,
    }
    if !is_earlier(json) {
        return from_bundle(json);
    }
    let earlier: Earlier = from_slice(json).map_err(|e| format!("the bundle is not valid: {e}"))?;
    upgrade(&earlier.texts, earlier.facts, present)
}

/// All drafts of version 1, as (document, json). `None` where nothing changed.
pub fn drafts(old: &[(String, String)]) -> Result<Vec<(&'static str, Option<Body>)>, String> {
    let (mut texts, mut facts) = (OldTexts::new(), Vec::new());
    for (document, json) in old {
        match read_old(document, json)? {
            Old::Texts(more) => texts.extend(more),
            Old::Station(station) => facts.push(station),
        }
    }
    let changed = |document: &str, body: &Body| match old.iter().find(|(d, _)| d == document) {
        Some((_, json)) => to_value(body).ok() != from_str::<Value>(json).ok(),
        // Version 1 had no pages of their own: they keep the texts of `web`.
        None => !matches!(body, Body::Page(_)),
    };
    Ok(upgrade(&texts, facts, &[])?
        .into_iter()
        .map(|(document, body)| (document, Some(body).filter(|body| changed(document, body))))
        .collect())
}

/// A stored revision: its version and its json.
pub type Stored<'a> = (i32, &'a str);

/// What a revision replaced and what it saved. A save of version 1 can be about several documents of today.
pub fn revision(
    document: &'static str,
    new: Stored,
    old: Option<Stored>,
    present: &[(&'static str, Body)],
) -> Result<(Documents, Documents), String> {
    let is_old = |(version, _): &Stored| *version < SCHEMA_VERSION as i32;
    let parse = |json: &str| Body::parse(document, json).map_err(|e| e.to_string());
    if !is_old(&new) {
        let before = match old {
            None => Body::empty(document),
            Some(old) if !is_old(&old) => parse(old.1)?,
            // Of the same document only: the texts that moved to another one are its own first save.
            Some((_, json)) => match read_old(document, json)? {
                Old::Station(station) => Body::Station(station),
                Old::Texts(mut texts) => {
                    let fields = TEXTS.iter().filter(|field| field.document == document);
                    let texts =
                        fields.filter_map(|field| Some((field.key, texts.remove(field.key)?)));
                    Body::Texts(Texts(texts.collect()))
                }
            },
        };
        return Ok((vec![(document, before)], vec![(document, parse(new.1)?)]));
    }
    let new = read_old(document, new.1)?;
    let old = match (old, &new) {
        (Some((_, json)), _) => read_old(document, json)?,
        (None, Old::Texts(_)) => Old::Texts(OldTexts::new()),
        (None, Old::Station(station)) => Old::Station(StationFacts {
            station_id: station.station_id.clone(),
            ..Default::default()
        }),
    };
    let (mut old, mut new) = (old, new);
    if let (Old::Texts(old), Old::Texts(new)) = (&mut old, &mut new) {
        // A text that only one side has was empty on the other, not what the drafts have now.
        for key in old.keys().chain(new.keys()).cloned().collect::<Vec<_>>() {
            old.entry(key.clone()).or_default();
            new.entry(key).or_default();
        }
    }
    Ok((whole(old, present)?, whole(new, present)?))
}

enum Old {
    Texts(OldTexts),
    Station(StationFacts),
}

fn read_old(document: &str, json: &str) -> Result<Old, String> {
    let read = match document.starts_with("station.") {
        true => from_str(json).map(Old::Station),
        false => from_str(json).map(Old::Texts),
    };
    read.map_err(|e| format!("{document}: {e}"))
}

fn whole(old: Old, present: &[(&'static str, Body)]) -> Result<Documents, String> {
    match old {
        Old::Texts(texts) => upgrade(&texts, Vec::new(), present),
        Old::Station(facts) => upgrade(&OldTexts::new(), vec![facts], present),
    }
}

fn upgrade(
    texts: &OldTexts,
    mut facts: Vec<StationFacts>,
    present: &[(&'static str, Body)],
) -> Result<Documents, String> {
    let cards = CARDS
        .iter()
        .flat_map(|(card, _)| [format!("{card}.name"), format!("{card}.desc")]);
    let removed: Vec<_> = cards.chain(["footer.note".into()]).collect();
    for key in texts.keys() {
        let known = TEXTS.iter().any(|field| field.key == key) && !ADDED.contains(&key.as_str());
        if !known && !removed.contains(key) {
            return Err(format!("unknown text key {key:?}"));
        }
    }
    let seed = seed();
    let documents = DOCUMENTS.iter().zip(&seed).map(|(&document, (_, seed))| {
        let now = present.iter().find(|(d, _)| *d == document);
        // Nothing here has a date, so any day will do.
        let wrong = now.map(|(_, body)| problems(document, body, Date::MIN));
        let now = now.map(|(_, body)| body);
        let body = match seed {
            Body::Texts(seed) => {
                let text = |key: &'static str| match texts.get(key) {
                    None if ADDED.contains(&key) => match (now, &wrong) {
                        (Some(Body::Texts(now)), Some(wrong))
                            if wrong.iter().all(|problem| problem.key != key) =>
                        {
                            now.0.get(key)
                        }
                        _ => seed.0.get(key),
                    },
                    text => text,
                };
                let fields = TEXTS.iter().filter(|field| field.document == document);
                let texts = fields.filter_map(|field| Some((field.key, text(field.key)?.clone())));
                Body::Texts(Texts(texts.collect()))
            }
            Body::Station(station) => {
                let place = facts
                    .iter()
                    .position(|f| f.station_id == station.station_id);
                place.map_or_else(|| Body::empty(document), |i| Body::Station(facts.remove(i)))
            }
            // Version 1 had none, so `web` showed its own, as with a bundle of version 2 without pages.
            Body::Page(_) => seed.clone(),
            seed => {
                let is_complete = wrong.is_some_and(|wrong| wrong.is_empty());
                let base = now.filter(|_| is_complete).unwrap_or(seed);
                with_names(document, base.clone(), seed, texts)
            }
        };
        (document, body)
    });
    let documents = documents.collect();
    match facts.first() {
        None => Ok(documents),
        Some(entry) => Err(format!(
            "station {:?} is unknown or appears twice",
            entry.station_id
        )),
    }
}

/// Version 1 used the name of an app for its card and for its links in the header and the footer.
fn with_names(document: &str, mut body: Body, seed: &Body, texts: &OldTexts) -> Body {
    let is_of = |link: &Link, app: &str| link.target.app.as_deref() == Some(app);
    if let (Body::Links(links), Body::Links(seed), "app_links") = (&mut body, seed, document) {
        for (card, app) in CARDS {
            let has_text = texts.contains_key(&format!("{card}.desc"));
            if has_text && !links.iter().any(|link| is_of(link, app)) {
                links.extend(seed.iter().find(|link| is_of(link, app)).cloned());
            }
        }
    }
    let links: Vec<&mut Link> = match &mut body {
        Body::Links(links) => links.iter_mut().collect(),
        Body::Footer(footer) => {
            if let Some(note) = texts.get("footer.note") {
                footer.note = note.clone();
            }
            let groups = footer.groups.iter_mut();
            groups.flat_map(|group| &mut group.links).collect()
        }
        _ => Vec::new(),
    };
    for link in links {
        let Some((card, _)) = CARDS.iter().find(|(_, app)| is_of(link, app)) else {
            continue;
        };
        if let Some(name) = texts.get(&format!("{card}.name")) {
            link.label = name.clone();
        }
        if let (Some(description), Some(text)) =
            (&mut link.description, texts.get(&format!("{card}.desc")))
        {
            *description = text.clone();
        }
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{content::to_bundle, diff::diff, validate::today};

    const OLD: &[u8] = include_bytes!("../tests/fixtures/bundle-v1.json");

    fn body<'a>(documents: &'a [(&'static str, Body)], document: &str) -> &'a Body {
        &documents.iter().find(|(d, _)| *d == document).unwrap().1
    }

    fn changes(old: &Documents, new: &Documents) -> Vec<String> {
        old.iter()
            .zip(new)
            .flat_map(|((document, old), (_, new))| diff(document, old, new))
            .map(|change| change.field)
            .collect()
    }

    fn with(changes: &[(&str, &str)]) -> Vec<u8> {
        let mut old: Value = from_slice(OLD).unwrap();
        for (key, text) in changes {
            old["texts"][key]["id"] = (*text).into();
        }
        old.to_string().into_bytes()
    }

    #[test]
    fn the_old_seed_becomes_the_new_one() {
        assert!(is_earlier(OLD) && !is_earlier(include_bytes!("../seed/bundle.json")));
        let new = read_bundle(OLD, &[]).unwrap();
        // What the new seed itself words in another way.
        let mut differs = changes(&new, &seed());
        differs.dedup();
        assert_eq!(
            differs,
            [
                "hero.lede",
                "hero.title",
                "hero.caption",
                "hero.still.alt",
                "hero.runGuide",
                "story.clock.body",
                "story.clock.modes",
                "story.clock.chip.recording",
                "story.dashboard.body",
                "story.dashboard.alt",
                "story.incident.altPhone",
                "what.body",
                "how.body",
                "links.note",
                "cards.dashboard.description",
                "meta.ogAlt",
                "footer.note",
                "sources.station.accessed",
                "sources.business.accessed",
            ]
        );
        assert!(to_bundle(&new, today()).is_ok());
    }

    #[test]
    fn edited_texts_move_to_their_new_place() {
        let edited = with(&[
            ("links.viewer.desc", "Deskripsi"),
            ("links.viewer.name", "Nama"),
            ("footer.note", "Kaki"),
        ]);
        let plain = read_bundle(OLD, &[]).unwrap();
        assert_eq!(
            changes(&plain, &read_bundle(&edited, &[]).unwrap()),
            [
                "links.viewer.label",
                "cards.viewer.label",
                "cards.viewer.description",
                "footer.note",
                "links.apps/viewer.label",
            ]
        );
    }

    #[test]
    fn what_version_1_lacks_comes_from_the_drafts_or_from_the_seed() {
        let mut drafts = seed();
        for (document, body) in &mut drafts {
            match body {
                Body::Texts(texts) if *document == "page" => {
                    texts.0.get_mut("meta.title").unwrap().id = "Judul".into();
                    texts.0.get_mut("jump.label").unwrap().id = String::new();
                    texts.0.get_mut("notFound.title").unwrap().id = "Hilang".into();
                }
                Body::Links(links) if *document == "navbar" => {
                    links.truncate(1);
                    links[0].label.id = "Baru".into();
                }
                Body::Links(cards) => cards.retain(|card| card.key != "viewer"),
                Body::Order(chapters) => chapters.reverse(),
                Body::Footer(footer) => footer.groups[0].links.clear(),
                Body::Page(page) => page.title.id = "Judul".into(),
                _ => {}
            }
        }
        let new = read_bundle(OLD, &drafts).unwrap();
        let mut differs = changes(&read_bundle(OLD, &[]).unwrap(), &new);
        differs.sort();
        differs.dedup();
        let order = ["cards", "chapters", "links"];
        assert_eq!(
            differs
                .iter()
                .filter(|d| order.contains(&d.as_str()))
                .count(),
            3
        );
        let Body::Links(links) = body(&new, "navbar") else {
            panic!("links")
        };
        assert_eq!(
            (links.len(), links[0].label.id.as_str()),
            (1, "Tampilan 3D")
        );
        let Body::Texts(page) = body(&new, "page") else {
            panic!("texts")
        };
        assert_eq!(page.0["meta.title"].id, "Judul");
        assert_eq!(page.0["jump.label"].id, "Di halaman ini");
        assert_ne!(page.0["notFound.title"].id, "Hilang");
        // Restoring an old release publishes no page that somebody is still writing.
        assert_eq!(body(&new, "page.about"), &Body::empty("page.about"));
        let seed = seed();
        // An incomplete footer is not taken over, and a card that version 1 has is there again; the note is of version 1.
        let (Body::Footer(footer), Body::Footer(seed)) =
            (body(&new, "footer"), body(&seed, "footer"))
        else {
            panic!("footers")
        };
        assert_eq!(
            (&footer.groups, &footer.profiles),
            (&seed.groups, &seed.profiles)
        );
        assert!(to_bundle(&new, today()).is_ok());
    }

    #[test]
    fn a_text_that_was_empty_stays_empty() {
        let new = read_bundle(&with(&[("links.viewer.desc", ""), ("hero.title", "")]), &[]);
        let problems = to_bundle(&new.unwrap(), today()).unwrap_err();
        let keys: Vec<_> = problems.iter().map(|p| p.key.as_str()).collect();
        assert_eq!(keys, ["hero.title", "cards[0].description"]);
    }

    #[test]
    fn unknown_parts_are_refused() {
        for (key, message) in [
            ("meta.title", "unknown text key"),
            ("x", "unknown text key"),
        ] {
            let error = read_bundle(&with(&[(key, "x")]), &[]).err().unwrap();
            assert!(error.contains(message), "{error}");
        }
        for json in [
            r#"{"schema_version":1,"texts":{}}"#,
            r#"{"schema_version":1,"texts":{},"facts":[{"station_id":"DKA"}]}"#,
            r#"{"schema_version":1,"texts":{},"facts":[],"navbar":[]}"#,
            r#"{"schema_version":3,"texts":{},"facts":[]}"#,
            "[]",
        ] {
            assert!(read_bundle(json.as_bytes(), &[]).is_err(), "{json}");
        }
    }

    #[test]
    fn revisions_of_both_versions() {
        let now = seed();
        let fields = |document, new, old| {
            let (old, new) = revision(document, new, old, &now).unwrap();
            changes(&old, &new)
        };
        let old = r#"{"links.viewer.name":{"id":"A","en":"B"},"links.title":{"id":"C","en":"D"}}"#;
        let new = r#"{"links.viewer.name":{"id":"X","en":"B"},"links.title":{"id":"C","en":"D"}}"#;
        assert_eq!(
            fields("links", (1, new), Some((1, old))),
            [
                "links.viewer.label",
                "cards.viewer.label",
                "links.apps/viewer.label"
            ]
        );
        assert_eq!(fields("links", (1, old), None).len(), 8);
        // The save that made version 2 of it only added the new text.
        let today = r#"{"links.title":{"id":"C","en":"D"},"links.localHint":{"id":"E","en":"F"}}"#;
        assert_eq!(
            fields("links", (2, today), Some((1, old))),
            ["links.localHint"; 2]
        );
        let later = today.replace("\"C\"", "\"Z\"");
        assert_eq!(
            fields("links", (2, &later), Some((2, today))),
            ["links.title"]
        );
        assert_eq!(
            fields("story_order", (2, r#"["clock"]"#), None),
            ["chapters"]
        );
        let station = r#"{"station_id":"BHI","sources":[{"key":"a"}]}"#;
        assert_eq!(fields("station.BHI", (1, station), None).len(), 5);
        assert!(revision("hero", (1, "[]"), None, &now).is_err());
    }
}
