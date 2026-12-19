//! 3D 후처리: HDR 블룸, 자동 노출(평균 휘도 64·16·4·1 + 적응), 톤매핑.

use super::shaders;
use super::targets::HDR_FORMAT;
use crate::gpu;
use crate::three::extract::Frame3d;

/// 톤매핑 설정 유니폼의 f32 수.
const POST_FLOATS: usize = 16;
/// 자동 노출이 평균 휘도를 줄여 가는 단계의 한 변 (텍셀).
const EXPOSURE_LEVELS: [u32; 4] = [64, 16, 4, 1];

/// 블룸, 자동 노출 단계, 톤매핑 설정.
pub(crate) struct Post {
    bloom: crate::bloom::Bloom,
    layout: wgpu::BindGroupLayout,
    first: wgpu::RenderPipeline,
    down: wgpu::RenderPipeline,
    adapt: wgpu::RenderPipeline,
    /// (뷰, 이 단계를 읽는 그룹)
    levels: Vec<(wgpu::TextureView, wgpu::BindGroup)>,
    adapted: wgpu::TextureView,
    settings: wgpu::Buffer,
    hdr_read: Option<wgpu::BindGroup>,
    auto: bool,
    blend: f64,
    size: (u32, u32),
    tonemap_layout: wgpu::BindGroupLayout,
    tonemap_pipeline: wgpu::RenderPipeline,
    tonemap_group: Option<wgpu::BindGroup>,
}

impl Post {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let tonemap_layout = gpu::layout(
            device,
            "tonemap layout",
            &[
                gpu::texture_entry(0, gpu::UNFILTERABLE),
                gpu::texture_entry(1, gpu::UNFILTERABLE),
                gpu::uniform_entry(2, wgpu::ShaderStages::FRAGMENT),
            ],
        );
        let layout = gpu::layout(
            device,
            "exposure3d",
            &[gpu::texture_entry(0, gpu::UNFILTERABLE)],
        );
        let module = gpu::shader(
            device,
            "exposure3d",
            &[crate::shaders::FULLSCREEN_VS, shaders::EXPOSURE3D],
        );
        let make = |entry: &str, blend: Option<wgpu::BlendState>| {
            let target = gpu::color_target(HDR_FORMAT, blend);
            gpu::fullscreen_pipeline(device, entry, &[&layout], &module, entry, target)
        };
        let constant = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Constant,
            dst_factor: wgpu::BlendFactor::OneMinusConstant,
            operation: wgpu::BlendOperation::Add,
        };
        let target =
            |size: u32, label: &str| gpu::target_view(device, label, (size, size), HDR_FORMAT);
        let mut out = Self {
            bloom: crate::bloom::Bloom::new(device, HDR_FORMAT),
            first: make("fs_first", None),
            down: make("fs_down", None),
            adapt: make(
                "fs_adapt",
                Some(wgpu::BlendState {
                    color: constant,
                    alpha: constant,
                }),
            ),
            levels: Vec::new(),
            adapted: target(1, "exposure adapted"),
            settings: gpu::uniform_for::<[f32; POST_FLOATS]>(device, "tonemap settings"),
            hdr_read: None,
            auto: false,
            blend: 1.0,
            size: (1, 1),
            layout,
            tonemap_pipeline: tonemap_pipeline(device, &tonemap_layout),
            tonemap_layout,
            tonemap_group: None,
        };
        for size in EXPOSURE_LEVELS {
            let view = target(size, "exposure level");
            let read = out.read_group(device, &view);
            out.levels.push((view, read));
        }
        out
    }

    fn read_group(&self, device: &wgpu::Device, view: &wgpu::TextureView) -> wgpu::BindGroup {
        let resources = [wgpu::BindingResource::TextureView(view)];
        gpu::bind_group(device, "exposure3d read", &self.layout, &resources)
    }

    /// 새로 만든 HDR 텍스처를 읽도록 묶는다.
    pub(crate) fn bind(
        &mut self,
        device: &wgpu::Device,
        hdr: &wgpu::TextureView,
        size: (u32, u32),
    ) {
        self.tonemap_group = Some(gpu::bind_group(
            device,
            "tonemap",
            &self.tonemap_layout,
            &[
                wgpu::BindingResource::TextureView(hdr),
                wgpu::BindingResource::TextureView(&self.adapted),
                self.settings.as_entire_binding(),
            ],
        ));
        self.hdr_read = Some(self.read_group(device, hdr));
        self.size = size;
        self.bloom.reset();
    }

    /// 블룸·자동 노출·톤매핑 설정을 이번 프레임 값으로 (`output` = 톤매핑이 그리는 화면 크기).
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &Frame3d,
        hdr: Option<&wgpu::TextureView>,
        output: (u32, u32),
    ) {
        let p = &frame.post;
        let ev = |e: f32| 2f32.powf(e);
        #[expect(
            clippy::cast_precision_loss,
            reason = "화면 픽셀 수는 f32로 정확히 표현된다"
        )]
        let (size, out) = (
            [self.size.0 as f32, self.size.1 as f32],
            [output.0 as f32, output.1 as f32],
        );
        let scaled = output != self.size;
        let settings: [f32; POST_FLOATS] = [
            ev(p.exposure_compensation),
            if p.auto_exposure { 1.0 } else { 0.0 },
            ev(p.auto_range[0]),
            ev(p.auto_range[1]),
            p.contrast,
            p.saturation,
            p.temperature,
            p.vignette,
            size[0],
            size[1],
            if frame.options.antialias && !frame.options.taa && !scaled {
                1.0
            } else {
                0.0
            },
            frame.options.sharpen,
            out[0],
            out[1],
            if scaled { 1.0 } else { 0.0 },
            0.0,
        ];
        queue.write_buffer(&self.settings, 0, bytemuck::cast_slice(&settings));
        self.auto = p.auto_exposure;
        self.blend = f64::from(frame.adapt.clamp(0.0, 1.0));
        let bloom = (p.bloom_intensity > 0.0).then_some((p.bloom_intensity, p.bloom_threshold));
        if let Some(hdr) = hdr {
            self.bloom.prepare(device, queue, hdr, self.size, bloom);
        }
    }

    /// 블룸 그리기 수 (꺼져 있으면 0).
    pub(crate) fn bloom_draws(&self) -> u32 {
        self.bloom.draws()
    }

    /// 자동 노출 그리기 수 (꺼져 있으면 0).
    pub(crate) fn exposure_draws(&self) -> u32 {
        if self.auto && self.hdr_read.is_some() {
            u32::try_from(self.levels.len() + 1).unwrap_or(0)
        } else {
            0
        }
    }

    pub(crate) fn draw_bloom(&self, encoder: &mut wgpu::CommandEncoder, hdr: &wgpu::TextureView) {
        self.bloom.draw(encoder, hdr);
    }

    /// 화면 평균 로그 휘도를 1×1까지 줄이고 적응 텍스처에 천천히 섞는다.
    pub(crate) fn draw_exposure(&self, encoder: &mut wgpu::CommandEncoder) {
        let Some(hdr_read) = &self.hdr_read else {
            return;
        };
        let load = wgpu::LoadOp::Load;
        let mut source = hdr_read;
        for (i, (view, read)) in self.levels.iter().enumerate() {
            let pipeline = if i == 0 { &self.first } else { &self.down };
            gpu::fullscreen_pass(encoder, "exposure3d pass", view, load, pipeline, source);
            source = read;
        }
        let b = self.blend;
        let mut pass = gpu::color_pass(encoder, "exposure3d pass", &self.adapted, load);
        pass.set_pipeline(&self.adapt);
        pass.set_blend_constant(wgpu::Color {
            r: b,
            g: b,
            b,
            a: b,
        });
        pass.set_bind_group(0, source, &[]);
        pass.draw(0..3, 0..1);
    }

    /// HDR을 화면 색으로 옮긴다 (`clear`가 있으면 먼저 지운다).
    pub(crate) fn draw_tonemap(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        main: &wgpu::TextureView,
        clear: Option<wgpu::Color>,
    ) {
        let Some(group) = &self.tonemap_group else {
            return;
        };
        gpu::fullscreen_pass(
            encoder,
            "tonemap pass",
            main,
            clear.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
            &self.tonemap_pipeline,
            group,
        );
    }
}

fn tonemap_pipeline(device: &wgpu::Device, layout: &wgpu::BindGroupLayout) -> wgpu::RenderPipeline {
    let shader = gpu::shader(
        device,
        "tonemap",
        &[crate::shaders::FULLSCREEN_VS, shaders::TONEMAP],
    );
    let target = crate::output::alpha_target();
    gpu::fullscreen_pipeline(device, "tonemap", &[layout], &shader, "fs_main", target)
}
