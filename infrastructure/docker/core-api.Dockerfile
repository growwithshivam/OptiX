# syntax=docker/dockerfile:1
FROM rust:1-bookworm AS build
WORKDIR /src
COPY backend/database/migrations database/migrations
COPY backend/services/core-api services/core-api
WORKDIR /src/services/core-api
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/services/core-api/target \
    cargo build --release --locked && cp target/release/core-api /usr/local/bin/core-api

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* && useradd -r -u 10001 app
COPY --from=build /usr/local/bin/core-api /usr/local/bin/core-api
USER app
EXPOSE 8080
CMD ["core-api"]
