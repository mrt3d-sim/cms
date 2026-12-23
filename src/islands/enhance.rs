//! What every page gets on top of its plain HTML: the keys of a menu, questions in a dialog, a toast that goes away, and
//! a press that shows at once. One set of listeners on the window, so the pages themselves need nothing for it.

use std::time::Duration;

use leptos::{
    ev, html,
    prelude::*,
    wasm_bindgen::{JsCast, JsValue, closure::Closure},
    web_sys::{
        Document, DomParser, Element, HtmlDialogElement, HtmlElement, MouseEvent, Response,
        SubmitEvent, SupportedType,
    },
};

use super::{Pref, query, root, rows, target};
use crate::content::Localized;

const TOAST: Duration = Duration::from_secs(6);

/// `moved`: "{item} dipindah ke posisi {n} dari {total}".
#[island]
pub fn Enhance(moved: Localized) -> impl IntoView {
    let spoken = NodeRef::<html::Div>::new();
    let moved = StoredValue::new(moved);
    let say = move |text: &str| {
        if let Some(spoken) = spoken.get_untracked() {
            spoken.set_text_content(Some(text));
        }
    };
    let say_moved = move |item: &str, place: usize, total: usize| {
        let text = moved.with_value(|moved| match root().lang() == "en" {
            true => moved.en.clone(),
            false => moved.id.clone(),
        });
        let text = text.replace("{n}", &place.to_string());
        let text = text.replace("{total}", &total.to_string());
        say(&text.replace("{item}", item));
    };
    Effect::new(move |_| {
        menus();
        toast(say);
        rows::drags(say_moved);
        window_event_listener(ev::click, move |ev| clicked(&ev, say_moved));
        window_event_listener(ev::submit, |ev| submitted(&ev));
        // The page came back from the memory of the browser.
        window_event_listener(ev::pageshow, |_| idle());
        let _ = root().class_list().add_1("live");
    });
    view! {
        <div class="sr-only" id="spoken" aria-live="polite" node_ref=spoken></div>
        <dialog class="dialog" id="ask" aria-labelledby="ask-title">
            <h2 id="ask-title"></h2>
            <div id="ask-body"></div>
        </dialog>
    }
}

fn all(selector: &str) -> Vec<HtmlElement> {
    let Ok(found) = document().query_selector_all(selector) else {
        return Vec::new();
    };
    let found = (0..found.length()).filter_map(|i| found.item(i));
    found.filter_map(|one| one.dyn_into().ok()).collect()
}

fn inside(element: &Element, selector: &str) -> Option<Element> {
    element.closest(selector).ok().flatten()
}

// ---------- menus: a `<details>` gets the keys of a menu button ----------

fn items_of(menu: &Element) -> Vec<HtmlElement> {
    let own = all("[data-menu][open] [role=menuitem]");
    own.into_iter()
        .filter(|item| menu.contains(Some(item)))
        .collect()
}

fn close(menu: &Element) {
    let _ = menu.remove_attribute("open");
    if let Some(summary) = query(menu, "summary") {
        let _ = summary.focus();
    }
}

fn menus() {
    for menu in all("details[data-menu]") {
        if let Some(summary) = query(&menu, "summary") {
            let _ = summary.set_attribute("aria-haspopup", "menu");
        }
        if let Some(items) = query(&menu, "[data-items]") {
            let _ = items.set_attribute("role", "menu");
        }
    }
    for item in all("[data-items] :is(a, button)") {
        let _ = item.set_attribute("role", "menuitem");
        let _ = item.set_attribute("tabindex", "-1");
    }
    for form in all("[data-items] form") {
        let _ = form.set_attribute("role", "none");
    }
    let leave = |at: Option<Element>| {
        for menu in all("details[data-menu][open]") {
            if !menu.contains(at.as_ref().map(AsRef::as_ref)) {
                let _ = menu.remove_attribute("open");
            }
        }
    };
    window_event_listener(ev::pointerdown, move |ev| leave(target(&ev)));
    window_event_listener(ev::focusin, move |ev| leave(target(&ev)));
    window_event_listener(ev::keydown, |ev| {
        let at = target(&ev);
        let Some(menu) = at.as_ref().and_then(|at| inside(at, "details[data-menu]")) else {
            return;
        };
        let is_open = menu.has_attribute("open");
        let items = items_of(&menu);
        let place = items
            .iter()
            .position(|item| Some(item.as_ref()) == at.as_ref());
        let key = ev.key();
        let next = match (key.as_str(), place) {
            ("Escape", _) if is_open => {
                close(&menu);
                return ev.prevent_default();
            }
            ("Tab", _) if is_open => return close(&menu),
            ("ArrowDown", None) if !is_open => {
                let _ = menu.set_attribute("open", "");
                0
            }
            ("ArrowDown", None) => 0,
            ("ArrowDown", Some(at)) => at + 1,
            ("ArrowUp", Some(at)) => at + items.len() - 1,
            ("Home", Some(_)) => 0,
            ("End", Some(_)) => items.len() - 1,
            // A link opens with Enter by itself.
            (" ", Some(at)) => {
                items[at].click();
                return ev.prevent_default();
            }
            _ => return,
        };
        ev.prevent_default();
        let items = items_of(&menu);
        if let Some(item) = items.get(next % items.len().max(1)) {
            let _ = item.focus();
        }
    });
}

// ---------- presses ----------

/// What the address of another app takes along (decision 144). It stands in the attribute `name` of a link or a form.
fn with_choices(element: &Element, name: &str) {
    let start = element.get_attribute("data-start");
    let start = start
        .or_else(|| element.get_attribute(name))
        .unwrap_or_default();
    let _ = element.set_attribute("data-start", &start);
    let sign = if start.contains('?') { '&' } else { '?' };
    let (theme, lang) = (Pref::Theme.current(), Pref::Lang.current());
    let _ = element.set_attribute(name, &format!("{start}{sign}theme={theme}&lang={lang}"));
}

fn busy_table() {
    for table in all(".table-scroll") {
        let _ = table.set_attribute("aria-busy", "true");
    }
}

fn clicked(ev: &MouseEvent, say: impl Fn(&str, usize, usize)) {
    let Some(at) = target(ev) else { return };
    let is_plain = !(ev.ctrl_key() || ev.meta_key() || ev.shift_key() || ev.alt_key());
    if let Some(link) = inside(&at, "a[data-app]") {
        with_choices(&link, "href");
    }
    if let Some(summary) = inside(&at, "details[data-menu] > summary") {
        // It opens after this.
        let menu = summary
            .parent_element()
            .filter(|menu| !menu.has_attribute("open"));
        request_animation_frame(move || {
            if let Some(first) = menu.and_then(|menu| query(&menu, "[role=menuitem]")) {
                let _ = first.focus();
            }
        });
    } else if let Some(button) = inside(&at, "[data-close]") {
        let toast = inside(&button, ".toast");
        if let Some(dialog) = inside(&button, "dialog") {
            ev.prevent_default();
            dialog.unchecked_into::<HtmlDialogElement>().close();
        } else if let Some(toast) = toast {
            let _ = toast.set_attribute("hidden", "");
        }
    } else if let Some(button) = inside(&at, "[data-dialog]") {
        let dialog = button.get_attribute("data-dialog").unwrap_or_default();
        if let Some(dialog) = document().get_element_by_id(&dialog) {
            ev.prevent_default();
            open(&dialog.unchecked_into());
        }
    } else if let Some(button) = inside(&at, "button[name=change]") {
        if rows::press(&button, say) {
            ev.prevent_default();
        }
    } else if !is_plain {
        // A new tab.
    } else if let Some(link) = inside(&at, "a[data-confirm]") {
        ev.prevent_default();
        ask(link);
    } else if inside(&at, ".data-table .sort, .pager a[href]").is_some() {
        busy_table();
    }
}

/// The button that was pressed shows it, and pressing it again does nothing.
fn submitted(ev: &SubmitEvent) {
    let Some(form) = target(ev) else { return };
    if ev.default_prevented() {
        return;
    }
    if form.has_attribute("data-busy") {
        return ev.prevent_default();
    }
    let _ = form.set_attribute("data-busy", "");
    if form.has_attribute("data-app") {
        with_choices(&form, "action");
    }
    if let Some(button) = ev.submitter() {
        let _ = button.set_attribute("aria-busy", "true");
    }
    if form
        .get_attribute("role")
        .is_some_and(|role| role == "search")
    {
        busy_table();
    }
}

fn idle() {
    for form in all("[data-busy]") {
        let _ = form.remove_attribute("data-busy");
    }
    for element in all("[aria-busy]") {
        let _ = element.remove_attribute("aria-busy");
    }
}

// ---------- questions ----------

fn open(dialog: &HtmlDialogElement) {
    let _ = dialog.show_modal();
    if let Some(cancel) = query(dialog, "[data-close]") {
        let _ = cancel.focus();
    }
}

/// Opens the question of the page that `link` leads to. Whatever goes wrong, the browser goes to that page.
fn ask(link: Element) {
    let href = link.get_attribute("href").unwrap_or_default();
    // Where the focus returns to when the dialog closes.
    if let Some(menu) = inside(&link, "details[data-menu]") {
        close(&menu);
    }
    let go = {
        let href = href.clone();
        move || {
            let _ = window().location().assign(&href);
        }
    };
    let (no_answer, no_text) = (go.clone(), go.clone());
    let on_page = Closure::once(move |page: JsValue| {
        let page = page.as_string().unwrap_or_default();
        if !show_question(&page) {
            go();
        }
    });
    let on_no_text = Closure::once(move |_: JsValue| no_text());
    let on_answer = Closure::once(move |answer: JsValue| {
        if let Ok(text) = answer.unchecked_into::<Response>().text() {
            let _ = text.then2(&on_page, &on_no_text);
            on_page.forget();
            on_no_text.forget();
        }
    });
    let on_no_answer = Closure::once(move |_: JsValue| no_answer());
    let _ = window()
        .fetch_with_str(&href)
        .then2(&on_answer, &on_no_answer);
    on_answer.forget();
    on_no_answer.forget();
}

fn show_question(page: &str) -> bool {
    let parsed = DomParser::new().and_then(|p| p.parse_from_string(page, SupportedType::TextHtml));
    let Ok(page) = parsed else { return false };
    let find = |of: &Document, selector: &str| of.query_selector(selector).ok().flatten();
    let found = find(&page, "main h1").zip(find(&page, ".question"));
    let Some((title, question)) = found else {
        return false;
    };
    let parts = [("#ask-title", title), ("#ask-body", question)];
    for (place, from) in parts {
        let Some(place) = find(&document(), place) else {
            return false;
        };
        place.set_text_content(None);
        while let Some(node) = from.first_child() {
            let _ = place.append_child(&node);
        }
    }
    let Some(dialog) = document().get_element_by_id("ask") else {
        return false;
    };
    open(&dialog.unchecked_into());
    true
}

// ---------- toast ----------

fn toast(say: impl Fn(&str) + 'static) {
    let Some(toast) = all(".toast").pop() else {
        return;
    };
    // A status that is there when the page opens is not read out; a change of one is.
    if let Some(title) = query(&toast, ".notice-title") {
        let text = title.inner_text();
        set_timeout(move || say(&text), Duration::from_millis(300));
    }
    leave_later(toast, TOAST);
}

fn leave_later(toast: HtmlElement, after: Duration) {
    set_timeout(
        move || {
            if matches!(toast.matches(":is(:hover, :focus-within)"), Ok(true)) {
                leave_later(toast, Duration::from_secs(1));
            } else {
                let _ = toast.set_attribute("hidden", "");
            }
        },
        after,
    );
}
