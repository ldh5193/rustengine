# Live Coding: Unreal Live Coding (Live++) vs. Rust hot-patching / hot-reload (state as of Nov 2026)

## Q1. How does Unreal Live Coding (Live++) work, what are its limits, and why was legacy Hot Reload considered harmful?

### Takeaway
UE Live Coding is an integration of Molecular Matters' commercial Live++. It recompiles changed .obj files with the original compiler command line, links them into a patch DLL against symbols in the running process, and redirects old functions to new code through a short jump. Patched code keeps using the original globals. It handles function-body edits reliably. Memory-layout changes (new members, vtable changes, UPROPERTY additions, header edits) need object migration or reinstancing, and are the main source of crashes and Blueprint corruption. The legacy DLL-swapping "Hot Reload" is now a legacy feature that the community widely advises against because it corrupts Blueprint assets.

### Cited Findings
- UE rebuilds C++ and patches binaries while the engine runs through an integration of Live++. It works in the editor, in Play In Editor and in packaged desktop builds attached to the editor. Ctrl+Alt+F11 triggers it. It is not available on consoles or mobile. — [UE docs: Live Coding](https://dev.epicgames.com/documentation/en-us/unreal-engine/using-live-coding-to-recompile-unreal-engine-applications-at-runtime)
- UE docs on limits:
  - Constructor default values set in .cpp "will not update in existing instances of objects".
  - Without Object Reinstancing, large structural changes such as new functions or new variable sets "will behave unpredictably" and usually crash.
  - Reinstancing covers UCLASS/UFUNCTION/USTRUCT/UENUM/UDELEGATE types and generated objects such as Blueprint nodes. It is enabled by default, and turning it off is "not recommended".
  - Code that caches pointers to reinstanced objects must use `ReloadReinstancingCompleteDelegate` / `ReloadCompleteDelegate`.
  - Shutdown crashes can occur because "there can only be one version of any given class's destructor".

  — [UE docs](https://dev.epicgames.com/documentation/en-us/unreal-engine/using-live-coding-to-recompile-unreal-engine-applications-at-runtime)
- UE docs: Live Coding is "significantly faster and more flexible" than Hot Reload. Hot Reload is still the fallback when Live Coding is disabled. — [UE docs](https://dev.epicgames.com/documentation/en-us/unreal-engine/using-live-coding-to-recompile-unreal-engine-applications-at-runtime)
- Live++ internals (official docs; doc version not stated, API example `LPP_VERSION "2.0.0"`):
  - "Almost all of the symbol information needed by Live++ is extracted and reconstructed from object files". PDBs supply image sections, public symbols, translation units and toolchain paths.
  - "Live++ will recompile .obj files using the original compiler command-line options", and the patch links against existing symbols. New functions are linked in as well.
  - Hotpatched functions use "one short 2-byte jump as well as one relative jump to the new function". When incremental linking is on, Live++ patches the incremental-linking thunks directly.

  — [Live++ documentation](https://liveplusplus.tech/docs/documentation.html)
- Live++ on data. For mutable globals and statics, Live++ "has to assume that its underlying memory representation has already changed", so patched code refers to the *original* instance. Debuggers may not show globals in patched files. Introducing *new* thread-local variables "is currently not supported". "Functions currently on the stack need to be re-entered before any of their code changes can be observed." — [Live++ documentation](https://liveplusplus.tech/docs/documentation.html)
- Live++ on layout. Changes to class memory layout (base classes, non-static data members and their order) and to vtables require migrating existing objects through pre-patch/post-patch hooks, ideally with a synchronized agent. LTCG/LTO objects "cannot be used by Live++". — [Live++ documentation](https://liveplusplus.tech/docs/documentation.html)
- Required flags. MSVC compiler: `/Z7` or `/Zi`, `/Gm-`, with `/Gy` and `/Gw` recommended. MSVC linker: `/FUNCTIONPADMIN`, `/OPT:NOREF`, `/OPT:NOICF`, `/DEBUG:FULL`. Live++ also supports clang-cl and clang++ with lld-link. Platforms are Windows and Xbox. The tool targets C/C++ only. — [Live++ documentation](https://liveplusplus.tech/docs/documentation.html)
- Live++ is also used for PS5 per a third-party blog, and it does not work on macOS. — [Mario Zechner blog](https://mariozechner.at/posts/2024-07-20-macos-code-injection-fun/)
- Why layout and header changes are limited in UE specifically. With raw Live++ 2 in UE, "Neither UBT nor UHT will run", and any header change that shifts the line numbers of UHT macros makes the patch fail to compile. — [LivePP2 UE plugin README](https://github.com/brickadia/LivePP2) (third-party integration)
- Community wiki (about 5 years old, author not listed):
  - Hot Reload is "unreliable and frequently causes blueprint corruption", "Most users recommend avoiding Hot Reloading entirely", and Hot Reload "is considered to be a Legacy Feature".
  - Hot Reload works through temporary asset masks. Saving a hot-reloaded asset bakes in broken values, pins or pointers, and the "CDO is not re-instanced".
  - Live Coding is a memory patch, not a DLL reload, and "does not cause Blueprints to go corrupt upon saving". Header and constructor edits still require closing the editor.

  — [Unreal Community Wiki: Hot Reload and Live Coding](https://unrealcommunity.wiki/live-compiling-in-unreal-projects-tp14jcgs)
- Epic knowledge base: hot reload of a native component class corrupts loaded Blueprints that include it. — [UE forums KB](https://forums.unrealengine.com/t/265048). Jira: Blueprints can't be saved after a hot reload when their parent C++ class was edited. — [UE-21049](https://issues.unrealengine.com/issue/UE-21049)
- Practitioners still report crashes and Blueprint corruption with Live Coding. The most common trigger is changing native components used by Blueprint classes, and the common workaround is to close the editor, compile and reopen it. — [UE forum thread](https://forums.unrealengine.com/t/excessive-crashes-and-blueprint-corruption-when-using-live-coding-how-to-fix-that-jet-brains-rider/558177)

### Inferences
- The UE lesson is about **code vs. data**. Swapping code is cheap and safe. Changing the *shape of live data* (object layout, reflected property sets, serialized assets) is where corruption happens. Hot Reload's sin was letting half-migrated, reinstanced objects get *saved to disk*. For our engine, the rule is: never let a hot-patched session write assets whose schema changed mid-session unless a proper migration has run.
- UE's reflection (UHT-generated code) is itself code that Live Coding cannot regenerate safely. The equivalent risk for us is derive macros (`#[derive(Component, Reflect, Serialize)]`). Changing them changes type metadata, which means layout migration and not just a patch.

### Gaps
- Official Live++ docs don't describe relocation handling in detail (how references to globals and other functions inside the patch get resolved to the original image). Only "links against existing symbols" is stated.
- I did not find an official Epic statement that formally deprecates Hot Reload in UE 5.x. The "legacy" label comes from the community wiki.

## Q2. Rust approaches: subsecond / `dx`, Bevy integration, dylib reloading, Live++ for Rust, and state-preserving restart

### Takeaway
As of late 2026, the most viable Rust live-coding technology is **Dioxus's subsecond** (crate 0.7.10, run via `dx serve --hotpatch`). It is still officially labeled "experimental". It supports Windows x86_64 and arm64, patches only the binary ("tip") crate, does not support struct layout changes, and resets thread-locals in the tip crate. **Bevy has shipped an opt-in `hotpatching` feature since 0.17 (Sept 2025)** that hot-patches systems through subsecond. The limits: binary crate only, no Wasm, and no system-signature changes. The plumbing still exists in 0.19 (June 2026), while 0.20 (Oct 2026) does not mention it. dylib-reload crates (hot-lib-reloader) are older and simpler but fragile: no generics, type changes are UB, TypeIds change. Live++ does not support Rust. A state-preserving fast restart is the only approach that handles layout changes robustly.

### Cited Findings

**subsecond / dx (Dioxus)**
- How it works:
  - Version 0.7.10 (MIT/Apache-2.0).
  - Code wrapped in `subsecond::call(...)` goes through a **jump table** of the latest function pointers. An external tool compiles only the changed parts, links them against the addresses in the running program, and sends a new jump table to the app.
  - Unlike the `detour` crate, subsecond does not rewrite process memory: "Patching pointers is wildly unsafe and can lead to crashes and undefined behavior."
  - Calls into outdated `call` instances raise a safe panic that the nearest outer `call` catches and retries.
  - It is active only with `debug_assertions`, so release builds pay nothing.
  - Because of ASLR, the app must report the address of `main` to the patcher.

  — [docs.rs subsecond 0.7.10](https://docs.rs/subsecond/latest/subsecond/)
- ThinLink is a wrapper around the system linker. It provides "automatic dynamic linking to dependencies, jump table generation, and object file diffing for function invalidation". It claims incremental builds under 500 ms with a dev-optimized profile. It is not available standalone, only inside the Dioxus CLI. Patches travel over the Dioxus devtools websocket protocol, and `dioxus-devtools::connect` or `apply_patch(JumpTable)` serve custom hosts. — [docs.rs subsecond](https://docs.rs/subsecond/latest/subsecond/)
- The dx CLI works by being both `RUSTC_WORKSPACE_WRAPPER` and `LINKER`. It intercepts both to replay rustc commands and generate patch files. — [dioxus-cli link.rs source](https://docs.rs/crate/dioxus-cli/0.7.6/source/src/build/link.rs) (as quoted in a search summary)
- Author (jkelleyrtp) on HN:
  - The tool intercepts linking, drives rustc manually and diffs assembly between compiles, then "patch[es] symbols against the running process".
  - It handles "TLS, statics, constructors" that dylib reloading misses.
  - Patching happens only at a well-defined point (wrap `tick()`), because a spin loop can't be preempted.
  - Bevy uses bevy_reflect to reload structs between patches.
  - About 130 ms compile-patch on an M4 Mac.

  — [Hacker News thread](https://news.ycombinator.com/item?id=44369642)
- Platforms: Android (arm64-v8a, armeabi-v7a), iOS simulator only (physical devices are blocked by code signing), Linux and macOS (x86_64, aarch64), **Windows (x86_64, arm64)** and wasm32. — [docs.rs subsecond](https://docs.rs/subsecond/latest/subsecond/)
- Limitations (official):
  - Only the "tip" crate (the one containing `main.rs`) is patched, and changes in other crates are **silently ignored**. A `main.rs` that imports its own `lib.rs` won't patch sensibly. The docs blame rustc's non-deterministic build graph and generic-forwarding codegen cascades.
  - Statics are tracked but new ones are never destructed, renaming a global creates a new one, and changes to static initializers are not observed.
  - "HUGE WARNING: Currently, thread-locals in the 'tip' crate … will seemingly reset to their initial value on new patches."
  - Struct layout or alignment changes crash the program if new code touches old instances. The prescribed mitigation is framework "re-instancing", meaning discard or rebuild state.
  - Function pointers are not versioned, so frameworks use TypeId of arguments plus `ptr_address` to detect changes.
  - `--hotpatch` is required "while Subsecond is still experimental".

  — [docs.rs subsecond](https://docs.rs/subsecond/latest/subsecond/)
- Windows practice:
  - Issue reports describe a barebones `dx serve --hot-patch` desktop project on Windows failing with linker errors for core Windows libraries, and hot-patch failing outside a VS developer command prompt. — [Dioxus issue via goodfirstissue](https://www.goodfirstissue.org/DioxusLabs/dioxus/issues/4911) (search-summary level, not fully verified)
  - bevy_hotpatching_experiments advises: if it doesn't work on Windows, move the crate close to the drive root (e.g. `C:\my_crate`). If that isn't enough, set `codegen-units = 1` in `[profile.dev]` and run `cargo clean`. That slows compiles. — [bevy_hotpatching_experiments 0.4.0](https://docs.rs/crate/bevy_hotpatching_experiments/latest)
- Criticism on HN:
  - modeless and jesse__ object to wrapping code in explicit `call` points and maintaining indirection tables.
  - majke: "I don't think 'throwing out the old state' is a sensible recommendation."
  - whytevuhuni: dylib reloading sometimes fails because the OS makes `dlclose` a no-op.

  — [HN](https://news.ycombinator.com/item?id=44369642)

**Bevy integration**
- **Bevy 0.17 (released Sept 30, 2025)** added an "initial integration of subsecond". Usage:
  - Enable the cargo feature `hotpatching`.
  - Install `cargo install dioxus-cli@0.7.0-rc.0 --locked`.
  - Run `BEVY_ASSET_ROOT="." dx serve --hot-patch --features "bevy/hotpatching"`. There is a `hotpatching_systems.rs` example.
  - "Every system can now be modified during execution."
  - Limits: binary crate only, no Wasm, a system whose parameters change isn't hot reloaded, and it may be sensitive to Rust and linker configuration.

  — [Bevy 0.17 release notes](https://bevy.org/news/bevy-0-17/)
- Mechanism:
  - In bevy_ecs 0.18.1 the `System` trait has `refresh_hotpatch` behind the `hotpatching` feature, which refreshes "the inner pointer based on the latest hot patch jump table". — [bevy_ecs system.rs](https://docs.rs/bevy_ecs/0.18.1/src/bevy_ecs/system/system.rs.html)
  - In bevy_app 0.19.0, `HotPatchPlugin` calls `connect_subsecond()` on non-wasm targets and registers a subsecond handler. That handler pushes into a crossbeam channel, and a system in `Last` emits a `HotPatched` message and marks the `HotPatchChanges` resource changed. With `reflect_auto_register`, the plugin re-runs `register_derived_types()` on `AppTypeRegistry` after a patch.

  — [bevy_app 0.19.0 hotpatch.rs](https://docs.rs/crate/bevy_app/0.19.0/source/src/hotpatch.rs)
- Bevy 0.19 was released around June 19, 2026, and 0.19.1 followed. — [gamedev.net](https://gamedev.net/news/bevy-019-released-r4045/), [alternativeto](https://alternativeto.net/news/2026/6/bevy-0-19-brings-next-gen-scenes-faster-rendering-contact-shadows-and-new-feathers-widgets/). The Bevy 0.20 notes (Oct 8, 2026) do not mention hotpatching. The hot-reload work they mention is the planned `.bsn` scene asset format. — [Bevy 0.20](https://bevy.org/news/bevy-0-20/)
- Community crate bevy_hotpatching_experiments 0.4.0 (Jan 29, 2026, Bevy 0.18):
  - `#[hot]` systems, with `hot_patch_signature = true` for signature changes and `rerun_on_hot_patch = true` to re-run Startup/OnEnter systems.
  - Hot systems run exclusive (no parallelism) and lose `Local`, `MessageReader`, `Added` and `Changed` state every frame.
  - Changing a Component or Resource struct makes queries stop matching, because the new type isn't in the World. Top-level component changes or renames can be migrated with `HotPatchMigrate`, but changing field types is "most likely undefined behavior".
  - Only functions that existed at launch are considered, debuggers probably don't work, and lib.rs or workspace layouts are unsupported.

  — [bevy_hotpatching_experiments](https://docs.rs/crate/bevy_hotpatching_experiments/latest)

**dylib reloading (hot-lib-reloader and libloading patterns)**
- hot-lib-reloader (latest 0.8.x, 762 stars, MIT):
  - It is built on libloading. Reloadable code lives in a `dylib` crate with `pub #[unsafe(no_mangle)]` functions.
  - It watches the library (500 ms debounce) and loads a shadow copy named `{lib_name}-hot-{load_counter}`. macOS needs codesigning.
  - Caveats, quoted: signature changes give "you'll likely see a crash". "If the layout of types differs you run into undefined behavior." Generics can't be found because `no_mangle` doesn't support them. Global state must be re-initialized. "After reloading, types will have different ids … (de)serialization more challenging."
  - Recommended state handling: keep state in the executable, use generic representations such as `serde_json::Value`, or serialize before and deserialize after reload using `#[lib_change_subscription]` hooks.

  — [hot-lib-reloader-rs](https://github.com/rksm/hot-lib-reloader-rs)
- Other projects: `reloady` (nightly, Linux and Windows only), `ipbp` (jkelleyrtp's earlier "lite" take on Live++'s approach) and `dexterous_developer` (a Bevy-focused dylib reloader, 0.3.0). — [reloady](https://github.com/anirudhb/reloady), [ipbp](https://github.com/jkelleyrtp/ipbp), [dexterous_developer](https://docs.rs/crate/dexterous_developer/0.3.0)

**Live++ with Rust**
- Stefan Reinalter (Live++ author) explored Rust support in April 2022 and found three blockers:
  - rustc always passes `/OPT:REF`, which Live++ rejects (`-Clink-dead-code` doesn't remove it).
  - rustc has no `/hotpatch`-style object flag.
  - Cargo moves object files out of `target/debug/deps`, so PDB module references dangle (`-Csave-temps` was suggested as a workaround).

  He thought no Live++-specific Rust work would be needed. The thread was auto-closed in July 2022 with no conclusion. — [Rust internals](https://internals.rust-lang.org/t/trying-to-make-live-support-rust/16519)
- The current Live++ docs list only C/C++ (`LPP_API_x64_CPP.h`), with MSVC, clang-cl and clang++ toolchains. — [Live++ docs](https://liveplusplus.tech/docs/documentation.html)

### Inferences
- On Windows/MSVC, subsecond is the only maintained option that patches code without a dylib split. Expect toolchain friction: VS dev-prompt env, path length, and possibly `codegen-units=1`. Budget for a "doctor" command that checks this.
- Tip-crate-only patching conflicts with a normal multi-crate engine workspace. Only *game/user code in the binary crate* will be patchable. Engine crates (renderer, ECS core) won't be. That is acceptable and mirrors UE, where you usually live-code game modules rather than Engine modules (UE docs advise against preloading Engine modules).
- subsecond's "stale call → panic → retry at nearest `call`" model maps naturally onto an ECS schedule. Each system invocation (or each frame tick) is a hot entry point.
- dylib reloading on Windows has extra known pain points (the loaded DLL and PDB are locked, so the build must write new names; TypeId and vtable identity diverge across DLLs). hot-lib-reloader's shadow-copy naming exists for exactly this reason. Specific Windows PDB-locking documentation was not found in this research (see Gaps).

### Gaps
- No primary source found for subsecond's exact Windows/MSVC internals (PE/COFF relocation handling, whether it uses link.exe or rust-lld, PDB handling).
- No official Dioxus statement on subsecond maturity beyond "experimental" in the 0.7 docs. I could not verify whether Dioxus 0.8 has changed the status by late 2026.
- I could not confirm whether Bevy 0.19 or 0.20 changed hotpatching behavior (e.g. support for signature changes or Wasm), or which dx version pairs with Bevy 0.20.
- No primary source collected on Windows PDB file locking for dylib reloading, or on Rust TypeId instability across separately compiled dylibs (only hot-lib-reloader's own warning).

## Q3. Architectural constraints and how ECS + reflection + serializable world enables a robust fallback

### Takeaway
Every Rust approach patches *code* only. None patches *data layout*. The architecture should therefore:
1. Keep gameplay logic as plain functions (systems) invoked through a central dispatch point. That makes them patchable.
2. Keep all state in the World (components and resources), not in statics, thread-locals or system-local closures.
3. Make every component and resource reflectable and serializable, so a layout change triggers a world snapshot, a restart and a migrating reload instead of UB.

### Cited Findings
- subsecond: struct layout changes crash unless the framework "re-instances". Dioxus rebuilds state from scratch, and frameworks detect changes via argument TypeIds and `ptr_address`. — [docs.rs subsecond](https://docs.rs/subsecond/latest/subsecond/)
- Bevy re-registers reflected types (`register_derived_types`) after each patch, and the subsecond author says Bevy uses bevy-reflect to reload structs between patches. — [bevy_app hotpatch.rs](https://docs.rs/crate/bevy_app/0.19.0/source/src/hotpatch.rs), [HN](https://news.ycombinator.com/item?id=44369642)
- A changed component struct is a *new type* to the World, so queries stop matching. Migration (`HotPatchMigrate`) works for top-level renames and changes but not for field-type changes. — [bevy_hotpatching_experiments](https://docs.rs/crate/bevy_hotpatching_experiments/latest)
- Hot systems lose `Local` and change-detection state. Signature changes need special handling, and Bevy's built-in version doesn't support them at all. — [bevy_hotpatching_experiments](https://docs.rs/crate/bevy_hotpatching_experiments/latest), [Bevy 0.17](https://bevy.org/news/bevy-0-17/)
- hot-lib-reloader: keep state in the host, exchange it in a generic serialized form (`serde_json::Value`), and serialize around reload events. — [hot-lib-reloader-rs](https://github.com/rksm/hot-lib-reloader-rs)
- Live++ and UE solve layout changes with explicit migration hooks and reinstancing, and this remains the crash-prone path. — [Live++ docs](https://liveplusplus.tech/docs/documentation.html), [UE docs](https://dev.epicgames.com/documentation/en-us/unreal-engine/using-live-coding-to-recompile-unreal-engine-applications-at-runtime)

### Inferences
- **Why ECS helps.** In UE, state is scattered across UObject instances with pointers into each other, CDOs and Blueprint-generated classes, which is why reinstancing is hard. In an ECS, all mutable state is already in typed columns keyed by `Entity` IDs (stable integers, not pointers). With reflection, a world snapshot is just "for each archetype, for each reflected component, serialize fields by name". That is easy and complete. On reload, deserialize by *field name* into the new layout. Added fields take `Default`, removed fields are dropped and logged, and renamed fields need an explicit migration attribute. This is UE's reinstancing done as data transformation rather than as in-memory pointer fixups.
- **Our RON assets already define that format.** If world snapshots use the same reflect+RON path as scenes and prefabs, "fast restart" costs little extra code and gets exercised constantly. Agents can also read and diff snapshots through MCP.
- **Layout-change detection.** Compare a per-type schema hash (field names, types, order) from the reflection registry before and after a rebuild. If only function bodies changed, hot-patch. If a schema hash changed, or a system signature changed, or a non-tip crate changed (subsecond ignores those silently, which is dangerous), fall back to snapshot, restart and restore.
- **Hazards to ban or lint:** `static mut` or `OnceLock` gameplay state, `thread_local!` in game code (it resets under subsecond), function pointers or `Box<dyn Fn>` stored in components (they are not versioned and dangle under dylib reload), and TypeId persisted to disk (use stable string type paths instead).

### Gaps
- No measured data found on serialize→restart→deserialize times for large Rust ECS worlds. This must be benchmarked in-house.

## Q4. Recommendations for our engine (Windows 11 / MSVC, bevy_ecs-like API, RON assets, human + AI/MCP use)

### Takeaway
Build live coding as **two tiers behind one command**: (1) subsecond-based function hot-patching of systems in the game binary crate, and (2) an always-correct **state-preserving fast restart** driven by reflection + RON world snapshots. The tool picks the tier automatically from a schema diff. Treat tier 2 as the primary guarantee and tier 1 as an accelerator. Never auto-save assets from a session that hot-patched a type change, which is the UE Hot Reload lesson.

### Cited Findings
- subsecond supports Windows x86_64/arm64 and exposes `apply_patch(JumpTable)` and the devtools protocol for non-Dioxus hosts. It is still experimental and patches only the tip crate. — [docs.rs subsecond](https://docs.rs/subsecond/latest/subsecond/)
- Bevy's integration pattern is a per-system pointer refresh (`refresh_hotpatch`) plus a `HotPatched` message and a reflect registry refresh. — [bevy_ecs](https://docs.rs/bevy_ecs/0.18.1/src/bevy_ecs/system/system.rs.html), [bevy_app](https://docs.rs/crate/bevy_app/0.19.0/source/src/hotpatch.rs)
- Live++ does not support Rust, and its 2022 blockers sit in rustc/cargo flags. — [Rust internals](https://internals.rust-lang.org/t/trying-to-make-live-support-rust/16519)

### Inferences (concrete recommendations)
1. **Crate layout.** Engine crates stay as ordinary libraries and are not patchable. Gameplay systems live in the **binary (tip) crate**, which is the UE "game module" equivalent. Document clearly that editing engine crates needs tier 2.
2. **Systems as patch points.** Our `System` wrapper over plain `fn` systems should call through `subsecond::HotFn` (or equivalent) in dev builds and expose a `refresh_hotpatch` like Bevy's. Emit a `HotPatched` event so tools, UI and agents can react. Use `rerun_on_hot_patch`-style opt-in to re-run Startup/OnEnter systems.
3. **Hot-patch eligibility gate.** After each build, compare (a) reflected schema hashes for components and resources, (b) system parameter signatures and (c) the set of changed crates. Hot-patch only when all three are unchanged apart from the tip crate. Otherwise go to tier 2.
4. **Tier 2: fast restart.**
   - Serialize the world through reflection to RON (same format as scene assets), keyed by stable type paths and field names, not TypeId.
   - Also serialize editor/session state: camera, selection, play/pause and the current schedule tick.
   - Restart the process and deserialize with field-name matching. `#[reflect(default)]` covers new fields, an explicit `#[migrate(from = "old_name")]` covers renames, and dropped data goes to a log or report that the agent can read.
   - Keep the GPU device or window in a separate host process later if restart latency matters (optional).
5. **State hygiene rules.** Enforce with clippy lints or docs:
   - No gameplay state in `static`, `thread_local!` or system-captured closures. Use Resources, and Locals only if you accept that they are reset.
   - No raw pointers or fn pointers in components.
   - Entity references only via `Entity` IDs, remapped on load.
6. **Asset safety.** Mark the session "dirty-schema" after any tier-1 patch that touched reflected types. Block asset saves until a tier-2 restart has validated the layout. This directly avoids UE's Blueprint-corruption failure mode.
7. **AI/MCP surface.**
   - Expose `live.apply` (build + auto tier), `live.status` (last patch, tier chosen, why), `world.snapshot` / `world.restore` (RON) and `live.doctor`.
   - `live.doctor` checks the Windows toolchain: MSVC env and VS dev prompt, path length, dx version, and `codegen-units` advice.
   - Agents get a deterministic, explainable result ("hot-patched 3 fns" vs. "restarted: `Health` gained field `max`; 120 entities migrated").
8. **Don't build on** hot-lib-reloader-style dylib swapping (fragile: no generics, TypeId churn, layout UB) or Live++ (no Rust support). Revisit subsecond's maturity each Dioxus/Bevy release, and keep the patching backend behind a trait so it can be swapped.
9. **Learning-phase note** (per the project's curriculum focus): implement tier 2 (reflect → RON snapshot → restore) first. It is simpler, always correct, teaches reflection and serialization deeply, and is required anyway as tier 1's safety net.

### Gaps
- The Windows reliability of `dx` hotpatching for a non-Dioxus, non-Bevy host has not been verified hands-on. Prototype early on the target machine (Win11 + MSVC).
