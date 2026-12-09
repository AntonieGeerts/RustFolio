# RustFolio container image.
#
#   docker build -t rustfolio .
#   docker run -p 8080:8080 -v rustfolio-config:/var/lib/rustfolio \
#              -v rustfolio-uploads:/opt/rustfolio/web/wp-content/uploads rustfolio
#
# Or use docker-compose.yml (RustFolio + MariaDB). See README.md, "Docker".
#
# Layout inside the image:
#   /usr/local/bin/rustfolio               the server binary
#   /opt/rustfolio/web/                    web root (WordPress static assets, themes)
#   /opt/rustfolio/web/wp-content/uploads  media uploads            (volume)
#   /var/lib/rustfolio/                    wp-config.php + mail log (volume)
#
# Works with the classic builder and with BuildKit (no BuildKit-only syntax).

ARG RUST_VERSION=1
ARG DEBIAN_RELEASE=trixie

# ---------------------------------------------------------------------------
FROM rust:${RUST_VERSION}-${DEBIAN_RELEASE} AS builder
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo build --release --locked -p rustfolio \
 && install -D -m 0755 target/release/rustfolio /out/rustfolio \
 && rm -rf target

# ---------------------------------------------------------------------------
FROM debian:${DEBIAN_RELEASE}-slim

ARG VERSION=0.0.1
LABEL org.opencontainers.image.title="RustFolio" \
      org.opencontainers.image.description="A WordPress-compatible CMS written in Rust (WordPress 7.1.5 re-implementation)" \
      org.opencontainers.image.version="${VERSION}" \
      org.opencontainers.image.source="https://github.com/AntonieGeerts/RustFolio" \
      org.opencontainers.image.licenses="GPL-2.0-or-later"

# ca-certificates: outgoing HTTPS (oEmbed, SMTP over TLS); tini: PID 1 (signals, zombies).
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates tini \
 && rm -rf /var/lib/apt/lists/* \
 && groupadd --system --gid 10001 rustfolio \
 && useradd --system --uid 10001 --gid rustfolio --home-dir /var/lib/rustfolio --no-create-home \
            --shell /usr/sbin/nologin rustfolio

COPY --from=builder /out/rustfolio /usr/local/bin/rustfolio
COPY web /opt/rustfolio/web
COPY packaging/docker/wp-config-docker.php /opt/rustfolio/wp-config-docker.php

# The web root stays read-only for the server; only the two volumes are writable.
# Undeliverable mail is logged next to the web root (/opt/rustfolio/rustfolio-mail.log):
# point that at the persistent volume.
RUN rm -f /opt/rustfolio/web/wp-config.php \
 && mkdir -p /var/lib/rustfolio /opt/rustfolio/web/wp-content/uploads \
 && chown rustfolio:rustfolio /var/lib/rustfolio /opt/rustfolio/web/wp-content/uploads \
 && chmod 0750 /var/lib/rustfolio \
 && ln -s /var/lib/rustfolio/rustfolio-mail.log /opt/rustfolio/rustfolio-mail.log

ENV RUSTFOLIO_LISTEN=0.0.0.0:8080 \
    RUSTFOLIO_WEB_ROOT=/opt/rustfolio/web \
    RUSTFOLIO_CONFIG=/var/lib/rustfolio/wp-config.php \
    RUST_LOG=info \
    NO_COLOR=1

VOLUME ["/var/lib/rustfolio", "/opt/rustfolio/web/wp-content/uploads"]
EXPOSE 8080
USER rustfolio
WORKDIR /opt/rustfolio

HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 \
  CMD ["bash", "-c", "exec 3<>/dev/tcp/127.0.0.1/8080 && printf 'GET /robots.txt HTTP/1.0\\r\\nHost: localhost\\r\\n\\r\\n' >&3 && head -c 12 <&3 | grep -q ' [23]0'"]

ENTRYPOINT ["/usr/bin/tini", "--"]
CMD ["/usr/local/bin/rustfolio"]
