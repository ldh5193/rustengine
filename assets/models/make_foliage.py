"""초목 모델 셋 (지형 초목용, 메시 하나 = 프리미티브 하나, 색은 Material3d로): python assets/models/make_foliage.py
  0 Pine  — 층층이 쌓은 원뿔 셋 (높이 약 4 m)
  1 Grass — 엇갈린 잎 카드 셋 (양면, 높이 0.5 m)
  2 Rock  — 울퉁불퉁한 낮은 다면체 (지름 약 1 m)
"""
import base64
import json
import math
import struct
from pathlib import Path


def cone(y0, y1, radius, sides):
    pos, nor, idx = [], [], []
    slope = radius / (y1 - y0)
    for i in range(sides):
        a0 = 2 * math.pi * i / sides
        a1 = 2 * math.pi * (i + 1) / sides
        am = (a0 + a1) / 2
        n = (math.cos(am), slope, math.sin(am))
        ln = math.sqrt(sum(c * c for c in n))
        n = tuple(c / ln for c in n)
        base = len(pos)
        pos += [(math.cos(a0) * radius, y0, math.sin(a0) * radius), (0.0, y1, 0.0),
                (math.cos(a1) * radius, y0, math.sin(a1) * radius)]
        nor += [n, n, n]
        idx += [base, base + 1, base + 2]
        base = len(pos)
        pos += [(0.0, y0, 0.0), (math.cos(a0) * radius, y0, math.sin(a0) * radius),
                (math.cos(a1) * radius, y0, math.sin(a1) * radius)]
        nor += [(0.0, -1.0, 0.0)] * 3
        idx += [base, base + 1, base + 2]
    return pos, nor, idx


def pine():
    pos, nor, idx = [], [], []
    for y0, y1, r in ((0.0, 0.6, 0.18), (0.5, 2.3, 1.3), (1.6, 3.2, 1.0), (2.6, 4.1, 0.7)):
        p, n, i = cone(y0, y1, r, 9)
        base = len(pos)
        pos += p
        nor += n
        idx += [base + k for k in i]
    return pos, nor, idx


def grass():
    pos, nor, idx = [], [], []
    for k in range(3):
        a = math.pi * k / 3
        dx, dz = math.cos(a) * 0.3, math.sin(a) * 0.3
        n = (-math.sin(a), 0.0, math.cos(a))
        base = len(pos)
        pos += [(-dx, 0.0, -dz), (dx, 0.0, dz), (dx * 0.6, 0.5, dz * 0.6), (-dx * 0.6, 0.5, -dz * 0.6)]
        nor += [n] * 4
        idx += [base, base + 1, base + 2, base, base + 2, base + 3]
    return pos, nor, idx


def rock():
    t = (1 + math.sqrt(5)) / 2
    verts = [(-1, t, 0), (1, t, 0), (-1, -t, 0), (1, -t, 0), (0, -1, t), (0, 1, t), (0, -1, -t), (0, 1, -t),
             (t, 0, -1), (t, 0, 1), (-t, 0, -1), (-t, 0, 1)]
    faces = [(0, 11, 5), (0, 5, 1), (0, 1, 7), (0, 7, 10), (0, 10, 11), (1, 5, 9), (5, 11, 4), (11, 10, 2), (10, 7, 6),
             (7, 1, 8), (3, 9, 4), (3, 4, 2), (3, 2, 6), (3, 6, 8), (3, 8, 9), (4, 9, 5), (2, 4, 11), (6, 2, 10),
             (8, 6, 7), (9, 8, 1)]
    bumps = [1.0, 0.85, 1.1, 0.9, 1.05, 0.8, 0.95, 1.1, 0.9, 1.0, 0.85, 1.05]
    v = []
    for (x, y, z), b in zip(verts, bumps):
        ln = math.sqrt(x * x + y * y + z * z)
        v.append((x / ln * 0.5 * b, max(y / ln * 0.35 * b, -0.1) + 0.1, z / ln * 0.5 * b))
    pos, nor, idx = [], [], []
    for a, b, c in faces:
        pa, pb, pc = v[a], v[b], v[c]
        u = [pb[i] - pa[i] for i in range(3)]
        w = [pc[i] - pa[i] for i in range(3)]
        n = (u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0])
        ln = math.sqrt(sum(x * x for x in n)) or 1.0
        n = tuple(x / ln for x in n)
        if n[0] * pa[0] + n[1] * (pa[1] - 0.1) + n[2] * pa[2] < 0:
            n = tuple(-x for x in n)
            pb, pc = pc, pb
        base = len(pos)
        pos += [pa, pb, pc]
        nor += [n] * 3
        idx += [base, base + 1, base + 2]
    return pos, nor, idx


def main():
    blob = bytearray()
    views, accessors = [], []

    def add(data, fmt, kind, comp, target, minmax=None):
        while len(blob) % 4:
            blob.append(0)
        offset = len(blob)
        for item in data:
            blob.extend(struct.pack(fmt, *item) if isinstance(item, (tuple, list)) else struct.pack(fmt, item))
        views.append({"buffer": 0, "byteOffset": offset, "byteLength": len(blob) - offset, "target": target})
        acc = {"bufferView": len(views) - 1, "componentType": comp, "count": len(data), "type": kind}
        if minmax:
            acc["min"], acc["max"] = minmax
        accessors.append(acc)
        return len(accessors) - 1

    meshes, nodes = [], []
    for name, make in (("Pine", pine), ("Grass", grass), ("Rock", rock)):
        pos, nor, idx = make()
        lo = [min(p[i] for p in pos) for i in range(3)]
        hi = [max(p[i] for p in pos) for i in range(3)]
        meshes.append({"name": name, "primitives": [{
            "attributes": {
                "POSITION": add(pos, "<3f", "VEC3", 5126, 34962, (lo, hi)),
                "NORMAL": add(nor, "<3f", "VEC3", 5126, 34962),
            },
            "indices": add(idx, "<I", "SCALAR", 5125, 34963),
        }]})
        nodes.append({"name": name, "mesh": len(meshes) - 1, "translation": [len(nodes) * 3.0, 0.0, 0.0]})
    gltf = {
        "asset": {"version": "2.0", "generator": "rustengine make_foliage.py"},
        "scene": 0,
        "scenes": [{"nodes": list(range(len(nodes)))}],
        "nodes": nodes,
        "meshes": meshes,
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{"byteLength": len(blob),
                     "uri": "data:application/octet-stream;base64," + base64.b64encode(bytes(blob)).decode()}],
    }
    out = Path(__file__).with_name("foliage.gltf")
    out.write_text(json.dumps(gltf, indent=1) + "\n", encoding="utf-8", newline="\n")
    print(out, len(blob), "bytes")


if __name__ == "__main__":
    main()
