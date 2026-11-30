#!/usr/bin/env bash
# Opens the dev build on the secondary display's bottom half.
set -euo pipefail

cd "$(dirname "$0")/.."
cargo build -p spectate-app
SPECTATE_WINDOW_PLACEMENT=secondary-bottom RUST_LOG=spectate=debug exec ./target/debug/spectate.exe
