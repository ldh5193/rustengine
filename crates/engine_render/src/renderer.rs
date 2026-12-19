//! GPU 렌더러: 렌더 그래프 순서로 3D와 2D를 메인 텍스처에 그리고 창 서피스로 복사한다.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use engine_asset::{AssetId, Assets, Image};
use engine_graphics::{PassReport, RenderGraphReport};

use crate::extract::ExtractedFrame;
use crate::graph::{Pass, PassContext, Schedule, Step, schedule};
use crate::output::{MAIN_FORMAT, Opened, Output, RenderError, Selection, TargetKind, open_device};
use crate::textures::Textures;
use crate::three::{Renderer3d, frame_uniform};
use crate::timer::GpuTimer;
use crate::two::{Renderer2d, Uploads};
use crate::ui::{UiFrames, UiInput, UiPainter, UiTarget};

/// 패스를 그리는 쪽.
#[derive(Clone, Copy)]
enum Run {
    /// 3D 렌더러
    Scene(fn(&Renderer3d, &mut PassContext<'_>)),
    /// 2D 렌더러
    Sprites(fn(&Renderer2d, &mut PassContext<'_>)),
    /// 프레임 마무리 (게임 UI·스크린숏·표시)
    Frame(fn(&Renderer, &mut PassContext<'_>)),
}

/// 장치와 2D·3D 렌더러를 묶어 한 프레임을 그린다.
pub(crate) struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    output: Output,
    textures: Textures,
    /// 이번 프레임 3D가 쓰는 이미지 번호 (프레임마다 다시 채움)
    texture_keys: Vec<u64>,
    timer: Option<GpuTimer>,
    ui: UiPainter,
    two: Renderer2d,
    three: Renderer3d,
    /// 이번 프레임에 화면 표시를 기다린 시간 (ns).
    present_wait_ns: u64,
    /// 마지막 프레임의 렌더 그래프.
    pub report: RenderGraphReport,
    /// 고른 어댑터와 고를 수 있던 어댑터들.
    pub gpu: engine_graphics::GpuInfo,
    /// 장치를 잃었는지 (드라이버 재시작·제거).
    pub lost: Arc<AtomicBool>,
}

/// 검증 오류를 로그로 남기는 최대 횟수 (매 프레임 반복되는 오류가 로그를 채우지 않게).
const MAX_GPU_ERRORS: u32 = 16;

impl Renderer {
    pub(crate) async fn new(kind: TargetKind, selection: Selection) -> Result<Self, RenderError> {
        let Opened {
            surface,
            adapter,
            device,
            queue,
            report,
            available,
            timestamps,
        } = open_device(&kind, &selection).await?;
        let lost = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&lost);
        device.set_device_lost_callback(move |reason, message| {
            // 정상 종료로 장치를 닫을 때도 불리므로 오류는 깃발을 읽는 쪽이 남긴다.
            tracing::debug!(?reason, message, "GPU 장치 닫힘");
            flag.store(true, Ordering::Relaxed);
        });
        let errors = AtomicU32::new(0);
        device.on_uncaptured_error(Arc::new(move |error| {
            if errors.fetch_add(1, Ordering::Relaxed) < MAX_GPU_ERRORS {
                tracing::error!(%error, "GPU 오류");
            }
        }));
        let mut output = Output::new(kind, surface, &adapter, &device)?;
        let textures = Textures::new(&device, &queue);
        output.rebind(&device, textures.sampler());
        Ok(Self {
            timer: timestamps.then(|| GpuTimer::new(&device, &queue)),
            two: Renderer2d::new(&device, &textures),
            three: Renderer3d::new(&device, &queue),
            device,
            queue,
            output,
            textures,
            texture_keys: Vec::new(),
            ui: UiPainter::default(),
            present_wait_ns: 0,
            report: RenderGraphReport::default(),
            gpu: engine_graphics::GpuInfo {
                adapter: report,
                available,
            },
            lost,
        })
    }

    /// 장치 손실을 흉내 낸다 (장치를 없앤다).
    pub(crate) fn lose_device(&self) {
        self.device.destroy();
    }

    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        if self.output.resize(&self.device, width, height) {
            self.output.rebind(&self.device, self.textures.sampler());
        }
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        self.output.size()
    }

    pub(crate) fn present_wait_ns(&self) -> u64 {
        self.present_wait_ns
    }

    pub(crate) fn gpu_ns(&self) -> Option<u64> {
        self.timer.as_ref().and_then(GpuTimer::latest_ns)
    }

    /// 2D와 3D를 준비한다. 반환: 3D 물체 수.
    fn prepare_scene(
        &mut self,
        frame: &ExtractedFrame,
        images: &Assets<Image>,
        models: &Assets<engine_graphics::GltfModel>,
    ) -> u32 {
        let (width, height) = self.size();
        self.two.prepare(
            &mut Uploads {
                device: &self.device,
                queue: &self.queue,
                textures: &mut self.textures,
                images,
            },
            frame,
            &self.output.main,
        );
        #[expect(clippy::cast_precision_loss, reason = "화면 크기(픽셀)는 f32로 정확")]
        let aspect = width as f32 / height.max(1) as f32;
        let mut uniform = frame_uniform(&frame.three, aspect);
        let scaled = frame.three.options.render_size((width, height));
        self.three
            .jitter(&frame.three, &mut uniform, (scaled, (width, height)));
        let sky_image = frame
            .three
            .sky
            .as_ref()
            .filter(|s| s.image != 0)
            .and_then(|s| images.get(AssetId(s.image)).map(|i| (s.image, i)));
        let mips = self.three.prepare_sky(&self.device, &self.queue, sky_image);
        #[expect(
            clippy::cast_precision_loss,
            reason = "밉 수는 32 이하라 f32로 정확히 표현된다"
        )]
        let mips = mips as f32;
        uniform.sky_info[2] = mips;
        let objects = self.three.prepare(
            &self.device,
            &self.queue,
            &frame.three,
            models,
            &uniform,
            (scaled, (width, height)),
        );
        let mut keys = std::mem::take(&mut self.texture_keys);
        keys.clear();
        self.three.image_keys(&mut keys);
        for &key in &keys {
            // 올리기만 한다: 뷰는 아래에서 `textures`로 읽는다.
            let _ = self.textures.ensure(&self.device, &self.queue, key, images);
        }
        self.texture_keys = keys;
        let textures = &self.textures;
        self.three.prepare_images(
            &self.device,
            textures.generation(),
            |key| textures.view(key),
            &textures.white().view,
        );
        objects
    }

    /// 한 프레임을 그린다. `screenshot`이 있으면 메인 텍스처를 PNG로 저장한다.
    pub(crate) fn render(
        &mut self,
        frame: &ExtractedFrame,
        images: &Assets<Image>,
        models: &Assets<engine_graphics::GltfModel>,
        screenshot: Option<(&Path, bool)>,
        ui: &mut UiFrames,
    ) {
        let mut game = ui.game.as_mut();
        let mut ui = ui.tools.as_mut();
        let has_blit = self.output.presents();
        let ui_shot = !has_blit && screenshot.is_some_and(|(_, u)| u) && ui.is_some();
        let screenshot = screenshot.map(|(path, _)| path);
        if let Some(timer) = &mut self.timer {
            timer.poll(&self.device);
        }
        let objects = self.prepare_scene(frame, images, models);

        let game_draws = UiPainter::game_draws(game.as_deref());
        let (passes, runs) = self.declare_passes(
            objects,
            game_draws,
            screenshot.is_some() && !ui_shot,
            has_blit,
        );
        let outputs: &[&str] = if has_blit {
            &["surface", "readback", "scene_color"]
        } else {
            &["main", "readback", "scene_color"]
        };
        let plan = schedule(&passes, &[], outputs);
        let clear = wgpu::Color {
            r: f64::from(frame.clear.r),
            g: f64::from(frame.clear.g),
            b: f64::from(frame.clear.b),
            a: 1.0,
        };

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });
        let mut extra = self.ui.prepare_game(
            &self.device,
            &self.queue,
            &mut encoder,
            &self.output.main,
            game.as_deref_mut(),
        );
        let mut readback = self.run_passes(&mut encoder, &runs, &plan, clear, game.as_deref());
        if let Some(timer) = &mut self.timer {
            timer.set_frame(plan.order.iter().map(|i| passes[*i].name));
        }
        self.ui.finish_game(game);
        self.report = self.graph_report(&passes, &plan);
        self.report.materials = self.two.material_reports();
        self.report.materials.extend(self.three.material_reports());
        self.report.materials.sort_by(|a, b| a.path.cmp(&b.path));
        if ui_shot && let Some(ui) = ui.take() {
            let target = UiTarget {
                texture: &self.output.main.texture,
                format: MAIN_FORMAT,
                size: self.output.size(),
            };
            extra.extend(
                self.ui
                    .paint(&self.device, &self.queue, &mut encoder, &target, ui),
            );
            readback = Some(self.output.copy_main(&self.device, &mut encoder));
        }

        let acquire = engine_platform::time::Instant::now();
        let surface_frame = if plan.order.iter().any(|i| passes[*i].name == "present") {
            self.output.blit(&self.device, &mut encoder)
        } else {
            None
        };
        let mut waited = acquire.elapsed();
        if let (Some(surface), Some(ui), Some((format, size))) =
            (&surface_frame, ui, self.output.surface())
        {
            let target = UiTarget {
                texture: &surface.texture,
                format,
                size,
            };
            extra.extend(
                self.ui
                    .paint(&self.device, &self.queue, &mut encoder, &target, ui),
            );
        }
        if let Some(timer) = &mut self.timer {
            timer.resolve(&mut encoder);
        }
        self.queue
            .submit(extra.into_iter().chain([encoder.finish()]));
        if let Some(timer) = &self.timer {
            timer.after_submit();
        }
        self.three.after_submit();
        if let Some(frame) = surface_frame {
            let present = engine_platform::time::Instant::now();
            self.queue.present(frame);
            waited += present.elapsed();
        }
        self.present_wait_ns = u64::try_from(waited.as_nanos()).unwrap_or(u64::MAX);
        if let (Some(path), Some((buffer, padded))) = (screenshot, readback) {
            self.save_screenshot(&buffer, padded, path);
        }
    }

    /// 읽기 버퍼를 PNG로 저장하고 결과를 로그에 남긴다.
    fn save_screenshot(&self, buffer: &wgpu::Buffer, padded: u32, path: &Path) {
        match self.output.save(&self.device, buffer, padded, path) {
            Ok(()) => {
                let (width, height) = self.size();
                tracing::info!(path = %path.display(), width, height, "스크린숏 저장");
            }
            Err(error) => tracing::error!(path = %path.display(), %error, "스크린숏 저장 실패"),
        }
    }

    /// 계획한 순서대로 패스를 그리고 패스 경계마다 GPU 시각을 찍는다. 반환: 스크린숏 읽기 버퍼.
    fn run_passes(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        runs: &[Run],
        plan: &Schedule,
        clear: wgpu::Color,
        game_ui: Option<&UiInput>,
    ) -> Option<(wgpu::Buffer, u32)> {
        let stamp = |encoder: &mut wgpu::CommandEncoder, slot: usize| {
            if let Some(timer) = &self.timer {
                timer.stamp(encoder, slot);
            }
        };
        stamp(encoder, 0);
        let mut cx = PassContext {
            encoder,
            main: &self.output.main.view,
            textures: &self.textures,
            clear: None,
            clear_stencil: false,
            game_ui,
            readback: None,
        };
        for (done, &index) in plan.order.iter().enumerate() {
            cx.clear = plan.clears(index, "main").then_some(clear);
            cx.clear_stencil = plan.clears(index, "stencil");
            match runs[index] {
                Run::Scene(run) => run(&self.three, &mut cx),
                Run::Sprites(run) => run(&self.two, &mut cx),
                Run::Frame(run) => run(self, &mut cx),
            }
            stamp(cx.encoder, done + 1);
        }
        cx.readback
    }

    /// 이번 프레임의 패스 선언과 그리는 쪽 (3D → 2D → 프레임 마무리, 그리는 순서대로).
    fn declare_passes(
        &self,
        objects: u32,
        game_ui: u32,
        screenshot: bool,
        has_blit: bool,
    ) -> (Vec<Pass>, Vec<Run>) {
        let mut passes = Vec::new();
        let mut runs = Vec::new();
        for step in self.three.passes(objects) {
            passes.push(step.pass);
            runs.push(Run::Scene(step.run));
        }
        for step in self.two.passes() {
            passes.push(step.pass);
            runs.push(Run::Sprites(step.run));
        }
        for step in Self::frame_passes(game_ui, screenshot, has_blit) {
            passes.push(step.pass);
            runs.push(Run::Frame(step.run));
        }
        (passes, runs)
    }

    /// 프레임 마무리 패스: 게임 UI, 스크린숏 읽기, 화면 표시.
    fn frame_passes(game_ui: u32, screenshot: bool, has_blit: bool) -> Vec<Step<Self>> {
        vec![
            Step::new(
                Pass::new("ui_game")
                    .reads(&["main"])
                    .writes(&["main"])
                    .draws(game_ui)
                    .optional(),
                |r, cx| r.ui.draw_game(cx.encoder, &r.output.main, cx.game_ui),
            ),
            Step::new(
                Pass::new("screenshot")
                    .reads(&["main"])
                    .writes(&["readback"])
                    .draws(u32::from(screenshot))
                    .optional(),
                |r, cx| cx.readback = Some(r.output.copy_main(&r.device, cx.encoder)),
            ),
            // 서피스 텍스처를 얻어야 해서 패스 목록 밖(`render`)에서 그린다.
            Step::new(
                Pass::new("present")
                    .reads(&["main"])
                    .writes(&["surface"])
                    .draws(u32::from(has_blit))
                    .optional(),
                |_, _| {},
            ),
        ]
    }

    fn graph_report(&self, passes: &[Pass], plan: &Schedule) -> RenderGraphReport {
        RenderGraphReport {
            materials: Vec::new(),
            frame: 0,
            passes: plan
                .order
                .iter()
                .map(|i| PassReport {
                    name: passes[*i].name.to_owned(),
                    reads: passes[*i].reads.iter().map(|r| (*r).to_owned()).collect(),
                    writes: passes[*i].writes.iter().map(|w| (*w).to_owned()).collect(),
                    draws: passes[*i].draws,
                    gpu_ns: self.timer.as_ref().and_then(|t| t.pass_ns(passes[*i].name)),
                })
                .collect(),
            culled: plan
                .culled
                .iter()
                .map(|(i, why)| (passes[*i].name.to_owned(), why.clone()))
                .collect(),
            resources: self.describe_resources(),
        }
    }

    fn describe_resources(&self) -> Vec<(String, String)> {
        let (w, h) = self.size();
        let mut out = vec![("main".to_owned(), format!("Rgba8UnormSrgb {w}×{h}"))];
        out.extend(self.three.describe());
        out
    }
}
