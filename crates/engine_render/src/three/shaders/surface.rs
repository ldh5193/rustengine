//! 표면을 칠하는 셰이더: PBR 조명, 하늘, 그림자 깊이, 데칼, 물.

/// 3D 물체 셰이더의 앞부분: 머티리얼 텍스처, 정점 형식, 표면 함수가 주고받는 값. `FRAME3D`·`PBR_LIGHT`·`OBJECT3D` 뒤에 붙인다.
pub const PBR_HEAD: &str = r"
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
    @location(5) local: vec3<f32>,
};

/// 표면 값 (머티리얼과 텍스처로 채운 뒤 `surface`가 바꾼다).
struct Surface {
    /// 기본색 (선형)과 알파
    base_color: vec4<f32>,
    /// 발광 (cd/m²)
    emissive: vec3<f32>,
    metallic: f32,
    roughness: f32,
    /// 월드 법선
    normal: vec3<f32>,
    /// 환경광 차폐 (1 = 안 가림)
    occlusion: f32,
};

/// `surface`가 받는 값.
struct SurfaceInput {
    /// 물체 공간 위치
    local: vec3<f32>,
    /// 카메라 기준 월드 위치
    world: vec3<f32>,
    uv: vec2<f32>,
    /// 매개변수 앞 넷 (`SurfaceShader3d.params[0..4]`)
    params0: vec4<f32>,
    /// 매개변수 뒤 넷 (`SurfaceShader3d.params[4..8]`)
    params1: vec4<f32>,
    /// 게임 시간 (초, 한 시간마다 0으로 돌아간다)
    time: f32,
};

/// `vertex`가 받는 값.
struct VertexInput {
    /// 물체 공간 법선
    normal: vec3<f32>,
    uv: vec2<f32>,
    params0: vec4<f32>,
    params1: vec4<f32>,
    time: f32,
};
";

/// 내장 표면 함수: 머티리얼 값을 그대로 쓴다.
pub const SURFACE_DEFAULT: &str = r"
fn surface(s: Surface, in: SurfaceInput) -> Surface {
    return s;
}
";

/// 내장 정점 함수: 정점을 옮기지 않는다.
pub const VERTEX_DEFAULT: &str = r"
fn vertex(position: vec3<f32>, in: VertexInput) -> vec3<f32> {
    return position;
}
";

/// 3D 물체를 PBR로 칠한다 (출력은 노출을 곱한 선형 HDR). `PBR_HEAD`와 `surface`·`vertex` 함수 뒤에 붙인다.
pub const PBR_TAIL: &str = r"
@vertex
fn vs_main(in: VsIn, @builtin(instance_index) instance: u32) -> VsOut {
    let index = instances[instance];
    let object = objects[index];
    let local = vertex(in.position, VertexInput(in.normal, in.uv, object.custom0, object.custom1, object.custom2.x));
    let world = object.model * vec4(local, 1.0);
    var out: VsOut;
    out.index = index;
    out.clip = frame.view_proj * world;
    out.world = world.xyz;
    out.local = local;
    out.normal = (object.normal * vec4(in.normal, 0.0)).xyz;
    out.uv = in.uv;
    out.tangent = vec4((object.model * vec4(in.tangent.xyz, 0.0)).xyz, in.tangent.w);
    return out;
}

/// 한 픽셀 안에서 법선이 도는 정도 (작은 곡면·먼 물체일수록 크다).
fn normal_spread(n: vec3<f32>) -> f32 {
    let dx = dpdx(n);
    let dy = dpdy(n);
    return min(dot(dx, dx) + dot(dy, dy), 0.18);
}

/// 법선이 도는 만큼 거칠기를 올려 정반사가 한 점에 몰리지 않게 한다.
fn steady_roughness(roughness: f32, spread: f32) -> f32 {
    let a = roughness * roughness;
    return sqrt(sqrt(clamp(a * a + spread, 0.0, 1.0)));
}

@fragment
fn fs_main(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let object = objects[in.index];
    var n = normalize(in.normal);
    let spread = normal_spread(n);
    if (!front && object.extra.w > 0.5) {
        n = -n;
    }
    let tn_raw = textureSample(normal_tex, mat_samp, in.uv).xyz * 2.0 - 1.0;
    if (object.extra.z > 0.5) {
        let t = normalize(in.tangent.xyz - n * dot(n, in.tangent.xyz));
        let b = cross(n, t) * in.tangent.w;
        let tn = vec3(tn_raw.xy * object.extra.x, tn_raw.z);
        n = normalize(t * tn.x + b * tn.y + n * tn.z);
    }
    let mr = textureSample(mr_tex, mat_samp, in.uv);
    var s: Surface;
    s.base_color = object.base_color * textureSample(base_tex, mat_samp, in.uv);
    s.emissive = object.emissive.rgb * textureSample(emissive_tex, mat_samp, in.uv).rgb;
    s.metallic = object.params.x * mr.b;
    s.roughness = object.params.y * mr.g;
    s.normal = n;
    s.occlusion = mix(1.0, textureSample(occlusion_tex, mat_samp, in.uv).r, object.extra.y);
    s = surface(s, SurfaceInput(in.local, in.world, in.uv, object.custom0, object.custom1, object.custom2.x));
    if (object.params.w > 0.0 && s.base_color.a < object.params.w) {
        discard;
    }
    if (object.params.z > 0.5) {
        return vec4((s.base_color.rgb + s.emissive) * frame.params.x, s.base_color.a);
    }
    let metallic = clamp(s.metallic, 0.0, 1.0);
    let roughness = steady_roughness(clamp(s.roughness, 0.045, 1.0), spread);
    let v = normalize(-in.world);
    let ao_max = vec2<i32>(textureDimensions(ao_tex)) - 1;
    let ssao = textureLoad(ao_tex, clamp(vec2<i32>(in.clip.xy), vec2(0), ao_max), 0).r;
    let occlusion = s.occlusion * ssao;

    var color = surface_light(in.world, normalize(s.normal), v, s.base_color.rgb, vec2(metallic, roughness), occlusion, ssao);
    color += s.emissive;
    color = mix(color, frame.fog.rgb, fog_amount(in.world));
    return vec4(color * frame.params.x, s.base_color.a);
}
";

/// PBR 조명 함수 (GGX·그림자·안개·화면 공간 반사·`surface_light`). `FRAME3D` 뒤에 붙인다.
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

/// 카메라 기준 위치 `p`가 지난 프레임 화면에서 보인 색 (a = 화면 안쪽일수록 1)
fn scene_color_at(p: vec3<f32>) -> vec4<f32> {
    let clip = frame.prev_view_proj * vec4(p, 1.0);
    if (clip.w <= 0.0) {
        return vec4(0.0);
    }
    let ndc = clip.xy / clip.w;
    let edge = 1.0 - max(abs(ndc.x), abs(ndc.y));
    if (edge <= 0.0) {
        return vec4(0.0);
    }
    let texel = 0.5 / vec2<f32>(textureDimensions(scene_tex));
    let uv = clamp(vec2(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5), texel, vec2(1.0) - texel);
    let color = textureSampleLevel(scene_tex, sky_samp, uv, 0.0).rgb * frame.scene_params.y;
    return vec4(color, smoothstep(0.0, 0.15, edge));
}

/// 카메라 기준 위치 `p`가 깊이 프리패스의 표면보다 얼마나 뒤에 있는지 (m, 화면 밖·하늘 앞이면 큰 음수)
fn depth_gap(p: vec3<f32>) -> f32 {
    let clip = frame.view_proj * vec4(p, 1.0);
    if (clip.w <= 0.0) {
        return -1e9;
    }
    let ndc = clip.xy / clip.w;
    if (any(abs(ndc) >= vec2(1.0))) {
        return -1e9;
    }
    let size = vec2<f32>(textureDimensions(frame_depth));
    let at = vec2<i32>(vec2(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5) * size);
    let d = textureLoad(frame_depth, clamp(at, vec2(0), vec2<i32>(size) - 1), 0);
    if (d <= 0.0) {
        return -1e9;
    }
    return clip.w - clip.z / d;
}

/// 화면 공간 반사: `r` 쪽으로 깊이 프리패스를 따라 걸어 맞은 점의 지난 프레임 색 (a = 믿을 만한 정도)
fn screen_reflection(world: vec3<f32>, n: vec3<f32>, r: vec3<f32>) -> vec4<f32> {
    let toward = smoothstep(-0.5, 0.0, dot(r, frame.forward.xyz));
    if (toward <= 0.0) {
        return vec4(0.0);
    }
    let dist = length(world);
    let screen = frame.view_proj * vec4(world, 1.0);
    let pixel = (screen.xy / max(screen.w, 1e-6)) * vec2<f32>(textureDimensions(frame_depth));
    let noise = fract(52.9829189 * fract(dot(pixel, vec2(0.06711056, 0.00583715))));
    let origin = world + n * (0.02 + dist * 0.004);
    var step = max(dist * 0.02, 0.02);
    var t = step * (0.5 + noise);
    var before = 0.0;
    var found = false;
    var near = 1.0;
    for (var i = 0; i < 32; i++) {
        let gap = depth_gap(origin + r * t);
        if (gap > 0.0 && gap < step * 2.0 + 0.05) {
            found = true;
            // 멀리서 맞은 것은 서서히 환경 반사로 돌아간다
            near = 1.0 - smoothstep(16.0, 31.0, f32(i));
            break;
        }
        before = t;
        step *= 1.15;
        t += step;
    }
    if (!found) {
        return vec4(0.0);
    }
    for (var i = 0; i < 5; i++) {
        let mid = (before + t) * 0.5;
        if (depth_gap(origin + r * mid) > 0.0) {
            t = mid;
        } else {
            before = mid;
        }
    }
    let seen = scene_color_at(origin + r * t);
    return vec4(seen.rgb, seen.a * toward * near);
}

/// 프로브 격자에서 법선 쪽 주변색을 읽는다 (a = 상자 안쪽일수록 1). 여섯 방향 색이 x로 나란히 들어 있다.
fn grid_light(world: vec3<f32>, n: vec3<f32>) -> vec4<f32> {
    if (frame.grid_extent.w < 0.5) {
        return vec4(0.0);
    }
    let ext = frame.grid_extent.xyz;
    let counts = frame.grid_counts.xyz;
    // 벽 안쪽 격자점의 어둠이 새지 않게 표면에서 조금 띄워 읽는다
    let local = world + n * (0.25 * ext.x * 2.0 / counts.x) - frame.grid_center.xyz;
    let edge = min(min(ext.x - abs(local.x), ext.y - abs(local.y)), ext.z - abs(local.z));
    if (edge <= 0.0) {
        return vec4(0.0);
    }
    let uvw = clamp(local / (2.0 * ext) + 0.5, 0.5 / counts, vec3(1.0) - 0.5 / counts);
    let weight = n * n;
    let side = vec3(select(1.0, 0.0, n.x > 0.0), select(3.0, 2.0, n.y > 0.0), select(5.0, 4.0, n.z > 0.0));
    var color = weight.x * textureSampleLevel(grid_tex, sky_samp, vec3((side.x + uvw.x) / 6.0, uvw.yz), 0.0).rgb;
    color += weight.y * textureSampleLevel(grid_tex, sky_samp, vec3((side.y + uvw.x) / 6.0, uvw.yz), 0.0).rgb;
    color += weight.z * textureSampleLevel(grid_tex, sky_samp, vec3((side.z + uvw.x) / 6.0, uvw.yz), 0.0).rgb;
    return vec4(color, clamp(edge, 0.0, 1.0));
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
    // 매끈한 표면은 환경 반사 대신 화면 안에서 맞은 것을 비춘다
    var mirror = vec4(0.0);
    let gloss = (1.0 - smoothstep(0.25, 0.6, roughness)) * min(frame.scene_params.z, 1.0) * frame.scene_params.x;
    if (gloss > 0.01) {
        mirror = screen_reflection(world, n, r);
        mirror.a *= gloss;
    }
    let open = 1.0 - mirror.a;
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
        probe_light += (spec * env_brdf(f0, roughness, nov) * w * open + diffuse * around * share * env) * info.w;
        covered += w;
        lit += share;
    }
    let grid = grid_light(world, n);
    let grid_share = grid.a * (1.0 - lit);
    probe_light += diffuse * grid.rgb * (grid_share * env * frame.grid_center.w);
    lit += grid_share;
    color += (probe_light + mirror.rgb * env_brdf(f0, roughness, nov) * mirror.a) * occlusion;
    color += frame.ambient.rgb * (diffuse * (1.0 - lit) + f0 * (1.0 - roughness) * 0.5 * open) * occlusion;
    if (frame.sky_info.w > 0.0) {
        let mips = max(frame.sky_info.z - 1.0, 0.0);
        let irradiance = sky_color(n, mips);
        let prefiltered = sky_color(r, roughness * mips);
        color += (diffuse * irradiance * (1.0 - lit)
            + prefiltered * env_brdf(f0, roughness, nov) * (1.0 - covered) * open)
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

/// 물 표면: 물결 법선·프레넬 반사(하늘·화면 공간)·굴절·해 반짝임·물가 옅어짐. [`FRAME3D`]·[`PBR_LIGHT`]와 함께 쓴다.
pub const WATER: &str = r"
struct Water {
    model: mat4x4<f32>,
    color: vec4<f32>,      // rgb = 물색, a = 정면에서 본 불투명도
    waves: vec4<f32>,      // x = 물결 세기, y = 파장 (m), z = 빠르기, w = 물가 옅어짐 깊이 (m)
    clock: vec4<f32>,      // x = 시간 (초), y·z = 물결 기준 x·z, w = 굴절 세기
};
@group(1) @binding(0) var<storage, read> waters: array<Water>;
@group(1) @binding(1) var scene_depth: texture_depth_2d;
@group(1) @binding(2) var opaque_tex: texture_2d<f32>;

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
    if (frame.scene_params.x > 0.5 && frame.scene_params.z > 0.0) {
        // 물결마다 맞고 빗나가 얼룩지지 않게, 잔잔한 쪽으로 눕힌 법선으로 걷는다
        let calm = normalize(vec3(n.x * 0.3, n.y, n.z * 0.3));
        let mirror = screen_reflection(in.world, calm, reflect(-v, calm));
        reflection = mix(reflection, mirror.rgb, mirror.a * min(frame.scene_params.z, 1.0));
    }
    let body = surface_light(in.world, n, v, water.color.rgb, vec2(0.0, 0.6), 1.0, 1.0);
    var below = body;
    var alpha = mix(water.color.a, 1.0, fresnel);
    if (water.clock.w > 0.0) {
        // 물결 기울기만큼 밀린 자리의 뒤 표면을 반투명 전의 장면 색에서 읽는다 (물보다 앞이면 밀지 않는다)
        let size = vec2<f32>(dims + 1);
        let straight = in.clip.xy / size;
        var uv = straight + n.xz * (water.clock.w * 0.1 * shore / max(view_depth, 1.0));
        var d = textureLoad(scene_depth, clamp(vec2<i32>(uv * size), vec2(0), dims), 0);
        if (d >= in.clip.z) {
            uv = straight;
            d = behind;
        }
        let texel = 0.5 / size;
        let seen = textureSampleLevel(opaque_tex, sky_samp, clamp(uv, texel, vec2(1.0) - texel), 0.0).rgb
            / max(frame.params.x, 1e-12);
        let depth = select(1e6, near / max(d, 1e-7) - view_depth, d > 0.0);
        below = mix(body, seen, pow(1.0 - clamp(water.color.a, 0.0, 0.99), max(depth, 0.0)));
        alpha = 1.0;
    }
    var color = mix(below, reflection, fresnel);
    if (frame.params.y > 0.5) {
        let l = frame.dir_dirs[0].xyz;
        let h = normalize(l + v);
        let glint = pow(max(dot(n, h), 0.0), 600.0);
        color += frame.dir_colors[0].rgb * glint * sun_visibility(in.world, n);
    }
    color = mix(color, frame.fog.rgb, fog_amount(in.world));
    return vec4(color * frame.params.x, alpha * shore);
}
";
