# Built by docker/run.sh, with the project's own folder as the context.

FROM rust:1.99-alpine3.24 AS code
WORKDIR /build
COPY . .
ARG COMMIT=unknown
# How many processors a build uses. The machine also runs other programs, so a build goes slowly
# and after them.
ARG JOBS=2

FROM code AS build
# Without it, the program runs in any folder: scripts/restore-test.sh.
ARG FEATURES=container
# The downloads and the compiled crates stay in two cache mounts, so a build
# compiles only the host itself and leaves no layers of hundreds of MB behind.
# The host's own part is cleaned first: cargo goes by the times of files, and
# those of a checkout do not always say what changed.
RUN --mount=type=cache,id=projectlambda-cargo,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=projectlambda-target,target=/build/target,sharing=locked \
    cargo clean --release --locked --package projectlambda --package link \
 && HOST_COMMIT="$COMMIT" nice -n 19 cargo build --jobs "$JOBS" --release --locked --no-default-features --features "$FEATURES" \
 && cp target/release/host /host

FROM scratch AS program
COPY --from=build /host /host

# The host's own tests. For docker/run.sh, which answers the examples with them, and for
# scripts/test.sh sandbox. They have cache mounts of
# their own, so both builds can run at the same time.
FROM code AS build-tests
COPY --from=test-files . tests/
RUN --mount=type=cache,id=projectlambda-tests-cargo,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=projectlambda-tests-target,target=/build/target,sharing=locked \
    cargo clean --locked --package projectlambda --package link \
 && HOST_COMMIT="$COMMIT" nice -n 19 cargo test --jobs "$JOBS" --locked --lib --no-run --no-default-features \
 && cp "$( find target/debug/deps -name 'projectlambda-*' -type f -perm -u+x )" /host-tests

FROM alpine:3.24 AS tests
# The lambdas of the tests run in it.
RUN apk add --no-cache python3
COPY --from=build-tests /host-tests /host-tests
COPY --from=test-files browser/repo /build/tests/browser/repo
COPY --from=test-files contract /build/tests/contract
USER 10001:10001
ENTRYPOINT ["/host-tests", "--test-threads=1"]

FROM alpine:3.24
# Git gets the repos, curl sends the alerts, and both have to know which sites are real.
RUN apk add --no-cache git curl ca-certificates
# The user has a high, fixed number, because docker/run.sh gives it the data
# folder of the machine, and a low number could be somebody's there.
RUN addgroup -S -g 10001 host \
 && adduser -S -D -H -u 10001 -G host -h /app -s /sbin/nologin host \
 && mkdir -p /app/config /app/data
WORKDIR /app
COPY --from=build /host /app/host
USER 10001:10001
HEALTHCHECK --interval=30s --timeout=5s --start-period=30s --start-interval=1s --retries=3 \
	CMD ["/app/host", "health"]
ENTRYPOINT ["/app/host"]
CMD ["serve"]
