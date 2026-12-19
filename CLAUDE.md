# cms

> Concept/demo — not an official MRT Jakarta product; data simulated.

## Purpose

Content service for the landing page texts and station facts (ADR 0011). Publishing will commit a content bundle to the `web` repo; `web` never calls this service. It takes no part in the live simulation. A portfolio service: a git-based CMS would be the pragmatic choice for one page.

## Stack

- Rust, one crate, one binary: Axum, SQLx, PostgreSQL. Rust is allowed only in this repo (NFR-16).
- Exact crate versions in `Cargo.toml`, committed `Cargo.lock`, toolchain in `rust-toolchain.toml`. The Rust version also stands in `Dockerfile` and `SETUP.md`; change them together.

## Commands

Status: M1 (CMS-01): health endpoints and migrations, no content yet.

- `cargo run` — run on port 8082; needs `CMS_POSTGRES_DSN`
- `cargo fmt --check` and `cargo clippy --locked --all-targets -- -D warnings` — lint
- `cargo test --locked` — tests; `CMS_TEST_POSTGRES_DSN`, `CMS_REQUIRE_INFRA`, `CMS_REQUIRE_PLATFORM` are in SETUP.md, with a way to run all of this in a container when Rust is not installed
- `cargo deny check` — advisories and licences
- `docker build -t cms .` — image
- `bash ../platform/scripts/check-secrets.sh .` — run before every commit

Full stack: `make up` from `../platform`.

## Contracts

- The delivery API is `../platform/contracts/cms/openapi.yaml`, in the private companion repo `platform` (members only). Never edit it here and never invent a field; change it in `platform` first, then here.
- `tests/service.rs` validates real responses against it. Every new endpoint and status code joins that test.

Platform docs (same private repo): `docs/PRD.md`, `docs/ARCHITECTURE.md`, `docs/decisions/0011-rust-cms.md`.

## Rules

- No credentials in any file, prompt, commit or log. `.env` is untracked; `.env.example` has names only. Never log the DSN, and keep `Config` without `Debug`.
- The database is shared with the Go api. Everything here lives in schema `cms`: write `cms.<table>` in every migration and query, never an unqualified name.
- Never edit an applied migration; add a new file to `migrations/`.
- Use SQLx queries checked at run time (`sqlx::query`), not the macros that need a database while compiling: check-secrets.sh rejects the name of the variable they use.
- `/healthz` never asks the database; `/readyz` always answers within about 2 s.
- No internal MRT hosts or databases. Station facts only from public MRT Jakarta sites, each with its source.
- Any UI or doc surface shows: "Concept/demo — not an official MRT Jakarta product; data simulated."
- Actions in CI are pinned by commit SHA with a version comment.
- Conventional Commits (`feat(scope):`, `fix:`, `chore:`, `docs:`), subject under 72 characters, one logical change per commit, no `Co-Authored-By`.
- Public repo; no deploy, no hosting.

## Requirements

Owned (PRD `CMS-*`); only CMS-01 is done:

- CMS-01 service on port 8082 with `/healthz` and `/readyz`; migrations at start in schema `cms` (M1)
- CMS-02 delivery API and bundle follow the contract (M2)
- CMS-03 drafts with optimistic locking; a stored revision for every save (M2)
- CMS-04 publishing checks every text and every fact (M2)
- CMS-05 immutable releases of the whole site; restore an old one as a new one (M2)
- CMS-06 import of today's `web` content as release 1 (M2)
- CMS-07 sign-in with server-side sessions; only `owner` publishes or restores; limited attempts (M3)
- CMS-08 admin interface: both languages side by side, errors at the field, release diff and restore (M4)
- CMS-09 the admin follows the shared design, with the disclaimer on every view (M4)
- CMS-10 publishing commits the bundle to `web`; without a GitHub key it only stores the release (M6)

Applicable NFRs: NFR-09 (Indonesian and English), NFR-10 (disclaimer), NFR-12 (data provenance), NFR-13 (no credentials), NFR-14 (public, no hosting), NFR-15 (contract-first), NFR-16 (Rust only here), NFR-17 (runs standalone), NFR-18 (CI: lint, tests, check-secrets).
