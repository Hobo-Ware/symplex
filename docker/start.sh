#!/bin/sh
set -eu

support="${PLEX_MEDIA_SERVER_APPLICATION_SUPPORT_DIR:-/config/Library/Application Support}"
export PLEX_MEDIA_SERVER_APPLICATION_SUPPORT_DIR="$support"
data="$support/Plex Media Server"

if [ -n "${TZ:-}" ] && [ -f "/usr/share/zoneinfo/$TZ" ]; then
  ln -snf "/usr/share/zoneinfo/$TZ" /etc/localtime
  echo "$TZ" > /etc/timezone
fi

[ -z "${PLEX_GID:-}" ] || [ "$PLEX_GID" = "$(id -g plex)" ] || groupmod -o -g "$PLEX_GID" plex
[ -z "${PLEX_UID:-}" ] || [ "$PLEX_UID" = "$(id -u plex)" ] || usermod -o -u "$PLEX_UID" plex

for device in /dev/dri/*; do
  [ -c "$device" ] || continue
  gid="$(stat -c %g "$device")"
  group="$(getent group "$gid" | cut -d: -f1)"
  if [ -z "$group" ]; then
    group="video$gid"
    addgroup -g "$gid" "$group"
  fi
  addgroup plex "$group" 2>/dev/null || true
done

mkdir -p "$data" /transcode
if [ "$CHANGE_CONFIG_DIR_OWNERSHIP" = true ]; then
  find /config /transcode \( ! -user plex -o ! -group plex \) -exec chown -h plex:plex {} +
fi

if [ -n "${PLEX_CLAIM:-}" ]; then
  echo "PLEX_CLAIM is ignored: SymPlex has its own accounts and does not sign in to plex.tv."
fi

exec su-exec plex symplex --data-dir "$data" "$@"
