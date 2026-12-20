//! The calendar beside a date field ("Shared controls" in `platform/docs/DESIGN.md`).

use leptos::{
    ev::FocusEvent,
    html,
    prelude::*,
    wasm_bindgen::JsValue,
    web_sys::{
        KeyboardEvent,
        js_sys::{self, Object, Reflect},
    },
};
use time::{Date, Duration, Month, util::days_in_month};

use super::{both, changed, query};
use crate::{
    content::Localized,
    icons::{Icon, icon},
};

/// One input carries the value: the browser's own date field until this runs, then a text field with a button.
/// `until_today`: a later day cannot be chosen.
#[island]
pub fn DateField(
    id: String,
    name: String,
    value: String,
    today: String,
    until_today: bool,
    wrong: bool,
    described_by: Option<String>,
    choose: Localized,
    previous: Localized,
    next: Localized,
) -> impl IntoView {
    let latest = until_today.then(|| today.clone());
    let today = day_of(&today).unwrap_or(Date::MIN);
    let is_late = move |day: Date| until_today && day > today;

    let ready = RwSignal::new(false);
    let open = RwSignal::new(false);
    let chosen = RwSignal::new(None::<Date>);
    // The day that has the focus in the grid, and so the month that is shown.
    let active = RwSignal::new(today);
    let wrapper = NodeRef::<html::Div>::new();
    let field = NodeRef::<html::Input>::new();
    let button = NodeRef::<html::Button>::new();

    let typed = value.clone();
    Effect::new(move |_| {
        let Some(field) = field.get_untracked() else {
            return;
        };
        field.set_type("text");
        // A date field drops a text that is no date; somebody who typed one wants to correct it.
        if field.value().is_empty() && day_of(&typed).is_none() {
            field.set_value(&typed);
        }
        chosen.set(day_of(&field.value()));
        ready.set(true);
    });

    // The day is in the layout only after the next update.
    let focus_day = move || {
        request_animation_frame(move || {
            let day = wrapper
                .get_untracked()
                .and_then(|at| query(&at, "td[tabindex='0']"));
            if let Some(day) = day {
                let _ = day.focus();
            }
        });
    };
    let close = move || {
        open.set(false);
        if let Some(button) = button.get_untracked() {
            let _ = button.focus();
        }
    };
    let toggle = move |_| {
        if open.get_untracked() {
            return close();
        }
        active.set(chosen.get_untracked().unwrap_or(today));
        open.set(true);
        focus_day();
    };
    let pick = move |day: Date| {
        if is_late(day) {
            return;
        }
        chosen.set(Some(day));
        if let Some(field) = field.get_untracked() {
            field.set_value(&day.to_string());
            changed(&field);
        }
        close();
    };
    let on_day_key = move |ev: KeyboardEvent| {
        if ev.ctrl_key() || ev.meta_key() || ev.alt_key() {
            return;
        }
        let at = active.get_untracked();
        if matches!(ev.key().as_str(), "Enter" | " ") {
            pick(at);
        } else if let Some(to) = moved(at, &ev.key(), ev.shift_key()) {
            active.set(to);
            focus_day();
        } else {
            return;
        }
        ev.prevent_default();
    };
    let on_escape = move |ev: KeyboardEvent| {
        if open.get_untracked() && ev.key() == "Escape" {
            ev.prevent_default();
            close();
        }
    };
    // A day that is drawn again loses the focus for a moment, so this looks where it is afterwards.
    let on_leave = move |_: FocusEvent| {
        request_animation_frame(move || {
            let inside = wrapper.get_untracked().is_some_and(|wrapper| {
                let focused = document().active_element();
                focused.is_some_and(|focused| wrapper.contains(Some(&focused)))
            });
            if !inside {
                open.set(false);
            }
        });
    };

    // Not the id at the start, as in `Select`.
    let dialog_id = format!("date-{name}");
    let title_id = format!("{dialog_id}-title");
    let of_button = dialog_id.clone();
    let (of_title, of_grid) = (title_id.clone(), title_id.clone());
    let to_month = move |month: i32| active.set(in_months(active.get_untracked(), month));
    let day = move |day: Option<Date>| {
        let Some(day) = day else {
            return view! { <td></td> }.into_any();
        };
        view! {
            <td
                tabindex=if active.get() == day { "0" } else { "-1" }
                aria-selected=(chosen.get() == Some(day)).to_string()
                aria-current=(day == today).then_some("date")
                aria-disabled=is_late(day).then_some("true")
                on:click=move |_| pick(day)
            >
                {day.day()}
            </td>
        }
        .into_any()
    };
    let weeks = move || {
        let rows = weeks_of(active.get()).into_iter();
        rows.map(|week| view! { <tr>{week.map(day).collect_view()}</tr> })
            .collect_view()
    };
    let weekdays = move || {
        let monday = monday_of(today);
        let name = |i| {
            let day = monday + Duration::days(i);
            let (short, long) = (
                in_words(day, &[("weekday", "short")]),
                in_words(day, &[("weekday", "long")]),
            );
            view! {
                <th scope="col">
                    <span aria-hidden="true">{both(short)}</span>
                    <span class="sr-only">{both(long)}</span>
                </th>
            }
        };
        (0..7).map(name).collect_view()
    };
    let month_button = move |shape: Icon, name: &Localized, by: i32| {
        view! {
            <button type="button" class="icon-btn" on:click=move |_| to_month(by)>
                {icon(shape, 18, "")}
                <span class="tip">{both(name.clone())}</span>
            </button>
        }
    };
    let dialog = move || {
        view! {
            <div class="date-head">
                {month_button(Icon::Previous, &previous, -1)}
                <h3 id=of_title.clone() aria-live="polite">
                    {move || both(in_words(active.get(), &[("month", "long"), ("year", "numeric")]))}
                </h3>
                {month_button(Icon::Next, &next, 1)}
            </div>
            <table role="grid" aria-labelledby=of_grid.clone() on:keydown=on_day_key>
                <thead>
                    <tr>{weekdays()}</tr>
                </thead>
                <tbody>{weeks}</tbody>
            </table>
        }
    };
    let in_button = move || {
        let day = chosen.get()?;
        let name = in_words(
            day,
            &[("day", "numeric"), ("month", "long"), ("year", "numeric")],
        );
        Some(view! { ", " {both(name)} })
    };
    view! {
        <div class="date" node_ref=wrapper on:keydown=on_escape on:focusout=on_leave>
            <input
                class="input"
                type="date"
                max=latest
                pattern=r"\d{4}-\d{2}-\d{2}"
                title="YYYY-MM-DD"
                id=id
                name=name
                value=value
                autocomplete="off"
                node_ref=field
                aria-invalid=wrong.then_some("true")
                aria-describedby=described_by
                on:input=move |ev| chosen.set(day_of(&event_target_value(&ev)))
            />
            <button
                type="button"
                class="icon-btn"
                hidden=move || !ready.get()
                aria-haspopup="dialog"
                aria-expanded=move || open.get().to_string()
                aria-controls=move || open.get().then(|| of_button.clone())
                node_ref=button
                on:click=toggle
            >
                {icon(Icon::Calendar, 16, "")}
                <span class="tip">{both(choose)} {in_button}</span>
            </button>
            <div
                role="dialog"
                class="date-dialog"
                id=dialog_id
                aria-labelledby=title_id
                tabindex="-1"
                hidden=move || !open.get()
            >
                {move || open.get().then(&dialog)}
            </div>
        </div>
    }
}

/// A date as `2026-12-20`. Not `validate::date`, whose parser is large for the browser.
fn day_of(text: &str) -> Option<Date> {
    let mut parts = text.splitn(3, '-').map(str::parse::<u16>);
    let (year, month, day) = (
        parts.next()?.ok()?,
        parts.next()?.ok()?,
        parts.next()?.ok()?,
    );
    let month = Month::try_from(u8::try_from(month).ok()?).ok()?;
    let date = Date::from_calendar_date(year.into(), month, u8::try_from(day).ok()?).ok()?;
    (date.to_string() == text).then_some(date)
}

fn monday_of(day: Date) -> Date {
    let since = day.weekday().number_days_from_monday();
    day.saturating_sub(Duration::days(since.into()))
}

/// The same day so many months later, or the last one of a shorter month.
fn in_months(day: Date, months: i32) -> Date {
    let month = day.year() * 12 + i32::from(u8::from(day.month())) - 1 + months;
    let (year, month) = (month.div_euclid(12), month.rem_euclid(12) as u8 + 1);
    let month = Month::try_from(month).expect("1 to 12");
    let last = days_in_month(month, year);
    Date::from_calendar_date(year, month, day.day().min(last)).unwrap_or(day)
}

/// Where a key goes in the grid.
fn moved(day: Date, key: &str, shift: bool) -> Option<Date> {
    let monday = monday_of(day);
    let months = if shift { 12 } else { 1 };
    Some(match key {
        "ArrowLeft" => day.saturating_sub(Duration::days(1)),
        "ArrowRight" => day.saturating_add(Duration::days(1)),
        "ArrowUp" => day.saturating_sub(Duration::days(7)),
        "ArrowDown" => day.saturating_add(Duration::days(7)),
        "Home" => monday,
        "End" => monday.saturating_add(Duration::days(6)),
        "PageUp" => in_months(day, -months),
        "PageDown" => in_months(day, months),
        _ => return None,
    })
}

/// The weeks of the month of a day, each from Monday; `None` for a day of another month.
fn weeks_of(day: Date) -> Vec<[Option<Date>; 7]> {
    let first = day.replace_day(1).unwrap_or(day);
    let start = monday_of(first);
    let at = |i: i64| {
        start
            .checked_add(Duration::days(i))
            .filter(|at| at.month() == day.month())
    };
    (0..6)
        .map(|week| std::array::from_fn(|i| at(week * 7 + i as i64)))
        .filter(|week| week.iter().any(Option::is_some))
        .collect()
}

/// Parts of a date as the browser writes them in both languages.
fn in_words(day: Date, parts: &[(&str, &str)]) -> Localized {
    const EPOCH: i32 = 2_440_588;
    let at = f64::from(day.to_julian_day() - EPOCH) * 86_400_000.0;
    let at = js_sys::Date::new(&JsValue::from_f64(at));
    let options = Object::new();
    for (name, value) in parts.iter().chain(&[("timeZone", "UTC")]) {
        let _ = Reflect::set(&options, &(*name).into(), &(*value).into());
    }
    let text = |locale| String::from(at.to_locale_date_string(locale, &options));
    Localized {
        id: text("id"),
        en: text("en-GB"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> Date {
        day_of(text).unwrap()
    }

    #[test]
    fn a_date_is_written_in_one_way() {
        assert_eq!(day("2026-12-20").to_string(), "2026-12-20");
        for wrong in [
            "",
            "2026-12",
            "2026-2-3",
            "2026-02-30",
            "2026-13-01",
            "20-12-2026",
            "2026-12-20x",
            "+026-12-20",
        ] {
            assert_eq!(day_of(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn every_key_of_the_grid() {
        for (from, key, shift, to) in [
            ("2026-12-01", "ArrowLeft", false, "2026-11-30"),
            ("2026-12-31", "ArrowRight", false, "2027-01-01"),
            ("2026-12-20", "ArrowUp", false, "2026-12-13"),
            ("2026-12-20", "ArrowDown", false, "2026-12-27"),
            ("2026-12-20", "Home", false, "2026-12-14"),
            ("2026-12-14", "Home", false, "2026-12-14"),
            ("2026-12-14", "End", false, "2026-12-20"),
            ("2027-01-31", "PageUp", false, "2026-12-31"),
            ("2027-01-31", "PageDown", false, "2027-02-28"),
            ("2028-02-29", "PageUp", true, "2027-02-28"),
            ("2026-12-20", "PageDown", true, "2027-12-20"),
        ] {
            assert_eq!(moved(day(from), key, shift), Some(day(to)), "{from} {key}");
        }
        assert_eq!(moved(day("2026-12-20"), "a", false), None);
    }

    #[test]
    fn a_month_has_whole_weeks_from_monday() {
        // December 2026 starts on a Tuesday, February 2027 on a Monday with 28 days.
        let weeks = weeks_of(day("2026-12-20"));
        assert_eq!(weeks.len(), 5);
        assert_eq!(weeks[0][..2], [None, Some(day("2026-12-01"))]);
        assert_eq!(weeks[4][3..5], [Some(day("2026-12-31")), None]);
        let weeks = weeks_of(day("2027-02-10"));
        assert_eq!((weeks.len(), weeks[3][6]), (4, Some(day("2027-02-28"))));
        assert_eq!(weeks_of(day("9999-12-31")).len(), 5);
        let days = weeks_of(day("2026-08-01")).into_iter().flatten().flatten();
        assert_eq!(days.count(), 31);
    }
}
