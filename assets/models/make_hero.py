"""hero.gltf 생성기 (M45 스켈레탈 애니메이션 테스트 캐릭터). 직접 만든 것이라 라이선스 걱정 없음.

python assets/models/make_hero.py   → assets/models/hero.gltf

상자 인형 (키 1.75 m, +Z를 봄). 상자마다 뼈 하나에 가중치 1로 묶었다.
뼈: Hips → Spine → Head, Spine → ArmL·ArmR, Hips → ThighL → ShinL, Hips → ThighR → ShinR.
클립: Idle(2초, 숨쉬기), Walk(1초), Run(0.6초, 앞으로 기욺), Wave(1초, 오른팔 흔들기).
프리미티브 셋(옷·피부·바지)이 같은 스킨을 쓴다. 버퍼는 data URI(base64)로 파일 안에.
"""
import base64
import json
import math
import struct
from pathlib import Path

BONES = [
    # 이름, 부모, 로컬 위치
    ("Hips", None, (0.0, 0.95, 0.0)),
    ("Spine", "Hips", (0.0, 0.1, 0.0)),
    ("Head", "Spine", (0.0, 0.45, 0.0)),
    ("ArmL", "Spine", (0.27, 0.4, 0.0)),
    ("ArmR", "Spine", (-0.27, 0.4, 0.0)),
    ("ThighL", "Hips", (0.1, -0.03, 0.0)),
    ("ShinL", "ThighL", (0.0, -0.43, 0.0)),
    ("ThighR", "Hips", (-0.1, -0.03, 0.0)),
    ("ShinR", "ThighR", (0.0, -0.43, 0.0)),
]
INDEX = {name: i for i, (name, _, _) in enumerate(BONES)}

# 프리미티브별 상자: (가운데, 크기, 뼈)
PARTS = {
    "cloth": [((0.0, 0.95, 0.0), (0.34, 0.2, 0.2), "Hips"), ((0.0, 1.27, 0.0), (0.4, 0.45, 0.22), "Spine")],
    "skin": [((0.0, 1.63, 0.0), (0.24, 0.26, 0.24), "Head"), ((0.27, 1.2, 0.0), (0.1, 0.5, 0.1), "ArmL"),
             ((-0.27, 1.2, 0.0), (0.1, 0.5, 0.1), "ArmR")],
    "pants": [((0.1, 0.7, 0.0), (0.14, 0.42, 0.14), "ThighL"), ((0.1, 0.27, 0.0), (0.12, 0.44, 0.12), "ShinL"),
              ((0.1, 0.04, 0.05), (0.13, 0.08, 0.24), "ShinL"), ((-0.1, 0.7, 0.0), (0.14, 0.42, 0.14), "ThighR"),
              ((-0.1, 0.27, 0.0), (0.12, 0.44, 0.12), "ShinR"), ((-0.1, 0.04, 0.05), (0.13, 0.08, 0.24), "ShinR")],
}
COLORS = {"cloth": [0.2, 0.35, 0.8, 1.0], "skin": [0.95, 0.75, 0.6, 1.0], "pants": [0.18, 0.16, 0.14, 1.0]}


def world_pos(name):
    x = y = z = 0.0
    while name:
        _, parent, (lx, ly, lz) = BONES[INDEX[name]]
        x, y, z = x + lx, y + ly, z + lz
        name = parent
    return x, y, z


def box(center, size):
    cx, cy, cz = center
    hx, hy, hz = (s / 2 for s in size)
    faces = [((1, 0, 0), (0, 0, -1), (0, 1, 0)), ((-1, 0, 0), (0, 0, 1), (0, 1, 0)),
             ((0, 1, 0), (1, 0, 0), (0, 0, -1)), ((0, -1, 0), (1, 0, 0), (0, 0, 1)),
             ((0, 0, 1), (1, 0, 0), (0, 1, 0)), ((0, 0, -1), (-1, 0, 0), (0, 1, 0))]
    pos, nor, idx = [], [], []
    for n, u, v in faces:
        base = len(pos)
        for su, sv in ((-1, -1), (1, -1), (1, 1), (-1, 1)):
            p = [n[i] + su * u[i] + sv * v[i] for i in range(3)]
            pos.append((cx + p[0] * hx, cy + p[1] * hy, cz + p[2] * hz))
            nor.append(n)
        idx += [base, base + 1, base + 2, base, base + 2, base + 3]
    return pos, nor, idx


def quat_x(deg):
    a = math.radians(deg) / 2
    return (math.sin(a), 0.0, 0.0, math.cos(a))


def quat_z(deg):
    a = math.radians(deg) / 2
    return (0.0, 0.0, math.sin(a), math.cos(a))


def mul(q, r):
    x1, y1, z1, w1 = q
    x2, y2, z2, w2 = r
    return (w1 * x2 + x1 * w2 + y1 * z2 - z1 * y2, w1 * y2 - x1 * z2 + y1 * w2 + z1 * x2,
            w1 * z2 + x1 * y2 - y1 * x2 + z1 * w2, w1 * w2 - x1 * x2 - y1 * y2 - z1 * z2)


def clips():
    out = {}
    steps = 16

    def cycle(length, rot, trans=None):
        times = [length * i / steps for i in range(steps + 1)]
        tracks = {}
        for bone, f in rot.items():
            tracks[(bone, "rotation")] = [f(2 * math.pi * i / steps) for i in range(steps + 1)]
        for bone, f in (trans or {}).items():
            tracks[(bone, "translation")] = [f(2 * math.pi * i / steps) for i in range(steps + 1)]
        return times, tracks

    hips = BONES[INDEX["Hips"]][2]
    out["Idle"] = cycle(2.0, {
        "Spine": lambda p: quat_x(2 * math.sin(p)),
        "ArmL": lambda p: quat_z(4 + 2 * math.sin(p)),
        "ArmR": lambda p: quat_z(-4 - 2 * math.sin(p)),
    })
    out["Walk"] = cycle(1.0, {
        "ThighL": lambda p: quat_x(-30 * math.sin(p)), "ThighR": lambda p: quat_x(30 * math.sin(p)),
        "ShinL": lambda p: quat_x(35 * max(0.0, math.sin(p))), "ShinR": lambda p: quat_x(35 * max(0.0, -math.sin(p))),
        "ArmL": lambda p: quat_x(25 * math.sin(p)), "ArmR": lambda p: quat_x(-25 * math.sin(p)),
    }, {"Hips": lambda p: (hips[0], hips[1] + 0.03 * abs(math.sin(p)), hips[2])})
    out["Run"] = cycle(0.6, {
        "Spine": lambda p: quat_x(15),
        "ThighL": lambda p: quat_x(-55 * math.sin(p)), "ThighR": lambda p: quat_x(55 * math.sin(p)),
        "ShinL": lambda p: quat_x(70 * max(0.0, math.sin(p))), "ShinR": lambda p: quat_x(70 * max(0.0, -math.sin(p))),
        "ArmL": lambda p: quat_x(50 * math.sin(p)), "ArmR": lambda p: quat_x(-50 * math.sin(p)),
    }, {"Hips": lambda p: (hips[0], hips[1] - 0.05 + 0.06 * abs(math.sin(p)), hips[2])})
    out["Wave"] = cycle(1.0, {
        "ArmR": lambda p: mul(quat_z(-150), quat_x(25 * math.sin(p))),
    })
    for name, side in (("StrafeL", 1), ("StrafeR", -1)):
        out[name] = cycle(0.8, {
            "ThighL": lambda p, s=side: quat_z(s * 20 * max(0.0, math.sin(p))),
            "ThighR": lambda p, s=side: quat_z(s * 20 * max(0.0, -math.sin(p))),
            "Spine": lambda p, s=side: quat_z(-s * 5),
        }, {"Hips": lambda p: (hips[0], hips[1] + 0.02 * abs(math.sin(p)), hips[2])})
    # 루트 모션용: 골반이 한 바퀴(1초)에 앞(+Z)으로 1 m
    out["Forward"] = cycle(1.0, {
        "ThighL": lambda p: quat_x(-30 * math.sin(p)), "ThighR": lambda p: quat_x(30 * math.sin(p)),
        "ShinL": lambda p: quat_x(35 * max(0.0, math.sin(p))), "ShinR": lambda p: quat_x(35 * max(0.0, -math.sin(p))),
    }, {"Hips": lambda p: (hips[0], hips[1] + 0.03 * abs(math.sin(p)), hips[2] + p / (2 * math.pi))})
    return out


def main():
    blob = bytearray()
    views, accessors = [], []

    def add(data, fmt, count, kind, comp, target=None, minmax=None):
        while len(blob) % 4:
            blob.append(0)
        offset = len(blob)
        for item in data:
            blob.extend(struct.pack(fmt, *item) if isinstance(item, (tuple, list)) else struct.pack(fmt, item))
        view = {"buffer": 0, "byteOffset": offset, "byteLength": len(blob) - offset}
        if target:
            view["target"] = target
        views.append(view)
        acc = {"bufferView": len(views) - 1, "componentType": comp, "count": count, "type": kind}
        if minmax:
            acc["min"], acc["max"] = minmax
        accessors.append(acc)
        return len(accessors) - 1

    primitives = []
    materials = []
    for part, boxes in PARTS.items():
        pos, nor, idx, joints, weights = [], [], [], [], []
        for center, size, bone in boxes:
            p, n, i = box(center, size)
            base = len(pos)
            pos += p
            nor += n
            idx += [base + k for k in i]
            joints += [(INDEX[bone], 0, 0, 0)] * len(p)
            weights += [(1.0, 0.0, 0.0, 0.0)] * len(p)
        lo = [min(v[i] for v in pos) for i in range(3)]
        hi = [max(v[i] for v in pos) for i in range(3)]
        materials.append({"name": part, "pbrMetallicRoughness": {"baseColorFactor": COLORS[part], "metallicFactor": 0.0,
                                                                  "roughnessFactor": 0.8}})
        primitives.append({
            "attributes": {
                "POSITION": add(pos, "<3f", len(pos), "VEC3", 5126, 34962, (lo, hi)),
                "NORMAL": add(nor, "<3f", len(nor), "VEC3", 5126, 34962),
                "JOINTS_0": add(joints, "<4H", len(joints), "VEC4", 5123, 34962),
                "WEIGHTS_0": add(weights, "<4f", len(weights), "VEC4", 5126, 34962),
            },
            "indices": add(idx, "<I", len(idx), "SCALAR", 5125, 34963),
            "material": len(materials) - 1,
        })
    inverse_binds = []
    for name, _, _ in BONES:
        x, y, z = world_pos(name)
        inverse_binds.append((1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, -x, -y, -z, 1))
    ibm = add(inverse_binds, "<16f", len(BONES), "MAT4", 5126)

    nodes = [{"name": "Rig", "children": [1, 2]}, {"name": "Body", "mesh": 0, "skin": 0}]
    for name, parent, (x, y, z) in BONES:
        nodes.append({"name": name, "translation": [x, y, z], "children": []})
    for i, (name, parent, _) in enumerate(BONES):
        if parent:
            nodes[2 + INDEX[parent]]["children"].append(2 + i)
    for n in nodes:
        if n.get("children") == []:
            del n["children"]

    animations = []
    for clip, (times, tracks) in clips().items():
        samplers, channels = [], []
        t_acc = add(times, "<f", len(times), "SCALAR", 5126, minmax=([times[0]], [times[-1]]))
        for (bone, path), values in tracks.items():
            fmt, kind = ("<4f", "VEC4") if path == "rotation" else ("<3f", "VEC3")
            v_acc = add(values, fmt, len(values), kind, 5126)
            samplers.append({"input": t_acc, "output": v_acc, "interpolation": "LINEAR"})
            channels.append({"sampler": len(samplers) - 1, "target": {"node": 2 + INDEX[bone], "path": path}})
        animations.append({"name": clip, "samplers": samplers, "channels": channels})

    gltf = {
        "asset": {"version": "2.0", "generator": "rustengine make_hero.py"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": nodes,
        "meshes": [{"name": "Body", "primitives": primitives}],
        "materials": materials,
        "skins": [{"name": "Skeleton", "joints": [2 + i for i in range(len(BONES))], "inverseBindMatrices": ibm,
                   "skeleton": 2}],
        "animations": animations,
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{"byteLength": len(blob),
                     "uri": "data:application/octet-stream;base64," + base64.b64encode(bytes(blob)).decode()}],
    }
    out = Path(__file__).with_name("hero.gltf")
    out.write_text(json.dumps(gltf, indent=1) + "\n", encoding="utf-8", newline="\n")
    print(out, len(blob), "bytes")


if __name__ == "__main__":
    main()
