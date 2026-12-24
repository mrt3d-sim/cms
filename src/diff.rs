//! What differs between two versions of a document, field by field. Pure.
//!
//! Entries of a list are compared by their key, not by their place, so moving one does not show up as a change of
//! every entry after it. The order itself is a field.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    content::{Body, Footer, Link, Localized, PageText, StationFacts, TEXTS},
    rich::Row,
    validate::is_key,
};

#[derive(Debug, PartialEq)]
pub struct Change {
    /// A text key, or a path by keys such as `facts.entrances.value`, or `facts` for the order.
    pub field: String,
    /// `id` or `en`; `None` for a field without a language.
    pub language: Option<&'static str>,
    /// `None`: the field does not exist on this side.
    pub old: Option<String>,
    pub new: Option<String>,
}

type Field = (String, Option<&'static str>);

/// The changes in the order of `new`, and then what only `old` has.
pub fn diff(document: &str, old: &Body, new: &Body) -> Vec<Change> {
    let new = fields(document, new);
    let mut old: Vec<_> = fields(document, old);
    let mut old_values: BTreeMap<Field, String> = old.iter().cloned().collect();
    let mut changes = Vec::new();
    for (field, value) in new {
        let before = old_values.remove(&field);
        if before.as_ref() != Some(&value) {
            changes.push(Change {
                field: field.0,
                language: field.1,
                old: before,
                new: Some(value),
            });
        }
    }
    old.retain(|(field, _)| old_values.contains_key(field));
    changes.extend(old.into_iter().map(|((field, language), value)| Change {
        field,
        language,
        old: Some(value),
        new: None,
    }));
    changes
}

/// Which rows of a formatted text differ from the other side, for each side. What both have in the same order does not, so
/// of two items that change places one has a mark.
pub fn changed_rows(old: &[Row], new: &[Row]) -> [Vec<bool>; 2] {
    let is_same = |(a, b): &(&Row, &Row)| a == b;
    let start = old.iter().zip(new).take_while(is_same).count();
    let (a, b) = (&old[start..], &new[start..]);
    let ends = a.iter().rev().zip(b.iter().rev());
    let end = ends.take_while(is_same).count();
    let (a, b) = (&a[..a.len() - end], &b[..b.len() - end]);
    let mut changed = [vec![false; old.len()], vec![false; new.len()]];
    let width = b.len() + 1;
    let size = (a.len() + 1).saturating_mul(width);
    // shortcut: between two texts of a thousand lines each everything has a mark; compare in another way when the longest
    // text that can be published grows that far.
    if size > 1_000_000 {
        changed[0][start..start + a.len()].fill(true);
        changed[1][start..start + b.len()].fill(true);
        return changed;
    }
    // For a place in each of the two: how many rows they have in common from there on.
    let mut common = vec![0u16; size];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            let at = i * width + j;
            common[at] = match a[i] == b[j] {
                true => common[at + width + 1] + 1,
                false => common[at + width].max(common[at + 1]),
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        let at = i * width + j;
        if a[i] == b[j] {
            (i, j) = (i + 1, j + 1);
        } else if common[at + width] >= common[at + 1] {
            changed[0][start + i] = true;
            i += 1;
        } else {
            changed[1][start + j] = true;
            j += 1;
        }
    }
    changed[0][start + i..start + a.len()].fill(true);
    changed[1][start + j..start + b.len()].fill(true);
    changed
}

fn fields(document: &str, body: &Body) -> Vec<(Field, String)> {
    let mut found = Fields(Vec::new());
    match body {
        Body::Texts(texts) => {
            for field in TEXTS.iter().filter(|field| field.document == document) {
                let missing = Localized::default();
                found.text(field.key.into(), texts.0.get(field.key).unwrap_or(&missing));
            }
        }
        Body::Links(links) if document == "app_links" => found.links("cards", None, links),
        Body::Links(links) => found.links("links", None, links),
        Body::Order(chapters) => found.plain("chapters".into(), &chapters.join(", ")),
        Body::Footer(footer) => found.footer(footer),
        Body::Page(page) => {
            for (path, text) in page.texts(document) {
                match text {
                    PageText::Plain(text, _) => found.text(path, text),
                    PageText::Rich(text) => found.text(path, &text.markdown()),
                }
            }
        }
        Body::Station(station) => found.station(station),
    }
    found.0
}

struct Fields(Vec<(Field, String)>);

impl Fields {
    fn plain(&mut self, field: String, value: &str) {
        self.0.push(((field, None), value.into()));
    }

    fn text(&mut self, field: String, text: &Localized) {
        for (language, text) in [("id", &text.id), ("en", &text.en)] {
            self.0.push(((field.clone(), Some(language)), text.clone()));
        }
    }

    /// `group`: for links whose key is unique only in their group.
    fn links(&mut self, list: &str, group: Option<&str>, links: &[Link]) {
        let names = names(links.iter().map(|link| &link.key));
        let order = group.map_or(list.into(), |group| format!("groups.{group}.links"));
        self.plain(order, &names.join(", "));
        for (name, link) in names.iter().zip(links) {
            let at = match group {
                None => format!("{list}.{name}"),
                Some(group) => format!("{list}.{group}/{name}"),
            };
            self.text(format!("{at}.label"), &link.label);
            if let Some(description) = &link.description {
                self.text(format!("{at}.description"), description);
            }
            if let Some(app) = &link.target.app {
                self.plain(format!("{at}.app"), app);
            }
            if let Some(href) = &link.target.href {
                self.plain(format!("{at}.href"), href);
            }
            self.visible(&at, link.visible);
        }
    }

    fn visible(&mut self, at: &str, visible: bool) {
        self.plain(format!("{at}.visible"), if visible { "yes" } else { "no" });
    }

    fn footer(&mut self, footer: &Footer) {
        self.text("footer.note".into(), &footer.note);
        let groups = names(footer.groups.iter().map(|group| &group.key));
        self.plain("groups".into(), &groups.join(", "));
        for (name, group) in groups.iter().zip(&footer.groups) {
            self.text(format!("groups.{name}.title"), &group.title);
            self.visible(&format!("groups.{name}"), group.visible);
            self.links("links", Some(name), &group.links);
        }
        for (network, address) in footer.profiles.entries() {
            if !address.is_empty() {
                self.plain(format!("footer.{network}"), address);
            }
        }
    }

    fn station(&mut self, station: &StationFacts) {
        let sources = names(station.sources.iter().map(|source| &source.key));
        self.plain("sources".into(), &sources.join(", "));
        for (name, source) in sources.iter().zip(&station.sources) {
            self.text(format!("sources.{name}.label"), &source.label);
            self.plain(format!("sources.{name}.url"), &source.url);
            self.plain(format!("sources.{name}.accessed"), &source.accessed);
        }
        let groups = names(station.groups.iter().map(|group| &group.key));
        self.plain("groups".into(), &groups.join(", "));
        // A fact key is unique in the whole station.
        let facts = station.groups.iter().flat_map(|group| &group.facts);
        let mut facts = names(facts.map(|fact| &fact.key)).into_iter();
        for (name, group) in groups.iter().zip(&station.groups) {
            let facts: Vec<_> = facts.by_ref().take(group.facts.len()).collect();
            self.text(format!("groups.{name}.title"), &group.title);
            self.plain(format!("groups.{name}.facts"), &facts.join(", "));
            for (name, fact) in facts.iter().zip(&group.facts) {
                self.text(format!("facts.{name}.label"), &fact.label);
                self.text(format!("facts.{name}.value"), &fact.value);
                self.plain(format!("facts.{name}.source"), &fact.source);
                if let Some(note) = &fact.note {
                    self.text(format!("facts.{name}.note"), note);
                }
            }
        }
    }
}

/// The keys of a list. A draft can have empty and repeated ones, which get their number, and malformed ones, which get
/// quotes: so two entries never have the same name, and two lists never the same order.
fn names<'a>(keys: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut used = BTreeSet::new();
    keys.enumerate()
        .map(|(i, key)| {
            let name = match key.is_empty() || is_key(key) {
                true => key.clone(),
                false => format!("{key:?}"),
            };
            match key.is_empty() || !used.insert(key) {
                true => format!("{name}#{}", i + 1),
                false => name,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rich::{read, rows};

    /// The rows with a mark on both sides, as `old / new`.
    fn marked(old: &str, new: &str) -> String {
        let sides = [old, new].map(|text| rows(&read(text)));
        let changed = changed_rows(&sides[0], &sides[1]);
        let side = |i: usize| -> String {
            let rows = sides[i].iter().zip(&changed[i]);
            let marked = rows.filter(|(_, is_changed)| **is_changed);
            marked
                .map(|(row, _)| crate::rich::words(&row.text))
                .collect()
        };
        format!("{} / {}", side(0), side(1))
    }

    #[test]
    fn a_line_that_differs_or_moves_has_a_mark() {
        for (old, new, marks) in [
            ("a\nb", "a\nb", " / "),
            ("a\nb\nc", "a\nx\nc", "b / x"),
            ("a\nb", "a\nx\nb\ny", " / xy"),
            ("a\nb\nc", "", "abc / "),
            // The same words as another kind.
            ("a\nb", "a\n# b", "b / b"),
            ("- a\n- b", "- b\n- a", "a / a"),
            ("a\nb\nc\nd", "d\na\nb\nc", "d / d"),
            // One of two that are the same.
            ("a\nb\na", "a\nb", "a / "),
        ] {
            assert_eq!(marked(old, new), marks, "{old:?} {new:?}");
        }
        let long = "a\n".repeat(1500);
        let all = marked(&format!("x\n{long}y"), &format!("{long}z"));
        assert_eq!(all, format!("x{0}y / {0}z", "a".repeat(1500)));
    }
    use crate::content::{Fact, FactGroup, FactSource, FooterGroup, from_bundle};

    fn both(text: &str) -> Localized {
        Localized {
            id: text.into(),
            en: text.into(),
        }
    }

    fn fact(key: &str) -> Fact {
        Fact {
            key: key.into(),
            label: both(key),
            value: both("6"),
            source: "site".into(),
            note: None,
        }
    }

    fn station(groups: &[(&str, &[&str])]) -> StationFacts {
        StationFacts {
            station_id: "BHI".into(),
            sources: vec![FactSource {
                key: "site".into(),
                ..Default::default()
            }],
            groups: groups
                .iter()
                .map(|(key, facts)| FactGroup {
                    key: (*key).into(),
                    title: both(key),
                    facts: facts.iter().map(|key| fact(key)).collect(),
                })
                .collect(),
        }
    }

    /// "field language: old -> new"
    fn changes(old: &StationFacts, new: &StationFacts) -> Vec<String> {
        let side = |text: Option<String>| text.unwrap_or("none".into());
        let [old, new] = [old, new].map(|station| Body::Station(station.clone()));
        diff("station.BHI", &old, &new)
            .into_iter()
            .map(|c| {
                let language = c.language.map(|l| format!(" {l}")).unwrap_or_default();
                format!("{}{language}: {} -> {}", c.field, side(c.old), side(c.new))
            })
            .collect()
    }

    #[test]
    fn texts_differ_per_language() {
        let body = |json| Body::parse("hero", json).unwrap();
        let old = body(r#"{"hero.title":{"id":"A","en":"B"},"hero.lede":{"id":"C","en":"D"}}"#);
        let new = body(r#"{"hero.title":{"id":"A","en":"X"},"hero.lede":{"id":"C","en":"D"}}"#);
        assert_eq!(diff("hero", &old, &old), []);
        assert_eq!(
            diff("hero", &old, &new),
            [Change {
                field: "hero.title".into(),
                language: Some("en"),
                old: Some("B".into()),
                new: Some("X".into()),
            }]
        );
        // A text that was never saved is the same as an empty one.
        assert_eq!(diff("hero", &body("{}"), &body(r#"{"hero.title":{}}"#)), []);
    }

    #[test]
    fn moving_an_entry_changes_only_the_order() {
        let old = station(&[("a", &["x", "y"]), ("b", &["z"])]);
        assert_eq!(changes(&old, &old), [""; 0]);
        let new = station(&[("b", &["z"]), ("a", &["y", "x"])]);
        assert_eq!(
            changes(&old, &new),
            ["groups: a, b -> b, a", "groups.a.facts: x, y -> y, x"]
        );
    }

    #[test]
    fn added_removed_and_changed_entries() {
        let old = station(&[("a", &["x", "y"])]);
        let mut new = station(&[("a", &["x", "new"])]);
        new.groups[0].facts[0].note = Some(both("n"));
        assert_eq!(
            changes(&old, &new),
            [
                "groups.a.facts: x, y -> x, new",
                "facts.x.note id: none -> n",
                "facts.x.note en: none -> n",
                "facts.new.label id: none -> new",
                "facts.new.label en: none -> new",
                "facts.new.value id: none -> 6",
                "facts.new.value en: none -> 6",
                "facts.new.source: none -> site",
                "facts.y.label id: y -> none",
                "facts.y.label en: y -> none",
                "facts.y.value id: 6 -> none",
                "facts.y.value en: 6 -> none",
                "facts.y.source: site -> none",
            ]
        );
    }

    #[test]
    fn empty_and_repeated_keys_stay_apart() {
        let one = station(&[("a", &["", "x", "x"])]);
        let mut two = one.clone();
        two.groups[0].facts[2].source = "other".into();
        assert_eq!(changes(&one, &two), ["facts.x#3.source: site -> other"]);
    }

    /// A draft can have any text as a key.
    #[test]
    fn odd_keys_do_not_mix_up_fields() {
        let keys: [&[&str]; 7] = [
            &["", "#1"],
            &["#2", ""],
            &["x", "x", "x#2"],
            &["a, b"],
            &["a", "b"],
            &["x\"", "x\""],
            &["\"#1", ""],
        ];
        for (i, one) in keys.iter().enumerate() {
            let one = station(&[("g", one)]);
            assert_eq!(changes(&one, &one), [""; 0]);
            for other in &keys[i + 1..] {
                let other = station(&[("g", other)]);
                assert!(changes(&one, &other)[0].starts_with("groups.g.facts: "));
            }
        }
        let footer = |group: &str, link: &str| {
            let mut footer = Footer::default();
            let link = Link {
                key: link.into(),
                ..Default::default()
            };
            footer.groups.push(FooterGroup {
                key: group.into(),
                links: vec![link],
                ..Default::default()
            });
            fields("footer", &Body::Footer(footer))
        };
        let last = |fields: Vec<(Field, String)>| fields.last().unwrap().0.0.clone();
        assert_eq!(last(footer("a", "b")), "links.a/b.visible");
        assert_ne!(last(footer("a/b", "c")), last(footer("a", "b/c")));
    }

    #[test]
    fn a_mark_and_an_address_are_changes() {
        let body = |intro: &str| {
            let json = format!(r#"{{"intro":{{"id":[{{"type":"paragraph","text":[{intro}]}}]}}}}"#);
            Body::parse("page.about", &json).unwrap()
        };
        let plain = body(r#"{"text":"a"}"#);
        for (other, value) in [
            (body(r#"{"text":"a","bold":true}"#), "**a**"),
            (body(r#"{"text":"a","href":"/b"}"#), "[a](/b)"),
        ] {
            assert_eq!(
                diff("page.about", &plain, &other),
                [Change {
                    field: "intro".into(),
                    language: Some("id"),
                    old: Some("a".into()),
                    new: Some(value.into()),
                }]
            );
        }
    }

    /// Every field counts: no two different documents may look the same.
    #[test]
    fn nothing_of_the_seed_is_left_out() {
        for (document, body) in from_bundle(include_bytes!("../seed/bundle.json")).unwrap() {
            let json = serde_json::to_string(&body).unwrap();
            let texts: usize = fields(document, &body)
                .iter()
                .filter(|((_, language), _)| language.is_some())
                .count();
            assert!(texts > 0 || document == "story_order", "{document}");
            assert_eq!(texts, json.matches("\"id\":").count() * 2, "{document}");
        }
    }
}
