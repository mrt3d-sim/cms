//! What a paste from Word, Google Docs or a web page leaves: rows, and the formats that the contract has. Nothing else of
//! its HTML gets in.

use std::sync::Arc;

use super::{
    Kind, Row, Span,
    editing::{clean, join},
};
use crate::validate::{ADDRESS, is_address, length};

/// A piece of HTML, as a browser has parsed it.
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Text(String),
    Element(Element),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Element {
    /// In lower case.
    pub tag: String,
    pub style: String,
    pub href: Option<String>,
    /// `data-href` and `data-level`, which only `editing::html` writes.
    pub own_href: Option<String>,
    pub own_level: Option<u8>,
    pub pieces: Vec<Piece>,
}

/// The rows of a paste. Its largest heading becomes one of the first level, everything below the second.
pub fn pasted(pieces: &[Piece]) -> Vec<Row> {
    let mut reader = Reader::default();
    reader.all(pieces, &Around::default());
    let mut rows = reader.rows;
    let levels = rows.iter().filter_map(|row| match row.kind {
        Kind::Heading(level) => Some(level),
        _ => None,
    });
    // A page that begins with small headings, such as a comment, has none of the first level.
    let first = levels.min().unwrap_or_default().min(3);
    for row in &mut rows {
        if let (Kind::Heading(level), false) = (&mut row.kind, reader.is_own) {
            *level = if *level <= first { 1 } else { 2 };
        }
        row.text = trimmed(std::mem::take(&mut row.text));
    }
    rows.retain(|row| !row.text.is_empty());
    rows
}

/// The rows that the editor shows, character for character: for a text that the browser itself has changed.
pub fn shown(pieces: &[Piece]) -> Vec<Row> {
    let mut reader = Reader {
        is_exact: true,
        ..Default::default()
    };
    reader.all(pieces, &Around::default());
    let rows = reader.rows.into_iter();
    rows.map(|row| Row {
        text: join(row.text),
        ..row
    })
    .collect()
}

fn trimmed(text: Vec<Span>) -> Vec<Span> {
    let mut line = join(text);
    // A run of white space is one space already, and none is at the start.
    if let Some(last) = line.last_mut() {
        last.text.truncate(last.text.trim_end().len());
    }
    join(line)
}

/// What a piece gets from the elements that it is in.
#[derive(Clone)]
struct Around {
    kind: Kind,
    /// The kind of an item here.
    list: Kind,
    is_cell: bool,
    /// The line breaks of a text are seen here.
    is_pre: bool,
    bold: bool,
    italic: bool,
    href: Option<Arc<str>>,
}

impl Default for Around {
    fn default() -> Self {
        Self {
            kind: Kind::Paragraph,
            list: Kind::Bullet,
            is_cell: false,
            is_pre: false,
            bold: false,
            italic: false,
            href: None,
        }
    }
}

#[derive(Default)]
struct Reader {
    rows: Vec<Row>,
    /// The next text belongs to the last row.
    is_open: bool,
    is_exact: bool,
    is_own: bool,
}

const SKIPPED: [&str; 25] = [
    "audio", "button", "canvas", "del", "embed", "head", "iframe", "img", "input", "link", "math",
    "meta", "noscript", "object", "picture", "script", "select", "style", "svg", "template",
    "textarea", "title", "video", "wbr", "xml",
];

const BLOCKS: [&str; 44] = [
    "address",
    "article",
    "aside",
    "blockquote",
    "body",
    "caption",
    "center",
    "dd",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "html",
    "legend",
    "li",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "summary",
    "table",
    "tbody",
    "tfoot",
    "thead",
    "tr",
    "ul",
];

impl Reader {
    fn all(&mut self, pieces: &[Piece], around: &Around) {
        for piece in pieces {
            match piece {
                Piece::Text(text) if around.is_pre => {
                    for (i, line) in text.split('\n').enumerate() {
                        if i > 0 {
                            self.line_break(around);
                        }
                        self.text(line, around);
                    }
                }
                Piece::Text(text) => self.text(text, around),
                Piece::Element(element) => self.element(element, around.clone()),
            }
        }
    }

    fn line_break(&mut self, around: &Around) {
        match around.kind {
            // The place of a caret in an empty row.
            _ if self.is_exact => {}
            Kind::Paragraph | Kind::Quote if !around.is_cell => self.is_open = false,
            // One item and one heading are one line.
            _ => self.text(" ", around),
        }
    }

    fn text(&mut self, text: &str, around: &Around) {
        let mut text = clean(text);
        if !self.is_exact {
            // As a browser draws it: one space for a run of white space, and none at the start.
            let open = self.rows.last().filter(|_| self.is_open);
            let last = open.and_then(|row| row.text.last()?.text.chars().last());
            let mut before = last.unwrap_or(' ');
            text.retain(|c| {
                let is_new = c != ' ' || before != ' ';
                before = c;
                is_new
            });
        }
        if text.is_empty() {
            return;
        }
        if !self.is_open {
            self.open(around.kind);
        }
        let is_heading = matches!(around.kind, Kind::Heading(_));
        if let Some(row) = self.rows.last_mut() {
            row.text.push(Span {
                text,
                // A heading of another page is bold by its size.
                bold: around.bold && (!is_heading || self.is_exact || self.is_own),
                italic: around.italic,
                href: around.href.clone(),
            });
        }
    }

    fn open(&mut self, kind: Kind) {
        self.rows.push(Row {
            kind,
            text: Vec::new(),
        });
        self.is_open = true;
    }

    fn element(&mut self, element: &Element, mut around: Around) {
        let tag = element.tag.as_str();
        let style = Style::of(&element.style);
        if style.is_hidden || SKIPPED.contains(&tag) {
            return;
        }
        let is_block = BLOCKS.contains(&tag);
        if tag == "br" {
            return self.line_break(&around);
        }
        match tag {
            "b" | "strong" => around.bold = true,
            "i" | "em" => around.italic = true,
            "a" => {
                let https = |href: &&String| href.starts_with("https://");
                // A path is one of this site only when it was copied here.
                let href = element.own_href.as_ref();
                let href = href.or_else(|| element.href.as_ref().filter(https));
                let is_right =
                    |href: &&String| self.is_exact || is_address(href) && length(href) <= ADDRESS;
                around.href = href.filter(is_right).map(|href| href.as_str().into());
            }
            "ul" | "menu" | "dir" => (around.list, around.kind) = (Kind::Bullet, Kind::Bullet),
            "ol" => (around.list, around.kind) = (Kind::Number, Kind::Number),
            "li" => around.kind = around.list,
            "blockquote" if around.kind == Kind::Paragraph => around.kind = Kind::Quote,
            "pre" => around.is_pre = true,
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = tag[1..].parse().unwrap_or(6);
                around.kind = Kind::Heading(element.own_level.unwrap_or(level));
                self.is_own |= element.own_level.is_some();
            }
            _ if style.is_item => around.kind = kind_of_marker(&element.pieces),
            _ => {}
        }
        if let Some(bold) = style.bold {
            around.bold = bold;
        }
        if let Some(italic) = style.italic {
            around.italic = italic;
        }
        if let Some(is_pre) = style.is_pre {
            around.is_pre = is_pre;
        }
        // A row of a table is one line.
        let is_cell = matches!(tag, "td" | "th");
        if is_cell && self.is_open && !around.is_cell {
            self.text(" · ", &Around::default());
        }
        let breaks = is_block && !around.is_cell;
        if breaks {
            self.is_open = false;
        } else if is_block && self.is_open {
            self.text(" ", &Around::default());
        }
        if self.is_exact && matches!(tag, "p" | "h3" | "h4" | "li" | "blockquote") {
            self.open(around.kind);
        }
        around.is_cell |= is_cell;
        self.all(&element.pieces, &around);
        if breaks {
            self.is_open = false;
        }
    }
}

/// The part of a style that means something here.
#[derive(Default)]
struct Style {
    bold: Option<bool>,
    italic: Option<bool>,
    is_pre: Option<bool>,
    is_hidden: bool,
    /// Word writes an item of a list as a paragraph.
    is_item: bool,
}

impl Style {
    fn of(style: &str) -> Self {
        let mut found = Self::default();
        for (name, value) in style.split(';').filter_map(|rule| rule.split_once(':')) {
            let value = value.to_ascii_lowercase();
            let value = value.trim().trim_end_matches("!important").trim_end();
            match (name.trim().to_ascii_lowercase().as_str(), value) {
                ("font-weight", "bold" | "bolder") => found.bold = Some(true),
                ("font-weight", "normal" | "lighter") => found.bold = Some(false),
                ("font-weight", number) => {
                    found.bold = number.parse::<u16>().ok().map(|number| number >= 600);
                }
                // Many a page has `inherit` everywhere, which says nothing here.
                ("font-style", "normal" | "initial") => found.italic = Some(false),
                ("font-style", value) if value == "italic" || value.starts_with("oblique") => {
                    found.italic = Some(true);
                }
                ("white-space" | "white-space-collapse", "normal" | "nowrap" | "collapse") => {
                    found.is_pre = Some(false);
                }
                ("white-space" | "white-space-collapse", value)
                    if value.starts_with("pre") || value == "break-spaces" =>
                {
                    found.is_pre = Some(true);
                }
                // `mso-list: ignore` is the sign or the number that Word writes before an item.
                ("display", "none") | ("visibility", "hidden") | ("mso-hide", "all") => {
                    found.is_hidden = true;
                }
                ("mso-list", "ignore") => found.is_hidden = true,
                ("mso-list", value) => found.is_item = value != "none",
                _ => {}
            }
        }
        found
    }
}

/// A list of Word has numbers when its hidden marker is one, like "1." or "a)". The small circle of a bullet is an "o".
fn kind_of_marker(pieces: &[Piece]) -> Kind {
    fn marker(pieces: &[Piece]) -> Option<String> {
        pieces.iter().find_map(|piece| match piece {
            Piece::Text(_) => None,
            Piece::Element(element) => {
                let style: String = element.style.to_ascii_lowercase().split(' ').collect();
                match style.contains("mso-list:ignore") {
                    true => Some(words(&element.pieces)),
                    false => marker(&element.pieces),
                }
            }
        })
    }
    fn words(pieces: &[Piece]) -> String {
        let word = |piece: &Piece| match piece {
            Piece::Text(text) => text.clone(),
            Piece::Element(element) => words(&element.pieces),
        };
        pieces.iter().map(word).collect()
    }
    let marker = marker(pieces).unwrap_or_default();
    let marker = marker.trim_matches(|c: char| c.is_whitespace() || c == '(');
    let is_number = marker.starts_with(char::is_alphanumeric) && marker.contains(['.', ')']);
    if is_number {
        Kind::Number
    } else {
        Kind::Bullet
    }
}

#[cfg(test)]
mod tests {
    use super::super::{blocks, editing::html, read, rows, write};
    use super::*;

    /// Reads HTML without mistakes; a browser does this in the editor.
    fn parsed(html: &str) -> Vec<Piece> {
        fn pieces(rest: &mut &str) -> Vec<Piece> {
            let mut found = Vec::new();
            while !rest.is_empty() && !rest.starts_with("</") {
                if let Some(comment) = rest.strip_prefix("<!") {
                    let end = if comment.starts_with("--") {
                        "-->"
                    } else {
                        ">"
                    };
                    *rest = comment.split_once(end).unwrap().1;
                    continue;
                }
                let Some(tag) = rest.strip_prefix('<') else {
                    let end = rest.find('<').unwrap_or(rest.len());
                    let text = rest[..end].replace("&nbsp;", "\u{a0}").replace("&lt;", "<");
                    found.push(Piece::Text(
                        text.replace("&quot;", "\"").replace("&amp;", "&"),
                    ));
                    *rest = &rest[end..];
                    continue;
                };
                let (tag, after) = tag.split_once('>').unwrap();
                *rest = after;
                let (name, attributes) = tag.split_once([' ', '\n']).unwrap_or((tag, ""));
                let attribute = |name: &str| {
                    let start = attributes.find(&format!("{name}="))? + name.len() + 2;
                    let end = attributes[start..].find(['"', '\''])? + start;
                    let is_whole = start == name.len() + 2
                        || attributes.as_bytes()[start - name.len() - 3].is_ascii_whitespace();
                    is_whole.then(|| attributes[start..end].replace("&amp;", "&"))
                };
                let is_empty = matches!(name, "br" | "img" | "meta" | "hr");
                let inside = if is_empty { Vec::new() } else { pieces(rest) };
                if !is_empty {
                    *rest = rest.split_once('>').unwrap().1;
                }
                found.push(Piece::Element(Element {
                    tag: name.into(),
                    style: attribute("style").unwrap_or_default(),
                    href: attribute("href"),
                    own_href: attribute("data-href"),
                    own_level: attribute("data-level").and_then(|level| level.parse().ok()),
                    pieces: inside,
                }));
            }
            found
        }
        pieces(&mut &html[..])
    }

    fn after(html: &str) -> String {
        write(&blocks(&pasted(&parsed(html))))
    }

    #[test]
    fn word_leaves_words_lists_and_headings() {
        let word = r#"<html xmlns:o="urn:schemas-microsoft-com:office:office"><head><style><!-- p {mso-hide:none} --></style>
<title>x</title></head><body lang=EN-US style='tab-interval:.5in'><!--StartFragment-->
<h1 style='margin-top:12.0pt'><b><span lang=IN style='font-size:16.0pt'>Judul
besar<o:p></o:p></span></b></h1>
<h2>Kecil</h2>
<p class=MsoNormal><span lang=IN>Satu <b style='mso-bidi-font-weight:normal'>dua</b> <i>tiga</i>,
empat&nbsp; <a href="https://example.org/x"><span style='color:blue'>lima</span></a><o:p></o:p></span></p>
<p class=MsoNormal><o:p>&nbsp;</o:p></p>
<p class=MsoListParagraphCxSpFirst style='text-indent:-.25in;mso-list:l0 level1 lfo1'><!--[if !supportLists]--><span
style='font-family:Symbol'><span style='mso-list:Ignore'>·<span style='font:7.0pt "Times New Roman"'>&nbsp;&nbsp;&nbsp;
</span></span></span><!--[endif]-->a<o:p></o:p></p>
<p class=MsoListParagraphCxSpLast style='mso-list:l0 level2 lfo1'><span style='mso-list:Ignore'>o<span>&nbsp; </span></span>b</p>
<p class=MsoListParagraph style='mso-list:l1 level1 lfo2'><span style='mso-list:Ignore'>1.<span>&nbsp; </span></span>c</p>
<table><tr><td><p>A</p></td><td><p>B</p><p>C</p></td></tr></table>
<!--EndFragment--></body></html>"#;
        assert_eq!(
            after(word),
            "# Judul besar\n\n## Kecil\n\nSatu **dua** *tiga*, empat [lima](https://example.org/x)\n\n- a\n- b\n\n1. c\n\nA · B C"
        );
    }

    #[test]
    fn google_docs_leaves_words_lists_and_headings() {
        let docs = r#"<meta charset='utf-8'><b style="font-weight:normal;" id="docs-internal-guid-1"><h2 dir="ltr" style="line-height:1.38;"><span style="font-size:16pt;font-weight:400;font-style:normal;">Judul</span></h2><p dir="ltr"><span style="font-size:11pt;font-weight:400;">Satu </span><span style="font-weight:700;font-style:italic;">dua</span><span style="font-weight:400;"> tiga</span></p><br /><ul style="margin-top:0;"><li dir="ltr" style="list-style-type:disc;" aria-level="1"><p dir="ltr" role="presentation"><span style="font-weight:400;">a</span></p></li><ul><li dir="ltr"><p dir="ltr"><span>b</span></p></li></ul></ul><ol><li><p><a href="https://example.org/" style="text-decoration:none;"><span style="font-weight:400;">c</span></a></p></li></ol></b><br class="Apple-interchange-newline">"#;
        let docs = docs.replace("<br />", "<br>");
        assert_eq!(
            after(&docs),
            "# Judul\n\nSatu ***dua*** tiga\n\n- a\n- b\n\n1. [c](https://example.org/)"
        );
    }

    #[test]
    fn a_web_page_leaves_its_words() {
        for (html, markdown) in [
            ("a <b>b</b>", "a **b**"),
            ("<div>a</div><div>b<br>c</div>", "a\n\nb\n\nc"),
            ("<h3>a</h3><h5>b</h5><h3>c</h3>", "# a\n\n## b\n\n# c"),
            ("<h5>a</h5>", "## a"),
            ("<h2><strong>a</strong><br>b</h2>", "# a b"),
            (
                "<ul><li>a<ol><li>b</li></ol></li><li><p>c</p><p>d</p></li></ul>",
                "- a\n\n1. b\n\n- c\n- d",
            ),
            (
                "<blockquote><p>a</p><p>b</p><ul><li>c</li></ul></blockquote>",
                "> a\n\n> b\n\n- c",
            ),
            (
                "<script>x()</script><style>p {}</style><p onclick=\"x()\">a<img src=\"x\"></p>",
                "a",
            ),
            (
                "<p style=\"display: none\">a</p><p>b\u{200b}c\u{ad}d</p>",
                "bcd",
            ),
            (
                "<a href=\"javascript:x()\">a</a> <a href=\"http://x.org/\">b</a> <a href=\"/c\">c</a>",
                "a b c",
            ),
            ("<a href=\"https://x@y.org/\">a</a>", "a"),
            (
                "<table><tr><th>a</th><td>b</td></tr><tr><td></td><td>c</td></tr></table>",
                "a · b\n\nc",
            ),
            ("<p>  a \n\n  b&nbsp;&nbsp;c </p>", "a b c"),
            (
                "<span style=\"font-weight: 600\">a</span><b style=\"font-weight: 400\">b</b>",
                "**a**b",
            ),
            ("&lt;b>a&lt;/b> # b", "<b>a</b> # b"),
            (
                "<p style=\"font-style: inherit\">a <i style=\"font-style: initial\">b</i></p>",
                "a b",
            ),
            (
                "<span style=\"font-weight: bold !important; font-style: oblique 10deg\">a</span>",
                "***a***",
            ),
            ("a <del>b</del><ins>c</ins>", "a c"),
            ("<pre>a\n\n  <b>b\nc</b> d</pre>", "a\n\n**b**\n\n**c** d"),
            (
                "<div style=\"white-space: pre-wrap\">a\nb<p style=\"white-space: normal\">c\nd</p></div>",
                "a\n\nb\n\nc d",
            ),
            (
                "<ul style=\"white-space-collapse: preserve\"><li>a\nb</li></ul>",
                "- a b",
            ),
        ] {
            assert_eq!(after(html), markdown, "{html}");
        }
        let long = format!("<a href=\"https://x.org/{}\">a</a>", "b".repeat(300));
        assert_eq!(after(&long), "a");
    }

    #[test]
    fn a_copy_from_here_comes_back_as_it_was() {
        let text = "## a **b**\n\n[c](/d) *e* [f](https://g.org/?h&i)\n\n- j\n- k\n\n> l";
        let html = html(&rows(&read(text)));
        assert_eq!(after(&html), text);
    }

    /// Also with what a browser does to the rows while somebody writes with an input method.
    #[test]
    fn the_rows_of_the_editor_are_read_character_for_character() {
        let shown = |html: &str| super::shown(&parsed(html));
        let spaces = "<p> a  <strong>b </strong></p><p><br></p><ul><li></li></ul><h4 data-level=\"2\">c<br></h4>";
        let rows = shown(spaces);
        let words: Vec<_> = rows
            .iter()
            .map(|row| (row.kind, super::super::words(&row.text)))
            .collect();
        let word = |kind, text: &str| (kind, text.to_owned());
        assert_eq!(
            words,
            [
                word(Kind::Paragraph, " a  b "),
                word(Kind::Paragraph, ""),
                word(Kind::Bullet, ""),
                word(Kind::Heading(2), "c"),
            ]
        );
        assert!(rows[0].text[1].bold);
        let wrong = "<p><a data-href=\"x\">a</a></p>";
        assert_eq!(shown(wrong)[0].text[0].href.as_deref(), Some("x"));
        let moved = shown("a<p>b</p><div>c<span style=\"font-weight: 400\">d</span></div>");
        assert_eq!(moved.len(), 3);
        for text in ["# a\n\n- **b**\n\n> c", "1. [a](/b)\n2. *c*"] {
            let own = super::super::rows(&read(text));
            assert_eq!(shown(&html(&own)), own);
        }
    }
}
