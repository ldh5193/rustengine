"""arena.gltf 생성기 (M46 3D 캐릭터 시험장). 직접 만든 것이라 라이선스 걱정 없음.

python assets/models/make_arena.py   → assets/models/arena.gltf

메시 하나(프리미티브 둘: 바닥 회색, 구조물 모래색). `MeshCollider3d`로 삼각형 메시 콜라이더가 된다.
- 바닥 40×40 m (y = 0)
- 계단: x -2..2, z 0 → -4, 8칸 × 0.2 m, 위 발판 z -4..-8 (높이 1.6 m)
- 경사로: x 4..8, z 0 → -6에서 2 m 오름 (약 18°), 위 발판 z -6..-9
- 가파른 경사: x -8..-4, z 0 → -2에서 3 m 오름 (약 56°, 걸어 오를 수 없음)
- 벽: x -3..3, z 11..11.5, 높이 3 m (시작 자리 뒤, 카메라가 막힌다)
"""
import base64
import json
import struct
from pathlib import Path


def quad(a, b, c, d):
    """반시계 사각형 하나 (a b c d)."""
    ax, ay, az = a
    bx, by, bz = b
    cx, cy, cz = c
    u = (bx - ax, by - ay, bz - az)
    v = (cx - ax, cy - ay, cz - az)
    n = (u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0])
    length = sum(x * x for x in n) ** 0.5 or 1.0
    n = tuple(x / length for x in n)
    return [a, b, c, d], [n] * 4, [0, 1, 2, 0, 2, 3]


def tri(a, b, c):
    """반시계 삼각형 하나."""
    points, normals, _ = quad(a, b, c, c)
    return points[:3], normals[:3], [0, 1, 2]


def box(lo, hi):
    (x0, y0, z0), (x1, y1, z1) = lo, hi
    return [
        quad((x0, y1, z1), (x1, y1, z1), (x1, y1, z0), (x0, y1, z0)),  # 위
        quad((x0, y0, z1), (x1, y0, z1), (x1, y1, z1), (x0, y1, z1)),  # +z
        quad((x1, y0, z0), (x0, y0, z0), (x0, y1, z0), (x1, y1, z0)),  # -z
        quad((x1, y0, z1), (x1, y0, z0), (x1, y1, z0), (x1, y1, z1)),  # +x
        quad((x0, y0, z0), (x0, y0, z1), (x0, y1, z1), (x0, y1, z0)),  # -x
    ]


def ramp(x0, x1, z0, z1, rise):
    """z0(높이 0)에서 z1(높이 rise)로 오르는 경사 + 옆면."""
    return [
        quad((x0, 0, z0), (x1, 0, z0), (x1, rise, z1), (x0, rise, z1)),
        tri((x1, 0, z0), (x1, 0, z1), (x1, rise, z1)),
        tri((x0, 0, z1), (x0, 0, z0), (x0, rise, z1)),
    ]


def main():
    floor = [quad((-20, 0, 20), (20, 0, 20), (20, 0, -20), (-20, 0, -20))]
    parts = []
    for i in range(8):
        parts += box((-2, 0, -0.5 * (i + 1)), (2, 0.2 * (i + 1), -0.5 * i))
    parts += box((-2, 0, -8), (2, 1.6, -4))
    parts += ramp(4, 8, 0, -6, 2.0)
    parts += box((4, 0, -9), (8, 2.0, -6))
    parts += ramp(-8, -4, 0, -2, 3.0)
    parts += box((-8, 0, -3), (-4, 3.0, -2))
    parts += box((-3, 0, 11), (3, 3.0, 11.5))

    blob = bytearray()
    views, accessors, primitives = [], [], []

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

    for material, quads in ((0, floor), (1, parts)):
        pos, nor, idx = [], [], []
        for p, n, i in quads:
            base = len(pos)
            pos += p
            nor += n
            idx += [base + k for k in i]
        lo = [min(v[k] for v in pos) for k in range(3)]
        hi = [max(v[k] for v in pos) for k in range(3)]
        primitives.append({
            "attributes": {"POSITION": add(pos, "<3f", "VEC3", 5126, 34962, (lo, hi)),
                           "NORMAL": add(nor, "<3f", "VEC3", 5126, 34962)},
            "indices": add(idx, "<I", "SCALAR", 5125, 34963),
            "material": material,
        })
    gltf = {
        "asset": {"version": "2.0", "generator": "rustengine make_arena.py"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [{"name": "Arena", "mesh": 0}],
        "meshes": [{"name": "Arena", "primitives": primitives}],
        "materials": [
            {"name": "ground", "pbrMetallicRoughness": {"baseColorFactor": [0.42, 0.45, 0.42, 1], "metallicFactor": 0,
                                                       "roughnessFactor": 0.95}},
            {"name": "stone", "pbrMetallicRoughness": {"baseColorFactor": [0.78, 0.66, 0.48, 1], "metallicFactor": 0,
                                                      "roughnessFactor": 0.85}},
        ],
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{"byteLength": len(blob),
                     "uri": "data:application/octet-stream;base64," + base64.b64encode(bytes(blob)).decode()}],
    }
    out = Path(__file__).with_name("arena.gltf")
    out.write_text(json.dumps(gltf, indent=1) + "\n", encoding="utf-8", newline="\n")
    print(out, len(blob), "bytes")


if __name__ == "__main__":
    main()
