//! The editor of a formatted text, in the place of the textarea with its Markdown ("Shared controls" in
//! `platform/docs/DESIGN.md`). What each key and button does is in `rich::editing`; this asks the browser and draws.
//!
//! The browser writes nothing here by itself: every input is stopped, done to the rows, and drawn. No script can stop a
//! character that is composed, with a dead key or an input method; there the rows follow what is on the page.

use leptos::{
    ev, html,
    prelude::*,
    wasm_bindgen::{JsCast, closure::Closure},
    web_sys::{
        AbstractRange, DataTransfer, DomParser, DomRect, Element, EventTarget, FocusOptions,
        HtmlElement, HtmlTextAreaElement, KeyboardEvent, Node, Range, SupportedType, Text,
    },
};

use super::{both, changed, length_of, now, query, root as page};
use crate::{
    content::Localized,
    icons::{Icon, icon},
    rich::{
        Kind, Row, blocks,
        editing::{self, Format, History, Look, Place, Sheet},
        length,
        paste::{self, Piece, pasted, shown},
        read, rows, words, write,
    },
    validate::{ADDRESS, is_address},
};

#[derive(Clone, Copy, PartialEq)]
pub enum Tool {
    Format(Format),
    Link,
    Kind(Kind),
    Undo,
    Redo,
}

/// The buttons: what they do, the key of their name, their picture, and what to press with Ctrl or Cmd for the same.
pub const TOOLS: [(Tool, &str, Icon, &str); 10] = [
    (Tool::Format(Format::Bold), "bold", Icon::Bold, "B"),
    (Tool::Format(Format::Italic), "italic", Icon::Italic, "I"),
    (Tool::Link, "link", Icon::Link, "K"),
    (Tool::Kind(Kind::Heading(1)), "heading", Icon::Heading, ""),
    (
        Tool::Kind(Kind::Heading(2)),
        "subheading",
        Icon::Subheading,
        "",
    ),
    (Tool::Kind(Kind::Bullet), "bullets", Icon::Bullets, ""),
    (Tool::Kind(Kind::Number), "numbers", Icon::Numbers, ""),
    (Tool::Kind(Kind::Quote), "quote", Icon::Quote, ""),
    (Tool::Undo, "undo", Icon::Undo, "Z"),
    (Tool::Redo, "redo", Icon::Redo, "Shift+Z"),
];

/// The textarea inside carries the value, and is what the page shows without scripts or until they run. Then the editor
/// takes its place and its id, so the label and the links to a problem keep working. `names`: in the order of `TOOLS`.
#[island]
pub fn RichField(
    id: String,
    lang: String,
    wrong: bool,
    described_by: Option<String>,
    max: usize,
    count: usize,
    over: Localized,
    toolbar: Localized,
    names: Vec<Localized>,
    address: Localized,
    apply: Localized,
    remove: Localized,
    cancel: Localized,
    wrong_address: Localized,
    children: Children,
) -> impl IntoView {
    let ready = RwSignal::new(false);
    let count = RwSignal::new(count);
    let look = RwSignal::new(Look::default());
    let steps = RwSignal::new((false, false));
    // The button that the Tab key goes to.
    let stop = RwSignal::new(0);
    // The words and the address that the link panel is open for.
    let panel = RwSignal::new(None::<(String, Option<String>)>);
    let is_wrong = RwSignal::new(false);
    let state = StoredValue::new((Sheet::new(&[]), History::default()));
    let is_composing = StoredValue::new(false);
    let root = NodeRef::<html::Div>::new();
    let head = NodeRef::<html::Div>::new();
    let text = NodeRef::<html::Div>::new();
    let form = NodeRef::<html::Div>::new();
    let input = NodeRef::<html::Input>::new();

    let sheet = move || state.with_value(|(sheet, _)| sheet.clone());
    let refresh = move || {
        let (seen, has) = state.with_value(|(sheet, history)| (sheet.look(), history.has()));
        // Every move of the caret comes here.
        if look.get_untracked() != seen {
            look.set(seen);
        }
        if steps.get_untracked() != has {
            steps.set(has);
        }
    };
    // Takes over where the selection is by now.
    let follow = move || {
        let places = text.get_untracked().and_then(|text| selected(&text));
        if let Some((anchor, focus)) = places {
            state.update_value(|(sheet, _)| sheet.select(anchor, focus));
            refresh();
        }
    };
    // Into the text, with the selection as it was.
    let enter = move || {
        if let Some(text) = text.get_untracked() {
            let options = FocusOptions::new();
            options.set_prevent_scroll(true);
            let _ = text.focus_with_options(&options);
            select(&text, sheet().selection());
        }
    };
    // Safari gives the focus to a text that a link leads to, but no caret: nobody could type then. A tap sets its own
    // caret after the focus, but on an iPhone only where there is none yet.
    let on_focus = move |_| {
        request_animation_frame(move || {
            let has_focus = |text: &_| document().active_element().as_ref() == Some(text);
            let text = text.get_untracked().filter(|text| has_focus(text));
            if let Some(text) = text.filter(|text| selected(text).is_none()) {
                select(&text, sheet().selection());
            }
        });
    };
    let show = move |before: &Sheet| {
        let (Some(text), after) = (text.get_untracked(), sheet()) else {
            return;
        };
        draw(&text, after.rows());
        select(&text, after.selection());
        keep_in_sight(head.get_untracked().as_deref());
        refresh();
        if before.rows() == after.rows() {
            return;
        }
        let blocks = blocks(after.rows());
        count.set(length(&rows(&blocks)));
        let field = root
            .get_untracked()
            .and_then(|root| query(&root, "textarea"));
        if let Some(field) = field {
            let field: HtmlTextAreaElement = field.unchecked_into();
            field.set_value(&write(&blocks));
            changed(&field);
        }
    };
    let edit = move |is_typing: bool, change: &dyn Fn(&mut Sheet)| {
        let before = sheet();
        state.update_value(|(sheet, history)| {
            change(sheet);
            history.keep(before.clone(), sheet, is_typing, now());
        });
        show(&before);
    };
    let close = move || {
        panel.set(None);
        enter();
    };
    let press = move |tool: Tool| {
        if tool == Tool::Link && panel.with_untracked(Option::is_none) {
            let sheet = sheet();
            is_wrong.set(false);
            let href = sheet.look().href.map(|href| href.to_string());
            panel.set(Some((sheet.link_words(), href)));
            // It is on the page after the next update.
            request_animation_frame(move || {
                if let Some(input) = input.get_untracked() {
                    let _ = input.focus();
                    input.select();
                }
            });
            return;
        }
        close();
        match tool {
            Tool::Format(format) => edit(false, &|sheet| sheet.toggle(format)),
            Tool::Kind(kind) => edit(false, &|sheet| sheet.set_kind(kind)),
            Tool::Link => {}
            Tool::Undo | Tool::Redo => {
                let before = sheet();
                state.update_value(|(sheet, history)| match tool {
                    Tool::Undo => history.back(sheet),
                    _ => history.forward(sheet),
                });
                show(&before);
            }
        }
    };

    // What a paste or a drop has for this text.
    let take = move |data: &DataTransfer, place: Option<(Place, Place)>| {
        let get = |format| data.get_data(format).unwrap_or_default();
        let parse = |html: &str| {
            let page = DomParser::new()
                .ok()?
                .parse_from_string(html, SupportedType::TextHtml);
            let body = page.ok()?.body()?;
            Some(pasted(&pieces_of(&body))).filter(|found| !found.is_empty())
        };
        let (found, plain) = (parse(&get("text/html")), get("text/plain"));
        let plain = plain.trim_end_matches(['\n', '\r']);
        // A picture has no words, and takes none away.
        if found.is_none() && plain.is_empty() {
            return;
        }
        edit(false, &|sheet| {
            if let Some((from, to)) = place {
                sheet.select(from, to);
            }
            match &found {
                Some(rows) => sheet.paste(rows.clone()),
                None => sheet.insert(plain),
            }
        });
    };

    let on_input_soon = move |ev: ev::InputEvent| {
        let kind = ev.input_type();
        let is_composed = ev.is_composing() || kind.contains("omposition");
        // Safari does not say what it is about when it writes what somebody has dictated.
        if is_composed || !ev.cancelable() || kind.is_empty() {
            return;
        }
        ev.prevent_default();
        let Some(text) = text.get_untracked() else {
            return;
        };
        follow();
        // What it is about: a word that the browser corrects, or as far as a deleting key goes.
        let target: Option<AbstractRange> = ev.get_target_ranges().get(0).dyn_into().ok();
        let target = target.and_then(|range| {
            let from = place_of(&text, &range.start_container(), range.start_offset());
            from.zip(place_of(&text, &range.end_container(), range.end_offset()))
        });
        match kind.as_str() {
            "insertText" | "insertReplacementText" | "insertFromYank" | "insertTranspose" => {
                let plain = || ev.data_transfer()?.get_data("text/plain").ok();
                let typed = ev.data().or_else(plain).unwrap_or_default();
                edit(true, &|sheet| {
                    if let Some((from, to)) = target {
                        sheet.select(from, to);
                    }
                    sheet.insert(&typed);
                });
            }
            "insertParagraph" | "insertLineBreak" => edit(false, &Sheet::split),
            "historyUndo" => press(Tool::Undo),
            "historyRedo" => press(Tool::Redo),
            "formatBold" => press(Tool::Format(Format::Bold)),
            "formatItalic" => press(Tool::Format(Format::Italic)),
            "insertFromDrop" => {
                if let Some(data) = ev.data_transfer() {
                    take(&data, target);
                }
            }
            // Half of moving a text with the mouse, which this has not: without the other half, the text would be gone.
            "deleteByDrag" => {}
            _ if kind.starts_with("delete") => edit(true, &|sheet| {
                if kind.ends_with("Backward") {
                    sheet.delete_before(target.map(|(from, _)| from));
                } else if kind.ends_with("Forward") {
                    sheet.delete_after(target.map(|(_, to)| to));
                } else {
                    sheet.delete();
                }
            }),
            _ => {}
        }
    };
    let on_key = move |ev: KeyboardEvent| {
        // 229: in Safari the key that ends a composition comes after its end.
        if ev.is_composing() || ev.key_code() == 229 {
            return;
        }
        let key = ev.key().to_uppercase();
        if key == "BACKSPACE" {
            follow();
            let sheet = sheet();
            // At the start of the text, a browser says nothing about this key.
            if sheet.is_caret() && sheet.selection().1.at == 0 {
                edit(false, &|sheet| sheet.delete_before(None));
                ev.prevent_default();
            }
            return;
        }
        let (is_mac, is_shift) = (is_mac(), ev.shift_key());
        if ev.alt_key() || !(if is_mac { ev.meta_key() } else { ev.ctrl_key() }) {
            return;
        }
        let keys = if is_shift {
            format!("Shift+{key}")
        } else {
            key
        };
        let tool = TOOLS.iter().find(|(.., own)| *own == keys);
        let tool = tool.map(|(tool, ..)| *tool);
        if let Some(tool) = tool.or((keys == "Y" && !is_mac).then_some(Tool::Redo)) {
            follow();
            press(tool);
            ev.prevent_default();
        }
    };
    // Takes over what the browser has written. `composed`: the characters, when it knows them.
    let adopt = move |composed: Option<String>| {
        let Some(text) = text.get_untracked() else {
            return;
        };
        let (before, seen) = (sheet(), shown(&pieces_of(&text)));
        let mut after = before.clone();
        after.insert(&composed.unwrap_or_default());
        let line = |row: &Row| words(&row.text);
        if !(after.rows().iter().map(line)).eq(seen.iter().map(line)) {
            after = before.clone();
            after.replace(seen);
            if let Some((anchor, focus)) = selected(&text) {
                after.select(anchor, focus);
            }
        }
        state.update_value(|(sheet, history)| {
            history.keep(before.clone(), &after, true, now());
            *sheet = after;
        });
        show(&before);
    };
    let on_input = move |_| {
        if !is_composing.get_value() {
            adopt(None);
        }
    };
    let on_compose = move |_| {
        follow();
        is_composing.set_value(true);
    };
    let on_composed = move |ev: ev::CompositionEvent| {
        is_composing.set_value(false);
        adopt(ev.data());
    };

    let copy = move |ev: &ev::ClipboardEvent| {
        follow();
        let sheet = sheet();
        let Some(data) = ev.clipboard_data().filter(|_| !sheet.is_caret()) else {
            return;
        };
        let copied = sheet.copy();
        // A part of a line goes into a line elsewhere, not below it.
        let html = match &copied[..] {
            [Row { kind, text }] if *kind == Kind::Paragraph => editing::line_html(text),
            copied => editing::html(copied),
        };
        let lines: Vec<_> = copied.iter().map(|row| words(&row.text)).collect();
        let _ = data.set_data("text/html", &html);
        let _ = data.set_data("text/plain", &lines.join("\n"));
        ev.prevent_default();
    };
    let on_cut = move |ev: ev::ClipboardEvent| {
        copy(&ev);
        if ev.default_prevented() {
            edit(false, &Sheet::delete);
        }
    };
    let on_paste = move |ev: ev::ClipboardEvent| {
        ev.prevent_default();
        follow();
        if let Some(data) = ev.clipboard_data() {
            take(&data, None);
        }
    };

    let set_link = move || {
        let Some(input) = input.get_untracked() else {
            return;
        };
        let address = input.value().trim().to_owned();
        if !is_address(&address) || address.chars().count() > ADDRESS {
            // Gone for a moment, so that a screen reader says it every time.
            is_wrong.set(false);
            request_animation_frame(move || is_wrong.set(true));
            let _ = input.focus();
            return;
        }
        close();
        edit(false, &|sheet| sheet.link(Some(&address)));
    };
    let remove_link = move |_| {
        close();
        edit(false, &|sheet| sheet.link(None));
    };
    let on_panel_key = move |ev: KeyboardEvent| {
        let is_input = super::target(&ev).is_some_and(|at| at.tag_name() == "INPUT");
        match ev.key().as_str() {
            "Enter" if is_input && !ev.is_composing() => set_link(),
            "Escape" => close(),
            _ => return,
        }
        ev.prevent_default();
    };
    // Whoever goes to another tab for the address finds the panel open.
    let on_leave = move |_| {
        request_animation_frame(move || {
            let at = document().active_element();
            let is_inside = form
                .get_untracked()
                .is_some_and(|form| form.contains(at.as_deref()));
            if !is_inside {
                panel.set(None);
            }
        });
    };
    // Pressing a button takes no focus from the text or the address. In Safari nothing would have it then.
    let on_mouse = |ev: ev::MouseEvent| {
        if super::target(&ev).is_some_and(|at| at.tag_name() != "INPUT") {
            ev.prevent_default();
        }
    };
    let on_tool_key = move |ev: KeyboardEvent| {
        let (at, all) = (stop.get_untracked(), TOOLS.len());
        let to = match ev.key().as_str() {
            "ArrowRight" => (at + 1) % all,
            "ArrowLeft" => (at + all - 1) % all,
            "Home" => 0,
            "End" => all - 1,
            "Escape" => {
                enter();
                return ev.prevent_default();
            }
            _ => return,
        };
        ev.prevent_default();
        stop.set(to);
        let button = format!("button:nth-child({})", to + 1);
        if let Some(button) = head.get_untracked().and_then(|head| query(&head, &button)) {
            let _ = button.focus();
        }
    };

    let label_id = format!("{id}-label");
    let of_label = label_id.clone();
    Effect::new(move |_| {
        let field = root
            .get_untracked()
            .and_then(|root| query(&root, "textarea"));
        let (Some(field), Some(text)) = (field, text.get_untracked()) else {
            return;
        };
        let field: HtmlTextAreaElement = field.unchecked_into();
        // A browser can have filled the form again after a reload. Until somebody changes the text, it is sent as it came.
        let markdown = field.value();
        let blocks = read(&markdown);
        count.set(length(&rows(&blocks)));
        // Somebody can have begun to type.
        let has_focus = document().active_element().as_ref() == Some(&field);
        let caret = field.selection_end().ok().flatten();
        let sheet = match caret.filter(|_| has_focus) {
            Some(caret) => Sheet::typed_in(&markdown, caret as usize),
            None => Sheet::new(&blocks),
        };
        draw(&text, sheet.rows());
        state.set_value((sheet, History::default()));
        refresh();
        if has_focus {
            request_animation_frame(enter);
        }
        field.set_hidden(true);
        let _ = field.remove_attribute("id");
        if let Some(hint) = document().get_element_by_id("rich-hint") {
            hint.unchecked_into::<HtmlElement>().set_hidden(true);
        }
        if let Some(label) = document().get_element_by_id(&of_label) {
            listen(&label, "click", enter);
        }
        listen(&document(), "selectionchange", move || {
            if !is_composing.get_value() {
                follow();
            }
        });
        ready.set(true);
    });

    let tools_id = format!("{id}-tools");
    let address_id = format!("{id}-address");
    let wrong_id = format!("{address_id}-advice");
    let of_tools = id.clone();
    let tools_name = format!("{tools_id} {label_id}");
    let buttons = move || {
        let start = if is_mac() { "Meta+" } else { "Control+" };
        let button = |(i, ((tool, _, shape, keys), name)): (usize, ((Tool, _, _, &str), _))| {
            let is_on = move || {
                look.with(|look| match tool {
                    Tool::Format(Format::Bold) => Some(look.bold),
                    Tool::Format(Format::Italic) => Some(look.italic),
                    Tool::Link => Some(look.href.is_some()),
                    Tool::Kind(kind) => Some(look.kind == Some(kind)),
                    Tool::Undo | Tool::Redo => None,
                })
            };
            let is_off = move || match tool {
                Tool::Undo => !steps.get().0,
                Tool::Redo => !steps.get().1,
                _ => false,
            };
            let is_open =
                move || (tool == Tool::Link).then(|| panel.with(Option::is_some).to_string());
            view! {
                <button
                    type="button"
                    class="icon-btn"
                    tabindex=move || if stop.get() == i { "0" } else { "-1" }
                    aria-pressed=move || is_on().map(|on| on.to_string())
                    aria-disabled=move || is_off().then_some("true")
                    aria-expanded=is_open
                    aria-keyshortcuts=(!keys.is_empty()).then(|| format!("{start}{keys}"))
                    on:click=move |_| {
                        stop.set(i);
                        press(tool);
                    }
                >
                    {icon(shape, 18, "")}
                    <span class="tip">{both(name)}</span>
                </button>
            }
        };
        let tools = TOOLS.into_iter().zip(names.iter().cloned());
        tools.enumerate().map(button).collect_view()
    };
    let link_panel = move || {
        let (words, href) = panel.get()?;
        let is_link = href.is_some();
        let advice = {
            let wrong_address = wrong_address.clone();
            move || {
                let text = || both(wrong_address.clone());
                is_wrong
                    .get()
                    .then(|| view! { <p>{icon(Icon::Alert, 14, "")} <span>{text()}</span></p> })
            }
        };
        let of_words = (!words.is_empty()).then(|| format!(" “{words}”"));
        let remove = is_link.then(|| {
            view! { <button type="button" class="btn" on:click=remove_link>{both(remove.clone())}</button> }
        });
        // What is typed here is no change of the text yet. The label repeats words of it, and those are never read aloud.
        Some(view! {
            <div class="rich-link" data-silent="" node_ref=form on:keydown=on_panel_key on:focusout=on_leave on:input=|ev| ev.stop_propagation()>
                <label for=address_id.clone()>{both(address.clone())} {of_words}</label>
                <input
                    class="input"
                    type="text"
                    inputmode="url"
                    autocapitalize="none"
                    spellcheck="false"
                    id=address_id.clone()
                    node_ref=input
                    value=href
                    aria-invalid=move || is_wrong.get().then_some("true")
                    aria-describedby=wrong_id.clone()
                />
                <div class="advice" role="alert" id=wrong_id.clone()>{advice}</div>
                <div class="actions">
                    <button type="button" class="btn" on:click=move |_| set_link()>{both(apply.clone())}</button>
                    {remove}
                    <button type="button" class="btn" on:click=move |_| close()>{both(cancel.clone())}</button>
                </div>
            </div>
        })
    };
    view! {
        <div class="counted" node_ref=root>
            <div class="rich-head" hidden=move || !ready.get() node_ref=head on:mousedown=on_mouse>
                <div
                    class="rich-tools"
                    role="toolbar"
                    aria-labelledby=tools_name
                    aria-controls=of_tools
                    on:keydown=on_tool_key
                >
                    {move || ready.get().then(&buttons)}
                </div>
                <span class="sr-only" id=tools_id>{both(toolbar)}</span>
                {link_panel}
            </div>
            <div
                class="input rich rich-edit"
                node_ref=text
                id=move || ready.get().then(|| id.clone())
                hidden=move || !ready.get()
                contenteditable="true"
                role="textbox"
                aria-multiline="true"
                aria-labelledby=label_id
                aria-describedby=described_by
                aria-invalid=wrong.then_some("true")
                lang=lang
                // A browser that translates the page would write its words into the text.
                translate="no"
                on:focus=on_focus
                on:beforeinput=on_input_soon
                on:input=on_input
                on:keydown=on_key
                on:compositionstart=on_compose
                on:compositionend=on_composed
                on:copy=move |ev| copy(&ev)
                on:cut=on_cut
                on:paste=on_paste
                on:dragstart=|ev| ev.prevent_default()
            ></div>
            {children()}
            {length_of(count, max, over)}
        </div>
    }
}

fn is_mac() -> bool {
    let platform = window().navigator().platform().unwrap_or_default();
    ["Mac", "iP"].iter().any(|name| platform.starts_with(name))
}

/// For as long as the page is open.
fn listen(target: &EventTarget, event: &str, run: impl Fn() + 'static) {
    let run = Closure::<dyn Fn()>::new(run);
    let _ = target.add_event_listener_with_callback(event, run.as_ref().unchecked_ref());
    run.forget();
}

// ---------- between the page and the rows ----------

fn children(node: &Node) -> Vec<Node> {
    let nodes = node.child_nodes();
    (0..nodes.length()).filter_map(|i| nodes.item(i)).collect()
}

fn pieces_of(node: &Node) -> Vec<Piece> {
    let piece = |node: Node| {
        let node = match node.dyn_into::<Text>() {
            Ok(text) => return Some(Piece::Text(text.data())),
            Err(node) => node.dyn_into::<Element>().ok()?,
        };
        let level = node.get_attribute("data-level");
        Some(Piece::Element(paste::Element {
            tag: node.local_name(),
            style: node.get_attribute("style").unwrap_or_default(),
            href: node.get_attribute("href"),
            own_href: node.get_attribute("data-href"),
            own_level: level.and_then(|level| level.parse().ok()),
            pieces: pieces_of(&node),
        }))
    };
    children(node).into_iter().filter_map(piece).collect()
}

fn rows_in(text: &Element) -> Vec<Element> {
    let Ok(found) = text.query_selector_all("p, h3, h4, li, blockquote") else {
        return Vec::new();
    };
    let found = (0..found.length()).filter_map(|i| found.item(i));
    found.filter_map(|row| row.dyn_into().ok()).collect()
}

fn texts_in(node: &Node) -> Vec<Text> {
    let texts = |node: Node| match node.dyn_into::<Text>() {
        Ok(text) => vec![text],
        Err(node) => texts_in(&node),
    };
    children(node).into_iter().flat_map(texts).collect()
}

/// The place of a point of the page: the row it is in, or the next one, and the characters before it.
fn place_of(text: &Element, node: &Node, offset: u32) -> Option<Place> {
    let (range, rows) = (Range::new().ok()?, rows_in(text));
    for (row, element) in rows.iter().enumerate() {
        range.select_node_contents(element).ok()?;
        match range.compare_point(node, offset).ok()? {
            ..0 => return Some(Place { row, at: 0 }),
            0 => {
                range.set_end(node, offset).ok()?;
                let at = String::from(range.to_string()).chars().count();
                return Some(Place { row, at });
            }
            _ => {}
        }
    }
    // Below them all. `Sheet::select` keeps a place inside.
    Some(Place {
        row: rows.len(),
        at: usize::MAX,
    })
}

/// The selection, when it is in this text.
fn selected(text: &Element) -> Option<(Place, Place)> {
    let selection = window().get_selection().ok()??;
    let place = |node: Option<Node>, offset| {
        let node = node.filter(|node| text.contains(Some(node)))?;
        place_of(text, &node, offset)
    };
    let anchor = place(selection.anchor_node(), selection.anchor_offset());
    anchor.zip(place(selection.focus_node(), selection.focus_offset()))
}

fn select(text: &Element, (anchor, focus): (Place, Place)) {
    let rows = rows_in(text);
    let point = |place: Place| -> Option<(Node, u32)> {
        let row = rows.get(place.row)?;
        let mut left = place.at;
        for text in texts_in(row) {
            let characters = text.data();
            let count = characters.chars().count();
            if left <= count {
                // A browser counts in units of UTF-16.
                let units = characters
                    .chars()
                    .take(left)
                    .map(char::len_utf16)
                    .sum::<usize>();
                return Some((text.into(), units as u32));
            }
            left -= count;
        }
        Some((row.clone().into(), 0))
    };
    if let (Ok(Some(selection)), Some(((from, start), (to, end)))) =
        (window().get_selection(), point(anchor).zip(point(focus)))
    {
        let _ = selection.set_base_and_extent(&from, start, &to, end);
    }
}

fn draw(text: &Element, rows: &[Row]) {
    if let Ok(new) = document().create_element("div") {
        new.set_inner_html(&editing::html(rows));
        patch(text, &new);
    }
}

/// Makes what is in one node equal to what is in another, and touches nothing else: a browser and a screen reader take a
/// text that is written again for a new one.
fn patch(old: &Node, new: &Node) {
    let (mut old_nodes, mut new_nodes) = (children(old), children(new));
    let mut rest = None;
    while let (Some(a), Some(b)) = (old_nodes.last(), new_nodes.last())
        && a.is_equal_node(Some(b))
    {
        new_nodes.pop();
        rest = old_nodes.pop();
    }
    let without_content = |node: &Node| node.clone_node().ok();
    for (i, node) in new_nodes.iter().enumerate() {
        let _ = match old_nodes.get(i) {
            None => old.insert_before(node, rest.as_ref()).is_ok(),
            Some(same) if same.is_equal_node(Some(node)) => true,
            Some(like) if like.is_instance_of::<Text>() && node.is_instance_of::<Text>() => {
                like.set_node_value(node.node_value().as_deref());
                true
            }
            Some(like)
                if without_content(like)
                    .is_some_and(|like| like.is_equal_node(without_content(node).as_ref())) =>
            {
                patch(like, node);
                true
            }
            Some(other) => old.replace_child(node, other).is_ok(),
        };
    }
    for extra in old_nodes.iter().skip(new_nodes.len()) {
        let _ = old.remove_child(extra);
    }
}

/// Scrolls the page to the caret, which a browser does only for what it writes by itself. `head`: stands over the text.
fn keep_in_sight(head: Option<&HtmlElement>) {
    let place = || -> Option<DomRect> {
        let selection = window().get_selection().ok()??;
        let (node, at) = (selection.focus_node()?, selection.focus_offset());
        if let Some(row) = node.dyn_ref::<Element>() {
            return Some(row.get_bounding_client_rect());
        }
        // Not every browser has a place for a range without a character.
        let range = Range::new().ok()?;
        range.set_start(&node, at.saturating_sub(1)).ok()?;
        range.set_end(&node, at.max(1)).ok()?;
        Some(range.get_bounding_client_rect())
    };
    let edges = || -> Option<(f64, f64)> {
        let style = window().get_computed_style(&page()).ok()??;
        let kept = |side: &str| -> Option<f64> {
            let kept = style.get_property_value(&format!("scroll-padding-{side}"));
            kept.ok()?.strip_suffix("px")?.parse().ok()
        };
        let bottom = window().inner_height().ok()?.as_f64()? - kept("bottom")?;
        // The keyboard of an iPhone covers the page and does not make it smaller.
        let seen = window().visual_viewport();
        let seen = seen.map(|seen| seen.offset_top() + seen.height());
        Some((kept("top")?, seen.map_or(bottom, |seen| seen.min(bottom))))
    };
    let (Some(caret), Some((top, bottom)), Some(head)) = (place(), edges(), head) else {
        return;
    };
    let top = head.get_bounding_client_rect().bottom().max(top);
    let by = (caret.bottom() - bottom).max(0.0) + (caret.top() - top).min(0.0);
    if by != 0.0 {
        window().scroll_by_with_x_and_y(0.0, by);
    }
}
