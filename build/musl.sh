#!/bin/sh
# Статическая сборка под musl в окружении build/Containerfile.musl (podman или docker).
#   build/musl.sh                                  - релизный сервер: target/musl/x86_64-unknown-linux-musl/release/api
#   build/musl.sh cargo test -p ocr-core --release - любая команда cargo в том же окружении
set -eu
cd "$(dirname "$0")/.."
engine=$(command -v podman || command -v docker)
image=law-summarization-musl
"$engine" image inspect "$image" >/dev/null 2>&1 || "$engine" build -t "$image" -f build/Containerfile.musl build
[ $# -eq 0 ] && set -- cargo build --release --locked -p api
# кэш реестра cargo - в томе, сборка - в отдельной target/musl, чтобы не мешать сборкам на хосте
exec "$engine" run --rm --network host -v "$PWD:/src:z" -v law-summarization-cargo:/usr/local/cargo/registry -v law-summarization-cargo-git:/usr/local/cargo/git -w /src \
    -e CARGO_TARGET_DIR=/src/target/musl -e CARGO_BUILD_TARGET=x86_64-unknown-linux-musl "$image" "$@"
