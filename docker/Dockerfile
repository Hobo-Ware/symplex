FROM --platform=$BUILDPLATFORM oven/bun:1-alpine AS web
WORKDIR /web
COPY web/package.json web/bun.lock ./
RUN bun install --frozen-lockfile
COPY web/ ./
RUN bun run build

FROM rust:1-alpine AS server
RUN apk add --no-cache build-base cmake perl
COPY relay/ /src/relay/
WORKDIR /src/server
COPY server/Cargo.toml server/Cargo.lock ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && cargo build --release && rm -r src
COPY server/ ./
COPY --from=web /web/dist /src/web/dist
RUN touch src/main.rs && cargo build --release

FROM alpine:3
RUN apk add --no-cache ffmpeg font-noto shadow su-exec tini tzdata \
  && if [ "$(uname -m)" = x86_64 ]; then apk add --no-cache intel-media-driver mesa-va-gallium; fi \
  && addgroup -g 1000 plex && adduser -D -H -h /config -u 1000 -G plex plex
COPY --from=server /src/server/target/release/symplex /usr/local/bin/symplex
COPY docker/start.sh /start.sh
ENV HOME=/config SYMPLEX_TRANSCODE_DIR=/transcode CHANGE_CONFIG_DIR_OWNERSHIP=true
EXPOSE 32400/tcp 1900/udp 32410/udp 32412/udp 32413/udp 32414/udp 32469/tcp
VOLUME ["/config", "/transcode"]
HEALTHCHECK --interval=30s --timeout=3s --start-period=20s CMD wget -q -O /dev/null "http://127.0.0.1:${SYMPLEX_PORT:-32400}/identity" || exit 1
ENTRYPOINT ["/sbin/tini", "--", "/start.sh"]
