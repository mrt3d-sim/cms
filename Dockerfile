FROM rust:1.100.1-alpine3.23 AS build
RUN rustup target add wasm32-unknown-unknown && apk add --no-cache binaryen
# The same version as the crate in Cargo.toml: the two must match exactly.
RUN cargo install wasm-bindgen-cli --version 0.2.130 --locked
WORKDIR /src
COPY Cargo.toml Cargo.lock build.rs ./
COPY proto ./proto
# Dependencies only, so a source change does not compile them again.
RUN mkdir -p src migrations && echo 'fn main() {}' > src/main.rs && touch src/lib.rs \
  && cargo build --release --locked \
  && cargo rustc --locked --lib --crate-type cdylib --profile browser --target wasm32-unknown-unknown \
    --no-default-features --features hydrate \
  && rm -r src
COPY migrations ./migrations
COPY i18n ./i18n
COPY seed ./seed
COPY src ./src
COPY public /site/pkg
# The copied files can be older than the placeholder build; touch makes cargo see them as new.
RUN touch src/main.rs src/lib.rs \
  && cargo build --release --locked \
  && cargo rustc --locked --lib --crate-type cdylib --profile browser --target wasm32-unknown-unknown \
    --no-default-features --features hydrate \
  && wasm-bindgen --target web --no-typescript --out-dir /site/pkg --out-name cms \
    target/wasm32-unknown-unknown/browser/cms.wasm \
  && wasm-opt -Oz --all-features /site/pkg/cms_bg.wasm -o /site/pkg/cms_bg.wasm \
  && gzip -k9 /site/pkg/*.wasm /site/pkg/*.js /site/pkg/*.css /site/pkg/*.svg

FROM alpine:3.23.3
RUN adduser -D -H -u 10001 cms
COPY --from=build /src/target/release/cms /cms
COPY --from=build /site /site
ENV CMS_SITE_DIR=/site
USER cms
EXPOSE 8082
ENTRYPOINT ["/cms"]
