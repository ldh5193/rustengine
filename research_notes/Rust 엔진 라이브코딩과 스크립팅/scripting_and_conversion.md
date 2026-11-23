# Script-language rapid development in game engines and converting scripts to native Rust (as of Nov 2026)

Research date: 2026-11-23. Information older than 2025 is labeled. The tool-call budget was limited, so some claims are marked unverified or listed under Gaps.

---

## 1. Roblox Luau and Godot GDScript: language design, performance, native compilation

### Takeaway
Both Luau and GDScript are engine-owned dynamic languages with **optional/gradual static typing**. Neither converts source to C/C++. Luau adds an opt-in **native code generator (bytecode to machine code)** that keeps the same semantics. Godot runs only an interpreter: typing speeds up the VM through typed opcodes, and the maintainers have rejected JIT because of iOS. JIT/AOT is described as "possible future" work with no committed plan.

### Cited Findings
**Luau**
- Roblox has used Lua 5.1 since about 2006 and modified the runtime over time for a "safe, secure sandboxed environment". Luau's goals were better performance and "make it easier to write robust code through a combination of linting and type checking using a gradual type system". It also had to stay backward compatible: "we also could not afford to do major breaking changes to the language" — [luau.org/why](https://luau.org/why)
- The compiler and analysis tools were rewritten from scratch. The compiler is "not single-pass" and uses AST passes. The interpreter reaches "close to LuaJIT interpreter performance while using C as an implementation language". LuaJIT was rejected for its portability and modifiability. Native code generation was added later as an optional component for x64/arm64 — [luau.org/why](https://luau.org/why)
- Native code generation translates Luau to machine code with unchanged behavior. It is opt-in (by default no script is compiled natively), stops at a code-size limit, and type mispredictions add extra checks, so type annotations help. Roblox expected computation-heavy functions to run about 1.5–2.5x faster, with little effect on UI code — [Roblox docs: Native code generation](https://create.roblox.com/docs/luau/native-code-gen); [DevForum preview announcement (2023)](https://devforum.roblox.com/t/luau-native-code-generation-preview-studio-beta/2572587/1)
- Results reported by developers vary. An NES emulator went from about 256 ms to 64 ms per frame, while other scripts saw no gain. Calls across the C/Luau boundary do not get faster — [DevForum thread](https://devforum.roblox.com/t/luau-native-code-generation-preview-studio-beta/2572587?page=4) (anecdotal)
- Luau's **New Type Solver** left beta and is rolling out to all users. The Studio beta toggle is removed on 2026-01-07, the old solver stays available "through 2026", and fixes are still landing in the August 2026 release notes — [DevForum: General Release – Luau's New Type Solver](https://devforum.roblox.com/t/general-release-luau%E2%80%99s-new-type-solver/4084991); [Roblox release notes 2026-08-24](https://create.roblox.com/docs/updates/2026-08-24.md)
- Open-source Luau publishes numbered releases (e.g. 0.705, January 2026) — [Luau releases](https://www.github.com/luau-lang/luau/releases)

**GDScript**
- Static typing in Godot 4 produces "optimized opcodes when operand/argument types are known at compile time". The docs list JIT/AOT as possible future optimizations — [Godot docs: Static typing](https://docs.godotengine.org/en/stable/tutorials/scripting/gdscript/static_typing.html)
- The typed-instructions progress report (Godot 4 dev cycle, older than 2025) found typed code roughly 10–50% faster in synthetic debug-build benchmarks — [Godot blog](https://godotengine.org/article/gdscript-progress-report-typed-instructions)
- Proposal #5217 (transpile GDScript to LuaJIT) was closed as "not planned" on the day it opened (2022). Maintainer Calinou said there are no plans for a JIT because JIT is not allowed on iOS, and performance dropping on one export platform would be a poor experience. YuriSizov said the engine, not the script, does most of the heavy lifting — [godot-proposals #5217](https://github.com/godotengine/godot-proposals/issues/5217)
- Godot's FAQ says C++ via GDExtension "will almost always be faster" than GDScript or C#. The official answer to hot code is "move it to C++", not "compile the script" — [Godot FAQ](https://docs.godotengine.org/en/stable/about/faq.html)
- There is community codegen research on GDScript machine-code backends, but no evidence it was merged — [bagggage blog 01](https://bagggage.github.io/bg-blog/posts/gdscript-dev-01), [02](https://bagggage.github.io/bg-blog/posts/gdscript-dev-02)

### Inferences
- Both mature engines met the speed goal without source conversion. They used (a) a fast interpreter, (b) types as optimization hints, (c) an opt-in native backend over the same bytecode (Luau only), and (d) "write the hot path in the engine's native language" (Godot's GDExtension). This is the strongest signal for our design.
- The iOS ban on JIT matters to us as well. Any "fast script" story must work as AOT or as an interpreter on consoles and iOS.

### Gaps
- I found no official 2026 Godot roadmap item committing to GDScript AOT. Status: "possible future".
- Did not verify whether Luau codegen is usable standalone outside Roblox in late 2026 (mlua exposes a `luau-jit` feature, see §2).

---

## 2. Embeddable scripting options for Rust (comparison)

### Takeaway
**mlua with Luau** is the most production-ready, best-sandboxed, most AI-familiar option for Rust in 2026. It is actively maintained (0.12.3 released 2026-11-22), supports Luau's sandbox and its JIT backend, and has async and serde support. Rhai is the safest pure-Rust option but slow and niche. Rune appears stalled. WASM components (wasmtime) are now practical for "any language" plugins since WASI 0.3. **Rust hot patching (subsecond) is in Bevy core since 0.17** and gives "Rust as the script language" for development.

### Cited Findings
- **mlua 0.12.3 (2026-11-22)** supports Lua 5.5/5.4/5.3/5.2/5.1, LuaJIT, and Luau. Features include `luau-jit` (Luau codegen backend), `Lua::sandbox` (Luau only), `async` via coroutines, and `serde` conversion. Caveat: the crate "contains a large amount of unsafe code", gives no full safety guarantee, and the authors say bugs likely remain — [docs.rs mlua](https://docs.rs/crate/mlua/latest)
- **script-bench-rs** (by mlua's author) benchmarks evaluation plus Rust interop ("Sort Rust objects"). The latest environment lists boa 0.22, koto 0.16.1, mlua 0.12.2 (Lua 5.5 and Luau), rhai 1.26.1, roto 0.12, rquickjs 0.14, wasmi 2.0, and wasmtime 49.0.2. The numbers are only in an image I could not read. Rune is no longer in the benchmarked list — [script-bench-rs](https://github.com/khvzak/script-bench-rs)
- An older snapshot of the same benchmark tested mlua 0.10.2, rhai 1.20.0, and rune 0.13.4 — [ecosyste.ms summary](https://awesome.ecosyste.ms/projects/github.com%2Fkhvzak%2Fscript-bench-rs)
- **Rhai**'s own guidance: "All the core functionalities should be written in Rust, with Rhai being the dynamic control layer." It positions itself as glue, not a compute language — [Rhai book: benchmarks](https://rhai.rs/book/about/benchmarks.html)
- **Rune**: crates.io shows 0.13.4, last updated 2024-07-23. I found no 2026 release — [rust-digger](https://rust-digger.code-maven.com/crates/rune) (may be a stale mirror; treat as a lower bound)
- A 2026 secondary blog says the three engines "are not interchangeable". It recommends Rhai for tightly controlled embedding and mlua when users know Lua, and says to benchmark Rune's hot path — [pistack.xyz, 2026-11-05](https://www.pistack.xyz/posts/2026-11-05-rust-embedded-scripting-rhai-rune-mlua/) (secondary, unverified)
- A pure-Rust Luau implementation with JIT and WASM ("ulua") was announced on the Rust users forum — [users.rust-lang.org](https://users.rust-lang.org/t/ulua-pure-rust-implementation-of-the-luau-language-with-jit-and-webassembly/142724) (not evaluated; maturity unknown)
- **WASM / component model**: WASI 0.3.0 was released 2026-06-11. Async is now part of the Component Model (`stream<T>`, `future<T>`, `async func`). Wasmtime 46 turns component-model async on by default — [wasi.dev P3](https://wasi.dev/releases/wasi-p3); [Bytecode Alliance: WASI 0.3](https://bytecodealliance.org/articles/WASI-0.3); [migration guide](https://component-model.bytecodealliance.org/design/migrating-to-p3.html). One source says February 2026 instead; this was probably a release candidate — [byteiota](https://byteiota.com/wasi-0-3-async-webassembly-components/)
- The Rust project has a 2026 project goal for first-class Wasm components — [Rust project goals 2026](https://rust-lang.github.io/rust-project-goals/2026/wasm-components.html)
- **Rust hot patching**: Bevy 0.17 added "Hot Patching Systems in a Running App" through Dioxus `subsecond`, behind the `hotpatching` feature and the `dx serve --hot-patch` command. Limits: binary crate only, no Wasm, systems whose **parameters change are not hot reloaded**, and it may be sensitive to rust/linker configuration — [Bevy 0.17 release notes](https://bevy.org/news/bevy-0-17/)
- With dylib-reload approaches (hot-lib-reloader, dexterous_developer), changing the crate that defines components can change TypeIds, so queries silently return empty results — [summarized from search results on hot-reload guides](https://vleue.github.io/bevy_workshop-eurorust-2025/0-intro/hot-patching.html) (secondary)
- **AI-agent familiarity**: in MultiPL-E style studies, Code Llama 13B passed 44.5% of tasks in Python, 32.6% in Lua, and 15.2% in Racket. The gap is "more limited for Julia and Lua" and strong for R and Racket — [Enhancing Code Generation for Low-Resource Languages (arXiv 2501.19085)](https://arxiv.org/html/2501.19085v1). Fine-tuning can bring Lua to Python-level performance — [MultiPL-T (arXiv 2308.09895)](https://arxiv.org/pdf/2308.09895). These are older models (2023–2025); frontier 2026 models are likely better across the board, but the relative ordering probably holds.

Summary comparison (synthesized; cells without a citation are my assessment):

| Option | Perf | Static types | Sandbox | Debugger | Maturity 2026 | LLM familiarity |
|---|---|---|---|---|---|---|
| mlua + Luau | Fast interpreter + opt-in JIT/codegen | Gradual (new solver GA) | Built-in Luau sandbox | Luau LSP / Roblox tooling; DAP outside Roblox is limited | High, active (0.12.3, Nov 2026) | High (Lua is widely known; Luau is a superset of Lua 5.1) |
| mlua + LuaJIT | Fastest Lua where JIT is allowed | None | Manual | Various | High; JIT banned on iOS/consoles | High |
| Rhai | Slow (AST walker), "control layer" | Dynamic | Strong (pure safe Rust, no FS by default) | Basic debugger API | Stable 1.x | Low (niche) |
| Rune | Unknown; benchmark yourself | Dynamic | Moderate | Minimal | Stagnant (no 2026 release found) | Very low |
| WASM (wasmtime) components | Near-native (Cranelift) | Per source language | Strong (capabilities) | Weak in-engine | High runtime; WASI 0.3 June 2026 | Depends on source language (Rust/TS/C all fine) |
| Rust + subsecond hot patch | Native | Full | None | Native debugger | In Bevy 0.17+ (experimental) | Very high |
| koto / piccolo / Dyon | Varies | Dynamic | Varies | Minimal | Niche/hobby | Very low |

### Inferences
- For "human + AI writes gameplay quickly", Luau is the best balance: it is close to Lua (strong LLM priors), has optional types that give AI agents feedback, ships a real sandbox, and is maintained by a company with billions of script-hours in production.
- Rhai and Rune fail the AI-familiarity test and buy little over Luau except "pure Rust".
- Rust hot patching narrows the iteration-speed gap a great deal. The remaining gaps are changed system signatures, new components, and struct-layout changes.

### Gaps
- Exact script-bench-rs numbers (shown only as an image).
- Status of piccolo, koto, and Dyon in 2026: not researched in depth.
- Quality of a Luau debugger (DAP) outside Roblox Studio: not verified.

---

## 3. bevy_mod_scripting and other ECS–script bridges

### Takeaway
bevy_mod_scripting (BMS) is the reference design for our needs. It bridges **through `bevy_reflect`**: any `Reflect` type is exposed to all supported languages from one binding definition, Bevy bindings are code-generated per release, and scripts can register dynamic systems and components. It still calls itself "work in progress", tracks Bevy closely (0.22+ for Bevy 0.20), and pins Bevy patch versions.

### Cited Findings
- Supported languages: Lua 5.1–5.4, LuaJIT, LuaJIT52, Luau, and Rune. Rhai is no longer in the support table — [BMS README](https://github.com/makspll/bevy_mod_scripting)
- "Attach bindings to ANY reflect implementing types including foreign types". Globals and bindings are defined once and translated to every language. Core Bevy bindings are auto-generated for each Bevy release. Scripts can register dynamic systems and components that run in parallel with Rust systems. Event hooks include `on_init` and `on_update`. Hot loading is supported — [BMS README](https://github.com/makspll/bevy_mod_scripting)
- Maturity: "a work in progress and not yet optimized or complete". Significant API changes are expected. Platforms: Windows, Linux, macOS, Android. iOS is limited to Lua 5.4, Luau, and Rune. **WASM is not supported** — [BMS README](https://github.com/makspll/bevy_mod_scripting)
- Versions: 0.19.0 came out around January 2026 ([docs.rs build](https://docs.rs/crate/bevy_mod_scripting/0.19.0/builds/2856894), [lib.rs asset crate](https://lib.rs/crates/bevy_mod_scripting_asset)). The README now lists 0.22.0+ for Bevy 0.20 ([README](https://github.com/makspll/bevy_mod_scripting)). Bevy 0.20 was announced in about October 2026 ([Bevy 0.20 news](https://bevy.org/news/bevy-0-20/)). Each release pins the Bevy patch version because bindings are generated per release.
- Bevy 0.15 release notes for BMS describe the reflection-based redesign — [BMS 0.15 release notes](https://makspll.github.io/bevy_mod_scripting/ReleaseNotes/0.15.0.html) (not read in detail)

### Inferences
- BMS shows that the engine's **reflection registry is the scripting ABI**. Our engine already plans a reflection type registry, so scripting can be a layer on top of it rather than a parallel binding system. This is the same idea as UE's UPROPERTY/UFUNCTION reflection feeding Blueprint.
- The weak points of BMS also apply to us. Dynamic reflection-based access is much slower than a typed query (each field access goes through reflection plus a script value conversion). Bindings must be regenerated whenever the engine API changes.
- Because scripts use the same component types (reflected Rust structs) and the same system/query concepts, a script system maps nearly one-to-one onto a Rust system. That is what makes "manual port" or "semi-automatic port" realistic (see §5).

### Gaps
- Did not get per-operation overhead numbers for BMS reflection access (results are on bencher.dev and were not read).
- Did not survey other ECS bridges (e.g. Flecs script, Unity DOTS with no scripting) in depth.

---

## 4. Precedents for converting scripts to native code

### Takeaway
Source or IR conversion **succeeds when the input is statically typed and the semantics are closed**: IL2CPP (C# IL), Static TypeScript (a deliberately restricted TS subset), and Haxe (statically typed, designed for multi-target output). It **fails or gets abandoned when the input is dynamic, or when the dev and ship paths diverge**: Blueprint nativization (deprecated in UE5) and HipHop PHP→C++ (replaced by HHVM JIT so that one engine runs in dev and prod). Luau and GDScript chose "same semantics, faster backend" over conversion.

### Cited Findings
**Unity IL2CPP (success, with restrictions)**
- An AOT backend that has to deal with: generic instantiations reached only through reflection or serialization (may be missing at runtime, so a dummy reference method is needed), no `System.Reflection.Emit`, no `dynamic` keyword, exception-filter ordering that differs from JIT, and code stripped when the compiler cannot see reflection use — [Unity 6 manual: IL2CPP limitations](https://docs.unity.com/en-us/engine/6000.3/manual/programming-environment/scripting-backends/il2cpp/scripting-restrictions)
- Reference-type generics share one implementation. Fully shared value-type generic code is slower because it cannot know the type's size — [same source](https://docs.unity.com/en-us/engine/6000.3/manual/programming-environment/scripting-backends/il2cpp/scripting-restrictions)

**Unreal Blueprint nativization (removed)**
- Deprecated in 5.0: the setting is "no longer supported" and will "eventually be removed". Epic gave no detailed public rationale. Forum users report crashes, behavior problems, and that it was "almost never useful in complex, real games" — [Epic forum: Why was Blueprint Nativization removed?](https://forums.unrealengine.com/t/why-was-blueprint-nativization-removed-no-code-preaching/232490) (community claims, not official)

**HipHop for PHP (HPHPc, abandoned)**
- HPHPc was a static AOT PHP→C++ compiler. It needed long builds, could not support `eval()` or `create_function()`, and Facebook used a different tool in development (hphpi) than in production (hphpc). HHVM (a JIT) unified dev and prod, was tuned until it ran about 10% faster than hphpc, and HPHPc was retired in about February 2013 (sources differ: Feb vs Q1 vs mid-2013) — [Wikipedia: HipHop for PHP](https://en.wikipedia.org/wiki/HipHop_for_PHP); [Facebook Engineering 2012](https://engineering.fb.com/2012/11/29/open-source/speeding-up-php-based-development-with-hiphop-vm/); [HHVM blog](https://hhvm.com/blog/575/joining-retirement-testing-and-bankruptcy) (historical, 2011–2013)

**Static TypeScript / MakeCode (success via a restricted language)**
- STS is a TypeScript subset compiled in the browser to ARM Thumb machine code. It is "best thought of as a C#/Java/C++ subset of TypeScript where all types are known at compile time". It uses a mark-and-sweep GC, and the authors do not intend to support all of TypeScript. It is used in all seven MakeCode editors, and Static Python is converted to STS — [MSR paper (2019)](https://www.microsoft.com/en-us/research/publication/static-typescript/); [MakeCode languages](https://makecode.com/language); [InfoQ coverage](https://www.infoq.com/news/2019/09/static-typescript-msft-paper/)

**Haxe (success: language designed for multiple targets)**
- Shiro Games ships Northgard, Dune: Spice Wars, and Wartales on HashLink. HashLink/C is the native path for Switch, PS4, and Xbox One. Heaps also powers Dead Cells — [Haxe blog: Shiro Games stack](https://haxe.org/blog/shirogames-stack/); [hashlink.haxe.org](https://hashlink.haxe.org/)
- Here the same language runs as VM bytecode in development and compiles to C for shipping. That is the "dev = interpreted, ship = native" model working in production. The important difference is that Haxe is statically typed and designed for both targets from the start.

**GDScript AOT / Luau codegen**
- See §1. GDScript→LuaJIT was rejected (iOS JIT ban, low value). Luau codegen compiles bytecode, not source, and keeps identical semantics.

### Inferences (what makes conversion succeed or fail)
1. **Static types are necessary.** IL2CPP, STS, and Haxe all start from fully typed code. Dynamic inputs (PHP, Blueprint's reflection-heavy graphs) failed or needed a runtime anyway.
2. **The semantic gap must be closed by restriction, not by emulation.** STS cut TypeScript down. IL2CPP refuses `dynamic` and `Reflection.Emit`. Converting Lua-style tables, metatables, coroutines, and GC'd closures into idiomatic Rust with ownership is a much bigger gap than C#→C++. The output would either be non-idiomatic (everything `Rc<RefCell<Value>>`, no faster than a good VM) or would require users to write in a restricted subset.
3. **Two code paths cause divergence bugs.** HHVM's main lesson was to run one engine in development and production. Blueprint nativization's reported crashes and behavior differences point the same way. A script→Rust converter means QA has to test the shipped (converted) path, so the fast-iteration benefit only holds for the dev build.
4. **GC vs ownership.** IL2CPP keeps a GC (Boehm/incremental) in the C++ output, and STS keeps mark-and-sweep. Neither converts to manual or ownership memory management. A Lua→Rust converter would likewise need a GC'd runtime in Rust, so "converted to Rust" would really mean "Rust code calling a script runtime library".
5. **Most gains come from the engine, not the script.** Godot maintainers say so explicitly, and Luau codegen does not speed up calls across the native boundary.

### Gaps
- Epic never published an official technical post-mortem for nativization. The reasons above are community reports.
- Did not research AssemblyScript in depth (TS-like syntax compiled to Wasm; it is another "restricted typed subset" case).
- I found no precedent of a Lua→Rust or GDScript→C++ converter used in a shipped commercial game.

---

## 5. Alternatives that meet the goal without a general converter

### Takeaway
Several designs give "fast iteration in development, native speed when shipping" without a general script→Rust converter:
(A) Rust everywhere with subsecond hot patching, plus Luau only for content and mod-level logic.
(B) A script API that mirrors the Rust ECS API exactly, so porting is mechanical and can be AI-assisted.
(C) Luau codegen for "faster script", not "converted script".
(D) A restricted, statically typed script subset designed to lower to Rust (like STS or Haxe). This is the only route to true automatic conversion, at the cost of building a language.
(E) WASM components compiled from Rust, which hot reload in development and are compiled natively for release.

### Cited Findings
- Bevy 0.17+ hot-patches system bodies in a running app. Changed parameters are not supported — [Bevy 0.17](https://bevy.org/news/bevy-0-17/)
- Godot's official advice for hot code is GDExtension C++, i.e. a manual rewrite of hot paths — [Godot FAQ](https://docs.godotengine.org/en/stable/about/faq.html)
- Rhai's design principle is that core functionality lives in Rust and the script is a control layer — [Rhai book](https://rhai.rs/book/about/benchmarks.html)
- Haxe and HashLink: the same source runs as a VM in development and as C when shipped — [Shiro Games stack](https://haxe.org/blog/shirogames-stack/)
- STS: a typed subset compiles to native code — [MSR](https://www.microsoft.com/en-us/research/publication/static-typescript/)
- WASM components, WASI 0.3, and async in the component model (2026) — [Bytecode Alliance](https://bytecodealliance.org/articles/WASI-0.3)
- BMS: scripts register systems and components through reflection that mirrors Bevy types — [BMS](https://github.com/makspll/bevy_mod_scripting)

### Inferences
- **Option B, "mirror API + mechanical port", is the most realistic version of the user's wish.** If a Luau system is written as `system("move", {Query(Transform, Velocity)}, function(q, dt) for e, t, v in q do t.translation += v.linvel*dt end end)` and the Rust counterpart is `fn r#move(mut q: Query<(&mut Transform, &Velocity)>, time: Res<Time>)`, the mapping is nearly line-for-line. An LLM agent can do the port reliably, and a typed Luau annotation (`Query<Transform, Velocity>`) gives it the type information. A tool can also generate the Rust skeleton (signature, query types) from the script's declared system metadata, leaving only the body to port. This is "assisted conversion", not a compiler.
- **Option D, true automatic conversion**, needs a restricted script language: static types, no metatables or dynamic tables, value types matching ECS components, no closures capturing mutable GC state. At that point it is essentially "Rust with nicer syntax", and its development cost competes with simply using Rust plus hot patching.
- **Option E** is attractive for mods and sandboxing (any language, capability security). It does not remove the dev/ship split, because the release build would still be a different compilation of the same Rust code. It is also not supported in BMS (no WASM).

### Gaps
- Did not find any published equivalence-testing approach (differential testing of script vs Rust port) used in a game engine. This should be designed internally.

---

## 6. Recommendations for our engine (honest feasibility assessment)

### Takeaway
**Do not build a general script→Rust converter.** Every precedent says it works only for statically typed, restricted inputs (IL2CPP, STS, Haxe) and fails for dynamic scripting languages or when dev and ship paths diverge (HPHPc, Blueprint nativization). Instead:
1. Use **Rust with subsecond hot patching** as the primary gameplay language.
2. Embed **Luau via mlua** as the rapid-iteration, sandboxed scripting layer, bridged through our **reflection type registry** (BMS-style).
3. Make the **script ECS API a 1:1 mirror of the Rust ECS API**, so that "shipping as Rust" means an AI-assisted, test-verified port of the systems that matter, not an automatic compiler.
4. Ship remaining scripts as Luau, with codegen where the platform allows and the interpreter on iOS/consoles.

### Cited Findings
- Conversion successes all rely on static types or restricted subsets — [IL2CPP limitations](https://docs.unity.com/en-us/engine/6000.3/manual/programming-environment/scripting-backends/il2cpp/scripting-restrictions); [Static TypeScript](https://www.microsoft.com/en-us/research/publication/static-typescript/); [Haxe/Shiro](https://haxe.org/blog/shirogames-stack/)
- Conversion failures — [HipHop for PHP](https://en.wikipedia.org/wiki/HipHop_for_PHP); [Blueprint nativization thread](https://forums.unrealengine.com/t/why-was-blueprint-nativization-removed-no-code-preaching/232490)
- Luau: gradual typing, sandbox, codegen, actively developed — [luau.org/why](https://luau.org/why); [native codegen docs](https://create.roblox.com/docs/luau/native-code-gen); [new type solver GA](https://devforum.roblox.com/t/general-release-luau%E2%80%99s-new-type-solver/4084991)
- mlua supports Luau, its sandbox, and its JIT, and is maintained as of Nov 2026 — [docs.rs mlua](https://docs.rs/crate/mlua/latest)
- Reflection-based script bridge precedent — [bevy_mod_scripting](https://github.com/makspll/bevy_mod_scripting)
- Rust hot patching in Bevy, and its limits — [Bevy 0.17](https://bevy.org/news/bevy-0-17/)
- LLMs handle Lua relatively well compared to niche languages — [arXiv 2501.19085](https://arxiv.org/html/2501.19085v1)
- iOS forbids JIT, so the shipping path must be AOT or interpreter — [godot-proposals #5217](https://github.com/godotengine/godot-proposals/issues/5217)

### Inferences (concrete recommendations)
1. **Primary path: Rust + hot patching.** Adopt or mirror Bevy's subsecond integration. It covers most "edit logic, see it now" needs with zero conversion risk. Workflows should handle its limit (changed system parameters need a restart).
2. **Scripting layer: Luau through mlua.**
   - Why Luau: strong LLM familiarity (Lua), gradual types that give AI agents type errors as feedback, a built-in sandbox (needed for mods and for running untrusted AI-generated code), native codegen, and long-term maintenance by Roblox.
   - Rhai and Rune: rejected (low AI familiarity, performance, Rune stagnation). WASM components: defer, and consider later for mods or plugins in other languages.
3. **Bridge through the reflection registry, not hand-written bindings.** Expose components, resources, events, and queries through the same type registry that serializes RON assets. One source of truth then serves editor, assets, scripts, and AI agents. Auto-generate Luau type definition files (`.d.luau`) from the registry so scripts are type-checked and AI agents get API autocompletion and docs. (BMS does the equivalent per Bevy release.)
4. **Design the script API as a mirror of the Rust API.**
   - Same names (`Query`, `Res`, `Commands`, `EventReader`).
   - Systems declared with explicit parameter lists in Luau (typed). Scheduling is declared the same way as in Rust.
   - Components are defined in Rust (or in RON schemas) and only used from scripts. Script-defined components are allowed for prototyping but flagged as "must be promoted to Rust before ship" if hot.
5. **"Ship as Rust" = assisted port, not a compiler. Feasibility:**
   - Automatic Luau→idiomatic Rust conversion for arbitrary scripts: **not feasible** at reasonable cost. Dynamic tables, metatables, closures, coroutines, and GC semantics have no idiomatic ownership mapping. The output would embed a runtime and not be faster than Luau codegen. You would also have two code paths with divergence bugs (the HPHPc and nativization lesson).
   - Automatic conversion of a **restricted, fully typed Luau subset** (systems over component queries, numeric math, no metatables or captured mutable upvalues, no `any`): **technically feasible**, similar to STS. It costs a typed IR, a lowering to Rust, and a differential test harness. Treat it as a research or late-phase project only if profiling shows many hot script systems.
   - **Recommended now:** a tool that generates the Rust system skeleton (signature and query types from the declared typed parameters), and an AI agent that ports the body. A **differential test** then runs the script system and the Rust system on the same recorded world snapshot (RON) and compares the resulting component state. The ECS-mirror API plus RON world snapshots make this cheap.
6. **Shipping without porting is the default.** Most gameplay scripts are not hot (the Godot maintainer argument). Ship them as precompiled Luau bytecode, with codegen on platforms that allow it, and port only what profiling flags.
7. **For learning (per the user's CURRICULUM)**, order the work as: reflection registry → RON → mlua with Luau, exposing one component → script-declared systems → hot reload → Rust hot patching → port tool. Each step is self-contained.

UE analogy for the user: think of Luau as Blueprint, the reflection registry as UHT/UPROPERTY, and the "assisted port" as what UE developers already do by hand, moving hot Blueprint logic into C++. The difference is that the API mirror and AI assistance make that move mechanical. Blueprint nativization, the automatic version, is exactly what Epic gave up on.

### Gaps
- No measured performance numbers for mlua/Luau vs native Rust ECS iteration in a reflection-based bridge. We need our own microbenchmark (e.g. 10k entities updating Transform via script vs a Rust system).
- Luau debugger support outside Roblox (VS Code DAP) is unverified and is a risk for the human-dev experience.
- Whether Luau codegen through mlua's `luau-jit` is allowed and stable on consoles (it is an executable-memory JIT, not offline AOT) is unverified. Assume the interpreter on locked platforms.
