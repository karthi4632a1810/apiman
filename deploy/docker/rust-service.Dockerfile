FROM rust:1.85-bookworm AS builder
WORKDIR /app
COPY Cargo.toml ./
COPY apps ./apps
COPY crates ./crates
ARG PACKAGE
ARG BINARY
RUN cargo build --release -p ${PACKAGE} && cp target/release/${BINARY} /tmp/apiman-service
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=builder /tmp/apiman-service /usr/local/bin/apiman-service
EXPOSE 8080 8081
ENTRYPOINT ["/usr/local/bin/apiman-service"]
