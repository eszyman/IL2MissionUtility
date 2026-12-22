"""Make the small Map photos set: WebP tiles with the capture overlap trimmed.

    py -3 tools/mapcapture/compact_tiles.py [SRC] [DST] [--quality 90]

SRC defaults to References/MapCapture, DST to References/MapPhotos/MapCapture.
It also writes IL2MissionUtility-MapPhotos.zip next to DST (attach it to the
GitHub release). The zip holds References/MapCapture/..., so unzipping it
next to IL2MissionUtility.exe is all a user has to do.
SRC is only read. A stopped run can be started again; tiles already
written are kept. DST gets what the utility reads, nothing else:

    calibration.json, tiles/index.jsonl, tiles/*.webp          (close-up set)
    lod0/calibration.json, lod0/korea_editor_map.json,
    lod0/korea_editor_map_extents.png, lod0/tiles/...          (zoomed-out set)

Neighbouring captures overlap (10 % or more). Each tile edge that has a
neighbour is cut halfway into the overlap with it, rounded down, so kept
tiles meet with at most one pixel to spare and never leave a gap. An edge
with no neighbour (coast, map edge) keeps every pixel. The index gets the
new `z_left` / `x_top` and the tile's own `w` / `h` in pixels
(`editormap::TileRef`); tiles keep their full resolution.

Columns run west to east (z grows to the right of the picture); rows run
south to north (row 0 is the south edge, the top of a picture is `x_top`).
"""

import argparse
import json
import math
import os
import shutil
import sys
import zipfile
from concurrent.futures import ProcessPoolExecutor

from PIL import Image

LOD0_FILES = ("calibration.json", "korea_editor_map.json", "korea_editor_map_extents.png")


def read_set(src):
    cal = json.load(open(os.path.join(src, "calibration.json"), encoding="utf-8"))
    w, h = int(cal["viewport"][2]), int(cal["viewport"][3])
    tiles = []
    with open(os.path.join(src, "tiles", "index.jsonl"), encoding="utf-8") as f:
        for line in f:
            if line.strip():
                tiles.append(json.loads(line))
    return cal, w, h, tiles


def trims(cal, w, h, tiles):
    """(left, right, top, bottom) pixels to cut from each tile, by (row, col)."""
    mz, mx = float(cal["mpp_z"]), float(cal["mpp_x"])
    grid = {(t["row"], t["col"]): t for t in tiles}
    out = {}
    for (r, c), t in grid.items():
        def half(overlap_m, mpp):
            return max(0, math.floor(overlap_m / mpp / 2.0)) if overlap_m > 0 else 0

        left = right = top = bottom = 0
        if (r, c - 1) in grid:
            left = half(grid[(r, c - 1)]["z_left"] + w * mz - t["z_left"], mz)
        if (r, c + 1) in grid:
            right = half(t["z_left"] + w * mz - grid[(r, c + 1)]["z_left"], mz)
        if (r + 1, c) in grid:  # north neighbour: top rows of this picture
            top = half(t["x_top"] - (grid[(r + 1, c)]["x_top"] - h * mx), mx)
        if (r - 1, c) in grid:  # south neighbour: bottom rows
            bottom = half(grid[(r - 1, c)]["x_top"] - (t["x_top"] - h * mx), mx)
        if w - left - right < w // 4 or h - top - bottom < h // 4:
            left = right = top = bottom = 0  # odd capture: keep it whole
        out[(r, c)] = (left, right, top, bottom)
    return out


def convert(job):
    """One tile. Written to a .tmp name and renamed, so a stopped run leaves no
    half tile behind and the next run skips tiles already done."""
    src_png, dst_webp, box, quality = job
    if not os.path.exists(dst_webp):
        with Image.open(src_png) as im:
            im = im.convert("RGB").crop(box)
            im.save(dst_webp + ".tmp", "WEBP", quality=quality, method=6)
        os.replace(dst_webp + ".tmp", dst_webp)
    return os.path.getsize(src_png), os.path.getsize(dst_webp)


def compact(src, dst, quality, pool):
    cal, w, h, tiles = read_set(src)
    cut = trims(cal, w, h, tiles)
    mz, mx = float(cal["mpp_z"]), float(cal["mpp_x"])
    os.makedirs(os.path.join(dst, "tiles"), exist_ok=True)
    shutil.copy2(os.path.join(src, "calibration.json"), os.path.join(dst, "calibration.json"))
    jobs, index = [], []
    for t in sorted(tiles, key=lambda t: (t["row"], t["col"])):
        left, right, top, bottom = cut[(t["row"], t["col"])]
        name = os.path.splitext(t["file"])[0] + ".webp"
        box = (left, top, w - right, h - bottom)
        jobs.append((os.path.join(src, "tiles", t["file"]), os.path.join(dst, "tiles", name), box, quality))
        entry = dict(t)
        entry["file"] = name
        entry["z_left"] = t["z_left"] + left * mz
        entry["x_top"] = t["x_top"] - top * mx
        entry["w"] = box[2] - box[0]
        entry["h"] = box[3] - box[1]
        for key in ("cz", "cx"):
            entry.pop(key, None)  # centres of the old view; nothing reads them
        index.append(entry)
    before = after = 0
    for i, (a, b) in enumerate(pool.map(convert, jobs, chunksize=4), 1):
        before += a
        after += b
        if i % 200 == 0:
            print(f"  {src}: {i}/{len(jobs)}", flush=True)
    with open(os.path.join(dst, "tiles", "index.jsonl"), "w", encoding="utf-8", newline="\n") as f:
        for entry in index:
            f.write(json.dumps(entry) + "\n")
    print(f"{src}: {len(jobs)} tiles, {before / 1e6:.0f} MB -> {after / 1e6:.0f} MB", flush=True)
    return before, after


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("src", nargs="?", default="References/MapCapture")
    ap.add_argument("dst", nargs="?", default="References/MapPhotos/MapCapture")
    ap.add_argument("--quality", type=int, default=90)
    args = ap.parse_args()
    if os.path.abspath(args.src) == os.path.abspath(args.dst):
        sys.exit("DST must not be SRC")
    with ProcessPoolExecutor() as pool:
        a = compact(args.src, args.dst, args.quality, pool)
        lod_src, lod_dst = os.path.join(args.src, "lod0"), os.path.join(args.dst, "lod0")
        b = compact(lod_src, lod_dst, args.quality, pool)
        for name in LOD0_FILES:
            shutil.copy2(os.path.join(lod_src, name), os.path.join(lod_dst, name))
    print(f"total {(a[0] + b[0]) / 1e6:.0f} MB -> {(a[1] + b[1]) / 1e6:.0f} MB")
    print(f"zip {make_zip(args.dst)}")


def make_zip(dst):
    """IL2MissionUtility-MapPhotos.zip beside DST, holding References/MapCapture/.
    Stored, not deflated: WebP does not compress further."""
    path = os.path.join(os.path.dirname(os.path.abspath(dst)), "IL2MissionUtility-MapPhotos.zip")
    with zipfile.ZipFile(path + ".tmp", "w", zipfile.ZIP_STORED) as z:
        for root, _, files in os.walk(dst):
            for name in sorted(files):
                if name.endswith(".tmp"):
                    continue
                full = os.path.join(root, name)
                rel = os.path.relpath(full, dst).replace(os.sep, "/")
                z.write(full, "References/MapCapture/" + rel)
    os.replace(path + ".tmp", path)
    return f"{path} ({os.path.getsize(path) / 1e6:.0f} MB)"


if __name__ == "__main__":
    main()
