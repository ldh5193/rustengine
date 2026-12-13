//! 에셋 명령: 뷰포트 미리 보기, 시트 클립 고치기.

use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_reflect::Reflect;

use super::missing;

/// 에셋을 뷰포트 가운데에 미리 본다 (파티클 효과 재생, 시트 클립 재생, 이미지). `path`가 비면 끈다. 문서는 바뀌지 않는다.
#[derive(Reflect, Default)]
pub struct EditorPreview {
    /// 에셋 경로 (`*.particle.ron`, `*.sheet.ron`, 이미지)
    path: String,
    /// 시트 클립 이름 (기본 첫 클립)
    clip: Option<String>,
}

impl Command for EditorPreview {
    const NAME: &'static str = "editor.preview";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        crate::preview::preview_asset(ctx.world, &self.path, self.clip.as_deref());
        let entity = ctx
            .world
            .resource::<crate::preview::AssetPreview>()
            .and_then(|p| p.entity);
        Ok(json!({ "path": self.path, "entity": entity.map(|e| e.to_string()) }))
    }
}

/// 시트 파일의 클립을 만들거나 바꾸거나(`remove`면 지운다) 저장한다. 실행 중 게임·에디터는 파일 감시로 다시 읽는다.
#[derive(Reflect, Default)]
pub struct EditorSheetClip {
    /// 시트 경로 (에셋 폴더 기준, `*.sheet.ron`)
    path: String,
    /// 클립 이름
    name: String,
    /// 시트 프레임 번호들
    frames: Option<Vec<u32>>,
    /// 초당 프레임
    fps: Option<f32>,
    /// `Loop`·`Once`·`PingPong`
    mode: Option<String>,
    /// 클립을 지운다
    remove: Option<bool>,
}

impl Command for EditorSheetClip {
    const NAME: &'static str = "editor.sheet_clip";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        use engine::anim::{PlayMode, SheetClip, SpriteSheet};
        use engine_reflect::Reflect as _;
        let file = ctx
            .world
            .resource::<engine_asset::AssetServer>()
            .map(|s| s.path(&self.path))
            .ok_or_else(|| missing("AssetServer"))?;
        let text = engine_platform::fs::read_text(&file)
            .map_err(|e| CommandError::new(codes::IO, format!("{}: {e}", file.display())))?;
        let mut sheet = SpriteSheet::parse(&text)
            .map_err(|e| CommandError::new(codes::INVALID_VALUE, e.to_string()))?;
        let index = sheet.clips.iter().position(|c| c.name == self.name);
        if self.remove == Some(true) {
            if let Some(i) = index {
                sheet.clips.remove(i);
            }
        } else {
            let mut clip = index.map_or_else(
                || SheetClip {
                    name: self.name.clone(),
                    ..SheetClip::default()
                },
                |i| sheet.clips[i].clone(),
            );
            if let Some(frames) = self.frames {
                clip.frames = frames;
                clip.durations.clear();
            }
            if let Some(fps) = self.fps {
                clip.fps = fps;
            }
            if let Some(mode) = &self.mode {
                clip.mode = match mode.as_str() {
                    "Once" => PlayMode::Once,
                    "PingPong" => PlayMode::PingPong,
                    _ => PlayMode::Loop,
                };
            }
            match index {
                Some(i) => sheet.clips[i] = clip,
                None => sheet.clips.push(clip),
            }
        }
        let body = engine_reflect::ron::to_string(&sheet.to_value());
        SpriteSheet::parse(&body)
            .map_err(|e| CommandError::new(codes::INVALID_VALUE, e.to_string()))?;
        engine_platform::fs::write_output_file(&file, format!("{body}\n").as_bytes())
            .map_err(|e| CommandError::new(codes::IO, e.to_string()))?;
        let clips: Vec<Json> = sheet
            .clips
            .iter()
            .map(|c| json!({ "name": c.name, "frames": c.frames, "fps": c.fps, "mode": format!("{:?}", c.mode) }))
            .collect();
        Ok(json!({ "path": self.path, "clips": clips }))
    }
}
