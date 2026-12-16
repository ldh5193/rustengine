//! wgpu 자원(레이아웃·버퍼·텍스처·파이프라인·패스)을 만드는 공용 도우미.

/// 3D 장면·그림자 깊이 형식.
pub(crate) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// 선형 필터로 읽는 텍스처.
pub(crate) const FILTERABLE: wgpu::TextureSampleType =
    wgpu::TextureSampleType::Float { filterable: true };
/// 픽셀 좌표로만 읽는 텍스처.
pub(crate) const UNFILTERABLE: wgpu::TextureSampleType =
    wgpu::TextureSampleType::Float { filterable: false };
/// 더하기 섞기.
pub(crate) const ADDITIVE: wgpu::BlendState = wgpu::BlendState {
    color: ADD,
    alpha: ADD,
};
const ADD: wgpu::BlendComponent = wgpu::BlendComponent {
    src_factor: wgpu::BlendFactor::One,
    dst_factor: wgpu::BlendFactor::One,
    operation: wgpu::BlendOperation::Add,
};

/// WGSL 조각을 이어 붙여 셰이더 모듈을 만든다.
pub(crate) fn shader(device: &wgpu::Device, label: &str, parts: &[&str]) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(parts.concat().into()),
    })
}

fn buffer_entry(
    binding: u32,
    stages: wgpu::ShaderStages,
    ty: wgpu::BufferBindingType,
    dynamic: bool,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: stages,
        ty: wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: dynamic,
            min_binding_size: None,
        },
        count: None,
    }
}

/// 유니폼 버퍼 바인딩.
pub(crate) fn uniform_entry(
    binding: u32,
    stages: wgpu::ShaderStages,
) -> wgpu::BindGroupLayoutEntry {
    buffer_entry(binding, stages, wgpu::BufferBindingType::Uniform, false)
}

/// 동적 오프셋으로 고르는 유니폼 버퍼 바인딩.
pub(crate) fn dynamic_uniform_entry(
    binding: u32,
    stages: wgpu::ShaderStages,
) -> wgpu::BindGroupLayoutEntry {
    buffer_entry(binding, stages, wgpu::BufferBindingType::Uniform, true)
}

/// 스토리지 버퍼 바인딩.
pub(crate) fn storage_entry(
    binding: u32,
    stages: wgpu::ShaderStages,
    read_only: bool,
) -> wgpu::BindGroupLayoutEntry {
    let ty = wgpu::BufferBindingType::Storage { read_only };
    buffer_entry(binding, stages, ty, false)
}

/// 프래그먼트 셰이더가 읽는 2D 텍스처 바인딩.
pub(crate) fn texture_entry(
    binding: u32,
    sample_type: wgpu::TextureSampleType,
) -> wgpu::BindGroupLayoutEntry {
    texture_entry_of(binding, sample_type, wgpu::TextureViewDimension::D2)
}

/// 프래그먼트 셰이더가 읽는 텍스처 바인딩 (배열·큐브).
pub(crate) fn texture_entry_of(
    binding: u32,
    sample_type: wgpu::TextureSampleType,
    view_dimension: wgpu::TextureViewDimension,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension,
            multisampled: false,
        },
        count: None,
    }
}

/// 프래그먼트 셰이더가 쓰는 샘플러 바인딩.
pub(crate) fn sampler_entry(
    binding: u32,
    kind: wgpu::SamplerBindingType,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(kind),
        count: None,
    }
}

/// 바인드 그룹 레이아웃.
pub(crate) fn layout(
    device: &wgpu::Device,
    label: &str,
    entries: &[wgpu::BindGroupLayoutEntry],
) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries,
    })
}

/// 2D 텍스처 하나와 필터 샘플러 하나를 읽는 레이아웃.
pub(crate) fn texture_layout(device: &wgpu::Device, label: &str) -> wgpu::BindGroupLayout {
    layout(
        device,
        label,
        &[
            texture_entry(0, FILTERABLE),
            sampler_entry(1, wgpu::SamplerBindingType::Filtering),
        ],
    )
}

/// 바인드 그룹 (`resources`의 순서 = 바인딩 번호).
pub(crate) fn bind_group(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::BindGroupLayout,
    resources: &[wgpu::BindingResource<'_>],
) -> wgpu::BindGroup {
    let entries: Vec<wgpu::BindGroupEntry<'_>> = (0u32..)
        .zip(resources)
        .map(|(binding, resource)| wgpu::BindGroupEntry {
            binding,
            resource: resource.clone(),
        })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &entries,
    })
}

/// 파이프라인 레이아웃 (`layouts`의 순서 = 그룹 번호).
pub(crate) fn pipeline_layout(
    device: &wgpu::Device,
    label: &str,
    layouts: &[&wgpu::BindGroupLayout],
) -> wgpu::PipelineLayout {
    let groups: Vec<Option<&wgpu::BindGroupLayout>> = layouts.iter().map(|l| Some(*l)).collect();
    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &groups,
        immediate_size: 0,
    })
}

/// 매 프레임 내용을 써 넣는 버퍼.
pub(crate) fn buffer(
    device: &wgpu::Device,
    label: &str,
    size: u64,
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// 유니폼 버퍼.
pub(crate) fn uniform_buffer(device: &wgpu::Device, label: &str, size: u64) -> wgpu::Buffer {
    buffer(device, label, size, wgpu::BufferUsages::UNIFORM)
}

/// `T` 하나를 담는 유니폼 버퍼.
pub(crate) fn uniform_for<T>(device: &wgpu::Device, label: &str) -> wgpu::Buffer {
    uniform_buffer(device, label, std::mem::size_of::<T>() as u64)
}

/// `needed`바이트가 들어가지 않으면 버퍼를 더 크게 다시 만든다.
pub(crate) fn ensure_capacity(
    device: &wgpu::Device,
    buf: &mut wgpu::Buffer,
    needed: usize,
    label: &str,
    usage: wgpu::BufferUsages,
) {
    let needed = needed as u64;
    if buf.size() >= needed {
        return;
    }
    let size = needed.next_power_of_two().max(1024);
    *buf = buffer(device, label, size, usage);
}

/// 선형 필터 샘플러 (가장자리 고정).
pub(crate) fn linear_sampler(device: &wgpu::Device, label: &str) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some(label),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    })
}

/// 밉·배열 없는 2D 텍스처.
pub(crate) fn texture(
    device: &wgpu::Device,
    label: &str,
    (width, height): (u32, u32),
    sample_count: u32,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

/// 그리고 읽는 2D 텍스처의 뷰.
pub(crate) fn target_view(
    device: &wgpu::Device,
    label: &str,
    size: (u32, u32),
    format: wgpu::TextureFormat,
) -> wgpu::TextureView {
    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
    texture(device, label, size, 1, format, usage)
        .create_view(&wgpu::TextureViewDescriptor::default())
}

/// 색 대상 하나.
pub(crate) fn color_target(
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
) -> wgpu::ColorTargetState {
    wgpu::ColorTargetState {
        format,
        blend,
        write_mask: wgpu::ColorWrites::ALL,
    }
}

/// 화면을 덮는 삼각형 하나를 그리는 파이프라인 (`vs_main` + 프래그먼트 `entry`, 정점 버퍼·깊이 없음).
pub(crate) fn fullscreen_pipeline(
    device: &wgpu::Device,
    label: &str,
    layouts: &[&wgpu::BindGroupLayout],
    module: &wgpu::ShaderModule,
    entry: &str,
    target: wgpu::ColorTargetState,
) -> wgpu::RenderPipeline {
    let layout = pipeline_layout(device, label, layouts);
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(target)],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// 저장하는 색 첨부 하나.
pub(crate) fn color_attachment(
    view: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
) -> wgpu::RenderPassColorAttachment<'_> {
    wgpu::RenderPassColorAttachment {
        view,
        depth_slice: None,
        resolve_target: None,
        ops: wgpu::Operations {
            load,
            store: wgpu::StoreOp::Store,
        },
    }
}

/// 색 대상 하나만 있는 렌더 패스를 연다.
pub(crate) fn color_pass<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    label: &str,
    target: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
) -> wgpu::RenderPass<'e> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(color_attachment(target, load))],
        timestamp_writes: None,
        ..Default::default()
    })
}

/// 화면을 덮는 삼각형 하나를 `target`에 그린다.
pub(crate) fn fullscreen_pass(
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
    target: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
    pipeline: &wgpu::RenderPipeline,
    group: &wgpu::BindGroup,
) {
    let mut pass = color_pass(encoder, label, target, load);
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, group, &[]);
    pass.draw(0..3, 0..1);
}

/// 속성이 빈틈없이 이어진 정점 버퍼 배치 (한 줄 크기 = 속성 크기의 합).
pub(crate) fn packed_vertices(
    attributes: &[wgpu::VertexAttribute],
    step_mode: wgpu::VertexStepMode,
) -> wgpu::VertexBufferLayout<'_> {
    wgpu::VertexBufferLayout {
        array_stride: attributes.iter().map(|a| a.format.size()).sum(),
        step_mode,
        attributes,
    }
}

/// RGBA8 이미지의 텍스처 형식.
pub(crate) fn rgba8(srgb: bool) -> wgpu::TextureFormat {
    if srgb {
        wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    }
}

/// RGBA8 픽셀을 텍스처의 밉 하나에 쓴다.
pub(crate) fn write_rgba8(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    mip_level: u32,
    (width, height): (u32, u32),
    rgba: &[u8],
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}

/// 1×1 텍스처 하나.
pub(crate) fn solid_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    rgba: [u8; 4],
) -> wgpu::TextureView {
    upload_mips(device, queue, label, (1, 1), &rgba, false).0
}

/// 한 단계 작은 밉 (2×2 상자 평균).
fn half_mip(level: &[u8], (w, h): (u32, u32)) -> (Vec<u8>, (u32, u32)) {
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut next = vec![0u8; (nw * nh * 4) as usize];
    for y in 0..nh {
        for x in 0..nw {
            for c in 0..4 {
                let mut sum = 0u32;
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (sx, sy) = ((x * 2 + dx).min(w - 1), (y * 2 + dy).min(h - 1));
                    sum += u32::from(level[((sy * w + sx) * 4 + c) as usize]);
                }
                next[((y * nw + x) * 4 + c) as usize] = u8::try_from(sum / 4).unwrap_or(u8::MAX);
            }
        }
    }
    (next, (nw, nh))
}

/// RGBA8 이미지를 밉 체인과 함께 올린다 (장치 한도보다 크면 절반씩 줄여서).
pub(crate) fn upload_mips(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    (width, height): (u32, u32),
    rgba: &[u8],
    srgb: bool,
) -> (wgpu::TextureView, u32) {
    let max = device.limits().max_texture_dimension_2d;
    let mut level: Vec<u8> = rgba.to_vec();
    let (mut width, mut height) = (width, height);
    while width > max || height > max {
        (level, (width, height)) = half_mip(&level, (width, height));
    }
    let mips = 32 - width.max(height).max(1).leading_zeros();
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: mips,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: rgba8(srgb),
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let mut size = (width, height);
    for mip in 0..mips {
        write_rgba8(queue, &texture, mip, size, &level);
        (level, size) = half_mip(&level, size);
    }
    (
        texture.create_view(&wgpu::TextureViewDescriptor::default()),
        mips,
    )
}
