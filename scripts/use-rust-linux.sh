#!/usr/bin/env bash

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
    echo 'Source this script in the current shell: source ./scripts/use-rust-linux.sh' >&2
    exit 1
fi

project_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export CARGO_HOME="$project_root/.tools/linux/cargo"
export RUSTUP_HOME="$project_root/.tools/linux/rustup"
if [[ ! -x "$CARGO_HOME/bin/cargo" ]]; then
    echo 'LiuFlow Linux Rust toolchain not found. Run ./scripts/setup-rust-linux.sh first.' >&2
    return 1
fi
export PATH="$CARGO_HOME/bin:$PATH"
