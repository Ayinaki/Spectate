#!/usr/bin/env bash
# Fetch the pinned mpv build used for local playback.
# Requires curl and sha256sum. Set SEVEN_ZIP when 7z is not on PATH.
set -euo pipefail

VERSION="20261111"
ASSET="mpv-x86_64-${VERSION}-git-bcde6b93cc.7z"
URL="https://github.com/shinchiro/mpv-winbuild-cmake/releases/download/${VERSION}/${ASSET}"
SHA256="f259b5fd4b5c395617c948a4fadcdf55bba1c5282fb7c13e88626b3f71072baf"
DEST="tools/mpv"
SEVEN_ZIP="${SEVEN_ZIP:-7z}"

mkdir -p "$DEST"
curl -fL --retry 2 -o "$DEST/mpv.7z" "$URL"
echo "$SHA256  $DEST/mpv.7z" | sha256sum -c -
"$SEVEN_ZIP" x -y -o"$DEST" "$DEST/mpv.7z"
