# SPDX-License-Identifier: Apache-2.0
# --- Compilation : binaire statique (musl) ---------------------------------------
FROM rust:1-bookworm AS build
WORKDIR /src
# Cible musl de l'architecture de construction (x86_64 ou aarch64). musl-gcc
# compile le code C de ring (TLS des connexions SMTP sortantes).
RUN apt-get update && apt-get install -y --no-install-recommends musl-tools \
 && rm -rf /var/lib/apt/lists/* \
 && rustup target add "$(uname -m)-unknown-linux-musl"
ENV CC_x86_64_unknown_linux_musl=musl-gcc \
    CC_aarch64_unknown_linux_musl=musl-gcc
COPY Cargo.toml Cargo.lock ./
COPY src src
COPY templates templates
COPY migrations migrations
COPY locales locales
COPY assets assets
RUN cargo build --release --locked --target "$(uname -m)-unknown-linux-musl" \
 && cp "target/$(uname -m)-unknown-linux-musl/release/vigie" /vigie

# --- Image d'exécution ----------------------------------------------------------
# distroless/static : ni glibc, ni OpenSSL, ni shell, ni gestionnaire de paquets.
# Le binaire étant statique, l'image ne contient presque plus rien à corriger.
FROM gcr.io/distroless/static-debian12
LABEL org.opencontainers.image.source="https://github.com/rgasquet-gi/vigie" \
      org.opencontainers.image.licenses="Apache-2.0"
WORKDIR /app
COPY --from=build /vigie /usr/local/bin/vigie
COPY static static
ENV BIND_ADDR=0.0.0.0:8080 \
    STATIC_DIR=/app/static \
    RUST_LOG=vigie=info,tower_http=info
# Non root, groupe 0 : compatible avec l'UID arbitraire d'OpenShift.
USER 10001:0
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --retries=3 CMD ["/usr/local/bin/vigie", "healthcheck"]
ENTRYPOINT ["/usr/local/bin/vigie"]
