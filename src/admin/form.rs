//! Between the form of the editor and a document. The name of a field is the key of `Problem`, with `.id` or `.en`
//! for a text: `hero.title.en`, `groups[0].facts[2].value.id`. A formatted text is Markdown in it.

use std::collections::HashMap;

use crate::{
    content::{
        Body, CHAPTERS, Fact, FactGroup, FactSource, Footer, FooterGroup, Link, Localized,
        Profiles, Section, SitePage, StationFacts, TEXTS, Target, Texts, sections,
    },
    rich::{self, RichText},
};

/// Most fields of a form: some 200 facts, each with 9.
const FIELDS: usize = 2000;

/// What the form of the editor sends.
pub struct Submitted {
    pub rev: i32,
    pub body: Body,
    /// The button that was pressed, if it was not the one that saves.
    pub change: Option<String>,
}

/// `None` when a field is missing or left over, or when there are too many: a form that did not arrive whole must not empty or drop anything.
pub fn read(document: &str, pairs: Vec<(String, String)>) -> Option<Submitted> {
    if pairs.len() > FIELDS {
        return None;
    }
    let mut form = Form(pairs.into_iter().collect());
    let rev = form.take("rev")?.parse().ok()?;
    let change = form.take("change");
    let body = match document {
        "navbar" => Body::Links(form.list("links", Form::link)?),
        "app_links" => Body::Links(form.list("cards", Form::card)?),
        "story_order" => {
            let chapters = form.list("chapters", |_, _, chapter| Some(chapter))?;
            Body::Order(Some(chapters).filter(|chapters| chapters.len() == CHAPTERS.len())?)
        }
        "footer" => Body::Footer(form.footer()?),
        page if page.starts_with("page.") => Body::Page(form.page(sections(page))?),
        _ => match document.strip_prefix("station.") {
            Some(station) => Body::Station(form.station(station)?),
            None => {
                let fields = TEXTS.iter().filter(|field| field.document == document);
                let texts = fields.map(|field| Some((field.key, form.text(field.key)?)));
                Body::Texts(Texts(texts.collect::<Option<_>>()?))
            }
        },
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

    fn rich(&mut self, name: &str) -> Option<RichText> {
        let Localized { id, en } = self.text(name)?;
        Some(RichText {
            id: rich::read(&id),
            en: rich::read(&en),
        })
    }

    fn page(&mut self, sections: &[&str]) -> Option<SitePage> {
        Some(SitePage {
            title: self.text("title")?,
            meta_title: self.text("meta_title")?,
            meta_description: self.text("meta_description")?,
            intro: self.rich("intro")?,
            sections: sections
                .iter()
                .map(|name| {
                    let section = Section {
                        title: self.text(&format!("sections.{name}.title"))?,
                        body: self.rich(&format!("sections.{name}.body"))?,
                    };
                    Some(((*name).into(), section))
                })
                .collect::<Option<_>>()?,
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

    /// The box after the hidden "no" says "yes", so a form without either did not arrive whole.
    fn visible(&mut self, at: &str) -> Option<bool> {
        match self.take(&format!("{at}.visible"))?.as_str() {
            "yes" => Some(true),
            "no" => Some(false),
            _ => None,
        }
    }

    fn link(&mut self, at: &str, key: String) -> Option<Link> {
        let mut choice = |name: &str| {
            let value = self.take(&format!("{at}.{name}"))?;
            Some(Some(value).filter(|value| !value.is_empty()))
        };
        Some(Link {
            key,
            target: Target {
                app: choice("app")?,
                href: choice("href")?,
            },
            label: self.text(&format!("{at}.label"))?,
            description: None,
            visible: self.visible(at)?,
        })
    }

    fn card(&mut self, at: &str, key: String) -> Option<Link> {
        Some(Link {
            description: Some(self.text(&format!("{at}.description"))?),
            ..self.link(at, key)?
        })
    }

    fn footer(&mut self) -> Option<Footer> {
        Some(Footer {
            note: self.text("footer.note")?,
            groups: self.list("groups", |form, at, key| {
                Some(FooterGroup {
                    key,
                    title: form.text(&format!("{at}.title"))?,
                    links: form.list(&format!("{at}.links"), Self::link)?,
                    visible: form.visible(at)?,
                })
            })?,
            profiles: Profiles {
                github_org: self.take("footer.github_org")?,
                github: self.take("footer.github")?,
                linkedin: self.take("footer.linkedin")?,
                threads: self.take("footer.threads")?,
                instagram: self.take("footer.instagram")?,
            },
        })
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
    let (action, at) = change.split_once(' ')?;
    if matches!(body, Body::Order(_)) && !matches!(action, "up" | "down") {
        return None;
    }
    if action == "add" {
        return Some(format!("{at}[{}]", list_of(body, at)?.push()));
    }
    let (list, i) = split_index(at)?;
    Some(match list_of(body, list)?.edit(action, i)? {
        Some(i) => format!("{list}[{i}]"),
        None => list.into(),
    })
}

/// The list at a path such as `sources` or `groups[0].facts`.
fn list_of<'a>(body: &'a mut Body, list: &str) -> Option<&'a mut dyn List> {
    let inner = |name: &str| {
        let (list, i) = split_index(list.strip_suffix(name)?)?;
        (list == "groups").then_some(i)
    };
    Some(match (body, list) {
        (Body::Links(links), "links" | "cards") => links,
        (Body::Order(chapters), "chapters") => chapters,
        (Body::Footer(footer), "groups") => &mut footer.groups,
        (Body::Footer(footer), _) => &mut footer.groups.get_mut(inner(".links")?)?.links,
        (Body::Station(station), "sources") => &mut station.sources,
        (Body::Station(station), "groups") => &mut station.groups,
        (Body::Station(station), _) => &mut station.groups.get_mut(inner(".facts")?)?.facts,
        _ => return None,
    })
}

/// "groups[0].facts[2]" is the list "groups[0].facts" and 2.
pub fn split_index(at: &str) -> Option<(&str, usize)> {
    let (list, i) = at.strip_suffix(']')?.rsplit_once('[')?;
    Some((list, i.parse().ok()?))
}

trait List {
    /// The place of the new entry.
    fn push(&mut self) -> usize;
    /// The new place of the entry; `Some(None)` when it is gone and `None` when the action is not possible.
    fn edit(&mut self, action: &str, i: usize) -> Option<Option<usize>>;
}

impl<T: Default> List for Vec<T> {
    fn push(&mut self) -> usize {
        self.push(T::default());
        self.len() - 1
    }

    fn edit(&mut self, action: &str, i: usize) -> Option<Option<usize>> {
        if i >= self.len() {
            return None;
        }
        let to = match action {
            "remove" => {
                self.remove(i);
                return Some(None);
            }
            // At the end of the list these two are there, but do nothing.
            "up" => i.saturating_sub(1),
            "down" => (i + 1).min(self.len() - 1),
            _ => return None,
        };
        self.swap(i, to);
        Some(Some(to))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{PageText, from_bundle};

    fn pairs(document: &str, body: &Body) -> Vec<(String, String)> {
        let mut pairs = vec![("rev".to_owned(), "3".to_owned())];
        let mut add = |name: &str, value: &str| pairs.push((name.into(), value.into()));
        let text = |add: &mut dyn FnMut(&str, &str), name: &str, text: &Localized| {
            add(&format!("{name}.id"), &text.id);
            add(&format!("{name}.en"), &text.en);
        };
        let visible = |visible| if visible { "yes" } else { "no" };
        let links = |add: &mut dyn FnMut(&str, &str), list: &str, links: &[Link]| {
            for (i, link) in links.iter().enumerate() {
                let at = format!("{list}[{i}]");
                add(&format!("{at}.key"), &link.key);
                text(add, &format!("{at}.label"), &link.label);
                if let Some(description) = &link.description {
                    text(add, &format!("{at}.description"), description);
                }
                let target = link.target.clone();
                add(&format!("{at}.app"), &target.app.unwrap_or_default());
                add(&format!("{at}.href"), &target.href.unwrap_or_default());
                add(&format!("{at}.visible"), visible(link.visible));
            }
        };
        match body {
            Body::Texts(texts) => {
                for field in TEXTS.iter().filter(|field| field.document == document) {
                    text(&mut add, field.key, &texts.0[field.key]);
                }
            }
            Body::Links(cards) if document == "app_links" => links(&mut add, "cards", cards),
            Body::Links(navbar) => links(&mut add, "links", navbar),
            Body::Order(chapters) => {
                for (i, chapter) in chapters.iter().enumerate() {
                    add(&format!("chapters[{i}].key"), chapter);
                }
            }
            Body::Footer(footer) => {
                text(&mut add, "footer.note", &footer.note);
                for (network, address) in footer.profiles.entries() {
                    add(&format!("footer.{network}"), address);
                }
                for (i, group) in footer.groups.iter().enumerate() {
                    let at = format!("groups[{i}]");
                    add(&format!("{at}.key"), &group.key);
                    text(&mut add, &format!("{at}.title"), &group.title);
                    add(&format!("{at}.visible"), visible(group.visible));
                    links(&mut add, &format!("{at}.links"), &group.links);
                }
            }
            Body::Page(page) => {
                for (path, of) in page.texts(document) {
                    match of {
                        PageText::Plain(of, _) => text(&mut add, &path, of),
                        PageText::Rich(of) => text(&mut add, &path, &of.markdown()),
                    }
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

    /// Each field costs a search among the problems and each fact a list of all sources, so their number has an end.
    #[test]
    fn a_form_has_a_longest_length() {
        let read = |facts: usize| {
            let mut station = StationFacts::default();
            station.groups.push(FactGroup::default());
            station.groups[0].facts = vec![Fact::default(); facts];
            read("station.BHI", pairs("station.BHI", &Body::Station(station)))
        };
        assert!(read(200).is_some());
        assert!(read(250).is_none());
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
            ("up groups[0]", Some("groups[0]"), "|2,0"),
            ("down groups[1]", Some("groups[1]"), "|2,0"),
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

    #[test]
    fn buttons_change_the_links_and_the_story() {
        let mut footer = Body::empty("footer");
        for (action, place) in [
            ("add groups", Some("groups[0]")),
            ("add groups[0].links", Some("groups[0].links[0]")),
            ("add groups[0].links", Some("groups[0].links[1]")),
            ("up groups[0].links[1]", Some("groups[0].links[0]")),
            ("remove groups[0].links[0]", Some("groups[0].links")),
            ("add groups[1].links", None),
            ("add groups[0].facts", None),
            ("add links", None),
        ] {
            assert_eq!(change(&mut footer, action).as_deref(), place, "{action}");
        }
        let Body::Footer(footer) = footer else {
            panic!("a footer")
        };
        assert_eq!(footer.groups[0].links, [Link::default()]);
        // Nobody adds a link in order to hide it.
        assert!(footer.groups[0].visible && footer.groups[0].links[0].visible);

        let mut story = Body::empty("story_order");
        assert_eq!(
            change(&mut story, "down chapters[0]").as_deref(),
            Some("chapters[1]")
        );
        let order = ["clock", "view", "incident", "dashboard"].map(String::from);
        assert_eq!(story, Body::Order(order.into()));
        for action in ["remove chapters[0]", "add chapters", "up chapters[4]"] {
            assert_eq!(change(&mut story, action), None, "{action}");
        }
    }

    #[test]
    fn a_box_that_is_not_ticked_is_no() {
        let pairs = |last: &[(&str, &str)]| {
            let link = [
                ("rev", "0"),
                ("links[0].key", "a"),
                ("links[0].label.id", "A"),
                ("links[0].label.en", "A"),
                ("links[0].app", "viewer"),
                ("links[0].href", ""),
            ];
            let all = link.iter().chain(last);
            all.map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect()
        };
        let (no, yes) = (("links[0].visible", "no"), ("links[0].visible", "yes"));
        for (last, visible) in [(&[no][..], false), (&[no, yes], true)] {
            let Body::Links(links) = read("navbar", pairs(last)).unwrap().body else {
                panic!("links")
            };
            assert_eq!(links[0].visible, visible);
            assert_eq!(links[0].target.app.as_deref(), Some("viewer"));
            assert_eq!(links[0].target.href, None);
        }
        assert!(read("navbar", pairs(&[])).is_none());
        assert!(read("navbar", pairs(&[("links[0].visible", "x")])).is_none());
    }
}
