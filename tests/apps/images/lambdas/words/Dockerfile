FROM rust:1.99-alpine3.24 AS build
WORKDIR /build
COPY . .
RUN cargo build --release --locked

FROM scratch
WORKDIR /lambda
COPY --from=build /build/target/release/words main
