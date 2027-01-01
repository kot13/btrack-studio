#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
if [ -x .tools/cargo/bin/rustc ]; then
    export RUSTUP_HOME="$PWD/.tools/rustup"
    export RUSTUP_TOOLCHAIN=stable
    export PATH="$PWD/.tools/cargo/bin:$PATH"
fi
exec cargo "$@"
