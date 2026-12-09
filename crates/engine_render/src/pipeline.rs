//! 파이프라인 렌더 스레드: 게임이 N+1 프레임을 계산하는 동안 렌더 스레드가 N 프레임을 그린다 (최대 1프레임 앞섬).

use engine_platform::time::Instant;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};

use engine_app::stats::RENDER_THREAD;
use engine_app::{AppExit, FrameStats, ProfileCapture, request_exit};
use engine_asset::{AssetId, Assets, Image};
use engine_ecs::World;
use engine_graphics::{GltfModel, RenderGraphReport};
use engine_window::WindowSize;

use crate::RenderInfo;
use crate::extract::ExtractedFrame;
use crate::renderer::Renderer;
use crate::ui::{UiFrames, UiInput};

struct Job {
    frame_no: u64,
    frame: ExtractedFrame,
    size: Option<WindowSize>,
    screenshot: Option<(PathBuf, bool)>,
    ui: UiFrames,
    images: Vec<(AssetId, Image)>,
    models: Vec<(AssetId, GltfModel)>,
}

enum ToRender {
    Frame(Box<Job>),
    Stop,
}

struct Done {
    frame_no: u64,
    frame: ExtractedFrame,
    report: RenderGraphReport,
    gpu_ns: Option<u64>,
    present_wait_ns: u64,
    size: (u32, u32),
    start: Instant,
    end: Instant,
}

struct Stopped {
    renderer: Renderer,
    ui: UiFrames,
}

enum FromRender {
    Done(Box<Done>),
    Stopped(Box<Stopped>),
}

pub(crate) struct RenderThread {
    jobs: Option<Sender<ToRender>>,
    /// `Receiver`가 `Sync`가 아니라 감싼다.
    done: Mutex<Receiver<FromRender>>,
    in_flight: bool,
    spare: Option<ExtractedFrame>,
    sent_images: HashMap<AssetId, u32>,
    sent_models: HashMap<AssetId, u32>,
    frames_sent: u64,
}

impl Drop for RenderThread {
    fn drop(&mut self) {
        self.jobs = None;
        if let Ok(done) = self.done.lock() {
            while done.recv().is_ok() {}
        }
    }
}

/// 그리지 못한 UI 프레임의 텍스처 변경을 새 프레임 앞에 붙인다 (버리면 egui-wgpu가 패닉한다).
#[cfg(feature = "ui")]
fn carry_ui(carry: Option<UiInput>, next: Option<UiInput>) -> Option<UiInput> {
    match (carry, next) {
        (Some(mut old), Some(mut new)) => {
            old.textures_delta
                .append(std::mem::take(&mut new.textures_delta));
            new.textures_delta = std::mem::take(&mut old.textures_delta);
            Some(new)
        }
        (old, new) => new.or(old),
    }
}

#[cfg(not(feature = "ui"))]
fn carry_ui(carry: Option<UiInput>, next: Option<UiInput>) -> Option<UiInput> {
    next.or(carry)
}

fn carry_frames(carry: UiFrames, next: UiFrames) -> UiFrames {
    UiFrames {
        tools: carry_ui(carry.tools, next.tools),
        game: carry_ui(carry.game, next.game),
    }
}

fn render_loop(mut renderer: Renderer, jobs: &Receiver<ToRender>, done: &Sender<FromRender>) {
    let mut images = Assets::<Image>::default();
    let mut models = Assets::<GltfModel>::default();
    let mut ui_carry = UiFrames::default();
    while let Ok(message) = jobs.recv() {
        let ToRender::Frame(job) = message else {
            break;
        };
        engine_diag::profile_scope!("render_thread");
        let start = Instant::now();
        let Job {
            frame_no,
            frame,
            size,
            screenshot,
            ui,
            images: new_images,
            models: new_models,
        } = *job;
        for (id, image) in new_images {
            images.insert(id, image);
        }
        for (id, model) in new_models {
            models.insert(id, model);
        }
        if let Some(size) = size {
            renderer.resize(size.width, size.height);
        }
        let mut ui = carry_frames(std::mem::take(&mut ui_carry), ui);
        renderer.render(
            &frame,
            &images,
            &models,
            screenshot.as_ref().map(|(p, u)| (p.as_path(), *u)),
            &mut ui,
        );
        ui_carry = ui;
        let result = Done {
            frame_no,
            frame,
            report: renderer.report.clone(),
            gpu_ns: renderer.gpu_ns(),
            present_wait_ns: renderer.present_wait_ns(),
            size: renderer.size(),
            start,
            end: Instant::now(),
        };
        if done.send(FromRender::Done(Box::new(result))).is_err() {
            break;
        }
    }
    // 메인 쪽이 먼저 사라졌으면 돌려줄 곳이 없으니 버린다.
    let _ = done.send(FromRender::Stopped(Box::new(Stopped {
        renderer,
        ui: ui_carry,
    })));
}

fn start(world: &mut World) -> Option<RenderThread> {
    let renderer = world.remove_resource::<Renderer>()?;
    let (jobs_tx, jobs_rx) = channel::<ToRender>();
    let (done_tx, done_rx) = channel::<FromRender>();
    let spawned = engine_platform::thread::spawn_named("render", move || {
        render_loop(renderer, &jobs_rx, &done_tx);
    });
    if let Err(error) = spawned {
        tracing::error!(%error, "렌더 스레드를 만들지 못했습니다");
        request_exit(world, AppExit::Error(2));
        return None;
    }
    tracing::info!("렌더 스레드 켬 (게임이 한 프레임 앞서 감)");
    Some(RenderThread {
        jobs: Some(jobs_tx),
        done: Mutex::new(done_rx),
        in_flight: false,
        spare: None,
        sent_images: HashMap::new(),
        sent_models: HashMap::new(),
        frames_sent: 0,
    })
}

fn wait(world: &mut World, thread: &mut RenderThread) -> bool {
    if !thread.in_flight {
        return true;
    }
    let started = Instant::now();
    let received = thread.done.lock().ok().and_then(|rx| rx.recv().ok());
    let Some(FromRender::Done(done)) = received else {
        tracing::error!("렌더 스레드가 끝나 버렸습니다 (패닉?)");
        request_exit(world, AppExit::Error(2));
        return false;
    };
    thread.in_flight = false;
    let wait_ns = nanos(started.elapsed());
    let done = *done;
    let render_ns = nanos(done.end - done.start);
    if let Some(stats) = world.resource_mut::<FrameStats>() {
        stats.gpu_ns = done.gpu_ns;
        stats.present_wait_ns = wait_ns;
        stats.render_thread_ns = Some(render_ns);
        stats.rendered_frame = Some(done.frame_no);
        stats.render_present_wait_ns = done.present_wait_ns;
    }
    if let Some(info) = world.resource_mut::<RenderInfo>() {
        info.size = done.size;
    }
    if let Some(capture) = world.resource_mut::<ProfileCapture>()
        && !capture.is_done()
    {
        capture.push_span(
            "render",
            "render_thread",
            done.start,
            done.end,
            RENDER_THREAD,
            done.frame_no,
        );
    }
    let mut report = done.report;
    report.frame = done.frame_no;
    world.insert_resource(report);
    thread.spare = Some(done.frame);
    true
}

pub(crate) fn stop(world: &mut World) {
    let Some(mut thread) = world.remove_resource::<RenderThread>() else {
        return;
    };
    wait(world, &mut thread);
    if let Some(jobs) = &thread.jobs {
        // 렌더 스레드가 이미 끝났으면 멈추라고 알릴 필요가 없다.
        let _ = jobs.send(ToRender::Stop);
    }
    let stopped = thread.done.lock().ok().and_then(|rx| {
        loop {
            match rx.recv() {
                Ok(FromRender::Stopped(stopped)) => break Some(stopped),
                Ok(FromRender::Done(_)) => {}
                Err(_) => break None,
            }
        }
    });
    if let Some(stopped) = stopped {
        let Stopped { renderer, ui } = *stopped;
        world.insert_resource(renderer);
        let merged = carry_frames(ui, crate::take_ui(world));
        crate::put_ui(world, merged);
        tracing::info!(
            frames = thread.frames_sent,
            "렌더 스레드 끔 (렌더러를 메인 스레드로 돌려받음)"
        );
    }
    clear_thread_stats(world);
}

fn clear_thread_stats(world: &mut World) {
    if let Some(stats) = world.resource_mut::<FrameStats>() {
        stats.render_thread_ns = None;
        stats.rendered_frame = None;
        stats.render_present_wait_ns = 0;
    }
}

fn changed<T: Clone>(
    assets: Option<&Assets<T>>,
    sent: &mut HashMap<AssetId, u32>,
    version: impl Fn(&T) -> u32,
) -> Vec<(AssetId, T)> {
    let Some(assets) = assets else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (id, item) in assets.iter() {
        let v = version(item);
        if sent.get(&id) != Some(&v) {
            sent.insert(id, v);
            out.push((id, item.clone()));
        }
    }
    out
}

pub(crate) fn submit(world: &mut World) {
    let mut thread = match world.remove_resource::<RenderThread>() {
        Some(thread) => thread,
        None => match start(world) {
            Some(thread) => thread,
            None => return,
        },
    };
    if !wait(world, &mut thread) {
        return;
    }
    let Some(frame) = world.remove_resource::<ExtractedFrame>() else {
        world.insert_resource(thread);
        return;
    };
    world.insert_resource(thread.spare.take().unwrap_or_default());
    let images = changed(
        world.resource::<Assets<Image>>(),
        &mut thread.sent_images,
        |i| i.version,
    );
    let models = changed(
        world.resource::<Assets<GltfModel>>(),
        &mut thread.sent_models,
        |m| m.version,
    );
    let job = Job {
        frame_no: world
            .resource::<engine_time::Time>()
            .map_or(0, engine_time::Time::frame),
        frame,
        size: world.resource::<WindowSize>().copied(),
        screenshot: world
            .remove_resource::<engine_graphics::ScreenshotRequest>()
            .map(|r| (r.path, r.ui)),
        ui: crate::take_ui(world),
        images,
        models,
    };
    let sent = thread
        .jobs
        .as_ref()
        .is_some_and(|jobs| jobs.send(ToRender::Frame(Box::new(job))).is_ok());
    if sent {
        thread.in_flight = true;
        thread.frames_sent += 1;
    } else {
        tracing::error!("렌더 스레드에 프레임을 보내지 못했습니다");
        request_exit(world, AppExit::Error(2));
    }
    world.insert_resource(thread);
}

fn nanos(duration: std::time::Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

#[cfg(all(test, feature = "ui"))]
mod tests {
    use engine_ui::egui::{self, Color32, ColorImage, TextureId, TextureOptions};

    use super::{UiInput, carry_ui};

    fn frame_with(id: u64) -> UiInput {
        let mut frame = UiInput::default();
        let image = egui::epaint::ImageDelta::full(
            ColorImage::filled([1, 1], Color32::WHITE),
            TextureOptions::LINEAR,
        );
        frame.textures_delta.push(TextureId::Managed(id), image);
        frame
    }

    fn ids(frame: &UiInput) -> Vec<TextureId> {
        let mut ids: Vec<TextureId> = frame.textures_delta.set.keys().copied().collect();
        ids.sort();
        ids
    }

    #[test]
    fn unpainted_texture_changes_carry_into_next_frame() {
        let merged = carry_ui(Some(frame_with(0)), Some(frame_with(1)));
        let merged = merged.unwrap_or_default();
        assert_eq!(
            ids(&merged),
            vec![TextureId::Managed(0), TextureId::Managed(1)]
        );
        let kept = carry_ui(Some(frame_with(0)), None).unwrap_or_default();
        assert_eq!(ids(&kept), vec![TextureId::Managed(0)]);
        assert!(carry_ui(None, None).is_none());
    }
}
