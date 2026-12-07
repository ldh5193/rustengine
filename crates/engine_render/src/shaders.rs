//! WGSL 셰이더.

/// 스프라이트: 인스턴스 하나 = 사각형 하나 (정점 버퍼 없음).
pub const SPRITE: &str = r"
struct Camera {
    // 월드 단위(카메라 기준) → 클립 좌표 배율: (2·zoom/너비, 2·zoom/높이)
    scale: vec2<f32>,
    // 묶음 원점 (카메라 기준). 낱개 스프라이트는 0
    offset: vec2<f32>,
};
@group(0) @binding(0) var<uniform> camera: Camera;
@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var image_sampler: sampler;

struct Instance {
    @location(0) center: vec2<f32>,
    @location(1) size: vec2<f32>,
    @location(2) axis: vec2<f32>,      // (cos θ, sin θ)
    @location(3) anchor: vec2<f32>,
    @location(4) color: vec4<f32>,
    @location(5) uv_min: vec2<f32>,
    @location(6) uv_max: vec2<f32>,
};

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32, inst: Instance) -> VsOut {
    // 사각형 두 삼각형: (0,0) (1,0) (1,1) / (0,0) (1,1) (0,1)
    var corners = array<vec2<f32>, 6>(
        vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(1.0, 1.0),
        vec2(0.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 1.0),
    );
    let corner = corners[index];
    let local = (corner - inst.anchor) * inst.size;
    let rotated = vec2(
        local.x * inst.axis.x - local.y * inst.axis.y,
        local.x * inst.axis.y + local.y * inst.axis.x,
    );
    var out: VsOut;
    out.position = vec4((inst.center + rotated + camera.offset) * camera.scale, 0.0, 1.0);
    // 텍스처 v는 아래로 증가하므로 뒤집는다.
    out.uv = mix(inst.uv_min, inst.uv_max, vec2(corner.x, 1.0 - corner.y));
    out.color = inst.color;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return textureSample(image, image_sampler, in.uv) * in.color;
}
";

/// 디버그 선: 정점 = (카메라 기준 위치, 색).
pub const LINES: &str = r"
struct Camera {
    scale: vec2<f32>,
    _pad: vec2<f32>,
};
@group(0) @binding(0) var<uniform> camera: Camera;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_main(@location(0) position: vec2<f32>, @location(1) color: vec4<f32>) -> VsOut {
    var out: VsOut;
    out.position = vec4(position * camera.scale, 0.0, 1.0);
    out.color = color;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return in.color;
}
";

/// 3D 디버그 선 (카메라 기준 위치, 깊이 테스트).
pub const LINES3D: &str = r"
struct Camera {
    view_proj: mat4x4<f32>,
};
@group(0) @binding(0) var<uniform> camera: Camera;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_main(@location(0) position: vec3<f32>, @location(1) color: vec4<f32>) -> VsOut {
    var out: VsOut;
    out.position = camera.view_proj * vec4(position, 1.0);
    out.color = color;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return in.color;
}
";

/// 2D 점광원: 인스턴스 하나 = 빛 하나, 반지름 안에서 (1 - d²)²로 줄어드는 빛을 더한다.
pub const LIGHT2D: &str = r"
struct Camera {
    scale: vec2<f32>,
    offset: vec2<f32>,
};
@group(0) @binding(0) var<uniform> camera: Camera;
@group(1) @binding(0) var normals: texture_2d<f32>;

struct Light {
    @location(0) center: vec2<f32>,
    @location(1) radius: f32,
    @location(2) height: f32,
    @location(3) color: vec4<f32>,
};

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) radius: f32,
    @location(3) height: f32,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32, light: Light) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0),
        vec2(-1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, 1.0),
    );
    let corner = corners[index];
    var out: VsOut;
    out.position = vec4((light.center + corner * light.radius) * camera.scale, 0.0, 1.0);
    out.local = corner;
    out.color = light.color;
    out.radius = light.radius;
    out.height = light.height;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let f = clamp(1.0 - dot(in.local, in.local), 0.0, 1.0);
    var shade = 1.0;
    let n = textureLoad(normals, vec2<i32>(in.position.xy), 0);
    if (n.a > 0.5) {
        let normal = normalize(n.rgb * 2.0 - 1.0);
        let to_light = normalize(vec3(-in.local * in.radius, in.height));
        shade = max(dot(normal, to_light), 0.0);
    }
    return vec4(in.color.rgb * f * f * shade, 1.0);
}
";

/// 조명 텍스처를 메인 텍스처에 곱한다 (화면 전체 삼각형, 블렌드 = 대상 × 원본).
pub const LIGHT2D_APPLY: &str = r"
@group(0) @binding(0) var light: texture_2d<f32>;
@group(0) @binding(1) var light_sampler: sampler;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VsOut {
    let uv = vec2(f32((index << 1u) & 2u), f32(index & 2u));
    var out: VsOut;
    out.position = vec4(uv * vec2(2.0, -2.0) + vec2(-1.0, 1.0), 0.0, 1.0);
    out.uv = uv;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return vec4(textureSample(light, light_sampler, in.uv).rgb, 1.0);
}
";

/// 메인 텍스처 → 창 서피스 복사 (화면 전체 삼각형 하나).
pub const BLIT: &str = r"
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var source_sampler: sampler;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VsOut {
    let uv = vec2(f32((index << 1u) & 2u), f32(index & 2u));
    var out: VsOut;
    out.position = vec4(uv * vec2(2.0, -2.0) + vec2(-1.0, 1.0), 0.0, 1.0);
    out.uv = uv;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return textureSample(source, source_sampler, in.uv);
}
";

/// 3D PBR: 금속성·거칠기, Cook-Torrance + 램버트. 출력은 노출을 곱한 선형 HDR.
pub const PBR: &str = r"
const MAX_DIR: u32 = 4u;
const MAX_POINT: u32 = 16u;
const PI: f32 = 3.14159265;

struct Frame {
    view_proj: mat4x4<f32>,
    ambient: vec4<f32>,            // rgb = 색 × 밝기(cd/m²)
    params: vec4<f32>,             // x = 노출, y = 해 수, z = 점광원 수
    dir_dirs: array<vec4<f32>, 4>, // 빛이 오는 쪽(표면 → 빛), 길이 1
    dir_colors: array<vec4<f32>, 4>, // 색 × lux
    point_pos: array<vec4<f32>, 16>, // xyz = 카메라 기준 위치, w = 범위
    point_colors: array<vec4<f32>, 16>, // 색 × 광도(cd = lm / 4π)
    shadow_view_proj: mat4x4<f32>, // 해 그림자 (G3)
    shadow_params: vec4<f32>,      // x = 켬, y = 바이어스, z = 텍셀 크기
};
@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var shadow_map: texture_depth_2d;
@group(0) @binding(2) var shadow_sampler: sampler_comparison;

struct Object {
    model: mat4x4<f32>,
    normal: mat4x4<f32>,
    base_color: vec4<f32>,
    emissive: vec4<f32>,
    params: vec4<f32>,            // x = 금속성, y = 거칠기, z = unlit
};
@group(1) @binding(0) var<uniform> object: Object;
@group(2) @binding(0) var base_tex: texture_2d<f32>;
@group(2) @binding(1) var base_samp: sampler;
@group(3) @binding(0) var mr_tex: texture_2d<f32>;
@group(3) @binding(1) var mr_samp: sampler;

struct VsIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
};
struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
};

@vertex
fn vs_main(in: VsIn) -> VsOut {
    let world = object.model * vec4(in.position, 1.0);
    var out: VsOut;
    out.clip = frame.view_proj * world;
    out.world = world.xyz;
    out.normal = (object.normal * vec4(in.normal, 0.0)).xyz;
    out.uv = in.uv;
    return out;
}

fn d_ggx(noh: f32, a: f32) -> f32 {
    let a2 = a * a;
    let f = (noh * a2 - noh) * noh + 1.0;
    return a2 / (PI * f * f);
}

fn v_smith(nov: f32, nol: f32, a: f32) -> f32 {
    let a2 = a * a;
    let gv = nol * sqrt(nov * nov * (1.0 - a2) + a2);
    let gl = nov * sqrt(nol * nol * (1.0 - a2) + a2);
    return 0.5 / max(gv + gl, 1e-5);
}

fn f_schlick(voh: f32, f0: vec3<f32>) -> vec3<f32> {
    return f0 + (vec3(1.0) - f0) * pow(1.0 - voh, 5.0);
}

/// 빛 하나: BRDF × cos (빛 세기는 밖에서 곱한다)
fn shade(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, diffuse: vec3<f32>, f0: vec3<f32>, a: f32) -> vec3<f32> {
    let h = normalize(v + l);
    let nol = clamp(dot(n, l), 0.0, 1.0);
    let nov = clamp(abs(dot(n, v)), 1e-4, 1.0);
    let noh = clamp(dot(n, h), 0.0, 1.0);
    let voh = clamp(dot(v, h), 0.0, 1.0);
    let specular = d_ggx(noh, a) * v_smith(nov, nol, a) * f_schlick(voh, f0);
    return (diffuse / PI + specular) * nol;
}

/// 해 그림자 (그림자 맵 + PCF)
fn sun_visibility(world: vec3<f32>, n: vec3<f32>) -> f32 {
    if (frame.shadow_params.x < 0.5) {
        return 1.0;
    }
    // 법선 방향으로 살짝 밀어 그림자 여드름(acne) 방지
    let p = frame.shadow_view_proj * vec4(world + n * frame.shadow_params.y, 1.0);
    let uv = vec2(p.x * 0.5 + 0.5, -p.y * 0.5 + 0.5);
    if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0 || p.z > 1.0 || p.z < 0.0) {
        return 1.0;
    }
    // 4×4 PCF: 반 텍셀 어긋난 자리를 비교 샘플러(하드웨어 2×2 섞기)로 → 계단 없이 부드러운 가장자리
    let texel = frame.shadow_params.z;
    var lit = 0.0;
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            let offset = (vec2(f32(x), f32(y)) - 1.5) * texel;
            lit += textureSampleCompareLevel(shadow_map, shadow_sampler, uv + offset, p.z);
        }
    }
    return lit / 16.0;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let base = object.base_color * textureSample(base_tex, base_samp, in.uv);
    if (object.params.z > 0.5) {
        return vec4(base.rgb, 1.0);
    }
    let mr = textureSample(mr_tex, mr_samp, in.uv);
    let metallic = clamp(object.params.x * mr.b, 0.0, 1.0);
    let roughness = clamp(object.params.y * mr.g, 0.045, 1.0);
    let a = roughness * roughness;
    let n = normalize(in.normal);
    let v = normalize(-in.world);
    let diffuse = base.rgb * (1.0 - metallic);
    let f0 = mix(vec3(0.04), base.rgb, metallic);

    var color = vec3(0.0);
    let dirs = u32(frame.params.y);
    for (var i = 0u; i < min(dirs, MAX_DIR); i++) {
        var light = frame.dir_colors[i].rgb * shade(n, v, frame.dir_dirs[i].xyz, diffuse, f0, a);
        if (i == 0u) {
            light *= sun_visibility(in.world, n);
        }
        color += light;
    }
    let points = u32(frame.params.z);
    for (var i = 0u; i < min(points, MAX_POINT); i++) {
        let to_light = frame.point_pos[i].xyz - in.world;
        let d2 = max(dot(to_light, to_light), 1e-4);
        let range = frame.point_pos[i].w;
        let ratio = d2 / (range * range);
        let window = clamp(1.0 - ratio * ratio, 0.0, 1.0);
        let attenuation = window * window / d2;
        color += frame.point_colors[i].rgb * attenuation * shade(n, v, to_light / sqrt(d2), diffuse, f0, a);
    }
    // 하늘빛: 확산 + 간단한 정반사 근사
    color += frame.ambient.rgb * (diffuse + f0 * (1.0 - roughness) * 0.5);
    color += object.emissive.rgb;
    return vec4(color * frame.params.x, 1.0);
}
";

/// 그림자 맵: 깊이만 쓴다 (해 시점 직교 투영).
pub const SHADOW: &str = r"
struct Shadow { view_proj: mat4x4<f32> };
@group(0) @binding(0) var<uniform> shadow: Shadow;
struct Object {
    model: mat4x4<f32>,
    normal: mat4x4<f32>,
    base_color: vec4<f32>,
    emissive: vec4<f32>,
    params: vec4<f32>,
};
@group(1) @binding(0) var<uniform> object: Object;

@vertex
fn vs_main(@location(0) position: vec3<f32>) -> @builtin(position) vec4<f32> {
    return shadow.view_proj * object.model * vec4(position, 1.0);
}
";

/// 톤매핑: HDR → ACES 근사 → sRGB 메인 텍스처에 알파 합성.
pub const TONEMAP: &str = r"
@group(0) @binding(0) var hdr: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    // 화면을 덮는 삼각형 하나
    let uv = vec2(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4(uv * 2.0 - 1.0, 0.0, 1.0);
}

fn aces(x: vec3<f32>) -> vec3<f32> {
    return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), vec3(0.0), vec3(1.0));
}

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let c = textureLoad(hdr, vec2<i32>(position.xy), 0);
    return vec4(aces(c.rgb), c.a);
}
";

/// 효과·머티리얼 스프라이트의 앞부분: 정점 셰이더와 `MaterialInput`·`sample`. 뒤에 `material` 함수와 [`SPRITE_FX_TAIL`]을 붙인다.
pub const SPRITE_FX_HEAD: &str = r"
struct Camera {
    scale: vec2<f32>,
    offset: vec2<f32>,
};
@group(0) @binding(0) var<uniform> camera: Camera;
@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var image_sampler: sampler;

struct Instance {
    @location(0) center: vec2<f32>,
    @location(1) size: vec2<f32>,
    @location(2) axis: vec2<f32>,
    @location(3) anchor: vec2<f32>,
    @location(4) color: vec4<f32>,
    @location(5) uv_min: vec2<f32>,
    @location(6) uv_max: vec2<f32>,
    @location(7) flash: vec4<f32>,
    @location(8) outline: vec4<f32>,
    @location(9) dissolve: vec4<f32>,
    @location(10) params0: vec4<f32>,
    @location(11) params1: vec4<f32>,
    @location(12) extra: vec4<f32>,
};

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) flash: vec4<f32>,
    @location(3) outline: vec4<f32>,
    @location(4) dissolve: vec4<f32>,
    @location(5) params0: vec4<f32>,
    @location(6) params1: vec4<f32>,
    @location(7) extra: vec4<f32>,
    @location(8) local: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32, inst: Instance) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(1.0, 1.0),
        vec2(0.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 1.0),
    );
    let corner = corners[index];
    let local = (corner - inst.anchor) * inst.size;
    let rotated = vec2(
        local.x * inst.axis.x - local.y * inst.axis.y,
        local.x * inst.axis.y + local.y * inst.axis.x,
    );
    var out: VsOut;
    out.position = vec4((inst.center + rotated + camera.offset) * camera.scale, 0.0, 1.0);
    out.uv = mix(inst.uv_min, inst.uv_max, vec2(corner.x, 1.0 - corner.y));
    out.color = inst.color;
    out.flash = inst.flash;
    out.outline = inst.outline;
    out.dissolve = inst.dissolve;
    out.params0 = inst.params0;
    out.params1 = inst.params1;
    out.extra = inst.extra;
    out.local = corner;
    return out;
}

/// 사용자 머티리얼이 받는 값.
struct MaterialInput {
    /// 이미지 UV
    uv: vec2<f32>,
    /// 스프라이트 사각형 안 위치 (0~1, 왼쪽 아래 0)
    local: vec2<f32>,
    /// Sprite.color
    color: vec4<f32>,
    /// SpriteMaterial.params[0..4]
    params0: vec4<f32>,
    /// SpriteMaterial.params[4..8]
    params1: vec4<f32>,
    /// 게임 시간 (초)
    time: f32,
};

/// 스프라이트 이미지의 한 점.
fn sample(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(image, image_sampler, uv, 0.0);
}
";

/// 내장 머티리얼: 이미지 × 색.
pub const SPRITE_FX_DEFAULT: &str = r"
fn material(m: MaterialInput) -> vec4<f32> {
    return sample(m.uv) * m.color;
}
";

/// 효과(외곽선·디졸브·번쩍임)를 머티리얼 결과에 입힌다.
pub const SPRITE_FX_TAIL: &str = r"
fn fx_hash(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2(0.1031, 0.1030));
    let r = q + dot(q, q.yx + 33.33);
    return fract((r.x + r.y) * r.x);
}

fn fx_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let s = f * f * (3.0 - 2.0 * f);
    let a = fx_hash(i);
    let b = fx_hash(i + vec2(1.0, 0.0));
    let c = fx_hash(i + vec2(0.0, 1.0));
    let d = fx_hash(i + vec2(1.0, 1.0));
    return mix(mix(a, b, s.x), mix(c, d, s.x), s.y);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    var m: MaterialInput;
    m.uv = in.uv;
    m.local = in.local;
    m.color = in.color;
    m.params0 = in.params0;
    m.params1 = in.params1;
    m.time = in.extra.x;
    var c = material(m);
    let dims = vec2<f32>(textureDimensions(image));
    if (in.outline.w > 0.0 && c.a < 0.5) {
        let t = in.outline.w / dims;
        let a = max(
            max(sample(in.uv + vec2(t.x, 0.0)).a, sample(in.uv - vec2(t.x, 0.0)).a),
            max(sample(in.uv + vec2(0.0, t.y)).a, sample(in.uv - vec2(0.0, t.y)).a),
        );
        if (a >= 0.5) {
            c = vec4(in.outline.rgb, in.extra.y);
        }
    }
    if (in.dissolve.w > 0.0) {
        let n = fx_noise(in.uv * dims * 0.5);
        if (n < in.dissolve.w) {
            discard;
        }
        if (n < in.dissolve.w + 0.08) {
            c = vec4(in.dissolve.rgb, c.a);
        }
    }
    return vec4(mix(c.rgb, in.flash.rgb, clamp(in.flash.w, 0.0, 1.0)), c.a);
}
";

/// 스프라이트 마스크: 알파 0.5 이상인 곳에 스텐실 1을 쓴다 (색은 쓰지 않음).
pub const SPRITE_MASK: &str = r"
struct Camera {
    scale: vec2<f32>,
    offset: vec2<f32>,
};
@group(0) @binding(0) var<uniform> camera: Camera;
@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var image_sampler: sampler;

struct Instance {
    @location(0) center: vec2<f32>,
    @location(1) size: vec2<f32>,
    @location(2) axis: vec2<f32>,
    @location(3) anchor: vec2<f32>,
    @location(4) color: vec4<f32>,
    @location(5) uv_min: vec2<f32>,
    @location(6) uv_max: vec2<f32>,
};

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32, inst: Instance) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(1.0, 1.0),
        vec2(0.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 1.0),
    );
    let corner = corners[index];
    let local = (corner - inst.anchor) * inst.size;
    let rotated = vec2(
        local.x * inst.axis.x - local.y * inst.axis.y,
        local.x * inst.axis.y + local.y * inst.axis.x,
    );
    var out: VsOut;
    out.position = vec4((inst.center + rotated + camera.offset) * camera.scale, 0.0, 1.0);
    out.uv = mix(inst.uv_min, inst.uv_max, vec2(corner.x, 1.0 - corner.y));
    return out;
}

@fragment
fn fs_main(in: VsOut) {
    if (textureSample(image, image_sampler, in.uv).a < 0.5) {
        discard;
    }
}
";

/// 화면 페이드: 화면을 덮는 삼각형 하나에 색 하나.
pub const FADE: &str = r"
struct Fade {
    color: vec4<f32>,
};
@group(0) @binding(0) var<uniform> fade: Fade;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let p = vec2(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4(p * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return fade.color;
}
";

/// 2D 블룸: 뽑기(문턱)·줄이기(4점 상자)·키우기(9점 텐트)·합치기.
pub const BLOOM: &str = r"
struct Settings {
    intensity: f32,
    threshold: f32,
    _pad0: f32,
    _pad1: f32,
};
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var source_sampler: sampler;
@group(0) @binding(2) var<uniform> settings: Settings;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VsOut {
    let p = vec2(f32((index << 1u) & 2u), f32(index & 2u));
    var out: VsOut;
    out.position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
    out.uv = vec2(p.x, 1.0 - p.y);
    return out;
}

fn texel() -> vec2<f32> {
    return 1.0 / vec2<f32>(textureDimensions(source));
}

fn at(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(source, source_sampler, uv, 0.0).rgb;
}

fn box4(uv: vec2<f32>) -> vec3<f32> {
    let t = texel();
    return (at(uv + vec2(-t.x, -t.y)) + at(uv + vec2(t.x, -t.y)) + at(uv + vec2(-t.x, t.y)) + at(uv + vec2(t.x, t.y))) * 0.25;
}

@fragment
fn fs_prefilter(in: VsOut) -> @location(0) vec4<f32> {
    let c = box4(in.uv);
    let l = max(c.r, max(c.g, c.b));
    let knee = 0.1;
    var soft = clamp(l - settings.threshold + knee, 0.0, 2.0 * knee);
    soft = soft * soft / (4.0 * knee + 1e-4);
    let w = max(soft, l - settings.threshold) / max(l, 1e-4);
    return vec4(c * w, 1.0);
}

@fragment
fn fs_down(in: VsOut) -> @location(0) vec4<f32> {
    return vec4(box4(in.uv), 1.0);
}

@fragment
fn fs_up(in: VsOut) -> @location(0) vec4<f32> {
    let t = texel();
    var c = at(in.uv) * 4.0;
    c += (at(in.uv + vec2(t.x, 0.0)) + at(in.uv - vec2(t.x, 0.0)) + at(in.uv + vec2(0.0, t.y)) + at(in.uv - vec2(0.0, t.y))) * 2.0;
    c += at(in.uv + t) + at(in.uv - t) + at(in.uv + vec2(t.x, -t.y)) + at(in.uv + vec2(-t.x, t.y));
    return vec4(c / 16.0, 1.0);
}

@fragment
fn fs_composite(in: VsOut) -> @location(0) vec4<f32> {
    return vec4(at(in.uv) * settings.intensity, 0.0);
}
";

/// 2D 그림자 부피: 스텐실만 쓴다.
pub const LIGHT2D_SHADOW: &str = r"
struct Camera {
    scale: vec2<f32>,
    offset: vec2<f32>,
};
@group(0) @binding(0) var<uniform> camera: Camera;

@vertex
fn vs_main(@location(0) position: vec2<f32>) -> @builtin(position) vec4<f32> {
    return vec4(position * camera.scale, 0.0, 1.0);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return vec4(0.0);
}
";

/// 노멀맵 스프라이트를 노멀 텍스처에 그린다 (회전·좌우 뒤집기 반영).
pub const NORMALS2D: &str = r"
struct Camera {
    scale: vec2<f32>,
    offset: vec2<f32>,
};
@group(0) @binding(0) var<uniform> camera: Camera;
@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var image_sampler: sampler;

struct Instance {
    @location(0) center: vec2<f32>,
    @location(1) size: vec2<f32>,
    @location(2) axis: vec2<f32>,
    @location(3) anchor: vec2<f32>,
    @location(4) color: vec4<f32>,
    @location(5) uv_min: vec2<f32>,
    @location(6) uv_max: vec2<f32>,
};

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) axis: vec2<f32>,
    @location(2) flip: f32,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32, inst: Instance) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(1.0, 1.0),
        vec2(0.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 1.0),
    );
    let corner = corners[index];
    let local = (corner - inst.anchor) * inst.size;
    let rotated = vec2(
        local.x * inst.axis.x - local.y * inst.axis.y,
        local.x * inst.axis.y + local.y * inst.axis.x,
    );
    var out: VsOut;
    out.position = vec4((inst.center + rotated + camera.offset) * camera.scale, 0.0, 1.0);
    out.uv = mix(inst.uv_min, inst.uv_max, vec2(corner.x, 1.0 - corner.y));
    out.axis = inst.axis;
    out.flip = select(0.0, 1.0, inst.uv_max.x < inst.uv_min.x);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let s = textureSample(image, image_sampler, in.uv);
    if (s.a < 0.5) {
        discard;
    }
    var n = s.rgb * 2.0 - 1.0;
    if (in.flip > 0.5) {
        n.x = -n.x;
    }
    let r = vec2(n.x * in.axis.x - n.y * in.axis.y, n.x * in.axis.y + n.y * in.axis.x);
    return vec4(vec3(r, n.z) * 0.5 + 0.5, 1.0);
}
";
