#!/usr/bin/env bash
# The whole game timed: builds nfsh from this checkout and drives it headless, unattended
# (nfsh view --drive --soak, crates/nfsh/src/soak.rs), with traffic, the zones streaming
# and, where asked, cops, at midday and dry, in three legs:
#   free:  a free drive from zone 495, put elsewhere in the city every 3 minutes, races
#          met on the way driven;
#   chase: the same with a cop after the car (--cop);
#   race:  from d1_circuitrace_07's grid, its rivals, traffic and a cop (--race --cop).
# ROUNDS times (default 2) one after another; the first leg of the first round also warms
# the file cache. Each leg prints its load to the first frame and every frame's times
# (mean, median, p99, 1% low, max: the baseline's, of the whole drive), then a Markdown
# row. A frame is recorded, drawn and read back before the next starts (headless), so its
# time is an upper bound on a window's.
#
# MINUTES (default 10) is each leg's length; SEED (default 1) seeds the pilot. The career
# is a fresh file in the work folder. Reads the store at NFSH_STORE (default
# ~/nfsh-data/nfsh-store); builds into ~/.nfsh/target-bench (CARGO_TARGET_DIR overrides).
#
# Usage: [MINUTES=10] [ROUNDS=2] [SEED=1] bench/game.sh
set -uo pipefail
cd "$(dirname "$0")/.." || exit 2
minutes=${MINUTES:-10}
rounds=${ROUNDS:-2}
seed=${SEED:-1}
store=${NFSH_STORE:-$HOME/nfsh-data/nfsh-store}
work=$HOME/.nfsh
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$work/target-bench}
cargo build -q --release --locked -p nfsh || exit 1
nfsh="$CARGO_TARGET_DIR/release/nfsh"
failed=0
rows=()

leg() { # name round args...
	local name=$1 round=$2
	shift 2
	local save="$work/game-career-$name.txt" out status
	rm -f "$save"
	echo "== $name, round $round: $minutes minutes ($*)"
	out=$(NFSH_SAVE=$save "$nfsh" view "$store" 495 --drive --soak "$minutes" --seed "$seed" \
		--weather dry "$@" </dev/null 2>&1)
	status=$?
	rm -f "$save"
	echo "$out" | grep -E '^(load:|soak|  race: [^g]|career: (busted|escaped)|thread .* panicked|error)'
	if [ "$status" -ne 0 ]; then
		echo "== $name: FAILED, exit $status"
		failed=1
		return
	fi
	rows+=("$(echo "$out" | awk -v leg="$name" -v round="$round" '
		/^load:/ { load = $2 }
		/^soak: frame times:/ { for (i = 1; i <= NF; i++) { if ($i == "frames,") n = $(i-1);
			if ($i == "mean") mean = $(i+1); if ($i == "median") med = $(i+1);
			if ($i == "p99") p99 = $(i+1); if ($i == "low") low = $(i+1); if ($i == "max") max = $(i+1) } }
		END { printf "| %s | %s | %s | %s | %s | %s | %s | %s | %s |\n", leg, round, n, mean, med, p99, low, max, load }')")
}

for r in $(seq "$rounds"); do
	leg free "$r"
	leg chase "$r" --cop
	leg race "$r" --race d1_circuitrace_07 --cop
done
echo
echo "| Leg | Round | Frames | Mean | Median | p99 | 1% low | Max | Load (s) |"
echo "|---|---|---|---|---|---|---|---|---|"
printf '%s\n' "${rows[@]}"
exit $failed
