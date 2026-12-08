//! WGSL 셰이더.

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

/// 조명 텍스처를 메인 텍스처에 곱한다. [`FULLSCREEN_UV_VS`]와 함께 쓴다.
pub const LIGHT2D_APPLY: &str = r"
@group(0) @binding(0) var light: texture_2d<f32>;
@group(0) @binding(1) var light_sampler: sampler;

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return vec4(textureSample(light, light_sampler, in.uv).rgb, 1.0);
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
};
@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var shadow_map: texture_depth_2d_array;
@group(0) @binding(2) var shadow_sampler: sampler_comparison;
@group(0) @binding(3) var sky_tex: texture_2d<f32>;
@group(0) @binding(4) var sky_samp: sampler;
@group(0) @binding(5) var ao_tex: texture_2d<f32>;
@group(0) @binding(6) var probe_tex: texture_cube_array<f32>;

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
    pad0: vec4<f32>,
    pad1: vec4<f32>,
    pad2: vec4<f32>,
    pad3: vec4<f32>,
};
@group(1) @binding(0) var<storage, read> objects: array<Object>;
@group(1) @binding(1) var<storage, read> instances: array<u32>;
";

/// 3D 물체를 PBR로 칠한다 (출력은 노출을 곱한 선형 HDR). `FRAME3D`·`PBR_LIGHT`·`OBJECT3D` 뒤에 붙인다.
pub const PBR: &str = r"
@group(2) @binding(0) var base_tex: texture_2d<f32>;
@group(2) @binding(1) var mr_tex: texture_2d<f32>;
@group(2) @binding(2) var normal_tex: texture_2d<f32>;
@group(2) @binding(3) var occlusion_tex: texture_2d<f32>;
@group(2) @binding(4) var emissive_tex: texture_2d<f32>;
@group(2) @binding(5) var mat_samp: sampler;

struct VsIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) tangent: vec4<f32>,
};
struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) tangent: vec4<f32>,
    @location(4) @interpolate(flat) index: u32,
};

@vertex
fn vs_main(in: VsIn, @builtin(instance_index) instance: u32) -> VsOut {
    let index = instances[instance];
    let object = objects[index];
    let world = object.model * vec4(in.position, 1.0);
    var out: VsOut;
    out.index = index;
    out.clip = frame.view_proj * world;
    out.world = world.xyz;
    out.normal = (object.normal * vec4(in.normal, 0.0)).xyz;
    out.uv = in.uv;
    out.tangent = vec4((object.model * vec4(in.tangent.xyz, 0.0)).xyz, in.tangent.w);
    return out;
}

@fragment
fn fs_main(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let object = objects[in.index];
    let base = object.base_color * textureSample(base_tex, mat_samp, in.uv);
    if (object.params.w > 0.0 && base.a < object.params.w) {
        discard;
    }
    let emissive = object.emissive.rgb * textureSample(emissive_tex, mat_samp, in.uv).rgb;
    if (object.params.z > 0.5) {
        return vec4((base.rgb + emissive) * frame.params.x, base.a);
    }
    let mr = textureSample(mr_tex, mat_samp, in.uv);
    let metallic = clamp(object.params.x * mr.b, 0.0, 1.0);
    let roughness = clamp(object.params.y * mr.g, 0.045, 1.0);
    var n = normalize(in.normal);
    if (!front && object.extra.w > 0.5) {
        n = -n;
    }
    if (object.extra.z > 0.5) {
        let t = normalize(in.tangent.xyz - n * dot(n, in.tangent.xyz));
        let b = cross(n, t) * in.tangent.w;
        var tn = textureSample(normal_tex, mat_samp, in.uv).xyz * 2.0 - 1.0;
        tn = vec3(tn.xy * object.extra.x, tn.z);
        n = normalize(t * tn.x + b * tn.y + n * tn.z);
    }
    let v = normalize(-in.world);
    let ao_max = vec2<i32>(textureDimensions(ao_tex)) - 1;
    let ssao = textureLoad(ao_tex, clamp(vec2<i32>(in.clip.xy), vec2(0), ao_max), 0).r;
    let occlusion = mix(1.0, textureSample(occlusion_tex, mat_samp, in.uv).r, object.extra.y) * ssao;

    var color = surface_light(in.world, n, v, base.rgb, vec2(metallic, roughness), occlusion, ssao);
    color += emissive;
    color = mix(color, frame.fog.rgb, fog_amount(in.world));
    return vec4(color * frame.params.x, base.a);
}
";

/// PBR 조명 함수 (GGX·그림자·안개·`surface_light`). `FRAME3D` 뒤에 붙인다.
pub const PBR_LIGHT: &str = r"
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

/// 환경 반사 BRDF 근사 (Karis)
fn env_brdf(f0: vec3<f32>, roughness: f32, nov: f32) -> vec3<f32> {
    let c0 = vec4(-1.0, -0.0275, -0.572, 0.022);
    let c1 = vec4(1.0, 0.0425, 1.04, -0.04);
    let r = roughness * c0 + c1;
    let a004 = min(r.x * r.x, exp2(-9.28 * nov)) * r.x + r.y;
    let ab = vec2(-1.04, 1.04) * a004 + r.zw;
    return f0 * ab.x + ab.y;
}

/// 그림자 층 하나에서 PCF (빛 공간 투영)
fn layer_visibility(layer: i32, world: vec3<f32>) -> f32 {
    let p = frame.shadow_mats[layer] * vec4(world, 1.0);
    let q = p.xyz / p.w;
    let uv = vec2(q.x * 0.5 + 0.5, -q.y * 0.5 + 0.5);
    if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0 || q.z > 1.0 || q.z < 0.0) {
        return 1.0;
    }
    let texel = frame.shadow_params.z;
    var lit = 0.0;
    for (var y = 0; y < 3; y++) {
        for (var x = 0; x < 3; x++) {
            let offset = (vec2(f32(x), f32(y)) - 1.0) * texel;
            lit += textureSampleCompareLevel(shadow_map, shadow_sampler, uv + offset, layer, q.z);
        }
    }
    return lit / 9.0;
}

/// 해 그림자: 카메라 거리로 캐스케이드를 고른다
fn sun_visibility(world: vec3<f32>, n: vec3<f32>) -> f32 {
    if (frame.shadow_params.x < 0.5) {
        return 1.0;
    }
    let depth = dot(world, frame.forward.xyz);
    let count = i32(frame.params.w);
    var cascade = count;
    for (var i = 0; i < count; i++) {
        if (depth < frame.cascade_splits[i]) {
            cascade = i;
            break;
        }
    }
    if (cascade >= count) {
        return 1.0;
    }
    let bias = frame.shadow_params.y * f32(cascade + 1);
    return layer_visibility(cascade, world + n * bias);
}

/// 로컬 빛 그림자: 스폿은 한 층, 점광원은 큐브 6면 중 하나
fn local_visibility(light: Local, world: vec3<f32>, n: vec3<f32>) -> f32 {
    let first = i32(light.extra.y);
    if (first < 0) {
        return 1.0;
    }
    let p = world + n * light.extra.z;
    if (light.dir_cos.w > -1.5) {
        return layer_visibility(first, p);
    }
    let d = p - light.pos_range.xyz;
    let a = abs(d);
    var face = 0;
    if (a.x >= a.y && a.x >= a.z) {
        face = select(1, 0, d.x > 0.0);
    } else if (a.y >= a.z) {
        face = select(3, 2, d.y > 0.0);
    } else {
        face = select(5, 4, d.z > 0.0);
    }
    return layer_visibility(first + face, p);
}

fn fog_amount(world: vec3<f32>) -> f32 {
    if (frame.fog_params.w < 0.5) {
        return 0.0;
    }
    let dist = max(length(world) - frame.fog_params.y, 0.0);
    var density = frame.fog.w;
    if (frame.fog_params.x > 0.0) {
        let h = max(frame.fog_params.z + world.y * 0.5, 0.0);
        density *= exp(-frame.fog_params.x * h);
    }
    return 1.0 - exp(-density * dist);
}

/// 표면 하나의 빛 (해·로컬 빛·환경광·하늘빛). 발광·안개·노출은 부르는 쪽에서.
fn surface_light(world: vec3<f32>, n: vec3<f32>, v: vec3<f32>, base: vec3<f32>, mr: vec2<f32>, occlusion: f32, ssao: f32) -> vec3<f32> {
    let metallic = mr.x;
    let roughness = mr.y;
    let a = roughness * roughness;
    let diffuse = base * (1.0 - metallic);
    let f0 = mix(vec3(0.04), base, metallic);
    var color = vec3(0.0);
    let dirs = u32(frame.params.y);
    for (var i = 0u; i < min(dirs, MAX_DIR); i++) {
        var light = frame.dir_colors[i].rgb * shade(n, v, frame.dir_dirs[i].xyz, diffuse, f0, a);
        if (i == 0u) {
            light *= sun_visibility(world, n);
        }
        color += light;
    }
    let locals = u32(frame.params.z);
    for (var i = 0u; i < min(locals, MAX_LOCAL); i++) {
        let light = frame.locals[i];
        let to_light = light.pos_range.xyz - world;
        let d2 = max(dot(to_light, to_light), 1e-4);
        let range = light.pos_range.w;
        let ratio = d2 / (range * range);
        let window = clamp(1.0 - ratio * ratio, 0.0, 1.0);
        var attenuation = window * window / d2;
        let l = to_light / sqrt(d2);
        if (light.dir_cos.w > -1.5) {
            attenuation *= smoothstep(light.dir_cos.w, light.extra.x, dot(-l, light.dir_cos.xyz));
        }
        if (attenuation <= 0.0) {
            continue;
        }
        color += light.color.rgb * attenuation * local_visibility(light, world, n)
            * shade(n, v, l, diffuse, f0, a);
    }
    color *= mix(1.0, ssao, frame.ao_params.x);
    let nov = clamp(abs(dot(n, v)), 1e-4, 1.0);
    let r = reflect(-v, n);
    // 프로브 확산광도 하늘빛 세기 설정을 따른다 (하늘이 없으면 그대로)
    let env = select(1.0, frame.sky_info.w, frame.sky_info.w > 0.0);
    var covered = 0.0;
    var lit = 0.0;
    var probe_light = vec3(0.0);
    for (var i = 0u; i < 4u; i++) {
        let info = frame.probes[i * 2u];
        let ext = frame.probes[i * 2u + 1u];
        let local = world - info.xyz;
        if (ext.w < 0.5 || any(abs(local) > ext.xyz)) {
            continue;
        }
        let edge = min(min(ext.x - abs(local.x), ext.y - abs(local.y)), ext.z - abs(local.z));
        let w = clamp(edge, 0.0, 1.0) * (1.0 - covered);
        let far = max((ext.xyz - local) / r, (-ext.xyz - local) / r);
        let dir = local + r * min(min(far.x, far.y), far.z);
        let spec = textureSampleLevel(probe_tex, sky_samp, dir, i32(i), roughness * 7.0).rgb;
        let around = textureSampleLevel(probe_tex, sky_samp, n, i32(i), 7.0).rgb;
        let share = (ext.w - 1.0) * w;
        probe_light += (spec * env_brdf(f0, roughness, nov) * w + diffuse * around * share * env) * info.w;
        covered += w;
        lit += share;
    }
    color += probe_light * occlusion;
    color += frame.ambient.rgb * (diffuse * (1.0 - lit) + f0 * (1.0 - roughness) * 0.5) * occlusion;
    if (frame.sky_info.w > 0.0) {
        let mips = max(frame.sky_info.z - 1.0, 0.0);
        let irradiance = sky_color(n, mips);
        let prefiltered = sky_color(r, roughness * mips);
        color += (diffuse * irradiance * (1.0 - lit)
            + prefiltered * env_brdf(f0, roughness, nov) * (1.0 - covered))
            * frame.sky_info.w * occlusion;
    }
    return color;
}
";

/// 하늘 배경: 화면을 덮는 삼각형, 깊이가 비어 있는(먼) 곳만.
pub const SKY: &str = r"
struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VsOut {
    let uv = vec2(f32((index << 1u) & 2u), f32(index & 2u));
    let ndc = uv * 2.0 - 1.0;
    var out: VsOut;
    out.clip = vec4(ndc, 0.0, 1.0);
    out.ndc = ndc;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let far = frame.inv_view_proj * vec4(in.ndc, 1e-4, 1.0);
    let dir = far.xyz / far.w;
    return vec4(sky_color(dir, 0.0) * frame.params.x, 1.0);
}
";

/// 깊이만 쓴다 (그림자 층·깊이 프리패스). `OBJECT3D` 뒤에 붙인다.
pub const SHADOW: &str = r"
struct Shadow { view_proj: mat4x4<f32> };
@group(0) @binding(0) var<uniform> shadow: Shadow;

@vertex
fn vs_main(@location(0) position: vec3<f32>, @builtin(instance_index) instance: u32) -> @builtin(position) vec4<f32> {
    return shadow.view_proj * objects[instances[instance]].model * vec4(position, 1.0);
}
";

/// HDR를 톤매핑·색 보정해 메인 텍스처에 합성한다. [`FULLSCREEN_VS`]와 함께 쓴다.
pub const TONEMAP: &str = r"
@group(0) @binding(0) var hdr: texture_2d<f32>;
@group(0) @binding(1) var adapted: texture_2d<f32>;
struct Post {
    exposure: vec4<f32>,   // x = 노출 배율, y = 자동 노출, z = 자동 최소 배율, w = 자동 최대 배율
    grade: vec4<f32>,      // x = 대비, y = 채도, z = 색온도 (-1 차갑게 .. 1 따뜻하게), w = 비네트
    size: vec4<f32>,       // xy = 화면 크기, z = FXAA
};
@group(0) @binding(2) var<uniform> post: Post;

fn aces(x: vec3<f32>) -> vec3<f32> {
    return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), vec3(0.0), vec3(1.0));
}

fn scale() -> f32 {
    var s = post.exposure.x;
    if (post.exposure.y > 0.5) {
        let average = exp2(textureLoad(adapted, vec2<i32>(0, 0), 0).r);
        s *= clamp(0.18 / max(average, 1e-4), post.exposure.z, post.exposure.w);
    }
    return s;
}

/// HDR 한 픽셀 → 화면 색 (노출·색온도·ACES·채도·대비).
fn graded(p: vec2<i32>, s: f32) -> vec3<f32> {
    let size = vec2<i32>(post.size.xy);
    let at = clamp(p, vec2(0), max(size - 1, vec2(0)));
    let warm = post.grade.z;
    var mapped = aces(textureLoad(hdr, at, 0).rgb * s * vec3(1.0 + 0.1 * warm, 1.0, 1.0 - 0.1 * warm));
    let luma = dot(mapped, vec3(0.2126, 0.7152, 0.0722));
    mapped = mix(vec3(luma), mapped, post.grade.y);
    return clamp((mapped - 0.5) * post.grade.x + 0.5, vec3(0.0), vec3(1.0));
}

fn luma_of(c: vec3<f32>) -> f32 {
    return sqrt(dot(c, vec3(0.299, 0.587, 0.114)));
}

/// 밝기 대비가 큰 가장자리 픽셀을 이웃과 섞는다 (FXAA).
fn fxaa(p: vec2<i32>, s: f32, center: vec3<f32>) -> vec3<f32> {
    let n = graded(p + vec2(0, -1), s);
    let so = graded(p + vec2(0, 1), s);
    let e = graded(p + vec2(1, 0), s);
    let w = graded(p + vec2(-1, 0), s);
    let lc = luma_of(center);
    let ln = luma_of(n);
    let ls = luma_of(so);
    let le = luma_of(e);
    let lw = luma_of(w);
    let high = max(lc, max(max(ln, ls), max(le, lw)));
    let low = min(lc, min(min(ln, ls), min(le, lw)));
    let range = high - low;
    if (range < max(0.0312, high * 0.125)) {
        return center;
    }
    let lne = luma_of(graded(p + vec2(1, -1), s));
    let lnw = luma_of(graded(p + vec2(-1, -1), s));
    let lse = luma_of(graded(p + vec2(1, 1), s));
    let lsw = luma_of(graded(p + vec2(-1, 1), s));
    let average = (2.0 * (ln + ls + le + lw) + lne + lnw + lse + lsw) / 12.0;
    let sub = smoothstep(0.0, 1.0, clamp(abs(average - lc) / range, 0.0, 1.0));
    let blend = sub * sub * 0.75;
    let horizontal = abs(lnw + lsw - 2.0 * lw) + 2.0 * abs(ln + ls - 2.0 * lc) + abs(lne + lse - 2.0 * le)
        >= abs(lnw + lne - 2.0 * ln) + 2.0 * abs(lw + le - 2.0 * lc) + abs(lsw + lse - 2.0 * ls);
    var other = w;
    if (horizontal) {
        other = select(so, n, abs(ln - lc) >= abs(ls - lc));
    } else {
        other = select(e, w, abs(lw - lc) >= abs(le - lc));
    }
    return mix(center, other, max(blend, 0.35));
}

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<i32>(position.xy);
    let s = scale();
    var mapped = graded(p, s);
    if (post.size.z > 0.5) {
        mapped = fxaa(p, s, mapped);
    }
    if (post.grade.w > 0.0) {
        let uv = position.xy / max(post.size.xy, vec2(1.0));
        let d = distance(uv, vec2(0.5)) * 1.4142;
        mapped *= 1.0 - post.grade.w * smoothstep(0.4, 1.0, d);
    }
    return vec4(mapped, textureLoad(hdr, p, 0).a);
}
";

/// 자동 노출용 화면 평균 휘도를 구한다. [`FULLSCREEN_VS`]와 함께 쓴다.
pub const EXPOSURE3D: &str = r"
@group(0) @binding(0) var src: texture_2d<f32>;

@fragment
fn fs_first(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(src));
    let cell = size / 64.0;
    var sum = 0.0;
    for (var j = 0; j < 4; j++) {
        for (var i = 0; i < 4; i++) {
            let p = (floor(position.xy) + (vec2(f32(i), f32(j)) + 0.5) / 4.0) * cell;
            let at = clamp(vec2<i32>(p), vec2(0), vec2<i32>(size) - 1);
            let c = textureLoad(src, at, 0).rgb;
            sum += log2(dot(c, vec3(0.2126, 0.7152, 0.0722)) + 1e-4);
        }
    }
    return vec4(sum / 16.0, 0.0, 0.0, 1.0);
}

@fragment
fn fs_down(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let base = vec2<i32>(position.xy) * 4;
    let size = vec2<i32>(textureDimensions(src));
    var sum = 0.0;
    for (var j = 0; j < 4; j++) {
        for (var i = 0; i < 4; i++) {
            sum += textureLoad(src, min(base + vec2(i, j), size - 1), 0).r;
        }
    }
    return vec4(sum / 16.0, 0.0, 0.0, 1.0);
}

@fragment
fn fs_adapt() -> @location(0) vec4<f32> {
    return vec4(textureLoad(src, vec2(0, 0), 0).r, 0.0, 0.0, 1.0);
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

/// 화면 공간 주변광 차폐와 그 흐림. [`FULLSCREEN_VS`]·[`DEPTH_POSITION`]과 함께 쓴다.
pub const SSAO: &str = r"
struct Ao {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    params: vec4<f32>,          // x = 반지름(m), y = 세기
};
@group(0) @binding(0) var<uniform> ao: Ao;
@group(0) @binding(1) var scene_depth: texture_depth_2d;
@group(0) @binding(2) var raw_tex: texture_2d<f32>;

fn inv_view_proj() -> mat4x4<f32> {
    return ao.inv_view_proj;
}

@fragment
fn fs_ao(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let c = vec2<i32>(frag.xy);
    if (textureLoad(scene_depth, depth_texel(c), 0) <= 0.0) {
        return vec4(1.0);
    }
    let p = position_at(c);
    var n = face_cross(c, p);
    if (dot(n, n) < 1e-12) {
        return vec4(1.0);
    }
    n = normalize(n);
    if (dot(n, -p) < 0.0) {
        n = -n;
    }
    let radius = ao.params.x;
    let noise = fract(52.9829189 * fract(dot(frag.xy, vec2(0.06711056, 0.00583715))));
    let angle = noise * 6.2831853;
    let helper = select(vec3(1.0, 0.0, 0.0), vec3(0.0, 1.0, 0.0), abs(n.x) > 0.9);
    let t0 = normalize(helper - n * dot(helper, n));
    let b0 = cross(n, t0);
    let t = t0 * cos(angle) + b0 * sin(angle);
    let b = cross(n, t);
    let size = vec2<f32>(textureDimensions(scene_depth));
    let origin = p + n * (0.02 * radius);
    let dist = (ao.view_proj * vec4(origin, 1.0)).w;
    var occlusion = 0.0;
    for (var i = 0u; i < 16u; i++) {
        let fi = f32(i) + 0.5;
        let phi = fi * 2.3999632;
        let cz = 1.0 - (fi / 16.0) * 0.9;
        let sr = sqrt(1.0 - cz * cz);
        let dir = t * (cos(phi) * sr) + b * (sin(phi) * sr) + n * cz;
        let k = fi / 16.0;
        let s = origin + dir * (radius * mix(0.15, 1.0, k * k));
        let clip = ao.view_proj * vec4(s, 1.0);
        if (clip.w <= 1e-4) {
            continue;
        }
        let ndc = clip.xy / clip.w;
        let uv = vec2(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
        if (any(uv < vec2(0.0)) || any(uv > vec2(1.0))) {
            continue;
        }
        // 무한 reverse-Z 투영: 시점 깊이 = clip.z(가까운 평면) / 깊이값
        let scene = clip.z / max(textureLoad(scene_depth, depth_texel(vec2<i32>(uv * size)), 0), 1e-7);
        let closer = scene < clip.w - 0.03 * radius;
        let range = smoothstep(0.0, 1.0, radius / max(abs(scene - dist), 1e-4));
        occlusion += select(0.0, range, closer);
    }
    let visible = clamp(1.0 - occlusion / 16.0, 0.0, 1.0);
    return vec4(pow(visible, ao.params.y));
}

@fragment
fn fs_blur(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let c = vec2<i32>(frag.xy);
    let center = max(textureLoad(scene_depth, depth_texel(c), 0), 1e-7);
    let dims = vec2<i32>(textureDimensions(raw_tex)) - 1;
    var sum = 0.0;
    var weight = 0.0;
    for (var y = -2; y <= 2; y++) {
        for (var x = -2; x <= 2; x++) {
            let o = c + vec2(x, y);
            let d = max(textureLoad(scene_depth, depth_texel(o), 0), 1e-7);
            // 시점 깊이의 상대 차이 (깊이값의 역수 비)
            let w = exp(-abs(center / d - 1.0) / 0.05);
            sum += textureLoad(raw_tex, clamp(o, vec2(0), dims), 0).r * w;
            weight += w;
        }
    }
    return vec4(sum / max(weight, 1e-4));
}
";

/// 상자 안 표면에 데칼 이미지를 칠한다. `FRAME3D`·`PBR_LIGHT`·[`DEPTH_POSITION`]과 함께 쓴다.
pub const DECAL: &str = r"
struct Decal {
    model: mat4x4<f32>,
    inv_model: mat4x4<f32>,
    color: vec4<f32>,
    params: vec4<f32>,            // x = 거칠기, y = 발광 밝기
};
@group(1) @binding(0) var<storage, read> decals: array<Decal>;
@group(1) @binding(1) var scene_depth: texture_depth_2d;
@group(2) @binding(0) var decal_tex: texture_2d<f32>;
@group(2) @binding(1) var decal_samp: sampler;

const CUBE = array<vec3<f32>, 36>(vec3(-0.5, -0.5, -0.5), vec3(0.5, -0.5, -0.5), vec3(0.5, 0.5, -0.5), vec3(-0.5, -0.5, -0.5), vec3(0.5, 0.5, -0.5), vec3(-0.5, 0.5, -0.5), vec3(0.5, -0.5, 0.5), vec3(-0.5, -0.5, 0.5), vec3(-0.5, 0.5, 0.5), vec3(0.5, -0.5, 0.5), vec3(-0.5, 0.5, 0.5), vec3(0.5, 0.5, 0.5), vec3(-0.5, -0.5, 0.5), vec3(-0.5, -0.5, -0.5), vec3(-0.5, 0.5, -0.5), vec3(-0.5, -0.5, 0.5), vec3(-0.5, 0.5, -0.5), vec3(-0.5, 0.5, 0.5), vec3(0.5, -0.5, -0.5), vec3(0.5, -0.5, 0.5), vec3(0.5, 0.5, 0.5), vec3(0.5, -0.5, -0.5), vec3(0.5, 0.5, 0.5), vec3(0.5, 0.5, -0.5), vec3(-0.5, 0.5, -0.5), vec3(0.5, 0.5, -0.5), vec3(0.5, 0.5, 0.5), vec3(-0.5, 0.5, -0.5), vec3(0.5, 0.5, 0.5), vec3(-0.5, 0.5, 0.5), vec3(-0.5, -0.5, 0.5), vec3(0.5, -0.5, 0.5), vec3(0.5, -0.5, -0.5), vec3(-0.5, -0.5, 0.5), vec3(0.5, -0.5, -0.5), vec3(-0.5, -0.5, -0.5));

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) index: u32,
};

@vertex
fn vs_main(@builtin(vertex_index) vertex: u32, @builtin(instance_index) index: u32) -> VsOut {
    var out: VsOut;
    out.clip = frame.view_proj * decals[index].model * vec4(CUBE[vertex], 1.0);
    out.index = index;
    return out;
}

fn inv_view_proj() -> mat4x4<f32> {
    return frame.inv_view_proj;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let decal = decals[in.index];
    let c = vec2<i32>(in.clip.xy);
    if (textureLoad(scene_depth, depth_texel(c), 0) <= 0.0) {
        discard;
    }
    let p = position_at(c);
    let local = (decal.inv_model * vec4(p, 1.0)).xyz;
    if (any(abs(local) > vec3(0.5))) {
        discard;
    }
    var n = normalize(face_cross(c, p));
    if (dot(n, -p) < 0.0) {
        n = -n;
    }
    let toward = normalize((decal.model * vec4(0.0, 0.0, 1.0, 0.0)).xyz);
    let facing = smoothstep(0.05, 0.35, dot(n, toward));
    let depth_fade = 1.0 - smoothstep(0.4, 0.5, abs(local.z));
    let tex = textureSampleLevel(decal_tex, decal_samp, vec2(local.x + 0.5, 0.5 - local.y), 0.0);
    let alpha = tex.a * decal.color.a * facing * depth_fade;
    if (alpha <= 0.001) {
        discard;
    }
    let base = tex.rgb * decal.color.rgb;
    let ao_max = vec2<i32>(textureDimensions(ao_tex)) - 1;
    let ssao = textureLoad(ao_tex, clamp(c, vec2(0), ao_max), 0).r;
    let v = normalize(-p);
    var color = surface_light(p, n, v, base, vec2(0.0, clamp(decal.params.x, 0.045, 1.0)), ssao, ssao);
    color += base * decal.params.y;
    color = mix(color, frame.fog.rgb, fog_amount(p));
    return vec4(color * frame.params.x, alpha);
}
";

/// 지금 색을 이전 프레임 결과와 섞는 시간 안티에일리어싱. [`FULLSCREEN_VS`]·[`DEPTH_POSITION`]과 함께 쓴다.
pub const TAA: &str = r"
struct Taa {
    inv_view_proj: mat4x4<f32>,
    prev_view_proj: mat4x4<f32>,
    params: vec4<f32>,          // x = 지금 비율, y = 이력 유효
};
@group(0) @binding(0) var<uniform> taa: Taa;
@group(0) @binding(1) var current: texture_2d<f32>;
@group(0) @binding(2) var history: texture_2d<f32>;
@group(0) @binding(3) var scene_depth: texture_depth_2d;
@group(0) @binding(4) var samp: sampler;

fn inv_view_proj() -> mat4x4<f32> {
    return taa.inv_view_proj;
}

fn weight(c: vec3<f32>) -> f32 {
    return 1.0 / (1.0 + dot(c, vec3(0.2126, 0.7152, 0.0722)));
}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<i32>(frag.xy);
    let dims = vec2<i32>(textureDimensions(current)) - 1;
    let center = textureLoad(current, p, 0);
    if (taa.params.y < 0.5) {
        return center;
    }
    var lo = center.rgb;
    var hi = center.rgb;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let c = textureLoad(current, clamp(p + vec2(x, y), vec2(0), dims), 0).rgb;
            lo = min(lo, c);
            hi = max(hi, c);
        }
    }
    let prev = taa.prev_view_proj * vec4(position_at(p), 1.0);
    let prev_uv = vec2(prev.x / prev.w * 0.5 + 0.5, 0.5 - prev.y / prev.w * 0.5);
    if (prev.w <= 0.0 || any(prev_uv < vec2(0.0)) || any(prev_uv > vec2(1.0))) {
        return center;
    }
    let old = clamp(textureSampleLevel(history, samp, prev_uv, 0.0).rgb, lo, hi);
    let a = taa.params.x;
    let wc = weight(center.rgb) * a;
    let wo = weight(old) * (1.0 - a);
    return vec4((center.rgb * wc + old * wo) / max(wc + wo, 1e-5), center.a);
}
";

/// GPU 파티클의 이미터 값과 입자 구조 (그룹 0 바인딩 0).
pub const GPU_PARTICLE_TYPES: &str = r"
struct Emitter {
    origin: vec4<f32>,       // 뿜는 자리 (기준점에서), w = 시드 (비트)
    anchor: vec4<f32>,       // 기준점 (카메라 기준)
    axis: vec4<f32>,         // 뿜는 축, w = 퍼짐 cos
    gravity: vec4<f32>,      // 중력, w = 끌림
    ranges: vec4<f32>,       // 수명 최소·최대, 속도 최소·최대
    look: vec4<f32>,         // 크기 시작·끝, 밝기, 반지름
    start_color: vec4<f32>,
    end_color: vec4<f32>,
    step: vec4<u32>,         // dt (비트), 뿜기 시작 번호, 뿜을 수, 용량
    right: vec4<f32>,        // 카메라 오른쪽, w = 노출
    up: vec4<f32>,
    view_proj: mat4x4<f32>,
};
struct Particle {
    pos_age: vec4<f32>,
    vel_life: vec4<f32>,
};
@group(0) @binding(0) var<uniform> em: Emitter;
";

/// GPU 파티클을 뿜고 움직이는 컴퓨트 셰이더. [`GPU_PARTICLE_TYPES`] 뒤에 붙인다.
pub const GPU_PARTICLES: &str = r"
@group(0) @binding(1) var<storage, read_write> particles: array<Particle>;

fn hash(x: u32) -> u32 {
    var v = x;
    v ^= v >> 16u;
    v *= 0x7feb352du;
    v ^= v >> 15u;
    v *= 0x846ca68bu;
    v ^= v >> 16u;
    return v;
}

fn rand(seed: ptr<function, u32>) -> f32 {
    *seed = hash(*seed);
    return f32(*seed >> 8u) / 16777216.0;
}

@compute @workgroup_size(64)
fn simulate(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    let cap = em.step.w;
    if (i >= cap) {
        return;
    }
    let dt = bitcast<f32>(em.step.x);
    let offset = (i + cap - em.step.y) % cap;
    var p = particles[i];
    if (offset < em.step.z) {
        var s = hash(i * 747796405u + bitcast<u32>(em.origin.w));
        let axis = em.axis.xyz;
        let cos_t = mix(1.0, em.axis.w, rand(&s));
        let sin_t = sqrt(max(1.0 - cos_t * cos_t, 0.0));
        let phi = rand(&s) * 6.2831853;
        let helper = select(vec3(1.0, 0.0, 0.0), vec3(0.0, 0.0, 1.0), abs(axis.x) > 0.9);
        let t = normalize(cross(axis, helper));
        let b = cross(axis, t);
        let dir = axis * cos_t + (t * cos(phi) + b * sin(phi)) * sin_t;
        let speed = mix(em.ranges.z, em.ranges.w, rand(&s));
        let jitter = (vec3(rand(&s), rand(&s), rand(&s)) * 2.0 - 1.0) * em.look.w;
        let life = mix(em.ranges.x, em.ranges.y, rand(&s));
        p.pos_age = vec4(em.origin.xyz + jitter, 0.0);
        p.vel_life = vec4(dir * speed, life);
    } else if (p.vel_life.w > 0.0 && p.pos_age.w < p.vel_life.w) {
        let v = (p.vel_life.xyz + em.gravity.xyz * dt) * max(1.0 - em.gravity.w * dt, 0.0);
        p.vel_life = vec4(v, p.vel_life.w);
        p.pos_age = vec4(p.pos_age.xyz + v * dt, p.pos_age.w + dt);
    }
    particles[i] = p;
}
";

/// GPU 파티클을 카메라를 보는 사각형으로 그린다. [`GPU_PARTICLE_TYPES`] 뒤에 붙인다.
pub const GPU_PARTICLES_DRAW: &str = r"
@group(0) @binding(1) var<storage, read> particles: array<Particle>;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) corner: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> VsOut {
    var out: VsOut;
    let p = particles[instance];
    if (p.vel_life.w <= 0.0 || p.pos_age.w >= p.vel_life.w) {
        out.clip = vec4(2.0, 2.0, 2.0, 1.0);
        return out;
    }
    var corners = array<vec2<f32>, 6>(
        vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0),
        vec2(-1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, 1.0),
    );
    let c = corners[vertex];
    let t = clamp(p.pos_age.w / p.vel_life.w, 0.0, 1.0);
    let size = mix(em.look.x, em.look.y, t) * 0.5;
    let world = em.anchor.xyz + p.pos_age.xyz + (em.right.xyz * c.x + em.up.xyz * c.y) * size;
    out.clip = em.view_proj * vec4(world, 1.0);
    out.color = mix(em.start_color, em.end_color, t);
    out.corner = c;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let edge = 1.0 - smoothstep(0.4, 1.0, length(in.corner));
    return vec4(in.color.rgb * em.look.z * em.right.w, in.color.a * edge);
}
";

/// 깊이를 16×16 타일의 가장 먼 값으로 줄인다 (가림 컬링). [`FULLSCREEN_VS`]와 함께 쓴다.
pub const OCCLUSION_TILES: &str = r"
@group(0) @binding(0) var scene_depth: texture_depth_2d;

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let dims = vec2<i32>(textureDimensions(scene_depth));
    let base = vec2<i32>(frag.xy) * 16;
    var far = 1.0;
    for (var y = 0; y < 16; y++) {
        for (var x = 0; x < 16; x++) {
            let p = base + vec2(x, y);
            if (p.x < dims.x && p.y < dims.y) {
                far = min(far, textureLoad(scene_depth, p, 0));
            }
        }
    }
    return vec4(far);
}
";

/// 물 표면: 물결 법선·프레넬 하늘 반사·해 반짝임·물가 옅어짐. [`FRAME3D`]·[`PBR_LIGHT`]와 함께 쓴다.
pub const WATER: &str = r"
struct Water {
    model: mat4x4<f32>,
    color: vec4<f32>,      // rgb = 물색, a = 정면에서 본 불투명도
    waves: vec4<f32>,      // x = 물결 세기, y = 파장 (m), z = 빠르기, w = 물가 옅어짐 깊이 (m)
    clock: vec4<f32>,      // x = 시간 (초), y·z = 물결 기준 x·z
};
@group(1) @binding(0) var<storage, read> waters: array<Water>;
@group(1) @binding(1) var scene_depth: texture_depth_2d;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) @interpolate(flat) index: u32,
};

@vertex
fn vs_main(@builtin(vertex_index) vertex: u32, @builtin(instance_index) index: u32) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2(-0.5, -0.5), vec2(-0.5, 0.5), vec2(0.5, 0.5),
        vec2(-0.5, -0.5), vec2(0.5, 0.5), vec2(0.5, -0.5),
    );
    let c = corners[vertex];
    let world = waters[index].model * vec4(c.x, 0.0, c.y, 1.0);
    var out: VsOut;
    out.clip = frame.view_proj * world;
    out.world = world.xyz;
    out.index = index;
    return out;
}

// 방향 `dir`로 가는 물결 하나의 기울기 (x, z).
fn wave_slope(p: vec2<f32>, dir: vec2<f32>, wavelength: f32, time: f32) -> vec2<f32> {
    let k = 6.2831853 / max(wavelength, 0.01);
    return dir * (cos(dot(dir, p) * k + time * sqrt(9.8 * k)) * k * wavelength * 0.03);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let water = waters[in.index];
    let time = water.clock.x * water.waves.z;
    let p = in.world.xz + water.clock.yz;
    let wavelength = water.waves.y;
    var slope = wave_slope(p, vec2(0.8, 0.6), wavelength, time);
    slope += wave_slope(p, vec2(-0.5, 0.86), wavelength * 0.57, time);
    slope += wave_slope(p, vec2(0.3, -0.95), wavelength * 0.31, time);
    slope += wave_slope(p, vec2(-0.9, -0.4), wavelength * 0.17, time);
    let n = normalize(vec3(-slope.x * water.waves.x, 1.0, -slope.y * water.waves.x));
    let v = normalize(-in.world);
    let fresnel = 0.02 + 0.98 * pow(1.0 - clamp(dot(n, v), 0.0, 1.0), 5.0);

    // 물 두께: 뒤에 있는 표면까지의 시점 깊이 차 (무한 reverse-Z: 시점 깊이 = 1 / clip.w 보간값)
    let view_depth = 1.0 / in.clip.w;
    let near = in.clip.z * view_depth;
    let dims = vec2<i32>(textureDimensions(scene_depth)) - 1;
    let behind = textureLoad(scene_depth, clamp(vec2<i32>(in.clip.xy), vec2(0), dims), 0);
    let thickness = select(1e6, near / max(behind, 1e-7) - view_depth, behind > 0.0);
    let shore = clamp(thickness / max(water.waves.w, 1e-3), 0.0, 1.0);

    var r = reflect(-v, n);
    r.y = abs(r.y);
    var reflection = frame.ambient.rgb;
    if (frame.sky_info.w > 0.0) {
        reflection = sky_color(r, 0.0);
    }
    let body = surface_light(in.world, n, v, water.color.rgb, vec2(0.0, 0.6), 1.0, 1.0);
    var color = mix(body, reflection, fresnel);
    if (frame.params.y > 0.5) {
        let l = frame.dir_dirs[0].xyz;
        let h = normalize(l + v);
        let glint = pow(max(dot(n, h), 0.0), 600.0);
        color += frame.dir_colors[0].rgb * glint * sun_visibility(in.world, n);
    }
    color = mix(color, frame.fog.rgb, fog_amount(in.world));
    let alpha = mix(water.color.a, 1.0, fresnel) * shore;
    return vec4(color * frame.params.x, alpha);
}
";

/// 체적 안개: 카메라에서 표면까지 걸으며 해 그림자 밖 구간의 흩어진 빛을 더한다. [`FRAME3D`]·[`PBR_LIGHT`]·[`FULLSCREEN_VS`]·[`DEPTH_POSITION`]과 함께 쓴다.
pub const VOLUMETRIC: &str = r"
struct Volumetric {
    params: vec4<f32>,     // x = 세기, y = 거리 (m), z = 앞쪽 치우침 (0..1)
};
@group(1) @binding(0) var<uniform> vol: Volumetric;
@group(1) @binding(1) var scene_depth: texture_depth_2d;

fn inv_view_proj() -> mat4x4<f32> {
    return frame.inv_view_proj;
}

const VOLUMETRIC_STEPS: i32 = 16;

// 해 그림자 한 번 읽기 (흐림 없음).
fn sun_lit(world: vec3<f32>) -> f32 {
    if (frame.shadow_params.x < 0.5) {
        return 1.0;
    }
    let depth = dot(world, frame.forward.xyz);
    let count = i32(frame.params.w);
    for (var i = 0; i < count; i++) {
        if (depth < frame.cascade_splits[i]) {
            let q = frame.shadow_mats[i] * vec4(world, 1.0);
            let s = q.xyz / q.w;
            let uv = vec2(s.x * 0.5 + 0.5, -s.y * 0.5 + 0.5);
            if (any(uv < vec2(0.0)) || any(uv > vec2(1.0)) || s.z > 1.0 || s.z < 0.0) {
                return 1.0;
            }
            return textureSampleCompareLevel(shadow_map, shadow_sampler, uv, i, s.z);
        }
    }
    return 1.0;
}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    if (frame.params.y < 0.5) {
        return vec4(0.0);
    }
    let p = position_at(vec2<i32>(frag.xy));
    let reach = min(length(p), vol.params.y);
    let dir = normalize(p);
    let l = frame.dir_dirs[0].xyz;
    let g = clamp(vol.params.z, 0.0, 0.95);
    let phase = (1.0 - g * g) / (12.566371 * pow(1.0 + g * g - 2.0 * g * dot(dir, l), 1.5));
    let sigma = frame.fog.w * vol.params.x;
    let noise = fract(52.9829189 * fract(dot(frag.xy, vec2(0.06711056, 0.00583715))));
    let stride = reach / f32(VOLUMETRIC_STEPS);
    var scattered = 0.0;
    for (var i = 0; i < VOLUMETRIC_STEPS; i++) {
        let t = (f32(i) + noise) * stride;
        scattered += sun_lit(dir * t) * exp(-sigma * t);
    }
    let light = frame.dir_colors[0].rgb * (scattered * stride * sigma * phase);
    return vec4(light * frame.params.x, 0.0);
}
";
