"""데칼 이미지 둘: rune.png(빛나는 원·문양, 사당 길잡이), scorch.png(그을린 자국). python assets/images/make_decals.py"""
import math
import struct
import zlib
from pathlib import Path

SIZE = 128
HERE = Path(__file__).parent


def write_png(path, pixels):
    rows = b"".join(b"\x00" + bytes(c for px in row for c in px) for row in pixels)
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)
    header = struct.pack(">IIBBBBB", SIZE, SIZE, 8, 6, 0, 0, 0)
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b""))


def noise(x, y):
    n = math.sin(x * 12.9898 + y * 78.233) * 43758.5453
    return n - math.floor(n)


def rune(x, y):
    r = math.hypot(x, y)
    a = math.atan2(y, x)
    ring = max(0.0, 1.0 - abs(r - 0.82) / 0.05) + max(0.0, 1.0 - abs(r - 0.62) / 0.03)
    spokes = max(0.0, 1.0 - abs(math.sin(a * 3.0)) * r * 8.0) if 0.15 < r < 0.62 else 0.0
    dots = max(0.0, 1.0 - math.hypot(r - 0.72, math.sin(a * 6.0) * 0.6) / 0.05)
    alpha = min(1.0, ring + spokes * 0.8 + dots) * (1.0 if r < 0.9 else 0.0)
    return (255, 255, 255, int(alpha * 255))


def scorch(x, y):
    r = math.hypot(x, y) + (noise(x, y) - 0.5) * 0.15
    alpha = max(0.0, min(1.0, (0.95 - r) / 0.5))
    dark = int(20 + 30 * noise(y, x))
    return (dark, dark - 5 if dark > 5 else 0, dark - 10 if dark > 10 else 0, int(alpha * 230))


def main():
    for name, f in (("rune.png", rune), ("scorch.png", scorch)):
        pixels = [[f((i + 0.5) / SIZE * 2 - 1, (j + 0.5) / SIZE * 2 - 1) for i in range(SIZE)] for j in range(SIZE)]
        write_png(HERE / name, pixels)
        print("wrote", name)


if __name__ == "__main__":
    main()
