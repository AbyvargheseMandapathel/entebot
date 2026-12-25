# Builds the KochuKunj Remote services and the hosting service. Run from the repository root:
#   docker build -f deploy/Dockerfile --target account -t kochukunj-account .
#   docker build -f deploy/Dockerfile --target signal  -t kochukunj-signal  .
#   docker build -f deploy/Dockerfile --target headless -t kochukunj .   (agents host, controlled from the phone)
#   docker build -f deploy/Dockerfile --target hosting -t kochukunj-hosting .   (one container per customer, see deploy/hosting)
# Built and run on the same Debian release: a program built on a newer one does not start on an older one.
FROM rust:1-trixie AS build
WORKDIR /src
COPY . .
# On a small machine: --build-arg CARGO_BUILD_JOBS=2
ARG CARGO_BUILD_JOBS=default
ENV CARGO_BUILD_JOBS=$CARGO_BUILD_JOBS
RUN cargo build --release -p kochukunj-account -p kochukunj-signal -p kochukunj-headless -p kochukunj-hosting

FROM debian:trixie-slim AS base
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

# Rents out KochuKunj servers, one container each. It drives the machine's Docker through its socket, which is as
# powerful as root on that machine, so it runs as root and should be on a machine of its own.
FROM base AS hosting
COPY --from=docker:cli /usr/local/bin/docker /usr/local/bin/docker
COPY --from=build /src/target/release/kochukunj-hosting /usr/local/bin/kochukunj-hosting
USER root
ENV KOCHUKUNJ_HOSTING_BIND=0.0.0.0:8790 KOCHUKUNJ_HOSTING_DB=/data/hosting.db
EXPOSE 8790
HEALTHCHECK --interval=30s --timeout=3s CMD curl -fs http://127.0.0.1:8790/healthz || exit 1
CMD ["kochukunj-hosting"]

# KochuKunj itself, without a window: run agents in a container and drive them from the phone app.
# Node is included because most agent CLIs are installed with npm.
FROM node:22-trixie-slim AS headless
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl git && rm -rf /var/lib/apt/lists/* \
 && useradd --uid 10001 --create-home kochukunj && mkdir -p /data/home && chown -R kochukunj /data
COPY --from=build /src/target/release/kochukunj /usr/local/bin/kochukunj
USER kochukunj
ENV KOCHUKUNJ_DATA_DIR=/data KOCHUKUNJ_BIND=127.0.0.1:8787
VOLUME /data
HEALTHCHECK --interval=30s --timeout=3s CMD kochukunj status >/dev/null || exit 1
CMD ["kochukunj", "serve"]
