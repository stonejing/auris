# Multi-stage Dockerfile for self-hosting Auris Cloud (sync server + web UI)
FROM node:22-slim AS web-builder
WORKDIR /src/web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
RUN npm run build

FROM rust:1-slim-bookworm AS rust-builder
WORKDIR /src
RUN apt-get update && apt-get install -y --no-install-recommends pkg-config libssl-dev cmake g++ && rm -rf /var/lib/apt/lists/*
COPY Cargo.toml Cargo.lock ./
COPY crates/ ./crates/
COPY src-tauri/ ./src-tauri/
COPY --from=web-builder /src/web/dist ./web/dist
RUN cargo build --release --locked -p auris-cloud

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=rust-builder /src/target/release/auris-cloud /usr/local/bin/auris-cloud
COPY --from=web-builder /src/web/dist /usr/share/auris/web

ENV AURIS_BIND=0.0.0.0:18097 \
    AURIS_MEDIA_DIR=/var/lib/auris/media \
    AURIS_WEB_DIR=/usr/share/auris/web

VOLUME ["/var/lib/auris/media"]
EXPOSE 18097

ENTRYPOINT ["auris-cloud"]
