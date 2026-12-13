//! 클립 표본: 시간의 뼈 자세를 읽고, 블렌드 트리·크로스페이드의 가중치로 섞는다.

use engine_graphics::{ChannelPath, GltfAnimation, GltfModel};
use engine_transform::{Quat, Vec3};

use super::{Animator3d, Pose};

/// 클립 하나의 `node` 값 (`rest`에서 시작, 그 노드를 움직이는 채널만 덮음).
pub(super) fn sample(clip: &GltfAnimation, node: usize, time: f32, rest: Pose) -> Pose {
    let (mut pos, mut rot, mut scale) = rest;
    for channel in clip.channels.iter().filter(|c| c.node == node) {
        let times = &channel.times;
        let next = times.partition_point(|k| *k <= time);
        let (from, to, frac) = if next == 0 {
            (0, 0, 0.0)
        } else if next >= times.len() {
            (times.len() - 1, times.len() - 1, 0.0)
        } else {
            let (t0, t1) = (times[next - 1], times[next]);
            let frac = if channel.step || t1 <= t0 {
                0.0
            } else {
                (time - t0) / (t1 - t0)
            };
            (next - 1, next, frac)
        };
        let (va, vb) = (channel.values[from], channel.values[to]);
        let lerp3 = || Vec3::new(va[0], va[1], va[2]).lerp(Vec3::new(vb[0], vb[1], vb[2]), frac);
        match channel.path {
            ChannelPath::Translation => pos = lerp3(),
            ChannelPath::Scale => scale = lerp3(),
            ChannelPath::Rotation => {
                rot = Quat::from_array(va)
                    .normalize()
                    .slerp(Quat::from_array(vb).normalize(), frac);
            }
        }
    }
    (pos, rot, scale)
}

fn clip_index(model: &GltfModel, name: &str) -> Option<usize> {
    model.animations.iter().position(|a| a.name == name)
}

/// (glTF 클립 번호, 그 클립 안 시간, 가중치).
pub(super) type ClipSample = (usize, f32, f32);

/// 블렌드 상태를 재생할 때의 클립 이름 머리 (`@상태`).
pub const BLEND_PREFIX: char = '@';

/// 재생 이름이 가리키는 glTF 클립과 가중치. 블렌드면 시간은 0..1 위상.
pub(super) struct Resolved {
    clips: Vec<(usize, f32)>,
    phase: bool,
    duration: f32,
}

impl Resolved {
    /// (시간 단위 한 바퀴, 초당 시간 진행 배율)
    pub(super) fn span(&self) -> (f32, f32) {
        if self.phase {
            (
                1.0,
                if self.duration > 0.0 {
                    1.0 / self.duration
                } else {
                    0.0
                },
            )
        } else {
            (self.duration, 1.0)
        }
    }

    /// 클립마다 (번호, 그 클립 안 시간, 가중치).
    pub(super) fn samples(&self, model: &GltfModel, time: f32) -> Vec<ClipSample> {
        self.clips
            .iter()
            .map(|&(i, w)| {
                let t = if self.phase {
                    time * model.animations.get(i).map_or(0.0, |c| c.duration)
                } else {
                    time
                };
                (i, t, w)
            })
            .collect()
    }
}

/// `@상태`의 블렌드 가중치 (클립 이름, 가중치). 블렌드가 아니면 `None`.
pub(super) fn blend_weights<'a>(
    animator: &'a Animator3d,
    name: &str,
) -> Option<Vec<(&'a str, f32)>> {
    let state = name
        .strip_prefix(BLEND_PREFIX)
        .and_then(|s| animator.machine.state(s))
        .filter(|s| s.is_blend())?;
    Some(state.weights_xy(
        animator.get(&state.blend_param),
        animator.get(&state.blend_param_y),
    ))
}

pub(super) fn resolve(animator: &Animator3d, model: &GltfModel, name: &str) -> Resolved {
    let duration = |i: usize| model.animations.get(i).map_or(0.0, |c| c.duration);
    if let Some(weights) = blend_weights(animator, name) {
        let clips: Vec<(usize, f32)> = weights
            .into_iter()
            .filter_map(|(c, w)| clip_index(model, c).map(|i| (i, w)))
            .collect();
        let total: f32 = clips.iter().map(|(_, w)| w).sum();
        let clips: Vec<(usize, f32)> = if total > 0.0 {
            clips.into_iter().map(|(i, w)| (i, w / total)).collect()
        } else {
            Vec::new()
        };
        let duration = clips.iter().map(|&(i, w)| duration(i) * w).sum();
        return Resolved {
            clips,
            phase: true,
            duration,
        };
    }
    let index = clip_index(model, name);
    Resolved {
        clips: index.map_or_else(Vec::new, |i| vec![(i, 1.0)]),
        phase: false,
        duration: index.map_or(0.0, duration),
    }
}

/// 여러 클립 자세의 가중 평균 (회전은 같은 반구로 맞춘 뒤 정규화).
pub(super) fn blended(model: &GltfModel, set: &[ClipSample], node: usize, rest: Pose) -> Pose {
    let mut translation = Vec3::ZERO;
    let mut scale = Vec3::ZERO;
    let mut rotation = glam::Vec4::ZERO;
    let mut reference: Option<Quat> = None;
    let mut total = 0.0;
    for &(i, time, w) in set {
        let Some(clip) = model.animations.get(i) else {
            continue;
        };
        let (t, r, s) = sample(clip, node, time, rest);
        let first = *reference.get_or_insert(r);
        let r = if first.dot(r) < 0.0 { -r } else { r };
        translation += t * w;
        scale += s * w;
        rotation += glam::Vec4::from(r) * w;
        total += w;
    }
    if total <= 0.0 {
        return rest;
    }
    (
        translation / total,
        Quat::from_vec4(rotation).normalize(),
        scale / total,
    )
}
