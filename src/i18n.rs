//! The texts of the admin interface, from `i18n/id.json` and `i18n/en.json`. A page carries both languages and the
//! style sheet shows one, so switching needs no request and loses nothing that somebody typed.

use std::{collections::BTreeMap, fmt::Display, sync::LazyLock};

use leptos::prelude::*;
use time::{Date, OffsetDateTime};

use crate::{auth::COMMAND_LINE, content::Localized, islands::both, validate::jakarta};

type Catalog = BTreeMap<String, String>;

/// The second file of a language has the sign-in wording, which is allowed only in `src/auth/`.
const FILES: [[&str; 2]; 2] = [
    [
        include_str!("../i18n/id.json"),
        include_str!("auth/i18n/id.json"),
    ],
    [
        include_str!("../i18n/en.json"),
        include_str!("auth/i18n/en.json"),
    ],
];

static CATALOGS: LazyLock<[Catalog; 2]> = LazyLock::new(|| {
    let read = |json: &str| -> Catalog {
        serde_json::from_str(json).expect("the tests read every catalog")
    };
    FILES.map(|files| files.into_iter().flat_map(read).collect())
});

/// The text of a key. An unknown one shows as itself; the tests look for those.
pub fn t(key: &str) -> Localized {
    let [id, en] = &*CATALOGS;
    let text = |catalog: &Catalog| catalog.get(key).map_or(key, String::as_str).to_owned();
    Localized {
        id: text(id),
        en: text(en),
    }
}

/// The view of a key.
pub fn tr(key: &str) -> AnyView {
    both(t(key))
}

/// The word for a code of `auth`, or the code itself when this version has none. `kind` is the start of its key.
pub fn word(kind: &str, code: &str) -> Localized {
    let key = format!("{kind}{code}");
    match CATALOGS[0].contains_key(&key) {
        true => t(&key),
        false => same(code),
    }
}

/// Who saved or published something: a username, or the command line.
pub fn author(login: &str) -> Localized {
    match login {
        COMMAND_LINE => t("author.command_line"),
        login => same(login),
    }
}

/// Several texts as one.
pub fn join(texts: &[Localized], between: &str) -> Localized {
    let side = |of: fn(&Localized) -> &str| texts.iter().map(of).collect::<Vec<_>>().join(between);
    Localized {
        id: side(|text| &text.id),
        en: side(|text| &text.en),
    }
}

/// The same text in both languages.
pub fn same(text: impl Display) -> Localized {
    Localized {
        id: text.to_string(),
        en: text.to_string(),
    }
}

impl Localized {
    /// Puts a value in the place of `{name}`.
    pub fn with(self, name: &str, value: impl Into<Localized>) -> Self {
        let (place, value) = (format!("{{{name}}}"), value.into());
        Self {
            id: self.id.replace(&place, &value.id),
            en: self.en.replace(&place, &value.en),
        }
    }
}

impl From<&str> for Localized {
    fn from(text: &str) -> Self {
        same(text)
    }
}

impl From<i32> for Localized {
    fn from(number: i32) -> Self {
        same(number)
    }
}

impl From<usize> for Localized {
    fn from(number: usize) -> Self {
        same(number)
    }
}

/// "19 Desember 2026 14.05 WIB"
pub fn moment(at: OffsetDateTime) -> Localized {
    let at = jakarta(at);
    let month = t(&format!("month.{}", u8::from(at.month())));
    let (day, year, hour, minute) = (at.day(), at.year(), at.hour(), at.minute());
    Localized {
        id: format!("{day} {} {year} {hour:02}.{minute:02} WIB", month.id),
        en: format!("{day} {} {year} {hour:02}:{minute:02} WIB", month.en),
    }
}

/// "1 Desember 2026"
pub fn day(date: Date) -> Localized {
    same("{day} {month} {year}")
        .with("day", i32::from(date.day()))
        .with("month", t(&format!("month.{}", u8::from(date.month()))))
        .with("year", date.year())
}

/// "1.126", and "1,126" in English.
pub fn number(number: i32) -> Localized {
    let digits = number.to_string();
    let mut grouped = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    Localized {
        id: grouped.replace(',', "."),
        en: grouped,
    }
}

/// "12,3 kB", and "12.3 kB" in English.
pub fn kilobytes(bytes: i32) -> Localized {
    let en = format!("{:.1} kB", f64::from(bytes) / 1000.0);
    Localized {
        id: en.replace('.', ","),
        en,
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, fs};

    use super::*;
    use crate::content::{DOCUMENTS, TEXTS};

    /// Every string literal of the sources after one of `starts`, up to its end or its first `{`.
    fn keys_in_sources(starts: &[&str]) -> Vec<String> {
        let folders = ["src", "src/admin", "src/auth"];
        let files = folders.iter().flat_map(|folder| {
            let folder = format!("{}/{folder}", env!("CARGO_MANIFEST_DIR"));
            fs::read_dir(folder)
                .unwrap()
                .map(|file| file.unwrap().path())
        });
        let mut keys = Vec::new();
        for file in files.filter(|file| file.extension().is_some_and(|e| e == "rs")) {
            let source = fs::read_to_string(&file).unwrap();
            for start in starts {
                for (i, _) in source.match_indices(start) {
                    // Not the end of another name, such as `assert(`.
                    if source[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
                        continue;
                    }
                    let rest = &source[i + start.len()..];
                    let end = rest.find(['"', '{']).unwrap();
                    keys.push(rest[..end].to_owned());
                }
            }
        }
        keys
    }

    #[test]
    fn both_catalogs_have_the_same_keys_and_places() {
        let [id, en] = &*CATALOGS;
        assert!(id.keys().eq(en.keys()));
        let sizes =
            |files: [&str; 2]| files.map(|f| serde_json::from_str::<Catalog>(f).unwrap().len());
        let [main, sign_in] = sizes(FILES[0]);
        assert_eq!(sizes(FILES[1]), [main, sign_in]);
        assert_eq!(id.len(), main + sign_in, "a key is in both files");
        let places = |text: &str| -> BTreeSet<String> {
            let places = text.split('{').skip(1);
            places
                .map(|p| p.split('}').next().unwrap().into())
                .collect()
        };
        for (key, text) in id {
            assert_eq!(places(text), places(&en[key]), "{key}");
        }
    }

    #[test]
    fn every_key_in_the_code_exists_and_every_key_is_used() {
        let [id, _] = &*CATALOGS;
        let used = keys_in_sources(&[
            "t(\"",
            "tr(\"",
            "t(&format!(\"",
            "tr(&format!(\"",
            "word(\"",
        ]);
        assert!(used.len() > 50);
        for key in &used {
            let exists = match key.strip_suffix('.') {
                Some(_) => id.keys().any(|k| k.starts_with(key)),
                None => id.contains_key(key),
            };
            assert!(exists, "{key} is not in the catalogs");
        }
        let is_used = |key: &&String| {
            used.iter()
                .any(|u| u == *key || (u.ends_with('.') && key.starts_with(u)))
        };
        let unused: Vec<_> = id.keys().filter(|key| !is_used(key)).collect();
        assert!(unused.is_empty(), "not used: {unused:?}");
        for field in &TEXTS {
            assert!(
                id.contains_key(&format!("field.{}", field.key)),
                "{}",
                field.key
            );
        }
        for document in DOCUMENTS {
            assert!(id.contains_key(&format!("document.{document}")));
            assert!(id.contains_key(&format!("where.{document}")));
        }
    }

    #[test]
    fn texts_follow_the_copy_rules() {
        for (key, text) in CATALOGS.iter().flatten() {
            assert!(!text.trim().is_empty() && text.trim() == text, "{key}");
            for mark in ['.', ',', ':', ';', '!', '?', ')', '…'] {
                assert!(
                    !text.contains(&format!(" {mark}")),
                    "{key}: space before {mark}"
                );
            }
            assert!(!text.contains('!'), "{key}");
            // NFR-23: only the disclaimer may say it.
            let lower = text.to_lowercase();
            let claims = lower.contains("resmi") || lower.contains("official");
            assert_eq!(claims, key == "disclaimer", "{key}");
        }
    }

    #[test]
    fn moments_are_in_jakarta() {
        let at = OffsetDateTime::from_unix_timestamp(1_798_738_500).unwrap();
        let text = moment(at);
        assert_eq!(text.id, "1 Januari 2027 00.35 WIB");
        assert_eq!(text.en, "1 January 2027 00:35 WIB");
    }

    #[test]
    fn numbers_follow_the_language() {
        for (n, id, en) in [
            (0, "0", "0"),
            (163, "163", "163"),
            (1_126, "1.126", "1,126"),
            (12_345_678, "12.345.678", "12,345,678"),
        ] {
            let text = number(n);
            assert_eq!((text.id.as_str(), text.en.as_str()), (id, en));
        }
        let size = kilobytes(12_345);
        assert_eq!((size.id.as_str(), size.en.as_str()), ("12,3 kB", "12.3 kB"));
    }
}
