//! 하늘: 그라디언트 또는 이미지(밉 체인)를 깊이가 빈 곳에 그린다.

use super::shaders;
use super::targets::HDR_FORMAT;
use crate::gpu::{self, DEPTH_FORMAT};

/// 하늘 이미지와 그리는 파이프라인.
pub(crate) struct Sky {
    /// (이미지 번호, 버전)
    key: (u64, u32),
    view: wgpu::TextureView,
    mips: u32,
    pipeline: wgpu::RenderPipeline,
    on: bool,
}

impl Sky {
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &wgpu::BindGroupLayout,
    ) -> Self {
        Self {
            key: (0, 0),
            view: gpu::solid_texture(device, queue, "sky none", [255; 4]),
            mips: 1,
            pipeline: sky_pipeline(device, frame, 1),
            on: false,
        }
    }

    /// MSAA 표본 수가 바뀌면 파이프라인을 다시 만든다.
    pub(crate) fn rebuild(
        &mut self,
        device: &wgpu::Device,
        frame: &wgpu::BindGroupLayout,
        samples: u32,
    ) {
        self.pipeline = sky_pipeline(device, frame, samples);
    }

    /// 하늘 이미지를 바꾼다 (밉 체인 포함, `None`이면 이미지 없음). 바뀌었으면 참.
    pub(crate) fn set_image(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        image: Option<(u64, &engine_asset::Image)>,
    ) -> bool {
        let key = image.map_or((0, 0), |(id, i)| (id, i.version));
        if key == self.key {
            return false;
        }
        (self.view, self.mips) = match image {
            Some((_, i)) => gpu::upload_mips(
                device,
                queue,
                "sky",
                (i.width, i.height),
                &i.rgba,
                i.settings.srgb,
            ),
            None => (gpu::solid_texture(device, queue, "sky none", [255; 4]), 1),
        };
        self.key = key;
        true
    }

    pub(crate) fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    /// 이미지의 밉 수.
    pub(crate) fn mips(&self) -> u32 {
        self.mips
    }

    /// 이번 프레임에 그릴지 정한다.
    pub(crate) fn set_on(&mut self, on: bool) {
        self.on = on;
    }

    pub(crate) fn on(&self) -> bool {
        self.on
    }

    /// 자원 설명 한 줄.
    pub(crate) fn describe(&self) -> String {
        if self.on {
            format!("켬 (이미지 밉 {})", self.mips)
        } else {
            "끔".to_owned()
        }
    }

    /// 깊이가 비어 있는 곳만 그린다 (불투명 뒤, 반투명 앞).
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, frame_group: &wgpu::BindGroup) {
        if !self.on {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, frame_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

pub(crate) fn sky_pipeline(
    device: &wgpu::Device,
    frame: &wgpu::BindGroupLayout,
    samples: u32,
) -> wgpu::RenderPipeline {
    let shader = gpu::shader(device, "sky", &[shaders::FRAME3D, shaders::SKY]);
    let layout = gpu::pipeline_layout(device, "sky", &[frame]);
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sky"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: samples,
            ..Default::default()
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(gpu::color_target(HDR_FORMAT, None))],
        }),
        multiview_mask: None,
        cache: None,
    })
}
