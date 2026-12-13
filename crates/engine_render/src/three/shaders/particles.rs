//! GPU 파티클: 구조, 시뮬레이션 컴퓨트, 그리기.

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
