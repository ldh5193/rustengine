//! WGSL 셰이더 조각: 2D와 3D가 함께 쓰는 것 (전체 화면 삼각형, 복사, 블룸).

/// 화면을 덮는 삼각형 하나의 정점 셰이더 (위치만).
pub const FULLSCREEN_VS: &str = r"
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4(uv * 2.0 - 1.0, 0.0, 1.0);
}
";

/// 화면을 덮는 삼각형 하나의 정점 셰이더 (위치와 텍스처 좌표 `VsOut.uv`).
pub const FULLSCREEN_UV_VS: &str = r"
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
";

/// 텍스처를 그대로 복사한다. [`FULLSCREEN_UV_VS`]와 함께 쓴다.
pub const BLIT: &str = r"
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var source_sampler: sampler;

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return textureSample(source, source_sampler, in.uv);
}
";

/// 2D 블룸: 뽑기(문턱)·줄이기(4점 상자)·키우기(9점 텐트)·합치기.
pub const BLOOM: &str = r"
struct Settings {
    intensity: f32,
    threshold: f32,
    calm: f32,          // 1 = 뽑을 때 아주 밝은 점 하나가 평균을 끌고 가지 않게 한다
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
    var c = box4(in.uv);
    if (settings.calm > 0.5) {
        let t = texel();
        var sum = vec3(0.0);
        var weight = 0.0;
        for (var i = 0; i < 4; i++) {
            let o = vec2(f32(i & 1) * 2.0 - 1.0, f32(i >> 1) * 2.0 - 1.0) * t;
            let tap = at(in.uv + o);
            let w = 1.0 / (1.0 + max(tap.r, max(tap.g, tap.b)));
            sum += tap * w;
            weight += w;
        }
        c = sum / weight;
    }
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
