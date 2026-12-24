# Builds the two KochuKunj Remote services. Run from the repository root:
#   docker build -f deploy/Dockerfile --target account -t ente-account .
#   docker build -f deploy/Dockerfile --target signal  -t ente-signal  .
#   docker build -f deploy/Dockerfile --target headless -t ente .   (agents host, controlled from the phone)
FROM rust:1 AS build
WORKDIR /src
COPY . .
RUN cargo build --release -p ente-account -p ente-signal -p ente-headless

FROM debian:stable-slim AS base
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 --create-home ente && mkdir /data && chown ente /data
USER ente
WORKDIR /data

FROM base AS account
COPY --from=build /src/target/release/ente-account /usr/local/bin/ente-account
ENV ENTE_ACCOUNT_BIND=0.0.0.0:8788 ENTE_ACCOUNT_DB=/data/account.db
EXPOSE 8788
HEALTHCHECK --interval=30s --timeout=3s CMD curl -fs http://127.0.0.1:8788/healthz || exit 1
CMD ["ente-account"]

FROM base AS signal
COPY --from=build /src/target/release/ente-signal /usr/local/bin/ente-signal
ENV ENTE_SIGNAL_BIND=0.0.0.0:8789
EXPOSE 8789
HEALTHCHECK --interval=30s --timeout=3s CMD curl -fs http://127.0.0.1:8789/healthz || exit 1
CMD ["ente-signal"]

# KochuKunj itself, without a window: run agents in a container and drive them from the phone app.
# Node is included because most agent CLIs are installed with npm.
FROM node:22-bookworm-slim AS headless
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl git && rm -rf /var/lib/apt/lists/* \
 && useradd --uid 10001 --create-home ente && mkdir /data && chown ente /data
COPY --from=build /src/target/release/ente /usr/local/bin/ente
USER ente
ENV ENTE_DATA_DIR=/data ENTE_BIND=127.0.0.1:8787
VOLUME /data
HEALTHCHECK --interval=30s --timeout=3s CMD ente status >/dev/null || exit 1
CMD ["ente", "serve"]
