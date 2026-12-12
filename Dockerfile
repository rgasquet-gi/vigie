# SPDX-License-Identifier: Apache-2.0
# --- Compilation ---------------------------------------------------------------
FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src src
COPY templates templates
COPY migrations migrations
RUN cargo build --release --locked

# --- Image d'exécution ----------------------------------------------------------
# Distroless : glibc et certificats, sans shell ni gestionnaire de paquets.
# Surface d'attaque minimale ; reconstruite régulièrement avec les correctifs Debian.
FROM gcr.io/distroless/cc-debian12
LABEL org.opencontainers.image.source="https://github.com/rgasquet-gi/vigie" \
      org.opencontainers.image.licenses="Apache-2.0"
WORKDIR /app
COPY --from=build /src/target/release/vigie /usr/local/bin/vigie
COPY static static
ENV BIND_ADDR=0.0.0.0:8080 \
    STATIC_DIR=/app/static \
    RUST_LOG=vigie=info,tower_http=info
# Non root, groupe 0 : compatible avec l'UID arbitraire d'OpenShift.
USER 10001:0
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --retries=3 CMD ["/usr/local/bin/vigie", "healthcheck"]
ENTRYPOINT ["/usr/local/bin/vigie"]
