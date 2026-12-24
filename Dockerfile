FROM rust:1.100.1-alpine3.23 AS tools
RUN rustup target add wasm32-unknown-unknown && apk add --no-cache binaryen
# The same version as the crate in Cargo.toml: the two must match exactly.
RUN cargo install wasm-bindgen-cli --version 0.2.130 --locked
RUN cargo install cargo-chef --version 0.1.78 --locked
WORKDIR /src

# The list of dependencies. It stays the same when only our own code changes, and so do the layers made from it.
FROM tools AS recipe
COPY . .
RUN cargo chef prepare --recipe-path /recipe.json

FROM tools AS browser
COPY --from=recipe /recipe.json /
RUN cargo chef cook --recipe-path /recipe.json --locked --profile browser --target wasm32-unknown-unknown \
  --no-default-features --features hydrate
COPY Cargo.toml Cargo.lock build.rs ./
COPY i18n ./i18n
COPY seed/pages.json ./seed/
COPY src ./src
# Without `target`, the cache in CI keeps only the layer with the dependencies.
RUN cargo rustc --locked --lib --crate-type cdylib --profile browser --target wasm32-unknown-unknown \
    --no-default-features --features hydrate \
  && wasm-bindgen --target web --no-typescript --out-dir /site/pkg --out-name cms \
    target/wasm32-unknown-unknown/browser/cms.wasm \
  && wasm-opt -Oz --all-features /site/pkg/cms_bg.wasm -o /site/pkg/cms_bg.wasm \
  && rm -r target
COPY public /site/pkg
RUN gzip -k9 /site/pkg/*.wasm /site/pkg/*.js /site/pkg/*.css /site/pkg/*.svg

FROM tools AS server
COPY --from=recipe /recipe.json /
RUN cargo chef cook --recipe-path /recipe.json --locked --release
COPY Cargo.toml Cargo.lock build.rs ./
COPY proto ./proto
COPY migrations ./migrations
COPY i18n ./i18n
COPY seed ./seed
COPY src ./src
RUN cargo build --release --locked && mv target/release/cms /cms && rm -r target

FROM alpine:3.23.3
RUN adduser -D -H -u 10001 cms
COPY --from=server /cms /cms
COPY --from=browser /site /site
ENV CMS_SITE_DIR=/site
USER cms
EXPOSE 8082
ENTRYPOINT ["/cms"]
