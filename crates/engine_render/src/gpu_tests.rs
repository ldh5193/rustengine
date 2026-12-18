//! GPU 테스트: 오프스크린으로 그린 픽셀을 CPU 계산과 비교한다 (GPU가 없으면 건너뛴다).

use engine_asset::{Assets, Image};
use engine_graphics::Color;
use glam::{Mat4, Quat, Vec3};

use crate::extract::ExtractedFrame;
use crate::output::TargetKind;
use crate::renderer::Renderer;
use crate::shader_source::ShaderData;
use crate::three::ObjectUniform;
use crate::three::extract::{MeshKey, Object3d};
use crate::two::extract::{FxData, NO_FX, SpriteData};

const SIZE: u32 = 64;

fn renderer() -> Option<Renderer> {
    match pollster::block_on(Renderer::new(
        TargetKind::Offscreen(SIZE, SIZE),
        crate::output::Selection::default(),
    )) {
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
            extra: [1.0, 0.0, 0.0, 0.0],
            custom: [[0.0; 4]; 4],
        },
        textures: [0; 5],
        blend: false,
        double_sided: false,
        depth: 2.0,
        bounds: [0.0, 0.0, 0.0, -1.0],
        skinned: None,
        generated: None,
        shader: 0,
    }
}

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
        &mut crate::ui::UiFrames::default(),
    );
    let bytes = engine_platform::fs::read_bytes(&path).unwrap();
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    let i = ((info.height / 2 * info.width + info.width / 2) * 4) as usize;
    [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
}

fn expected(illuminance: f32, exposure: f32, base: f32, metallic: f32, roughness: f32) -> u8 {
    let pi = std::f32::consts::PI;
    let a = roughness.clamp(0.045, 1.0).powi(2);
    let d = 1.0 / (pi * a * a);
    let v = 0.5 / 2.0;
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
fn shadows_are_drawn_on_the_first_frame_a_light_casts_them() {
    let Some(mut renderer) = renderer() else {
        return;
    };
    let mut frame = head_on(1000.0, 1.0, 0.5, 0.0, 0.5);
    frame.three.suns[0].2 = true;
    center_pixel(&mut renderer, &frame, "first-shadow");
    let stats = renderer
        .report
        .resources
        .iter()
        .find(|(name, _)| name == "stats3d")
        .map(|(_, text)| text.clone())
        .unwrap();
    assert!(
        !stats.contains("그림자 그리기 호출 0"),
        "첫 프레임부터 그림자 층에 물체가 그려져야 한다: {stats}"
    );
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

fn pixels(renderer: &mut Renderer, frame: &ExtractedFrame, name: &str) -> (u32, Vec<u8>) {
    let path =
        std::env::temp_dir().join(format!("rustengine-gpu-{name}-{}.png", std::process::id()));
    renderer.render(
        frame,
        &Assets::<Image>::default(),
        &Assets::default(),
        Some((path.as_path(), false)),
        &mut crate::ui::UiFrames::default(),
    );
    let bytes = engine_platform::fs::read_bytes(&path).unwrap();
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    (info.width, buf)
}

fn at(image: &(u32, Vec<u8>), x: u32, y: u32) -> [u8; 3] {
    let i = ((y * image.0 + x) * 4) as usize;
    [image.1[i], image.1[i + 1], image.1[i + 2]]
}

/// 카메라 가운데 기준 (x, y)에 w×h 단색 사각형 (배율 1, 화면 64×64).
fn square(x: f32, y: f32, w: f32, h: f32, color: [f32; 4], fx: u32) -> SpriteData {
    SpriteData {
        center: [x, y],
        size: [w, h],
        scale: [1.0, 1.0],
        axis: [1.0, 0.0],
        anchor: [0.5, 0.5],
        color,
        flip_x: false,
        sort: engine_graphics::SortKey::default(),
        rect: [0.0; 4],
        image: 0,
        missing: false,
        slice: [0.0; 4],
        entity: engine_ecs::World::new().spawn(engine_transform::Transform::default()),
        fx,
    }
}

fn flat() -> ExtractedFrame {
    ExtractedFrame {
        zoom: 1.0,
        clear: Color::rgba(0.0, 0.0, 0.0, 1.0),
        ..ExtractedFrame::default()
    }
}

#[test]
fn sprite_effects_flash_and_dissolve_and_mask_change_pixels() {
    let Some(mut renderer) = renderer() else {
        return;
    };
    let mut frame = flat();
    frame.fx.push(FxData {
        flash: [1.0, 0.0, 0.0, 1.0],
        ..FxData::default()
    });
    frame.fx.push(FxData {
        dissolve: [0.0, 0.0, 0.0, 1.0],
        ..FxData::default()
    });
    frame
        .sprites
        .push(square(-16.0, 16.0, 20.0, 20.0, [1.0; 4], 0));
    frame
        .sprites
        .push(square(16.0, 16.0, 20.0, 20.0, [1.0; 4], 1));
    let shot = pixels(&mut renderer, &frame, "fx");
    assert_eq!(at(&shot, 16, 16), [255, 0, 0], "번쩍임 1 = 번쩍임 색");
    assert_eq!(at(&shot, 48, 16), [0, 0, 0], "디졸브 1 = 다 사라짐");

    let mut frame = flat();
    frame.fx.push(FxData {
        is_mask: true,
        ..FxData::default()
    });
    frame.fx.push(FxData {
        mask: 1,
        ..FxData::default()
    });
    frame.fx.push(FxData {
        mask: 2,
        ..FxData::default()
    });
    frame
        .sprites
        .push(square(-16.0, 0.0, 32.0, 64.0, [1.0; 4], 0));
    frame
        .sprites
        .push(square(0.0, 16.0, 64.0, 32.0, [0.0, 1.0, 0.0, 1.0], 1));
    frame
        .sprites
        .push(square(0.0, -16.0, 64.0, 32.0, [0.0, 0.0, 1.0, 1.0], 2));
    let shot = pixels(&mut renderer, &frame, "mask");
    assert_eq!(at(&shot, 16, 16), [0, 255, 0], "마스크 안: 안쪽 스프라이트");
    assert_eq!(
        at(&shot, 48, 16),
        [0, 0, 0],
        "마스크 밖: 안쪽 스프라이트 안 보임"
    );
    assert_eq!(
        at(&shot, 16, 48),
        [0, 0, 0],
        "마스크 안: 바깥쪽 스프라이트 안 보임"
    );
    assert_eq!(
        at(&shot, 48, 48),
        [0, 0, 255],
        "마스크 밖: 바깥쪽 스프라이트"
    );
    let names: Vec<&str> = renderer
        .report
        .passes
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(names, ["mask2d", "main2d", "screenshot"]);
}

#[test]
fn user_shader_draws_and_broken_shader_falls_back_with_error() {
    let Some(mut renderer) = renderer() else {
        return;
    };
    let mut frame = flat();
    frame.shaders.push(ShaderData {
        id: 7,
        revision: 1,
        path: "shaders/green.wgsl".into(),
        source: Ok("fn material(m: MaterialInput) -> vec4<f32> { return vec4(0.0, m.params0.x, 0.0, 1.0); }".into()),
    });
    frame.shaders.push(ShaderData {
        id: 8,
        revision: 1,
        path: "shaders/broken.wgsl".into(),
        source: Ok("fn material(m: MaterialInput) -> vec4<f32> { return nope; }".into()),
    });
    frame.fx.push(FxData {
        shader: 7,
        params: [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        ..FxData::default()
    });
    frame.fx.push(FxData {
        shader: 8,
        ..FxData::default()
    });
    frame
        .sprites
        .push(square(-16.0, 0.0, 20.0, 20.0, [1.0; 4], 0));
    frame
        .sprites
        .push(square(16.0, 0.0, 20.0, 20.0, [1.0; 4], 1));
    frame
        .sprites
        .push(square(0.0, 24.0, 8.0, 8.0, [1.0; 4], NO_FX));
    let shot = pixels(&mut renderer, &frame, "material");
    assert_eq!(
        at(&shot, 16, 32),
        [0, 255, 0],
        "사용자 셰이더 (params0.x = 초록)"
    );
    assert_eq!(
        at(&shot, 48, 32),
        [255, 255, 255],
        "깨진 셰이더 = 내장 머티리얼"
    );
    assert_eq!(
        at(&shot, 32, 8),
        [255, 255, 255],
        "효과 없는 스프라이트도 같이"
    );
    let errors: Vec<(String, bool)> = renderer
        .report
        .materials
        .iter()
        .map(|m| (m.path.clone(), m.error.is_some()))
        .collect();
    assert_eq!(
        errors,
        [
            ("shaders/broken.wgsl".to_owned(), true),
            ("shaders/green.wgsl".to_owned(), false)
        ]
    );
}
