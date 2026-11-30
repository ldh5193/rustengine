//! 파이프라인 렌더 스레드 (M13, 설계 §4.4 3단계): 게임이 N+1 프레임을 계산하는 동안 렌더 스레드가 N 프레임을 그린다.
//!
//! ```text
//! 메인 스레드:  [게임 N] [Extract N] [Render: N-1 완료 대기 → N 보냄] [게임 N+1] [Extract N+1] [대기 → N+1 보냄] ...
//! 렌더 스레드:                                   [N 그림 ......................]          [N+1 그림 ....]
//! ```
//! - **한 프레임만 앞서 간다**: Render 스테이지에서 앞 프레임이 끝나기를 기다린 뒤 새 프레임을 보낸다
//!   (UE `FFrameEndSync`). 그래서 지연은 최대 1프레임, 프레임 데이터는 두 벌이면 된다.
//! - **넘기는 것은 데이터뿐**: `ExtractedFrame`(두 벌을 번갈아 씀), 창 크기, 스크린숏 요청, egui 프레임,
//!   바뀐 에셋(이미지·glTF, 버전 비교). 렌더 스레드는 자기 에셋 사본을 갖고 렌더러 코드는 그대로 쓴다.
//! - **돌려받는 것**에는 그린 프레임 번호가 붙는다 (`render.graph`의 `frame`, `stats.frame`의 `render_frame`).
//! - 켜고 끌 때 `Renderer`(GPU 장치·파이프라인·텍스처 캐시)를 통째로 옮긴다 — 다시 초기화하지 않는다.
//!
//! UE 대응: 렌더 스레드 + `ENQUEUE_RENDER_COMMAND`, 끄기는 `-norenderthread`. 기본은 끔 (디버깅 중
//! "게임 프레임 N"과 "화면 프레임 N-1"이 어긋나면 헷갈리므로).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use engine_app::stats::RENDER_THREAD;
use engine_app::{AppExit, FrameStats, ProfileCapture, request_exit};
use engine_asset::{AssetId, Assets, Image};
use engine_ecs::World;
use engine_graphics::{GltfModel, RenderGraphReport};
use engine_window::WindowSize;

use crate::RenderInfo;
use crate::extract::ExtractedFrame;
use crate::renderer::{Renderer, UiFrames, UiInput};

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

/// 멈춘 렌더 스레드가 돌려주는 것: 렌더러와, 아직 그리지 못한 UI 텍스처 변경.
struct Stopped {
    renderer: Renderer,
    ui: UiFrames,
}

enum FromRender {
    Done(Box<Done>),
    Stopped(Box<Stopped>),
}

/// 실행 중인 렌더 스레드 (메인 쪽 손잡이).
pub(crate) struct RenderThread {
    jobs: Option<Sender<ToRender>>,
    /// `Receiver`는 `Sync`가 아니라 리소스에 넣으려고 감싼다 (메인 스레드만 잠근다).
    done: Mutex<Receiver<FromRender>>,
    in_flight: bool,
    spare: Option<ExtractedFrame>,
    sent_images: HashMap<AssetId, u32>,
    sent_models: HashMap<AssetId, u32>,
    frames_sent: u64,
}

impl Drop for RenderThread {
    /// 보내는 쪽을 닫고, 렌더 스레드가 진행 중인 프레임(스크린숏 포함)을 끝내고 멈출 때까지 기다린다.
    fn drop(&mut self) {
        self.jobs = None;
        if let Ok(done) = self.done.lock() {
            while done.recv().is_ok() {}
        }
    }
}

/// 앞 프레임에서 그리지 못한 UI 프레임(`carry`)의 텍스처 변경을 새 프레임 앞에 붙인다.
/// 동기 모드는 `put_ui`로 돌려놓은 프레임에 `ui_end`가 이어 붙이는데, 렌더 스레드에서도 같게 하려는 것
/// (버리면 글꼴 아틀라스 같은 텍스처가 없어져 UI가 빠지거나 egui-wgpu가 패닉한다).
#[cfg(feature = "ui")]
fn carry_ui(carry: Option<UiInput>, next: Option<UiInput>) -> Option<UiInput> {
    match (carry, next) {
        (Some(mut old), Some(mut new)) => {
            // 순서 유지: 옛 변경 → 새 변경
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

/// 개발 도구·게임 UI 각각 [`carry_ui`].
fn carry_frames(carry: UiFrames, next: UiFrames) -> UiFrames {
    UiFrames {
        tools: carry_ui(carry.tools, next.tools),
        game: carry_ui(carry.game, next.game),
    }
}

fn render_loop(mut renderer: Renderer, jobs: &Receiver<ToRender>, done: &Sender<FromRender>) {
    let mut images = Assets::<Image>::default();
    let mut models = Assets::<GltfModel>::default();
    // 그리지 못한 UI 프레임 (텍스처 변경이 남아 있을 수 있음). 다음 프레임에 이어 붙인다.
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
        // 그렸으면 변경 목록이 비어 있고, 못 그렸으면 남은 것을 다음 프레임으로 넘긴다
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
    let _ = done.send(FromRender::Stopped(Box::new(Stopped {
        renderer,
        ui: ui_carry,
    })));
}

/// `Renderer` 리소스를 꺼내 렌더 스레드를 띄운다.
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

/// 진행 중인 프레임을 기다려 결과를 월드에 반영한다. 스레드가 죽었으면 `false`.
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
        // 메인 스레드는 화면 표시를 직접 기다리지 않는다 — 대신 렌더 스레드를 기다린 시간을 뺀다.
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

/// 렌더 스레드를 멈추고 `Renderer`를 월드로 돌려받는다.
pub(crate) fn stop(world: &mut World) {
    let Some(mut thread) = world.remove_resource::<RenderThread>() else {
        return;
    };
    wait(world, &mut thread);
    if let Some(jobs) = &thread.jobs {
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
        // 그리지 못한 UI 텍스처 변경은 월드의 UI 프레임 앞에 붙여 동기 경로가 이어서 적용하게 한다
        let merged = carry_frames(ui, crate::take_ui(world));
        crate::put_ui(world, merged);
        tracing::info!(
            frames = thread.frames_sent,
            "렌더 스레드 끔 (렌더러를 메인 스레드로 돌려받음)"
        );
    }
    clear_thread_stats(world);
}

/// 렌더 스레드 전용 통계를 비운다 (끈 뒤에 낡은 값이 남지 않게).
fn clear_thread_stats(world: &mut World) {
    if let Some(stats) = world.resource_mut::<FrameStats>() {
        stats.render_thread_ns = None;
        stats.rendered_frame = None;
        stats.render_present_wait_ns = 0;
    }
}

/// 바뀐 에셋 (처음 보거나 버전이 다른 것)만 고른다.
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

/// 켜져 있을 때의 Render 스테이지: 앞 프레임 완료를 기다리고 이번 프레임을 보낸다.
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
    // 다음 Extract가 채울 빈 벌 (렌더 스레드가 쓰고 돌려준 것).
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
        // 0번(글꼴 아틀라스)을 그리지 못한 채 다음 프레임이 1번을 실어 옴
        let merged = carry_ui(Some(frame_with(0)), Some(frame_with(1)));
        let merged = merged.unwrap_or_default();
        assert_eq!(
            ids(&merged),
            vec![TextureId::Managed(0), TextureId::Managed(1)]
        );
        // 새 프레임이 없으면 남은 것을 그대로 가진다
        let kept = carry_ui(Some(frame_with(0)), None).unwrap_or_default();
        assert_eq!(ids(&kept), vec![TextureId::Managed(0)]);
        assert!(carry_ui(None, None).is_none());
    }
}
