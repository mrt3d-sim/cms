//! The listbox in the place of a native select ("Shared controls" in `platform/docs/DESIGN.md`).

use leptos::{
    ev, html,
    prelude::*,
    wasm_bindgen::JsCast,
    web_sys::{HtmlElement, KeyboardEvent},
};

use super::{both, changed, now, root};
use crate::{
    content::Localized,
    icons::{Icon, icon},
};

/// Letters typed within this time belong together.
const TYPING: f64 = 600.0;

/// The `<select>` carries the value. It is also what the page shows without scripts, or until they run; then the button
/// takes its place and its id, so the label and the links to a problem keep working.
#[island]
pub fn Select(
    id: String,
    name: String,
    value: String,
    options: Vec<(String, Localized)>,
    wrong: bool,
    described_by: Option<String>,
) -> impl IntoView {
    let ready = RwSignal::new(false);
    let open = RwSignal::new(false);
    let start = options.iter().position(|(option, _)| *option == value);
    let chosen = RwSignal::new(start.unwrap_or_default());
    let active = RwSignal::new(chosen.get_untracked());
    let field = NodeRef::<html::Select>::new();
    let list = NodeRef::<html::Div>::new();
    let typed = StoredValue::new((String::new(), 0.0));
    let names = StoredValue::new(
        options
            .iter()
            .map(|(_, name)| name.clone())
            .collect::<Vec<_>>(),
    );
    let last = options.len().saturating_sub(1);

    // A browser can have filled the form again after a reload.
    Effect::new(move |_| {
        if let Some(field) = field.get_untracked() {
            chosen.set(field.selected_index().max(0) as usize);
        }
        ready.set(true);
    });
    Effect::new(move |_| {
        let at = active.get();
        let list = open.get().then(|| list.get()).flatten();
        // The list is in the layout only after this update.
        request_animation_frame(move || {
            let Some(list) = list else { return };
            let Some(option) = list.query_selector("[data-active]").ok().flatten() else {
                return;
            };
            let option: HtmlElement = option.unchecked_into();
            let (top, height) = (option.offset_top(), option.offset_height());
            if at == 0 || top < list.scroll_top() {
                list.set_scroll_top(top - 6);
            } else if top + height > list.scroll_top() + list.client_height() {
                list.set_scroll_top(top + height + 6 - list.client_height());
            }
        });
    });

    let show = move || {
        active.set(chosen.get_untracked());
        open.set(true);
    };
    let choose = move |at: usize| {
        open.set(false);
        if at == chosen.get_untracked() {
            return;
        }
        chosen.set(at);
        if let Some(field) = field.get_untracked() {
            field.set_selected_index(at as i32);
            changed(&field);
        }
    };
    let search = move |letter: &str| {
        let (before, at) = typed.get_value();
        let time = now();
        let word = if time - at < TYPING {
            before
        } else {
            String::new()
        };
        let word = word + &letter.to_lowercase();
        // The same letter again goes to the next one that starts with it.
        let one = word.chars().next().unwrap_or_default();
        let repeated = word.chars().all(|c| c == one);
        let (looked_for, from) = match repeated {
            true => (one.to_string(), active.get_untracked() + 1),
            false => (word.clone(), active.get_untracked()),
        };
        typed.set_value((word, time));
        let english = root().lang() == "en";
        let found = names.with_value(|names| {
            let starts = |at: &usize| {
                let name = &names[*at];
                let name = if english { &name.en } else { &name.id };
                name.to_lowercase().starts_with(&looked_for)
            };
            (0..names.len())
                .map(|i| (from + i) % names.len())
                .find(starts)
        });
        if let Some(found) = found {
            active.set(found);
        }
    };
    let on_key = move |ev: KeyboardEvent| {
        if ev.ctrl_key() || ev.meta_key() || ev.alt_key() {
            return;
        }
        let (key, at) = (ev.key(), active.get_untracked());
        let is_typing = now() - typed.get_value().1 < TYPING;
        if !open.get_untracked() {
            match key.as_str() {
                "ArrowDown" | "ArrowUp" | "Enter" | " " => show(),
                "Home" | "End" => {
                    show();
                    active.set(if key == "Home" { 0 } else { last });
                }
                key if key.chars().count() == 1 => {
                    show();
                    search(key);
                }
                _ => return,
            }
            return ev.prevent_default();
        }
        match key.as_str() {
            "ArrowDown" => active.set((at + 1).min(last)),
            "ArrowUp" => active.set(at.saturating_sub(1)),
            "Home" => active.set(0),
            "End" => active.set(last),
            " " if is_typing => search(" "),
            "Enter" | " " => choose(at),
            "Tab" => return choose(at),
            "Escape" => open.set(false),
            key if key.chars().count() == 1 => search(key),
            _ => return,
        }
        ev.prevent_default();
    };

    // Not at the start: the ids that begin with the place of a row are written again when the row moves.
    let list_id = format!("list-{name}");
    let option_id = {
        let list_id = list_id.clone();
        move |at: usize| format!("{list_id}-{at}")
    };
    let of_active = option_id.clone();
    let native = options.iter().enumerate().map(|(at, (value, name))| {
        let text = match name.id == name.en {
            true => name.id.clone(),
            false => format!("{} / {}", name.id, name.en),
        };
        view! { <option value=value.clone() selected=at == chosen.get_untracked()>{text}</option> }
    });
    let native = native.collect_view();
    let values = options.iter().enumerate().map(|(at, (_, name))| {
        view! { <span hidden=move || chosen.get() != at>{both(name.clone())}</span> }
    });
    let values = values.collect_view();
    let rows = options.iter().enumerate().map(|(at, (_, name))| {
        view! {
            <div
                role="option"
                class="select-option"
                id=option_id(at)
                aria-selected=move || (chosen.get() == at).to_string()
                data-active=move || (active.get() == at).then_some("")
                on:pointermove=move |_| active.set(at)
                on:click=move |_| choose(at)
            >
                <span>{both(name.clone())}</span>
                {icon(Icon::Check, 16, "menu-check")}
            </div>
        }
    });
    let rows = rows.collect_view();
    let (of_field, of_button) = (id.clone(), id);
    let describes = described_by.clone();
    let invalid = wrong.then_some("true");
    view! {
        <div class="select">
            <select
                class="input"
                node_ref=field
                id=move || (!ready.get()).then(|| of_field.clone())
                name=name
                hidden=move || ready.get()
                aria-invalid=invalid
                aria-describedby=described_by
            >
                {native}
            </select>
            <button
                type="button"
                class="input select-button"
                role="combobox"
                id=move || ready.get().then(|| of_button.clone())
                hidden=move || !ready.get()
                aria-haspopup="listbox"
                aria-expanded=move || open.get().to_string()
                aria-controls=list_id.clone()
                aria-activedescendant=move || open.get().then(|| of_active(active.get()))
                aria-invalid=invalid
                aria-describedby=describes
                on:click=move |_| if open.get_untracked() { open.set(false) } else { show() }
                on:keydown=on_key
                on:blur=move |_| open.set(false)
            >
                <span class="select-value">{values}</span>
                {icon(Icon::Chevron, 16, "menu-chevron")}
            </button>
            // Pressing in the list must not take the focus from the button.
            <div
                role="listbox"
                class="select-list"
                id=list_id
                tabindex="-1"
                hidden=move || !open.get()
                node_ref=list
                on:mousedown=move |ev: ev::MouseEvent| ev.prevent_default()
            >
                {rows}
            </div>
        </div>
    }
}
