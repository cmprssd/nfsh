#!/usr/bin/env bash
# A C compiler and linker for x86_64-pc-windows-gnu made of `zig cc`, which carries the
# MinGW headers and libraries: scripts/cargo-windows.sh gives it to cargo. Rust's linker
# arguments are GCC's, so those zig has its own of are left out or replaced.
set -euo pipefail
args=()
for a in "$@"; do
	case $a in
	--target=* | -target=*) ;;                       # cc's: zig's own name for it is below
	*/self-contained/crt2.o | */self-contained/dllcrt2.o | -nostartfiles) ;; # zig's own start files
	-lgcc_eh | -lgcc_s | -l:libgcc_eh.a) args+=(-lunwind) ;; # GCC's unwinder: LLVM's instead
	-Wl,-Bdynamic | -Wl,-Bstatic) ;;                 # to zig, only .dll or only .a files; by default, either
	-l:libpthread.a) ;;                              # only GCC's unwinder needs it
	-lsynchronization) args+=(-lapi-ms-win-core-synch-l1-2-0) ;; # MinGW's name for it
	-lgcc | -l:libgcc.a | -lmsvcrt) ;;               # zig links its compiler-rt and the C runtime
	-Wl,--disable-auto-image-base | -Wl,--no-undefined) ;; # not known to zig's linker
	*) args+=("$a") ;;
	esac
done
exec zig cc -target x86_64-windows-gnu "${args[@]}"
