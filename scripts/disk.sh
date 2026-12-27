#!/usr/bin/env bash
# Keeps this project's build output from piling up.
#
#   scripts/disk.sh            show what the project stores and where
#   scripts/disk.sh prune      shrink each Rust build folder that is over its budget:
#                              first drop incremental-compilation caches (the part
#                              that grows without limit), then `cargo clean` if it
#                              is still over. Run by .local-ci after every check.
#                              Every release's folder in ~/.nfsh/media is kept (the
#                              page shows every release's gallery and films;
#                              rebuilding an old release's takes ~45 min): set
#                              NFSH_MEDIA_KEEP=N to keep only the newest N.
#   scripts/disk.sh prune --dry-run   list what prune would remove, remove nothing
#   scripts/disk.sh clean-all  delete every build folder and cache listed below
#
# Budget per build folder: NFSH_TARGET_BUDGET_MB (default 3072).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
budget_mb=${NFSH_TARGET_BUDGET_MB:-3072}
media_keep=${NFSH_MEDIA_KEEP:-0}  # 0: keep all
dry=0
work=$HOME/.nfsh  # the bench scripts' work folder

# name|path|what it is
places=(
	"Linux build|$ROOT/target|cargo output"
	"Windows build|$ROOT/target-windows|scripts/cargo-windows.sh's output"
	"Bench build|$work/target-bench|bench/baseline.sh and media.sh's release build"
	"Job build|$HOME/.cache/claude-worktrees/nfsh-target|autopilot jobs' release build"
	"History build|$work/target-history|bench/history.sh's build, removed when it ends"
	"History renders|$work/history|each release's shots for the progress page"
	"Media|$work/media|each release's gallery and videos for the page"
	"Progress page|$work/progress-page|the page as last built, its images reused"
	"local-ci logs|$HOME/.cache/local-ci/cmprssd/nfsh|one log per checked commit"
)

size_mb() { if [ -e "$1" ]; then du -sm "$1" | cut -f1; else echo 0; fi; }

status() {
	local total=0 entry name path what mb
	for entry in "${places[@]}"; do
		IFS='|' read -r name path what <<<"$entry"
		mb=$(size_mb "$path")
		total=$((total + mb))
		printf '%6s MB  %-17s %s\n' "$mb" "$name" "$path"
	done
	printf '%6s MB  total\n' "$total"
}

prune_target() { # name dir cargo-cmd...
	local name=$1 dir=$2; shift 2
	local mb
	mb=$(size_mb "$dir")
	[ "$mb" -le "$budget_mb" ] && return 0
	if [ "$dry" = 1 ]; then
		echo "$name: ${mb} MB is over the ${budget_mb} MB budget; would drop its incremental caches"
		return 0
	fi
	echo "$name: ${mb} MB is over the ${budget_mb} MB budget; dropping incremental caches"
	rm -rf "$dir"/*/incremental "$dir"/*/*/incremental
	mb=$(size_mb "$dir")
	if [ "$mb" -gt "$budget_mb" ]; then
		echo "$name: still ${mb} MB; cargo clean"
		"$@" clean
	fi
	echo "$name: now $(size_mb "$dir") MB"
}

prune_media() { # all but the newest $media_keep release folders (vX.Y.Z), when set; dev and the rest stay
	local dir=$work/media old
	[ -d "$dir" ] && [ "$media_keep" -gt 0 ] || return 0
	old=$(find "$dir" -mindepth 1 -maxdepth 1 -type d -name 'v[0-9]*' -printf '%f\n' |
		sort -V | head -n "-$media_keep")
	for tag in $old; do
		if [ "$dry" = 1 ]; then
			echo "Media: would remove $tag ($(size_mb "$dir/$tag") MB)"
		else
			echo "Media: removing $tag ($(size_mb "$dir/$tag") MB)"
			rm -rf "${dir:?}/$tag"
		fi
	done
}

[ "${2:-}" = --dry-run ] && dry=1

case "${1:-status}" in
	status) status ;;
	prune)
		prune_target "Linux build" "$ROOT/target" cargo
		CARGO_TARGET_DIR="$ROOT/target-windows" prune_target "Windows build" "$ROOT/target-windows" cargo
		CARGO_TARGET_DIR="$work/target-bench" prune_target "Bench build" "$work/target-bench" cargo
		jobs=$HOME/.cache/claude-worktrees/nfsh-target
		CARGO_TARGET_DIR="$jobs" prune_target "Job build" "$jobs" cargo
		prune_media
		;;
	clean-all)
		(cd "$ROOT" && cargo clean)
		rm -rf "$ROOT/target-windows" "$work/target-bench" "$work/target-history" "$HOME/.cache/claude-worktrees/nfsh-target"
		rm -rf "$HOME/.cache/local-ci/cmprssd/nfsh"
		status
		;;
	*) echo "usage: scripts/disk.sh [status | prune [--dry-run] | clean-all]" >&2; exit 2 ;;
esac
