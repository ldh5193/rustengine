"""materials.gltf 생성기 (M47 재질 시험). 직접 만든 것이라 라이선스 걱정 없음.

python assets/models/make_materials.py   → assets/models/materials.gltf, assets/images/sky.png

노드 (x로 나란히):
  Bricks  (x = -1.5): 상자, 벽돌 기본색 + 노멀 맵(줄눈이 파인 모양) + 차폐(줄눈 어둡게)
  Leaf    (x = -0.5): 사각형 한 장, 잎 모양 알파 MASK(기준 0.5), 양면
  Glass   (x =  0.5): 상자, BLEND(알파 0.35) 파란 유리
  Screen  (x =  1.5): 상자, 발광 텍스처(줄무늬 글자판) 세기 3000 (cd/m²)
하늘 이미지: 2:1 equirect 하늘(위 파랑 → 지평선 밝음 → 땅 갈색, 동쪽 위 해 원반).
"""
import base64
import json
import math
import struct
import zlib
from pathlib import Path


def png(width, height, pixel):
    raw = b"".join(b"\x00" + b"".join(bytes(pixel(x, y)) for x in range(width)) for y in range(height))

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b""))


def cube(h):
    faces = [((1, 0, 0), (0, 0, -1), (0, 1, 0)), ((-1, 0, 0), (0, 0, 1), (0, 1, 0)),
             ((0, 1, 0), (1, 0, 0), (0, 0, -1)), ((0, -1, 0), (1, 0, 0), (0, 0, 1)),
             ((0, 0, 1), (1, 0, 0), (0, 1, 0)), ((0, 0, -1), (-1, 0, 0), (0, 1, 0))]
    pos, nor, uv, idx = [], [], [], []
    for n, u, v in faces:
        base = len(pos)
        for su, sv in [(-1, -1), (1, -1), (1, 1), (-1, 1)]:
            pos.append([(n[i] + u[i] * su + v[i] * sv) * h for i in range(3)])
            nor.append(list(n))
            uv.append([(su + 1) / 2, (1 - sv) / 2])
        idx += [base, base + 1, base + 2, base, base + 2, base + 3]
    return pos, nor, uv, idx


def quad(h):
    pos = [[-h, -h, 0], [h, -h, 0], [h, h, 0], [-h, h, 0]]
    return pos, [[0, 0, 1]] * 4, [[0, 1], [1, 1], [1, 0], [0, 0]], [0, 1, 2, 0, 2, 3]


buffer = bytearray()
views, accessors = [], []


def add(data, fmt, count, kind, target=None, minmax=None):
    while len(buffer) % 4:
        buffer.append(0)
    offset = len(buffer)
    buffer.extend(data)
    view = {"buffer": 0, "byteOffset": offset, "byteLength": len(data)}
    if target:
        view["target"] = target
    views.append(view)
    accessor = {"bufferView": len(views) - 1, "componentType": fmt, "count": count, "type": kind}
    if minmax:
        accessor["min"], accessor["max"] = minmax
    accessors.append(accessor)
    return len(accessors) - 1


def mesh(pos, nor, uv, idx, material):
    flat = lambda rows: b"".join(struct.pack("<" + "f" * len(r), *r) for r in rows)
    mins = [min(p[i] for p in pos) for i in range(3)]
    maxs = [max(p[i] for p in pos) for i in range(3)]
    p = add(flat(pos), 5126, len(pos), "VEC3", 34962, (mins, maxs))
    n = add(flat(nor), 5126, len(nor), "VEC3", 34962)
    t = add(flat(uv), 5126, len(uv), "VEC2", 34962)
    i = add(struct.pack("<" + "H" * len(idx), *idx), 5123, len(idx), "SCALAR", 34963)
    return {"primitives": [{"attributes": {"POSITION": p, "NORMAL": n, "TEXCOORD_0": t}, "indices": i,
                            "material": material}]}


S = 64


def brick_height(x, y):
    """줄눈(벽돌 사이 홈)은 0, 벽돌 면은 1, 가장자리는 기울기."""
    row = y // 16
    shift = 8 if row % 2 else 0
    bx = (x + shift) % 32
    by = y % 16
    edge = min(bx, 31 - bx, by, 15 - by)
    return min(edge / 2.0, 1.0)


def brick_color(x, y):
    h = brick_height(x, y)
    if h < 0.3:
        return (180, 175, 165, 255)
    tone = (x * 7 + y * 13) % 23
    return (150 + tone, 60 + tone // 2, 45, 255)


def brick_normal(x, y):
    dx = brick_height(min(x + 1, S - 1), y) - brick_height(max(x - 1, 0), y)
    dy = brick_height(x, min(y + 1, S - 1)) - brick_height(x, max(y - 1, 0))
    nx, ny, nz = -dx * 1.5, dy * 1.5, 1.0
    length = math.sqrt(nx * nx + ny * ny + nz * nz)
    return (int((nx / length * 0.5 + 0.5) * 255), int((ny / length * 0.5 + 0.5) * 255),
            int((nz / length * 0.5 + 0.5) * 255), 255)


def brick_occlusion(x, y):
    v = int(90 + 165 * brick_height(x, y))
    return (v, v, v, 255)


def leaf(x, y):
    u, v = (x + 0.5) / S * 2 - 1, (y + 0.5) / S * 2 - 1
    inside = (u * u) / 0.5 + (v * v) / 0.95 < 1.0 and abs(u) > 0.03
    green = 120 + int(60 * (1 - abs(v)))
    return (40, green, 30, 255 if inside else 0)


def screen(x, y):
    lit = (y // 8) % 2 == 0 and (x // 4) % 3 != 2 and 4 < x < S - 4
    return (40, 255, 140, 255) if lit else (10, 30, 20, 255)


def sky(x, y, w=512, h=256):
    lon = (x + 0.5) / w * 2 * math.pi - math.pi
    lat = math.pi / 2 - (y + 0.5) / h * math.pi
    if lat >= 0:
        t = math.sqrt(lat / (math.pi / 2))
        c = [70 + (180 - 70) * (1 - t), 120 + (210 - 120) * (1 - t), 200 + (235 - 200) * (1 - t)]
    else:
        t = math.sqrt(-lat / (math.pi / 2))
        c = [180 - 90 * t, 175 - 95 * t, 160 - 100 * t]
    sun_lon, sun_lat = 0.8, 0.5
    d = math.acos(max(-1.0, min(1.0, math.sin(lat) * math.sin(sun_lat)
                                + math.cos(lat) * math.cos(sun_lat) * math.cos(lon - sun_lon))))
    glow = max(0.0, 1.0 - d / 0.08)
    c = [min(255, v + 255 * glow) for v in c]
    return (int(c[0]), int(c[1]), int(c[2]), 255)


images = [
    png(S, S, brick_color), png(S, S, brick_normal), png(S, S, brick_occlusion), png(S, S, leaf), png(S, S, screen),
]
uri = lambda data, mime: f"data:{mime};base64," + base64.b64encode(data).decode()
doc = {
    "asset": {"version": "2.0", "generator": "rustengine make_materials.py"},
    "extensionsUsed": ["KHR_materials_emissive_strength"],
    "scene": 0,
    "scenes": [{"nodes": [0]}],
    "nodes": [
        {"name": "Samples", "children": [1, 2, 3, 4]},
        {"name": "Bricks", "mesh": 0, "translation": [-1.5, 0.4, 0]},
        {"name": "Leaf", "mesh": 1, "translation": [-0.5, 0.4, 0]},
        {"name": "Glass", "mesh": 2, "translation": [0.5, 0.4, 0]},
        {"name": "Screen", "mesh": 3, "translation": [1.5, 0.4, 0]},
    ],
    "meshes": [mesh(*cube(0.4), 0), mesh(*quad(0.4), 1), mesh(*cube(0.35), 2), mesh(*cube(0.35), 3)],
    "materials": [
        {"name": "Bricks", "pbrMetallicRoughness": {"baseColorTexture": {"index": 0}, "metallicFactor": 0,
                                                    "roughnessFactor": 0.9},
         "normalTexture": {"index": 1, "scale": 1.0}, "occlusionTexture": {"index": 2, "strength": 1.0}},
        {"name": "Leaf", "pbrMetallicRoughness": {"baseColorTexture": {"index": 3}, "metallicFactor": 0,
                                                  "roughnessFactor": 0.7},
         "alphaMode": "MASK", "alphaCutoff": 0.5, "doubleSided": True},
        {"name": "Glass", "pbrMetallicRoughness": {"baseColorFactor": [0.4, 0.65, 1.0, 0.35], "metallicFactor": 0,
                                                   "roughnessFactor": 0.05},
         "alphaMode": "BLEND"},
        {"name": "Screen", "pbrMetallicRoughness": {"baseColorFactor": [0.05, 0.05, 0.05, 1], "metallicFactor": 0},
         "emissiveFactor": [1, 1, 1], "emissiveTexture": {"index": 4},
         "extensions": {"KHR_materials_emissive_strength": {"emissiveStrength": 3000}}},
    ],
    "textures": [{"source": i, "sampler": 0} for i in range(5)],
    "samplers": [{"magFilter": 9729, "minFilter": 9729}],
    "images": [{"uri": uri(data, "image/png")} for data in images],
    "accessors": accessors,
    "bufferViews": views,
    "buffers": [{"byteLength": len(buffer), "uri": uri(bytes(buffer), "application/octet-stream")}],
}
out = Path(__file__).with_name("materials.gltf")
out.write_text(json.dumps(doc, indent=1) + "\n", encoding="utf-8", newline="\n")
sky_png = Path(__file__).parent.parent / "images" / "sky.png"
sky_png.write_bytes(png(512, 256, sky))
print(out, len(buffer), "bytes;", sky_png)
