"""지형 시험 에셋 생성기 (M49). 직접 만든 것이라 라이선스 걱정 없음.

python assets/terrain/make_terrain.py
  → assets/terrain/valley_height.png (129×129, 16비트 회색: 가운데 낮은 골짜기 + 둘레 언덕 + 북쪽 산)
  → assets/terrain/valley_splat.png  (129×129 RGBA: R 풀, G 흙길, B 바위(가파른 곳), A 모래(낮은 곳))
  → assets/terrain/grass.png, dirt.png, rock.png, sand.png (64×64 반복 텍스처)
"""
import math
import random
import struct
import zlib
from pathlib import Path

HERE = Path(__file__).parent
N = 129


def png(width, height, rows, color_type, depth):
    raw = b"".join(b"\x00" + row for row in rows)

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    header = struct.pack(">IIBBBBB", width, height, depth, color_type, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")


def height(x, z):
    u, v = x / (N - 1) * 2 - 1, z / (N - 1) * 2 - 1
    r = math.hypot(u, v)
    valley = 0.12 + 0.45 * max(0.0, r - 0.35) ** 1.3
    ridge = 0.06 * math.sin(u * 7.0) * math.cos(v * 5.0)
    mountain = 0.55 * math.exp(-((u - 0.1) ** 2 + (v + 0.75) ** 2) / 0.05)
    return max(0.0, min(1.0, valley + ridge * min(1.0, r * 2) + mountain))


heights = [[height(x, z) for x in range(N)] for z in range(N)]
rows16 = [b"".join(struct.pack(">H", int(round(h * 65535))) for h in row) for row in heights]
(HERE / "valley_height.png").write_bytes(png(N, N, rows16, 0, 16))


def slope(x, z):
    dx = heights[z][min(x + 1, N - 1)] - heights[z][max(x - 1, 0)]
    dz = heights[min(z + 1, N - 1)][x] - heights[max(z - 1, 0)][x]
    return math.hypot(dx, dz) * 20.0 / (2 * 128.0 / (N - 1))


splat_rows = []
for z in range(N):
    row = b""
    for x in range(N):
        h = heights[z][x]
        rock = max(0.0, min(1.0, (slope(x, z) - 0.35) * 3))
        sand = max(0.0, min(1.0, (0.13 - h) * 30)) * (1 - rock)
        path = max(0.0, 1.0 - abs(z - N // 2) / 3.0) * (1 - rock)
        grass = max(0.0, 1.0 - rock - sand - path)
        w = [grass, path, rock, sand]
        total = sum(w) or 1.0
        row += bytes(int(round(c / total * 255)) for c in w)
    splat_rows.append(row)
(HERE / "valley_splat.png").write_bytes(png(N, N, splat_rows, 6, 8))


def texture(name, base, noise):
    rng = random.Random(name)
    rows = []
    for _ in range(64):
        row = b""
        for _ in range(64):
            k = 1.0 + rng.uniform(-noise, noise)
            row += bytes(max(0, min(255, int(c * k))) for c in base) + b"\xff"
        rows.append(row)
    (HERE / f"{name}.png").write_bytes(png(64, 64, rows, 6, 8))


texture("grass", (90, 140, 60), 0.18)
texture("dirt", (130, 100, 70), 0.15)
texture("rock", (120, 118, 115), 0.25)
texture("sand", (200, 185, 140), 0.1)
print("terrain assets written")
