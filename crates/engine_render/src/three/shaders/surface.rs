//! 표면을 칠하는 셰이더: PBR 조명, 하늘, 그림자 깊이, 데칼, 물.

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
