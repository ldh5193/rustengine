//! 화면 공간 패스: 톤매핑, 자동 노출, SSAO, TAA, 체적 안개, 가림 타일.

/// HDR를 톤매핑·색 보정해 메인 텍스처에 합성한다. [`FULLSCREEN_VS`]와 함께 쓴다.
pub const TONEMAP: &str = r"
@group(0) @binding(0) var hdr: texture_2d<f32>;
@group(0) @binding(1) var adapted: texture_2d<f32>;
struct Post {
    exposure: vec4<f32>,   // x = 노출 배율, y = 자동 노출, z = 자동 최소 배율, w = 자동 최대 배율
    grade: vec4<f32>,      // x = 대비, y = 채도, z = 색온도 (-1 차갑게 .. 1 따뜻하게), w = 비네트
    size: vec4<f32>,       // xy = HDR 크기, z = FXAA, w = 키울 때 또렷하게 하는 세기
    out: vec4<f32>,        // xy = 화면 크기, z = HDR을 화면 크기로 키움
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

/// 화면 픽셀 → HDR 텍셀 네 개를 섞은 색에, 둘레 평균과의 차를 더해 또렷하게 한다 (네 텍셀 범위 안에서).
fn upscaled(position: vec2<f32>, s: f32) -> vec3<f32> {
    let at = position / max(post.out.xy, vec2(1.0)) * post.size.xy - 0.5;
    let base = vec2<i32>(floor(at));
    let f = fract(at);
    let a = graded(base, s);
    let b = graded(base + vec2(1, 0), s);
    let c = graded(base + vec2(0, 1), s);
    let d = graded(base + vec2(1, 1), s);
    let color = mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
    if (post.size.w <= 0.0) {
        return color;
    }
    let near = base + vec2<i32>(round(f));
    let around = (graded(near + vec2(0, -1), s) + graded(near + vec2(0, 1), s)
        + graded(near + vec2(-1, 0), s) + graded(near + vec2(1, 0), s)) * 0.25;
    let low = min(min(a, b), min(c, d));
    let high = max(max(a, b), max(c, d));
    return clamp(color + (color - around) * post.size.w, low, high);
}

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    var p = vec2<i32>(position.xy);
    let s = scale();
    var mapped: vec3<f32>;
    if (post.out.z > 0.5) {
        mapped = upscaled(position.xy, s);
        p = vec2<i32>(position.xy / max(post.out.xy, vec2(1.0)) * post.size.xy);
    } else {
        mapped = graded(p, s);
    }
    if (post.size.z > 0.5) {
        mapped = fxaa(p, s, mapped);
    }
    if (post.grade.w > 0.0) {
        let uv = position.xy / max(post.out.xy, vec2(1.0));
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

/// 지금 색을 이전 프레임 결과와 섞는 시간 안티에일리어싱. [`FULLSCREEN_VS`]·[`DEPTH_POSITION`]과 함께 쓴다.
pub const TAA: &str = r"
struct Taa {
    inv_view_proj: mat4x4<f32>,
    prev_view_proj: mat4x4<f32>,
    params: vec4<f32>,          // x = 지금 비율, y = 이력 유효, z = 이력이 더 큼 (키움), w = 키울 때 지금 비율
    sizes: vec4<f32>,           // xy = 지금 색 크기, zw = 이력 크기
    jitter: vec4<f32>,          // xy = 이번 프레임 흔들기 (지금 색 텍셀)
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

/// 이력 픽셀마다 가장 가까운 지금 색 표본을, 표본이 픽셀 한가운데에 가까울수록 많이 섞어 이력 크기로 모은다.
fn upscale(frag: vec2<f32>) -> vec4<f32> {
    let uv = frag / taa.sizes.zw;
    let at = uv * taa.sizes.xy + taa.jitter.xy;
    let dims = vec2<i32>(taa.sizes.xy) - 1;
    let p = clamp(vec2<i32>(floor(at)), vec2(0), dims);
    let smooth_now = textureSampleLevel(current, samp, at / taa.sizes.xy, 0.0);
    if (taa.params.y < 0.5) {
        return smooth_now;
    }
    let center = textureLoad(current, p, 0);
    var lo = center.rgb;
    var hi = center.rgb;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let c = textureLoad(current, clamp(p + vec2(x, y), vec2(0), dims), 0).rgb;
            lo = min(lo, c);
            hi = max(hi, c);
        }
    }
    let off = at - (vec2<f32>(p) + 0.5);
    let seen = (vec2<f32>(p) + 0.5 - taa.jitter.xy) / taa.sizes.xy;
    let prev = taa.prev_view_proj * vec4(position_at(p), 1.0);
    let prev_uv = vec2(prev.x / prev.w * 0.5 + 0.5, 0.5 - prev.y / prev.w * 0.5) + (uv - seen);
    if (prev.w <= 0.0 || any(prev_uv < vec2(0.0)) || any(prev_uv > vec2(1.0))) {
        return smooth_now;
    }
    let old = clamp(textureSampleLevel(history, samp, prev_uv, 0.0).rgb, lo, hi);
    let a = max(taa.params.w * exp(-8.0 * dot(off, off)), 0.02);
    let wc = weight(center.rgb) * a;
    let wo = weight(old) * (1.0 - a);
    return vec4((center.rgb * wc + old * wo) / max(wc + wo, 1e-5), smooth_now.a);
}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    if (taa.params.z > 0.5) {
        return upscale(frag.xy);
    }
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
