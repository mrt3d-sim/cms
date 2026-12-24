//! The formatted text of a page: the blocks of the contract, the rows that an editor works on, and the small Markdown
//! that a form carries, so that a page can be saved without scripts. The server and the browser use the same code.

use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize};

use crate::content::Localized;

pub mod editing;
pub mod paste;

/// `RichText` in the contract. What is read is brought into its one form at once.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RichText {
    #[serde(deserialize_with = "tidied")]
    pub id: Vec<Block>,
    #[serde(deserialize_with = "tidied")]
    pub en: Vec<Block>,
}

impl RichText {
    /// As a form carries it and a comparison takes it.
    pub fn markdown(&self) -> Localized {
        Localized {
            id: write(&self.id),
            en: write(&self.en),
        }
    }
}

fn tidied<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Block>, D::Error> {
    Vec::deserialize(deserializer).map(|found: Vec<Block>| blocks(&rows(&found)))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
pub enum Block {
    Paragraph {
        text: Line,
    },
    Heading {
        /// 1 or 2.
        level: u8,
        text: Line,
    },
    List {
        ordered: bool,
        items: Vec<Line>,
    },
    Quote {
        text: Line,
    },
}

/// The words of one block or of one item, in pieces that differ in more than their text.
pub type Line = Vec<Span>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Span {
    pub text: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub bold: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub italic: bool,
    /// Shared by the pieces of a link, which can be as many as its characters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub href: Option<Arc<str>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Paragraph,
    /// Level 1 or 2.
    Heading(u8),
    Bullet,
    Number,
    Quote,
}

impl Kind {
    pub fn is_list(self) -> bool {
        matches!(self, Self::Bullet | Self::Number)
    }
}

/// A block, or one item of a list.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Row {
    pub kind: Kind,
    pub text: Line,
}

pub fn rows(blocks: &[Block]) -> Vec<Row> {
    let mut rows = Vec::new();
    for block in blocks {
        let (kind, lines) = match block {
            Block::Paragraph { text } => (Kind::Paragraph, std::slice::from_ref(text)),
            Block::Heading { level, text } => {
                let level = (*level).clamp(1, 2);
                (Kind::Heading(level), std::slice::from_ref(text))
            }
            Block::List { ordered, items } if *ordered => (Kind::Number, &items[..]),
            Block::List { items, .. } => (Kind::Bullet, &items[..]),
            Block::Quote { text } => (Kind::Quote, std::slice::from_ref(text)),
        };
        rows.extend(lines.iter().map(|text| Row {
            kind,
            text: text.clone(),
        }));
    }
    rows
}

/// The one form that the contract has for a text. A row without words goes.
pub fn blocks(rows: &[Row]) -> Vec<Block> {
    let mut blocks = Vec::new();
    for Row { kind, text } in rows {
        let text = tidy(text);
        if text.is_empty() {
            continue;
        }
        let is_number = *kind == Kind::Number;
        match (kind, blocks.last_mut()) {
            (Kind::Bullet | Kind::Number, Some(Block::List { ordered, items }))
                if *ordered == is_number =>
            {
                items.push(text);
            }
            (Kind::Bullet | Kind::Number, _) => blocks.push(Block::List {
                ordered: is_number,
                items: vec![text],
            }),
            (Kind::Paragraph, _) => blocks.push(Block::Paragraph { text }),
            (Kind::Heading(level), _) => blocks.push(Block::Heading {
                level: *level,
                text,
            }),
            (Kind::Quote, _) => blocks.push(Block::Quote { text }),
        }
    }
    blocks
}

/// The words of a line without their marks.
pub fn words(line: &[Span]) -> String {
    line.iter().map(|span| span.text.as_str()).collect()
}

/// The characters of all words, which is what counts against a maximum.
pub fn length(rows: &[Row]) -> usize {
    let spans = rows.iter().flat_map(|row| &row.text);
    spans.map(|span| span.text.chars().count()).sum()
}

/// A line cut where its address changes: neighbours with the same one are one link.
pub fn links(line: &[Span]) -> impl Iterator<Item = (Option<&str>, &[Span])> {
    line.chunk_by(|a, b| a.href == b.href)
        .map(|spans| (spans[0].href.as_deref(), spans))
}

/// What a character has beside itself.
#[derive(Clone, Copy, Default, PartialEq)]
struct Mark<'a> {
    bold: bool,
    italic: bool,
    href: Option<&'a Arc<str>>,
}

impl<'a> Mark<'a> {
    fn of(span: &'a Span) -> Self {
        Self {
            bold: span.bold,
            italic: span.italic,
            href: span.href.as_ref(),
        }
    }

    fn common(self, other: Self) -> Self {
        Self {
            bold: self.bold && other.bold,
            italic: self.italic && other.italic,
            href: self.href.filter(|_| self.href == other.href),
        }
    }
}

fn tidy(line: &[Span]) -> Line {
    let characters = line.iter().flat_map(|span| {
        let space = |c: char| if c.is_whitespace() { ' ' } else { c };
        let characters = span.text.chars().map(space);
        characters.map(|c| (c, Mark::of(span)))
    });
    let mut text: Vec<_> = characters.collect();
    let is_word = |(c, _): &(char, Mark)| *c != ' ';
    let ends = (text.iter().position(is_word)).zip(text.iter().rposition(is_word));
    let Some((first, last)) = ends else {
        return Line::new();
    };
    // White space keeps only what it shares with all before it up to a word and, on the way back, with all after it.
    let mut neighbour = text[first].1;
    for i in (first..=last).chain((first..=last).rev()) {
        if text[i].0 == ' ' {
            text[i].1 = text[i].1.common(neighbour);
        }
        neighbour = text[i].1;
    }
    text[first..=last]
        .chunk_by(|(_, a), (_, b)| a == b)
        .map(|piece| {
            let mark = piece[0].1;
            Span {
                text: piece.iter().map(|(c, _)| c).collect(),
                bold: mark.bold,
                italic: mark.italic,
                href: mark.href.cloned(),
            }
        })
        .collect()
}

/// The Markdown of a text: one line for each row, with `**bold**`, `*italic*` and `[words](address)`. `read` gives the
/// same text back.
pub fn write(blocks: &[Block]) -> String {
    let mut markdown = String::new();
    let (mut before, mut number) = (None, 0);
    for Row { kind, text } in rows(blocks) {
        let goes_on = kind.is_list() && before == Some(kind);
        if before.is_some() {
            markdown.push_str(if goes_on { "\n" } else { "\n\n" });
        }
        number = if goes_on { number + 1 } else { 1 };
        before = Some(kind);
        let mut line = write_line(&text);
        match kind {
            Kind::Heading(1) => markdown.push_str("# "),
            Kind::Heading(_) => markdown.push_str("## "),
            Kind::Bullet => markdown.push_str("- "),
            Kind::Number => markdown.push_str(&format!("{number}. ")),
            Kind::Quote => markdown.push_str("> "),
            // Words that look like one of these get a backslash: "1\. Januari".
            Kind::Paragraph if marker(&line).is_some() => {
                let end = line.find(' ').unwrap_or(line.len());
                line.insert(end - 1, '\\');
            }
            Kind::Paragraph => {}
        }
        markdown.push_str(&line);
    }
    markdown
}

fn write_line(line: &[Span]) -> String {
    let mut markdown = String::new();
    let mut now = Mark::default();
    let marks = line.iter().map(Mark::of).chain([Mark::default()]);
    let texts = line.iter().map(|span| span.text.as_str()).chain([""]);
    for (next, text) in marks.zip(texts) {
        let is_other_link = now.href != next.href;
        if let Some(address) = now.href.filter(|_| is_other_link) {
            markdown.push_str("](");
            escape(&mut markdown, address, &['\\', '(', ')']);
            markdown.push(')');
        }
        let stars = usize::from(now.italic != next.italic) + 2 * usize::from(now.bold != next.bold);
        markdown.push_str(&"***"[..stars]);
        if is_other_link && next.href.is_some() {
            markdown.push('[');
        }
        escape(&mut markdown, text, &['\\', '*', '[', ']']);
        now = next;
    }
    markdown
}

fn escape(markdown: &mut String, text: &str, special: &[char]) {
    for c in text.chars() {
        if special.contains(&c) {
            markdown.push('\\');
        }
        markdown.push(c);
    }
}

/// The text of a small Markdown, whatever it is: what has no meaning here stays as characters. Every line is a row of its
/// own, and an empty one says nothing.
pub fn read(markdown: &str) -> Vec<Block> {
    let row = |line: &str| {
        let line = line.trim();
        let (kind, text) = marker(line).unwrap_or((Kind::Paragraph, line));
        let text = read_line(text);
        Row { kind, text }
    };
    let rows: Vec<_> = markdown.lines().map(row).collect();
    blocks(&rows)
}

/// What the first word of a line makes of it, and the rest of the line.
fn marker(line: &str) -> Option<(Kind, &str)> {
    let (marker, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let number = marker.strip_suffix(['.', ')']).unwrap_or_default();
    // Four digits are a year.
    let is_number = (1..=3).contains(&number.len()) && number.bytes().all(|b| b.is_ascii_digit());
    let kind = match marker {
        "#" => Kind::Heading(1),
        "##" | "###" | "####" | "#####" | "######" => Kind::Heading(2),
        "-" | "*" | "+" => Kind::Bullet,
        ">" => Kind::Quote,
        _ if is_number => Kind::Number,
        _ => return None,
    };
    Some((kind, rest))
}

/// More than an address may have, also with a backslash before each character.
const LONGEST_ADDRESS: usize = 1000;

#[derive(Clone, Copy, Default)]
struct Character {
    /// `None` for one that turned out to be a mark.
    c: Option<char>,
    bold: bool,
    italic: bool,
    /// Its place in the list of addresses.
    link: Option<usize>,
}

/// Up to three stars, which can begin or end a mark: one for italic, two for bold, three for both.
struct Stars {
    /// The place of the first one.
    at: usize,
    count: usize,
    begins: bool,
    ends: bool,
    /// How many of them are marks. The others stay characters.
    used: usize,
}

/// Takes a time that grows with the length of the line and not faster: a form is read before anybody knows who sent it.
fn read_line(markdown: &str) -> Line {
    let mut characters: Vec<Character> = Vec::new();
    let mut stars: Vec<Stars> = Vec::new();
    let mut addresses: Vec<Arc<str>> = Vec::new();
    // The last `[` without its `]`.
    let mut bracket = None;
    let mut before = ' ';
    let mut rest = markdown;
    while let Some(first) = rest.chars().next() {
        let (mut c, mut length) = (first, first.len_utf8());
        let mut count = 1;
        match first {
            '\\' => {
                let next = rest[length..].chars().next();
                if let Some(escaped) = next.filter(char::is_ascii_punctuation) {
                    c = escaped;
                    length += 1;
                }
            }
            '*' => {
                count = rest.len() - rest.trim_start_matches('*').len();
                length = count;
                let after = rest[length..].chars().next().unwrap_or(' ');
                if count <= 3 {
                    stars.push(Stars {
                        at: characters.len(),
                        count,
                        begins: !after.is_whitespace(),
                        ends: !before.is_whitespace(),
                        used: 0,
                    });
                }
            }
            '[' => bracket = Some(characters.len()),
            ']' => {
                let link = bracket.take().and_then(|at| {
                    let is_word = |c: &Character| c.c.is_some_and(|c| !c.is_whitespace());
                    let has_words = characters[at + 1..].iter().any(is_word);
                    let address = rest[1..].strip_prefix('(').filter(|_| has_words)?;
                    Some((at, read_address(address)?))
                });
                if let Some((at, (address, length))) = link {
                    characters[at].c = None;
                    for character in &mut characters[at + 1..] {
                        character.link = Some(addresses.len());
                    }
                    addresses.push(address.into());
                    before = ')';
                    rest = &rest[2 + length..];
                    continue;
                }
            }
            _ => {}
        }
        let character = Character {
            c: Some(c),
            ..Default::default()
        };
        characters.extend((0..count).map(|_| character));
        before = c;
        rest = &rest[length..];
    }
    pair(&mut characters, &mut stars, 2, |c| c.bold = true);
    pair(&mut characters, &mut stars, 1, |c| c.italic = true);
    for Stars { at, used, .. } in stars {
        characters[at..at + used]
            .iter_mut()
            .for_each(|c| c.c = None);
    }
    let marks = |c: &Character| (c.bold, c.italic, c.link);
    let pieces = characters.chunk_by(|a, b| marks(a) == marks(b));
    let span = |piece: &[Character]| Span {
        text: piece.iter().filter_map(|c| c.c).collect(),
        bold: piece[0].bold,
        italic: piece[0].italic,
        href: piece[0].link.map(|link| addresses[link].clone()),
    };
    pieces.map(span).collect()
}

/// Finds for one mark, which is `worth` that many stars, where it begins and where it ends.
fn pair(characters: &mut [Character], stars: &mut [Stars], worth: usize, mark: fn(&mut Character)) {
    let mut open: Option<usize> = None;
    for i in 0..stars.len() {
        if stars[i].count & worth == 0 {
            continue;
        }
        match open {
            Some(first) if stars[i].ends => {
                let from = stars[first].at + stars[first].count;
                characters[from..stars[i].at].iter_mut().for_each(mark);
                stars[first].used += worth;
                stars[i].used += worth;
                open = None;
            }
            _ if stars[i].begins => open = Some(i),
            _ => {}
        }
    }
}

/// The address after `](`, up to the `)` that ends it, and the length of both. One that is far too long is cut there and
/// not left as text, so that the rule on addresses finds it.
fn read_address(markdown: &str) -> Option<(String, usize)> {
    let mut address = String::new();
    let mut depth = 0;
    let mut characters = markdown.char_indices().peekable();
    while let Some((i, c)) = characters.next() {
        let escaped = match c {
            '\\' => characters.next_if(|(_, c)| c.is_ascii_punctuation()),
            _ => None,
        };
        match c {
            _ if i >= LONGEST_ADDRESS => return Some((address, i)),
            ')' if depth == 0 => return Some((address.trim().to_owned(), i + 1)),
            ')' => depth -= 1,
            '(' => depth += 1,
            _ => {}
        }
        address.push(escaped.map_or(c, |(_, c)| c));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A text in a short form: `p`, `h1`, `h2`, `ul`, `ol`, `q`, and its pieces as `b`, `i` and `<address>`.
    fn shape(blocks: &[Block]) -> String {
        let line = |line: &Line| {
            let span = |span: &Span| {
                let bold = if span.bold { "b" } else { "" };
                let italic = if span.italic { "i" } else { "" };
                let href = span.href.as_ref().map(|href| format!("<{href}>"));
                format!("{bold}{italic}{}'{}'", href.unwrap_or_default(), span.text)
            };
            line.iter().map(span).collect::<Vec<_>>().join(" ")
        };
        let block = |block: &Block| match block {
            Block::Paragraph { text } => format!("p {}", line(text)),
            Block::Heading { level, text } => format!("h{level} {}", line(text)),
            Block::Quote { text } => format!("q {}", line(text)),
            Block::List { ordered, items } => {
                let items: Vec<_> = items.iter().map(line).collect();
                let kind = if *ordered { "ol" } else { "ul" };
                format!("{kind} {}", items.join(" / "))
            }
        };
        blocks.iter().map(block).collect::<Vec<_>>().join(" | ")
    }

    #[test]
    fn markdown_is_read_as_people_write_it() {
        for (markdown, blocks) in [
            ("", ""),
            (" \n\t\n", ""),
            ("Satu\nDua\r\n\r\nTiga", "p 'Satu' | p 'Dua' | p 'Tiga'"),
            ("# A\n## B\n### C\n#D", "h1 'A' | h2 'B' | h2 'C' | p '#D'"),
            ("- a\n* b\n\n+ c", "ul 'a' / 'b' / 'c'"),
            ("1. a\n7) b\n- c", "ol 'a' / 'b' | ul 'c'"),
            ("> a\n> b", "q 'a' | q 'b'"),
            ("-\n#\n1.\n>", ""),
            ("-a\n1.a\n2026. a", "p '-a' | p '1.a' | p '2026. a'"),
            ("12. a\n345. b", "ol 'a' / 'b'"),
            ("- - a", "ul '- a'"),
            ("a **b** *c* ***d***", "p 'a ' b'b' ' ' i'c' ' ' bi'd'"),
            ("**a *b* c**", "p b'a ' bi'b' b' c'"),
            ("**a***b*", "p b'a' i'b'"),
            ("2 * 3 * 4, a* b", "p '2 * 3 * 4, a* b'"),
            ("**a, *b", "p '**a, *b'"),
            ("***a** b", "p '*' b'a' ' b'"),
            ("****a****", "p '****a****'"),
            ("\\*a\\* \\\\ \\a", "p '*a* \\ \\a'"),
            ("[a](/b) c", "p </b>'a' ' c'"),
            ("**[a](/b)**", "p b</b>'a'"),
            ("[a **b](/c) d**", "p </c>'a ' b</c>'b' b' d'"),
            ("[ a ](/b)c", "p </b>'a' ' c'"),
            ("[a]( /b ) [c]", "p </b>'a' ' [c]'"),
            ("[a](/b(c)d) e", "p </b(c)d>'a' ' e'"),
            ("[a](/b\\(c) d", "p </b(c>'a' ' d'"),
            ("[a [b](/c)", "p '[a ' </c>'b'"),
            (
                "[a] (/b) [](/c) [ ](/d) [e](/f",
                "p '[a] (/b) [](/c) [ ](/d) [e](/f'",
            ),
            ("[a](javascript:b)", "p <javascript:b>'a'"),
        ] {
            assert_eq!(shape(&read(markdown)), blocks, "{markdown:?}");
        }
        let long = format!("[a](/{})", "b".repeat(5000));
        let Block::Paragraph { text } = &read(&long)[0] else {
            panic!("a paragraph")
        };
        assert_eq!(text[0].href.as_ref().unwrap().len(), LONGEST_ADDRESS);
        // A form that nobody has signed in for can have a link of very many pieces. The address is in memory once.
        let Block::Paragraph { text } = &read("[a*b*a*b*](/c)")[0] else {
            panic!("a paragraph")
        };
        let addresses: Vec<_> = text.iter().filter_map(|span| span.href.as_ref()).collect();
        assert_eq!(addresses.len(), 4);
        assert!(Arc::ptr_eq(addresses[0], addresses[3]));
    }

    fn span(text: &str, bold: bool, italic: bool, href: Option<&str>) -> Span {
        Span {
            text: text.into(),
            bold,
            italic,
            href: href.map(Into::into),
        }
    }

    #[test]
    fn a_text_has_one_form() {
        let row = |kind, text: Line| Row { kind, text };
        let plain = |text: &str| vec![span(text, false, false, None)];
        let marked = vec![
            span("\u{a0}a ", true, false, Some("/x")),
            span("", true, true, None),
            span("b", true, false, Some("/x")),
            span("\tc\u{2028}", false, false, Some("/x")),
            span(" ", true, true, Some("/y")),
        ];
        let rows = [
            row(Kind::Paragraph, marked),
            row(Kind::Bullet, plain("a")),
            row(Kind::Paragraph, plain(" ")),
            row(Kind::Bullet, plain("b")),
            row(Kind::Number, plain("c")),
            row(Kind::Heading(2), Line::new()),
        ];
        let blocks = blocks(&rows);
        let expected = "p b</x>'a b' </x>' c' | ul 'a' / 'b' | ol 'c'";
        assert_eq!(shape(&blocks), expected);

        // Whoever wrote it: nothing in another form gets in.
        let json =
            r#"{"id": [{"type": "heading", "level": 7, "text": [{"text": "a "}, {"text": ""}]}]}"#;
        let text: RichText = serde_json::from_str(json).unwrap();
        assert_eq!((shape(&text.id), text.en), ("h2 'a'".into(), Vec::new()));
        let json = serde_json::to_string(&text.id).unwrap();
        assert_eq!(
            json,
            r#"[{"type":"heading","level":2,"text":[{"text":"a"}]}]"#
        );
        for json in [
            r#"{"id": [{"type": "image"}]}"#,
            r#"{"id": [{"type": "quote", "text": [], "x": 1}]}"#,
            r#"{"id": [{"type": "quote", "text": [{"html": "a"}]}]}"#,
        ] {
            assert!(serde_json::from_str::<RichText>(json).is_err(), "{json}");
        }
    }

    /// Of everything that means something in Markdown, in every order that a small generator finds.
    #[test]
    fn a_text_survives_its_markdown() {
        let mut state = 1u32;
        let mut pick = move |count: u32| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 16) % count
        };
        const PIECES: [&str; 16] = [
            "a", "é", " ", "  ", "*", "**", "\\", "[", "]", "](", "(", ")", "#", "-", ">", "1.",
        ];
        const ADDRESSES: [&str; 4] = ["/", "/a(b)", "/\\)*", "x [y](z"];
        for round in 0..20_000 {
            let rows: Vec<_> = (0..1 + pick(4))
                .map(|_| {
                    let kind = match pick(6) {
                        0 => Kind::Heading(1),
                        1 => Kind::Heading(2),
                        2 => Kind::Bullet,
                        3 => Kind::Number,
                        4 => Kind::Quote,
                        _ => Kind::Paragraph,
                    };
                    let spans = (0..1 + pick(5)).map(|_| {
                        let text: String = (0..1 + pick(3))
                            .map(|_| PIECES[pick(16) as usize])
                            .collect();
                        let href = ADDRESSES.get(pick(8) as usize).copied();
                        span(&text, pick(2) == 0, pick(3) == 0, href)
                    });
                    let text = spans.collect();
                    Row { kind, text }
                })
                .collect();
            let text = blocks(&rows);
            assert_eq!(blocks(&super::rows(&text)), text, "{round}");
            let markdown = write(&text);
            assert_eq!(read(&markdown), text, "{round}: {markdown}");
        }
    }

    /// With a time that grows with the square of the length, this test would take minutes.
    #[test]
    fn a_long_line_takes_no_longer_than_its_length() {
        for part in [
            "[a](",
            "[a](b",
            "[",
            "](",
            "*a",
            "**a ",
            "***",
            "\\",
            "[*a*](/b)",
            "(((",
        ] {
            let markdown = part.repeat(1_000_000 / part.len());
            assert!(!read(&markdown).is_empty(), "{part}");
        }
    }
}
