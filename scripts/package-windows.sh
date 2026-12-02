#!/usr/bin/env bash
# Build the per-user Windows installer. Requires Inno Setup 6.3+ and 7-Zip.
set -euo pipefail

cd "$(dirname "$0")/.."

VERSION="${VERSION:-}"
if [ -z "$VERSION" ]; then
    echo "set VERSION to the release version, for example VERSION=0.2.0" >&2
    exit 1
fi
VERSION="${VERSION#v}"

CARGO_VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' crates/app/Cargo.toml | head -1)
if [ "$VERSION" != "$CARGO_VERSION" ]; then
    echo "version $VERSION does not match crates/app/Cargo.toml ($CARGO_VERSION)" >&2
    exit 1
fi

STAGE="dist/stage"
OUT="dist"
rm -rf "$STAGE"
mkdir -p "$STAGE/tools"

cargo build --locked --release -p spectate-app
cp target/release/spectate.exe "$STAGE/spectate.exe"

if [ ! -f tools/mpv/mpv.exe ]; then
    if [ -z "${SEVEN_ZIP:-}" ]; then
        if command -v 7z >/dev/null 2>&1; then
            SEVEN_ZIP=7z
        else
            SEVEN_ZIP="C:/Program Files/7-Zip/7z.exe"
        fi
    fi
    SEVEN_ZIP="$SEVEN_ZIP" bash scripts/fetch-mpv.sh
fi
cp -r tools/mpv "$STAGE/tools/"
rm -f "$STAGE/tools/mpv/mpv.7z"

ISCC="${ISCC:-}"
if [ -z "$ISCC" ]; then
    if [ -f "C:/Program Files (x86)/Inno Setup 6/ISCC.exe" ]; then
        ISCC="C:/Program Files (x86)/Inno Setup 6/ISCC.exe"
    elif [ -f "C:/Program Files/Inno Setup 6/ISCC.exe" ]; then
        ISCC="C:/Program Files/Inno Setup 6/ISCC.exe"
    elif [ -f "C:/Program Files/Inno Setup 7/ISCC.exe" ]; then
        ISCC="C:/Program Files/Inno Setup 7/ISCC.exe"
    else
        ISCC="C:/Program Files (x86)/Inno Setup 7/ISCC.exe"
    fi
fi
if [ ! -f "$ISCC" ]; then
    echo "Inno Setup 6.3 or newer is required; set ISCC to ISCC.exe" >&2
    exit 1
fi

win_path() {
    if command -v cygpath >/dev/null 2>&1; then
        cygpath -w "$1"
    else
        printf '%s' "$1"
    fi
}

STAGE_WIN=$(win_path "$(pwd)/$STAGE")
OUT_WIN=$(win_path "$(pwd)/$OUT")
# A generated wrapper keeps the compiler invocation identical on Inno Setup 6
# and 7; version 7 replaced the /D switch with --define.
cat > "$OUT/package.iss" <<EOF
#define AppVersion "$VERSION"
#define StageDir "$STAGE_WIN"
#define OutputDir "$OUT_WIN"
#include "..\\installer\\spectate.iss"
EOF
"$ISCC" "$OUT/package.iss"

INSTALLER="$OUT/Spectate-Setup-$VERSION.exe"
if [ ! -f "$INSTALLER" ]; then
    echo "installer was not written" >&2
    exit 1
fi
(cd "$OUT" && sha256sum "Spectate-Setup-$VERSION.exe" > "Spectate-Setup-$VERSION.exe.sha256")
echo "built $INSTALLER"
