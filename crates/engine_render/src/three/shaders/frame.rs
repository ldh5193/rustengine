//! 프레임 공용 조각: 프레임 유니폼, 물체 버퍼, 깊이에서 위치 되살리기, 디버그 선.

/// 3D 공용 머리: 프레임 유니폼(빛·그림자·하늘·안개)과 하늘 함수.
pub const FRAME3D: &str = r"
const MAX_DIR: u32 = 4u;
const MAX_LOCAL: u32 = 16u;
const PI: f32 = 3.14159265;

struct Local {
    pos_range: vec4<f32>,   // xyz = 카메라 기준 위치, w = 범위
    color: vec4<f32>,       // 색 × 광도(cd)
    dir_cos: vec4<f32>,     // xyz = 스폿 방향, w = 바깥 cos (점광원 -2)
    extra: vec4<f32>,       // x = 안쪽 cos, y = 그림자 층 (-1 없음), z = 바이어스
};

struct Frame {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    ambient: vec4<f32>,            // rgb = 색 × 밝기(cd/m²)
    params: vec4<f32>,             // x = 노출, y = 해 수, z = 로컬 빛 수, w = 캐스케이드 수
    forward: vec4<f32>,            // 카메라 앞
    dir_dirs: array<vec4<f32>, 4>, // 빛이 오는 쪽(표면 → 빛), 길이 1
    dir_colors: array<vec4<f32>, 4>,
    locals: array<Local, 16>,
    shadow_mats: array<mat4x4<f32>, 12>,
    shadow_params: vec4<f32>,      // x = 해 그림자, y = 법선 바이어스, z = 텍셀 크기, w = 층 수
    cascade_splits: vec4<f32>,     // 캐스케이드 끝 (카메라 앞 거리)
    sky_top: vec4<f32>,
    sky_horizon: vec4<f32>,
    sky_bottom: vec4<f32>,
    sky_info: vec4<f32>,           // x = 이미지, y = 이미지 밝기, z = 밉 수, w = 하늘빛 세기 (0 = 하늘 없음)
    fog: vec4<f32>,                // rgb = 색 × 밝기, w = 밀도
    fog_params: vec4<f32>,         // x = 높이 옅어짐, y = 시작 거리, z = 카메라 높이, w = 켬
    ao_params: vec4<f32>,          // x = 차폐를 직접광에 곱하는 비율
    probes: array<vec4<f32>, 8>,   // 프로브마다 (가운데 xyz, 밝기), (반 크기 xyz, 켬)
    prev_view_proj: mat4x4<f32>,   // 지금 카메라 기준 위치 → 지난 프레임 화면
    scene_params: vec4<f32>,       // x = 지난 프레임 색 있음, y = 1 / 지난 프레임 노출, z = 화면 공간 반사 세기
    grid_center: vec4<f32>,        // 프로브 격자 가운데 xyz, 밝기
    grid_extent: vec4<f32>,        // 반 크기 xyz, 켬
    grid_counts: vec4<f32>,        // 축마다 격자점 수
};
@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var shadow_map: texture_depth_2d_array;
@group(0) @binding(2) var shadow_sampler: sampler_comparison;
@group(0) @binding(3) var sky_tex: texture_2d<f32>;
@group(0) @binding(4) var sky_samp: sampler;
@group(0) @binding(5) var ao_tex: texture_2d<f32>;
@group(0) @binding(6) var probe_tex: texture_cube_array<f32>;
@group(0) @binding(7) var scene_tex: texture_2d<f32>;
@group(0) @binding(8) var frame_depth: texture_depth_2d;
@group(0) @binding(9) var grid_tex: texture_3d<f32>;

fn sky_color(dir: vec3<f32>, lod: f32) -> vec3<f32> {
    let d = normalize(dir);
    if (frame.sky_info.x > 0.5) {
        let uv = vec2(atan2(d.x, -d.z) / (2.0 * PI) + 0.5, acos(clamp(d.y, -1.0, 1.0)) / PI);
        return textureSampleLevel(sky_tex, sky_samp, uv, lod).rgb * frame.sky_info.y;
    }
    if (d.y >= 0.0) {
        return mix(frame.sky_horizon.rgb, frame.sky_top.rgb, sqrt(d.y));
    }
    return mix(frame.sky_horizon.rgb, frame.sky_bottom.rgb, sqrt(-d.y));
}
";

/// 3D 물체 버퍼와 인스턴스 → 물체 번호 표 (그룹 1).
pub const OBJECT3D: &str = r"
struct Object {
    model: mat4x4<f32>,
    normal: mat4x4<f32>,
    base_color: vec4<f32>,
    emissive: vec4<f32>,
    params: vec4<f32>,            // x = 금속성, y = 거칠기, z = unlit, w = 알파 기준 (0 = 없음)
    extra: vec4<f32>,             // x = 노멀 세기, y = 차폐 세기, z = 노멀 맵, w = 양면
    custom0: vec4<f32>,           // 사용자 셰이더 매개변수 앞 넷
    custom1: vec4<f32>,           // 사용자 셰이더 매개변수 뒤 넷
    custom2: vec4<f32>,           // x = 시간 (초)
    pad: vec4<f32>,
};
@group(1) @binding(0) var<storage, read> objects: array<Object>;
@group(1) @binding(1) var<storage, read> instances: array<u32>;
";

/// 깊이 프리패스(`scene_depth`)에서 카메라 기준 위치와 면 방향을 되살린다. 쓰는 쪽이 `scene_depth`와 `inv_view_proj()`를 선언한다.
pub const DEPTH_POSITION: &str = r"
fn depth_texel(p: vec2<i32>) -> vec2<i32> {
    return clamp(p, vec2(0), vec2<i32>(textureDimensions(scene_depth)) - 1);
}

fn position_at(p: vec2<i32>) -> vec3<f32> {
    let c = depth_texel(p);
    let d = max(textureLoad(scene_depth, c, 0), 1e-7);
    let uv = (vec2<f32>(c) + 0.5) / vec2<f32>(textureDimensions(scene_depth));
    let w = inv_view_proj() * vec4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, d, 1.0);
    return w.xyz / w.w;
}

fn face_cross(c: vec2<i32>, p: vec3<f32>) -> vec3<f32> {
    let l = position_at(c - vec2(1, 0));
    let r = position_at(c + vec2(1, 0));
    let u = position_at(c - vec2(0, 1));
    let d = position_at(c + vec2(0, 1));
    let dx = select(p - l, r - p, length(r - p) < length(p - l));
    let dy = select(p - u, d - p, length(d - p) < length(p - u));
    return cross(dy, dx);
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
