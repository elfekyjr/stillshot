#!/bin/zsh
set -euo pipefail
root="${0:A:h}"
cargo test --locked --manifest-path "$root/rust/Cargo.toml"
