#!/usr/bin/env bash
# nfsh's half of the baseline (docs/BASELINE.md): builds nfsh from this checkout
# and flies the camera path (default bench/paths/speedway.path, zone 495)
# RUNS times (default 3) after one run that warms the disk cache, printing each run's
# time to the first frame and frame times, then their medians as a Markdown table row.
#
# MODE=headless (default) draws the path without a window, one frame at a time.
# MODE=window flies it in a 1280x720 window with vsync off, as a player sees it: that
# opens a window on the devbox's desktop for about a minute a run, so it refuses unless
# NFSH_ALLOW_WINDOW=1, set once the owner has said a run may start now.
#
# RINGS (default 0: the zone alone, as the baselines before --rings measured) is how
# many rings of the zones around it are loaded too (nfsh view --rings).
#
# Reads the store at NFSH_STORE (default ~/nfsh-data/nfsh-store). Builds into
# ~/.nfsh/target-bench (CARGO_TARGET_DIR overrides).
# VIEW_ARGS adds flags to nfsh view (VIEW_ARGS="--weather downpour": the path in the rain).
#
# Usage: [MODE=window] [RUNS=3] [RINGS=0] [VIEW_ARGS=...] bench/baseline.sh [PATH_FILE [ZONE]]
set -euo pipefail
cd "$(dirname "$0")/.."
mode=${MODE:-headless}
runs=${RUNS:-3}
rings=${RINGS:-0}
path_file=${1:-bench/paths/speedway.path}
zone=${2:-495}
store=${NFSH_STORE:-$HOME/nfsh-data/nfsh-store}
case $mode in headless) flags=(--headless) ;; window) flags=() ;; *) echo "MODE is headless or window" >&2; exit 2 ;; esac
read -r -a extra <<<"${VIEW_ARGS:-}"
flags+=("${extra[@]}")

# A window takes over the desktop: only once the owner has said so.
require_idle() {
	[ "${NFSH_ALLOW_WINDOW:-}" = 1 ] && return 0
	echo "MODE=window opens a window on the desktop; ask first, then rerun with NFSH_ALLOW_WINDOW=1." >&2
	exit 3
}

work=$HOME/.nfsh
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$work/target-bench}
cargo build -q --release --locked -p nfsh
nfsh="$CARGO_TARGET_DIR/release/nfsh"

one() { # -> "load_s mean_ms median_ms p99_ms low1_ms max_ms"
	[ "$mode" = window ] && require_idle
	local out
	out=$("$nfsh" view "$store" "$zone" --rings "$rings" --path "$path_file" "${flags[@]}" </dev/null 2>/dev/null) || {
		echo "baseline: nfsh failed" >&2
		return 1
	}
	echo "$out" | grep -E '^(load|path):' >&2
	echo "$out" | awk '
		/^load:/ { load = $2 }
		/^path:/ { for (i = 1; i <= NF; i++) { if ($i == "mean") mean = $(i+1); if ($i == "median") med = $(i+1);
			if ($i == "p99") p99 = $(i+1); if ($i == "low") low = $(i+1); if ($i == "max") max = $(i+1) } }
		END { print load, mean, med, p99, low, max }'
}

median() { sort -n | awk '{a[NR]=$1} END{print (NR%2 ? a[(NR+1)/2] : (a[NR/2]+a[NR/2+1])/2)}'; }

echo "warm-up run:" >&2
read -r first_load _ < <(one)
results=()
for i in $(seq "$runs"); do
	echo "run $i:" >&2
	results+=("$(one)")
done
col() { printf '%s\n' "${results[@]}" | awk -v c="$1" '{print $c}' | median; }
loads=$(printf '%s\n' "${results[@]}" | awk '{print $1}' | paste -sd' ')
echo "| $(basename "$path_file" .path) | $mode | $(col 2) | $(col 3) | $(col 4) | $(col 5) | $(col 6) | $(col 1) ($loads) | $first_load |"
