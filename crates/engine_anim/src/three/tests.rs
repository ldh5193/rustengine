use engine_graphics::{ChannelPath, GltfAnimation, GltfModel};
use engine_transform::{Quat, Vec3};

use crate::{AnimMachine, AnimParam};

use engine_graphics::GltfChannel;

use super::*;
use crate::three::machine::advance;
use crate::three::machine::step_machine;
use crate::three::pose::RootStep;
use crate::three::pose::root_step;
use crate::three::sample::blended;
use crate::three::sample::resolve;
use crate::three::sample::sample;
use crate::{AnimState, AnimTransition, Compare, Condition};

fn clip(name: &str, duration: f32, angle: f32) -> GltfAnimation {
    let (s, c) = (angle * 0.5).sin_cos();
    GltfAnimation {
        name: name.to_owned(),
        duration,
        channels: vec![
            GltfChannel {
                node: 0,
                path: ChannelPath::Rotation,
                times: vec![0.0, duration],
                values: vec![[0.0, 0.0, 0.0, 1.0], [s, 0.0, 0.0, c]],
                step: false,
            },
            GltfChannel {
                node: 0,
                path: ChannelPath::Translation,
                times: vec![0.0, duration],
                values: vec![[0.0; 4], [0.0, 2.0, 0.0, 0.0]],
                step: true,
            },
        ],
    }
}

fn model() -> GltfModel {
    GltfModel {
        animations: vec![clip("Idle", 2.0, 0.0), clip("Walk", 1.0, 1.0)],
        ..GltfModel::default()
    }
}

#[test]
fn sampling_interpolates_rotations_and_holds_step_keys() {
    let rest = (Vec3::ZERO, Quat::IDENTITY, Vec3::ONE);
    let (t, r, _) = sample(&clip("Walk", 1.0, 1.0), 0, 0.5, rest);
    assert!(
        (r.to_axis_angle().1 - 0.5).abs() < 1e-4,
        "반 지점 = 반 각도"
    );
    assert_eq!(t, Vec3::ZERO, "계단 키는 다음 키 전까지 앞 값");
    let (t, ..) = sample(&clip("Walk", 1.0, 1.0), 0, 1.0, rest);
    assert_eq!(t.y, 2.0);
    let (_, r, _) = sample(&clip("Walk", 1.0, 1.0), 7, 0.5, rest);
    assert_eq!(r, Quat::IDENTITY, "채널이 없는 노드는 쉬는 자세");
}

#[test]
fn changing_clips_crossfades_over_fade_seconds() {
    let model = model();
    let mut a = Animator3d {
        fade: 0.5,
        ..Animator3d::playing("Idle")
    };
    advance(&mut a, &model, 0.25);
    a.play("Walk");
    advance(&mut a, &model, 0.25);
    assert_eq!(
        a.cache.previous.as_ref().map(|p| p.0.as_str()),
        Some("Idle")
    );
    assert!((a.weight() - 0.5).abs() < 1e-4, "반 섞임: {}", a.weight());
    advance(&mut a, &model, 0.3);
    assert!(a.cache.previous.is_none() && (a.weight() - 1.0).abs() < 1e-6);
    advance(&mut a, &model, 0.5);
    assert!(a.cache.cycled, "1초 클립이 한 바퀴 돎");
    assert!(a.cache.time < 0.2, "반복하면 처음으로: {}", a.cache.time);
}

#[test]
fn machine_follows_params_triggers_and_returns_after_one_cycle() {
    let model = model();
    let when = |op, value| {
        vec![Condition {
            param: "speed".into(),
            op,
            value,
        }]
    };
    let mut a = Animator3d {
        fade: 0.0,
        machine: AnimMachine {
            triggers: vec!["wave".into()],
            states: vec![
                AnimState {
                    name: "idle".into(),
                    clip: "Idle".into(),
                    ..AnimState::default()
                },
                AnimState {
                    name: "walk".into(),
                    clip: "Walk".into(),
                    ..AnimState::default()
                },
                AnimState {
                    name: "wave".into(),
                    clip: "Walk".into(),
                    ..AnimState::default()
                },
            ],
            transitions: vec![
                AnimTransition {
                    from: "*".into(),
                    to: "wave".into(),
                    trigger: "wave".into(),
                    ..AnimTransition::default()
                },
                AnimTransition {
                    from: "wave".into(),
                    to: "idle".into(),
                    on_end: true,
                    ..AnimTransition::default()
                },
                AnimTransition {
                    from: "idle".into(),
                    to: "walk".into(),
                    when: when(Compare::Greater, 0.1),
                    ..AnimTransition::default()
                },
            ],
            ..AnimMachine::default()
        },
        ..Animator3d::default()
    };
    let tick = |a: &mut Animator3d, dt| {
        step_machine(a);
        advance(a, &model, dt);
    };
    tick(&mut a, 0.1);
    assert_eq!(
        (a.state.as_str(), a.cache.playing.as_str()),
        ("idle", "Idle")
    );
    a.set("speed", 1.0);
    tick(&mut a, 0.1);
    assert_eq!(
        (a.state.as_str(), a.cache.playing.as_str()),
        ("walk", "Walk")
    );
    a.trigger("wave");
    a.set("speed", 0.0);
    tick(&mut a, 0.1);
    assert_eq!(a.state, "wave");
    assert!(a.cache.triggers.is_empty(), "쓴 트리거는 꺼진다");
    for _ in 0..10 {
        tick(&mut a, 0.1);
    }
    tick(&mut a, 0.1);
    assert_eq!(a.state, "idle", "한 바퀴 뒤 돌아옴");
}

#[test]
fn blend_state_mixes_neighbor_clips_in_phase() {
    let model = model();
    let mut a = Animator3d {
        fade: 0.0,
        machine: AnimMachine {
            params: vec![AnimParam {
                name: "speed".into(),
                value: 0.0,
            }],
            states: vec![AnimState {
                name: "move".into(),
                blend: vec![
                    crate::BlendClip {
                        clip: "Idle".into(),
                        at: 0.0,
                    },
                    crate::BlendClip {
                        clip: "Walk".into(),
                        at: 2.0,
                    },
                ],
                blend_param: "speed".into(),
                ..AnimState::default()
            }],
            ..AnimMachine::default()
        },
        ..Animator3d::default()
    };
    a.set("speed", 1.0);
    step_machine(&mut a);
    advance(&mut a, &model, 0.75);
    assert_eq!(a.cache.playing, "@move");
    assert!(
        (a.cache.time - 0.5).abs() < 1e-4,
        "Idle 2초·Walk 1초를 반씩 = 1.5초 한 바퀴, 0.75초면 위상 0.5: {}",
        a.cache.time
    );
    let current = resolve(&a, &model, &a.cache.playing).samples(&model, a.cache.time);
    let rest = (Vec3::ZERO, Quat::IDENTITY, Vec3::ONE);
    let (_, r, _) = blended(&model, &current, 0, rest);
    assert!(
        (r.to_axis_angle().1 - 0.25).abs() < 1e-3,
        "Idle 0° · Walk 위상 0.5 = 0.5 rad 반씩 → 0.25 rad: {}",
        r.to_axis_angle().1
    );
}

#[test]
fn root_motion_moves_by_the_clip_even_across_a_loop() {
    let walk = GltfAnimation {
        name: "Forward".into(),
        duration: 1.0,
        channels: vec![GltfChannel {
            node: 0,
            path: ChannelPath::Translation,
            times: vec![0.0, 1.0],
            values: vec![[0.0, 0.9, 0.0, 0.0], [0.0, 0.9, 1.0, 0.0]],
            step: false,
        }],
    };
    let model = GltfModel {
        nodes: vec![engine_graphics::GltfNode {
            name: "Hips".into(),
            translation: [0.0, 0.9, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0, 1.0, 1.0],
            mesh: None,
            skin: None,
            children: Vec::new(),
        }],
        animations: vec![walk],
        ..GltfModel::default()
    };
    let mut a = Animator3d {
        root_motion: true,
        root_bone: "Hips".into(),
        ..Animator3d::playing("Forward")
    };
    let mut moved = 0.0;
    for _ in 0..3 {
        advance(&mut a, &model, 0.4);
        let RootStep { cur, delta, .. } = root_step(&a, &model).expect("루트 모션");
        a.cache.root_last = Some(cur);
        moved += delta.z;
    }
    assert!(
        (moved - 0.8).abs() < 1e-4,
        "첫 프레임은 기준만, 그 뒤 0.4 × 2 (한 바퀴 넘김 포함): {moved}"
    );
}
