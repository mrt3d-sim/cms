# cms

Content service of MRT3D Sim, in Rust. It stores the texts of the landing page and of the pages about the project and accessibility, and the station facts.

> **Concept/demo — not an official MRT Jakarta product. All operational data is simulated.**

See it live: <https://mrt3d.didapatria.com>. Watching needs no account.

## What it is

MRT3D Sim is a concept demo of a 3D simulation of an MRT Jakarta station (Bundaran HI). This repo is
one small Rust service (Axum, Leptos, SQLx, PostgreSQL) next to it. It keeps the landing page texts in Indonesian
and English, checks them, and publishes them as releases. A release never changes.

**This is a portfolio service.** For one page and one editor, a git-based CMS would be the pragmatic
choice. This one exists to show a contract-first Rust service. Product decisions, design and review are by the owner; most of
the code was written with AI coding agents (Claude Code).

![The editor: both languages of a text side by side, with the problems that block publishing; the account button in the header has the person's picture](docs/editor.png)

![Review before publishing: every change against the latest release, old and new](docs/review.png)

![The matrix of roles and permissions, with one box changed and not yet saved](docs/matrix.png)

How it fits:

- Publishing stores a release. The container of [web](https://github.com/mrt3d-sim/web) asks for the latest release every 30
  seconds and builds the landing page again from a new one. With a GitHub key, this service also commits the content file to the
  `web` repo.
- The browser of a visitor calls this service only on the feedback page of the landing page, to send feedback and to read what is
  published. Without this service, the landing page keeps the content it has.
- It shares a PostgreSQL database with the [api](https://github.com/mrt3d-sim/api), but keeps everything,
  including its migration table, in its own schema `cms`.
- People sign in at [auth](https://github.com/mrt3d-sim/auth), which stores all accounts. The pages here for users, roles,
  invitations and the audit log show and change the data in `auth`.
- It takes no part in the live simulation.

## Status

All planned parts work. There is no picture upload, because the landing page has no pictures that an editor would change.

- Admin interface at `/admin`: edit, review, publish, compare and restore
- Publishing to `web`: one commit per changed release, and `cms push` to repeat one
- Feedback of visitors: an API for the form of the landing page, and an inbox at `/admin/feedback`
- `cms seed`: stores a content file as release 1, once; `cms import` does the same, but fails when there is content
- `cms fresh`: empties the history and keeps the latest release, as release 1
- `GET /api/v1/releases/latest`, `/api/v1/releases/{id}`, `/api/v1/preview`
- Sign-in through `auth`, with a right for each action
- Users, roles, the matrix of roles and permissions, invitations and the audit log of `auth`, at `/admin`
- `GET /healthz`, `GET /readyz`, JSON logs, clean stop on SIGTERM

## Run it

Needs only Docker; Rust is not required. The first build compiles every dependency: on an Apple M1 with 8 GB for Docker, about
8 minutes for `auth` and 16 minutes for `cms`. The same build again takes seconds.

```bash
git clone https://github.com/mrt3d-sim/auth.git && docker build -t auth auth
git clone https://github.com/mrt3d-sim/cms.git && cd cms
docker build -t cms .
docker network create cms-demo
docker run -d --name cms-demo-db --network cms-demo -e POSTGRES_HOST_AUTH_METHOD=trust \
  -e POSTGRES_USER=mrt3d -e POSTGRES_DB=mrt3d postgres:18.1-alpine
docker run -d --name cms-demo-auth --network cms-demo -p 127.0.0.1:8083:8083 -e AUTH_DEV_MODE=true \
  -e AUTH_POSTGRES_DSN='postgres://mrt3d@cms-demo-db:5432/mrt3d?sslmode=disable' auth
docker run -d --name cms-demo --network cms-demo -p 127.0.0.1:8082:8082 \
  -e CMS_POSTGRES_DSN='postgres://mrt3d@cms-demo-db:5432/mrt3d?sslmode=disable' \
  -e CMS_AUTH_JWKS_URL=http://cms-demo-auth:8083/.well-known/jwks.json \
  -e CMS_AUTH_GRPC_URL=http://cms-demo-auth:9083 \
  -e CMS_PREVIEW_KEY=local-demo-key-of-32-characters-or-more cms
curl localhost:8082/readyz        # {"checks":{"postgres":"ok"},"status":"ready"}
docker exec -i cms-demo /cms seed < seed/bundle.json
curl -i localhost:8082/api/v1/releases/latest
curl -H 'Authorization: Bearer local-demo-key-of-32-characters-or-more' localhost:8082/api/v1/preview
docker exec -it cms-demo-auth /auth user create --login me --role owner     # asks for at least 15 characters
docker logs cms-demo
```

Then open <http://localhost:8082> and sign in as `me`.

The first `curl` can fail for a few seconds while PostgreSQL starts. Clean up:

```bash
docker rm -f -v cms-demo cms-demo-auth cms-demo-db && docker network rm cms-demo
```

The full stack (simulator, api, web and the others) starts with `make up` in the private companion repo
`platform` (members only).

## Configuration

| Variable | Default | Meaning |
|---|---|---|
| `CMS_POSTGRES_DSN` | none, required | PostgreSQL URL. Never logged, not even when it is invalid |
| `CMS_ADDR` | `0.0.0.0:8082` | IP address and port to listen on |
| `CMS_PREVIEW_KEY` | none | Key for `GET /api/v1/preview`, sent as `Authorization: Bearer <key>`; at least 32 characters. Without it, only a signed-in person with both view rights gets an answer |
| `CMS_PUBLIC_ORIGIN` | `http://localhost:8082` | Origin of this service in the browser. A request that is not GET or HEAD must send it as `Origin`; only feedback comes from the landing page instead |
| `CMS_LANDING_URL` | `http://localhost:4321/` | The landing page, where the mark in the header leads. Only its origin may send feedback |
| `CMS_WEB_URL` | unset | The landing page as this service reaches it, like `http://web:4321`; "Rilis" then shows the release that `/bundle.sha256` there names as "Tayang" (ADR 0016) |
| `CMS_AUTH_URL` | `http://localhost:8083` | Origin of `auth` in the browser; also the issuer that its tokens must name |
| `CMS_AUTH_JWKS_URL` | `<CMS_AUTH_URL>/.well-known/jwks.json` | Address from which this service reads the public keys of `auth` |
| `CMS_AUTH_GRPC_URL` | `http://localhost:9083` | The gRPC interface of `auth` |
| `CMS_AMQP_URL` | none | RabbitMQ with the account events of `auth`. Never logged. Without it a change of rights takes effect after at most ten minutes |
| `CMS_SITE_DIR` | `target/site` (image: `/site`) | Folder whose `pkg` holds the styles, fonts and WASM of the admin interface |
| `CMS_GITHUB_KEY` | none | Fine-grained GitHub key that may write the contents of the repo `web`. Never logged. Without it a release is only stored |
| `CMS_OWNER_GITHUB_EMAIL` | none | GitHub noreply address that names an owner as the author of a commit in `web` when their account (`/account` at `auth`) has none. Any other address is refused |
| `CMS_GITHUB_API_URL` | `https://api.github.com` | Address of the GitHub API; the key is sent there, so another one is only for tests |
| `CMS_CORS_ALLOWED_ORIGINS` | `http://localhost:4322` | Origins, separated by commas, whose pages may read the health and release endpoints. `*` is refused |
| `CMS_TURNSTILE_SITE_KEY`, `CMS_TURNSTILE_KEY` | none | The public and the private key of Cloudflare Turnstile, the check against robots. Set both or none; without them the feedback form is closed. The private one is never logged |
| `CMS_TURNSTILE_URL` | `https://challenges.cloudflare.com` | Address of that check; the key is sent there, so another one is only for tests |
| `CMS_CLIENT_ADDRESS_HEADER` | none | Header in which a proxy writes the address of the client, like `X-Real-IP`. Without it the address of the connection counts. Set it only behind a proxy that always writes it |

A missing DSN or an invalid value stops the process with exit code 1 and one log line that names the variable.

## Content

The content types are defined in code (`src/content.rs`); there is no schema builder. Each document has one draft:

| Document | Content |
|---|---|
| `navbar` | the links in the header |
| `hero`, `story`, `links` | the texts with that prefix |
| `story_order` | the order of the four story cards |
| `about` | `what.*`, `why.*`, `how.*`, `architecture.*` |
| `facts` | title and introduction of the facts section |
| `app_links` | the cards of the apps, each with a description |
| `page` | `meta.*`, `jump.*`, `notFound.*` |
| `footer` | one line on what the project is, the columns of links, and the optional profile addresses (icons) |
| `page.about`, `page.accessibility` | the page about the project and the page on accessibility: title, texts for search engines, an introduction and five sections each |
| `station.BHI` | the facts of Bundaran HI with their sources |

- **Save:** needs the current revision number, so two editors cannot overwrite each other. A draft may have missing or wrong
  texts, but it must have the right structure.
- **Publish:** checks all documents, stores them in one bundle as the next release, and pushes it. This also works when nothing
  changed.
- **Restore:** publishes the bytes of an old release again, resets every draft to them, then pushes.
- **Links** go to one of the apps (`web` knows their addresses), to an https address or to a path on the site. A hidden link stays
  in the bundle.
- **Profiles** of the footer (GitHub of the project and of the author, LinkedIn, Threads, Instagram) are optional: an empty one is
  not shown and not written to the bundle. A filled one is an https page on its own site (`github.com`, `linkedin.com`,
  `threads.net` or `threads.com`, `instagram.com`, with or without `www.`).
- **Formatted text** (`src/rich.rs`) is only on the two pages: paragraphs, headings of two levels, lists and quotes, with bold, italic and
  links. It is stored as a small tree, never as HTML. The form carries it as Markdown, so saving needs no JavaScript; with it, an editor
  with a toolbar stands in the place of the Markdown.
- **A page that nobody has changed** shows the texts of `web` (`seed/pages.json` is a copy of them). It is not in the bundle, so `web` goes
  on showing its own.
- **Versions:** version 2 of the bundle added the navbar, the footer, the cards and the order of the story; inside version 2, the
  footer profiles came later as optional fields, so a bundle with or without them is read by every `web` of version 2. At the first start, the
  service saves drafts of version 1 as a new revision in version 2. Old releases and revisions keep their bytes. `src/upgrade.rs`
  reads them and takes what they lack from the drafts. Publish once after the upgrade, because `web` reads only version 2.
- **Checks** (`src/validate.rs`): both languages are there, each text is plain and not too long, no text speaks about being
  official, and the links have a valid target and number. Each fact names an existing source on a public MRT Jakarta site, with a
  real access date. The answer lists all problems, each with its document, field and language.
- **The same rules as the tests of `web`**. Those tests run on the bundle, so a release that breaks a rule would stop the CI of `web`:
  - no claim of live data, no space before a punctuation mark, and no outdated station size (`300 m`, `33.8`)
  - "selang antar keberangkatan" in Indonesian, not "headway"
  - the same `{placeholders}` in both languages, and times in facts as 05.06 in Indonesian and 05:06 in English
  - at least one visible navbar link and one visible card; the visible navbar labels have at most 60 characters together in each language
  - no text that begins like a sign-in button, except the description of a card
  - no address or code that a built page may not contain, such as `/api/v1`
- The words and test cases of these rules are in `contracts/cms/content-rules.json` of `platform`. A unit test runs the cases from the
  copy in `tests/fixtures/content-rules.json`.
- **A few station facts are pinned:** the size and depths of the station, and its stairs, escalators and lifts. The editor shows a note
  beside each, but does not refuse a change. A change also needs an edit of `test/station-facts.test.ts` in `web`, or the CI of `web`
  fails.
- **Copied text:** the "Tentang Stasiun" description is not used for Bundaran HI. The cms refuses a text that repeats eight words in
  a row from it. The repo holds only SHA-256 hashes of those word groups (`src/copied.sha256`), not the description.

`seed/bundle.json` is the landing page content of December 2026. It is the sample for a standalone cms and for the tests, and it
fills in what content of version 1 lacks. The content in use is `src/content/bundle.json` in
[web](https://github.com/mrt3d-sim/web).

## Publishing to `web`

A release reaches the landing page without a deploy: the `web` container fetches `GET /api/v1/releases/latest` and builds the page
again, within about two minutes (its setting `CMS_URL`; ADR 0016). With `CMS_WEB_URL` set here, the admin shows which release is
live: "Tayang" / "Live", "Belum tayang" / "Not live yet" or "Tidak tayang" / "Not live".

The commit to the repo is separate. It is the public record and the content of the next `web` image, and it needs
`CMS_GITHUB_KEY`. After a publish or a restore, the cms commits the exact bytes of the latest release to `src/content/bundle.json` on `main` of
[web](https://github.com/mrt3d-sim/web), with the message `chore(content): release N`. It uses two calls of GitHub's contents API.

- It happens in the background: the page does not wait, and a failure never undoes the release.
- The cms always pushes the latest release, one push at a time, so an old text cannot replace a newer one.
- When `web` already has the same bytes, the cms commits nothing.
- A push overwrites manual edits of that file; git keeps the old version.
- A seed or an import never pushes, and a release of version 1 is not pushed.
- After a network error, 409, 5xx or rate limit, the cms tries three more times. If the push still fails, it logs one `ERROR` line
  with the release, the status and what to do.
- `cms push` sends the latest release now and exits with 0 or 1. Use it after a failure, a stop during a push, or a new key. It does
  nothing for a release that was pushed before.
- The table `cms.pushes` records each release that reached `web`, with its commit. The release list in the admin shows it.

## A new start

`cms fresh` empties the history, for example when the real work begins after a time of trying out. It says what will go and waits
until somebody types `yes`; no option skips that:

```bash
docker exec -it cms-demo /cms fresh
```

- In one transaction, the latest release becomes release 1 with the same bytes and every document gets revision 1, both by "command
  line". The older releases and revisions and the records of pushes are gone. Feedback stays, and so does everything outside the
  schema `cms`.
- When a draft is not the same as the latest release, it names the document and changes nothing: publish the drafts or restore that
  release first. It also changes nothing when somebody saves, publishes or pushes between the question and the answer.
- The landing page does not change: `web` compares the bytes, not the number. The messages of old commits in `web` keep their numbers.
- A second run says that there is nothing to empty.
- It makes no backup. In the hosted stack, `make cms-fresh` in `deploy/` of `platform` makes one first and checks the result.
- Load every admin page that is open again. The revision numbers start again at 1, so a form from before is accepted without a warning
  as soon as its document has that number again, with its old text.

## Admin interface

Server-rendered with Leptos, in Indonesian and English, light and dark, down to 320 px wide.

The navigation is a rail at the left, or a bar at the bottom on a phone. People see only the items, buttons and pages that their
rights allow.

| Page | What it does |
|---|---|
| `/admin` | Goes to the first list that the person may see |
| `/admin/content` | The twelve documents of the site: complete or how many problems, changed since the latest release, last save and author |
| `/admin/station-facts` | The same list for the stations, with the number of facts and sources |
| `/admin/content/{document}`, `/admin/station-facts/{station}` | What the draft says, its state and its last five revisions |
| the same with `/edit` | Both languages of every text side by side. Links, cards, groups and facts can be shown, hidden, added, removed and moved |
| `/admin/releases`, `/admin/releases/{id}` | All releases, which one is live and whether each was committed to `web`; one compared with the one before it or with the drafts |
| `/admin/publish` | Every change since the latest release, or every problem that blocks publishing; the button to publish |
| `/admin/releases/{id}/restore` | What a restore would replace, then the button to restore |
| `/admin/revisions`, `/admin/revisions/{document}/{rev}` | Every save, filtered by document, author and date; what one save changed |
| `/admin/access` | The page behind "Akses" in the phone bar: links to the users, roles, invitations and audit log |
| `/admin/users`, `/admin/users/{id}` | Accounts by name, status and role; one with its roles, permissions and sessions |
| the same with `/new`, `/edit`, `/roles` | A new account, which gives a set-up link; its name and email; its roles |
| the same with `/setup-link`, `/end-sessions`, `/disable`, `/enable`, `/delete` | Says what will happen, then the button |
| `/admin/roles`, `/admin/roles/{code}` | Roles and who holds them; also `/new`, `/edit` and `/delete` |
| `/admin/roles/matrix`, then `/apply` | Every permission against every role. Before saving: what changes, for how many users, and what you lose yourself |
| `/admin/invitations`, `/admin/invitations/{id}` | Invitations and their state; also `/new` and `/revoke` |
| `/admin/audit`, `/admin/audit/{id}` | Who did what, filtered by kind, person and date; one event with its details |

- **One table** (`src/admin/table.rs`) for all lists. Sort, filters, page and size are in the query string, so a reload, the back
  button and a shared link keep them. A sort value from an address only selects from a fixed list; it never reaches the SQL.
- **One set of controls** (`src/admin/ui.rs`, `public/app.css`): page head with breadcrumbs, buttons, fields, switches, cards, menus,
  chips and toasts. No page builds its own.
- **It works without JavaScript.** Every action is a form or a link. Without WASM, a page is in Indonesian and follows the system
  theme. The WASM (about 500 kB, 220 kB compressed) only adds comfort:
  - live counters and a warning about unsaved text
  - language and theme menus, and keyboard control of all menus
  - a listbox instead of each native select, and a calendar beside each date
  - moving rows without a page load, by dragging or with the arrows
  - an editor for formatted text (`src/islands/rich.rs`): what is typed looks like the page, with the usual shortcuts, steps back and
    forward, and what is pasted or dropped from Word, Google Docs or a web page keeps only the formats of the tree. It stops every input
    of the browser and changes the rows itself (`src/rich/editing.rs`, `src/rich/paste.rs`), so it needs no library and can be tested
    without a browser
  - questions in a dialog instead of on a separate page, and toasts that go away
- **Language and theme** are one choice for every app of the site. They stand in the cookie `mrt3d_prefs`, for example
  `theme=dark&lang=en`, which the scripts of all apps read and write; nothing else depends on it. An address can name them:
  `?theme=light|dark|system` and `?lang=id|en`. They count once, go into the cookie and leave the address bar. Every link and form
  to another app takes both along, and so does the way to `auth`. A page that is only shown writes nothing.
- **Accessibility:** the button with the person opens the panel that every app of the site has: text size, wider spacing, high
  contrast, less motion, underlined links and a strong focus ring. The choices stand in the same cookie and count before the first
  paint. "Bacakan" (read aloud) says titles, labels, messages and what is published, never the content of a field. In a form it says
  the names of the rows, which come from their fields, because they tell where one is. It uses only a voice that the browser calls
  local, because pages here show names and addresses of visitors; without one a note says so. Chrome on Android calls every voice
  local: there the speech engine of the phone decides whether the text leaves the device. The panel and its styles are copies of
  `platform/design/a11y.js` and `a11y.css`; `public/panel.js` opens it, without WASM.
- **No text gets lost.** A save that fails answers with the same form and the typed text. This covers a save by somebody else in the
  meantime (with a comparison), an ended session, a missing right, and a database or `auth` that does not answer.
- **Only what was reviewed is published.** The form carries the hash of the bundle on the page; if a draft changed in the
  meantime, nothing is published and the page shows the new state.
- **Islands instead of a single-page app.** Leptos hydrates a few small components (`src/islands/`), not whole pages. The admin does
  not use Leptos server functions: without WASM they answer a form with a redirect, which would lose the text of a refused save.
- **Headers:** a content security policy with no `unsafe-inline`: inline scripts carry the nonce; `wasm-unsafe-eval` for the WASM. Also
  no framing, `no-store` and no CORS. Every answer of the service has `nosniff`.

## Sign-in and rights

People sign in at `auth`, which gives their browser an access token (a JWT that lives ten minutes) in a cookie. This service
checks it with the public keys of `auth`, without a call for each request. It uses stored keys for at most 15 minutes after `auth`
last sent them.

- **Pages:** without a valid token a page sends the browser to `auth`, which refreshes the session or asks to sign in, and sends
  it back to the same address. An open page refreshes the session every five minutes.
- **Forms:** a form is never redirected. Without a valid token it comes back with the typed text and a link to sign in. A form over
  128 KiB only gets a page that says the session ended.
- **Cookies:** the service tries up to eight cookies with the name of the access token, because a page on a neighbouring sub-domain
  can add one. When hosted, the apps need a sub-domain that is used for nothing else, such as `sim.example.org`. It is the cookie
  domain of `auth`. Never use the main domain.
- **Rights**, from the token: `content.view` and `content.update` for the texts, `station_facts.view` and `station_facts.update`
  for the station, `releases.view` for reviewing and the releases, `revisions.view` for the revisions of the documents that the
  person may read. The preview shows texts and facts, so it needs `content.view` and `station_facts.view`, or the preview key.
- **Publishing and restoring** need `releases.publish` and `releases.restore`. Because they change the public site, this service also
  asks `auth` over gRPC at that moment. Without an answer, nothing is published or restored.
- **Users, roles, invitations and the audit log** belong to `auth`. Every page and action checks its own permission here first
  (`users.*`, `roles.*`, `invitations.*`, `audit.view`). Then `auth` checks it again and applies its rules: nobody gives or takes
  away a permission they do not hold, the last owner stays, and people change their own address and credentials only at `auth`. The
  page explains each refusal, and the form keeps the typed text.
- **No credentials pass through here.** An administrator makes a set-up link or an invitation; the person sets the credentials at
  `auth`. The link is shown once, in the answer to the form: never in an address, a log or a later page.
- **Types:** writing to `store` needs an `Editor`, a `Publisher` or a `Restorer`. In the admin, only a person with that right can
  become one.
- **Account events:** with `CMS_AMQP_URL`, a change of an account or of its credentials ends its older tokens within about a second.

`proto/` is a copy of the gRPC contract; `pnpm sync:upstream --check` in `e2e/` compares it.

## Feedback of visitors

Visitors send feedback from the landing page without an account. The service checks every field again, asks Cloudflare Turnstile
whether the sender is a robot, stores the entry and answers with a random code. Whoever has the code can read the state of the entry.

- **Inbox:** `/admin/feedback` needs `content.update` to read, to set a state and to write a note. Publishing, taking back and deleting
  need `releases.publish`, which this service asks `auth` at that moment. An entry can be published only when its sender agreed.
  The field "Code" finds an entry by its whole code; small letters and missing hyphens are fine.
- **Limits:** one place can try five times at once and then once every ten minutes. All places together can store 60 entries at once and
  then one every 30 seconds. The service handles 32 entries at the same moment, and each has 10 seconds to arrive.
- **Privacy:** the address of a visitor stays in memory, only as a hash with a random salt that is new every day. It is in no table
  and no log, and Cloudflare does not get it from this service. Only people with `releases.publish` see an e-mail address. An entry is
  deleted after twelve months.

## Behaviour

| Situation | What happens |
|---|---|
| Database not there at start | Retries a refused connection for 30 s, then exits with code 1. Nothing listens on the port until the migrations are done |
| Database goes away later | The process stays up: `/healthz` 200, `/readyz` 503. It recovers without a restart |
| The role may not create schemas | Works when it owns an empty or used schema `cms`; otherwise it creates the schema itself |
| Database hangs | `/readyz` and the content endpoints answer 503 after 2 s |
| `cms seed` on a cms with a draft or a release | Says so, changes nothing and exits with code 0; `cms import` exits with code 1 |
| `cms fresh` without a `yes`, with a draft that is not in the latest release, or after any error | Changes nothing and exits with code 1 |
| A statement changes or deletes a release | The database refuses it (trigger). Only `cms fresh` sets that aside, inside its transaction |
| `auth` is away | Open sessions continue for up to ten minutes, the life of a token. Publishing and restoring answer 503 after 2 s and change nothing. The pages for users, roles, invitations and the audit log say so after 2 s and offer to try again |
| `auth` is slow or stops answering while it sends a mail | Creating a user, a set-up link or an invitation waits up to 12 s, because `auth` sends the mail before it answers |
| RabbitMQ is away | One warning in the log; tried again every 5 s |
| Turnstile is away, slow (5 s) or refuses the key | Nothing is stored, sending answers 503, and the log has the reason. Published entries still show |
| GitHub is away or refuses | The release is stored and the page answers as always; the log has the error |
| SIGTERM or SIGINT | Finishes open requests for up to 5 s, then exits with code 0. A push is cut off; `cms push` repeats it |

Logs are one JSON object per line on stdout with `ts`, `level`, `service` and `msg`. This service makes an `X-Request-ID` for every
response and ignores an id in the request. The log lines of the request have it as `request_id`, and each call to `auth` sends it.

`/healthz` never asks the database. The OpenAPI contract lives in the private companion repo `platform`
(members only) and is authoritative.

## Tests

`cargo test` runs all Rust tests; those that need PostgreSQL, RabbitMQ or the contract are skipped when it is
missing. [SETUP.md](SETUP.md) has the commands, also without a Rust installation.

- Migrations run from the first schema, twice, next to tables of another service, which stay untouched.
- Every content rule has a failing example.
- Saves, publishes and restores run in parallel; the database refuses to change a release.
- The import gives release 1 with exactly the bytes of `seed/bundle.json`; two seeds at once make one release.
- A new start keeps the bytes of the latest release. A draft that differs, a save or a push at the same moment and a connection that
  dies half way leave everything as it was, and who reads meanwhile never waits.
- A database of version 1 is migrated and published without an edit, with the texts that somebody had changed.
- `/readyz` follows a database that goes away and comes back, and one that never answers.
- Sign-in against a small fake `auth`: every token of the contract's fixtures, missing keys, unknown key ids, the way to `auth`
  and back without a loop, and a right for each page and action. Also the check with `auth` before publishing, account events through
  a real RabbitMQ, and no token in the log.
- Every endpoint and status code of the OpenAPI contract is validated with a real response.
- The pages: who may open and send what, headers, escaping, a refused save that keeps the text, an outdated review, and lists with
  their filters, order and pages.
- Users, roles, matrix, invitations and audit log against a fake `auth`: the right for every page and action, the calls to `auth`,
  and every refusal in both languages with the typed values. A set-up link is in one answer and in no log line.
- Pushing against a small fake GitHub: no commit without a change, the exact bytes, conflicts, faults, refusals, two quick
  publishes, no key in any log line, and `cms push`.
- `e2e/` runs the real images of cms and `auth` in Chromium at three sizes: signing in and out, a refreshed session, a removed
  right, and every operation, also without JavaScript and by keyboard. axe checks every page in both themes, with high contrast too,
  and every page is measured with the largest text at 320 px. The editor for formatted text runs in WebKit too, and CI keeps pictures
  of it.
- With a mail server and RabbitMQ, `e2e/` also follows an invitation from the message to the first sign-in. A change of the matrix
  and a disabled account take effect at once.
- With `web` next to this repo, `e2e/` also publishes its content file: no commit without an edit, one commit after an edit.
- The real process serves, logs JSON without the DSN, and stops on SIGTERM.

A push to `main` takes about 5 minutes in CI (December 2026). One that changes only documents skips the images, the browser tests
and publishing; the Rust tests still run.

## Licence

Code: MIT ([LICENSE](LICENSE)). Docs: CC BY 4.0 ([LICENSE-docs](LICENSE-docs)). Third-party crates keep
their own licences (checked by `cargo deny`, see `deny.toml`). `public/` also holds the font Archivo (SIL Open Font License 1.1,
`public/archivo-OFL.txt`) and icons in `src/icons.rs` are from Lucide (ISC). The mark is made for this project
(`public/logo-*.provenance.json`).

Public repo. The service can be hosted: CI publishes the image of each green commit on `main` that changes more than documents as `ghcr.io/mrt3d-sim/cms`
(linux/amd64, tags `main` and the full commit SHA).
