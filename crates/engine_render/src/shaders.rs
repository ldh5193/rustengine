//! WGSL 셰이더. UE의 `.usf`에 해당한다 (wgpu가 플랫폼별 셰이더로 번역: DX12 HLSL, Vulkan SPIR-V, Metal MSL).

/// 스프라이트: 인스턴스 하나 = 사각형 하나. 정점 버퍼 없이 정점 번호(0..6)로 모서리를 만든다.
///
/// 위치는 이미 카메라 기준 상대 좌표(f32)라 여기서는 배율만 곱한다 (설계 §4.13).
pub const SPRITE: &str = r"
struct Camera {
    // 월드 단위(카메라 기준) → 클립 좌표 배율: (2·zoom/너비, 2·zoom/높이)
    scale: vec2<f32>,
    _pad: vec2<f32>,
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
    out.position = vec4(( inst.center + rotated) * camera.scale, 0.0, 1.0);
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
