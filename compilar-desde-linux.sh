#!/bin/sh
# Compilación cruzada desde Linux (mingw-w64 y el código fuente de la biblioteca estándar de Rust).
# En Windows basta con: cargo build --release
set -e
export RUSTC_BOOTSTRAP=1 CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
export RUSTFLAGS="-C target-feature=+crt-static -C link-arg=-static-libgcc"
cargo build -Zbuild-std=std,panic_abort --target x86_64-pc-windows-gnu --release --bin vela "$@"
