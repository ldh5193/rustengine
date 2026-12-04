// 숨 쉬듯 밝아졌다 어두워지는 스프라이트 머티리얼. params0.rgb = 색, params1.x = 초당 횟수.
fn material(m: MaterialInput) -> vec4<f32> {
    let base = sample(m.uv) * m.color;
    let pulse = 0.6 + 0.4 * sin(m.time * 6.2831853 * m.params1.x);
    return vec4(base.rgb * m.params0.rgb * pulse, base.a);
}
