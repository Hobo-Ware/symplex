FROM rust:1-alpine AS relay
RUN apk add --no-cache build-base
WORKDIR /src/relay
COPY relay/ ./
RUN cargo build --release --locked

FROM alpine:3
RUN adduser -D -H -u 1000 relay
COPY --from=relay /src/relay/target/release/symplex-relay /usr/local/bin/symplex-relay
USER relay
EXPOSE 443/tcp
ENTRYPOINT ["/usr/local/bin/symplex-relay"]
