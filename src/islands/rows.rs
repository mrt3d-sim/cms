//! Lists with an order: their rows move by their buttons and by dragging, without a round trip. The names of the fields
//! carry the order, so moving a row writes them again and the form saves what is seen. Without this, the same buttons
//! send the form and the server answers with the changed list (`src/admin/form.rs`).

use leptos::{
    ev,
    prelude::*,
    wasm_bindgen::JsCast,
    web_sys::{Element, HtmlElement, PointerEvent},
};

use super::{changed, root, target};

/// How near to the edge of the window a drag scrolls it.
const EDGE: f64 = 96.0;

fn rows_of(list: &Element) -> Vec<HtmlElement> {
    let children = list.children();
    let children = (0..children.length()).filter_map(|i| children.item(i));
    children.filter_map(|row| row.dyn_into().ok()).collect()
}

/// The row's own button, not one of a list inside.
fn button_of(row: &Element, action: &str) -> Option<HtmlElement> {
    let value = format!("{action} {}", row.id());
    let found = row.query_selector(&format!("button[value=\"{value}\"]"));
    found.ok()??.dyn_into().ok()
}

/// `links[2].label.id` with `links[2]` in the place `links[0]`. Other words stay.
fn renamed(words: &str, from: &str, to: &str) -> Option<String> {
    let mut hit = false;
    let words = words.split(' ').map(|word| match word.strip_prefix(from) {
        Some(rest) if rest.is_empty() || rest.starts_with(['.', '-']) => {
            hit = true;
            format!("{to}{rest}")
        }
        _ => word.to_owned(),
    });
    let words: Vec<_> = words.collect();
    hit.then(|| words.join(" "))
}

fn rename(element: &Element, from: &str, to: &str) {
    let is_button = element.tag_name() == "BUTTON";
    for name in ["id", "name", "for", "aria-describedby", "value"] {
        // The value of a field is the text of a person.
        if name == "value" && !is_button {
            continue;
        }
        let words = element.get_attribute(name);
        if let Some(words) = words.and_then(|words| renamed(&words, from, to)) {
            let _ = element.set_attribute(name, &words);
        }
    }
}

/// Writes the places of all rows into their names again.
fn renumber(list: &Element) {
    let path = list.id();
    let rows = rows_of(list);
    let last = rows.len().saturating_sub(1);
    let places: Vec<_> = rows
        .iter()
        .enumerate()
        .map(|(i, row)| (row.id(), format!("{path}[{i}]")))
        .collect();
    for (i, (row, (from, to))) in rows.iter().zip(&places).enumerate() {
        if from != to {
            let Ok(all) = row.query_selector_all("[id], [name], [for]") else {
                continue;
            };
            for at in 0..all.length() {
                if let Some(element) = all.item(at).and_then(|e| e.dyn_into().ok()) {
                    rename(&element, from, to);
                }
            }
            rename(row, from, to);
        }
        for (action, at_end) in [("up", i == 0), ("down", i == last)] {
            if let Some(button) = button_of(row, action) {
                let _ = match at_end {
                    true => button.set_attribute("aria-disabled", "true"),
                    false => button.remove_attribute("aria-disabled"),
                };
            }
        }
    }
    let links = document().query_selector_all("#editor a[href^='#']").ok();
    for at in 0..links.as_ref().map_or(0, |links| links.length()) {
        let link = links.as_ref().and_then(|links| links.item(at));
        let Some(link) = link.and_then(|link| link.dyn_into::<Element>().ok()) else {
            continue;
        };
        let href = link.get_attribute("href").unwrap_or_default();
        let mut places = places.iter();
        let moved = places.find_map(|(from, to)| renamed(&href[1..], from, to));
        if let Some(moved) = moved {
            let _ = link.set_attribute("href", &format!("#{moved}"));
        }
    }
}

/// Puts the row at `to` and says so.
fn move_to(row: &HtmlElement, to: usize, say: impl Fn(&str, usize, usize)) {
    let Some(list) = row.parent_element() else {
        return;
    };
    let rows = rows_of(&list);
    let from = rows.iter().position(|other| other == row);
    let Some(from) = from.filter(|from| *from != to && to < rows.len()) else {
        return;
    };
    let before = if to > from {
        rows[to].next_sibling()
    } else {
        Some(rows[to].clone().unchecked_into())
    };
    let _ = list.insert_before(row, before.as_ref());
    renumber(&list);
    changed(&list);
    let english = root().lang() == "en";
    let name = if english {
        "data-name-en"
    } else {
        "data-name-id"
    };
    say(
        &row.get_attribute(name).unwrap_or_default(),
        to + 1,
        rows.len(),
    );
}

/// A press on a button of a row. Whether it was one that is done here.
pub fn press(button: &Element, say: impl Fn(&str, usize, usize)) -> bool {
    let value = button.get_attribute("value").unwrap_or_default();
    let Some((action @ ("up" | "down"), _)) = value.split_once(' ') else {
        return false;
    };
    let row = button.closest(".row").ok().flatten();
    let Some(row) = row.and_then(|row| row.dyn_into::<HtmlElement>().ok()) else {
        return false;
    };
    let rows = row.parent_element().map(|list| rows_of(&list));
    let place = rows.and_then(|rows| rows.iter().position(|other| *other == row));
    let place = place.unwrap_or_default();
    let to = if action == "up" {
        place.checked_sub(1)
    } else {
        Some(place + 1)
    };
    if let Some(to) = to {
        move_to(&row, to, say);
    }
    // Moving takes the focus away.
    let _ = button.unchecked_ref::<HtmlElement>().focus();
    true
}

struct Drag {
    row: HtmlElement,
    handle: HtmlElement,
    /// Where the row would land.
    to: usize,
}

impl Drag {
    fn rows(&self) -> Vec<HtmlElement> {
        let list = self.row.parent_element();
        list.map(|list| rows_of(&list)).unwrap_or_default()
    }

    fn unmark(&self) {
        for row in self.rows() {
            let _ = row.remove_attribute("data-drop");
        }
    }

    /// Finds the place under the pointer and draws the line there.
    fn over(&mut self, y: f64) {
        let rows = self.rows();
        let Some(from) = rows.iter().position(|row| *row == self.row) else {
            return;
        };
        let middle = |row: &HtmlElement| {
            let rect = row.get_bounding_client_rect();
            rect.top() + rect.height() / 2.0
        };
        let others = rows.iter().filter(|row| **row != self.row);
        self.to = others.filter(|row| middle(row) < y).count();
        self.unmark();
        if self.to != from {
            let edge = if self.to < from { "before" } else { "after" };
            let _ = rows[self.to].set_attribute("data-drop", edge);
        }
    }

    fn end(self) -> (HtmlElement, usize) {
        self.unmark();
        let _ = self.row.remove_attribute("data-dragging");
        (self.row, self.to)
    }
}

/// Dragging a row by its handle, with a mouse, a pen or a finger.
pub fn drags(say: impl Fn(&str, usize, usize) + Copy + 'static) {
    let drag = StoredValue::<Option<Drag>, LocalStorage>::new_local(None);
    let stop = move || drag.try_update_value(Option::take).flatten().map(Drag::end);
    window_event_listener(ev::pointerdown, move |ev: PointerEvent| {
        let handle = target(&ev).and_then(|at| at.closest(".handle").ok().flatten());
        let handle = handle.and_then(|handle| handle.dyn_into::<HtmlElement>().ok());
        let Some(handle) = handle.filter(|_| ev.button() == 0) else {
            return;
        };
        let row = handle.closest(".row").ok().flatten();
        let Some(row) = row.and_then(|row| row.dyn_into::<HtmlElement>().ok()) else {
            return;
        };
        ev.prevent_default();
        let _ = handle.set_pointer_capture(ev.pointer_id());
        let _ = row.set_attribute("data-dragging", "");
        let mut started = Drag { row, handle, to: 0 };
        started.over(ev.client_y().into());
        drag.set_value(Some(started));
    });
    window_event_listener(ev::pointermove, move |ev: PointerEvent| {
        drag.update_value(|drag| {
            let Some(drag) = drag else { return };
            let y = f64::from(ev.client_y());
            let height = f64::from(root().client_height());
            let step = match y {
                y if y < EDGE => -12.0,
                y if y > height - EDGE => 12.0,
                _ => 0.0,
            };
            window().scroll_by_with_x_and_y(0.0, step);
            drag.over(y);
        });
    });
    window_event_listener(ev::pointerup, move |ev: PointerEvent| {
        drag.update_value(|drag| {
            if let Some(drag) = drag {
                let _ = drag.handle.release_pointer_capture(ev.pointer_id());
            }
        });
        if let Some((row, to)) = stop() {
            move_to(&row, to, say);
        }
    });
    window_event_listener(ev::pointercancel, move |_| drop(stop()));
    window_event_listener(ev::keydown, move |ev| {
        if ev.key() == "Escape" && stop().is_some() {
            ev.prevent_default();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::renamed;

    #[test]
    fn only_the_names_of_the_row_change() {
        let moved = |words| renamed(words, "links[1]", "links[0]");
        for (words, expected) in [
            ("links[1]", "links[0]"),
            ("links[1].label.id", "links[0].label.id"),
            (
                "links[1].label.id-hint links[1].label.id-advice",
                "links[0].label.id-hint links[0].label.id-advice",
            ),
            ("up links[1]", "up links[0]"),
        ] {
            assert_eq!(moved(words).as_deref(), Some(expected));
        }
        for words in [
            "links[10].key",
            "groups[0].links[1].key",
            "links",
            "",
            "links[1]x",
        ] {
            assert_eq!(moved(words), None, "{words}");
        }
        let inner = renamed("remove groups[2].links[1]", "groups[2]", "groups[0]");
        assert_eq!(inner.unwrap(), "remove groups[0].links[1]");
    }
}
