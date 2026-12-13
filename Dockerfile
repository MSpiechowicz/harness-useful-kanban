FROM oven/bun:1.4.2 AS web
WORKDIR /src
COPY package.json bun.lock ./
RUN bun install --frozen-lockfile
COPY web web
RUN bun run build

FROM rust:1.98.0-trixie AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY --from=web /src/web/dist web/dist
RUN cargo build --locked --release -p harness_useful_kanban

FROM debian:trixie-slim AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates git \
    && apt-get clean && find /var/lib/apt/lists -mindepth 1 -delete \
    && useradd --create-home --uid 10001 kanban \
    && install -d -m 0700 -o kanban -g kanban /data
ENV HARNESS_KANBAN_DATA_DIR=/data
USER kanban
ENTRYPOINT ["/usr/local/bin/harness-useful-kanban"]
CMD ["serve"]

FROM runtime AS board
COPY --from=build /src/target/release/harness-useful-kanban /usr/local/bin/
