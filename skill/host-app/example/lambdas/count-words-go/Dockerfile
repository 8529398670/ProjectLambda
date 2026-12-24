FROM golang:1-alpine AS build
WORKDIR /build
COPY . .
RUN CGO_ENABLED=0 go build -trimpath -ldflags="-s -w" -o main .

FROM scratch
WORKDIR /lambda
COPY --from=build /build/main main
