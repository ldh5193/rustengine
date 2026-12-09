//! 2D WGSL 셰이더: 스프라이트·효과·마스크·조명·페이드.

/// 스프라이트 셰이더의 입력: 카메라, 이미지, 인스턴스 (사각형 하나).
pub const SPRITE_INPUT: &str = r"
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
";

/// 스프라이트를 이미지 × 색으로 그린다. [`SPRITE_INPUT`] 뒤에 붙인다.
pub const SPRITE: &str = r"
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

/// 2D 점광원: 인스턴스 하나 = 빛 하나, 반지름 안에서 줄어드는 빛을 더한다.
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

/// 조명 텍스처를 메인 텍스처에 곱한다. [`FULLSCREEN_UV_VS`]와 함께 쓴다.
pub const LIGHT2D_APPLY: &str = r"
@group(0) @binding(0) var light: texture_2d<f32>;
@group(0) @binding(1) var light_sampler: sampler;

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return vec4(textureSample(light, light_sampler, in.uv).rgb, 1.0);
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
    /// 스프라이트 색 (`Sprite.color`)
    color: vec4<f32>,
    /// 머티리얼 매개변수 앞 넷 (`SpriteMaterial.params[0..4]`)
    params0: vec4<f32>,
    /// 머티리얼 매개변수 뒤 넷 (`SpriteMaterial.params[4..8]`)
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

/// 스프라이트 마스크: 알파 0.5 이상인 곳에 스텐실 1을 쓴다 (색은 쓰지 않음). [`SPRITE_INPUT`] 뒤에 붙인다.
pub const SPRITE_MASK: &str = r"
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

/// 화면 전체를 색 하나로 덮는다. [`FULLSCREEN_VS`]와 함께 쓴다.
pub const FADE: &str = r"
struct Fade {
    color: vec4<f32>,
};
@group(0) @binding(0) var<uniform> fade: Fade;

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return fade.color;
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

/// 노멀맵 스프라이트를 노멀 텍스처에 그린다 (회전·좌우 뒤집기 반영). [`SPRITE_INPUT`] 뒤에 붙인다.
pub const NORMALS2D: &str = r"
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
