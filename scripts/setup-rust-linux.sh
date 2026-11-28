#!/usr/bin/env bash
set -euo pipefail

project_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export CARGO_HOME="$project_root/.tools/linux/cargo"
export RUSTUP_HOME="$project_root/.tools/linux/rustup"
rustup_bin="$CARGO_HOME/bin/rustup"

if [[ ! -x "$rustup_bin" ]]; then
    download_dir="$project_root/.tools/linux/downloads"
    mkdir -p "$download_dir"
    base_url='https://static.rust-lang.org/rustup/dist/x86_64-unknown-linux-gnu/rustup-init'
    installer="$download_dir/rustup-init"
    checksum_file="$installer.sha256"
    curl --fail --location --silent --show-error "$base_url" --output "$installer"
    curl --fail --location --silent --show-error "$base_url.sha256" --output "$checksum_file"
    expected="$(cut -d ' ' -f 1 "$checksum_file")"
    actual="$(sha256sum "$installer" | cut -d ' ' -f 1)"
    if [[ "$actual" != "$expected" ]]; then
        echo 'Rustup installer SHA-256 mismatch.' >&2
        exit 1
    fi
    chmod +x "$installer"
    "$installer" -y --no-modify-path --profile minimal --default-host x86_64-unknown-linux-gnu --default-toolchain stable
fi

"$CARGO_HOME/bin/rustc" --version
"$CARGO_HOME/bin/cargo" --version
