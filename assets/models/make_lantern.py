"""lantern.gltf 생성기 (M9 G2 테스트 모델). 직접 만든 것이라 라이선스 걱정 없음.

python assets/models/make_lantern.py   → assets/models/lantern.gltf

구성 (노드 계층):
  Lantern (y = 0)
  ├─ Base: 상자 0.6 m, 체커 텍스처(8×8 PNG, 기본색), 금속성·거칠기 텍스처(파란 채널 = 금속)
  └─ Glow (y = 0.75, 45° 회전): 팔면체, 발광(주황, 세기 40)
버퍼·이미지는 data URI(base64)로 파일 안에.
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


def octahedron(r):
    tips = [(r, 0, 0), (-r, 0, 0), (0, r, 0), (0, -r, 0), (0, 0, r), (0, 0, -r)]
    tris = [(0, 2, 4), (4, 2, 1), (1, 2, 5), (5, 2, 0), (4, 3, 0), (1, 3, 4), (5, 3, 1), (0, 3, 5)]
    pos, nor, uv, idx = [], [], [], []
    for a, b, c in tris:
        pa, pb, pc = tips[a], tips[b], tips[c]
        e1 = [pb[i] - pa[i] for i in range(3)]
        e2 = [pc[i] - pa[i] for i in range(3)]
        n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]]
        length = math.sqrt(sum(x * x for x in n))
        n = [x / length for x in n]
        for p in (pa, pb, pc):
            idx.append(len(pos))
            pos.append(list(p))
            nor.append(n)
            uv.append([0.5, 0.5])
    return pos, nor, uv, idx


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
    return {"primitives": [{"attributes": {"POSITION": p, "NORMAL": n, "TEXCOORD_0": t}, "indices": i, "material": material}]}


checker = png(8, 8, lambda x, y: (235, 225, 200, 255) if (x + y) % 2 == 0 else (60, 45, 35, 255))
# glTF 금속성·거칠기 텍스처: G = 거칠기, B = 금속성 (밝은 칸 = 매끈한 금속)
mr = png(8, 8, lambda x, y: (0, 60, 255, 255) if (x + y) % 2 == 0 else (0, 230, 0, 255))
uri = lambda data, mime: f"data:{mime};base64," + base64.b64encode(data).decode()

doc = {
    "asset": {"version": "2.0", "generator": "rustengine make_lantern.py"},
    "extensionsUsed": ["KHR_materials_emissive_strength"],
    "scene": 0,
    "scenes": [{"nodes": [0]}],
    "nodes": [
        {"name": "Lantern", "children": [1, 2]},
        {"name": "Base", "mesh": 0, "translation": [0, 0.3, 0]},
        {"name": "Glow", "mesh": 1, "translation": [0, 0.85, 0],
         "rotation": [0, math.sin(math.pi / 8), 0, math.cos(math.pi / 8)]},
    ],
    "meshes": [mesh(*cube(0.3), 0), mesh(*octahedron(0.2), 1)],
    "materials": [
        {"name": "Checker", "pbrMetallicRoughness": {
            "baseColorTexture": {"index": 0}, "metallicRoughnessTexture": {"index": 1},
            "metallicFactor": 1.0, "roughnessFactor": 1.0}},
        {"name": "Ember", "pbrMetallicRoughness": {"baseColorFactor": [1, 0.5, 0.15, 1], "metallicFactor": 0},
         "emissiveFactor": [1, 0.45, 0.1], "extensions": {"KHR_materials_emissive_strength": {"emissiveStrength": 40}}},
    ],
    "textures": [{"source": 0, "sampler": 0}, {"source": 1, "sampler": 0}],
    "samplers": [{"magFilter": 9728, "minFilter": 9728}],
    "images": [{"uri": uri(checker, "image/png")}, {"uri": uri(mr, "image/png")}],
    "accessors": accessors,
    "bufferViews": views,
    "buffers": [{"byteLength": len(buffer), "uri": uri(bytes(buffer), "application/octet-stream")}],
}
out = Path(__file__).with_name("lantern.gltf")
out.write_text(json.dumps(doc, indent=1), encoding="utf-8")
print(out, len(buffer), "bytes of geometry")
