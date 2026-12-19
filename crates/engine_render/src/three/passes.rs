//! 3D 패스 표: 패스마다 렌더 그래프 선언과 그리는 함수를 한자리에 둔다 (새 패스는 여기에 한 항목).

use super::probe::CaptureScene;
use super::{PbrKind, Phase, Renderer3d};
use crate::graph::{Pass, PassContext, Step};

/// 그릴 물체가 없으면 0 (3D 패스를 모두 뺀다).
fn some(objects: u32, draws: u32) -> u32 {
    if objects > 0 { draws } else { 0 }
}

impl Renderer3d {
    /// 이번 프레임의 3D 패스 (그리는 순서대로). `objects` = 그릴 물체 수.
    pub(crate) fn passes(&self, objects: u32) -> Vec<Step<Self>> {
        let mut steps = self.depth_passes(objects);
        steps.extend(self.color_passes(objects));
        steps.extend(self.post_passes(objects));
        steps
    }

    /// 색을 그리기 전: 그림자, 프로브 굽기, 프로브 격자 굽기, 파티클, 깊이 프리패스, SSAO.
    fn depth_passes(&self, objects: u32) -> Vec<Step<Self>> {
        let some = |draws| some(objects, draws);
        let shadows = self.shadows.count() > 0 && objects > 0;
        vec![
            Step::new(
                Pass::new("shadow")
                    .writes(&["shadow_map"])
                    .draws(if shadows { objects } else { 0 })
                    .optional(),
                |r, cx| r.shadows.draw(cx.encoder, &r.geometry),
            ),
            Step::new(
                Pass::new("probe3d")
                    .writes(&["probe"])
                    .draws(some(self.probes.draws(&self.geometry)))
                    .optional(),
                |r, cx| r.probes.draw(cx.encoder, &r.capture_scene()),
            ),
            Step::new(
                Pass::new("probe_grid3d")
                    .writes(&["probe"])
                    .draws(some(self.grid.draws(&self.capture_scene())))
                    .optional(),
                |r, cx| {
                    r.grid
                        .draw(cx.encoder, &r.capture_scene(), r.probes.pipelines());
                },
            ),
            Step::new(
                Pass::new("particles3d")
                    .writes(&["particles"])
                    .draws(some(self.particles.draws()))
                    .optional(),
                |r, cx| r.particles.simulate(cx.encoder),
            ),
            Step::new(
                Pass::new("depth3d")
                    .writes(&["scene_depth"])
                    .draws(some(self.prepass.draws(&self.geometry)))
                    .optional(),
                Self::draw_prepass,
            ),
            Step::new(
                Pass::new("ssao3d")
                    .reads(&["scene_depth"])
                    .writes(&["ao"])
                    .draws(some(self.ssao.draws()))
                    .optional(),
                |r, cx| {
                    if r.prepass.on() {
                        r.ssao.draw(cx.encoder);
                    }
                },
            ),
        ]
    }

    /// HDR 색: 불투명(+하늘), 데칼, 불투명 색 복사, 반투명(+물·파티클), 체적 안개.
    fn color_passes(&self, objects: u32) -> Vec<Step<Self>> {
        let some = |draws| some(objects, draws);
        let mut opaque = Pass::new("opaque3d")
            .writes(&["hdr", "depth"])
            .draws(objects)
            .optional();
        if self.shadows.count() > 0 && objects > 0 {
            opaque = opaque.reads(&["shadow_map"]);
        }
        if some(self.ssao.draws()) > 0 {
            opaque = opaque.reads(&["ao"]);
        }
        if some(self.probes.draws(&self.geometry) + self.grid.draws(&self.capture_scene())) > 0 {
            opaque = opaque.reads(&["probe"]);
        }
        if some(self.occlusion.draws() + self.water.count() + self.scene.draws()) > 0 {
            opaque = opaque.reads(&["scene_depth"]);
        }
        if some(self.particles.draws()) > 0 {
            opaque = opaque.reads(&["particles"]);
        }
        vec![
            Step::new(opaque, |r, cx| {
                let phase = if r.split() { Phase::Opaque } else { Phase::All };
                r.color_pass(cx.encoder, phase);
            }),
            Step::new(
                Pass::new("decal3d")
                    .reads(&["scene_depth", "hdr"])
                    .writes(&["hdr"])
                    .draws(some(self.decals.count()))
                    .optional(),
                |r, cx| {
                    if let Some(target) = r.targets.color().filter(|_| r.split()) {
                        // 굴절이 읽을 색에 데칼이 들어가도록 MSAA면 여기서 해상한다
                        let resolve = r
                            .targets
                            .hdr()
                            .filter(|_| r.targets.msaa().is_some() && r.scene.refracting());
                        r.decals.draw(cx.encoder, target, resolve, r.frame.group());
                    }
                },
            ),
            Step::new(
                Pass::new("opaque_color3d")
                    .reads(&["hdr"])
                    .writes(&["opaque_color"])
                    .draws(some(u32::from(self.scene.refracting())))
                    .optional(),
                |r, cx| {
                    if let Some(hdr) = r.targets.texture() {
                        r.scene.copy_opaque(cx.encoder, hdr);
                    }
                },
            ),
            Step::new(
                Pass::new("transparent3d")
                    .reads(if self.scene.refracting() {
                        &["hdr", "depth", "opaque_color"]
                    } else {
                        &["hdr", "depth"]
                    })
                    .writes(&["hdr"])
                    .draws(some(self.transparent_draws()))
                    .optional(),
                |r, cx| {
                    if r.split() {
                        r.color_pass(cx.encoder, Phase::Transparent);
                    }
                },
            ),
            Step::new(
                Pass::new("volumetric3d")
                    .reads(&["hdr", "scene_depth"])
                    .writes(&["hdr"])
                    .draws(some(self.fog.draws()))
                    .optional(),
                |r, cx| {
                    if let Some(hdr) = r.targets.hdr() {
                        r.fog.draw(cx.encoder, hdr, r.frame.group());
                    }
                },
            ),
        ]
    }

    /// 후처리: TAA, 장면 색 복사, 블룸, 자동 노출, 톤매핑, 디버그 선.
    fn post_passes(&self, objects: u32) -> Vec<Step<Self>> {
        let some = |draws| some(objects, draws);
        let exposure = some(self.post.exposure_draws());
        vec![
            Step::new(
                Pass::new("taa3d")
                    .reads(&["hdr", "scene_depth"])
                    .writes(&["hdr"])
                    .draws(some(self.taa.draws()))
                    .optional(),
                |r, cx| {
                    if let Some(hdr) = r.targets.resolved() {
                        r.taa.draw(cx.encoder, hdr);
                    }
                },
            ),
            Step::new(
                Pass::new("scene_color3d")
                    .reads(&["hdr"])
                    .writes(&["scene_color"])
                    .draws(some(self.scene.draws()))
                    .optional(),
                |r, cx| {
                    if let Some(hdr) = r.targets.texture() {
                        r.scene.copy(cx.encoder, hdr);
                    }
                },
            ),
            Step::new(
                Pass::new("bloom3d")
                    .reads(&["hdr"])
                    .writes(&["hdr"])
                    .draws(some(self.post.bloom_draws()))
                    .optional(),
                |r, cx| {
                    if let Some((hdr, _)) = r.targets.post() {
                        r.post.draw_bloom(cx.encoder, hdr);
                    }
                },
            ),
            Step::new(
                Pass::new("exposure3d")
                    .reads(&["hdr"])
                    .writes(&["exposure"])
                    .draws(exposure)
                    .optional(),
                |r, cx| r.post.draw_exposure(cx.encoder),
            ),
            Step::new(
                Pass::new("tonemap")
                    .reads(if exposure > 0 {
                        &["hdr", "exposure"]
                    } else {
                        &["hdr"]
                    })
                    .writes(&["main"])
                    .draws(1),
                |r, cx| r.post.draw_tonemap(cx.encoder, cx.main, cx.clear),
            ),
            Step::new(
                Pass::new("debug3d")
                    .reads(&["main", "depth"])
                    .writes(&["main"])
                    .draws(some(self.lines.vertices() / 2))
                    .optional(),
                Self::draw_lines,
            ),
        ]
    }

    /// 프로브가 굽는 장면 (불투명 전부와 하늘).
    fn capture_scene(&self) -> CaptureScene<'_> {
        CaptureScene {
            geometry: &self.geometry,
            materials: &self.materials,
            sky: self.sky.on(),
        }
    }

    /// 반투명 패스 그리기 수 (나뉘지 않으면 0, 나뉘면 해상 때문에 최소 1).
    fn transparent_draws(&self) -> u32 {
        if self.split() {
            u32::try_from(
                self.geometry
                    .batches
                    .iter()
                    .filter(|b| b.kind == PbrKind::Blend)
                    .count(),
            )
            .unwrap_or(u32::MAX)
            .max(1)
        } else {
            0
        }
    }

    /// 깊이 프리패스를 그리고, 가림 컬링용 타일 깊이를 만들어 읽기 버퍼로 복사한다.
    fn draw_prepass(&self, cx: &mut PassContext<'_>) {
        if let Some(depth) = self.ssao.depth().filter(|_| self.prepass.on()) {
            self.prepass
                .draw(cx.encoder, depth, &self.shadows, &self.geometry);
        }
        self.occlusion.draw(cx.encoder);
    }

    /// 디버그 선: MSAA면 장면 깊이가 여러 표본이라 프리패스 깊이로 가리고, 그리는 크기가 화면과 다르면 가리지 않는다.
    fn draw_lines(&self, cx: &mut PassContext<'_>) {
        if self.targets.hdr().is_none() {
            return;
        }
        if self.targets.size() != Some(self.output) {
            self.lines.draw(cx.encoder, cx.main, None);
            return;
        }
        let depth = if self.targets.samples() > 1 {
            self.ssao.depth()
        } else {
            self.targets.depth()
        };
        if let Some(depth) = depth {
            self.lines.draw(cx.encoder, cx.main, Some(depth));
        }
    }
}
