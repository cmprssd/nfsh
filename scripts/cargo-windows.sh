#!/usr/bin/env bash
# Cargo for Windows from Linux (x86_64-pc-windows-gnu), zig doing the C and the linking, so
# no MinGW or Visual Studio is needed. The output is in target-windows/x86_64-pc-windows-gnu:
# a folder of its own, so the Linux build's is neither locked nor pushed over its budget.
# Usage: scripts/cargo-windows.sh build --release | clippy ...
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
export CC_x86_64_pc_windows_gnu="$here/zig-windows-cc.sh"
export AR_x86_64_pc_windows_gnu=llvm-ar
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER="$here/zig-windows-cc.sh"
# LLVM's dlltool makes the import libraries of the DLLs that Rust crates name themselves.
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-Cdlltool=$(command -v llvm-dlltool)"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$here/../target-windows}"
# Nobody debugs these here: without debug info the links are quicker and the folder small.
export CARGO_PROFILE_DEV_DEBUG=0
sub=$1; shift
exec cargo "$sub" --target x86_64-pc-windows-gnu "$@"
