//! The rules for published content (CMS-04). Pure: no database and no clock.

use std::{borrow::Cow, collections::BTreeSet, fmt};

use time::{Date, OffsetDateTime, UtcOffset, format_description::well_known::Iso8601};

use crate::{
    content::{APPS, Body, CHAPTERS, Footer, Link, Localized, PageText, StationFacts, TEXTS},
    rich::{self, RichText},
};

/// Longest texts of a station's facts, in characters.
pub const SOURCE_LABEL: usize = 30;
pub const GROUP_TITLE: usize = 40;
pub const FACT_LABEL: usize = 50;
pub const FACT_VALUE: usize = 80;
pub const FACT_NOTE: usize = 180;

/// Longest texts of the links, in characters. The group title is `GROUP_TITLE`.
pub const LINK_LABEL: usize = 24;
pub const CARD_DESCRIPTION: usize = 140;
pub const FOOTER_LABEL: usize = 80;
pub const FOOTER_NOTE: usize = 120;

/// Longest texts of a page of its own, in characters. The two for search results are those of the landing page.
pub const PAGE_TITLE: usize = 60;
pub const META_TITLE: usize = 60;
pub const META_DESCRIPTION: usize = 160;
pub const RICH_TEXT: usize = 6000;

/// About as many problems a formatted text shows at once, in each language. Who mends them sees the next.
const MOST_IN_TEXT: usize = 8;

/// Longest address and longest lists, as in the contract.
pub(crate) const ADDRESS: usize = 300;
const LINKS: usize = 8;
const FOOTER_LINKS: usize = 10;
const FOOTER_GROUPS: usize = 6;

// The words and marks below are those of `contracts/cms/content-rules.json` in `platform`, which `web` follows too.

/// NFR-23: only the disclaimer may speak about being official, and it is not content.
const CLAIMS: [&str; 5] = [
    "resmi",
    "official",
    "officially",
    "unofficial",
    "unofficially",
];

/// Parts of the "Tentang Stasiun" description and its Metromini integration, which are not used for Bundaran HI.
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

/// Nothing here is live (`docs/DESIGN.md` of `platform`, "Copy"). Parts of a text in lower case.
const LIVE: [&str; 6] = [
    "real-time",
    "realtime",
    "data nyata",
    "live data",
    "data asli",
    "operasional",
];

/// `web` has no sign-in (decision 251), so no text begins with one of these; see `words`.
/// Not for the description of a card: the same link has its label before it, and "Sign in to manage ..." says what the
/// admin needs.
const SIGN_IN: [&str; 2] = ["masuk", "sign in"];

/// The test of `web` finds these anywhere in a built page, which loads and calls nothing. Parts of a text in lower
/// case.
const PAGE_CODE: [&str; 9] = [
    "jakartamrt.co.id",
    "fonts.googleapis",
    "fonts.gstatic",
    "xmlhttprequest",
    "new websocket",
    "fetch(",
    ":8080",
    "/api/v1",
    "lottie",
];

const HEADWAY: &str = "headway";

/// Sizes of the station that decision 88 replaced; parts of a text.
const SUPERSEDED: [&str; 3] = ["300 m", "33.8", "33,8"];

const MARKS: &str = ".,:;!?)…";

/// The labels of the navbar that are shown stand in one line, so together they have a longest length in each language.
const NAVBAR: usize = 60;

/// One broken rule at one field.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub document: String,
    /// Text key, or a path in the other documents such as `groups[0].facts[2].value`. Empty: the whole document.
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
    /// A part of `LIVE`.
    LiveClaim(&'static str),
    /// The text begins with a phrase of `SIGN_IN`.
    SignIn(&'static str),
    /// A part of `PAGE_CODE`.
    PageCode(&'static str),
    SpaceBeforeMark,
    /// "headway" in an Indonesian text.
    Headway,
    /// The two languages do not have the same `{placeholders}`.
    Placeholders,
    /// The time in the value of a fact is written as in the other language.
    FactTime,
    /// A part of `SUPERSEDED`.
    Superseded(&'static str),
    NoEntries,
    KeyFormat,
    KeyRepeated,
    UnknownSource,
    SourceUrl,
    AccessDate,
    TooMany {
        max: usize,
    },
    /// A link names one app or one address, not both and not none.
    OneTarget,
    UnknownApp,
    Address,
    /// The address of a link in a formatted text, or the start of a long one.
    LinkAddress(String),
    /// A rule on the wording of one line or one link of a formatted text, which is named here.
    InLine(String, Box<Rule>),
    NoneVisible,
    /// The labels that are shown are too long together.
    Labels {
        language: &'static str,
        length: usize,
        max: usize,
    },
    /// Every chapter of the story once.
    Chapters,
    /// A profile is not an https page on its own site, which is named here.
    Profile(&'static str),
}

impl fmt::Display for Problem {
    /// For developers and logs; the admin interface words each rule in its own languages.
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self.key.as_str() {
            "" => write!(f, "{}: ", self.document)?,
            key if TEXTS.iter().any(|text| text.key == key) => write!(f, "{key}: ")?,
            key => write!(f, "{} {key}: ", self.document)?,
        }
        if let Some(language) = self.language {
            write!(f, "{language} ")?;
        }
        let mut rule = &self.rule;
        if let Rule::InLine(line, of_line) = rule {
            write!(f, "the line {line:?} ")?;
            rule = of_line;
        }
        match rule {
            Rule::InLine(..) => Ok(()),
            Rule::Shape(message) => f.write_str(message),
            Rule::Empty => f.write_str("is empty"),
            Rule::TooLong { max } => write!(f, "is longer than {max} characters"),
            Rule::NotPlainText => {
                f.write_str("has an HTML tag, a control or an invisible character")
            }
            Rule::OfficialClaim(_) => f.write_str("speaks about being official"),
            Rule::Denied(words) => write!(f, "has {words:?}, which is not about this station"),
            Rule::LiveClaim(words) => write!(f, "has {words:?}, but all data is simulated"),
            Rule::SignIn(words) => write!(f, "begins with {words:?}, but the page has no sign-in"),
            Rule::PageCode(part) => write!(f, "has {part:?}, which the test of web refuses"),
            Rule::SpaceBeforeMark => f.write_str("has a space before a punctuation mark"),
            Rule::Headway => f.write_str("must say \"selang antar keberangkatan\" for headway"),
            Rule::Placeholders => f.write_str("has other placeholders than the other language"),
            Rule::FactTime => f.write_str("must write a time as 05.06 in id and 05:06 in en"),
            Rule::Superseded(size) => write!(f, "has {size:?}, which decision 88 replaced"),
            Rule::NoEntries => f.write_str("has no entries"),
            Rule::KeyFormat => f.write_str("must be lower-case letters, digits and hyphens"),
            Rule::KeyRepeated => f.write_str("is used twice"),
            Rule::UnknownSource => f.write_str("names no source of this station"),
            Rule::SourceUrl => {
                f.write_str("must be an https page on www. or bisnis.jakartamrt.co.id")
            }
            Rule::AccessDate => f.write_str("must be a date (YYYY-MM-DD) that is not after today"),
            Rule::TooMany { max } => write!(f, "has more than {max} entries"),
            Rule::OneTarget => f.write_str("must be an app or an address, and not both"),
            Rule::UnknownApp => write!(f, "must be one of {}", APPS.join(", ")),
            Rule::Address => f.write_str("must be an https address or a path on the site"),
            Rule::LinkAddress(address) => write!(
                f,
                "links to {address:?}, which is not an https address or a path on the site, or is too long"
            ),
            Rule::NoneVisible => f.write_str("has no visible entry"),
            Rule::Labels {
                language,
                length,
                max,
            } => write!(
                f,
                "has {length} characters in its visible {language} labels, more than {max}"
            ),
            Rule::Chapters => write!(f, "must have {} once each", CHAPTERS.join(", ")),
            Rule::Profile(site) => write!(f, "must be an https page on {site}"),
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
        Body::Links(links) if document == "app_links" => {
            let description = Some(CARD_DESCRIPTION);
            found.links("cards", links, LINKS, LINK_LABEL, description);
            found.one_is_visible("cards", links);
        }
        Body::Links(links) => {
            found.links("links", links, LINKS, LINK_LABEL, None);
            found.one_is_visible("links", links);
            found.labels_fit("links", links);
        }
        Body::Order(chapters) => {
            let mut sorted: Vec<_> = chapters.iter().map(String::as_str).collect();
            let mut all = CHAPTERS;
            sorted.sort_unstable();
            all.sort_unstable();
            if sorted != all {
                found.add("chapters", None, Rule::Chapters);
            }
        }
        Body::Footer(footer) => found.footer(footer),
        Body::Page(page) => {
            for (path, text) in page.texts(document) {
                match text {
                    PageText::Plain(text, max) => found.text(&path, text, max),
                    PageText::Rich(text) => found.rich(&path, text),
                }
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
        let is_whole = !text.id.trim().is_empty() && !text.en.trim().is_empty();
        let differs = is_whole && placeholders(&text.id) != placeholders(&text.en);
        for (language, text) in [("id", &text.id), ("en", &text.en)] {
            let language = Some(language);
            if text.trim().is_empty() {
                self.add(key, language, Rule::Empty);
                continue;
            }
            if length(text) > max {
                self.add(key, language, Rule::TooLong { max });
            }
            self.wording(key, language, text);
            if differs {
                self.add(key, language, Rule::Placeholders);
            }
        }
    }

    /// The rules that look at the words of one text and at nothing else.
    fn wording(&mut self, key: &str, language: Option<&'static str>, text: &str) {
        if !is_plain(text) {
            self.add(key, language, Rule::NotPlainText);
        }
        let folded = fold(text);
        if let Some(claim) = LIVE.into_iter().find(|claim| folded.contains(claim)) {
            self.add(key, language, Rule::LiveClaim(claim));
        }
        if let Some(part) = PAGE_CODE.into_iter().find(|part| folded.contains(part)) {
            self.add(key, language, Rule::PageCode(part));
        }
        if has_space_before_mark(text) {
            self.add(key, language, Rule::SpaceBeforeMark);
        }
        if language == Some("id") && folded.contains(HEADWAY) {
            self.add(key, language, Rule::Headway);
        }
        let words = words(text);
        let has = |phrase: &&str| words.contains(&format!(" {phrase} "));
        if let Some(word) = CLAIMS.into_iter().find(has) {
            self.add(key, language, Rule::OfficialClaim(word));
        }
        if let Some(phrase) = DENIED.into_iter().find(has) {
            self.add(key, language, Rule::Denied(phrase.into()));
        }
        let begins = |phrase: &&str| words.starts_with(&format!(" {phrase} "));
        let is_description = key.ends_with(".description") && key.starts_with("cards[");
        if let Some(phrase) = SIGN_IN.into_iter().find(begins).filter(|_| !is_description) {
            self.add(key, language, Rule::SignIn(phrase));
        }
        // The browser gets neither the list nor the check.
        #[cfg(feature = "ssr")]
        if let Some(copied) = crate::copied::find(&words) {
            self.add(key, language, Rule::Denied(copied.into()));
        }
    }

    /// Line by line, and the words of each link once more (`rich_text` in the shared rules). A problem that several lines
    /// have is one problem.
    fn rich(&mut self, key: &str, text: &RichText) {
        let sides = [("id", rich::rows(&text.id)), ("en", rich::rows(&text.en))];
        let whole = sides.each_ref().map(|(_, rows)| {
            let lines: Vec<_> = rows.iter().map(|row| rich::words(&row.text)).collect();
            lines.join("\n")
        });
        let is_whole = whole.iter().all(|text| !text.trim().is_empty());
        let differs = is_whole && placeholders(&whole[0]) != placeholders(&whole[1]);
        for (language, rows) in &sides {
            let language = Some(*language);
            let mut found = Found {
                document: self.document,
                problems: Vec::new(),
            };
            if rows.is_empty() {
                found.add(key, language, Rule::Empty);
            }
            if rich::length(rows) > RICH_TEXT {
                found.add(key, language, Rule::TooLong { max: RICH_TEXT });
            }
            let links = || rows.iter().flat_map(|row| rich::links(&row.text));
            let addresses = links().filter_map(|(href, _)| href);
            let wrong = addresses.filter(|href| !is_address(href) || length(href) > ADDRESS);
            for href in wrong.take(MOST_IN_TEXT) {
                found.add(key, language, Rule::LinkAddress(start_of(href)));
            }
            let of_links = links().filter(|(href, _)| href.is_some());
            let of_links = of_links.map(|(_, spans)| rich::words(spans));
            let lines = rows.iter().map(|row| rich::words(&row.text));
            for words in lines.chain(of_links) {
                if found.problems.len() >= MOST_IN_TEXT {
                    break;
                }
                if words.trim().is_empty() {
                    found.add(key, language, Rule::Empty);
                    continue;
                }
                let before = found.problems.len();
                found.wording(key, language, &words);
                for problem in &mut found.problems[before..] {
                    let rule = std::mem::replace(&mut problem.rule, Rule::Empty);
                    problem.rule = Rule::InLine(start_of(words.trim()), Box::new(rule));
                }
            }
            if differs {
                found.add(key, language, Rule::Placeholders);
            }
            for problem in found.problems {
                if !self.problems.contains(&problem) {
                    self.problems.push(problem);
                }
            }
        }
    }

    /// For the label and the value of a fact, not for its note.
    fn superseded(&mut self, key: &str, text: &Localized) {
        for (language, text) in [("id", &text.id), ("en", &text.en)] {
            let folded = fold(text);
            if let Some(size) = SUPERSEDED.into_iter().find(|size| folded.contains(size)) {
                self.add(key, Some(language), Rule::Superseded(size));
            }
        }
    }

    fn fact_value(&mut self, key: &str, value: &Localized) {
        self.text(key, value, FACT_VALUE);
        self.superseded(key, value);
        let has = |text: &str, time: &[u8]| {
            let is_time = |part: &[u8]| {
                let mut pairs = part.iter().zip(time);
                pairs.all(|(c, like)| match like {
                    b'0' => c.is_ascii_digit(),
                    like => c == like,
                })
            };
            text.as_bytes().windows(time.len()).any(is_time)
        };
        if has(&value.id, b"0:0") {
            self.add(key, Some("id"), Rule::FactTime);
        }
        if has(&value.en, b"00.00") {
            self.add(key, Some("en"), Rule::FactTime);
        }
    }

    fn key<'k>(&mut self, path: String, key: &'k str, used: &mut BTreeSet<&'k str>) {
        if !is_key(key) {
            self.add(&path, None, Rule::KeyFormat);
        } else if !used.insert(key) {
            self.add(&path, None, Rule::KeyRepeated);
        }
    }

    fn size(&mut self, list: &str, count: usize, max: usize) {
        if count == 0 {
            self.add(list, None, Rule::NoEntries);
        } else if count > max {
            self.add(list, None, Rule::TooMany { max });
        }
    }

    /// `description`: its longest length, where links have one.
    fn links(
        &mut self,
        list: &str,
        links: &[Link],
        most: usize,
        label: usize,
        description: Option<usize>,
    ) {
        let mut keys = BTreeSet::new();
        self.size(list, links.len(), most);
        for (i, link) in links.iter().enumerate() {
            let at = format!("{list}[{i}]");
            self.key(format!("{at}.key"), &link.key, &mut keys);
            self.text(&format!("{at}.label"), &link.label, label);
            let of_description = format!("{at}.description");
            match (description, &link.description) {
                (Some(max), text) => {
                    self.text(&of_description, &text.clone().unwrap_or_default(), max);
                }
                (None, Some(_)) => {
                    let rule = Rule::Shape("there is no description here".into());
                    self.add(&of_description, None, rule);
                }
                (None, None) => {}
            }
            match (&link.target.app, &link.target.href) {
                (Some(app), None) => {
                    if !APPS.contains(&app.as_str()) {
                        self.add(&format!("{at}.app"), None, Rule::UnknownApp);
                    }
                }
                (None, Some(href)) => {
                    let at = format!("{at}.href");
                    if length(href) > ADDRESS {
                        self.add(&at, None, Rule::TooLong { max: ADDRESS });
                    }
                    if !is_address(href) {
                        self.add(&at, None, Rule::Address);
                    }
                }
                _ => self.add(&format!("{at}.href"), None, Rule::OneTarget),
            }
        }
    }

    fn one_is_visible(&mut self, list: &str, links: &[Link]) {
        if !links.is_empty() && !links.iter().any(|link| link.visible) {
            self.add(list, None, Rule::NoneVisible);
        }
    }

    fn labels_fit(&mut self, list: &str, links: &[Link]) {
        let shown = || links.iter().filter(|link| link.visible);
        let id: usize = shown().map(|link| length(&link.label.id)).sum();
        let en: usize = shown().map(|link| length(&link.label.en)).sum();
        for (language, length) in [("id", id), ("en", en)] {
            if length > NAVBAR {
                let rule = Rule::Labels {
                    language,
                    length,
                    max: NAVBAR,
                };
                self.add(list, None, rule);
            }
        }
    }

    fn footer(&mut self, footer: &Footer) {
        let mut keys = BTreeSet::new();
        self.text("footer.note", &footer.note, FOOTER_NOTE);
        self.size("groups", footer.groups.len(), FOOTER_GROUPS);
        for (i, group) in footer.groups.iter().enumerate() {
            let at = format!("groups[{i}]");
            self.key(format!("{at}.key"), &group.key, &mut keys);
            self.text(&format!("{at}.title"), &group.title, GROUP_TITLE);
            let list = format!("{at}.links");
            self.links(&list, &group.links, FOOTER_LINKS, FOOTER_LABEL, None);
        }
        for (network, address) in footer.profiles.entries() {
            let (site, starts) = profile_sites(network);
            if !address.is_empty() && !is_profile(address, starts) {
                self.add(&format!("footer.{network}"), None, Rule::Profile(site));
            }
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
                self.superseded(&format!("{at}.label"), &fact.label);
                self.fact_value(&format!("{at}.value"), &fact.value);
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

/// Enough of a text to find it.
pub(crate) fn start_of(text: &str) -> String {
    match text.char_indices().nth(40) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.into(),
    }
}

fn has_space_before_mark(text: &str) -> bool {
    let mut characters = text.chars().peekable();
    while let Some(c) = characters.next() {
        let next = characters.peek();
        if c.is_whitespace() && next.is_some_and(|next| MARKS.contains(*next)) {
            return true;
        }
    }
    false
}

/// Every `{name}` of a text, sorted.
fn placeholders(text: &str) -> Vec<&str> {
    let is_name = |name: &&str| {
        let mut bytes = name.bytes();
        !name.is_empty() && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
    };
    let parts = text.split('{').skip(1);
    let names = parts.filter_map(|part| part.split_once('}').map(|(name, _)| name));
    let mut names: Vec<_> = names.filter(is_name).collect();
    names.sort_unstable();
    names
}

/// A text in lower case in which the lists above find what a reader sees: without marks on letters, full-width letters
/// as ASCII, one kind of hyphen, and one space for any white space.
///
/// shortcut: letters of other scripts that look the same (Cyrillic "о") stay; an editor is trusted, so add a table of
/// them only when somebody gets around the rules on purpose.
fn fold(text: &str) -> String {
    let lower = text.to_lowercase();
    let letters = lower.chars().filter_map(|c| match c {
        '\u{300}'..='\u{36f}'
        | '\u{1ab0}'..='\u{1aff}'
        | '\u{1dc0}'..='\u{1dff}'
        | '\u{20d0}'..='\u{20ff}'
        | '\u{fe20}'..='\u{fe2f}' => None,
        '\u{17f}' => Some('s'),
        '\u{2010}' | '\u{2011}' => Some('-'),
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(u32::from(c) - 0xfee0),
        _ => Some(c),
    });
    let letters: String = letters.collect();
    letters.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The words of a text in lower case, with one space around each: "Tidak resmi!" is " tidak resmi ".
pub(crate) fn words(text: &str) -> String {
    let folded = fold(text);
    let words: Vec<_> = folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    format!(" {} ", words.join(" "))
}

/// Nothing to see, or an empty place that is not white space. More than the shared rules name.
pub(crate) fn is_hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
            | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

/// No control character (a line break is one), none that is invisible and could hide a word, and no HTML tag.
fn is_plain(text: &str) -> bool {
    let tag = |rest: &str| {
        rest.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?'))
    };
    !text.contains(is_hidden) && !text.split('<').skip(1).any(tag)
}

/// `FactKey` in the contract.
pub(crate) fn is_key(key: &str) -> bool {
    key.starts_with(|c: char| c.is_ascii_lowercase())
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// An https address or a path on the site, as `LinkTarget` in the contract: a browser reads `//host` and `/\host` as
/// another site. Stricter than the contract: the address has a host, and no name before an `@` that looks like one.
pub(crate) fn is_address(text: &str) -> bool {
    let rest = match text.strip_prefix('/') {
        Some(path) => Some(path).filter(|path| !path.starts_with('/')),
        None => text.strip_prefix("https://").filter(|rest| {
            let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
            !host.is_empty() && !host.contains('@')
        }),
    };
    rest.is_some_and(|rest| {
        !rest.contains(|c: char| c == '\\' || c.is_whitespace() || is_hidden(c))
    })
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

/// The site of a network of `Profiles` as the admin names it, and the addresses its pages start with.
fn profile_sites(network: &str) -> (&'static str, &'static [&'static str]) {
    match network {
        "github_org" | "github" => (
            "github.com",
            &["https://github.com/", "https://www.github.com/"],
        ),
        "linkedin" => (
            "linkedin.com",
            &["https://linkedin.com/", "https://www.linkedin.com/"],
        ),
        "threads" => (
            "threads.net / threads.com",
            &[
                "https://threads.net/",
                "https://www.threads.net/",
                "https://threads.com/",
                "https://www.threads.com/",
            ],
        ),
        _ => (
            "instagram.com",
            &["https://instagram.com/", "https://www.instagram.com/"],
        ),
    }
}

/// A page on the site, as `Profiles` in the contract: the slash right after the host leaves no room for a port, user
/// data or a longer host name.
fn is_profile(address: &str, starts: &[&str]) -> bool {
    address.len() <= ADDRESS
        && starts
            .iter()
            .filter_map(|start| address.strip_prefix(start))
            .any(|rest| {
                !rest.is_empty()
                    && rest
                        .bytes()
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
    use crate::content::{Fact, FactGroup, FactSource, FooterGroup, Profiles, Target, from_bundle};
    use crate::rich::{Block, read};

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

    /// The same cases as the rules in `test/i18n.test.ts` of `web`.
    #[test]
    fn nothing_claims_to_be_live() {
        for (text, claim) in [
            ("In real-time", "real-time"),
            ("Realtime view", "realtime"),
            ("DATA NYATA", "data nyata"),
            ("The live database", "live data"),
            ("data asli", "data asli"),
            ("Jam operasional.", "operasional"),
        ] {
            assert_eq!(rules(text), [Rule::LiveClaim(claim)], "{text}");
        }
        for text in ["A real timetable", "Live view", "operations dashboard"] {
            assert_eq!(rules(text), [], "{text}");
        }
    }

    #[test]
    fn no_space_before_a_punctuation_mark() {
        for text in [
            "One .",
            "a , b",
            "Why\u{a0}?",
            "(see 3 )",
            "more …",
            "a  ; b",
        ] {
            assert_eq!(rules(text), [Rule::SpaceBeforeMark], "{text}");
        }
        for text in ["One. Two", "a (b)", "05.06 – 23.31", "/ path", "…"] {
            assert_eq!(rules(text), [], "{text}");
        }
    }

    #[test]
    fn headway_has_its_indonesian_words() {
        let found = of_seed("facts", |body| {
            let Body::Texts(texts) = body else { panic!() };
            for text in texts.0.values_mut() {
                *text = both("Headway 5");
            }
        });
        assert!(!found.is_empty() && found.iter().all(|(_, rule)| *rule == Rule::Headway));
        assert_eq!(rules("Headway 5"), []);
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

    /// What a text can hold that looks like a word or a space of the rules and is not, for a search of exact letters.
    #[test]
    fn look_alikes_do_not_hide_a_word() {
        for (text, rule) in [
            // A line under the r, the capital I of Turkish, a long s, full-width letters.
            ("Not r\u{332}esmi", Rule::OfficialClaim("resmi")),
            ("OFF\u{130}C\u{130}AL", Rule::OfficialClaim("official")),
            ("re\u{17f}mi", Rule::OfficialClaim("resmi")),
            (
                "\u{ff4f}\u{ff46}\u{ff46}\u{ff49}\u{ff43}\u{ff49}\u{ff41}\u{ff4c}",
                Rule::OfficialClaim("official"),
            ),
            ("Data\u{a0}nyata", Rule::LiveClaim("data nyata")),
            ("live  data", Rule::LiveClaim("live data")),
            ("real\u{2011}time", Rule::LiveClaim("real-time")),
        ] {
            assert_eq!(rules(text), [rule], "{text:?}");
        }
    }

    #[test]
    fn invisible_characters_are_not_plain() {
        for c in [
            '\u{85}',
            '\u{34f}',
            '\u{61c}',
            '\u{115f}',
            '\u{1160}',
            '\u{17b4}',
            '\u{180e}',
            '\u{2800}',
            '\u{3164}',
            '\u{fe0f}',
            '\u{feff}',
            '\u{ffa0}',
            '\u{fffa}',
            '\u{1d173}',
            '\u{e0041}',
            '\u{e0100}',
        ] {
            assert_eq!(rules(&format!("a{c}b")), [Rule::NotPlainText], "{c:?}");
        }
    }

    const SHARED: &str = include_str!("../tests/fixtures/content-rules.json");

    fn shared() -> serde_json::Value {
        serde_json::from_str(SHARED).unwrap()
    }

    fn strings(list: &serde_json::Value) -> Vec<&str> {
        let list = list.as_array().unwrap().iter();
        list.map(|text| text.as_str().unwrap()).collect()
    }

    /// The name of a rule on a text in the shared file.
    fn id_of(rule: &Rule) -> &'static str {
        match rule {
            Rule::InLine(_, rule) => id_of(rule),
            Rule::Empty => "empty",
            Rule::NotPlainText => "not_plain",
            Rule::OfficialClaim(_) => "official_claim",
            Rule::Denied(_) => "denied",
            Rule::LiveClaim(_) => "live_claim",
            Rule::SignIn(_) => "sign_in",
            Rule::PageCode(_) => "page_code",
            Rule::SpaceBeforeMark => "space_before_mark",
            Rule::Headway => "headway",
            Rule::Placeholders => "placeholders",
            Rule::FactTime => "fact_time",
            Rule::Superseded(_) => "superseded",
            other => panic!("{other:?} is not a rule of the shared file"),
        }
    }

    #[test]
    fn the_cases_of_the_shared_rules() {
        let shared = shared();
        for list in ["cases", "fact_value_cases"] {
            for case in shared[list].as_array().unwrap() {
                let side = |language: &str| case[language].as_str().unwrap().to_owned();
                let text = Localized {
                    id: side("id"),
                    en: side("en"),
                };
                let mut found = Found {
                    document: "station.BHI",
                    problems: Vec::new(),
                };
                match list {
                    "cases" => found.text("a", &text, FACT_VALUE),
                    _ => found.fact_value("a", &text),
                }
                let found: BTreeSet<_> = found.problems.iter().map(|p| id_of(&p.rule)).collect();
                let broken: BTreeSet<_> = strings(&case["broken"]).into_iter().collect();
                assert_eq!(found, broken, "{case}");
            }
        }
    }

    fn rich_rules(text: &RichText) -> Vec<Problem> {
        let mut found = Found {
            document: "page.about",
            problems: Vec::new(),
        };
        found.rich("intro", text);
        found.problems
    }

    #[test]
    fn the_cases_of_the_shared_rules_for_formatted_text() {
        let shared = shared();
        let cases = shared["rich_text_cases"].as_array().unwrap();
        assert!(cases.len() >= 14);
        for case in cases {
            // As it stands: `RichText` would drop a line without words.
            let side = |language: &str| -> Vec<Block> {
                serde_json::from_value(case[language].clone()).unwrap()
            };
            let found = rich_rules(&RichText {
                id: side("id"),
                en: side("en"),
            });
            let found: BTreeSet<_> = found.iter().map(|p| id_of(&p.rule)).collect();
            let broken: BTreeSet<_> = strings(&case["broken"]).into_iter().collect();
            assert_eq!(found, broken, "{case}");
        }
    }

    #[test]
    fn a_formatted_text_names_each_problem_once() {
        let text = |id: &str| RichText {
            id: read(id),
            en: read("A text"),
        };
        let rules = |id: &str| -> Vec<Rule> {
            let found = rich_rules(&text(id));
            assert!(found.iter().all(|p| p.language == Some("id")), "{id}");
            found.into_iter().map(|p| p.rule).collect()
        };
        let long = format!("- {}\n- {}", "é".repeat(5999), "é".repeat(2));
        assert_eq!(rules(&long[..long.len() - 2]), []);
        assert_eq!(rules(&long), [Rule::TooLong { max: 6000 }]);
        let in_line = |line: &str, rule| Rule::InLine(line.into(), Box::new(rule));
        let claim = || Rule::OfficialClaim("resmi");
        assert_eq!(
            rules("Tidak **resmi**\n\nTidak **resmi**\n\n[resmi](/a)"),
            [in_line("Tidak resmi", claim()), in_line("resmi", claim())]
        );
        let long = format!("{} resmi", "ab ".repeat(20));
        let start = format!("{}…", "ab ".repeat(13) + "a");
        assert_eq!(rules(&long), [in_line(&start, claim())]);
        assert_eq!(rules("[a](/#facts) [b](https://example.org/c)"), []);
        let wrong = |address: &str| Rule::LinkAddress(address.into());
        assert_eq!(
            rules("[a](b) [c](b) **[d](javascript:e)**"),
            [wrong("b"), wrong("javascript:e")]
        );
        let long = format!("/{}", "a".repeat(300));
        let start = format!("{}…", &long[..40]);
        assert_eq!(rules(&format!("[a]({long})")), [wrong(&start)]);
        // A hostile form does not get a page full of them.
        let many: String = (0..99).map(|i| format!("[a]({i}) ")).collect();
        assert_eq!(rules(&many).len(), MOST_IN_TEXT);
        let many: String = (0..99).map(|i| format!("{i} resmi\n")).collect();
        assert_eq!(rules(&many).len(), MOST_IN_TEXT);
    }

    #[test]
    fn the_lists_are_those_of_the_shared_rules() {
        let shared = shared();
        let rules = &shared["rules"];
        assert_eq!(strings(&rules["official_claim"]["words"]), CLAIMS);
        assert_eq!(strings(&rules["denied"]["words"]), DENIED);
        assert_eq!(strings(&rules["live_claim"]["parts"]), LIVE);
        assert_eq!(strings(&rules["sign_in"]["words"]), SIGN_IN);
        assert_eq!(strings(&rules["page_code"]["parts"]), PAGE_CODE);
        assert_eq!(strings(&rules["headway"]["parts"]), [HEADWAY]);
        assert_eq!(strings(&rules["superseded"]["parts"]), SUPERSEDED);
        assert_eq!(rules["space_before_mark"]["marks"], MARKS);
        assert_eq!(shared["navbar_labels"]["max"], NAVBAR);
        for list in strings(&shared["visible_needed"]["lists"]) {
            let hide = |body: &mut Body| match body {
                Body::Links(links) => links.iter_mut().for_each(|link| link.visible = false),
                _ => panic!("links"),
            };
            let found = of_seed(list, hide);
            assert!(matches!(&found[..], [(_, Rule::NoneVisible)]), "{found:?}");
        }
        for range in strings(&rules["not_plain"]["invisible"]) {
            let (first, last) = range.split_once('-').unwrap_or((range, range));
            let code = |hex| u32::from_str_radix(hex, 16).unwrap();
            for c in (code(first)..=code(last)).filter_map(char::from_u32) {
                assert!(is_hidden(c), "{c:?}");
            }
        }
        // `id_of` names them all.
        assert_eq!(rules.as_object().unwrap().len(), 12);
    }

    #[test]
    fn the_shared_rules_are_those_of_platform() {
        let file = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../platform/contracts/cms/content-rules.json"
        );
        match std::fs::read_to_string(file) {
            Ok(text) => assert_eq!(SHARED, text, "copy it to tests/fixtures/"),
            Err(_) => assert!(std::env::var("CMS_REQUIRE_PLATFORM").is_err(), "{file}"),
        }
    }

    #[test]
    fn a_label_is_no_sign_in_but_a_description_may_begin_so() {
        let found = of_seed("app_links", |body| {
            let Body::Links(cards) = body else { panic!() };
            cards[0].label = both("Sign in");
            cards[0].description = Some(both("Sign in to see fetch("));
        });
        let at = |key: &str, rule| (key.to_owned(), rule);
        assert_eq!(
            found,
            [
                at("cards[0].label", Rule::SignIn("sign in")),
                at("cards[0].label", Rule::SignIn("sign in")),
                at("cards[0].description", Rule::PageCode("fetch(")),
                at("cards[0].description", Rule::PageCode("fetch(")),
            ]
        );
    }

    #[test]
    fn rules_of_a_fact_hold_for_its_label_and_value() {
        let found = after(|s| {
            let fact = &mut s.groups[0].facts[0];
            fact.label = both("300\u{a0}m 05:06 05.06");
            fact.value = both("300 m");
            fact.note = Some(both("300 m 05:06 05.06"));
        });
        let superseded = Rule::Superseded("300 m");
        let at = |part: &str| (format!("groups[0].facts[0].{part}"), superseded.clone());
        assert_eq!(found, [at("label"), at("label"), at("value"), at("value")]);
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

    /// The problems of a document of the seed after `change`.
    fn of_seed(document: &str, change: impl FnOnce(&mut Body)) -> Vec<(String, Rule)> {
        let seed = from_bundle(include_bytes!("../seed/bundle.json")).unwrap();
        let (_, mut body) = seed.into_iter().find(|(d, _)| *d == document).unwrap();
        change(&mut body);
        problems(document, &body, day("2026-12-20"))
            .into_iter()
            .map(|p| (p.key, p.rule))
            .collect()
    }

    fn links(change: impl FnOnce(&mut Vec<Link>)) -> Vec<(String, Rule)> {
        of_seed("navbar", |body| match body {
            Body::Links(links) => change(links),
            _ => panic!("links"),
        })
    }

    fn cards(change: impl FnOnce(&mut Vec<Link>)) -> Vec<(String, Rule)> {
        of_seed("app_links", |body| match body {
            Body::Links(links) => change(links),
            _ => panic!("cards"),
        })
    }

    fn footer(change: impl FnOnce(&mut Footer)) -> Vec<(String, Rule)> {
        of_seed("footer", |body| match body {
            Body::Footer(footer) => change(footer),
            _ => panic!("a footer"),
        })
    }

    fn one(key: &str, rule: Rule) -> Vec<(String, Rule)> {
        vec![(key.into(), rule)]
    }

    fn address(href: &str) -> Target {
        Target {
            app: None,
            href: Some(href.into()),
        }
    }

    #[test]
    fn a_link_goes_to_one_app_or_one_address() {
        let wrong = one("links[1].href", Rule::OneTarget);
        assert_eq!(links(|l| l[1].target = Target::default()), wrong);
        assert_eq!(links(|l| l[1].target.href = Some("/a".into())), wrong);
        assert_eq!(
            links(|l| l[1].target.app = Some("grafana".into())),
            one("links[1].app", Rule::UnknownApp)
        );
        assert_eq!(
            cards(|c| c[0].target = Target::default()),
            one("cards[0].href", Rule::OneTarget)
        );
        assert_eq!(
            footer(|f| f.groups[1].links[0].target = Target::default()),
            one("groups[1].links[0].href", Rule::OneTarget)
        );
    }

    #[test]
    fn addresses_of_links() {
        for href in [
            "/",
            "/#facts",
            "/a/b?c=d",
            "https://github.com/mrt3d-sim/web#licence",
            "https://example.org?q=@x",
        ] {
            assert_eq!(links(|l| l[0].target = address(href)), [], "{href}");
        }
        for href in [
            "",
            "facts",
            "#facts",
            "http://example.org/",
            "https://",
            "HTTPS://example.org/",
            "javascript:alert(1)",
            "data:text/html,x",
            "//example.org",
            "/\\example.org",
            "/a\\b",
            "https:\\\\example.org",
            "https://example.org\\@evil.example",
            "https://example.org@evil.example/",
            "https:///example.org",
            "https://?a",
            " /a",
            "/a b",
            "/a\n",
            "/\t/example.org",
            "/a\u{202e}b",
        ] {
            assert_eq!(
                links(|l| l[0].target = address(href)),
                one("links[0].href", Rule::Address),
                "{href:?}"
            );
        }
        let long = |length: usize| format!("/{}", "a".repeat(length - 1));
        assert_eq!(links(|l| l[0].target = address(&long(300))), []);
        assert_eq!(
            links(|l| l[0].target = address(&long(301))),
            one("links[0].href", Rule::TooLong { max: 300 })
        );
    }

    #[test]
    fn links_have_keys_and_texts() {
        assert_eq!(
            links(|l| l[1].key = "viewer".into()),
            one("links[1].key", Rule::KeyRepeated)
        );
        assert_eq!(
            cards(|c| c[1].key = "A b".into()),
            one("cards[1].key", Rule::KeyFormat)
        );
        // Unique in its list only.
        assert_eq!(footer(|f| f.groups[0].links[0].key = "viewer".into()), []);
        assert_eq!(
            footer(|f| f.groups[1].key = f.groups[0].key.clone()),
            one("groups[1].key", Rule::KeyRepeated)
        );
        let long = |max: usize| both(&"a".repeat(max + 1));
        for (found, key, max) in [
            (links(|l| l[0].label = long(24)), "links[0].label", 24),
            (cards(|c| c[0].label = long(24)), "cards[0].label", 24),
            (
                cards(|c| c[0].description = Some(long(140))),
                "cards[0].description",
                140,
            ),
            (footer(|f| f.note = long(120)), "footer.note", 120),
            (
                footer(|f| f.groups[0].title = long(40)),
                "groups[0].title",
                40,
            ),
            (
                footer(|f| f.groups[0].links[0].label = long(80)),
                "groups[0].links[0].label",
                80,
            ),
        ] {
            let expected = (key.to_owned(), Rule::TooLong { max });
            assert_eq!(found, [expected.clone(), expected]);
        }
        assert_eq!(
            cards(|c| c[0].description = None),
            vec![("cards[0].description".to_owned(), Rule::Empty); 2]
        );
        let found = links(|l| l[0].description = Some(both("x")));
        assert!(matches!(&found[..], [(_, Rule::Shape(_))]), "{found:?}");
    }

    #[test]
    fn profiles_are_https_pages_on_their_own_site() {
        let set = |network: &str, address: &str| {
            footer(|f| {
                f.profiles = Profiles::default();
                let field = match network {
                    "github_org" => &mut f.profiles.github_org,
                    "github" => &mut f.profiles.github,
                    "linkedin" => &mut f.profiles.linkedin,
                    "threads" => &mut f.profiles.threads,
                    _ => &mut f.profiles.instagram,
                };
                *field = address.into();
            })
        };
        // Empty: not shown, so nothing to check.
        assert_eq!(footer(|f| f.profiles = Profiles::default()), []);
        for (network, address) in [
            ("github_org", "https://github.com/mrt3d-sim"),
            ("github", "https://www.github.com/someone/"),
            ("linkedin", "https://www.linkedin.com/in/some-one-123"),
            ("linkedin", "https://linkedin.com/in/someone/?locale=en_US"),
            ("threads", "https://www.threads.net/@some.one"),
            ("threads", "https://threads.com/@some_one"),
            ("instagram", "https://www.instagram.com/some.one/?igsh=abc"),
            ("instagram", "https://instagram.com/someone"),
        ] {
            assert_eq!(set(network, address), [], "{address}");
        }
        for (network, address, site) in [
            ("github_org", "http://github.com/mrt3d-sim", "github.com"),
            ("github", "https://github.com/", "github.com"),
            ("github", "https://github.com", "github.com"),
            ("github", "https://gist.github.com/someone", "github.com"),
            ("github", "https://github.com.example.org/x", "github.com"),
            ("github", "https://github.com@example.org/x", "github.com"),
            ("github", "https://github.com:8443/x", "github.com"),
            (
                "github",
                "https://example.org/https://github.com/x",
                "github.com",
            ),
            ("github", " https://github.com/x", "github.com"),
            ("github", "https://github.com/a b", "github.com"),
            ("github", "https://github.com/\"><script>", "github.com"),
            ("linkedin", "https://github.com/someone", "linkedin.com"),
            (
                "linkedin",
                "https://id.linkedin.com/in/someone",
                "linkedin.com",
            ),
            (
                "threads",
                "https://threads.org/@x",
                "threads.net / threads.com",
            ),
            ("instagram", "https://instagr.am/someone", "instagram.com"),
            ("instagram", "javascript:alert(1)", "instagram.com"),
        ] {
            let key = format!("footer.{network}");
            assert_eq!(
                set(network, address),
                one(&key, Rule::Profile(site)),
                "{address}"
            );
        }
        let long = format!("https://github.com/{}", "a".repeat(281));
        assert_eq!(long.len(), 300);
        assert_eq!(set("github", &long), []);
        let key = "footer.github";
        assert_eq!(
            set("github", &format!("{long}a")),
            one(key, Rule::Profile("github.com"))
        );
    }

    #[test]
    fn the_lists_have_the_sizes_of_the_contract() {
        let fill = |list: &mut Vec<Link>, count: usize| {
            list.truncate(1);
            list[0].label = both("Label");
            for i in 1..count {
                let key = format!("link-{i}");
                list.push(Link {
                    key,
                    ..list[0].clone()
                });
            }
        };
        assert_eq!(links(Vec::clear), one("links", Rule::NoEntries));
        assert_eq!(links(|l| fill(l, 8)), []);
        assert_eq!(
            links(|l| fill(l, 9)),
            one("links", Rule::TooMany { max: 8 })
        );
        assert_eq!(cards(Vec::clear), one("cards", Rule::NoEntries));
        assert_eq!(
            cards(|c| fill(c, 9)),
            one("cards", Rule::TooMany { max: 8 })
        );
        assert_eq!(
            footer(|f| f.groups[0].links.clear()),
            one("groups[0].links", Rule::NoEntries)
        );
        assert_eq!(footer(|f| fill(&mut f.groups[0].links, 10)), []);
        assert_eq!(
            footer(|f| fill(&mut f.groups[0].links, 11)),
            one("groups[0].links", Rule::TooMany { max: 10 })
        );
        assert_eq!(footer(|f| f.groups.clear()), one("groups", Rule::NoEntries));
        assert_eq!(
            footer(|f| {
                for i in f.groups.len()..7 {
                    f.groups.push(FooterGroup {
                        key: format!("group-{i}"),
                        ..f.groups[0].clone()
                    });
                }
            }),
            one("groups", Rule::TooMany { max: 6 })
        );
    }

    #[test]
    fn the_navbar_has_a_visible_link() {
        assert_eq!(
            links(|l| l.iter_mut().skip(1).for_each(|l| l.visible = false)),
            []
        );
        assert_eq!(
            links(|l| l.iter_mut().for_each(|l| l.visible = false)),
            one("links", Rule::NoneVisible)
        );
    }

    #[test]
    fn one_card_is_visible() {
        assert_eq!(
            cards(|l| l.iter_mut().skip(1).for_each(|l| l.visible = false)),
            []
        );
        assert_eq!(
            cards(|l| l.iter_mut().for_each(|l| l.visible = false)),
            one("cards", Rule::NoneVisible)
        );
    }

    #[test]
    fn the_shown_labels_of_the_navbar_fit_in_one_line() {
        let label = |link: &mut Link, length: usize| link.label.id = "x".repeat(length);
        let four = |lengths: [usize; 4]| {
            move |links: &mut Vec<Link>| {
                links.truncate(4);
                links.iter_mut().zip(lengths).for_each(|(l, n)| {
                    l.visible = true;
                    label(l, n);
                });
            }
        };
        assert_eq!(links(four([15, 15, 15, 15])), []);
        let too_long = Rule::Labels {
            language: "id",
            length: 61,
            max: 60,
        };
        assert_eq!(links(four([16, 15, 15, 15])), one("links", too_long));
        let hidden = |links: &mut Vec<Link>| {
            four([16, 15, 15, 15])(links);
            links[0].visible = false;
        };
        assert_eq!(links(hidden), []);
    }

    #[test]
    fn the_story_has_every_chapter_once() {
        let order = |chapters: &[&str]| {
            of_seed("story_order", |body| {
                *body = Body::Order(chapters.iter().map(|c| (*c).into()).collect());
            })
        };
        assert_eq!(order(&["dashboard", "incident", "clock", "view"]), []);
        for wrong in [
            &[][..],
            &["view", "clock", "incident"],
            &["view", "clock", "incident", "view"],
            &["view", "clock", "incident", "other"],
            &["view", "clock", "incident", "dashboard", "view"],
        ] {
            assert_eq!(order(wrong), one("chapters", Rule::Chapters));
        }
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
