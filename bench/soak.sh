#!/usr/bin/env bash
# The crash check: builds nfsh from this checkout and drives it unattended, headless
# (nfsh view --drive --soak, crates/nfsh/src/soak.rs), in three legs one after another:
#   day:   a free drive by day, the clock running (a game day every DAY_MINUTES) and
#          Heat's weather coming and going; races met on the way are driven;
#   chase: by night, a cop chasing from heat 5 (every pursuit starts there), in a downpour;
#   race:  by day, in the rain, from a race's grid.
# Each leg prints a line a minute (longest frame and car step, resident and peak memory,
# where the car is and what it does) and a summary with the memory's trend; a leg
# that crashes or hangs (no frame for 2 minutes: exit 3) is reported and the next runs.
#
# MINUTES (default 120) is the day leg's length; the others run a third of it each.
# SEED (default 1) seeds the pilot and the weather. The career is a fresh file in the
# work folder, never ~/.nfsh/career.txt. Reads the store at NFSH_STORE (default
# ~/nfsh-data/nfsh-store); builds into ~/.nfsh/target-bench (CARGO_TARGET_DIR overrides).
#
# Usage: [MINUTES=120] [SEED=1] [DAY_MINUTES=24] bench/soak.sh
set -uo pipefail
cd "$(dirname "$0")/.." || exit 2
minutes=${MINUTES:-120}
seed=${SEED:-1}
day_minutes=${DAY_MINUTES:-24}
store=${NFSH_STORE:-$HOME/nfsh-data/nfsh-store}
work=$HOME/.nfsh
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$work/target-bench}
cargo build -q --release --locked -p nfsh || exit 1
nfsh="$CARGO_TARGET_DIR/release/nfsh"
third=$(( (minutes + 2) / 3 ))
failed=0

leg() { # name minutes args...
	local name=$1 length=$2
	shift 2
	local save="$work/soak-career-$name.txt"
	rm -f "$save"
	echo "== $name: $length minutes ($*)"
	NFSH_SAVE=$save "$nfsh" view "$store" 495 --drive --soak "$length" --seed "$seed" "$@" </dev/null 2>&1 |
		grep -E '^(soak|pursuit: (busted|escaped|started|the night)|  race: [^g]|career: (busted|escaped)|thread .* panicked|error)'
	local status=${PIPESTATUS[0]}
	rm -f "$save"
	if [ "$status" -ne 0 ]; then
		echo "== $name: FAILED, exit $status"
		failed=1
	fi
}

leg day "$minutes" --day-minutes "$day_minutes"
leg chase "$third" --night --cop --heat 5 --weather downpour
leg race "$third" --race d1_circuitrace_07 --weather rain
exit $failed
