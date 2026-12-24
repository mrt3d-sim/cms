//! What an editor does to a formatted text: rows, a selection, and the steps to go back. There is no browser in here, so
//! that every key and every button can be tested like a function.

use std::sync::Arc;

use super::{Block, Kind, Line, Row, Span, links, rows, words};
use crate::validate::is_hidden;

/// A place between two characters. Rows and characters count from 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub row: usize,
    pub at: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Bold,
    Italic,
}

impl Format {
    fn of(self, span: &Span) -> bool {
        match self {
            Self::Bold => span.bold,
            Self::Italic => span.italic,
        }
    }

    fn set(self, span: &mut Span, on: bool) {
        match self {
            Self::Bold => span.bold = on,
            Self::Italic => span.italic = on,
        }
    }
}

/// What the whole selection has, for the toolbar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub bold: bool,
    pub italic: bool,
    pub href: Option<Arc<str>>,
    pub kind: Option<Kind>,
}

/// A text while somebody works on it. Unlike the blocks, it keeps what typing needs: empty rows, and spaces at the ends.
#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    /// At least one. In a row no piece is empty, and no two neighbours have the same marks.
    rows: Vec<Row>,
    anchor: Place,
    focus: Place,
    /// Bold and italic for what is typed next, chosen without a selection.
    typed: Option<(bool, bool)>,
}

impl Sheet {
    pub fn new(blocks: &[Block]) -> Self {
        Self::of(rows(blocks))
    }

    pub fn of(rows: Vec<Row>) -> Self {
        let mut sheet = Self {
            rows: Vec::new(),
            anchor: Place::default(),
            focus: Place::default(),
            typed: None,
        };
        sheet.replace(rows);
        sheet
    }

    /// Other rows, for a text that the browser itself has changed.
    pub fn replace(&mut self, rows: Vec<Row>) {
        self.rows = rows;
        if self.rows.is_empty() {
            self.rows.push(row(Kind::Paragraph, Line::new()));
        }
        self.anchor = self.within(self.anchor);
        self.focus = self.within(self.focus);
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Where the selection began and where it is now.
    pub fn selection(&self) -> (Place, Place) {
        (self.anchor, self.focus)
    }

    pub fn is_caret(&self) -> bool {
        self.anchor == self.focus
    }

    pub fn select(&mut self, anchor: Place, focus: Place) {
        let (anchor, focus) = (self.within(anchor), self.within(focus));
        if (anchor, focus) != (self.anchor, self.focus) {
            (self.anchor, self.focus) = (anchor, focus);
            self.typed = None;
        }
    }

    fn within(&self, place: Place) -> Place {
        let row = place.row.min(self.rows.len() - 1);
        let at = place.at.min(self.end_of(row).at);
        Place { row, at }
    }

    fn end_of(&self, row: usize) -> Place {
        let at = count(&self.rows[row].text);
        Place { row, at }
    }

    fn caret(&mut self, place: Place) {
        (self.anchor, self.focus) = (place, place);
        self.typed = None;
    }

    /// The selection from its start to its end. A triple click selects up to the start of the next row, which is not meant.
    fn range(&self) -> (Place, Place) {
        let (from, to) = (self.anchor.min(self.focus), self.anchor.max(self.focus));
        if from.at == 0 && to.at == 0 && from.row < to.row {
            return (from, self.end_of(to.row - 1));
        }
        (from, to)
    }

    /// The rows that the selection has something of.
    fn touched(&self) -> std::ops::RangeInclusive<usize> {
        let (from, to) = self.range();
        let last = to.row - usize::from(to.at == 0 && from.row < to.row);
        from.row..=last
    }

    pub fn look(&self) -> Look {
        let rows = &self.rows[self.touched()];
        let kind = Some(rows[0].kind).filter(|kind| rows.iter().all(|row| row.kind == *kind));
        let (from, to) = self.range();
        if from == to {
            let (before, after) = cut(&self.rows[from.row].text, from.at);
            let like = before.last().or(after.first());
            let (bold, italic) = self.typed.or(like.map(marks)).unwrap_or_default();
            let href = |span: Option<&Span>| span.and_then(|span| span.href.clone());
            return Look {
                bold,
                italic,
                href: href(before.last()).or(href(after.first())),
                kind,
            };
        }
        let pieces: Vec<_> = self.copy().into_iter().flat_map(|row| row.text).collect();
        let first = pieces.first().and_then(|span| span.href.clone());
        Look {
            bold: all(&pieces, Format::Bold),
            italic: all(&pieces, Format::Italic),
            href: first.filter(|href| pieces.iter().all(|p| p.href.as_ref() == Some(href))),
            kind,
        }
    }

    /// The selected text. Only a row that is selected as a whole keeps its kind when it is the only one.
    pub fn copy(&self) -> Vec<Row> {
        let (from, to) = self.range();
        let is_part = from.row == to.row && (from.at > 0 || to != self.end_of(to.row));
        let part = |i: usize| {
            let Row { kind, text } = &self.rows[i];
            let end = if i == to.row { to.at } else { usize::MAX };
            let start = if i == from.row { from.at } else { 0 };
            let kind = if is_part { Kind::Paragraph } else { *kind };
            row(kind, cut(&cut(text, end).0, start).1)
        };
        (from.row..=to.row).map(part).collect()
    }

    /// Takes out exactly what is between two places.
    pub fn remove(&mut self, from: Place, to: Place) {
        let (from, to) = (self.within(from.min(to)), self.within(from.max(to)));
        if from == to {
            return self.caret(from);
        }
        let (before, _) = cut(&self.rows[from.row].text, from.at);
        let (_, after) = cut(&self.rows[to.row].text, to.at);
        let kind = match (before.is_empty(), after.is_empty()) {
            // Nothing is left of the whole text.
            (true, true) if to.row - from.row + 1 == self.rows.len() => Kind::Paragraph,
            // What is left of only one row stays what it was.
            (true, false) => self.rows[to.row].kind,
            _ => self.rows[from.row].kind,
        };
        let text = join(before.into_iter().chain(after));
        self.rows.splice(from.row..=to.row, [row(kind, text)]);
        self.caret(from);
    }

    /// Takes out the selection.
    pub fn delete(&mut self) {
        let (from, to) = self.range();
        self.remove(from, to);
    }

    /// Backspace. `from`: where the browser says that the character, the word or the line before the caret begins.
    pub fn delete_before(&mut self, from: Option<Place>) {
        let Place { row, at } = self.focus;
        if !self.is_caret() {
            self.delete();
        } else if at > 0 {
            let from = from.filter(|from| from.row == row && from.at < at);
            let one = Place { row, at: at - 1 };
            self.remove(from.unwrap_or(one), self.focus);
        } else if self.rows[row].kind != Kind::Paragraph {
            // At its start, a heading or an item first becomes a plain paragraph.
            self.rows[row].kind = Kind::Paragraph;
        } else if row > 0 {
            self.remove(self.end_of(row - 1), self.focus);
        }
    }

    /// The Delete key. `to`: where the browser says that what comes after the caret ends.
    pub fn delete_after(&mut self, to: Option<Place>) {
        let Place { row, at } = self.focus;
        let end = self.end_of(row).at;
        if !self.is_caret() {
            self.delete();
        } else if at < end {
            let to = to.filter(|to| to.row == row && to.at > at);
            let one = Place { row, at: at + 1 };
            self.remove(self.focus, to.unwrap_or(one));
        } else if row + 1 < self.rows.len() {
            self.remove(
                self.focus,
                Place {
                    row: row + 1,
                    at: 0,
                },
            );
        }
    }

    /// Typed text in the place of the selection. It looks like the character before it, and is part of a link only inside one.
    pub fn insert(&mut self, text: &str) {
        if text.contains(['\n', '\r']) {
            return self.paste(plain(text));
        }
        let text = clean(text);
        let first = self.copy().swap_remove(0).text.into_iter().next();
        let typed = self.typed;
        self.delete();
        let Place { row, at } = self.focus;
        let (before, after) = cut(&self.rows[row].text, at);
        let like = first.as_ref().or(before.last()).or(after.first());
        let (bold, italic) = typed.or(like.map(marks)).unwrap_or_default();
        let around = before.last().zip(after.first());
        let link = around.filter(|(before, after)| before.href == after.href);
        let href = link.and_then(|(before, _)| before.href.clone());
        let at = at + text.chars().count();
        let new = Span {
            text,
            bold,
            italic,
            href,
        };
        self.rows[row].text = join(before.into_iter().chain([new]).chain(after));
        self.caret(Place { row, at });
    }

    /// The Enter key.
    pub fn split(&mut self) {
        self.delete();
        let Place { row: i, at } = self.focus;
        let Row { kind, text } = &self.rows[i];
        // On an empty row it ends a list, a quote or a heading.
        if text.is_empty() && *kind != Kind::Paragraph {
            self.rows[i].kind = Kind::Paragraph;
            return;
        }
        let (kind, (before, after)) = (*kind, cut(text, at));
        let half = |text: Line| match kind {
            Kind::Heading(_) if text.is_empty() => row(Kind::Paragraph, text),
            _ => row(kind, text),
        };
        self.rows.splice(i..=i, [half(before), half(after)]);
        self.caret(Place { row: i + 1, at: 0 });
    }

    /// Bold or italic for the selection, or for what is typed next.
    pub fn toggle(&mut self, format: Format) {
        let (from, to) = self.range();
        if from == to {
            let look = self.look();
            self.typed = Some(match format {
                Format::Bold => (!look.bold, look.italic),
                Format::Italic => (look.bold, !look.italic),
            });
            return;
        }
        let pieces: Vec<_> = self.copy().into_iter().flat_map(|row| row.text).collect();
        let on = !all(&pieces, format);
        self.each(from, to, |span| format.set(span, on));
    }

    /// The kind of every selected row; the same one again makes paragraphs of them.
    pub fn set_kind(&mut self, kind: Kind) {
        let touched = self.touched();
        let rows = &mut self.rows[touched];
        let is_so = rows.iter().all(|row| row.kind == kind);
        for row in rows {
            row.kind = if is_so { Kind::Paragraph } else { kind };
        }
    }

    /// What a link is for: all of the link that the selection is in, or the selection, or the word at the caret.
    fn for_link(&self) -> (Place, Place) {
        let (from, to) = self.range();
        if from.row != to.row {
            return (from, to);
        }
        let row = from.row;
        let text = &self.rows[row].text;
        if let Some(address) = self.look().href {
            let mut start = 0;
            for (href, spans) in links(text) {
                let end = start + count(spans);
                if href == Some(&*address) && start <= from.at && to.at <= end {
                    return (Place { row, at: start }, Place { row, at: end });
                }
                start = end;
            }
        }
        if from != to {
            return (from, to);
        }
        let characters: Vec<char> = words(text).chars().collect();
        let is_end = |c: &char| !c.is_alphanumeric();
        let (before, after) = characters.split_at(from.at);
        let start = before.iter().rposition(is_end).map_or(0, |i| i + 1);
        let end = after.iter().position(is_end).unwrap_or(after.len());
        let at = from.at + end;
        (Place { row, at: start }, Place { row, at })
    }

    /// The words of `for_link`.
    pub fn link_words(&self) -> String {
        let mut sheet = self.clone();
        (sheet.anchor, sheet.focus) = self.for_link();
        let rows = sheet.copy();
        let rows: Vec<_> = rows.iter().map(|row| words(&row.text)).collect();
        rows.join(" ")
    }

    /// `None` takes the link away. Without any words, the address is what people read.
    pub fn link(&mut self, href: Option<&str>) {
        let (from, to) = self.for_link();
        match href {
            Some(href) if from == to => {
                let span = Span {
                    text: href.into(),
                    href: Some(href.into()),
                    ..Default::default()
                };
                self.paste(vec![row(Kind::Paragraph, vec![span])]);
            }
            _ => {
                let href: Option<Arc<str>> = href.map(Arc::from);
                self.each(from, to, |span| span.href = href.clone());
                self.caret(to);
            }
        }
    }

    /// Rows from elsewhere in the place of the selection.
    pub fn paste(&mut self, mut pasted: Vec<Row>) {
        if pasted.is_empty() {
            return;
        }
        self.delete();
        let Place { row: i, at } = self.focus;
        let kind = self.rows[i].kind;
        let (before, after) = cut(&self.rows[i].text, at);
        let last = pasted.len() - 1;
        let end = count(&pasted[last].text) + if last == 0 { at } else { 0 };
        // The first one goes on where the caret stands. Only an empty row takes its kind.
        let first = &mut pasted[0];
        let is_words = last == 0 && (first.kind == Kind::Paragraph || !after.is_empty());
        if !before.is_empty() || is_words {
            first.kind = kind;
        }
        first.text = join(before.into_iter().chain(std::mem::take(&mut first.text)));
        let text = &mut pasted[last].text;
        *text = join(std::mem::take(text).into_iter().chain(after));
        self.rows.splice(i..=i, pasted);
        self.caret(Place {
            row: i + last,
            at: end,
        });
    }

    /// Changes every piece between two places.
    fn each(&mut self, from: Place, to: Place, change: impl Fn(&mut Span)) {
        let rows = self.rows.iter_mut().enumerate();
        for (i, Row { text, .. }) in rows.take(to.row + 1).skip(from.row) {
            let start = if i == from.row { from.at } else { 0 };
            let end = if i == to.row { to.at } else { usize::MAX };
            let (rest, after) = cut(text, end);
            let (before, mut middle) = cut(&rest, start);
            middle.iter_mut().for_each(&change);
            *text = join(before.into_iter().chain(middle).chain(after));
        }
    }
}

fn row(kind: Kind, text: Line) -> Row {
    Row { kind, text }
}

fn marks(span: &Span) -> (bool, bool) {
    (span.bold, span.italic)
}

/// Whether all words have a format; spaces between them do not count.
fn all(pieces: &[Span], format: Format) -> bool {
    let mut words = pieces.iter().filter(|span| !span.text.trim().is_empty());
    let first = words.next().is_some_and(|span| format.of(span));
    first && words.all(|span| format.of(span))
}

fn count(line: &[Span]) -> usize {
    line.iter().map(|span| span.text.chars().count()).sum()
}

/// The pieces before and after a place in a row.
fn cut(line: &[Span], at: usize) -> (Line, Line) {
    let (mut before, mut after) = (Line::new(), Line::new());
    let mut left = at;
    for span in line {
        let length = span.text.chars().count();
        if length <= left {
            left -= length;
            before.push(span.clone());
            continue;
        }
        let byte = span.text.char_indices().nth(left).map_or(0, |(i, _)| i);
        let (start, end) = span.text.split_at(byte);
        let piece = |text: &str| Span {
            text: text.to_owned(),
            ..span.clone()
        };
        if !start.is_empty() {
            before.push(piece(start));
        }
        after.push(piece(end));
        left = 0;
    }
    (before, after)
}

/// One line of pieces, without empty ones and with neighbours of the same marks as one.
pub fn join(pieces: impl IntoIterator<Item = Span>) -> Line {
    let mut line = Line::new();
    for span in pieces {
        match line.last_mut() {
            _ if span.text.is_empty() => {}
            Some(last) if marks(last) == marks(&span) && last.href == span.href => {
                last.text.push_str(&span.text);
            }
            _ => line.push(span),
        }
    }
    line
}

/// White space as plain spaces, without the characters that nobody can see.
pub fn clean(text: &str) -> String {
    let space = |c: char| if c.is_whitespace() { ' ' } else { c };
    text.chars().map(space).filter(|c| !is_hidden(*c)).collect()
}

/// The lines of a plain text. An empty one says nothing.
pub fn plain(text: &str) -> Vec<Row> {
    let lines = text.lines().map(|line| clean(line).trim().to_owned());
    let lines = lines.filter(|line| !line.is_empty());
    let span = |text| Span {
        text,
        ..Default::default()
    };
    lines
        .map(|line| row(Kind::Paragraph, vec![span(line)]))
        .collect()
}

/// The rows as HTML, for the editor and for a copy. `data-level` and `data-href` save a paste here from guessing.
pub fn html(rows: &[Row]) -> String {
    let mut html = String::new();
    for rows in rows.chunk_by(|a, b| a.kind == b.kind && a.kind.is_list()) {
        let list = match rows[0].kind {
            Kind::Bullet => "ul",
            Kind::Number => "ol",
            _ => "",
        };
        if !list.is_empty() {
            html.push_str(&format!("<{list}>"));
        }
        for Row { kind, text } in rows {
            let (tag, level) = match kind {
                Kind::Paragraph => ("p", ""),
                Kind::Heading(1) => ("h3", " data-level=\"1\""),
                Kind::Heading(_) => ("h4", " data-level=\"2\""),
                Kind::Bullet | Kind::Number => ("li", ""),
                Kind::Quote => ("blockquote", ""),
            };
            html.push_str(&format!("<{tag}{level}>{}</{tag}>", line_html(text)));
        }
        if !list.is_empty() {
            html.push_str(&format!("</{list}>"));
        }
    }
    html
}

/// The inside of a row: one text for each piece. An empty one needs a break to have a height.
pub fn line_html(line: &[Span]) -> String {
    if line.is_empty() {
        return "<br>".into();
    }
    let mut html = String::new();
    for (href, spans) in links(line) {
        if let Some(href) = href {
            let address = escape(href);
            // Only such a link leads somewhere from here.
            let follow = match href.starts_with("https://") {
                true => format!(" href=\"{address}\""),
                false => String::new(),
            };
            html.push_str(&format!("<a data-href=\"{address}\"{follow}>"));
        }
        for span in spans {
            let mut text = escape(&span.text);
            if span.italic {
                text = format!("<em>{text}</em>");
            }
            if span.bold {
                text = format!("<strong>{text}</strong>");
            }
            html.push_str(&text);
        }
        if href.is_some() {
            html.push_str("</a>");
        }
    }
    html
}

fn escape(text: &str) -> String {
    let text = text.replace('&', "&amp;").replace('<', "&lt;");
    text.replace('>', "&gt;").replace('"', "&quot;")
}

const STEPS: usize = 200;
/// Milliseconds.
const PAUSE: f64 = 1000.0;

/// The steps back and forward.
#[derive(Clone, Debug, Default)]
pub struct History {
    past: Vec<Sheet>,
    future: Vec<Sheet>,
    /// Where typing would go on, and when it stopped.
    typing: Option<(Place, f64)>,
}

impl History {
    /// To call after a change. What is typed without a pause and in one place is one step.
    pub fn keep(&mut self, before: Sheet, after: &Sheet, is_typing: bool, time: f64) {
        if before.rows == after.rows {
            return;
        }
        let goes_on = |(place, last): (Place, f64)| {
            is_typing && before.selection() == (place, place) && time - last < PAUSE
        };
        if !self.typing.is_some_and(goes_on) {
            if self.past.len() == STEPS {
                self.past.remove(0);
            }
            self.past.push(before);
        }
        self.future.clear();
        self.typing = is_typing.then_some((after.focus, time));
    }

    /// Whether there is a step back and one forward.
    pub fn has(&self) -> (bool, bool) {
        (!self.past.is_empty(), !self.future.is_empty())
    }

    pub fn back(&mut self, sheet: &mut Sheet) {
        self.typing = None;
        if let Some(past) = self.past.pop() {
            self.future.push(std::mem::replace(sheet, past));
        }
    }

    pub fn forward(&mut self, sheet: &mut Sheet) {
        self.typing = None;
        if let Some(future) = self.future.pop() {
            self.past.push(std::mem::replace(sheet, future));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{blocks, read, write};
    use super::*;

    /// A sheet from Markdown lines in which `|` stands for the caret, or for both ends of the selection.
    fn sheet(text: &str) -> Sheet {
        let lines: Vec<&str> = text.split('\n').collect();
        let mut places = Vec::new();
        let rows = lines.iter().enumerate().map(|(i, line)| {
            let mut found = read(&line.replace('|', "")).into_iter();
            let row = found.next().map_or_else(
                || {
                    let kind = match line.replace('|', "").trim() {
                        "-" => Kind::Bullet,
                        "1." => Kind::Number,
                        ">" => Kind::Quote,
                        "#" => Kind::Heading(1),
                        _ => Kind::Paragraph,
                    };
                    row(kind, Line::new())
                },
                |block| rows(&[block]).swap_remove(0),
            );
            // Where the bars are, in characters without marks.
            let bare = line.trim_start_matches(['#', '-', '>', ' ']);
            let bare = bare.strip_prefix("1. ").unwrap_or(bare);
            let bare = bare.replace("**", "").replace('*', "");
            let mut at = 0;
            let mut is_address = false;
            for c in bare.chars() {
                match c {
                    '|' => places.push(Place { row: i, at }),
                    '[' => {}
                    ']' => is_address = true,
                    ')' if is_address => is_address = false,
                    _ if is_address => {}
                    _ => at += 1,
                }
            }
            row
        });
        let mut sheet = Sheet::of(rows.collect());
        let first = places.first().copied().unwrap_or_default();
        sheet.select(first, places.last().copied().unwrap_or(first));
        sheet
    }

    /// The rows as Markdown lines, with `|` where the caret is.
    fn shown(sheet: &Sheet) -> String {
        let (_, focus) = sheet.selection();
        let line = |(i, one): (usize, &Row)| {
            let mut one = one.clone();
            if i == focus.row {
                let (mut before, mut after) = cut(&one.text, focus.at);
                match (before.last_mut(), after.first_mut()) {
                    (Some(last), _) => last.text.push('|'),
                    (_, Some(first)) => first.text.insert(0, '|'),
                    _ => before.push(Span {
                        text: "|".into(),
                        ..Default::default()
                    }),
                }
                one.text = join(before.into_iter().chain(after));
            }
            let empty = match one.kind {
                Kind::Bullet => "-",
                Kind::Number => "1.",
                Kind::Quote => ">",
                _ => "",
            };
            let text = write(&blocks(&[one]));
            if text.is_empty() { empty.into() } else { text }
        };
        let lines: Vec<String> = sheet.rows.iter().enumerate().map(line).collect();
        lines.join("\n")
    }

    fn after(text: &str, change: impl Fn(&mut Sheet)) -> String {
        let mut sheet = sheet(text);
        change(&mut sheet);
        shown(&sheet)
    }

    #[test]
    fn keys() {
        type Change = fn(&mut Sheet);
        let enter: Change = Sheet::split;
        let back: Change = |sheet| sheet.delete_before(None);
        let delete: Change = |sheet| sheet.delete_after(None);
        let x: Change = |sheet| sheet.insert("x");
        for (key, before, expected) in [
            (x, "a|b", "ax|b"),
            (x, "|", "x|"),
            (x, "**a|**b", "**ax|**b"),
            (x, "a**|b**", "ax|**b**"),
            (x, "**|b**", "**x|b**"),
            (x, "[a|b](/c)", "[ax|b](/c)"),
            // At the end of a link the next word is not part of it.
            (x, "[ab|](/c)", "[ab](/c)x|"),
            (x, "a |**bc**| d", "a **x|** d"),
            (x, "a|b\ncd\ne|f", "ax|f"),
            // A triple click: the next row stays.
            (x, "# |ab\n|cd", "# x|\ncd"),
            (enter, "a|b", "a\n|b"),
            (enter, "a|", "a\n|"),
            (enter, "- a|b", "- a\n- |b"),
            (enter, "- a\n- |", "- a\n|"),
            (enter, "> a|", "> a\n> |"),
            (enter, "# a|", "# a\n|"),
            (enter, "# |a", "\n# |a"),
            (enter, "# a|b", "# a\n# |b"),
            (enter, "**a|b**", "**a**\n**|b**"),
            (enter, "a|b\nc|d", "a\n|d"),
            (back, "ab|c", "a|c"),
            (back, "- |a", "|a"),
            (back, "a\n|b", "a|b"),
            (back, "- a\n|b", "- a|b"),
            (back, "\n# |a", "\n|a"),
            (back, "|a", "|a"),
            (back, "\n|a", "|a"),
            (back, "- |", "|"),
            (back, "|a\nb|", "|"),
            (back, "# |a\nb|c", "|c"),
            (delete, "a|bc", "a|c"),
            (delete, "a|\n- b", "a|b"),
            (delete, "|\n# b", "# |b"),
            (delete, "a|", "a|"),
        ] {
            assert_eq!(after(before, key), expected, "{before:?}");
        }
        let word: Change = |sheet| sheet.delete_before(Some(Place { row: 0, at: 2 }));
        assert_eq!(after("a bcd|", word), "a |");
        // What the browser says about another row counts for nothing.
        let other: Change = |sheet| sheet.delete_before(Some(Place { row: 0, at: 0 }));
        assert_eq!(after("a\nbcd|", other), "a\nbc|");
    }

    #[test]
    fn formats() {
        let bold = |sheet: &mut Sheet| sheet.toggle(Format::Bold);
        assert_eq!(after("a |bc| d", bold), "a **bc|** d");
        assert_eq!(after("a **|b|c** d", bold), "a b|**c** d");
        assert_eq!(after("|a **b** c|", bold), "**a b c|**");
        assert_eq!(after("a|b\n- c|d", bold), "a**b**\n- **c|**d");
        let typed = |sheet: &mut Sheet| {
            sheet.toggle(Format::Bold);
            sheet.toggle(Format::Italic);
            assert!(sheet.look().bold && sheet.look().italic);
            sheet.insert("x");
            sheet.insert("y");
            sheet.toggle(Format::Bold);
            sheet.insert("z");
        };
        assert_eq!(after("a|b", typed), "a***xy**z|*b");
        // A move forgets what was chosen.
        let moved = |sheet: &mut Sheet| {
            sheet.toggle(Format::Bold);
            sheet.select(Place::default(), Place::default());
            sheet.insert("x");
        };
        assert_eq!(after("ab|", moved), "x|ab");

        let quote = |sheet: &mut Sheet| sheet.set_kind(Kind::Quote);
        assert_eq!(after("a|\nb", quote), "> a|\nb");
        assert_eq!(after("> a|\nb", quote), "a|\nb");
        assert_eq!(after("> |a\nb|", quote), "> a\n> b|");
        assert_eq!(after("|a\n|b", quote), "> a\n|b");
        assert_eq!(after("a|a\n|b", quote), "> aa\n|b");
        let look = sheet("# a|\n").look();
        assert_eq!(look.kind, Some(Kind::Heading(1)));
        assert_eq!(sheet("# a|\nb|").look().kind, None);
        assert!(!sheet("|\n|").look().bold);
    }

    #[test]
    fn links_are_for_words() {
        let link = |sheet: &mut Sheet| sheet.link(Some("/x"));
        assert_eq!(after("a |bc| d", link), "a [bc|](/x) d");
        assert_eq!(after("a b|c d", link), "a [bc|](/x) d");
        assert_eq!(after("a [b|c](/y) d", link), "a [bc|](/x) d");
        assert_eq!(after("a [b|c|d](/y) e", link), "a [bcd|](/x) e");
        assert_eq!(after("a  | b", link), "a  [/x|](/x) b");
        assert_eq!(after("a|b\nc|d", link), "a[b](/x)\n[c|](/x)d");
        let none = |sheet: &mut Sheet| sheet.link(None);
        assert_eq!(after("a [b|c](/y) d", none), "a bc| d");
        assert_eq!(sheet("a [b|c](/y) d").link_words(), "bc");
        assert_eq!(sheet("a [b|c](/y) d").look().href.as_deref(), Some("/y"));
        assert_eq!(sheet("|a [bc](/y)| d").look().href, None);
    }

    #[test]
    fn rows_from_elsewhere() {
        let paste = |text: &'static str| move |sheet: &mut Sheet| sheet.paste(rows(&read(text)));
        assert_eq!(after("a|d", paste("b **c**")), "ab **c|**d");
        assert_eq!(after("|", paste("# b")), "# b|");
        assert_eq!(after("a|", paste("# b")), "ab|");
        assert_eq!(after("- |", paste("b")), "- b|");
        assert_eq!(after("a|d", paste("b\n- c")), "ab\n- c|d");
        assert_eq!(after("|", paste("# b\n- c")), "# b\n- c|");
        assert_eq!(after("a|x|d", paste("")), "ax|d");
        let typed = |sheet: &mut Sheet| sheet.insert("b\r\n\n\u{200b}c\td");
        assert_eq!(after("a|", typed), "ab\nc d|");

        let copied = |text: &str| write(&blocks(&sheet(text).copy()));
        assert_eq!(copied("# a|bc|d"), "bc");
        assert_eq!(copied("# |abcd|"), "# abcd");
        assert_eq!(copied("a|b\n- c\n- d|e"), "b\n\n- c\n- d");
    }

    #[test]
    fn html_has_one_text_for_each_piece() {
        let rows = sheet("# a < \"b\"\n- **c *d***\n- [e](/f)\n1. [g](https://h/?a&b)\n\n> i").rows;
        assert_eq!(
            html(&rows),
            "<h3 data-level=\"1\">a &lt; &quot;b&quot;</h3>\
             <ul><li><strong>c </strong><strong><em>d</em></strong></li>\
             <li><a data-href=\"/f\">e</a></li></ul>\
             <ol><li><a data-href=\"https://h/?a&amp;b\" href=\"https://h/?a&amp;b\">g</a></li></ol>\
             <p><br></p><blockquote>i</blockquote>"
        );
    }

    #[test]
    fn steps_back_and_forward() {
        let (mut sheet, mut history) = (sheet("a|"), History::default());
        let mut step = |sheet: &mut Sheet, text: &str, time: f64| {
            let before = sheet.clone();
            sheet.insert(text);
            history.keep(before, sheet, true, time);
        };
        step(&mut sheet, "b", 0.0);
        step(&mut sheet, "c", 900.0);
        step(&mut sheet, "d", 2000.0);
        sheet.select(Place::default(), Place::default());
        step(&mut sheet, "e", 2100.0);
        assert_eq!(shown(&sheet), "e|abcd");
        for expected in ["|abcd", "abc|", "a|", "a|"] {
            history.back(&mut sheet);
            assert_eq!(shown(&sheet), expected);
        }
        assert_eq!(history.has(), (false, true));
        for expected in ["abc|", "abcd|", "e|abcd"] {
            history.forward(&mut sheet);
            // The caret comes back as it was left.
            let place = sheet.selection().1;
            sheet.select(place, place);
            assert_eq!(shown(&sheet).replace('|', ""), expected.replace('|', ""));
        }
        assert_eq!(history.has(), (true, false));
    }

    /// Whatever somebody does: no crash, the selection stays inside, and the text survives its Markdown.
    #[test]
    fn any_order_of_keys_and_buttons_works() {
        let mut state = 7u32;
        let mut pick = move |count: usize| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 16) as usize % count
        };
        let (mut sheet, mut history) = (sheet("a|"), History::default());
        for round in 0..60_000 {
            let before = sheet.clone();
            let mut place = || Place {
                row: pick(8),
                at: pick(12),
            };
            let (anchor, focus) = (place(), place());
            match pick(20) {
                0..4 => sheet.insert(["a", " ", "é ", "**"][pick(4)]),
                4 => sheet.split(),
                5 => sheet.delete_before((pick(2) == 0).then_some(anchor)),
                6 => sheet.delete_after((pick(2) == 0).then_some(anchor)),
                7..11 => sheet.select(anchor, focus),
                11 => sheet.select(anchor, anchor),
                12 => sheet.toggle(Format::Bold),
                13 => sheet.toggle(Format::Italic),
                14 => sheet.set_kind([Kind::Heading(1), Kind::Bullet, Kind::Number][pick(3)]),
                15 => sheet.link([None, Some("/x"), Some("/y")][pick(3)]),
                16 => sheet.paste(before.copy()),
                17 => sheet.delete(),
                18 => history.back(&mut sheet),
                _ => history.forward(&mut sheet),
            }
            if pick(3) > 0 {
                history.keep(before, &sheet, pick(2) == 0, round as f64 * 300.0);
            }
            let (anchor, focus) = sheet.selection();
            assert_eq!((sheet.within(anchor), sheet.within(focus)), (anchor, focus));
            for row in &sheet.rows {
                assert_eq!(join(row.text.clone()), row.text, "{round}");
            }
            let _ = (sheet.look(), sheet.link_words(), html(&sheet.rows));
            let text = blocks(&sheet.rows);
            assert_eq!(read(&write(&text)), text, "{round}");
            if sheet.rows.len() > 40 {
                sheet = self::sheet("a|\nb");
            }
        }
    }
}
