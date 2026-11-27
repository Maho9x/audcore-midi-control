"""Turn the flat artwork into a rounded-corner app icon.

Outputs (all under new/assets):
  icon.png      256x256 rounded PNG (preview / docs)
  icon.ico      Windows icon, PNG-compressed frames 16/24/32/48/64/128/256
  icon64.rgba   raw RGBA8888 64x64, embedded into the Rust binary (window icon)

Run: python make-icon.py
"""

import io
import os
import struct

from PIL import Image, ImageDraw

HERE = os.path.dirname(os.path.abspath(__file__))
ASSETS = os.path.abspath(os.path.join(HERE, "..", "assets"))
SRC = os.path.join(ASSETS, "icon-source.bin")

RADIUS_RATIO = 0.23   # iOS-ish rounded square
SUPERSAMPLE = 4
SIZES = [256, 128, 64, 48, 32, 24, 16]


def rounded(img: Image.Image, radius_ratio: float = RADIUS_RATIO) -> Image.Image:
    img = img.convert("RGBA")
    w, h = img.size
    big = (w * SUPERSAMPLE, h * SUPERSAMPLE)
    mask = Image.new("L", big, 0)
    draw = ImageDraw.Draw(mask)
    radius = int(min(big) * radius_ratio)
    draw.rounded_rectangle([0, 0, big[0] - 1, big[1] - 1], radius=radius, fill=255)
    mask = mask.resize((w, h), Image.LANCZOS)
    out = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    out.paste(img, (0, 0), mask)
    return out


def write_ico(frames, path: str) -> None:
    """Write a Windows .ico with PNG-compressed frames (Vista+)."""
    blobs = []
    for frame in frames:
        buf = io.BytesIO()
        frame.save(buf, format="PNG", optimize=True)
        blobs.append(buf.getvalue())

    header = struct.pack("<HHH", 0, 1, len(frames))
    offset = len(header) + 16 * len(frames)
    entries = b""
    for frame, blob in zip(frames, blobs):
        w, h = frame.size
        entries += struct.pack(
            "<BBBBHHII",
            0 if w >= 256 else w,
            0 if h >= 256 else h,
            0,
            0,
            1,
            32,
            len(blob),
            offset,
        )
        offset += len(blob)
    with open(path, "wb") as fh:
        fh.write(header + entries + b"".join(blobs))


def main() -> None:
    src = Image.open(SRC)
    base = rounded(src)

    base.resize((256, 256), Image.LANCZOS).save(os.path.join(ASSETS, "icon.png"))

    frames = [base.resize((s, s), Image.LANCZOS) for s in SIZES]
    write_ico(frames, os.path.join(ASSETS, "icon.ico"))

    with open(os.path.join(ASSETS, "icon64.rgba"), "wb") as fh:
        fh.write(base.resize((64, 64), Image.LANCZOS).tobytes())

    px = base.load()
    w, h = base.size
    print("base:", base.size, "corner alpha:", px[0, 0][3], px[w - 1, h - 1][3])
    print("center:", px[w // 2, h // 2])
    print("ico:", os.path.getsize(os.path.join(ASSETS, "icon.ico")), "bytes,",
          len(SIZES), "frames")
    for name in ("icon.png", "icon.ico", "icon64.rgba"):
        print(" ", name, os.path.getsize(os.path.join(ASSETS, name)), "bytes")


if __name__ == "__main__":
    main()
