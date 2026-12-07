"""Product gallery: the latest app screenshots under ``docs/screenshots/`` (referenced, never inlined).

``docs/screenshots/*.png`` plus an optional ``docs/screenshots/index.json`` of the form
``[{"file": "x.png", "caption": "...", "spec": "SPEC-0005", "date": "2026-12-07"}]``.
``pages.yml`` copies the directory to ``screenshots/`` next to the page, so the HTML uses
relative URLs. PNG dimensions are read from the IHDR header so the page reserves the
right box (no layout shift) without decoding any image.
"""

from __future__ import annotations

import json
import re
import struct
from pathlib import Path
from typing import Any

from .context import Context

SCREENSHOTS_DIR = "docs/screenshots"
INDEX_FILE = "index.json"
PNG_MAGIC = b"\x89PNG\r\n\x1a\n"
HTML_LIMIT = 12
SPEC_RE = re.compile(r"SPEC-\d{4}", re.IGNORECASE)


def png_size(path: Path) -> tuple[int, int] | None:
    """(width, height) from the PNG IHDR chunk, or None when the file is not a PNG."""
    try:
        with path.open("rb") as handle:
            head = handle.read(24)
    except OSError:
        return None
    if len(head) < 24 or not head.startswith(PNG_MAGIC) or head[12:16] != b"IHDR":
        return None
    width, height = struct.unpack(">II", head[16:24])
    return (width, height) if width and height else None


def _caption_from_name(name: str) -> str:
    stem = re.sub(r"^\d{4}-\d{2}-\d{2}[-_]?", "", Path(name).stem)
    stem = re.sub(r"[-_]+", " ", stem).strip()
    return stem[:1].upper() + stem[1:] if stem else name


def _date_from_name(name: str) -> str | None:
    match = re.match(r"^(\d{4}-\d{2}-\d{2})", name)
    return match.group(1) if match else None


def _load_index(ctx: Context, directory: Path) -> dict[str, dict[str, Any]]:
    path = directory / INDEX_FILE
    if not path.is_file():
        return {}
    try:
        raw = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as exc:
        ctx.error("gallery", f"{SCREENSHOTS_DIR}/{INDEX_FILE} is not valid JSON: {exc}")
        return {}
    if not isinstance(raw, list):
        ctx.error("gallery", f"{SCREENSHOTS_DIR}/{INDEX_FILE} must be a list of {{file, caption, spec, date}}")
        return {}
    entries: dict[str, dict[str, Any]] = {}
    for index, item in enumerate(raw):
        if not isinstance(item, dict) or not isinstance(item.get("file"), str):
            ctx.error("gallery", f"{INDEX_FILE}[{index}]: needs a string 'file'")
            continue
        entries[Path(item["file"]).name] = item
    return entries


def collect_gallery(ctx: Context) -> dict[str, Any]:
    directory = ctx.root / SCREENSHOTS_DIR
    if not directory.is_dir():
        return {"dir": SCREENSHOTS_DIR, "items": [], "total": 0}
    index = _load_index(ctx, directory)
    items = []
    for path in sorted(directory.iterdir()):
        if not path.is_file() or path.suffix.lower() != ".png":
            continue
        meta = index.get(path.name, {})
        size = png_size(path)
        if size is None:
            ctx.error("gallery", f"{SCREENSHOTS_DIR}/{path.name} is not a readable PNG")
            continue
        spec = meta.get("spec")
        spec_match = SPEC_RE.search(spec) if isinstance(spec, str) else SPEC_RE.search(path.name)
        date = meta.get("date") if isinstance(meta.get("date"), str) else _date_from_name(path.name)
        caption = meta.get("caption") if isinstance(meta.get("caption"), str) and meta.get("caption") else _caption_from_name(path.name)
        items.append(
            {
                "file": path.name,
                "src": f"screenshots/{path.name}",
                "caption": caption,
                "spec": spec_match.group(0).upper() if spec_match else None,
                "date": date,
                "width": size[0],
                "height": size[1],
                "indexed": path.name in index,
            }
        )
    for name in sorted(set(index) - {i["file"] for i in items}):
        ctx.error("gallery", f"{INDEX_FILE} lists {name}, which is not in {SCREENSHOTS_DIR}/")
    # newest first: dated entries by date, then the rest by file name (descending)
    items.sort(key=lambda i: (i["date"] or "", i["file"]), reverse=True)
    return {"dir": SCREENSHOTS_DIR, "items": items, "total": len(items)}
