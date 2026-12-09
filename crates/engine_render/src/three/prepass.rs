//! 깊이 프리패스: 불투명 물체의 카메라 깊이를 따로 그려 SSAO·TAA·데칼·물·가림 컬링이 읽게 한다.

use super::geometry::{Geometry, PbrKind};
use super::shadow::{Shadows, depth_pipeline};

/// 프리패스 파이프라인과 이번 프레임에 그리는지.
pub(crate) struct Prepass {
    pipeline: wgpu::RenderPipeline,
    on: bool,
}

impl Prepass {
    pub(crate) fn new(device: &wgpu::Device, shadows: &Shadows, geometry: &Geometry) -> Self {
        Self {
            pipeline: depth_pipeline(device, &[shadows.layout(), geometry.layout()], true),
            on: false,
        }
    }

    /// 이번 프레임에 그릴지 정한다.
    pub(crate) fn set(&mut self, on: bool) {
        self.on = on;
    }

    /// 이번 프레임에 그리는지.
    pub(crate) fn on(&self) -> bool {
        self.on
    }

    /// 그리기 수 (안 그리면 0).
    pub(crate) fn draws(&self, geometry: &Geometry) -> u32 {
        if self.on {
            u32::try_from(
                geometry
                    .batches
                    .iter()
                    .filter(|b| b.kind == PbrKind::Opaque)
                    .count(),
            )
            .unwrap_or(u32::MAX)
            .max(1)
        } else {
            0
        }
    }

    /// 불투명 물체 깊이만 `depth`에 그린다.
    pub(crate) fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        depth: &wgpu::TextureView,
        shadows: &Shadows,
        geometry: &Geometry,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("depth3d pass"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        shadows.bind_camera(&mut pass);
        pass.set_bind_group(1, geometry.group(), &[]);
        for batch in geometry
            .batches
            .iter()
            .filter(|b| b.kind == PbrKind::Opaque)
        {
            geometry.draw(&mut pass, batch);
        }
    }
}
