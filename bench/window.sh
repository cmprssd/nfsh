#!/usr/bin/env bash
# The whole game played in a window, unattended: builds nfsh from this checkout and plays
# it with injected keys and a gamepad (bench/window.py: menu, safehouse, free drive, pause,
# race, pursuit, quit), checking each step's words, picture and sound, and keeps a
# screenshot of each. Never on the owner's desktop: it runs in a sandbox (bwrap) that sees
# neither the desktop's sockets nor its display device, only the GPU's render node, with
# a compositor of its own (cage, on a headless output) and a sound server of its own (a
# null sink). Exits 0 when every step passed.
#
# cage isn't installed here and installing takes root, so its Arch packages are fetched
# once, their signatures checked, and unpacked in the work folder. The gamepad is a named
# pipe made to look like one by bench/window_pad.c, as /dev/uinput is root's too.
#
# Work folder: ~/.nfsh/window (shots/*.png, the logs; game imagery: never committed).
# Reads the store at NFSH_STORE (default ~/nfsh-data/nfsh-store); builds into
# ~/.nfsh/target-bench (CARGO_TARGET_DIR overrides).
# Usage: bench/window.sh
set -euo pipefail
cd "$(dirname "$0")/.."
store=$(realpath "${NFSH_STORE:-$HOME/nfsh-data/nfsh-store}")
work=${HOME:?}/.nfsh/window
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$HOME/.nfsh/target-bench}
mkdir -p "$work/shots" "$work/home" "$work/cage"

# In the sandbox's /tmp, gone with it: the packages, the pipe.
temp=$(mktemp -d)
trap 'rm -rf "${temp:?}"' EXIT
if [ ! -e "$work/cage/complete" ]; then
	for name in cage-0.3.1-1 wlroots0.20-0.20.2-1 libliftoff-0.5.0-1; do
		file=$name-x86_64.pkg.tar.zst
		url=https://archive.archlinux.org/packages/${name:0:1}/${name%-*-*}/$file
		curl -fsSL -o "$temp/$file" "$url"
		curl -fsSL -o "$temp/$file.sig" "$url.sig"
		gpgv -q --keyring /etc/pacman.d/gnupg/pubring.gpg "$temp/$file.sig" "$temp/$file"
		bsdtar -xf "$temp/$file" -C "$work/cage" usr
	done
	touch "$work/cage/complete"
fi
gcc -Wall -Wextra -shared -fPIC -o "$work/pad.so" bench/window_pad.c -ldl
cargo build -q --release --locked -p nfsh

mkdir "$temp/input"
mkfifo "$temp/input/event99"
runtime=/run/user/$(id -u)
bwrap --dev-bind / / --bind "$temp/input" /dev/input --tmpfs /tmp \
	--tmpfs /run --perms 0700 --dir "$runtime" \
	--tmpfs /dev/dri --dev-bind /dev/dri/renderD128 /dev/dri/renderD128 \
	--unshare-pid --die-with-parent --clearenv \
	--setenv PATH /usr/bin --setenv HOME "$work/home" --setenv XDG_RUNTIME_DIR "$runtime" \
	-- python3 bench/window.py "$CARGO_TARGET_DIR/release/nfsh" "$store" "$work"
