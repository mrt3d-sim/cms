# cms

> Concept/demo — not an official MRT Jakarta product. All operational data is simulated.

## Purpose

Content service for the texts of the landing page and of the two pages beside it, and for the station facts (ADR 0011). Publishing stores a release and commits that content bundle to the `web` repo; the hosted `web` container also fetches the latest release and builds again, and the admin reads `/bundle.sha256` of `web` (`CMS_WEB_URL`) to show which release is live (ADR 0016). It also takes feedback of visitors from the landing page and has the inbox for it (CMS-16). It takes no part in the live simulation. A portfolio service: a git-based CMS would be the pragmatic choice for one page.

## Stack

- Rust, one crate, one binary: Axum, Leptos (server-rendered, islands), SQLx, PostgreSQL. Go in simulator and api; Rust in cms and auth (NFR-16).
- Exact crate versions in `Cargo.toml`, committed `Cargo.lock`, toolchain in `rust-toolchain.toml`. The versions of Rust and wasm-bindgen also stand in `Dockerfile` and `SETUP.md`; change them together.
- `e2e/` is test tooling only: Playwright in strict TypeScript, pnpm, Node 24 or newer. No TypeScript in the service.

## Commands

Status: M6: content (bundle version 2), validation, drafts, releases, delivery API, seed, sign-in through `auth`, the admin interface, and pushing a release to `web`; also the pages for users, roles, invitations and the audit log of `auth`, and feedback of visitors. No pictures: M5 is skipped (decision 206).

- `cargo run` — run on port 8082; needs `CMS_POSTGRES_DSN`, and `auth` on 8083 and 9083 to sign in; `CMS_PREVIEW_KEY` opens the preview, `CMS_GITHUB_KEY` lets it push to `web`
- `cargo run -- seed < seed/bundle.json` — fill an empty database with release 1; with content in it, change nothing. `import` is the same, but fails then
- `cargo run -- push` — commit the latest release to `web` now; needs `CMS_GITHUB_KEY`. It always sends the latest release
- `cargo run -- fresh` — empty the history: the latest release becomes release 1 with the same bytes, every document has revision 1. Asks for a typed `yes`; makes no backup. On the server only the owner runs it (`make cms-fresh` in `platform/deploy`)
- `cargo fmt --check` and `cargo clippy --locked --all-targets -- -D warnings` — lint
- the same clippy with `--lib --target wasm32-unknown-unknown --no-default-features --features hydrate` instead of `--all-targets` — lint of the code for the browser
- `cargo test --locked` — tests; `CMS_TEST_POSTGRES_DSN`, `CMS_TEST_AMQP_URL`, `CMS_REQUIRE_INFRA`, `CMS_REQUIRE_PLATFORM` are in SETUP.md, with a way to run all of this in a container when Rust is not installed
- `cargo deny check` — advisories and licences
- `docker build -t cms .` — image, with the WASM; without Docker, SETUP.md has the steps
- `cd e2e && pnpm e2e` — the images `cms` and `auth` in a browser; `CMS_IMAGE`, `AUTH_IMAGE` and `CMS_E2E_NAME` choose the images and container names; `pnpm typecheck`; `pnpm sync:upstream [--check]` — tokens, accessibility panel, gRPC contract, mark and page texts from the siblings
- `bash ../platform/scripts/check-secrets.sh .` — run before every commit

Full stack: `make up` from `../platform`.

## Contracts

- The delivery API is `../platform/contracts/cms/openapi.yaml`, in the private companion repo `platform` (members only). Never edit it here and never invent a field; change it in `platform` first, then here.
- `tests/service.rs` validates real responses against it and fails when an endpoint or status code of the contract is not covered.
- `TEXTS` in `src/content.rs` lists every text key with its document and length; a test compares it with `SiteTexts`. A removed or renamed key also needs a migration of the stored drafts.
- Content of version 1 (old releases and revisions) is read only through `src/upgrade.rs`; `seed/bundle.json` is compiled in for what it lacks. `tests/fixtures/bundle-v1.json` never changes.
- `page.about` and `page.accessibility` have formatted text (CMS-17): a tree of blocks that `src/rich.rs` keeps in the one form of the contract. A form carries it as a small Markdown, so saving works without scripts. HTML is never stored or sent; a paste is read by `src/rich/paste.rs`, which keeps only what the tree has.
- The editor for it is the island `src/islands/rich.rs`: it stops every input and draws the rows of `src/rich/editing.rs`, which has all keys and buttons as plain functions. Test a change there first; `e2e/tests/editor.spec.ts` runs in Chromium and WebKit.
- `seed/pages.json` is a copy of `src/content/pages.json` in `web` (`pnpm sync:upstream`): the texts of a page that nobody has changed. Such a page is in no bundle, so `web` shows its own texts. It has no draft, or after `cms fresh` an empty one with revision 1.
- `proto/` is a copy of `../platform/contracts/auth/proto`; take a new one with `pnpm sync:upstream`.

Platform docs (same private repo): `docs/PRD.md`, `docs/ARCHITECTURE.md`, `docs/decisions/0011-rust-cms.md`.

## Rules

- No credentials in any file, prompt, commit or log. `.env` is untracked; `.env.example` has names only. Never log the DSN, the preview key, `CMS_GITHUB_KEY`, `CMS_TURNSTILE_KEY`, a cookie or an access token, and keep `Config` and `User` without `Debug`.
- The database is shared with the Go api. Everything here lives in schema `cms`: write `cms.<table>` in every migration and query, never an unqualified name.
- Every write goes through `src/store.rs`, whose transactions take one lock first. A release never changes; a trigger enforces it, and only `store::start_again` (`cms fresh`) sets it aside, inside its transaction. The sha256 is of the stored bytes, so never format a bundle again when serving it.
- Feedback is the exception: `src/feedback.rs` alone writes `cms.feedback`, and never takes that lock, because a form for everybody must not keep an editor waiting.
- Feedback is text of strangers. Show it as text, never as HTML. No log line has a message, a name, an e-mail address, the code of an entry or the address of a visitor; that address is in no table either, and Turnstile does not get it. Limits live in memory (`src/limit.rs`). An e-mail address is selected only for who has `releases.publish`.
- Never edit an applied migration; add a new file to `migrations/`.
- Use SQLx queries checked at run time (`sqlx::query`), not the macros that need a database while compiling: check-secrets.sh rejects the name of the variable they use.
- `/healthz` never asks the database; every other endpoint answers within about 2 s, except the three forms for which `auth` sends mail (12 s, decision 305) and sending feedback, which also waits for the body (10 s) and for Turnstile (5 s).
- Who may write is decided by types: `store` takes `&Editor`, `&Publisher` or `&Restorer`, made in `src/auth/` from a `User` with the right; publishing and restoring ask `auth` at that moment. In the same way `feedback` takes `&Reader` or `&Moderator`, and a `Moderator` asks `auth`. Never make another way; `Publisher::of_the_command_line` is only for `main.rs`.
- Routes behind the sign-in go into `private` of `src/server.rs` (no-store), pages through `admin::routes`. The origin check covers the whole router except the two feedback routes, which have their own: only the origin of `CMS_LANDING_URL` may send. A GET must not change anything.
- People sign in at `auth` (ADR 0014); there are no accounts, sessions or sign-in pages here. `src/auth/` checks the token and calls `auth`; a page without a token goes to `auth` (GET only), a form comes back with its text. check-secrets.sh allows sign-in wording only in `src/auth/`.
- Users, roles, the matrix, invitations and the audit log are data of `auth`: `src/auth/accounts.rs` has one method for each gRPC call, `src/admin/{users,roles,matrix,invitations,audit}.rs` the pages. Check the permission before the call, show the refusal of `auth` by its reason, and never work around it.
- A set-up or invitation link appears only in the answer to the form that made it: never in a redirect, an address, a log or a second page.
- CORS is per route: only the routes in `public` of `src/server.rs` (health, releases) may be read by the configured origins, and the feedback routes only by the landing page. Never the preview, sign-in or admin.
- Every action of the admin is a form or a link that works without WASM; an island only adds comfort. A save that is refused answers with the form and the typed text. No Leptos server functions (see `src/admin/mod.rs`).
- The library compiles twice: `ssr` (server) and `hydrate` (browser). Only `content`, `rich`, `validate`, `icons` and `islands` (with `src/islands/`) reach the browser; nothing of the server may.
- UI texts are in `i18n/id.json` and `en.json`, both in every page; the few with sign-in wording are in `src/auth/i18n/`; the tests find a missing or unused key. Every page goes through `admin::page`, which has the disclaimer and the security headers.
- Language, theme and accessibility choices are shared with the other apps in the cookie `mrt3d_prefs` (ADR 0009, decision 580). Only `sharePref` in `src/admin/head.js` writes it. A link or a form to another app has `data-app`, which adds language and theme to its address; `check_page` in the tests refuses a page with one that has not.
- `public/tokens.css`, `a11y.css` and `a11y.js` are copies of `platform/design/`; never edit them here. The script in the head knows the same choices; a test compares them.
- `public/panel.js` opens the accessibility panel: a plain file, no island. `data-silent` keeps a part out of "Bacakan", and only a voice on the device reads here (`own`, decision 790).
- Pages use the controls in `src/admin/ui.rs`; never build a button, field or page head by hand.
- View functions return `AnyView`: the nested types of Leptos otherwise exhaust the linker.
- Logs: `ts`, `level`, `service`, `msg`, `request_id` (ADR 0012); every 5xx logs its cause.
- No internal MRT hosts or databases. Station facts only from public MRT Jakarta sites, each with its source. Never copy the "Tentang Stasiun" text into the repo; `src/copied.sha256` has only hashes of it.
- Disclaimer: the admin shows the disclaimer bar (NFR-10, text unchanged); README and other docs carry "Concept/demo — not an official MRT Jakarta product. All operational data is simulated." (decision 204).
- Actions in CI are pinned by commit SHA with a version comment.
- Conventional Commits (`feat(scope):`, `fix:`, `chore:`, `docs:`), subject under 72 characters, one logical change per commit, no `Co-Authored-By`.
- Changes reach `main` by a pull request (owner, 2026-12-24), which replaces "push to `main`" in older rules: one branch per topic; `gh pr create --assignee @me` with what, why, evidence and before/after; an independent reviewer agent comments and its findings are mended; with green CI a merge commit, then the branch is deleted. Small useful PRs, never a force-push; on conflicts merge `main` into the branch.
- Public repo. CI publishes the image of green `main` to GHCR; the hosted stack is in `platform/deploy` (ADR 0015).

## Requirements

Owned (PRD `CMS-*`), all done:

- CMS-01 service on port 8082 with `/healthz` and `/readyz`; migrations at start in schema `cms` (M1)
- CMS-02 delivery API and bundle follow the contract (M2)
- CMS-03 drafts with optimistic locking; a stored revision for every save (M2)
- CMS-04 publishing checks every text and every fact (M2)
- CMS-05 immutable releases of the whole site; restore an old one as a new one (M2)
- CMS-06 import of today's `web` content as release 1 (M2)
- CMS-07 sign-in through `auth`; a right for each page and action; publish and restore checked at that moment
- CMS-08 admin interface: both languages side by side, errors at the field, release diff and restore (M4)
- CMS-09 the admin follows the shared design, with the disclaimer on every view (M4)
- CMS-10 publishing commits the bundle to `web`; without a GitHub key it only stores the release (M6)
- CMS-11 users, roles, the permission matrix, invitations and the audit log of `auth`, with lists from its server
- CMS-12 the navbar, the footer, the app cards and the order of the story are content, with the contract's rules for links
- CMS-13 one set of shared controls with breadcrumbs, and one reorder list for everything with an order
- CMS-14 `cms seed` fills an empty service once and never touches what is there; `make up` calls it
- CMS-15 the admin refuses everything that the tests of `web` refuse, by the shared content rules; pinned facts say so in the editor
- CMS-16 feedback of visitors: API, inbox, privacy
- CMS-17 formatted text for `/tentang/` and `/aksesibilitas/`; the form carries Markdown, and an editor with a toolbar stands in its place

Applicable NFRs: NFR-09 (Indonesian and English), NFR-10 (disclaimer), NFR-12 (data provenance), NFR-13 (no credentials), NFR-14 (public, hosted), NFR-15 (contract-first), NFR-16 (Rust in cms and auth), NFR-17 (runs standalone), NFR-18 (CI: lint, tests, check-secrets).
