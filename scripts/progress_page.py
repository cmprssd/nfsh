"""Builds the progress page: the numbers of scripts/progress.py, the milestones of
docs/OVERVIEW.md, the measurements of bench/results.tsv, the history views as each
release drew them (bench/history.sh), the gallery of the newest releases, and the films of the
newest release and of every tenth (bench/media.sh).
Game imagery stays off main: the page is built into a folder outside the repository
and published from there to Cloudflare (scripts/publish-progress.sh).

    uv run --with numpy --with pillow --with markdown python scripts/progress_page.py <out> --work <dir>

scripts/publish-progress.sh runs it and publishes the result. <dir> is
~/.nfsh; <dir>/history/<tag>/<view>.png holds the renders,
<dir>/media/<tag>/ the gallery's PNGs and the films' MP4s and stills. Images and videos
already converted in <out> are reused.
"""
import argparse
import json
import pathlib
import re
import shutil
import subprocess
import sys

import markdown
import numpy as np
from PIL import Image

ROOT = pathlib.Path(__file__).resolve().parent.parent
FILES, FILE_SIZE = 20_000, 25 * 2**20  # Cloudflare's static files: per site, and per file
FIRST = (0, 10, 0)
KEPT = 20  # releases whose gallery the page keeps: about 2 MB each  # the first release with --camera, so the first history.sh renders


def git(*args):
    return subprocess.run(["git", "-C", str(ROOT), *args], capture_output=True, text=True, check=True).stdout.strip()


def version(tag):
    return tuple(int(n) for n in tag.lstrip("v").split("."))


def road():
    """The milestones table of docs/OVERVIEW.md ("Where it is going"), and each
    release's short label from its State cells ("textured and lit (0.10.0)")."""
    text = (ROOT / "docs/OVERVIEW.md").read_text()
    table = text.split("## Where it is going", 1)[1].split("\n## ", 1)[0]
    rows, labels = [], {}
    for line in table.splitlines():
        cells = [c.strip() for c in line.strip().strip("|").split("|")]
        if len(cells) == 3 and cells[0].isdigit():
            rows.append({"n": int(cells[0]), "what": cells[1], "state": cells[2]})
            for label, v in re.findall(r"(?:^|[;:] )([^;:()]+?) \((\d+\.\d+\.\d+)\)", cells[2]):
                labels[v] = label
    return rows, labels


REPO = "https://github.com/cmprssd/nfsh/blob/main/"


def slug(title):
    """GitHub's anchor for a Markdown heading."""
    return re.sub(r"[^\w\- ]", "", title.strip().lower()).replace(" ", "-")


def html(md, doc):
    """Markdown as HTML for the page; links into the repo point at GitHub."""
    out = markdown.markdown(md, extensions=["tables", "fenced_code", "sane_lists"])

    def link(m):
        url = m.group(1)
        if re.match(r"[a-z]+:", url):
            return m.group(0)
        if url.startswith("#"):
            url = doc + url
        elif not url.startswith(("../", "/")):
            url = str(pathlib.PurePosixPath(doc).parent / url)
        return f'href="{REPO}{url.lstrip("/").replace("../", "")}"'
    return re.sub(r'href="([^"]*)"', link, out)


def parts(doc, level="## "):
    """`doc`'s sections at `level`: [(title, body)], the text before the first dropped."""
    text = (ROOT / doc).read_text()
    chunks = re.split(rf"^{re.escape(level)}", text, flags=re.M)[1:]
    return [(c.split("\n", 1)[0].strip(), c.split("\n", 1)[1] if "\n" in c else "") for c in chunks]


def section(doc, title):
    return next(body for t, body in parts(doc) if t == title)


def reading():
    """The page's long reads, each from the repo's own docs, in full: what the finish line
    is and where nfsh stands against it, the look's gaps, every release's notes, every
    decision, the formats read, the measurements and the code map. Each item's body is
    HTML; the page folds them."""
    def items(doc, level="## ", skip=()):
        return [{"title": t, "url": f"{REPO}{doc}#{slug(t)}", "html": html(body, doc)}
                for t, body in parts(doc, level) if t not in skip]
    claude = (ROOT / "CLAUDE.md").read_text()
    finish = re.search(r"- \*\*Finish line:\*\*(.*?)(?=\n- \*\*)", claude, re.S).group(1)
    finish = re.sub(r"\s+When it is reached.*", "", " ".join(finish.split()))
    releases = [{"title": t.replace("[", "").replace("]", ""), "url": f"{REPO}CHANGELOG.md#{slug(t)}",
                 "html": html(body, "CHANGELOG.md")} for t, body in parts("CHANGELOG.md") if t != "[Unreleased]"]
    decisions = items("docs/DECISIONS.md")
    gaps = next(d for d in decisions if "The look's gaps, ranked" in d["title"])
    return [
        {"id": "finish", "nav": "Finish line", "eyebrow": "Where it ends", "title": "The finish line, and where nfsh stands",
         "note": f"The finish line (CLAUDE.md): {finish}",
         "html": html(section("docs/BASELINE.md", "Success criteria"), "docs/BASELINE.md"), "items": []},
        {"id": "gaps", "nav": "Gaps", "eyebrow": "What still looks wrong", "title": "The look's gaps, ranked",
         "note": "Held against what the game's own data says each view should show, ranked by how much of the screen they take; "
                 "each says when it was drawn.", "html": gaps["html"], "items": [], "fold": True, "url": gaps["url"]},
        {"id": "notes", "nav": "Changelog", "eyebrow": "Every release", "title": "What each release changed",
         "note": f"{len(releases)} releases, newest first, from CHANGELOG.md.", "items": releases, "open": 3},
        {"id": "decisions", "nav": "Decisions", "eyebrow": "Why it is built this way", "title": "Every decision",
         "note": f"{len(decisions)} entries of docs/DECISIONS.md, newest first: the owner's choices and Claude's, "
                 "the latter pending review.", "items": decisions[::-1]},
        {"id": "formats", "nav": "Formats", "eyebrow": "Heat's data, read", "title": "The formats nfsh reads",
         "note": "docs/FORMATS.md: each of Heat's file formats as nfsh reads it, in our own words.",
         "items": items("docs/FORMATS.md")},
        {"id": "measured", "nav": "Measured", "eyebrow": "Every measurement", "title": "Measured against the original",
         "note": "docs/BASELINE.md: how nfsh and Heat are measured on the same PC, and every result since.",
         "items": items("docs/BASELINE.md", skip=("Success criteria",))},
        {"id": "code", "nav": "Code", "eyebrow": "Where things live", "title": "The code, part by part",
         "note": "docs/MAP.md: every module of the three crates, one line each.", "items": items("docs/MAP.md")},
    ]


def views():
    return listed("bench/history-views.txt", ["name", "camera", "time", "what"])


def listed(file, fields):
    """The lines of a bench list (# comments, whitespace-separated, the last field
    taking the rest of the line) as dicts."""
    out = []
    for line in (ROOT / file).read_text().splitlines():
        if line.strip() and not line.startswith("#"):
            out.append(dict(zip(fields, line.split(None, len(fields) - 1))))
    return out


def results():
    """bench/results.tsv's measurements, values as numbers."""
    lines = [l for l in (ROOT / "bench/results.tsv").read_text().splitlines() if l and not l.startswith("#")]
    head = lines[0].split("\t")
    rows = [dict(zip(head, l.split("\t"))) for l in lines[1:]]
    for r in rows:
        r["value"] = float(r["value"])
    return rows


def webp(src, dest, width=None):
    """`src` as a WebP at `dest`, scaled to `width` if given; kept if already there."""
    if dest.exists():
        return
    dest.parent.mkdir(parents=True, exist_ok=True)
    im = Image.open(src).convert("RGB")
    if width:
        im = im.resize((width, round(im.height * width / im.width)), Image.LANCZOS)
    im.save(dest, quality=84 if not width else 78)


def milestone(tag):
    """Every tenth minor release (0.200.0, 0.210.0, ...): its films stay on the page."""
    major, minor, patch = version(tag)
    return minor % 10 == 0 and patch == 0


def copy_films(work, out, tag):
    """`tag`'s films (bench/films.txt's order) copied into <out>/video/<tag>/, with their
    posters as WebP: the ones it has."""
    films, src = [], work / "media" / tag
    for f in listed("bench/films.txt", ["name", "zone", "path", "time", "what"]):
        mp4 = src / f"{f['name']}.mp4"
        if not mp4.exists():
            continue
        dest = out / "video" / tag / f"{f['name']}.mp4"
        if not dest.exists():
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(mp4, dest)
        poster = src / f"{f['name']}-poster.png"
        if poster.exists():
            webp(poster, out / "video" / tag / f"{f['name']}.webp")
        f["mb"] = round(mp4.stat().st_size / 1e6, 1)
        films.append(f)
    return films


def media(work, out):
    """The gallery as each of the newest KEPT releases that bench/media.sh rendered drew
    it, with how much each shot changed since the release before it that drew it; the
    newest release's films, and those of every tenth release (`milestone`), oldest first,
    so the same film can be watched release by release."""
    every = sorted((d.name for d in (work / "media").glob("v*") if d.is_dir()), key=version)
    tags = every[-KEPT:]
    if not tags:
        return None
    with_films = [t for t in every if any((work / "media" / t).glob("*.mp4"))]
    films_tag = with_films[-1] if with_films else None
    then_tags = [t for t in with_films if milestone(t) or t == films_tag]
    # Other releases' copies, left in the reused <out>, would only grow the published
    # site.
    for kept, keep in ((out / "img/g", set(tags)), (out / "video", set(then_tags))):
        for old in kept.glob("*"):
            if old.is_dir() and old.name not in keep:
                shutil.rmtree(old)
    shots = listed("bench/gallery.txt", ["name", "zone", "camera", "time", "what"])
    releases, previous = [], {}
    for tag in tags:
        src, drawn = work / "media" / tag, {}
        for g in shots:
            png = src / f"{g['name']}.png"
            if not png.exists():
                continue
            webp(png, out / "img/g" / tag / f"{g['name']}.webp")
            webp(png, out / "img/g" / tag / f"{g['name']}-small.webp", 480)
            now, before = load(png), previous.get(g["name"])
            drawn[g["name"]] = {"changed": changed(before[1], now), "since": before[0]} if before else {}
            previous[g["name"]] = (tag, now)
        if drawn:
            releases.append({"tag": tag, "shots": drawn})
    films = copy_films(work, out, films_tag) if films_tag else []
    then = [{"tag": t, "films": [f["name"] for f in (films if t == films_tag else copy_films(work, out, t))]}
            for t in then_tags]
    return {"shots": shots, "releases": releases, "films_tag": films_tag, "films": films, "then": then}


def changed(before, now):
    """The share of the picture's pixels off by more than 8 in any channel, in percent;
    None when the two aren't the same size."""
    if before.shape != now.shape:
        return None
    return round(float((np.abs(now - before).max(axis=2) > 8).mean() * 100), 1)


def load(path):
    return np.asarray(Image.open(path).convert("RGB")).astype(np.int16)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out", type=pathlib.Path)
    ap.add_argument("--work", type=pathlib.Path, required=True)
    a = ap.parse_args()
    out = a.out
    out.mkdir(parents=True, exist_ok=True)

    stats = json.loads(subprocess.run([sys.executable, str(ROOT / "scripts/progress.py"), "--json", "/dev/stdout"],
                                      capture_output=True, text=True, check=True).stdout)
    rows, labels = road()
    vs = views()

    # Each release's renders, and how much of each view changed since the release
    # before it: the share of pixels off by more than 8 in any channel.
    releases, previous = [], {}
    tags = [t for t in git("tag", "-l", "v*").split() if version(t) >= FIRST]
    for tag in sorted(tags, key=version):
        shots = {}
        for v in vs:
            png = a.work / "history" / tag / f"{v['name']}.png"
            if not png.exists():
                continue
            webp(png, out / "img/h" / tag / f"{v['name']}.webp")
            webp(png, out / "img/t" / tag / f"{v['name']}.webp", 320)
            now = load(png)
            before = previous.get(v["name"])
            previous[v["name"]] = now
            shots[v["name"]] = {"changed": None if before is None else changed(before, now)}
        v = tag.lstrip("v")
        releases.append({"tag": tag, "label": labels.get(v, git("log", "-1", "--format=%s", tag)),
                         "date": git("log", "-1", "--format=%ad", "--date=short", tag), "shots": shots})

    data = {**stats, "road": rows, "views": vs, "releases": releases, "results": results(),
            "media": media(a.work, out), "reading": reading()}
    (out / "data.json").write_text(json.dumps(data, separators=(",", ":")))
    shutil.copy2(ROOT / "scripts/progress_page.html", out / "index.html")
    size = sum(p.stat().st_size for p in out.rglob("*") if p.is_file())
    print(f"{out}: {len(releases)} releases, {sum(1 for _ in out.rglob('*.webp'))} images, "
          f"{sum(1 for _ in out.rglob('*.mp4'))} videos, {size / 1e6:.1f} MB")
    files = [p for p in out.rglob("*") if p.is_file()]
    big = [p for p in files if p.stat().st_size > FILE_SIZE]
    if len(files) > FILES or big:
        sys.exit(f"{out}: {len(files)} files (Cloudflare takes {FILES}), over 25 MiB: "
                 f"{', '.join(map(str, big)) or 'none'}: not published")


if __name__ == "__main__":
    main()
