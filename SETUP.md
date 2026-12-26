# Setup (MacBook, this repo only)

> Concept/demo — not an official MRT Jakarta product. All operational data is simulated.

No access to `platform`? The README's Run it steps are enough.

## 1. Prerequisites

1. [Homebrew](https://brew.sh), then Docker Desktop: `brew install --cask docker-desktop`. Open it once.
2. Clone this repo: `git clone https://github.com/mrt3d-sim/cms.git && cd cms`. Optional, members only:
   clone the private companion repo `platform` next to it (contract, compose stack, check-secrets).
3. Rust, only if you want to work without containers (section 3 shows the way without it):

   ```bash
   brew install rustup
   export PATH="$(brew --prefix rustup)/bin:$PATH"   # add this line to ~/.zshrc
   rustup toolchain install                          # reads rust-toolchain.toml
   ```

## 2. Run from source

Start a throwaway PostgreSQL on a free port, then the service:

```bash
docker run -d --name cms-testdb -p 127.0.0.1:55434:5432 -e POSTGRES_HOST_AUTH_METHOD=trust \
  -e POSTGRES_USER=mrt3d -e POSTGRES_DB=mrt3d postgres:18.1-alpine
CMS_POSTGRES_DSN='postgres://mrt3d@127.0.0.1:55434/mrt3d?sslmode=disable' cargo run
curl localhost:8082/readyz        # in a second terminal
```

The admin interface at <http://localhost:8082/admin> also needs its files in `target/site/pkg`. Without them the pages work but
have no style. Run this once, and again after a change in `public/`, `src/islands.rs`, `src/islands/` or the code they use:

```bash
cargo install wasm-bindgen-cli --version 0.2.130 --locked     # the same version as in Cargo.toml
rm -rf target/site && mkdir -p target/site && cp -r public target/site/pkg
cargo rustc --locked --lib --crate-type cdylib --profile browser --target wasm32-unknown-unknown \
  --no-default-features --features hydrate
wasm-bindgen --target web --no-typescript --out-dir target/site/pkg --out-name cms \
  target/wasm32-unknown-unknown/browser/cms.wasm
```

Fill it with the sample content (same DSN; with content in it already, it changes nothing). The content of today's landing page
is `../web/src/content/bundle.json`; take that one if this cms will push to `web`:

```bash
CMS_POSTGRES_DSN='postgres://mrt3d@127.0.0.1:55434/mrt3d?sslmode=disable' cargo run -- seed < seed/bundle.json
curl localhost:8082/api/v1/releases/latest
```

In the compose stack of `platform`, `make up` does this with the file of `web`.

To sign in, you need the service [auth](https://github.com/mrt3d-sim/auth) on ports 8083 and 9083. Start it from its image, with
the same database:

```bash
docker run -d --name cms-auth -p 127.0.0.1:8083:8083 -p 127.0.0.1:9083:9083 -e AUTH_DEV_MODE=true \
  -e AUTH_POSTGRES_DSN='postgres://mrt3d@host.docker.internal:55434/mrt3d?sslmode=disable' auth
docker exec -it cms-auth /auth user create --login me --role owner     # asks for at least 15 characters
```

The compose stack of `platform` already runs it: `docker compose exec auth /auth user create --login me --role owner`.

On a database server shared with other services, the database role of the cms only needs its own schema:
`CREATE SCHEMA cms AUTHORIZATION mrt3d_cms`. Its RabbitMQ user needs configure and read on `^(mrt3d\.auth|amq\.gen-.*)$`, and write on
`^amq\.gen-.*$`.

When hosted, give the apps a sub-domain that is used for nothing else, and make it the cookie domain of `auth`. Otherwise, another
page below the same domain could add cookies to the requests of the admin. Put the admin directly below that domain: its script
takes the host name without the first part as the domain of the cookie with language, theme and accessibility choices.

`AUTH_DEV_MODE` lets `auth` make its own signing key. Use it only on your own machine.

The variables are read from the process environment only; nothing loads `.env` by itself. To use one:
`cp .env.example .env`, fill it in (never commit it), then `set -a; . ./.env; set +a`.

## 3. Test

| Variable | Effect |
|---|---|
| `CMS_TEST_POSTGRES_DSN` | PostgreSQL server for the integration tests; each test creates and drops its own database `cms_test_*` |
| `CMS_TEST_AMQP_URL` | RabbitMQ for the test of the account events |
| `CMS_REQUIRE_INFRA=1` | fail instead of skip when one of the two above is unset |
| `CMS_REQUIRE_PLATFORM=1` | fail instead of skip when `../platform` (contract) is missing |
| `CMS_REQUIRE_WEB=1` | end-to-end tests: fail instead of skip when `../web` (content file) is missing |
| `CMS_IMAGE`, `AUTH_IMAGE`, `CMS_E2E_NAME` | end-to-end tests: other images than `cms` and `auth`, and another prefix than `cms-e2e` for the containers |
| `CMS_E2E_PORT` | end-to-end tests: the first of their ports, default 18200 |

With Rust, the database of section 2 and a broker
(`docker run -d --name cms-testmq -p 127.0.0.1:55673:5672 rabbitmq:4.2.1-management-alpine`):

```bash
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo clippy --locked --lib --target wasm32-unknown-unknown --no-default-features --features hydrate -- -D warnings
CMS_TEST_POSTGRES_DSN='postgres://mrt3d@127.0.0.1:55434/mrt3d?sslmode=disable' \
CMS_TEST_AMQP_URL=amqp://127.0.0.1:55673/ CMS_REQUIRE_INFRA=1 cargo test --locked
```

Without Rust, in the official image (the two volumes keep downloads and build output between runs; the
parent folder is mounted so that the contract test finds `../platform`):

```bash
docker run --rm --network container:cms-testdb -v "$(dirname "$PWD")":/w -w "/w/$(basename "$PWD")" \
  -v cms-cargo:/usr/local/cargo/registry -v cms-target:/target -e CARGO_TARGET_DIR=/target \
  -e CMS_TEST_POSTGRES_DSN='postgres://mrt3d@127.0.0.1:5432/mrt3d?sslmode=disable' \
  -e CMS_TEST_AMQP_URL=amqp://host.docker.internal:55673/ -e CMS_REQUIRE_INFRA=1 rust:1.100.1 \
  sh -c 'cargo fmt --check && cargo clippy --locked --all-targets -- -D warnings && cargo test --locked'
```

Licences and advisories, also before every push: `brew install cargo-audit cargo-deny`, then `cargo audit` and `cargo deny check`. CI runs
`cargo deny check` too.

The end-to-end tests of the admin interface need Docker, Node 24 or newer and pnpm. They start PostgreSQL, RabbitMQ, a mail server
(Mailpit) and the services on ports from 18200, and remove them afterwards. They test the images `cms` and `auth`, so build those first:

```bash
docker build -t cms . && docker build -t auth ../auth
cd e2e && pnpm install && pnpm exec playwright install chromium webkit
pnpm typecheck && pnpm e2e
pnpm sync:upstream --check     # tokens.css, a11y.css, a11y.js, the gRPC contract and the mark are those of platform and assets
```

The CI of `auth` publishes an image of each green commit that changes more than documents, `ghcr.io/mrt3d-sim/auth:<commit>`, for
amd64 only. An amd64 machine can pull it instead of building: `AUTH_IMAGE=ghcr.io/mrt3d-sim/auth:<commit> pnpm e2e`. On Apple
silicon, build it. `.github/workflows/ci.yml` names the commit that CI uses.

On Linux a test can stop with `ERR_NETWORK_CHANGED`: new container interfaces disturb Chrome. CI avoids it with
`sudo sysctl -w net.ipv6.conf.default.disable_ipv6=1`.

Clean up: `docker rm -f -v cms-testdb cms-testmq cms-auth && docker volume rm cms-cargo cms-target`.

## 4. Push releases to `web` (owner only)

Without a key everything works, and a `web` container with `CMS_URL` still shows each new release. Only the commit to the `web`
repo is missing. To let the cms make it:

1. On GitHub: Settings, Developer settings, Personal access tokens, Fine-grained tokens. Resource owner `mrt3d-sim`, only the
   repository `web`, permission Contents: Read and write, with an end date.
2. Put it in the untracked `.env` as `CMS_GITHUB_KEY` (for the compose stack in the `.env` of `platform`) and start the cms again.
3. `cargo run -- push` (image: `/cms push`) sends the latest release at once. Use it also after a push that failed. A release from
   before version 2 of the bundle is refused, because `web` cannot read it: publish once in the admin first.

## 5. Open the feedback form

Without keys the form of the landing page is closed, and everything else works. To try it on this Mac, use the public test keys of
Cloudflare, which let everybody pass: `CMS_TURNSTILE_SITE_KEY=1x00000000000000000000AA` and
`CMS_TURNSTILE_KEY=1x0000000000000000000000000000000AA`. Never set these on a server.

For the hosted stack (owner only): in the Cloudflare dashboard, add a Turnstile widget with the domain of the landing page as its only
hostname, and put both keys in the untracked `deploy/.env.prod` of `platform`.

## 6. Before each commit (members)

```bash
bash ../platform/scripts/check-secrets.sh .
```
