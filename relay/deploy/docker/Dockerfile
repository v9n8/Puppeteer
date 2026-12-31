# syntax=docker/dockerfile:1
# One-command relay (docker-compose.yml, docs/user/remote-relay.md). Build context = the repo root;
# Dockerfile.dockerignore next to this file limits it to what the stages copy.

# Same Rust as rust-toolchain.toml. That file is not read here: the relay stage copies relay/ only.
ARG RUST_VERSION=1.99.1
ARG NODE_VERSION=22

# Static musl binary. Alpine's Rust targets musl natively on amd64 and arm64, so no cross
# target is needed (the README's x86_64-only recipe would not fit an arm64 VPS).
FROM rust:${RUST_VERSION}-alpine AS relay-build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY relay/Cargo.toml relay/Cargo.lock ./
COPY relay/src ./src
RUN cargo build --release --locked

# Final relay image: the binary only, run as a non-root user.
FROM scratch AS relay
COPY --from=relay-build /src/target/release/puppeteer-relay /puppeteer-relay
USER 65532:65532
EXPOSE 8787
ENTRYPOINT ["/puppeteer-relay"]

# The phone page, built the same way as CI's frontend job (Node 22, frozen lockfile, build:vite).
# Only tauri.conf.json is needed from src-tauri/: vite.config.ts reads it while loading.
FROM node:${NODE_VERSION}-bookworm-slim AS controller-build
ENV COREPACK_ENABLE_DOWNLOAD_PROMPT=0
# pnpm version comes from package.json "packageManager".
RUN corepack enable
WORKDIR /app
COPY package.json pnpm-lock.yaml ./
RUN pnpm install --frozen-lockfile
COPY index.html controller.html vite.config.ts tsconfig.json tsconfig.node.json ./
COPY src ./src
COPY public ./public
COPY scripts ./scripts
COPY src-tauri/tauri.conf.json ./src-tauri/tauri.conf.json
RUN pnpm build:vite

# Caddy with the built dist/ baked in, so an upgrade swaps the page atomically.
# The Caddyfile is mounted by docker-compose.yml.
FROM caddy:2-alpine AS web
COPY --from=controller-build /app/dist /srv
