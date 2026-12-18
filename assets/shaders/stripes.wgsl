// 가로 줄무늬를 칠하고 겉을 물결치게 하는 표면 셰이더. params0.rgb = 줄무늬 색, params0.w = 줄무늬 발광 (cd/m²), params1.x = 물결 높이 (m).
fn vertex(position: vec3<f32>, in: VertexInput) -> vec3<f32> {
    let wave = sin(position.y * 9.0 + in.time * 3.0);
    return position + in.normal * (wave * in.params1.x);
}

fn surface(s: Surface, in: SurfaceInput) -> Surface {
    var out = s;
    let band = step(0.5, fract(in.local.y * 4.0));
    out.base_color = vec4(mix(s.base_color.rgb, in.params0.rgb, band), s.base_color.a);
    out.emissive = s.emissive + in.params0.rgb * (in.params0.w * band);
    return out;
}
