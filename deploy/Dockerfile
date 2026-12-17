FROM rust:1-slim-trixie AS build
RUN apt-get update && apt-get install -y --no-install-recommends gcc libc6-dev && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates/core crates/core
COPY crates/server crates/server
# 服务端镜像不需要编译客户端和 CLI，只保留清单让 workspace 能解析。
COPY crates/client/Cargo.toml crates/client/Cargo.toml
COPY crates/cli/Cargo.toml crates/cli/Cargo.toml
COPY crates/i18n/Cargo.toml crates/i18n/Cargo.toml
COPY crates/i18n-macro/Cargo.toml crates/i18n-macro/Cargo.toml
COPY crates/secret/Cargo.toml crates/secret/Cargo.toml
RUN for c in client cli; do mkdir -p crates/$c/src && echo 'fn main(){}' > crates/$c/src/main.rs; done; \
    for c in i18n i18n-macro secret; do mkdir -p crates/$c/src && touch crates/$c/src/lib.rs; done
RUN cargo build --release --locked -p finance-server

FROM debian:trixie-slim
RUN useradd --uid 10001 --no-create-home finance && mkdir -p /data /backups && chown finance /data /backups
COPY --from=build /src/target/release/finance-server /usr/local/bin/finance-server
USER finance
ENV DATA_DIR=/data BACKUP_DIR=/backups LISTEN=0.0.0.0:8080 ADMIN_LISTEN=0.0.0.0:8081
VOLUME ["/data", "/backups"]
EXPOSE 8080 8081
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s CMD ["finance-server", "healthcheck"]
ENTRYPOINT ["finance-server"]
CMD ["serve"]
