//! Finds the station description of the source page, pasted into a text (decision 208). That text must not be in this repo, so
//! `copied.sha256` holds only the hashes of its shingles: every run of `SIZE` words.
//!
//! New hashes: `CMS_DENY_SOURCE=<file> cargo test --lib print_hashes -- --ignored --nocapture | grep -oE '[0-9a-f]{64}'`

use std::{collections::HashSet, sync::LazyLock};

use sha2::{Digest, Sha256};

/// A shorter text never matches; that is accepted.
const SIZE: usize = 8;

type Hash = [u8; 32];

static HASHES: LazyLock<HashSet<Hash>> = LazyLock::new(|| {
    let stored = include_str!("copied.sha256").lines().map(|line| {
        let byte = |i| u8::from_str_radix(&line[2 * i..2 * i + 2], 16);
        std::array::from_fn(|i| byte(i).expect("copied.sha256 has lines of 64 hex digits"))
    });
    #[cfg(test)]
    let stored = stored.chain(hashes(tests::MADE_UP));
    stored.collect()
});

/// The first copied words in a text that went through `validate::words`.
pub fn find(words: &str) -> Option<String> {
    shingles(words).find(|shingle| HASHES.contains(&hash(shingle)))
}

fn shingles(words: &str) -> impl Iterator<Item = String> {
    let words: Vec<_> = words.split_whitespace().collect();
    (SIZE..=words.len()).map(move |end| words[end - SIZE..end].join(" "))
}

fn hash(shingle: &str) -> Hash {
    Sha256::digest(shingle).into()
}

#[cfg(test)]
fn hashes(words: &str) -> impl Iterator<Item = Hash> {
    shingles(words).map(|shingle| hash(&shingle))
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, env, fs, path::Path};

    use super::*;
    use crate::validate::words;

    /// Normalised, and its hashes are only in the list of the unit tests.
    pub const MADE_UP: &str = "seekor kucing oranye tidur di atas meja kayu dekat jendela besar";

    fn hex(hash: Hash) -> String {
        hash.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// The hashes of the description as `copied.sha256` has them. What stands before the first heading (a line that ends
    /// with a colon) and the headings are not part of it. The rest is one text, as if the whole page was pasted.
    fn hashes_of_the_file() -> Option<BTreeSet<String>> {
        let default = "../_research/reference/bhi-2026-12-16/text/station-description.md";
        let file = env::var("CMS_DENY_SOURCE").unwrap_or(default.into());
        let text = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(file)).ok()?;
        let is_heading = |line: &&str| line.trim_end().ends_with(':');
        let lines = text.lines().skip_while(|line| !is_heading(line));
        let description: Vec<_> = lines.filter(|line| !is_heading(line)).collect();
        Some(hashes(&words(&description.join(" "))).map(hex).collect())
    }

    #[test]
    fn eight_equal_words_in_a_row_are_found() {
        let first = "seekor kucing oranye tidur di atas meja kayu";
        for (text, found) in [
            (MADE_UP, Some(first)),
            (
                "Seekor KUCING oranye -- tidur, di atas: meja\u{a0}kayu!",
                Some(first),
            ),
            (
                "Kemarin kami melihat kucing oranye tidur di atas meja kayu dekat pintu rumah.",
                Some("kucing oranye tidur di atas meja kayu dekat"),
            ),
            ("Seekor kucing oranye tidur di atas meja", None),
            (
                "Seekor kucing oranye tidur di atas meja besi dekat jendela besar",
                None,
            ),
            ("", None),
        ] {
            assert_eq!(find(&words(text)).as_deref(), found, "{text}");
        }
    }

    #[test]
    fn the_stored_hashes_are_those_of_the_description() {
        let Some(hashes) = hashes_of_the_file() else {
            eprintln!("skipped: the description is not on this machine");
            return;
        };
        let stored: Vec<_> = include_str!("copied.sha256").lines().collect();
        // No `assert_eq`: hashes say nothing to a reader.
        assert!(hashes.iter().eq(&stored), "copied.sha256 is out of date");
    }

    #[test]
    #[ignore = "prints the content of copied.sha256"]
    fn print_hashes() {
        for hash in hashes_of_the_file().expect("CMS_DENY_SOURCE names the description") {
            println!("{hash}");
        }
    }
}
