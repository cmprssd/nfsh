#!/usr/bin/env bash
# Renders the progress page's gallery (bench/gallery.txt) and fly-throughs
# (bench/films.txt) with nfsh built from this checkout, headless on the GPU:
# no window opens. Run it from a release's tag after bench/history.sh; the page shows
# the newest release that has media. Shots already rendered are skipped (FORCE=1
# renders again). A film's frames (`nfsh view --path --headless --frames`, about 2 GB
# for 40 s) are encoded to H.264 at 960x540 by ffmpeg (a few MB a film, for the
# page and phones) (the system's, else imageio-ffmpeg's),
# then deleted.
# Output: ~/.nfsh/media/<tag>/<name>.png, .mp4 and -poster.png (game imagery: never
# committed). Reads the store at NFSH_STORE (default ~/nfsh-data/nfsh-store); builds
# into ~/.nfsh/target-bench (CARGO_TARGET_DIR overrides).
# Usage: bench/media.sh   (DEV=1 renders an untagged checkout into media/dev; TAG=vX.Y.Z
#   builds and renders that release in a worktree, from any checkout)
set -euo pipefail
cd "$(dirname "$0")/.."
store=${NFSH_STORE:-$HOME/nfsh-data/nfsh-store}
src=$PWD  # the checkout built, whose view lists and paths are drawn
if [ -n "${TAG:-}" ]; then
	# The release in a worktree of its own, drawn by this script: the tag's own copy may
	# predate the machine it runs on.
	tag=$TAG
	src=${HOME}/.cache/claude-worktrees/nfsh-media
	git fetch -q --tags origin
	[ -d "$src" ] || git worktree add -q --detach "$src" "$tag"
	git -C "$src" checkout -q --detach "$tag"
	trap 'git worktree remove --force "$src"' EXIT
else
	tag=$(git diff --quiet HEAD && git describe --tags --exact-match HEAD 2>/dev/null) || {
		[ "${DEV:-}" = 1 ] || { echo "media.sh renders a release: check out its tag (or DEV=1, or TAG=)" >&2; exit 2; }
		tag=dev
	}
fi
work=$HOME/.nfsh
out="$work/media/$tag"
mkdir -p "$out"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$work/target-bench}
(cd "$src" && cargo build -q --release --locked -p nfsh </dev/null)
nfsh="$CARGO_TARGET_DIR/release/nfsh"
fresh() { [ "${FORCE:-}" = 1 ] || [ ! -s "$1" ]; }

grep -v '^#' "$src/bench/gallery.txt" | awk 'NF' | while read -r name zone camera time _; do
	fresh "$out/$name.png" || continue
	case $camera in
		-) args=() ;;
		--*) IFS=+ read -ra args <<<"$camera" ;;  # a drive's options
		*) args=(--camera "$camera") ;;
	esac
	[ "$time" = tealnight ] && args+=(--night)
	echo "== $name"
	NFSH_SAVE="$work/media/no-career.txt" timeout 1200 "$nfsh" view "$store" "$zone" --shot "$out/$name.png" "${args[@]}" \
		</dev/null >/dev/null 2>&1 || echo "   $name: not drawn"
done

ffmpeg=$(command -v ffmpeg) ||
	ffmpeg=$(uv run -q --with imageio-ffmpeg python -c 'import imageio_ffmpeg; print(imageio_ffmpeg.get_ffmpeg_exe())')
grep -v '^#' "$src/bench/films.txt" | awk 'NF' | while read -r name zone path time _; do
	fresh "$out/$name.mp4" || continue
	frames="$work/media/frames-$name"
	rm -rf "$frames"
	night=(); [ "$time" = tealnight ] && night=(--night)
	echo "== $name"
	timeout 3600 "$nfsh" view "$store" "$zone" --path "$src/bench/paths/$path" --headless \
		--frames "$frames" "${night[@]}" </dev/null >/dev/null 2>&1 || { echo "   $name: not drawn"; continue; }
	# -nostdin: ffmpeg would otherwise read the rest of films.txt as its commands. -an: the
	# films have no sound (the page plays them silent, with no controls).
	"$ffmpeg" -nostdin -loglevel error -y -framerate 30 -i "$frames/%05d.png" -vf scale=960:-2 -c:v libx264 -preset slow -crf 30 \
		-pix_fmt yuv420p -an -movflags +faststart "$out/$name.mp4"
	cp "$frames/00030.png" "$out/$name-poster.png"  # one second in: the video's still
	rm -rf "$frames"
done
ls -la "$out"
