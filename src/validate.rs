//! The rules for published content (CMS-04). Pure: no database and no clock.

use std::{borrow::Cow, collections::BTreeSet, fmt};

use time::{Date, OffsetDateTime, UtcOffset, format_description::well_known::Iso8601};

use crate::content::{Body, Localized, StationFacts, TEXTS};

/// Longest texts of a station's facts, in characters.
pub const SOURCE_LABEL: usize = 30;
pub const GROUP_TITLE: usize = 40;
pub const FACT_LABEL: usize = 50;
pub const FACT_VALUE: usize = 80;
pub const FACT_NOTE: usize = 180;

/// NFR-23: only the disclaimer may speak about being official, and it is not content.
const CLAIMS: [&str; 5] = [
    "resmi",
    "official",
    "officially",
    "unofficial",
    "unofficially",
];

/// Parts of the Lebak Bulus text and of the Metromini entries that stand on the Bundaran HI source page by mistake.
/// Only what no true text about the line would say: "depo" or "layang" alone are fine.
/// "12 45 m" is the platform height "12,45 m"; see `words`.
const DENIED: [&str; 6] = [
    "metromini",
    "b85",
    "s72",
    "12 45 m",
    "12 45 meter",
    "12 45 metres",
];

/// One broken rule at one field.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub document: String,
    /// Text key, or a path in the station facts such as `groups[0].facts[2].value`. Empty: the whole document.
    pub key: String,
    /// `id` or `en`, for a rule on a text.
    pub language: Option<&'static str>,
    pub rule: Rule,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Rule {
    Shape(String),
    Empty,
    TooLong {
        max: usize,
    },
    NotPlainText,
    OfficialClaim(&'static str),
    /// A phrase of `DENIED`, or the words that were copied; both as `words` writes them.
    Denied(Cow<'static, str>),
    NoEntries,
    KeyFormat,
    KeyRepeated,
    UnknownSource,
    SourceUrl,
    AccessDate,
}

impl fmt::Display for Problem {
    /// For developers and logs; the admin interface words each rule in its own languages.
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self.key.as_str() {
            "" => write!(f, "{}: ", self.document)?,
            key if self.document.starts_with("station.") => write!(f, "{} {key}: ", self.document)?,
            key => write!(f, "{key}: ")?,
        }
        if let Some(language) = self.language {
            write!(f, "{language} ")?;
        }
        match &self.rule {
            Rule::Shape(message) => f.write_str(message),
            Rule::Empty => f.write_str("is empty"),
            Rule::TooLong { max } => write!(f, "is longer than {max} characters"),
            Rule::NotPlainText => {
                f.write_str("has an HTML tag, a control or an invisible character")
            }
            Rule::OfficialClaim(_) => f.write_str("speaks about being official"),
            Rule::Denied(words) => write!(f, "has {words:?}, which is not about this station"),
            Rule::NoEntries => f.write_str("has no entries"),
            Rule::KeyFormat => f.write_str("must be lower-case letters, digits and hyphens"),
            Rule::KeyRepeated => f.write_str("is used twice"),
            Rule::UnknownSource => f.write_str("names no source of this station"),
            Rule::SourceUrl => {
                f.write_str("must be an https page on www. or bisnis.jakartamrt.co.id")
            }
            Rule::AccessDate => f.write_str("must be a date (YYYY-MM-DD) that is not after today"),
        }
    }
}

/// A moment in Jakarta, which has no daylight saving time.
pub fn jakarta(moment: OffsetDateTime) -> OffsetDateTime {
    moment.to_offset(UtcOffset::from_hms(7, 0, 0).expect("a valid offset"))
}

/// The date in Jakarta.
pub fn today() -> Date {
    jakarta(OffsetDateTime::now_utc()).date()
}

/// The length that counts against a maximum: characters, not bytes or UTF-16 units.
pub fn length(text: &str) -> usize {
    text.chars().count()
}

/// Every problem that keeps the document from being published.
pub fn problems(document: &str, body: &Body, today: Date) -> Vec<Problem> {
    let mut found = Found {
        document,
        problems: Vec::new(),
    };
    match body {
        Body::Texts(texts) => {
            for field in TEXTS.iter().filter(|field| field.document == document) {
                let missing = Localized::default();
                let text = texts.0.get(field.key).unwrap_or(&missing);
                found.text(field.key, text, field.max);
            }
        }
        Body::Station(facts) => found.station(facts, today),
    }
    found.problems
}

struct Found<'a> {
    document: &'a str,
    problems: Vec<Problem>,
}

impl Found<'_> {
    fn add(&mut self, key: &str, language: Option<&'static str>, rule: Rule) {
        self.problems.push(Problem {
            document: self.document.into(),
            key: key.into(),
            language,
            rule,
        });
    }

    fn text(&mut self, key: &str, text: &Localized, max: usize) {
        for (language, text) in [("id", &text.id), ("en", &text.en)] {
            let language = Some(language);
            if text.trim().is_empty() {
                self.add(key, language, Rule::Empty);
                continue;
            }
            if length(text) > max {
                self.add(key, language, Rule::TooLong { max });
            }
            if !is_plain(text) {
                self.add(key, language, Rule::NotPlainText);
            }
            let words = words(text);
            let has = |phrase: &&str| words.contains(&format!(" {phrase} "));
            if let Some(word) = CLAIMS.into_iter().find(has) {
                self.add(key, language, Rule::OfficialClaim(word));
            }
            if let Some(phrase) = DENIED.into_iter().find(has) {
                self.add(key, language, Rule::Denied(phrase.into()));
            }
            // The browser gets neither the list nor the check.
            #[cfg(feature = "ssr")]
            if let Some(copied) = crate::copied::find(&words) {
                self.add(key, language, Rule::Denied(copied.into()));
            }
        }
    }

    fn key<'k>(&mut self, path: String, key: &'k str, used: &mut BTreeSet<&'k str>) {
        if !is_key(key) {
            self.add(&path, None, Rule::KeyFormat);
        } else if !used.insert(key) {
            self.add(&path, None, Rule::KeyRepeated);
        }
    }

    fn station(&mut self, station: &StationFacts, today: Date) {
        let mut source_keys = BTreeSet::new();
        if station.sources.is_empty() {
            self.add("sources", None, Rule::NoEntries);
        }
        for (i, source) in station.sources.iter().enumerate() {
            let at = format!("sources[{i}]");
            self.key(format!("{at}.key"), &source.key, &mut source_keys);
            self.text(&format!("{at}.label"), &source.label, SOURCE_LABEL);
            if !is_source_url(&source.url) {
                self.add(&format!("{at}.url"), None, Rule::SourceUrl);
            }
            if !date(&source.accessed).is_some_and(|date| date <= today) {
                self.add(&format!("{at}.accessed"), None, Rule::AccessDate);
            }
        }

        let (mut group_keys, mut fact_keys) = (BTreeSet::new(), BTreeSet::new());
        if station.groups.is_empty() {
            self.add("groups", None, Rule::NoEntries);
        }
        for (i, group) in station.groups.iter().enumerate() {
            let at = format!("groups[{i}]");
            self.key(format!("{at}.key"), &group.key, &mut group_keys);
            self.text(&format!("{at}.title"), &group.title, GROUP_TITLE);
            if group.facts.is_empty() {
                self.add(&format!("{at}.facts"), None, Rule::NoEntries);
            }
            for (j, fact) in group.facts.iter().enumerate() {
                let at = format!("{at}.facts[{j}]");
                // Unique in the whole station, not only in the group.
                self.key(format!("{at}.key"), &fact.key, &mut fact_keys);
                self.text(&format!("{at}.label"), &fact.label, FACT_LABEL);
                self.text(&format!("{at}.value"), &fact.value, FACT_VALUE);
                if !source_keys.contains(fact.source.as_str()) {
                    self.add(&format!("{at}.source"), None, Rule::UnknownSource);
                }
                if let Some(note) = &fact.note {
                    self.text(&format!("{at}.note"), note, FACT_NOTE);
                }
            }
        }
    }
}

/// The words of a text in lower case, with one space around each: "Tidak resmi!" is " tidak resmi ".
pub(crate) fn words(text: &str) -> String {
    let lower = text.to_lowercase();
    let words: Vec<_> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    format!(" {} ", words.join(" "))
}

/// No control character (a line break is one), none that is invisible and could hide a word, and no HTML tag.
fn is_plain(text: &str) -> bool {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    let tag = |rest: &str| {
        rest.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?'))
    };
    !text.contains(hidden) && !text.split('<').skip(1).any(tag)
}

/// `FactKey` in the contract.
fn is_key(key: &str) -> bool {
    key.starts_with(|c: char| c.is_ascii_lowercase())
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The slash right after the host leaves no room for a port, user data or a longer host name.
fn is_source_url(url: &str) -> bool {
    [
        "https://www.jakartamrt.co.id/",
        "https://bisnis.jakartamrt.co.id/",
    ]
    .iter()
    .filter_map(|site| url.strip_prefix(site))
    .any(|rest| {
        rest.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~/?#&=%+,:;@".contains(&b))
    })
}

/// A date as `2026-12-19`.
pub fn date(text: &str) -> Option<Date> {
    Date::parse(text, &Iso8601::DATE)
        .ok()
        // ISO 8601 has more ways to write a date than the contract allows.
        .filter(|date| date.to_string() == text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{Fact, FactGroup, FactSource};

    fn day(text: &str) -> Date {
        date(text).unwrap()
    }

    fn both(text: &str) -> Localized {
        Localized {
            id: text.into(),
            en: text.into(),
        }
    }

    fn station() -> StationFacts {
        let fact = |key: &str| Fact {
            key: key.into(),
            label: both("Label"),
            value: both("6"),
            source: "site".into(),
            note: None,
        };
        StationFacts {
            station_id: "BHI".into(),
            sources: vec![FactSource {
                key: "site".into(),
                label: both("Page"),
                url: "https://www.jakartamrt.co.id/a".into(),
                accessed: "2026-12-17".into(),
            }],
            groups: vec![FactGroup {
                key: "access".into(),
                title: both("Title"),
                facts: vec![fact("a"), fact("b")],
            }],
        }
    }

    /// The problems of the valid station after `change`, as "path: rule".
    fn after(change: impl FnOnce(&mut StationFacts)) -> Vec<(String, Rule)> {
        let mut facts = station();
        change(&mut facts);
        problems("station.BHI", &Body::Station(facts), day("2026-12-19"))
            .into_iter()
            .map(|p| (p.key, p.rule))
            .collect()
    }

    fn rules(text: &str) -> Vec<Rule> {
        let mut found = Found {
            document: "hero",
            problems: Vec::new(),
        };
        let text = Localized {
            id: "Judul".into(),
            en: text.into(),
        };
        found.text("hero.title", &text, 60);
        assert!(found.problems.iter().all(|p| p.language == Some("en")));
        found.problems.into_iter().map(|p| p.rule).collect()
    }

    #[test]
    fn both_languages_are_needed() {
        for blank in ["", "  ", "\u{a0}"] {
            assert_eq!(rules(blank), [Rule::Empty]);
        }
        let found = problems("facts", &Body::empty("facts"), day("2026-12-19"));
        let found: Vec<_> = found.iter().map(Problem::to_string).collect();
        assert_eq!(
            found,
            [
                "facts.title: id is empty",
                "facts.title: en is empty",
                "facts.intro: id is empty",
                "facts.intro: en is empty",
            ]
        );
    }

    #[test]
    fn length_counts_characters_not_bytes() {
        assert_eq!(rules(&"é".repeat(60)), []);
        assert_eq!(rules(&"é".repeat(61)), [Rule::TooLong { max: 60 }]);
    }

    #[test]
    fn no_word_about_being_official() {
        for (text, word) in [
            ("The OFFICIAL page", "official"),
            ("unofficial", "unofficial"),
            ("Tidak resmi.", "resmi"),
            ("non-official", "official"),
        ] {
            assert_eq!(rules(text), [Rule::OfficialClaim(word)], "{text}");
        }
        for text in ["Diresmikan 2019", "the office", "peresmian"] {
            assert_eq!(rules(text), [], "{text}");
        }
    }

    #[test]
    fn nothing_from_the_wrong_station_text() {
        for (text, phrase) in [
            ("Bus Metromini", "metromini"),
            ("rute B85", "b85"),
            ("12,45 m", "12 45 m"),
            ("12.45 meter", "12 45 meter"),
        ] {
            assert_eq!(rules(text), [Rule::Denied(phrase.into())], "{text}");
        }
        for text in [
            "at 12.45",
            "Depo Lebak Bulus",
            "Stasiun layang",
            "An elevated station",
        ] {
            assert_eq!(rules(text), [], "{text}");
        }
    }

    #[test]
    fn nothing_copied_from_the_description_in_any_text() {
        let copied = || both("Kucing oranye tidur di atas meja kayu dekat rumah");
        let denied = Rule::Denied("kucing oranye tidur di atas meja kayu dekat".into());
        let found = after(|s| {
            s.sources[0].label = copied();
            s.groups[0].title = copied();
            s.groups[0].facts[0].label = copied();
            s.groups[0].facts[0].value = copied();
            s.groups[0].facts[0].note = Some(copied());
        });
        assert_eq!(found.iter().filter(|(_, rule)| *rule == denied).count(), 10);

        let mut texts = Body::empty("facts");
        if let Body::Texts(texts) = &mut texts {
            texts.0.insert("facts.intro", copied());
        }
        let found = problems("facts", &texts, day("2026-12-19"));
        assert_eq!(found.iter().filter(|p| p.rule == denied).count(), 2);
    }

    #[test]
    fn plain_text_only() {
        for text in [
            "<b>x",
            "a</b>",
            "<!-- -->",
            "a\nb",
            "a\tb",
            "a\0b",
            "of\u{200b}ficial",
            "a\u{202e}b",
        ] {
            assert_eq!(rules(text), [Rule::NotPlainText], "{text:?}");
        }
        for text in ["< 5 min", "a > b", "A & B", "5′30″ – “x”"] {
            assert_eq!(rules(text), [], "{text}");
        }
    }

    #[test]
    fn all_problems_of_a_text_are_returned() {
        let text = format!("<b>official metromini{}", "x".repeat(60));
        assert_eq!(rules(&text).len(), 3);
        assert_eq!(rules("<b>official metromini ".repeat(4).as_str()).len(), 4);
    }

    #[test]
    fn source_urls() {
        for url in [
            "https://www.jakartamrt.co.id/",
            "https://bisnis.jakartamrt.co.id/location/details/12?a=b#c",
        ] {
            assert!(is_source_url(url), "{url}");
        }
        for url in [
            "",
            "http://www.jakartamrt.co.id/",
            "https://jakartamrt.co.id/",
            "https://www.jakartamrt.co.id",
            "https://www.jakartamrt.co.id:8443/",
            "https://www.jakartamrt.co.id.example.org/",
            "https://www.jakartamrt.co.id@example.org/",
            "https://u@www.jakartamrt.co.id/",
            "https://example.org/https://www.jakartamrt.co.id/",
            "https://wwwxjakartamrt.co.id/",
            "https://www.jakartamrt.co.id\\@example.org/",
            " https://www.jakartamrt.co.id/",
            "https://www.jakartamrt.co.id/a b",
            "https://www.jakartamrt.co.id/\"><script>",
            "https://www.jakartamrt.co.id/a\n",
        ] {
            assert!(!is_source_url(url), "{url}");
        }
        assert_eq!(
            after(|s| s.sources[0].url = "https://example.org/".into()),
            [("sources[0].url".into(), Rule::SourceUrl)]
        );
    }

    #[test]
    fn access_dates() {
        assert_eq!(after(|s| s.sources[0].accessed = "2026-12-19".into()), []);
        for accessed in [
            "2026-12-20",
            "2026-02-30",
            "2026-1-1",
            "20261217",
            "2026-W51-4",
            "17-12-2026",
            "",
        ] {
            assert_eq!(
                after(|s| s.sources[0].accessed = accessed.into()),
                [("sources[0].accessed".into(), Rule::AccessDate)],
                "{accessed}"
            );
        }
    }

    #[test]
    fn facts_name_an_existing_source() {
        assert_eq!(after(|_| ()), []);
        assert_eq!(
            after(|s| s.groups[0].facts[1].source = "other".into()),
            [("groups[0].facts[1].source".into(), Rule::UnknownSource)]
        );
    }

    #[test]
    fn keys_are_well_formed_and_unique() {
        for key in ["", "A", "1a", "a b", "a_b"] {
            assert_eq!(
                after(|s| s.groups[0].key = key.into()),
                [("groups[0].key".into(), Rule::KeyFormat)],
                "{key}"
            );
        }
        let found = after(|s| {
            s.sources.push(s.sources[0].clone());
            let mut group = s.groups[0].clone();
            group.facts.truncate(1);
            s.groups.push(group);
        });
        let keys: Vec<_> = found.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(
            keys,
            ["sources[1].key", "groups[1].key", "groups[1].facts[0].key"]
        );
        assert!(found.iter().all(|(_, rule)| *rule == Rule::KeyRepeated));
    }

    #[test]
    fn lists_are_not_empty_and_notes_are_checked() {
        assert_eq!(
            after(|s| s.groups[0].facts.clear()),
            [("groups[0].facts".into(), Rule::NoEntries)]
        );
        assert_eq!(
            after(|s| s.groups.clear()),
            [("groups".into(), Rule::NoEntries)]
        );
        assert_eq!(
            after(|s| s.groups[0].facts[0].note = Some(both("<i>"))).len(),
            2
        );
        let found = problems(
            "station.BHI",
            &Body::empty("station.BHI"),
            day("2026-12-19"),
        );
        assert_eq!(found[0].to_string(), "station.BHI sources: has no entries");
    }
}
