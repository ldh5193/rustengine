//! 블룸: 밝은 부분을 흐리게 번지게 해 대상 텍스처에 더한다.

use crate::gpu;
use crate::shaders;

const BLOOM_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// 줄이는 단계 수 (1/2 ~ 1/32).
const LEVELS: usize = 5;

struct Level {
    view: wgpu::TextureView,
    /// 이 단계를 읽는 바인딩 (다음 단계로 줄이거나 위 단계로 키울 때)
    read: wgpu::BindGroup,
}

pub(crate) struct Bloom {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    prefilter: wgpu::RenderPipeline,
    down: wgpu::RenderPipeline,
    up: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    levels: Vec<Level>,
    main_read: Option<(wgpu::BindGroup, (u32, u32))>,
    /// (세기, 문턱)
    settings: Option<(f32, f32)>,
    /// 대상이 HDR이라 아주 밝은 점을 눌러 뽑는다
    calm: bool,
}

impl Bloom {
    pub(crate) fn new(device: &wgpu::Device, target: wgpu::TextureFormat) -> Self {
        let layout = gpu::layout(
            device,
            "bloom",
            &[
                gpu::texture_entry(0, gpu::FILTERABLE),
                gpu::sampler_entry(1, wgpu::SamplerBindingType::Filtering),
                gpu::uniform_entry(2, wgpu::ShaderStages::FRAGMENT),
            ],
        );
        let module = gpu::shader(device, "bloom", &[shaders::BLOOM]);
        let pipeline = |entry: &str, format, additive: bool| {
            let target = gpu::color_target(format, additive.then_some(gpu::ADDITIVE));
            gpu::fullscreen_pipeline(device, entry, &[&layout], &module, entry, target)
        };
        Self {
            prefilter: pipeline("fs_prefilter", BLOOM_FORMAT, false),
            down: pipeline("fs_down", BLOOM_FORMAT, false),
            up: pipeline("fs_up", BLOOM_FORMAT, true),
            composite: pipeline("fs_composite", target, true),
            sampler: gpu::linear_sampler(device, "bloom"),
            uniform: gpu::uniform_for::<[f32; 4]>(device, "bloom settings"),
            layout,
            levels: Vec::new(),
            main_read: None,
            settings: None,
            calm: target == BLOOM_FORMAT,
        }
    }

    fn group(&self, device: &wgpu::Device, view: &wgpu::TextureView) -> wgpu::BindGroup {
        gpu::bind_group(
            device,
            "bloom read",
            &self.layout,
            &[
                wgpu::BindingResource::TextureView(view),
                wgpu::BindingResource::Sampler(&self.sampler),
                self.uniform.as_entire_binding(),
            ],
        )
    }

    /// 대상 텍스처가 새로 만들어졌으면 부른다 (다음 `prepare`가 다시 묶는다).
    pub(crate) fn reset(&mut self) {
        self.main_read = None;
    }

    /// 이번 프레임 설정 (없으면 끔). 크기가 바뀌면 단계 텍스처를 다시 만든다.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        main: &wgpu::TextureView,
        size: (u32, u32),
        settings: Option<(f32, f32)>,
    ) {
        self.settings = settings;
        let Some((intensity, threshold)) = settings else {
            return;
        };
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::cast_slice(&[intensity, threshold, f32::from(u8::from(self.calm)), 0.0]),
        );
        if self.main_read.as_ref().is_some_and(|(_, s)| *s == size) {
            return;
        }
        self.levels.clear();
        let (mut w, mut h) = size;
        for _ in 0..LEVELS {
            w = (w / 2).max(1);
            h = (h / 2).max(1);
            let view = gpu::target_view(device, "bloom level", (w, h), BLOOM_FORMAT);
            let read = self.group(device, &view);
            self.levels.push(Level { view, read });
        }
        self.main_read = Some((self.group(device, main), size));
    }

    /// 켜져 있으면 그리기 수 (뽑기 + 줄이기 + 키우기 + 합치기).
    pub(crate) fn draws(&self) -> u32 {
        if self.settings.is_some() && !self.levels.is_empty() {
            u32::try_from(self.levels.len() * 2 + 1).unwrap_or(u32::MAX)
        } else {
            0
        }
    }

    fn run(
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        clear: bool,
        pipeline: &wgpu::RenderPipeline,
        source: &wgpu::BindGroup,
    ) {
        let load = if clear {
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
        } else {
            wgpu::LoadOp::Load
        };
        gpu::fullscreen_pass(encoder, "bloom pass", target, load, pipeline, source);
    }

    pub(crate) fn draw(&self, encoder: &mut wgpu::CommandEncoder, main: &wgpu::TextureView) {
        let (Some(_), Some((main_read, _))) = (self.settings, &self.main_read) else {
            return;
        };
        let Some(first) = self.levels.first() else {
            return;
        };
        Self::run(encoder, &first.view, true, &self.prefilter, main_read);
        for pair in self.levels.windows(2) {
            Self::run(encoder, &pair[1].view, true, &self.down, &pair[0].read);
        }
        for pair in self.levels.windows(2).rev() {
            Self::run(encoder, &pair[0].view, false, &self.up, &pair[1].read);
        }
        Self::run(encoder, main, false, &self.composite, &first.read);
    }
}
