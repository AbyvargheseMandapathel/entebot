# Builds the two KochuKunj Remote services. Run from the repository root:
#   docker build -f deploy/Dockerfile --target account -t kochukunj-account .
#   docker build -f deploy/Dockerfile --target signal  -t kochukunj-signal  .
#   docker build -f deploy/Dockerfile --target headless -t kochukunj .   (agents host, controlled from the phone)
FROM rust:1 AS build
WORKDIR /src
COPY . .
RUN cargo build --release -p kochukunj-account -p kochukunj-signal -p kochukunj-headless

FROM debian:stable-slim AS base
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 --create-home kochukunj && mkdir /data && chown kochukunj /data
USER kochukunj
WORKDIR /data

FROM base AS account
COPY --from=build /src/target/release/kochukunj-account /usr/local/bin/kochukunj-account
ENV KOCHUKUNJ_ACCOUNT_BIND=0.0.0.0:8788 KOCHUKUNJ_ACCOUNT_DB=/data/account.db
EXPOSE 8788
HEALTHCHECK --interval=30s --timeout=3s CMD curl -fs http://127.0.0.1:8788/healthz || exit 1
CMD ["kochukunj-account"]

FROM base AS signal
COPY --from=build /src/target/release/kochukunj-signal /usr/local/bin/kochukunj-signal
ENV KOCHUKUNJ_SIGNAL_BIND=0.0.0.0:8789
EXPOSE 8789
HEALTHCHECK --interval=30s --timeout=3s CMD curl -fs http://127.0.0.1:8789/healthz || exit 1
CMD ["kochukunj-signal"]

# KochuKunj itself, without a window: run agents in a container and drive them from the phone app.
# Node is included because most agent CLIs are installed with npm.
FROM node:22-bookworm-slim AS headless
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl git && rm -rf /var/lib/apt/lists/* \
 && useradd --uid 10001 --create-home kochukunj && mkdir /data && chown kochukunj /data
COPY --from=build /src/target/release/kochukunj /usr/local/bin/kochukunj
USER kochukunj
ENV KOCHUKUNJ_DATA_DIR=/data KOCHUKUNJ_BIND=127.0.0.1:8787
VOLUME /data
HEALTHCHECK --interval=30s --timeout=3s CMD kochukunj status >/dev/null || exit 1
CMD ["kochukunj", "serve"]
