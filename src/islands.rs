//! The parts of the pages that run in the browser. Everything else is plain HTML from the server, and every page works
//! without these: they count, warn, switch the theme and the language, and save somebody a page or a round trip.

mod date;
mod enhance;
mod rich;
mod rows;
mod select;

use std::time::Duration;

use leptos::{
    ev,
    html::{Button, Div},
    prelude::*,
    wasm_bindgen::{JsCast, JsValue, closure::Closure},
    web_sys::{
        self, BeforeUnloadEvent, Element, Event, EventInit, HtmlElement, HtmlInputElement,
        KeyboardEvent, RequestCredentials, RequestInit, js_sys,
    },
};
use serde::{Deserialize, Serialize};

use crate::{
    content::Localized,
    icons::{Icon, flag, icon},
    validate::length,
};

#[cfg(feature = "ssr")]
pub use {
    date::DateField,
    enhance::Enhance,
    rich::{RichField, TOOLS},
    select::Select,
};

#[wasm_bindgen::prelude::wasm_bindgen]
extern "C" {
    /// In `src/admin/head.js`: writes the cookie that all apps share (decision 580).
    #[wasm_bindgen(js_name = sharePref)]
    fn share_pref(name: &str, value: &str);
}

/// A text in both languages; the style sheet shows the one of `<html lang>`, so a switch needs no request.
pub fn both(text: Localized) -> AnyView {
    view! {
        <span data-lang="id" lang="id">{text.id}</span>
        <span data-lang="en" lang="en">{text.en}</span>
    }
    .into_any()
}

/// The length under a text field, counted by the same function as on the server.
#[island]
pub fn Counter(max: usize, count: usize, over: Localized, children: Children) -> impl IntoView {
    let count = RwSignal::new(count);
    let root = NodeRef::<Div>::new();
    // Somebody can type before this runs, and browsers fill a form again after a reload.
    Effect::new(move |_| {
        let field = root.get().and_then(|root| query(&root, "input, textarea"));
        if let Some(field) = field {
            count.set(length(&text_of(&field)));
        }
    });
    view! {
        <div class="counted" node_ref=root on:input=move |ev| count.set(length(&event_target_value(&ev)))>
            {children()}
            {length_of(count, max, over)}
        </div>
    }
}

/// At the end of the row with the label.
fn length_of(count: RwSignal<usize>, max: usize, over: Localized) -> AnyView {
    let level = move || match count.get() {
        n if n > max => "over",
        n if n * 10 >= max * 9 => "near",
        _ => "",
    };
    view! {
        <span class="count num" data-level=level>
            {move || count.get()} " / " {max}
            <span class="count-over">" · " {both(over)}</span>
        </span>
    }
    .into_any()
}

/// A button that copies the field inside. Without it, or when the browser does not allow it, the text can still be
/// selected; the button is hidden while there are no scripts.
#[island]
pub fn Copy(copy: Localized, copied: Localized, children: Children) -> impl IntoView {
    let done = RwSignal::new(false);
    let root = NodeRef::<Div>::new();
    let on_click = move |_| {
        let field = root.get_untracked().and_then(|root| query(&root, "input"));
        let Some(field) = field.and_then(|field| field.dyn_into::<HtmlInputElement>().ok()) else {
            return;
        };
        field.select();
        // Elsewhere a browser has no clipboard to write to.
        if window().is_secure_context() {
            let written = window().navigator().clipboard().write_text(&field.value());
            let on_written = Closure::once(move |_: JsValue| done.set(true));
            let on_refused = Closure::once(|_: JsValue| ());
            let _ = written.then2(&on_written, &on_refused);
            on_written.forget();
            on_refused.forget();
        }
    };
    view! {
        <div class="copy" node_ref=root>
            {children()}
            <button type="button" class="btn" on:click=on_click>{icon(Icon::Copy, 16, "")} {both(copy)}</button>
            <span role="status"><span hidden=move || !done.get()>{both(copied)}</span></span>
        </div>
    }
}

/// Says that the form `editor` has changes that are not saved, and asks before the page is left with them.
#[island]
pub fn Unsaved(unsaved: bool, children: Children) -> impl IntoView {
    let unsaved = RwSignal::new(unsaved);
    Effect::new(move |_| {
        let saving = StoredValue::new(false);
        let is_editor =
            |ev: &Event| target(ev).is_some_and(|t| matches!(t.closest("#editor"), Ok(Some(_))));
        window_event_listener(ev::input, move |ev| {
            if is_editor(&ev) {
                unsaved.set(true);
            }
        });
        window_event_listener(ev::submit, move |ev| saving.set_value(is_editor(&ev)));
        window_event_listener(ev::beforeunload, move |ev: BeforeUnloadEvent| {
            if unsaved.get_untracked() && !saving.get_value() {
                ev.prevent_default();
            }
        });
    });
    view! {
        <span class="unsaved" role="status">
            <span hidden=move || !unsaved.get()>{children()}</span>
        </span>
    }
}

/// Keeps somebody signed in while a page is open: an access token lasts ten minutes, and this gets a new one after five.
/// `refresh` is the address for that at `auth`, `age` the seconds since the token of this page was made.
#[island]
pub fn Session(refresh: String, age: f64) -> impl IntoView {
    Effect::new(move |_| {
        // By the clock: a timer stands still while the computer sleeps.
        let seconds = || now() / 1000.0;
        let last = StoredValue::new(seconds() - age);
        let renew = {
            let refresh = refresh.clone();
            move |after: f64| {
                if seconds() - last.get_value() < after {
                    return;
                }
                last.set_value(seconds());
                let options = RequestInit::new();
                options.set_method("POST");
                options.set_credentials(RequestCredentials::Include);
                let answer = window().fetch_with_str_and_init(&refresh, &options);
                // A failure changes nothing here: the next form says that the session has ended.
                let ignore = Closure::once(|_: JsValue| ());
                let _ = answer.catch(&ignore);
                ignore.forget();
            }
        };
        renew(300.0);
        let on_wake = renew.clone();
        window_event_listener(ev::visibilitychange, move |_| {
            if !document().hidden() {
                on_wake(60.0);
            }
        });
        let _ = set_interval_with_handle(move || renew(300.0), Duration::from_secs(15));
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Pref {
    Lang,
    Theme,
}

impl Pref {
    fn name(self) -> &'static str {
        match self {
            Self::Lang => "lang",
            Self::Theme => "theme",
        }
    }

    /// What the head script has applied.
    fn current(self) -> String {
        let html = root();
        match self {
            Self::Lang => html.lang(),
            Self::Theme => html
                .get_attribute("data-theme")
                .unwrap_or_else(|| "system".into()),
        }
    }

    fn choose(self, value: &str) {
        share_pref(self.name(), value);
        if let Ok(Some(storage)) = window().local_storage() {
            let _ = storage.set_item(self.name(), value);
        }
        let html = root();
        match self {
            Self::Lang => {
                html.set_lang(value);
                if let Some(title) = html.get_attribute(&format!("data-title-{value}")) {
                    document().set_title(&title);
                }
            }
            Self::Theme => {
                let value = value.to_owned();
                cross_fade(move || {
                    let _ = match value.as_str() {
                        "system" => html.remove_attribute("data-theme"),
                        value => html.set_attribute("data-theme", value),
                    };
                });
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Choice {
    pub value: String,
    pub label: Localized,
    /// `None` for a language, which has its flag.
    pub icon: Option<Icon>,
}

impl Choice {
    fn picture(&self, size: u32, scope: &str) -> AnyView {
        match self.icon {
            Some(shape) => icon(shape, size, "").into_any(),
            None => flag(&self.value, scope).into_any(),
        }
    }
}

/// Menu button with `menuitemradio` items (WAI-ARIA menu button): Enter, Space and ↓ open, arrows move, Enter selects,
/// Esc closes. The same as in the other apps (decisions 143 and 156).
#[island]
pub fn PrefMenu(
    pref: Pref,
    label: Localized,
    hint: Localized,
    choices: Vec<Choice>,
) -> impl IntoView {
    let open = RwSignal::new(false);
    let current = RwSignal::new(String::new());
    let root = NodeRef::<Div>::new();
    let button = NodeRef::<Button>::new();

    Effect::new(move |_| {
        let outside = move |ev: &Event| {
            let target = ev.target().and_then(|t| t.dyn_into::<web_sys::Node>().ok());
            let inside = root
                .get_untracked()
                .is_some_and(|root| root.contains(target.as_ref()));
            if open.get_untracked() && !inside {
                open.set(false);
            }
        };
        window_event_listener(ev::pointerdown, move |ev| outside(&ev));
        window_event_listener(ev::focusin, move |ev| outside(&ev));
    });

    let focus = move |selector: &str| {
        if let Some(item) = root.get_untracked().and_then(|root| query(&root, selector)) {
            let _ = item.focus();
        }
    };
    let show = move || {
        // Not only once: the head script can have changed it since, when the browser came back to this page.
        current.set(pref.current());
        open.set(true);
        // The menu is in the layout only after the next update.
        request_animation_frame(move || focus("[aria-checked=true]"));
    };
    let close = move || {
        open.set(false);
        if let Some(button) = button.get_untracked() {
            let _ = button.focus();
        }
    };
    let choose = move |value: &str| {
        pref.choose(value);
        current.set(value.to_owned());
        close();
    };
    let on_key = move |ev: KeyboardEvent| {
        let is_open = open.get_untracked();
        let item = ev
            .target()
            .and_then(|t| t.dyn_into::<HtmlElement>().ok())
            .filter(|t| t.has_attribute("data-value"));
        match (ev.key().as_str(), item) {
            ("Escape", _) if is_open => close(),
            ("ArrowDown", None) if !is_open => show(),
            ("Enter" | " ", Some(item)) => {
                choose(&item.get_attribute("data-value").unwrap_or_default())
            }
            ("ArrowDown", Some(item)) => match item.next_element_sibling() {
                Some(next) => focus_element(next),
                None => focus("[data-value]:first-child"),
            },
            ("ArrowUp", Some(item)) => match item.previous_element_sibling() {
                Some(previous) => focus_element(previous),
                None => focus("[data-value]:last-child"),
            },
            ("Home", Some(_)) => focus("[data-value]:first-child"),
            ("End", Some(_)) => focus("[data-value]:last-child"),
            ("Tab", _) => return open.set(false),
            _ => return,
        }
        ev.prevent_default();
    };

    let name = pref.name();
    // The style sheet shows the one that is in use, so the button is right before this runs.
    let in_use = |choices: &[Choice]| {
        let shown = |choice: &Choice| {
            view! {
                <span class="current" data-for=choice.value.clone()>
                    {choice.picture(18, "button")} <span class="tool-label">{both(choice.label.clone())}</span>
                </span>
            }
        };
        choices.iter().map(shown).collect_view()
    };
    let items = choices.iter().map(|choice| {
        let (value, chosen) = (choice.value.clone(), choice.value.clone());
        view! {
            <div
                role="menuitemradio"
                class="menu-item"
                tabindex="-1"
                data-value=choice.value.clone()
                aria-checked=move || (current.get() == value).to_string()
                on:click=move |_| choose(&chosen)
            >
                {choice.picture(16, "item")}
                <span>{both(choice.label.clone())}</span>
                {icon(Icon::Check, 16, "menu-check")}
            </div>
        }
    });
    view! {
        <div class="menu-root" data-menu=name node_ref=root on:keydown=on_key>
            <button
                type="button"
                class=format!("header-control {name}-button")
                aria-haspopup="menu"
                aria-expanded=move || open.get().to_string()
                aria-controls=format!("menu-{name}")
                node_ref=button
                on:click=move |_| if open.get_untracked() { open.set(false) } else { show() }
            >
                <span class="control-label" id=format!("label-{name}")>{both(label.clone())} ": "</span>
                {in_use(&choices)}
                {icon(Icon::Chevron, 16, "menu-chevron")}
                <span class="tip" aria-hidden="true">
                    {both(label)} ": "
                    {choices
                        .iter()
                        .map(|choice| view! { <span data-for=choice.value.clone()>{both(choice.label.clone())}</span> })
                        .collect_view()}
                </span>
            </button>
            <div class="menu" data-open=move || open.get().to_string()>
                <div role="menu" id=format!("menu-{name}") aria-labelledby=format!("label-{name}")>
                    {items.collect_view()}
                </div>
                <p class="menu-hint">{both(hint)}</p>
            </div>
        </div>
    }
}

fn root() -> HtmlElement {
    let root = document().document_element();
    root.expect("a page has a root").unchecked_into()
}

fn target(ev: &Event) -> Option<Element> {
    ev.target().and_then(|target| target.dyn_into().ok())
}

fn now() -> f64 {
    js_sys::Date::now()
}

/// Tells the rest of the page that a script changed a field.
fn changed(field: &Element) {
    for name in ["input", "change"] {
        let init = EventInit::new();
        init.set_bubbles(true);
        if let Ok(event) = Event::new_with_event_init_dict(name, &init) {
            let _ = field.dispatch_event(&event);
        }
    }
}

fn query(root: &Element, selector: &str) -> Option<HtmlElement> {
    root.query_selector(selector).ok()??.dyn_into().ok()
}

fn focus_element(element: Element) {
    let _ = element.unchecked_into::<HtmlElement>().focus();
}

/// The text of an input or a textarea.
fn text_of(field: &HtmlElement) -> String {
    let text = js_sys::Reflect::get(field, &"value".into());
    text.ok()
        .and_then(|text| text.as_string())
        .unwrap_or_default()
}

/// Decision 144: a theme change fades over 200 ms (app.css), and is immediate with reduced motion.
fn cross_fade(change: impl FnOnce() + 'static) {
    let still = window().match_media("(prefers-reduced-motion: reduce)");
    let still = matches!(still, Ok(Some(query)) if query.matches());
    // Not every browser has it.
    let start = js_sys::Reflect::get(&document(), &JsValue::from("startViewTransition"));
    match start.map(JsCast::dyn_into::<js_sys::Function>) {
        Ok(Ok(start)) if !still => {
            let _ = start.call1(&document(), &Closure::once_into_js(change));
        }
        _ => change(),
    }
}
