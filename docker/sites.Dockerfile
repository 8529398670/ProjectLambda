# The program that hands out the public sites. Built by docker/run.sh with crates/sites as the
# context, so it is another one only when something in that folder changed.

FROM rust:1.99-alpine3.24 AS build
WORKDIR /build
COPY . .
# The machine also runs other programs, so a build goes slowly and after them.
ARG JOBS=2
RUN --mount=type=cache,id=projectlambda-sites-cargo,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=projectlambda-sites-target,target=/build/target,sharing=locked \
    cargo clean --release --locked --package sites \
 && nice -n 19 cargo build --jobs "$JOBS" --release --locked \
 && cp target/release/sites /sites

# Only tests/sandbox.sh builds this one. The wall is only there on Linux.
FROM build AS tests
RUN --mount=type=cache,id=projectlambda-sites-cargo,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=projectlambda-sites-target,target=/build/target,sharing=locked \
    nice -n 19 cargo test --jobs "$JOBS" --locked

# There is nothing else in it: no shell, no other program and no user but its own.
FROM scratch
COPY --from=build /sites /sites
USER 10003:10003
HEALTHCHECK --interval=30s --timeout=5s --start-period=30s --start-interval=1s --retries=3 \
	CMD ["/sites", "health", "7364"]
ENTRYPOINT ["/sites"]
