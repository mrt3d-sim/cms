//! Between the form of the editor and a document. The name of a field is the key of `Problem`, with `.id` or `.en`
//! for a text: `hero.title.en`, `groups[0].facts[2].value.id`.

use std::collections::HashMap;

use crate::content::{Body, Fact, FactGroup, FactSource, Localized, StationFacts, TEXTS, Texts};

/// What the form of the editor sends.
pub struct Submitted {
    pub rev: i32,
    pub body: Body,
    /// The button that was pressed, if it was not the one that saves.
    pub change: Option<String>,
}

/// `None` when a field is missing or left over: a form that did not arrive whole must not empty or drop anything.
pub fn read(document: &str, pairs: Vec<(String, String)>) -> Option<Submitted> {
    let mut form = Form(pairs.into_iter().collect());
    let rev = form.take("rev")?.parse().ok()?;
    let change = form.take("change");
    let body = match document.strip_prefix("station.") {
        Some(station) => Body::Station(form.station(station)?),
        None => {
            let fields = TEXTS.iter().filter(|field| field.document == document);
            let texts = fields.map(|field| Some((field.key, form.text(field.key)?)));
            Body::Texts(Texts(texts.collect::<Option<_>>()?))
        }
    };
    form.0.is_empty().then_some(Submitted { rev, body, change })
}

struct Form(HashMap<String, String>);

impl Form {
    fn take(&mut self, name: &str) -> Option<String> {
        // A browser sends every line break of a textarea as CRLF, which would count as two characters.
        Some(self.0.remove(name)?.replace("\r\n", "\n"))
    }

    fn text(&mut self, name: &str) -> Option<Localized> {
        Some(Localized {
            id: self.take(&format!("{name}.id"))?,
            en: self.take(&format!("{name}.en"))?,
        })
    }

    /// The entries of a list, for as long as there is a next key.
    fn list<T>(
        &mut self,
        name: &str,
        entry: impl Fn(&mut Self, &str, String) -> Option<T>,
    ) -> Option<Vec<T>> {
        let mut entries = Vec::new();
        loop {
            let at = format!("{name}[{}]", entries.len());
            match self.take(&format!("{at}.key")) {
                Some(key) => entries.push(entry(self, &at, key)?),
                None => return Some(entries),
            }
        }
    }

    fn station(&mut self, station_id: &str) -> Option<StationFacts> {
        Some(StationFacts {
            station_id: station_id.into(),
            sources: self.list("sources", |form, at, key| {
                Some(FactSource {
                    key,
                    label: form.text(&format!("{at}.label"))?,
                    url: form.take(&format!("{at}.url"))?,
                    accessed: form.take(&format!("{at}.accessed"))?,
                })
            })?,
            groups: self.list("groups", |form, at, key| {
                Some(FactGroup {
                    key,
                    title: form.text(&format!("{at}.title"))?,
                    facts: form.list(&format!("{at}.facts"), Self::fact)?,
                })
            })?,
        })
    }

    fn fact(&mut self, at: &str, key: String) -> Option<Fact> {
        let note = self.text(&format!("{at}.note"))?;
        Some(Fact {
            key,
            label: self.text(&format!("{at}.label"))?,
            value: self.text(&format!("{at}.value"))?,
            source: self.take(&format!("{at}.source"))?,
            // The note is optional, but not in one language only.
            note: (note != Localized::default()).then_some(note),
        })
    }
}

/// Does what a button of a list says: `add groups[0].facts`, `up sources[1]`, `down …`, `remove …`. Returns the place
/// that the page should show next: the entry, or the list after a removal.
pub fn change(body: &mut Body, change: &str) -> Option<String> {
    let Body::Station(station) = body else {
        return None;
    };
    let (action, at) = change.split_once(' ')?;
    if action == "add" {
        let last = match at {
            "sources" => push(&mut station.sources),
            "groups" => push(&mut station.groups),
            _ => push(facts(station, at)?),
        };
        return Some(format!("{at}[{last}]"));
    }
    let (list, i) = split_index(at)?;
    let next = match list {
        "sources" => edit(&mut station.sources, action, i),
        "groups" => edit(&mut station.groups, action, i),
        _ => edit(facts(station, list)?, action, i),
    }?;
    Some(match next {
        Some(i) => format!("{list}[{i}]"),
        None => list.into(),
    })
}

fn facts<'a>(station: &'a mut StationFacts, list: &str) -> Option<&'a mut Vec<Fact>> {
    let (groups, i) = split_index(list.strip_suffix(".facts")?)?;
    let group = station.groups.get_mut(i).filter(|_| groups == "groups");
    Some(&mut group?.facts)
}

/// "groups[0].facts[2]" is the list "groups[0].facts" and 2.
pub fn split_index(at: &str) -> Option<(&str, usize)> {
    let (list, i) = at.strip_suffix(']')?.rsplit_once('[')?;
    Some((list, i.parse().ok()?))
}

fn push<T: Default>(list: &mut Vec<T>) -> usize {
    list.push(T::default());
    list.len() - 1
}

/// The new place of the entry; `Some(None)` when it is gone and `None` when the action is not possible.
fn edit<T>(list: &mut Vec<T>, action: &str, i: usize) -> Option<Option<usize>> {
    if i >= list.len() {
        return None;
    }
    let to = match action {
        "remove" => {
            list.remove(i);
            return Some(None);
        }
        "up" => i.checked_sub(1)?,
        "down" => Some(i + 1).filter(|&to| to < list.len())?,
        _ => return None,
    };
    list.swap(i, to);
    Some(Some(to))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::from_bundle;

    fn pairs(document: &str, body: &Body) -> Vec<(String, String)> {
        let mut pairs = vec![("rev".to_owned(), "3".to_owned())];
        let mut add = |name: &str, value: &str| pairs.push((name.into(), value.into()));
        let text = |add: &mut dyn FnMut(&str, &str), name: &str, text: &Localized| {
            add(&format!("{name}.id"), &text.id);
            add(&format!("{name}.en"), &text.en);
        };
        match body {
            Body::Texts(texts) => {
                for field in TEXTS.iter().filter(|field| field.document == document) {
                    text(&mut add, field.key, &texts.0[field.key]);
                }
            }
            Body::Station(station) => {
                for (i, source) in station.sources.iter().enumerate() {
                    let at = format!("sources[{i}]");
                    add(&format!("{at}.key"), &source.key);
                    add(&format!("{at}.url"), &source.url);
                    add(&format!("{at}.accessed"), &source.accessed);
                    text(&mut add, &format!("{at}.label"), &source.label);
                }
                for (i, group) in station.groups.iter().enumerate() {
                    let at = format!("groups[{i}]");
                    add(&format!("{at}.key"), &group.key);
                    text(&mut add, &format!("{at}.title"), &group.title);
                    for (j, fact) in group.facts.iter().enumerate() {
                        let at = format!("{at}.facts[{j}]");
                        add(&format!("{at}.key"), &fact.key);
                        add(&format!("{at}.source"), &fact.source);
                        text(&mut add, &format!("{at}.label"), &fact.label);
                        text(&mut add, &format!("{at}.value"), &fact.value);
                        text(
                            &mut add,
                            &format!("{at}.note"),
                            &fact.note.clone().unwrap_or_default(),
                        );
                    }
                }
            }
        }
        pairs
    }

    #[test]
    fn a_form_gives_the_same_document_back() {
        for (document, body) in from_bundle(include_bytes!("../../seed/bundle.json")).unwrap() {
            let pairs = pairs(document, &body);
            let sent = read(document, pairs.clone()).unwrap();
            assert_eq!((sent.rev, &sent.body), (3, &body), "{document}");
            for i in 0..pairs.len() {
                let mut cut = pairs.clone();
                let (name, _) = cut.remove(i);
                assert!(read(document, cut).is_none(), "{name}");
            }
        }
    }

    #[test]
    fn a_line_break_is_one_character() {
        let body = Body::empty("facts");
        assert!(matches!(&body, Body::Texts(_)));
        let pairs = [
            "rev",
            "facts.title.id",
            "facts.title.en",
            "facts.intro.id",
            "facts.intro.en",
        ]
        .map(|name| {
            (
                name.to_owned(),
                if name == "rev" { "0" } else { "a\r\nb" }.to_owned(),
            )
        });
        let Body::Texts(texts) = read("facts", pairs.into()).unwrap().body else {
            panic!("texts")
        };
        assert_eq!(texts.0["facts.title"].id, "a\nb");
    }

    #[test]
    fn buttons_change_the_lists() {
        let mut body = Body::empty("station.BHI");
        let steps = [
            ("add sources", Some("sources[0]"), "|"),
            ("add groups", Some("groups[0]"), "|0"),
            ("add groups", Some("groups[1]"), "|0,0"),
            ("add groups[0].facts", Some("groups[0].facts[0]"), "|1,0"),
            ("add groups[0].facts", Some("groups[0].facts[1]"), "|2,0"),
            ("down groups[0]", Some("groups[1]"), "|0,2"),
            ("up groups[1]", Some("groups[0]"), "|2,0"),
            ("up groups[0]", None, "|2,0"),
            ("down groups[1]", None, "|2,0"),
            (
                "down groups[0].facts[0]",
                Some("groups[0].facts[1]"),
                "|2,0",
            ),
            ("remove groups[0].facts[1]", Some("groups[0].facts"), "|1,0"),
            ("remove groups[1]", Some("groups"), "|1"),
            ("remove groups[9]", None, "|1"),
            ("add groups[9].facts", None, "|1"),
            ("add facts", None, "|1"),
            ("drop sources[0]", None, "|1"),
            ("save", None, "|1"),
        ];
        for (action, place, facts) in steps {
            assert_eq!(change(&mut body, action).as_deref(), place, "{action}");
            let Body::Station(station) = &body else {
                panic!("a station")
            };
            let counts: Vec<_> = station
                .groups
                .iter()
                .map(|g| g.facts.len().to_string())
                .collect();
            assert_eq!(format!("|{}", counts.join(",")), facts, "{action}");
        }
        assert_eq!(change(&mut Body::empty("hero"), "add sources"), None);
    }
}
