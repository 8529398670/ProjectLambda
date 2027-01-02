# For build.sh: the compilers, with the versions of this release of Alpine.
FROM rust:1.99-alpine3.24 AS build
RUN apk add --no-cache clang lld llvm wasi-libc wasi-compiler-rt && rustup target add wasm32-wasip1
WORKDIR /build
COPY . .
ENV RQUICKJS_SYS_NO_WASI_SDK=1 CC_wasm32_wasip1=clang AR_wasm32_wasip1=llvm-ar \
	CFLAGS_wasm32_wasip1="--sysroot=/usr/share/wasi-sysroot"
RUN cargo build --release --locked --target wasm32-wasip1

FROM scratch
COPY --from=build /build/target/wasm32-wasip1/release/quickjs.wasm /
