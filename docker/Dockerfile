# Built by docker/run.sh, with the project's own folder as the context.

FROM rust:1.99-alpine3.24 AS build
WORKDIR /build
COPY . .
ARG COMMIT=unknown
# The downloads and the compiled crates stay in two cache mounts, so a build
# compiles only the host itself and leaves no layers of hundreds of MB behind.
# The host's own part is cleaned first: cargo goes by the times of files, and
# those of a checkout do not always say what changed.
RUN --mount=type=cache,id=projectlambda-cargo,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=projectlambda-target,target=/build/target,sharing=locked \
    cargo clean --release --locked --package projectlambda --package link \
 && HOST_COMMIT="$COMMIT" cargo build --release --locked --features container \
 && cp target/release/host /host

FROM alpine:3.24
# Python is there for lambdas only.
#
# The user has a high, fixed number, because docker/run.sh gives it the data
# folder of the machine, and a low number could be somebody's there.
RUN apk add --no-cache python3 \
 && addgroup -S -g 10001 host \
 && adduser -S -D -H -u 10001 -G host -h /app -s /sbin/nologin host \
 && mkdir -p /app/config /app/data
WORKDIR /app
COPY --from=build /host /app/host
COPY test-apps /app/test-apps
USER 10001:10001
HEALTHCHECK --interval=30s --timeout=5s --start-period=30s --start-interval=1s --retries=3 \
	CMD ["/app/host", "health"]
ENTRYPOINT ["/app/host"]
CMD ["serve"]
