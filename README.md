# cms

Content service of MRT3D Sim, in Rust: it will hold the texts and station facts of the landing page.

> **Concept/demo — not an official MRT Jakarta product; data simulated.**
> Konsep/demo — bukan produk resmi MRT Jakarta; data disimulasikan.

## What it is

MRT3D Sim is a concept demo of a 3D simulation of an MRT Jakarta station (Bundaran HI). This repo is
one small Rust service (Axum, SQLx, PostgreSQL) next to it. The plan: edit the landing page texts in
Indonesian and English, check them, and publish them as a release.

**This is a portfolio service.** For one page and one editor, a git-based CMS would be the pragmatic
choice. This one exists to show a contract-first Rust service.

How it fits:

- Publishing will commit one content file to the [web](https://github.com/mrt3d-sim/web) repo. `web`
  never calls this service, so the landing page builds and runs without it.
- It shares a PostgreSQL database with the [api](https://github.com/mrt3d-sim/api), but keeps everything,
  including its migration table, in its own schema `cms`.
- It has nothing to do with the live simulation.

## Status

Milestone M1, the skeleton. There is **no content yet**.

| Works now | Not there yet |
|---|---|
| `GET /healthz`, `GET /readyz` | Content, drafts, releases and the delivery API `/api/v1/*` (M2) |
| Migrations at start, in schema `cms` | Sign-in (M3) |
| JSON logs, clean stop on SIGTERM | Admin interface (M4) |
| Container image, tests, CI | Publishing to `web` (M6) |

## Run it

Needs only Docker; Rust is not required.

```bash
git clone https://github.com/mrt3d-sim/cms.git && cd cms
docker build -t cms .
docker network create cms-demo
docker run -d --name cms-demo-db --network cms-demo -e POSTGRES_HOST_AUTH_METHOD=trust \
  -e POSTGRES_USER=mrt3d -e POSTGRES_DB=mrt3d postgres:18.1-alpine
docker run -d --name cms-demo --network cms-demo -p 127.0.0.1:8082:8082 \
  -e CMS_POSTGRES_DSN='postgres://mrt3d@cms-demo-db:5432/mrt3d?sslmode=disable' cms
curl localhost:8082/readyz        # {"checks":{"postgres":"ok"},"status":"ready"}
docker logs cms-demo
```

The first `curl` can fail for a few seconds while PostgreSQL starts. Clean up:

```bash
docker rm -f -v cms-demo cms-demo-db && docker network rm cms-demo
```

The full stack (simulator, api, web and the others) starts with `make up` in the private companion repo
`platform` (members only).

## Configuration

| Variable | Default | Meaning |
|---|---|---|
| `CMS_POSTGRES_DSN` | none, required | PostgreSQL URL. Never logged; an invalid value is reported without the value |
| `CMS_ADDR` | `0.0.0.0:8082` | IP address and port to listen on |

A missing or invalid value stops the process with exit code 1 and one log line that names the variable.

## Behaviour

| Situation | What happens |
|---|---|
| Database not there at start | Retries a refused connection for 30 s, then exits with code 1. Nothing listens on the port until the migrations are done |
| Database goes away later | The process stays up: `/healthz` 200, `/readyz` 503. It recovers without a restart |
| Database hangs | `/readyz` answers 503 after 2 s |
| SIGTERM or SIGINT | Finishes open requests for up to 5 s, then exits with code 0 |

`/healthz` never asks the database. The OpenAPI contract lives in the private companion repo `platform`
(members only) and is authoritative.

## Tests

`cargo test` runs everything; tests that need PostgreSQL or the contract are skipped when those are
missing. [SETUP.md](SETUP.md) has the commands, also without a Rust installation.

- Migrations run twice next to tables of another service, which stay untouched.
- `/readyz` follows a database that goes away and comes back, and one that never answers.
- Real responses are validated against the OpenAPI contract.
- The real process serves, logs JSON without the DSN, and stops on SIGTERM.

## Licence

Code: MIT ([LICENSE](LICENSE)). Docs: CC BY 4.0 ([LICENSE-docs](LICENSE-docs)). Third-party crates keep
their own licences (checked by `cargo deny`, see `deny.toml`). Public repo; no deploy, no hosting.
