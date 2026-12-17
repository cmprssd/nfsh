#!/usr/bin/env bash
# Builds the progress page (scripts/progress_page.py) and publishes it to Cloudflare: the
# Worker `nfsh` serves the built folder as static files at https://nfsh.ntfifwyb.workers.dev
# (free plan: 20,000 files, 25 MiB a file; wrangler uploads only the files that changed).
# The page is built outside the repository, so main stays free of the game's imagery. Run
# it from the updated main after each merge, once bench/history.sh has rendered any new
# release. Needs wrangler signed in on this machine (`npx wrangler whoami`; else
# `npx wrangler login`, the owner's).
# Usage: scripts/publish-progress.sh
set -euo pipefail
cd "$(dirname "$0")/.."
git fetch -q origin main
[ "$(git rev-parse HEAD)" = "$(git rev-parse origin/main)" ] ||
	{ echo "publish from main as merged (HEAD is not origin/main)" >&2; exit 1; }
work=$HOME/.nfsh
out="$work/progress-page"  # kept between runs: images already converted are reused
rm -f "$out/data.json" "$out/index.html"
uv run -q --with numpy --with pillow --with markdown python scripts/progress_page.py "$out" --work "$work"
source=$(git rev-parse --short HEAD)
WRANGLER_HIDE_BANNER=true npx --yes wrangler@4 deploy --name nfsh --assets "$out" \
	--compatibility-date 2026-12-17 --message "The progress page, built from main at $source"
url=https://nfsh.ntfifwyb.workers.dev/
code=$(curl -s -o /dev/null -w '%{http_code}' "$url")
[ "$code" = 200 ] || { echo "publish: $url answered $code" >&2; exit 1; }
echo "published: $url (built from $source)"
