# SPDX-License-Identifier: Apache-2.0
# --- Compilation ---------------------------------------------------------------
FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src src
COPY templates templates
COPY migrations migrations
RUN cargo build --release --locked

# --- Image d'exécution -------------------------------------------------------
FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 --no-create-home vigie
LABEL org.opencontainers.image.source="https://github.com/rgasquet-gi/vigie" \
      org.opencontainers.image.licenses="Apache-2.0"
WORKDIR /app
COPY --from=build /src/target/release/vigie /usr/local/bin/vigie
COPY static static
ENV BIND_ADDR=0.0.0.0:8080 \
    STATIC_DIR=/app/static \
    RUST_LOG=vigie=info,tower_http=info
USER 10001:0
EXPOSE 8080
CMD ["vigie"]
