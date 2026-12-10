FROM rust:1.97-slim AS builder

WORKDIR /app
COPY Cargo.toml Cargo.lock build.rs ./
COPY data/lexicon/ ./data/lexicon/
COPY src/ ./src/
RUN cargo build --release --bin arkib-server

FROM debian:bookworm-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    curl \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY --from=builder /app/target/release/arkib-server /usr/local/bin/arkib-server
COPY config/settings.json ./config/settings.json
COPY config/librechat/royal-theme.css ./config/librechat/royal-theme.css
COPY config/librechat/admin-embed.js ./config/librechat/admin-embed.js
COPY data/lexicon/ ./data/lexicon/

ENV ARKIB_HOST=0.0.0.0 \
    ARKIB_PORT=8005

EXPOSE 8005

HEALTHCHECK --interval=30s --timeout=5s --start-period=5s --retries=3 \
  CMD curl -fsS http://127.0.0.1:8005/health || exit 1

CMD ["arkib-server"]
