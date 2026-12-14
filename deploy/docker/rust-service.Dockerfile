FROM rust:1.85-bookworm AS builder
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY apps ./apps
COPY crates ./crates
COPY database/migrations ./database/migrations
ARG PACKAGE
ARG BINARY
RUN cargo build --locked --release -p ${PACKAGE} && cp target/release/${BINARY} /tmp/apiman-service
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl && rm -rf /var/lib/apt/lists/*
COPY --from=builder /tmp/apiman-service /usr/local/bin/apiman-service
USER 10001:10001
ENTRYPOINT ["/usr/local/bin/apiman-service"]
