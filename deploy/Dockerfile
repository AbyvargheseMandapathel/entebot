# Builds the two Ente Remote services. Run from the repository root:
#   docker build -f deploy/Dockerfile --target account -t ente-account .
#   docker build -f deploy/Dockerfile --target signal  -t ente-signal  .
FROM rust:1 AS build
WORKDIR /src
COPY . .
RUN cargo build --release -p ente-account -p ente-signal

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
