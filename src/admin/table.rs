//! The one table of the admin. Sort, page, size and filters of a list are its query string, so a reload, the back
//! button and a shared link keep them, and nothing needs a script. The rows can come from anywhere that answers with
//! one page and the total: PostgreSQL, a list in memory, or a service.

use std::collections::HashMap;

use form_urlencoded::Serializer;
use leptos::prelude::*;
use time::OffsetDateTime;

use super::ui::{Item, Kind, button, date_control, empty, hidden, link_button, more_menu};
use crate::{
    content::Localized,
    i18n::{author, moment, number, t, tr},
    icons::{Icon, icon},
    islands::{Select, both},
    store::Slice,
};

/// Rows on a page; the first one is the default. The most that `auth` gives is 100 too.
const SIZES: [i32; 3] = [25, 50, 100];

/// What the rows of a list can be ordered by. An address only picks one of these.
pub trait Sort: Copy + PartialEq + 'static {
    /// Each with its name in an address.
    const ALL: &'static [(&'static str, Self)];
    /// The order without a choice, and whether it is descending.
    const DEFAULT: (Self, bool);
}

/// What the address of a list asks for.
pub struct ListState<S> {
    path: String,
    page: i32,
    size: i32,
    order: (S, bool),
    /// Only those with a value.
    filters: Vec<(&'static str, String)>,
}

impl<S: Sort> ListState<S> {
    /// `filters` are the names this list knows. Whatever an address has besides, or wrong, counts as not there.
    pub fn read(
        path: impl Into<String>,
        query: &HashMap<String, String>,
        filters: &[&'static str],
    ) -> Self {
        let get = |name: &str| query.get(name).map_or("", |value| value.trim());
        let number = |name| get(name).parse().ok();
        let sort = S::ALL.iter().find(|(name, _)| *name == get("sort"));
        let filter = |name: &&'static str| {
            // PostgreSQL refuses a text with a NUL.
            let value = get(name).replace(char::is_control, "");
            (!value.is_empty()).then_some((*name, value))
        };
        Self {
            path: path.into(),
            page: number("page").filter(|page| *page > 0).unwrap_or(1),
            size: number("size")
                .filter(|size| SIZES.contains(size))
                .unwrap_or(SIZES[0]),
            order: sort.map_or(S::DEFAULT, |(_, sort)| (*sort, get("dir") == "desc")),
            filters: filters.iter().filter_map(filter).collect(),
        }
    }

    /// The value of a filter, or an empty text.
    pub fn filter(&self, name: &str) -> &str {
        let found = self.filters.iter().find(|(filter, _)| *filter == name);
        found.map_or("", |(_, value)| value)
    }

    /// The rows to ask for, once it is known how many there are: a page after the last one means the last one.
    pub fn slice(&mut self, total: i32) -> Slice<S> {
        self.page = self.page.min(self.pages(total));
        Slice {
            sort: self.order.0,
            descending: self.order.1,
            limit: self.size,
            offset: i64::from(self.page - 1) * i64::from(self.size),
        }
    }

    fn pages(&self, total: i32) -> i32 {
        (total.max(1) - 1) / self.size + 1
    }

    /// The address of this list with another page, size or order.
    fn href(&self, page: i32, size: i32, order: (S, bool)) -> String {
        let mut query = Serializer::new(String::new());
        for (name, value) in self.filters.iter().chain(&self.hidden(size, order)) {
            query.append_pair(name, value);
        }
        if page > 1 {
            query.append_pair("page", &page.to_string());
        }
        match query.finish() {
            query if query.is_empty() => self.path.clone(),
            query => format!("{}?{query}", self.path),
        }
    }

    /// Size and order, where they are not the default.
    fn hidden(&self, size: i32, order: (S, bool)) -> Vec<(&'static str, String)> {
        let mut pairs = Vec::new();
        if size != SIZES[0] {
            pairs.push(("size", size.to_string()));
        }
        if order != S::DEFAULT {
            let name = S::ALL.iter().find(|(_, sort)| *sort == order.0);
            pairs.push(("sort", name.map_or("", |(name, _)| *name).to_owned()));
            pairs.push(("dir", if order.1 { "desc" } else { "asc" }.to_owned()));
        }
        pairs
    }

    /// A column whose header orders the list by `sort`, and turns the order when it does already.
    pub fn column<'a, R>(
        &self,
        name: Localized,
        sort: S,
        cell: impl Fn(&R) -> AnyView + 'a,
    ) -> Column<'a, R> {
        let (by, descending) = self.order;
        let now = (by == sort).then_some(descending);
        let turned = now.is_some_and(|descending| !descending);
        let link = (self.href(1, self.size, (sort, turned)), now);
        Column {
            sort: Some(link),
            ..column(name, cell)
        }
    }

    /// A filter for a day.
    pub fn date(&self, name: &'static str, label: Localized) -> AnyView {
        let (id, value) = (format!("filter-{name}"), self.filter(name).to_owned());
        view! {
            <div class="filter">
                <label for=id.clone()>{both(label)}</label>
                {date_control(id, name.into(), value, false, &[])}
            </div>
        }
        .into_any()
    }

    /// A filter to type in.
    pub fn input(&self, name: &'static str, label: Localized) -> AnyView {
        view! {
            <div class="filter">
                <label for=format!("filter-{name}")>{both(label)}</label>
                <input
                    class="input"
                    id=format!("filter-{name}")
                    name=name
                    type="search"
                    value=self.filter(name).to_owned()
                    maxlength="64"
                    autocomplete="off"
                    autocapitalize="off"
                    spellcheck="false"
                />
            </div>
        }
        .into_any()
    }

    /// A filter with a choice; the empty one comes first.
    pub fn select(
        &self,
        name: &'static str,
        label: Localized,
        options: impl IntoIterator<Item = (String, Localized)>,
    ) -> AnyView {
        let all = (String::new(), t("list.all"));
        let options: Vec<_> = [all].into_iter().chain(options).collect();
        let (id, value) = (format!("filter-{name}"), self.filter(name).to_owned());
        view! {
            <div class="filter">
                <label for=id.clone()>{both(label)}</label>
                <Select id=id name=name.into() value=value options=options wrong=false described_by=None />
            </div>
        }
        .into_any()
    }

    fn filter_form(&self, fields: AnyView) -> AnyView {
        view! {
            <form class="filters" method="get" action=self.path.clone() role="search">
                {hidden(self.hidden(self.size, self.order))}
                {fields}
                <div class="actions">
                    {button(Kind::Secondary, None, t("list.apply"))}
                    {self.reset()}
                </div>
            </form>
        }
        .into_any()
    }

    fn reset(&self) -> Option<AnyView> {
        let reset = || link_button(Kind::Secondary, self.path.clone(), None, t("list.reset"));
        (!self.filters.is_empty()).then(reset)
    }

    /// Not there while the smallest page has room for everything.
    fn pager(&self, total: i32) -> Option<AnyView> {
        if total <= SIZES[0] {
            return None;
        }
        let pages = self.pages(total);
        let step = |page: i32, rel: &'static str, shape: Icon, text: AnyView| {
            let there = (1..=pages).contains(&page);
            let href = there.then(|| self.href(page, self.size, self.order));
            view! {
                <a class="icon-btn" rel=rel role=(!there).then_some("link") href=href aria-disabled=(!there).then_some("true")>
                    {icon(shape, 18, "")}
                    <span class="tip">{text}</span>
                </a>
            }
        };
        let size = |size: i32| {
            let current = (size == self.size).then_some("true");
            view! { <a href=self.href(1, size, self.order) aria-current=current>{size}</a> }
        };
        let place = t("list.page")
            .with("page", number(self.page))
            .with("pages", number(pages))
            .with("rows", number(total));
        Some(
            view! {
                <nav class="pager" aria-labelledby="pager-name">
                    <span class="sr-only" id="pager-name">{tr("list.pager")}</span>
                    {step(self.page - 1, "prev", Icon::Previous, tr("list.previous"))}
                    <p class="num">{both(place)}</p>
                    {step(self.page + 1, "next", Icon::Next, tr("list.next"))}
                    <p class="sizes num">{tr("list.size")} {SIZES.map(size).collect_view()}</p>
                </nav>
            }
            .into_any(),
        )
    }
}

pub struct Column<'a, R> {
    name: Localized,
    /// The address for this order, and whether the list is descending by this column now.
    sort: Option<(String, Option<bool>)>,
    numeric: bool,
    is_menu: bool,
    cell: Box<dyn Fn(&R) -> AnyView + 'a>,
}

pub fn column<'a, R>(name: Localized, cell: impl Fn(&R) -> AnyView + 'a) -> Column<'a, R> {
    Column {
        name,
        sort: None,
        numeric: false,
        is_menu: false,
        cell: Box::new(cell),
    }
}

/// The menu at the end of a row: what can be done with it besides opening it.
pub fn menu_column<'a, R>(
    name: impl Fn(&R) -> Localized + 'a,
    items: impl Fn(&R) -> Vec<Item> + 'a,
) -> Column<'a, R> {
    let menu = move |row: &R| {
        let name = t("list.more").with("item", name(row));
        more_menu(name, items(row)).into_any()
    };
    Column {
        is_menu: true,
        ..column(t("list.actions"), menu)
    }
}

impl<R> Column<'_, R> {
    /// For numbers: to the right.
    pub fn numeric(self) -> Self {
        Self {
            numeric: true,
            ..self
        }
    }

    fn header(&self) -> AnyView {
        let name = both(self.name.clone());
        let order = self.sort.as_ref().and_then(|(_, now)| *now);
        let (shape, order) = match order {
            None => (Icon::Sort, None),
            Some(false) => (Icon::Up, Some("ascending")),
            Some(true) => (Icon::Down, Some("descending")),
        };
        let name = match &self.sort {
            Some((href, _)) => {
                view! { <a class="sort" href=href.clone()>{name} {icon(shape, 12, "")}</a> }
                    .into_any()
            }
            None => name,
        };
        if self.is_menu {
            return view! { <th scope="col" class="more" data-silent=""><span class="sr-only">{name}</span></th> }
                .into_any();
        }
        view! { <th scope="col" class:num=self.numeric aria-sort=order>{name}</th> }.into_any()
    }
}

/// A table that shows all of `rows`. The first column names the row. `id` is unique in the page.
pub fn table<R>(
    id: &'static str,
    caption: Localized,
    columns: &[Column<R>],
    rows: &[R],
) -> AnyView {
    grouped(id, caption, columns, &[(None, rows)])
}

/// A table whose rows stand below the heading of their group.
pub fn grouped<R>(
    id: &'static str,
    caption: Localized,
    columns: &[Column<R>],
    groups: &[(Option<Localized>, &[R])],
) -> AnyView {
    let cells = |row: &R| {
        let cell = |(i, column): (usize, &Column<R>)| {
            let content = (column.cell)(row);
            if i == 0 {
                view! { <th scope="row">{content}</th> }.into_any()
            } else if column.is_menu {
                view! { <td class="more">{content}</td> }.into_any()
            } else {
                view! { <td class:num=column.numeric>{content}</td> }.into_any()
            }
        };
        columns.iter().enumerate().map(cell).collect_view()
    };
    let group = |(name, rows): &(Option<Localized>, &[R])| {
        let heading = name.clone().map(|name| {
            view! {
                <tr class="module">
                    <th scope="rowgroup" colspan=columns.len()><span>{both(name)}</span></th>
                </tr>
            }
        });
        let rows = rows.iter().map(|row| view! { <tr>{cells(row)}</tr> });
        view! { <tbody>{heading} {rows.collect_view()}</tbody> }
    };
    view! {
        // It can be wider than the page, and then the keyboard has to scroll it.
        <div class="table-scroll" role="region" aria-labelledby=id tabindex="0">
            <table class="data-table">
                <caption class="sr-only" id=id>{both(caption)}</caption>
                <thead>
                    <tr>{columns.iter().map(Column::header).collect_view()}</tr>
                </thead>
                {groups.iter().map(group).collect_view()}
            </table>
        </div>
    }
    .into_any()
}

pub struct List<'a, R> {
    pub caption: Localized,
    pub columns: Vec<Column<'a, R>>,
    /// One page of them, as `ListState::slice` said.
    pub rows: Vec<R>,
    /// How many match the filters, on all pages.
    pub total: i32,
    /// `ListState::input` and `select`.
    pub filters: Option<AnyView>,
    /// What will appear here, and when.
    pub empty: Localized,
    /// What makes the first row.
    pub first: Option<AnyView>,
}

/// A moment in a cell.
pub fn when(at: OffsetDateTime) -> AnyView {
    view! { <span class="when num">{both(moment(at))}</span> }.into_any()
}

/// Who did something, in a cell; a username can have 64 characters.
pub fn who(login: &str) -> AnyView {
    view! { <span class="who">{both(author(login))}</span> }.into_any()
}

/// A table with its filters and pages.
pub fn list<S: Sort, R>(state: &ListState<S>, list: List<R>) -> AnyView {
    let filtered = !state.filters.is_empty();
    let filters = list.filters.filter(|_| list.total > 0 || filtered);
    let content = match (list.total, filtered) {
        (0, false) => empty(list.empty, list.first),
        (0, true) => view! {
            <div class="card empty">
                <p role="status">{tr("list.no_match")}</p>
                {state.reset()}
            </div>
        }
        .into_any(),
        _ => table("list", list.caption, &list.columns, &list.rows),
    };
    view! {
        {filters.map(|fields| state.filter_form(fields))}
        {content}
        {state.pager(list.total)}
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::same;

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum By {
        Time,
        Name,
    }

    impl Sort for By {
        const ALL: &'static [(&'static str, Self)] = &[("time", Self::Time), ("name", Self::Name)];
        const DEFAULT: (Self, bool) = (Self::Time, true);
    }

    fn state(query: &str) -> ListState<By> {
        let query = form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect();
        ListState::read("/list", &query, &["who", "kind"])
    }

    fn shown(query: &str, total: i32) -> String {
        let mut state = state(query);
        state.slice(total);
        let columns = vec![
            state.column(same("Name"), By::Name, |name: &&str| {
                (*name).to_owned().into_any()
            }),
            state.column(same("Time"), By::Time, |_| ().into_any()),
            column(same("More"), |_| ().into_any()).numeric(),
        ];
        let filters = Some(state.input("who", same("Who")));
        let all = List {
            caption: same("All"),
            columns,
            rows: vec!["<b>"],
            total,
            filters,
            empty: same("Nothing yet"),
            first: None,
        };
        list(&state, all).to_html()
    }

    #[test]
    fn only_known_values_count() {
        for (query, page, size, order) in [
            ("", 1, 25, (By::Time, true)),
            ("page=2&size=50&sort=name&dir=desc", 2, 50, (By::Name, true)),
            ("sort=time", 1, 25, (By::Time, false)),
            (
                "page=0&size=1000&sort=name;DROP&dir=desc",
                1,
                25,
                (By::Time, true),
            ),
            ("page=-1&size=x&sort=Name&dir=up", 1, 25, (By::Time, true)),
            ("page=99999999999", 1, 25, (By::Time, true)),
        ] {
            let state = state(query);
            assert_eq!((state.page, state.size), (page, size), "{query}");
            assert_eq!(state.order, order, "{query}");
        }
        let state = state("who=+a%00b%0a&kind=&other=1");
        assert_eq!(state.filters, [("who", "ab".to_owned())]);
        assert_eq!((state.filter("who"), state.filter("kind")), ("ab", ""));
    }

    #[test]
    fn a_page_after_the_last_one_is_the_last_one() {
        for (query, total, offset) in [
            ("page=9", 0, 0),
            ("page=9", 25, 0),
            ("page=9", 26, 25),
            ("page=2", 163, 25),
            ("page=2147483647&size=100", i32::MAX, 2_147_483_600),
        ] {
            assert_eq!(state(query).slice(total).offset, offset, "{query} {total}");
        }
    }

    #[test]
    fn links_keep_what_they_do_not_change() {
        let html = shown("who=a%26b&size=50&page=2&sort=name", 163);
        let html = html.replace("&amp;", "&");
        let size_and_order = "size=50&sort=name&dir=asc";
        // The other way round, from the first page.
        assert!(html.contains("/list?who=a%26b&size=50&sort=name&dir=desc\""));
        assert!(html.contains(r#"aria-sort="ascending""#) && !html.contains("descending"));
        assert!(html.contains("/list?who=a%26b&size=50&sort=time&dir=asc\""));
        for page in ["", "&page=3"] {
            assert!(html.contains(&format!("/list?who=a%26b&{size_and_order}{page}\"")));
        }
        assert!(html.contains("/list?who=a%26b&size=100&sort=name&dir=asc\""));
        assert!(html.contains("Halaman 2 dari 4 · 163 baris"));
        assert!(html.contains(r#"name="size" value="50""#));
        assert!(html.contains("&lt;b>") || html.contains("&lt;b&gt;"));
    }

    #[test]
    fn empty_no_match_and_one_page() {
        let empty = shown("", 0);
        assert!(empty.contains("Nothing yet") && !empty.contains("<form"));
        let no_match = shown("who=x", 0);
        assert!(no_match.contains("<form") && no_match.contains(r#"href="/list""#));
        assert!(!no_match.contains("Nothing yet") && !no_match.contains("<table"));
        let one = shown("", 25);
        assert!(one.contains("<table") && !one.contains("<nav"));
        assert!(shown("", 26).contains("<nav"));
    }
}
