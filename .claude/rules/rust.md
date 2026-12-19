# Rust rules

- Axum is the only web framework; Leptos renders the pages (islands, no server functions). Handlers stay thin; validation is pure functions without database or clock.
- Response shapes come from `../platform/contracts/cms/openapi.yaml`; change the contract in platform first. The gRPC client (tonic) comes from `proto/`, a copy of the contract of `auth`; its crates have the same versions as in `auth`. Every endpoint and status code is in the contract test.
- SQLx queries checked at run time, always `cms.<table>`. Never edit an applied migration; add a file.
- Standard library and present crates first. A new crate is pinned `=`, with only the features in use, and passes `cargo deny check`.
- No `unwrap` or `expect` outside tests, except where the message says why it cannot fail. No `unsafe`.
- Log with `tracing`: a fixed English message, values in their own fields (ADR 0012). Every 5xx logs its cause.
- Config from environment (names in `.env.example`); an invalid value stops the start, and the message names the variable, not the value.
- `cargo fmt` and `cargo clippy --locked --all-targets -- -D warnings` clean. Tests run against a real PostgreSQL, each in its own database.
