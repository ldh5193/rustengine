//! 렌더 그래프: 패스가 읽고 쓰는 자원을 선언하면 쓸모없는 패스를 빼고 자원을 처음 쓰는 패스가 지우도록 정한다.

/// 패스 선언.
#[derive(Debug, Clone)]
pub(crate) struct Pass {
    pub name: &'static str,
    pub reads: Vec<&'static str>,
    pub writes: Vec<&'static str>,
    pub draws: u32,
    /// 그릴 것이 없으면 빼도 되는 패스
    pub optional: bool,
}

impl Pass {
    pub(crate) fn new(name: &'static str) -> Self {
        Self {
            name,
            reads: Vec::new(),
            writes: Vec::new(),
            draws: 0,
            optional: false,
        }
    }

    pub(crate) fn reads(mut self, resources: &[&'static str]) -> Self {
        self.reads.extend_from_slice(resources);
        self
    }

    pub(crate) fn writes(mut self, resources: &[&'static str]) -> Self {
        self.writes.extend_from_slice(resources);
        self
    }

    pub(crate) fn draws(mut self, draws: u32) -> Self {
        self.draws = draws;
        self
    }

    pub(crate) fn optional(mut self) -> Self {
        self.optional = true;
        self
    }
}

/// 실행 계획.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Schedule {
    /// 실행할 패스 번호 (선언 순서)
    pub order: Vec<usize>,
    /// 빠진 패스: (번호, 이유)
    pub culled: Vec<(usize, String)>,
    /// (패스 번호, 자원): 이 패스가 이 자원을 처음 써서 지우고 시작한다
    pub clears: Vec<(usize, &'static str)>,
}

impl Schedule {
    pub(crate) fn clears(&self, index: usize, resource: &str) -> bool {
        self.clears
            .iter()
            .any(|(i, r)| *i == index && *r == resource)
    }
}

/// 계획을 세운다. `external` = 그래프 밖 자원, `outputs` = 프레임의 결과 자원.
pub(crate) fn schedule(passes: &[Pass], external: &[&str], outputs: &[&str]) -> Schedule {
    let mut alive: Vec<bool> = vec![true; passes.len()];
    let mut culled: Vec<(usize, String)> = Vec::new();
    for (i, pass) in passes.iter().enumerate() {
        if pass.optional && pass.draws == 0 {
            alive[i] = false;
            culled.push((i, "그릴 것 없음".to_owned()));
        }
    }
    for i in 0..passes.len() {
        if !alive[i] {
            continue;
        }
        let missing = passes[i].reads.iter().find(|r| {
            !external.contains(r) && !(0..i).any(|j| alive[j] && passes[j].writes.contains(r))
        });
        if let Some(resource) = missing {
            alive[i] = false;
            culled.push((i, format!("입력 `{resource}`를 쓰는 패스가 없음")));
        }
    }
    let mut needed: Vec<&str> = outputs.to_vec();
    for i in (0..passes.len()).rev() {
        if !alive[i] {
            continue;
        }
        if passes[i].writes.iter().any(|w| needed.contains(w)) {
            needed.extend(passes[i].reads.iter().copied());
        } else {
            alive[i] = false;
            culled.push((i, "결과를 아무도 읽지 않음".to_owned()));
        }
    }
    culled.sort_by_key(|(i, _)| *i);
    let order: Vec<usize> = (0..passes.len()).filter(|i| alive[*i]).collect();
    let mut clears = Vec::new();
    let mut seen: Vec<&str> = external.to_vec();
    for &i in &order {
        for &resource in &passes[i].writes {
            if !seen.contains(&resource) {
                seen.push(resource);
                clears.push((i, resource));
            }
        }
    }
    Schedule {
        order,
        culled,
        clears,
    }
}

/// 패스 하나가 그릴 때 받는 것.
pub(crate) struct PassContext<'a> {
    pub encoder: &'a mut wgpu::CommandEncoder,
    /// 화면 색 (톤매핑 뒤, 2D가 그리는 곳)
    pub main: &'a wgpu::TextureView,
    /// 이미지 에셋의 GPU 텍스처
    pub textures: &'a crate::textures::Textures,
    /// 이 패스가 화면 색을 처음 쓰면 지울 색
    pub clear: Option<wgpu::Color>,
    /// 이 패스가 스텐실을 처음 쓴다
    pub clear_stencil: bool,
    pub game_ui: Option<&'a crate::ui::UiInput>,
    /// 스크린숏 패스가 채운다: (읽기 버퍼, 줄 바이트 수)
    pub readback: Option<(wgpu::Buffer, u32)>,
}

/// 패스 선언과 그리는 함수 한 쌍. `R` = 그리는 쪽 (2D 또는 3D 렌더러).
pub(crate) struct Step<R> {
    pub pass: Pass,
    pub run: fn(&R, &mut PassContext<'_>),
}

impl<R> Step<R> {
    pub(crate) fn new(pass: Pass, run: fn(&R, &mut PassContext<'_>)) -> Self {
        Self { pass, run }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(objects: u32, sprites: u32, screenshot: bool) -> Vec<Pass> {
        vec![
            Pass::new("opaque3d")
                .writes(&["hdr", "depth"])
                .draws(objects)
                .optional(),
            Pass::new("tonemap")
                .reads(&["hdr"])
                .writes(&["main"])
                .draws(1),
            Pass::new("main2d").writes(&["main"]).draws(sprites),
            Pass::new("screenshot")
                .reads(&["main"])
                .writes(&["readback"])
                .draws(u32::from(screenshot))
                .optional(),
            Pass::new("present")
                .reads(&["main"])
                .writes(&["surface"])
                .draws(1),
        ]
    }

    fn names(passes: &[Pass], s: &Schedule) -> Vec<&'static str> {
        s.order.iter().map(|i| passes[*i].name).collect()
    }

    #[test]
    fn full_frame_runs_in_order_and_first_writer_clears() {
        let passes = frame(10, 5, true);
        let s = schedule(&passes, &[], &["surface", "readback"]);
        assert_eq!(
            names(&passes, &s),
            ["opaque3d", "tonemap", "main2d", "screenshot", "present"]
        );
        assert!(s.clears(0, "hdr") && s.clears(0, "depth"));
        assert!(s.clears(1, "main"), "톤매핑이 main을 처음 쓴다");
        assert!(!s.clears(2, "main"), "2D는 그 위에 그린다");
        assert_eq!(s.culled, Vec::new());
    }

    #[test]
    fn without_3d_the_chain_is_culled_and_2d_clears() {
        let passes = frame(0, 5, false);
        let s = schedule(&passes, &[], &["surface", "readback"]);
        assert_eq!(names(&passes, &s), ["main2d", "present"]);
        assert!(s.clears(2, "main"), "3D가 없으면 2D가 지운다");
        let reasons: Vec<(&str, &str)> = s
            .culled
            .iter()
            .map(|(i, why)| (passes[*i].name, why.as_str()))
            .collect();
        assert_eq!(
            reasons,
            [
                ("opaque3d", "그릴 것 없음"),
                ("tonemap", "입력 `hdr`를 쓰는 패스가 없음"),
                ("screenshot", "그릴 것 없음"),
            ]
        );
    }

    #[test]
    fn passes_not_reaching_an_output_are_dropped() {
        let passes = vec![
            Pass::new("debug_view").writes(&["scratch"]).draws(3),
            Pass::new("main").writes(&["main"]).draws(1),
        ];
        let s = schedule(&passes, &[], &["main"]);
        assert_eq!(names(&passes, &s), ["main"]);
        assert_eq!(s.culled, vec![(0, "결과를 아무도 읽지 않음".to_owned())]);
    }
}
