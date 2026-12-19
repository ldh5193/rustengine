//! 2D 렌더러: 스프라이트·묶음·효과·디버그 선을 화면 색에 그리고 조명·블룸·페이드를 입힌다.
//! 패스 순서: 마스크 → 스프라이트 → 노멀 → 조명 → 조명 적용 → 발광 → 블룸 → 페이드.

use engine_asset::{AssetId, Assets, Image};

use self::batches::BatchCache;
use self::sprite::{INSTANCE_FLOATS, instance, nine_slice, sprite_pipeline, sprite_uv};
use crate::extract::ExtractedFrame;
use crate::gpu;
use crate::graph::{Pass, PassContext, Step};
use crate::output::{MAIN_FORMAT, MainTexture, line_pipeline};
use crate::textures::{GpuTexture, Textures};
use crate::two::extract::{BatchData, SpriteData};

pub(crate) mod batches;
pub(crate) mod extract;
mod fade;
mod light2d;
pub(crate) mod material2d;
mod normals2d;
mod shaders;
pub(crate) mod sprite;

/// 선 정점 하나의 f32 개수.
const LINE_FLOATS: usize = 6;
/// 새 인스턴스·선 버퍼의 처음 크기 (바이트).
const INITIAL_VERTEX_BYTES: u64 = 1024;

/// 2D 그리기 한 번: 낱개 스프라이트 범위 (텍스처, 시작, 끝) 또는 미리 올린 묶음 (열쇠, 텍스처).
#[derive(Debug, Clone, Copy)]
enum Draw {
    Sprites(u64, u32, u32),
    Batch(u64, u64),
    /// 효과·머티리얼 스프라이트: (파이프라인 열쇠, 텍스처, 시작, 끝)
    Fancy(crate::two::material2d::FxKey, u64, u32, u32),
}

/// 준비 단계에서 텍스처를 올리는 데 필요한 것.
pub(crate) struct Uploads<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub textures: &'a mut Textures,
    pub images: &'a Assets<Image>,
}

impl Uploads<'_> {
    /// 이미지를 (필요하면 올리고) 돌려준다.
    fn texture(&mut self, key: u64) -> Option<&GpuTexture> {
        self.textures
            .ensure(self.device, self.queue, key, self.images)
    }
}

/// 2D 그리기 자원과 이번 프레임 그리기 목록.
pub(crate) struct Renderer2d {
    camera: wgpu::Buffer,
    camera_layout: wgpu::BindGroupLayout,
    camera_group: wgpu::BindGroup,
    sprite_pipeline: wgpu::RenderPipeline,
    instances: wgpu::Buffer,
    line_pipeline: wgpu::RenderPipeline,
    lines: wgpu::Buffer,
    instance_data: Vec<f32>,
    line_data: Vec<f32>,
    draws: Vec<Draw>,
    /// 조명 뒤에 그릴 발광 스프라이트.
    emissive_draws: Vec<Draw>,
    pieces: Vec<[f32; INSTANCE_FLOATS]>,
    materials: material2d::Materials2d,
    fade: fade::Fade,
    normals: normals2d::Normals2d,
    bloom: crate::bloom::Bloom,
    batch_cache: BatchCache,
    lights: light2d::Lights2d,
}

impl Renderer2d {
    pub(crate) fn new(device: &wgpu::Device, textures: &Textures) -> Self {
        let (camera, camera_layout, camera_group) = camera_resources(device);
        let texture_layout = textures.layout();
        let vertices = |label| {
            gpu::buffer(
                device,
                label,
                INITIAL_VERTEX_BYTES,
                wgpu::BufferUsages::VERTEX,
            )
        };
        Self {
            instances: vertices("sprite instances"),
            lines: vertices("debug lines"),
            sprite_pipeline: sprite_pipeline(device, &camera_layout, texture_layout),
            line_pipeline: line_pipeline(
                device,
                "lines",
                shaders::LINES,
                &camera_layout,
                &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x4],
                Some(material2d::stencil_state(0, false)),
            ),
            lights: light2d::Lights2d::new(device, &camera_layout, texture_layout),
            materials: material2d::Materials2d::new(device, &camera_layout, texture_layout),
            fade: fade::Fade::new(device),
            normals: normals2d::Normals2d::new(device, &camera_layout, texture_layout),
            bloom: crate::bloom::Bloom::new(device, MAIN_FORMAT),
            camera,
            camera_layout,
            camera_group,
            instance_data: Vec::new(),
            line_data: Vec::new(),
            draws: Vec::new(),
            emissive_draws: Vec::new(),
            pieces: Vec::new(),
            batch_cache: BatchCache::default(),
        }
    }

    /// 사용자 2D 셰이더의 컴파일 결과.
    pub(crate) fn material_reports(&self) -> Vec<engine_graphics::MaterialReport> {
        self.materials.reports()
    }

    /// 한 프레임을 준비한다: 카메라, 효과 셰이더, 인스턴스·선 버퍼, 조명.
    pub(crate) fn prepare(
        &mut self,
        up: &mut Uploads<'_>,
        frame: &ExtractedFrame,
        main: &MainTexture,
    ) {
        let (device, queue) = (up.device, up.queue);
        let (width, height) = (main.width, main.height);
        let zoom = frame.zoom;
        #[expect(clippy::cast_precision_loss, reason = "화면 크기(픽셀)는 f32로 정확")]
        let scale = [
            2.0 * zoom / width as f32,
            2.0 * zoom / height as f32,
            0.0,
            0.0,
        ];
        queue.write_buffer(&self.camera, 0, bytemuck::cast_slice(&scale));

        self.materials.prepare_shaders(device, frame);
        self.fade.prepare(queue, frame.fade);
        self.bloom
            .prepare(device, queue, &main.view, (width, height), frame.bloom);
        self.materials.ensure_stencil(device, (width, height));
        self.build_instances(frame, up, [scale[0], scale[1]]);
        self.build_lines(device, queue, frame);
        self.lights.prepare(
            device,
            queue,
            frame,
            (width, height),
            (up.textures.layout(), up.textures.linear_sampler()),
        );
        self.normals
            .prepare(device, queue, (width, height), &self.lights);
    }

    /// 스프라이트 하나를 인스턴스 조각(9-슬라이스면 여러 개)으로 `self.pieces`에 펼치고 텍스처 열쇠를 돌려준다.
    fn sprite_pieces(&mut self, sprite: &SpriteData, up: &mut Uploads<'_>) -> u64 {
        let mut pieces = std::mem::take(&mut self.pieces);
        pieces.clear();
        let found = if sprite.missing {
            None
        } else {
            up.texture(sprite.image)
        };
        let mut sliced = None;
        let (texture_key, size, color, uv) = match found {
            Some(texture) => {
                #[expect(clippy::cast_precision_loss, reason = "이미지 크기는 f32로 정확")]
                let image_size = [texture.width as f32, texture.height as f32];
                let linear = texture.linear;
                let (region, uv) = sprite_uv(sprite.rect, image_size, linear);
                let size = if sprite.size == [0.0, 0.0] {
                    region
                } else {
                    sprite.size
                };
                if sprite.slice.iter().any(|b| *b > 0.0) {
                    let rect = if sprite.rect[2] > 0.0 && sprite.rect[3] > 0.0 {
                        sprite.rect
                    } else {
                        [0.0, 0.0, image_size[0], image_size[1]]
                    };
                    sliced = Some((rect, image_size, linear));
                }
                (sprite.image, size, sprite.color, uv)
            }
            None => (
                0,
                if sprite.size == [0.0, 0.0] {
                    [32.0, 32.0]
                } else {
                    sprite.size
                },
                [1.0, 0.0, 1.0, 1.0],
                [0.0, 0.0, 1.0, 1.0],
            ),
        };
        let size = [size[0] * sprite.scale[0], size[1] * sprite.scale[1]];
        match sliced {
            Some((rect, image, linear)) => {
                pieces.extend(nine_slice(sprite, size, rect, image, linear));
            }
            None => pieces.push(instance(sprite, size, color, uv, sprite.anchor)),
        }
        self.pieces = pieces;
        texture_key
    }

    fn build_instances(&mut self, frame: &ExtractedFrame, up: &mut Uploads<'_>, scale: [f32; 2]) {
        self.instance_data.clear();
        self.draws.clear();
        self.emissive_draws.clear();
        self.materials.clear();
        self.normals.data.clear();
        self.normals.draws.clear();
        let mut normal_maps = frame.normal_sprites.iter().peekable();
        let lighting_on = frame.ambient2d.is_some();
        let half = [1.0 / scale[0], 1.0 / scale[1]];
        let mut pending = frame
            .batches
            .iter()
            .filter(|b| batches::visible(b, half))
            .peekable();
        let count = |len: usize, floats: usize| u32::try_from(len / floats).unwrap_or(u32::MAX);
        for (index, sprite) in frame.sprites.iter().enumerate() {
            while let Some(batch) = pending.next_if(|b| b.sort.draw_cmp(&sprite.sort).is_le()) {
                self.prepare_batch(batch, up, scale);
            }
            let texture_key = self.sprite_pieces(sprite, up);
            if let Some(&(_, normal)) = normal_maps.next_if(|(i, _)| *i == index)
                && up.texture(normal).is_some()
            {
                let data = &mut self.normals.data;
                let start = count(data.len(), INSTANCE_FLOATS);
                for piece in &self.pieces {
                    data.extend_from_slice(piece);
                }
                let end = count(data.len(), INSTANCE_FLOATS);
                self.normals.draws.push((normal, start, end));
            }
            let fx = usize::try_from(sprite.fx)
                .ok()
                .and_then(|i| frame.fx.get(i));
            match fx {
                Some(fx) if fx.is_mask => {
                    let data = &mut self.materials.mask_data;
                    let start = count(data.len(), INSTANCE_FLOATS);
                    for piece in &self.pieces {
                        data.extend_from_slice(piece);
                    }
                    let end = count(data.len(), INSTANCE_FLOATS);
                    match self.materials.mask_draws.last_mut() {
                        Some((key, _, last)) if *key == texture_key && *last == start => {
                            *last = end;
                        }
                        _ => self.materials.mask_draws.push((texture_key, start, end)),
                    }
                }
                Some(fx) => {
                    let tail = crate::two::material2d::fx_tail(fx);
                    let data = &mut self.materials.data;
                    let start = count(data.len(), crate::two::material2d::FX_FLOATS);
                    for piece in &self.pieces {
                        data.extend_from_slice(piece);
                        data.extend_from_slice(&tail);
                    }
                    let end = count(data.len(), crate::two::material2d::FX_FLOATS);
                    let key = (fx.shader, fx.mask);
                    let target = if fx.emissive && lighting_on {
                        &mut self.emissive_draws
                    } else {
                        &mut self.draws
                    };
                    match target.last_mut() {
                        Some(Draw::Fancy(k, t, _, last))
                            if *k == key && *t == texture_key && *last == start =>
                        {
                            *last = end;
                        }
                        _ => target.push(Draw::Fancy(key, texture_key, start, end)),
                    }
                }
                None => {
                    let start = count(self.instance_data.len(), INSTANCE_FLOATS);
                    for piece in &self.pieces {
                        self.instance_data.extend_from_slice(piece);
                    }
                    let end = count(self.instance_data.len(), INSTANCE_FLOATS);
                    match self.draws.last_mut() {
                        Some(Draw::Sprites(key, _, last))
                            if *key == texture_key && *last == start =>
                        {
                            *last = end;
                        }
                        _ => self.draws.push(Draw::Sprites(texture_key, start, end)),
                    }
                }
            }
        }
        for batch in pending {
            self.prepare_batch(batch, up, scale);
        }
        self.batch_cache.retain(&frame.batches);
        self.upload_instances(up.device, up.queue);
    }

    /// 스프라이트·효과 인스턴스를 GPU 버퍼에 올린다.
    fn upload_instances(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let bytes: &[u8] = bytemuck::cast_slice(&self.instance_data);
        gpu::ensure_capacity(
            device,
            &mut self.instances,
            bytes.len(),
            "sprite instances",
            wgpu::BufferUsages::VERTEX,
        );
        queue.write_buffer(&self.instances, 0, bytes);
        self.materials.upload(device, queue);
    }

    fn prepare_batch(&mut self, batch: &BatchData, up: &mut Uploads<'_>, scale: [f32; 2]) {
        let version = up.images.get(AssetId(batch.image)).map_or(0, |i| i.version);
        let Some(texture) = up.texture(batch.image) else {
            return;
        };
        #[expect(clippy::cast_precision_loss, reason = "이미지 크기는 f32로 정확")]
        let info = (
            [texture.width as f32, texture.height as f32],
            texture.linear,
            version,
        );
        self.batch_cache
            .prepare(up.device, up.queue, &self.camera_layout, scale, batch, info);
        self.draws.push(Draw::Batch(batch.key, batch.image));
    }

    fn build_lines(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, frame: &ExtractedFrame) {
        self.line_data.clear();
        for (from, to, color) in &frame.lines {
            for point in [from, to] {
                self.line_data.extend_from_slice(&[
                    point[0], point[1], color[0], color[1], color[2], color[3],
                ]);
            }
        }
        let bytes: &[u8] = bytemuck::cast_slice(&self.line_data);
        gpu::ensure_capacity(
            device,
            &mut self.lines,
            bytes.len(),
            "debug lines",
            wgpu::BufferUsages::VERTEX,
        );
        queue.write_buffer(&self.lines, 0, bytes);
    }

    /// 이번 프레임의 2D 패스 (그리는 순서대로).
    pub(crate) fn passes(&self) -> Vec<Step<Self>> {
        let draws_2d = u32::try_from(self.draws.len()).unwrap_or(u32::MAX)
            + u32::from(!self.line_data.is_empty());
        let masks = u32::try_from(self.materials.mask_draws.len()).unwrap_or(u32::MAX);
        let mut lights = Pass::new("lights2d")
            .writes(&["light2d"])
            .draws(self.lights.draws())
            .optional();
        if self.normals.draws() > 0 {
            lights = lights.reads(&["normals"]);
        }
        let mut main2d = Pass::new("main2d")
            .writes(&["main", "stencil"])
            .draws(draws_2d);
        if masks > 0 {
            main2d = main2d.reads(&["stencil"]);
        }
        vec![
            Step::new(
                Pass::new("mask2d")
                    .writes(&["stencil"])
                    .draws(masks)
                    .optional(),
                Self::draw_masks,
            ),
            Step::new(main2d, Self::draw_main),
            Step::new(
                Pass::new("normals2d")
                    .writes(&["normals"])
                    .draws(self.normals.draws())
                    .optional(),
                |r, cx| {
                    r.normals.draw(cx.encoder, &r.camera_group, |key| {
                        &cx.textures.get(key).bind_group
                    });
                },
            ),
            Step::new(lights, |r, cx| {
                r.lights
                    .draw_lights(cx.encoder, &r.camera_group, r.normals.group());
            }),
            Step::new(
                Pass::new("light2d_apply")
                    .reads(&["main", "light2d"])
                    .writes(&["main"])
                    .draws(u32::from(self.lights.draws() > 0))
                    .optional(),
                |r, cx| r.lights.draw_apply(cx.encoder, cx.main),
            ),
            Step::new(
                Pass::new("emissive2d")
                    .reads(&["main"])
                    .writes(&["main"])
                    .draws(u32::try_from(self.emissive_draws.len()).unwrap_or(u32::MAX))
                    .optional(),
                Self::draw_emissive,
            ),
            Step::new(
                Pass::new("bloom")
                    .reads(&["main"])
                    .writes(&["main"])
                    .draws(self.bloom.draws())
                    .optional(),
                |r, cx| r.bloom.draw(cx.encoder, cx.main),
            ),
            Step::new(
                Pass::new("fade")
                    .reads(&["main"])
                    .writes(&["main"])
                    .draws(self.fade.draws())
                    .optional(),
                |r, cx| r.fade.draw(cx.encoder, cx.main),
            ),
        ]
    }

    fn stencil_attachment(
        &self,
        clear: bool,
    ) -> Option<wgpu::RenderPassDepthStencilAttachment<'_>> {
        self.materials
            .stencil_view()
            .map(|view| wgpu::RenderPassDepthStencilAttachment {
                view,
                depth_ops: None,
                stencil_ops: Some(wgpu::Operations {
                    load: if clear {
                        wgpu::LoadOp::Clear(0)
                    } else {
                        wgpu::LoadOp::Load
                    },
                    store: wgpu::StoreOp::Store,
                }),
            })
    }

    /// 스프라이트·묶음·효과 그리기 목록을 그린다.
    fn draw_list(&self, pass: &mut wgpu::RenderPass<'_>, draws: &[Draw], textures: &Textures) {
        #[derive(PartialEq)]
        enum Bound {
            None,
            Sprites,
            Batch,
            Fancy(crate::two::material2d::FxKey),
        }
        let mut bound = Bound::None;
        for draw in draws {
            match *draw {
                Draw::Sprites(key, start, end) => {
                    if bound != Bound::Sprites {
                        pass.set_pipeline(&self.sprite_pipeline);
                        pass.set_bind_group(0, &self.camera_group, &[]);
                        pass.set_vertex_buffer(0, self.instances.slice(..));
                        bound = Bound::Sprites;
                    }
                    pass.set_bind_group(1, &textures.get(key).bind_group, &[]);
                    pass.draw(0..6, start..end);
                }
                Draw::Batch(key, image) => {
                    let Some(batch) = self.batch_cache.gpu.get(&key) else {
                        continue;
                    };
                    if !matches!(bound, Bound::Sprites | Bound::Batch) {
                        pass.set_pipeline(&self.sprite_pipeline);
                    }
                    pass.set_bind_group(0, &batch.group, &[]);
                    pass.set_vertex_buffer(0, batch.buffer.slice(..));
                    pass.set_bind_group(1, &textures.get(image).bind_group, &[]);
                    pass.draw(0..6, 0..batch.count);
                    bound = Bound::Batch;
                }
                Draw::Fancy(fx, key, start, end) => {
                    if bound != Bound::Fancy(fx) {
                        let Some(pipeline) = self.materials.pipeline(fx) else {
                            continue;
                        };
                        pass.set_pipeline(pipeline);
                        pass.set_bind_group(0, &self.camera_group, &[]);
                        pass.set_vertex_buffer(0, self.materials.instances.slice(..));
                        bound = Bound::Fancy(fx);
                    }
                    pass.set_bind_group(1, &textures.get(key).bind_group, &[]);
                    pass.draw(0..6, start..end);
                }
            }
        }
    }

    /// 스프라이트·묶음·효과와 디버그 선을 화면 색에 그린다.
    fn draw_main(&self, cx: &mut PassContext<'_>) {
        let mut pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("main2d pass"),
            color_attachments: &[Some(gpu::color_attachment(
                cx.main,
                cx.clear.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
            ))],
            depth_stencil_attachment: self.stencil_attachment(cx.clear_stencil),
            timestamp_writes: None,
            ..Default::default()
        });
        pass.set_stencil_reference(1);
        self.draw_list(&mut pass, &self.draws, cx.textures);
        if !self.line_data.is_empty() {
            let vertices = u32::try_from(self.line_data.len() / LINE_FLOATS).unwrap_or(0);
            pass.set_pipeline(&self.line_pipeline);
            pass.set_bind_group(0, &self.camera_group, &[]);
            pass.set_vertex_buffer(0, self.lines.slice(..));
            pass.draw(0..vertices, 0..1);
        }
    }

    /// 마스크 스프라이트 모양을 스텐실에 쓴다.
    fn draw_masks(&self, cx: &mut PassContext<'_>) {
        let mut pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("mask2d pass"),
            color_attachments: &[],
            depth_stencil_attachment: self.stencil_attachment(cx.clear_stencil),
            timestamp_writes: None,
            ..Default::default()
        });
        pass.set_stencil_reference(1);
        pass.set_pipeline(self.materials.mask_pipeline());
        pass.set_bind_group(0, &self.camera_group, &[]);
        pass.set_vertex_buffer(0, self.materials.masks.slice(..));
        for &(key, start, end) in &self.materials.mask_draws {
            pass.set_bind_group(1, &cx.textures.get(key).bind_group, &[]);
            pass.draw(0..6, start..end);
        }
    }

    /// 조명을 받지 않는 발광 스프라이트를 조명 뒤에 그린다.
    fn draw_emissive(&self, cx: &mut PassContext<'_>) {
        let mut pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("emissive2d pass"),
            color_attachments: &[Some(gpu::color_attachment(cx.main, wgpu::LoadOp::Load))],
            depth_stencil_attachment: self.stencil_attachment(false),
            timestamp_writes: None,
            ..Default::default()
        });
        pass.set_stencil_reference(1);
        self.draw_list(&mut pass, &self.emissive_draws, cx.textures);
    }
}

fn camera_resources(
    device: &wgpu::Device,
) -> (wgpu::Buffer, wgpu::BindGroupLayout, wgpu::BindGroup) {
    let camera = gpu::uniform_for::<[f32; 4]>(device, "camera");
    let camera_layout = gpu::layout(
        device,
        "camera layout",
        &[gpu::uniform_entry(0, wgpu::ShaderStages::VERTEX)],
    );
    let camera_group = gpu::bind_group(
        device,
        "camera",
        &camera_layout,
        &[camera.as_entire_binding()],
    );
    (camera, camera_layout, camera_group)
}
