//! 3D 프레임 유니폼(카메라·빛·그림자 행렬·하늘·안개·프로브)과 그 바인드 그룹.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

use super::shadow::{
    CASCADE_SPLITS, SHADOW_LAYERS, SHADOW_SIZE, SUN_BIAS, cascade, local_shadow_mats,
};
use crate::gpu;
use crate::three::extract::Frame3d;

/// 로컬 빛 하나 (점·스폿).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct LocalUniform {
    pub pos_range: [f32; 4],
    pub color: [f32; 4],
    pub dir_cos: [f32; 4],
    pub extra: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct FrameUniform {
    pub view_proj: [[f32; 4]; 4],
    pub inv_view_proj: [[f32; 4]; 4],
    pub ambient: [f32; 4],
    pub params: [f32; 4],
    pub forward: [f32; 4],
    pub dir_dirs: [[f32; 4]; 4],
    pub dir_colors: [[f32; 4]; 4],
    pub locals: [LocalUniform; 16],
    pub shadow_mats: [[[f32; 4]; 4]; SHADOW_LAYERS],
    pub shadow_params: [f32; 4],
    pub cascade_splits: [f32; 4],
    pub sky_top: [f32; 4],
    pub sky_horizon: [f32; 4],
    pub sky_bottom: [f32; 4],
    pub sky_info: [f32; 4],
    pub fog: [f32; 4],
    pub fog_params: [f32; 4],
    pub ao_params: [f32; 4],
    pub probes: [[f32; 4]; 8],
    pub prev_view_proj: [[f32; 4]; 4],
    pub scene_params: [f32; 4],
    pub grid_center: [f32; 4],
    pub grid_extent: [f32; 4],
    pub grid_counts: [f32; 4],
}

/// 프로브 유니폼의 "켬" 표시 (그 위 소수 부분 = 확산 세기).
const PROBE_ON: f32 = 1.0;

/// 프레임 바인드 그룹이 읽는 텍스처·샘플러.
#[derive(Clone, Copy)]
pub(crate) struct FrameTextures<'a> {
    pub shadow: &'a wgpu::TextureView,
    pub shadow_sampler: &'a wgpu::Sampler,
    pub sky: &'a wgpu::TextureView,
    /// 하늘·프로브를 읽는 샘플러
    pub sampler: &'a wgpu::Sampler,
    pub ao: &'a wgpu::TextureView,
    pub probes: &'a wgpu::TextureView,
    /// 지난 프레임 장면 색
    pub scene: &'a wgpu::TextureView,
    /// 깊이 프리패스 (없으면 빈 깊이)
    pub depth: &'a wgpu::TextureView,
    /// 라이트 프로브 격자 (3D)
    pub grid: &'a wgpu::TextureView,
}

/// 프레임 바인드 그룹의 레이아웃.
pub(crate) fn layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let float = gpu::FILTERABLE;
    gpu::layout(
        device,
        "3d frame layout",
        &[
            gpu::uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
            gpu::texture_entry_of(
                1,
                wgpu::TextureSampleType::Depth,
                wgpu::TextureViewDimension::D2Array,
            ),
            gpu::sampler_entry(2, wgpu::SamplerBindingType::Comparison),
            gpu::texture_entry(3, float),
            gpu::sampler_entry(4, wgpu::SamplerBindingType::Filtering),
            gpu::texture_entry(5, float),
            gpu::texture_entry_of(6, float, wgpu::TextureViewDimension::CubeArray),
            gpu::texture_entry(7, float),
            gpu::texture_entry(8, wgpu::TextureSampleType::Depth),
            gpu::texture_entry_of(9, float, wgpu::TextureViewDimension::D3),
        ],
    )
}

/// 프레임 유니폼 버퍼와 바인드 그룹.
pub(crate) struct Frame {
    layout: wgpu::BindGroupLayout,
    buffer: wgpu::Buffer,
    group: wgpu::BindGroup,
}

impl Frame {
    pub(crate) fn new(
        device: &wgpu::Device,
        layout: wgpu::BindGroupLayout,
        textures: &FrameTextures<'_>,
    ) -> Self {
        let buffer = gpu::uniform_for::<FrameUniform>(device, "3d frame");
        Self {
            group: group(device, &layout, &buffer, textures),
            layout,
            buffer,
        }
    }

    pub(crate) fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    pub(crate) fn group(&self) -> &wgpu::BindGroup {
        &self.group
    }

    /// 이번 프레임 값을 올린다.
    pub(crate) fn write(&self, queue: &wgpu::Queue, uniform: &FrameUniform) {
        queue.write_buffer(&self.buffer, 0, bytemuck::bytes_of(uniform));
    }

    /// 텍스처가 바뀌었으면 다시 묶는다.
    pub(crate) fn rebind(&mut self, device: &wgpu::Device, textures: &FrameTextures<'_>) {
        self.group = group(device, &self.layout, &self.buffer, textures);
    }

    /// 다른 유니폼 버퍼(프로브 면)를 읽는 같은 모양의 묶음.
    pub(crate) fn group_with(
        &self,
        device: &wgpu::Device,
        buffer: &wgpu::Buffer,
        textures: &FrameTextures<'_>,
    ) -> wgpu::BindGroup {
        group(device, &self.layout, buffer, textures)
    }
}

fn group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    buffer: &wgpu::Buffer,
    t: &FrameTextures<'_>,
) -> wgpu::BindGroup {
    gpu::bind_group(
        device,
        "3d frame",
        layout,
        &[
            buffer.as_entire_binding(),
            wgpu::BindingResource::TextureView(t.shadow),
            wgpu::BindingResource::Sampler(t.shadow_sampler),
            wgpu::BindingResource::TextureView(t.sky),
            wgpu::BindingResource::Sampler(t.sampler),
            wgpu::BindingResource::TextureView(t.ao),
            wgpu::BindingResource::TextureView(t.probes),
            wgpu::BindingResource::TextureView(t.scene),
            wgpu::BindingResource::TextureView(t.depth),
            wgpu::BindingResource::TextureView(t.grid),
        ],
    )
}

/// 빛·그림자 층·하늘·안개를 프레임 유니폼에.
pub(crate) fn frame_uniform(frame: &Frame3d, aspect: f32) -> FrameUniform {
    use glam::camera::rh::proj::directx::perspective_infinite_reverse;
    let aspect = aspect.max(1e-4);
    let proj = perspective_infinite_reverse(frame.fov.max(0.01), aspect, frame.near.max(1e-4));
    let mut uniform = FrameUniform::zeroed();
    let view_proj = proj * frame.view;
    uniform.view_proj = view_proj.to_cols_array_2d();
    uniform.inv_view_proj = view_proj.inverse().to_cols_array_2d();
    uniform.ambient = frame.ambient.extend(0.0).to_array();
    uniform.forward = frame
        .view
        .inverse()
        .transform_vector3(Vec3::NEG_Z)
        .extend(0.0)
        .to_array();
    let mut layers: Vec<Mat4> = Vec::new();
    if let Some((toward, _, true)) = frame.suns.first() {
        let mut near = frame.near.max(0.05);
        for (i, far) in CASCADE_SPLITS.into_iter().enumerate() {
            layers.push(cascade(frame, aspect, *toward, (near, far)));
            uniform.cascade_splits[i] = far;
            near = far;
        }
    }
    let cascades = layers.len();
    for (i, (toward, color, _)) in frame.suns.iter().take(4).enumerate() {
        uniform.dir_dirs[i] = toward.extend(0.0).to_array();
        uniform.dir_colors[i] = color.extend(0.0).to_array();
    }
    for (i, local) in frame.locals.iter().take(16).enumerate() {
        let mut shadow_layer = -1.0;
        if local.shadows {
            let mats =
                local_shadow_mats(local.pos, local.dir, local.cone.map(|c| c.1), local.range);
            if layers.len() + mats.len() <= SHADOW_LAYERS {
                #[expect(
                    clippy::cast_precision_loss,
                    reason = "층 번호는 층 상한(12) 미만이라 f32로 정확히 표현된다"
                )]
                let first = layers.len() as f32;
                shadow_layer = first;
                layers.extend(mats);
            }
        }
        let (cos_inner, cos_outer) = local
            .cone
            .map_or((1.0, -2.0), |(inner, outer)| (inner.cos(), outer.cos()));
        uniform.locals[i] = LocalUniform {
            pos_range: local.pos.extend(local.range).to_array(),
            color: local.color.extend(0.0).to_array(),
            dir_cos: local.dir.extend(cos_outer).to_array(),
            extra: [cos_inner, shadow_layer, 0.03, 0.0],
        };
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "광원·층 수는 상한(16·12) 이하라 f32로 정확히 표현된다"
    )]
    let counts = [
        frame.suns.len().min(4) as f32,
        frame.locals.len().min(16) as f32,
        cascades as f32,
        layers.len() as f32,
    ];
    uniform.params = [frame.exposure, counts[0], counts[1], counts[2]];
    for (i, m) in layers.iter().enumerate() {
        uniform.shadow_mats[i] = m.to_cols_array_2d();
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "그림자 맵 한 변(1024)은 f32로 정확히 표현된다"
    )]
    let texel = 1.0 / SHADOW_SIZE as f32;
    uniform.shadow_params = [
        if cascades > 0 { 1.0 } else { 0.0 },
        SUN_BIAS,
        texel,
        counts[3],
    ];
    environment(frame, &mut uniform);
    uniform
}

/// 하늘·안개·차폐·반사 프로브 값을 프레임 유니폼에.
fn environment(frame: &Frame3d, uniform: &mut FrameUniform) {
    if let Some(sky) = &frame.sky {
        uniform.sky_top = sky.top.extend(1.0).to_array();
        uniform.sky_horizon = sky.horizon.extend(0.0).to_array();
        uniform.sky_bottom = sky.bottom.extend(0.0).to_array();
        uniform.sky_info = [
            if sky.image == 0 { 0.0 } else { 1.0 },
            sky.brightness,
            sky.mips,
            sky.lighting,
        ];
    }
    if let Some(fog) = &frame.fog {
        uniform.fog = fog.color.extend(fog.density).to_array();
        uniform.fog_params = [fog.falloff, fog.start, fog.camera_y, 1.0];
    }
    if frame.post.ambient_occlusion > 0.0 {
        uniform.ao_params[0] = frame.post.ao_direct.clamp(0.0, 1.0);
    }
    for (i, p) in frame
        .probes
        .iter()
        .take(crate::three::probe::PROBES)
        .enumerate()
    {
        uniform.probes[i * 2] = p.position.extend(p.intensity).to_array();
        uniform.probes[i * 2 + 1] = p.extent.extend(PROBE_ON + p.diffuse).to_array();
    }
}

#[cfg(test)]
mod tests {
    use glam::{Mat4, Vec3};

    use super::frame_uniform;
    use crate::three::extract::{Frame3d, Local3d};
    use crate::three::shadow::SHADOW_LAYERS;

    #[test]
    fn shadow_layers_go_to_sun_cascades_then_lights_until_full() {
        let local = |cone, shadows| Local3d {
            pos: Vec3::new(0.0, 3.0, 0.0),
            color: Vec3::ONE,
            range: 10.0,
            dir: Vec3::NEG_Y,
            cone,
            shadows,
        };
        let frame = Frame3d {
            active: true,
            view: Mat4::IDENTITY,
            fov: 1.0,
            near: 0.1,
            exposure: 1.0,
            suns: vec![(Vec3::Y, Vec3::ONE, true)],
            locals: vec![
                local(Some((0.2, 0.4)), true),
                local(None, true),
                local(None, true),
                local(Some((0.2, 0.4)), false),
            ],
            ..Frame3d::default()
        };
        let u = frame_uniform(&frame, 1.5);
        assert_eq!(u.params[3], 3.0, "해 캐스케이드 3");
        let layer = |i: usize| u.locals[i].extra[1];
        assert_eq!(
            (layer(0), layer(1)),
            (3.0, 4.0),
            "스폿 1층, 점광원은 다음 6층"
        );
        assert_eq!(
            layer(2),
            -1.0,
            "층이 모자라면 그림자 없음 (3 + 1 + 6 + 6 > {SHADOW_LAYERS})"
        );
        assert_eq!(layer(3), -1.0, "그림자를 끈 빛");
        assert_eq!(u.shadow_params[3], 10.0);
        assert!(
            u.locals[0].dir_cos[3] > 0.9 && u.locals[1].dir_cos[3] < -1.5,
            "스폿 cos·점광원 표시"
        );
    }
}
