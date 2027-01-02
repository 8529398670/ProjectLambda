# Built by docker/run.sh, with the project's own folder as the context, and the
# downloaded and checked parts as another one with the name parts.

FROM rust:1.99-alpine3.24 AS build
WORKDIR /build
COPY . .
ARG COMMIT=unknown
# As in Dockerfile: how many processors a build uses.
ARG JOBS=2
# As in Dockerfile: only the project's own crates are compiled again.
RUN --mount=type=cache,id=projectlambda-cargo,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=projectlambda-target,target=/build/target,sharing=locked \
    cargo clean --release --locked --package link --package runner --package guest --package wasm \
 && HOST_COMMIT="$COMMIT" nice -n 19 cargo build --jobs "$JOBS" --release --locked --package runner --package guest --bins --examples \
 && mkdir -p /out/start && cp target/release/runner target/release/examples/try_all target/release/examples/intruder /out/ \
 && cp target/release/guest /out/start/init \
 && cd /out/start && echo init | cpio -o -H newc > /out/start.cpio

# The checks that need Linux. Only for scripts/test.sh sandbox.
FROM build AS lint
ARG JOBS=2
RUN rustup component add clippy
RUN --mount=type=cache,id=projectlambda-cargo,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=projectlambda-target,target=/build/target,sharing=locked \
    nice -n 19 cargo clippy --jobs "$JOBS" --locked --package link --package runner --package guest --package wasm --all-targets -- -D warnings \
 && nice -n 19 cargo test --jobs "$JOBS" --locked --package link --package runner --package guest --package wasm

# The system of lambdas that have no image of their own.
FROM alpine:3.24 AS root
RUN apk add --no-cache python3 && mkdir /lambda /scratch

# The system that builds the images of the others.
FROM alpine:3.24 AS builder
RUN apk add --no-cache buildah jq netavark tar && mkdir -p /context /var/lib/containers
COPY docker/builder/registries.conf docker/builder/storage.conf /etc/containers/
COPY docker/builder/build-image /usr/local/bin/build-image

FROM alpine:3.24 AS disks
RUN apk add --no-cache squashfs-tools
COPY --from=parts . /download/
RUN mkdir /parts && cd /download \
 && tar xzf firecracker-*.tgz \
 && mv release-*/firecracker-*-x86_64 /parts/firecracker \
 && mv vmlinux-* /parts/vmlinux && chmod 755 /parts/firecracker && chmod 644 /parts/vmlinux
COPY --from=root / /root-disk/
# Not compressed, so that nothing has to be unpacked when a machine starts.
RUN mksquashfs /root-disk /parts/root.squashfs -quiet -no-progress -no-xattrs -noI -noD -noF -noX
COPY --from=builder / /builder-disk/
RUN mksquashfs /builder-disk /parts/builder.squashfs -quiet -no-progress -no-xattrs -comp zstd

FROM alpine:3.24 AS runner
# The big parts come first, so that most builds change only the last layer.
RUN apk add --no-cache e2fsprogs squashfs-tools \
 && addgroup -S -g 10002 runner \
 && adduser -S -D -H -u 10002 -G runner -h /app -s /sbin/nologin runner \
 && mkdir /link /vm
COPY --from=disks /parts /app/parts
COPY --from=build /out/start.cpio /app/parts/start.cpio
COPY --from=build /out/runner /app/runner
USER 10002:10002
HEALTHCHECK --interval=30s --timeout=5s --start-period=30s --start-interval=1s --retries=3 \
	CMD ["/app/runner", "health"]
ENTRYPOINT ["/app/runner"]
CMD ["serve"]

# Only for scripts/test.sh sandbox.
FROM runner AS tests
COPY --from=build /out/try_all /app/try_all
COPY tests/apps /apps/tests
ENTRYPOINT ["/app/try_all"]

# A runner whose machines are all taken over. Only for scripts/test.sh sandbox.
FROM runner AS intruder
COPY --from=build /out/intruder /app/parts/firecracker
