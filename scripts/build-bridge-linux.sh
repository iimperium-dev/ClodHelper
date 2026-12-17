#!/bin/sh
# Собрать мост clod-bridge для Linux (x86_64) в src-tauri/resources/clod-bridge.
# Его кладёт в пакет .deb бандлер Tauri (tauri.linux.conf.json, bundle.resources).
#
# Запуск: npm run bridge:build:linux (на Linux или в CI на ubuntu-раннере).
set -eu
cd "$(dirname "$0")/.."

cargo build --release --manifest-path bridge/Cargo.toml
out=src-tauri/resources/clod-bridge
rm -f "$out"
cp bridge/target/release/clod-bridge "$out"
chmod 755 "$out"
"$out" --version
