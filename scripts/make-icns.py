#!/usr/bin/env python3
"""Builds assets/Quaoar.icns from the PNGs in assets/icons.

An .icns file is a big-endian container: b"icns", total length, then entries
of (4-byte type, length including the 8-byte header, PNG data). Modern macOS
reads PNG payloads for these types.
"""
import pathlib
import struct
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
ICONS = ROOT / "assets" / "icons"

# icns type -> pixel size of the PNG it holds
TYPES = {
    "icp4": 16, "icp5": 32, "icp6": 64,
    "ic07": 128, "ic08": 256, "ic09": 512, "ic10": 1024,
    "ic11": 32, "ic12": 64, "ic13": 256, "ic14": 512,  # @2x variants
}


def main(out: pathlib.Path) -> None:
    body = b""
    for kind, size in TYPES.items():
        png = (ICONS / f"quaoar-{size}.png").read_bytes()
        body += kind.encode("ascii") + struct.pack(">I", len(png) + 8) + png
    out.write_bytes(b"icns" + struct.pack(">I", len(body) + 8) + body)
    print(f"wrote {out} ({len(body) + 8} bytes)")


if __name__ == "__main__":
    main(pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "assets" / "Quaoar.icns")
