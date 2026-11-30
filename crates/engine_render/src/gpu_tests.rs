//! GPU 테스트 (M9 G1): 오프스크린으로 실제로 그려서 픽셀을 CPU 계산과 비교한다.
//! GPU(또는 소프트웨어 Vulkan)가 없으면 건너뛴다 — CI에서는 lavapipe가 있으면 돈다.

use engine_asset::{Assets, Image};
use engine_graphics::Color;
use glam::{Mat4, Quat, Vec3};

use crate::extract::{ExtractedFrame, MeshKey, Object3d};
use crate::render3d::ObjectUniform;
use crate::renderer::{Renderer, TargetKind};

const SIZE: u32 = 64;

fn renderer() -> Option<Renderer> {
    match pollster::block_on(Renderer::new(TargetKind::Offscreen(SIZE, SIZE))) {
        Ok(r) => Some(r),
        Err(error) => {
            tracing::warn!(%error, "GPU 없음 — 건너뜀");
            None
        }
    }
}

fn plane(model: Mat4, base: f32, metallic: f32, roughness: f32) -> Object3d {
    Object3d {
        mesh: MeshKey::Plane(4.0_f32.to_bits()),
        uniform: ObjectUniform {
            model: model.to_cols_array_2d(),
            normal: model.inverse().transpose().to_cols_array_2d(),
            base_color: [base, base, base, 1.0],
            emissive: [0.0; 4],
            params: [metallic, roughness, 0.0, 0.0],
            _pad: [[0.0; 4]; 5],
        },
        base_texture: 0,
        mr_texture: 0,
    }
}

/// 정면 판, 정면 해: 카메라 원점에서 -Z를 보고, 판은 z = -2에서 +Z를 향한다.
fn head_on(
    illuminance: f32,
    exposure: f32,
    base: f32,
    metallic: f32,
    roughness: f32,
) -> ExtractedFrame {
    let mut frame = ExtractedFrame {
        clear: Color::rgba(0.0, 0.0, 0.0, 1.0),
        ..ExtractedFrame::default()
    };
    let three = &mut frame.three;
    three.active = true;
    three.view = Mat4::IDENTITY;
    three.fov = 60f32.to_radians();
    three.near = 0.1;
    three.exposure = exposure;
    let model = Mat4::from_rotation_translation(
        Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
        Vec3::new(0.0, 0.0, -2.0),
    );
    three.objects.push(plane(model, base, metallic, roughness));
    three.suns.push((Vec3::Z, Vec3::splat(illuminance), false));
    frame
}

fn center_pixel(renderer: &mut Renderer, frame: &ExtractedFrame, name: &str) -> [u8; 4] {
    let path =
        std::env::temp_dir().join(format!("rustengine-gpu-{name}-{}.png", std::process::id()));
    let images = Assets::<Image>::default();
    renderer.render(
        frame,
        &images,
        &Assets::default(),
        Some((path.as_path(), false)),
        &mut crate::renderer::UiFrames::default(),
    );
    let bytes = engine_platform::fs::read_bytes(&path).unwrap();
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    let i = ((info.height / 2 * info.width + info.width / 2) * 4) as usize;
    [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
}

/// CPU 기준: 정면(N = V = L)일 때 셰이더와 같은 식 → 노출 → ACES → sRGB 8비트.
fn expected(illuminance: f32, exposure: f32, base: f32, metallic: f32, roughness: f32) -> u8 {
    let pi = std::f32::consts::PI;
    let a = roughness.clamp(0.045, 1.0).powi(2);
    let d = 1.0 / (pi * a * a); // GGX, N·H = 1
    let v = 0.5 / 2.0; // Smith 높이 상관, N·V = N·L = 1
    let f0 = 0.04 * (1.0 - metallic) + base * metallic;
    let diffuse = base * (1.0 - metallic);
    let radiance = (diffuse / pi + d * v * f0) * illuminance * exposure;
    let aces = ((radiance * (2.51 * radiance + 0.03))
        / (radiance * (2.43 * radiance + 0.59) + 0.14))
        .clamp(0.0, 1.0);
    let srgb = if aces <= 0.003_130_8 {
        aces * 12.92
    } else {
        1.055 * aces.powf(1.0 / 2.4) - 0.055
    };
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "0..255로 자른 값"
    )]
    let byte = (srgb * 255.0).round().clamp(0.0, 255.0) as u8;
    byte
}

#[test]
fn pbr_matches_cpu_reference() {
    let Some(mut renderer) = renderer() else {
        return;
    };
    // (조도, 노출, 기본색, 금속성, 거칠기): 무광 회색, 매끈한 회색(정반사 강함), 금속
    let cases = [
        (10_000.0, 0.001, 0.5, 0.0, 1.0),
        (10_000.0, 0.0005, 0.5, 0.0, 0.3),
        (3_000.0, 0.001, 0.8, 1.0, 0.6),
        (1_000.0, 0.001, 0.2, 0.0, 0.9),
    ];
    for (i, (e, x, base, m, r)) in cases.into_iter().enumerate() {
        let got = center_pixel(
            &mut renderer,
            &head_on(e, x, base, m, r),
            &format!("case{i}"),
        );
        let want = expected(e, x, base, m, r);
        for (channel, value) in got.iter().take(3).enumerate() {
            assert!(
                value.abs_diff(want) <= 2,
                "경우 {i} 채널 {channel}: GPU {value} / CPU {want} (전체 {got:?})"
            );
        }
    }
}

#[test]
fn background_keeps_clear_color_and_graph_reports_passes() {
    let Some(mut renderer) = renderer() else {
        return;
    };
    let mut frame = head_on(10_000.0, 0.001, 0.5, 0.0, 1.0);
    frame.three.objects.clear();
    frame.clear = Color::rgba(0.0, 1.0, 0.0, 1.0);
    let px = center_pixel(&mut renderer, &frame, "empty");
    assert_eq!(px, [0, 255, 0, 255], "물체가 없으면 배경색");
    let names: Vec<&str> = renderer
        .report
        .passes
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(
        names,
        ["main2d", "screenshot"],
        "3D 사슬은 빠진다: {:?}",
        renderer.report.culled
    );
}
