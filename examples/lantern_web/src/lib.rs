//! lantern 웹 빌드 (wasm32 + WebGPU): 브라우저가 내려받은 `assets.pak`을 `assets`에 붙이고 타이틀부터 시작한다. 묶음은 `rengine package lantern --web`.

#[cfg(target_arch = "wasm32")]
mod web {
    use std::path::Path;

    use engine::prelude::*;
    use wasm_bindgen::prelude::*;

    /// 에셋 묶음 바이트를 붙이고 게임을 시작한다 (이벤트 루프는 브라우저에 맡기고 바로 돌아온다).
    ///
    /// # Errors
    /// 묶음 형식이 맞지 않으면.
    #[wasm_bindgen]
    pub fn start(pak: Vec<u8>) -> Result<(), JsValue> {
        engine_platform::pack::mount_bytes(&pak, Path::new("assets"), "assets.pak")
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        let args = AppArgs::parse(["lantern", "--title"])
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        let mut app = App::new();
        app.add_plugins(DefaultPlugins::new(args).title("rustengine — lantern"))
            .add_plugins(lantern::LanternPlugin);
        let _ = app.run();
        Ok(())
    }
}
