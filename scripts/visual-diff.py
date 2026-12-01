#!/usr/bin/env python3
"""Compare PNGs and write a transparent change overlay using ImageMagick for PNG I/O."""

import argparse
import json
import math
import re
import struct
import subprocess
from pathlib import Path


PINK = bytes((255, 73, 167, 255))
BLUE = bytes((107, 220, 255, 70))
RADIUS = 10
HALO_SPANS = tuple(
    (dy, math.isqrt(RADIUS**2 - dy**2)) for dy in range(-RADIUS, RADIUS + 1)
)
CHANGED_RUN = re.compile(b"\x01+")


def read_png(path):
    with path.open("rb") as source:
        header = source.read(24)
        if len(header) != 24 or header[:16] != b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR":
            raise ValueError(f"Not a PNG: {path}")
        width, height = struct.unpack(">II", header[16:])
        source.seek(0)
        rgb = subprocess.run(
            ["magick", "png:-", "-alpha", "off", "-colorspace", "sRGB", "-depth", "8", "rgb:-"],
            input=source.read(), stdout=subprocess.PIPE, check=True,
        ).stdout
    if len(rgb) != width * height * 3:
        raise ValueError(f"Unexpected RGB data size: {path}")
    return (width, height), rgb


def make_overlay(before, after, width, height, threshold):
    changed_count = 0
    rows = []
    for y in range(height):
        start = y * width * 3
        end = start + width * 3
        if before[start:end] == after[start:end]:
            continue
        mask = bytearray(width)
        for x, i in enumerate(range(start, end, 3)):
            dr = before[i] - after[i]
            dg = before[i + 1] - after[i + 1]
            db = before[i + 2] - after[i + 2]
            if math.sqrt(dr * dr + dg * dg + db * db) > threshold:
                mask[x] = 1
                changed_count += 1
        rows.extend((y, *match.span()) for match in CHANGED_RUN.finditer(mask))

    overlay = bytearray(width * height * 4)
    # The union of disks centered on one contiguous run is a span on each halo row.
    for y, start, end in rows:
        for dy, radius in HALO_SPANS:
            yy = y + dy
            if 0 <= yy < height:
                left = max(0, start - radius)
                right = min(width, end + radius)
                offset = yy * width
                overlay[4 * (offset + left):4 * (offset + right)] = BLUE * (right - left)
    for y, start, end in rows:
        offset = y * width
        overlay[4 * (offset + start):4 * (offset + end)] = PINK * (end - start)
    return changed_count, overlay


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("diff", type=Path)
    parser.add_argument("--threshold", type=float, required=True)
    args = parser.parse_args()
    if not math.isfinite(args.threshold) or args.threshold < 0:
        parser.error("--threshold must be a finite nonnegative number")

    try:
        (width, height), before = read_png(args.before)
        after_size, after = read_png(args.after)
        if (width, height) != after_size:
            raise ValueError(
                f"Image dimensions differ: {width}x{height} vs {after_size[0]}x{after_size[1]}"
            )
        changed, overlay = make_overlay(before, after, width, height, args.threshold)
        with args.diff.open("wb") as destination:
            subprocess.run(
                ["magick", "-size", f"{width}x{height}", "-depth", "8", "rgba:-", "png32:-"],
                input=overlay, stdout=destination, check=True,
            )
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"visual-diff: {error}\n")
    print(json.dumps({"changedPixels": changed, "totalPixels": width * height}))


if __name__ == "__main__":
    main()
