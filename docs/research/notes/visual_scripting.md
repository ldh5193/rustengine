# Node-based Visual Scripting in Game Engines: Successes, Failures, Lessons (as of Nov 2026)

Research date: 2026-11-23. About 18 tool calls. Statements marked **[background]** come from the researcher's prior knowledge and were not re-verified against a source in this session. The report writer should treat them as unverified or move them to Gaps.

---

## 1. Unreal Blueprint: execution model, performance, nativization removal, binary assets, Epic's positioning (incl. Verse / UE6)

### Takeaway
Blueprint is the most commercially successful general-purpose gameplay visual script. It compiles graphs to bytecode that a VM interprets, and every node is a thunk call into native C++. Its overhead is real but usually dominated by engine cost. Nativization (BP to C++ transpilation) was quietly removed in UE 5.0 with no official rationale. The biggest news of 2026: Epic announced on 2026-11-03 that **UE6 will remove Blueprints, Actors and the C++ Gameplay Framework** in favor of Verse (a text language) plus Scene Graph (entity/component). It will offer AI-assisted BP-to-Verse conversion and build through MCP/Python.

### Cited Findings
- **Nativization removal**: engine source marks it removed in 5.0: `UE_DEPRECATED(5.0, "Blueprint Nativization has been removed as a supported feature...")`. No official Epic explanation was found. Forum explanations (hard to maintain, broke on complex blueprints, BP VM optimized instead) are community speculation. — [UE forum thread "Why was Blueprint Nativization removed?"](https://forums.unrealengine.com/t/why-was-blueprint-nativization-removed-no-code-preaching/232490)
- A forum reply notes nativization "will only save you the cost of the Blueprint VM", but it doesn't fix poorly structured graphs. — [UE forum: C++ to Blueprint vs C++ performance](https://forums.unrealengine.com/t/c-to-blueprint-vs-c-performance/148164)
- **Performance**: the widely repeated rule of thumb is that Blueprint is about 10x slower than C++, "approximately the speed of UnrealScript in UE3". This is community-sourced, not an Epic document. — [UE forum: Blueprint vs C++ performance](https://forums.unrealengine.com/t/blueprint-vs-c-performance/3398)
- A UE 4.12.5 benchmark (400 to 2400 actors) found Blueprint 10-40% slower in editor. In packaged builds the gap largely vanished (156 fps C++ vs 157 fps BP at 400 actors) because the game thread and engine work dominated. (Older, UE4-era data.) — [UE forum: C++ and Blueprints speed comparison](https://forums.unrealengine.com/t/c-and-blueprints-speed-comparison/93065)
- A community deep-dive describes the BP VM evaluating a node by invoking the wrapped C++ function. Per-call dispatch overhead is roughly uniform across nodes, so cost scales with node count (e.g. math in tight loops), not with node "weight". — [intaxwashere: Blueprint performance](https://intaxwashere.github.io/blueprint-performance)
- **UE6 / Verse (June 2026, State of Unreal)**: "UE5 plus UEFN equals UE6". UE6 is built on Verse and distributed software transactional memory, paired with the new Scene Graph framework. Actors/Blueprints were then said to remain in early UE6 and be "eventually" deprecated. Early Access is targeted for end-2027, with full release 12-18 months later. Epic is adding MCP integrations for tools like Claude and Gemini. — [80.lv, 2026-06-19](https://80.lv/articles/state-of-unreal-ue6-reactions-hype-skepticism-and-what-it-means-for-game-devs); [GamesBeat](https://gamesbeat.com/unreal-engine-6-will-combine-ue5-and-uefn-into-a-unified-engine-state-of-unreal/)
- **UE6 hardening (Nov 2026, Unreal Fest Tokyo)**: Tim Sweeney announced that Blueprints, Actors and the C++ Gameplay Framework are marked "Remove" (not deprecated) from UE6 Early Access. Game logic moves to Verse, and C++ stays in lower layers (rendering, physics). Sweeney called it a "painful change". Epic will offer **AI-assisted tools to convert Blueprints and C++ gameplay code to Verse**, format undecided. Fortnite is migrating thousands of Blueprints to Verse. Building via MCP and Python is listed among the additions. Sweeney: leading models "saw little Verse organically during training, but that will change by January." — [Inven Global](https://www.invenglobal.com/articles/28098/epic-games-will-remove-blueprints-and-actors-from-unreal-engine-6). This is a single trade-press source; it is corroborated by the [UE forum thread "They want to remove Blueprint in UE6"](https://forums.unrealengine.com/t/they-want-to-remove-blueprint-in-ue6/2729352). Forum users there ask for a *visual* front-end for Verse.
- **AI agents and Blueprints**: third-party MCP plugins exist. "Jutsu Unreal MCP" (Fab) gives agents assets "as compact text" to read/edit like source code (UE 5.5-5.8). "Blueprint Forge" edits node-by-node. "MCPBlueprint" exposes BP inspection/editing over a local HTTP endpoint. These are unverified listing claims. — [Fab listing (Jutsu)](https://www.fab.com/listings/98a763fb-85bd-43f1-a8f5-aee7bd2d39a1); [MCPBlueprint forum post](https://forums.unrealengine.com/t/mengzhishanghun-mcpblueprint/2747538)
- **[background]** Execution model: FKismetCompilerContext compiles each graph. It creates per-function FKismetFunctionContext, expands macro and K2 nodes, linearizes exec flow into statements, and emits Kismet bytecode (EX_* opcodes) into UFunction::Script. The VM (ScriptCore.cpp, `ProcessEvent`/`ProcessInternal`) interprets it. Each native call goes through `execXxx` thunks generated by UHT. Data pins become local/temporary properties in the function's frame. Event graphs compile into a single "ubergraph" function with jump-target entry points, which is how latent nodes (Delay) resume. The official doc page ([Blueprint Compiler Overview](https://dev.epicgames.com/documentation/en-us/unreal-engine/blueprint-compiler-overview)) could not be fetched; it returned only a TOC.
- **[background]** Binary assets: Blueprints are `.uasset` binary packages and cannot be diffed or merged with standard tools. Unreal ships an in-editor visual Blueprint Diff tool but no merge, so teams rely on exclusive checkout (Perforce locking). Copy/paste of nodes produces a T3D-like text (`Begin Object Class=/Script/BlueprintGraph.K2Node_CallFunction ...`), but that text is a clipboard format, not the storage format.

### Inferences
- Nativization's removal shows that **transpiling arbitrary visual graphs to native code is a maintenance trap**. The transpiler must reproduce every VM semantic (latent actions, ubergraph state, reflection-based property access, hot-reload identity), and the generated code is a second implementation that drifts. Epic chose to keep the VM and push hot paths to hand-written C++. Then, in UE6, it is replacing the visual language with a text language.
- Epic's UE6 decision is the strongest 2026 data point: the leading visual-scripting vendor is moving gameplay to text (Verse). The stated reasons are productivity and portability, and the AI/MCP tooling and AI-driven conversion are explicitly part of the plan. This suggests that "text as source of truth, AI as transformation tool" is where the industry is heading.
- The performance lesson: the VM cost matters less than *node granularity*. Coarse nodes that call engine code are cheap; fine-grained math/loops in-graph are expensive.

### Gaps
- No official Epic statement on why nativization was removed.
- No authoritative per-node cost figure from Epic. The 10x figure is folklore.
- Whether UE6 will get any visual front-end for Verse is unannounced. The BP-to-Verse conversion format is "undecided".

---

## 2. Godot VisualScript: removal and replacement

### Takeaway
Godot removed VisualScript in 4.0 (announced 2022-08-23) because almost nobody used it: 0.5% of more than 5,000 poll respondents used it as their main language. It also offered no advantage over the easy-to-learn GDScript, lacked high-level building blocks, and was never documented. The community plugin **Orchestrator** filled the gap and is still maintained in 2026.

### Cited Findings
- Reasons: "never gained traction and the path to improve it was never clear". GDScript was easy enough. Missing high-level components meant VisualScript offered little on its own. Official docs never included VisualScript examples. "The approach we took to visual scripting was simply not the right one." — [Godot blog, 2022-08-23](https://godotengine.org/article/godot-4-will-discontinue-visual-scripting/)
- Usage: a poll of more than 5,000 respondents found "only 0.5% of the user base has used VisualScript as their main engine language." — same source
- Code moved to a separate repo and could become a GDExtension if volunteers maintain it. Contributors floated GDevelop/GameMaker-style (event-sheet) alternatives. — same source
- **Orchestrator** (originally by Vahera, now CraterCrash Studios, Apache-2.0): node-based "OScript" attached to any node, interoperable with GDScript/C#. The asset library lists 2.4.3.stable for Godot 4.6, dated 2026-09-01. A store page shows a v2.5 changelog dated 2026-07-04, and the sources conflict on the newest version. — [Godot Asset Library](https://godotengine.org/asset-library/asset/3209); [GitHub CraterCrash/godot-orchestrator](https://github.com/CraterCrash/godot-orchestrator); [Godot forum](https://forum.godotengine.org/t/orchestrator-a-visual-scripting-godot-plugin/56630)
- **[background]** Godot's VisualScript was a thin 1:1 visual mapping of the GDScript API (one node per method call) and was stored as text `.vs` resources. So even a diffable text format did not save it; the problem was low-level granularity and no value over the text language.

### Inferences
- A visual language that just mirrors a text API at the same granularity is strictly worse than the text API for anyone who can type. Visual scripting needs **higher-level, domain-specific nodes** to justify itself.
- A demand of 0.5% is a useful prior for "general-purpose VS in an engine with a friendly scripting language".

### Gaps
- No Orchestrator usage numbers (downloads/active users) were found.

---

## 3. Unity Visual Scripting (formerly Bolt)

### Takeaway
Unity bought Bolt in May 2020, made it free in July 2020, and has built it into the editor since 2021.1. It is reflection-based and boxing-heavy, and community measurements put it roughly 5-10x slower than C#. Bolt 2, which generated C#, was cancelled. By 2026 Unity VS is effectively in maintenance mode: no feature work is planned, and investment has shifted to **Graph Toolkit**, a framework for building custom graph tools that is a built-in module since Unity 6.4.

### Cited Findings
- Acquisition: Unity acquired the Bolt plugin (not Ludiq) for an undisclosed fee in early May 2020. — [Game Developer](https://gamedeveloper.com/business/unity-has-acquired-visual-scripting-solution-bolt). In July 2020 it became free on all plans. — [Unity blog](https://blog.unity.com/en/news/bolt-visual-scripting-is-now-included-in-all-unity-plans); [gamefromscratch](https://gamefromscratch.com/unity-make-bolt-visual-scripting-solution-free/)
- Performance: forum posts say Bolt is "5-10x slower than C# because it runs mostly using reflection", and one test measured about 5-6x slower (better in builds). The runtime holds variables in dictionaries, causing heavy boxing. These are anecdotal figures. — [Unity Discussions: Performance troubles UVS vs Blueprints vs C#](https://discussions.unity.com/t/performance-troubles-unity-visual-scripting-compared-with-unreal-blueprints-and-direct-c/883750); [Bolt & C# performance question](https://discussions.unity.com/t/bolt-c-performance-question/837581)
- Bolt 2 generated C# "nearly indistinguishable from hand written C#" but was cancelled after the acquisition. Codegen also couldn't support DLC graphs because builds can't compile C#. — [Unity Discussions: [BOLT] perf](https://discussions.unity.com/t/bolt-perf/936802)
- Status 2026: in a Feb-Mar 2026 thread users describe UVS as in "maintenance mode". They relay the PM's last word as "no plan to work on UVS features" and say resources are invested in Graph Toolkit. No Unity staff posted in the visible thread. — [Unity Discussions, 2026](https://discussions.unity.com/t/will-unity-visual-scripting-receive-any-major-updates-in-the-future/1710695). A Unity representative (date unconfirmed) said: "We don't have any current plans to iterate on Visual Scripting but are always considering what is next, especially for efforts in 2026." — via search summary of [Graph Toolkit threads](https://discussions.unity.com/t/unity-graph-toolkit-update-q1-2025/1614727)
- Graph Toolkit: experimental in 6.2 and a module since 6.4. It is "a front-end framework for building custom graph tools"; it "supports compilation to runtime models, [but] doesn't include runtime execution backends". — [Unity 6.4 manual: GTK](https://docs.unity3d.com/Manual/gtk/gtk-index.html); [GTK experimental in 6.2](https://discussions.unity.com/t/unity-s-graph-toolkit-experimental-available-today-in-unity-6-2/1664909); [GTK update in 6.5 alpha](https://discussions.unity.com/t/graph-toolkit-update-in-unity-6-5-alpha/1712169/1)
- Official roadmap still lists Visual Scripting under gameplay tools. A 2025 roadmap item adds VS nodes to Muse Behavior. — [Unity roadmap: gameplay](https://unity.com/roadmap/unity-platform/gameplay)
- Version control: Unity's VS docs have a version-control page about which generated files to ignore. A reported bug had a script graph `.asset` sometimes not saving to disk (VS 1.6.1). — [UVS version control docs](https://docs.unity3d.com/Packages/com.unity.visualscripting@1.9/manual/vs-version-control.html); [forum bug](https://discussions.unity.com/t/graph-asset-doesnt-always-save-to-disk/877212). UnityYAMLMerge doesn't merge `.asset` files by default. — [Unity Smart Merge docs](https://docs.unity.com/en-us/engine/current/manual/get-started/project-configuration/version-control/smart-merge)
- **[background]** UVS graphs are stored as a JSON string embedded inside a YAML `.asset` (a serialized blob field). The file is technically text, but in practice it is one huge line, so diffs and merges are useless.

### Inferences
- Unity's trajectory (generic VS kept on life support, investment moved to a *toolkit for domain-specific graphs*) matches the thesis that domain-specific graphs win.
- "Text" storage is not enough: one long JSON line embedded in YAML is no more mergeable than binary. Stable IDs, one item per line and sorted keys matter.
- A reflection-plus-boxing interpreter is the worst-case runtime. A typed, pre-resolved bytecode or closure compilation avoids it.

### Gaps
- No official Unity performance benchmark for UVS. No official deprecation statement either way for Unity 7.

---

## 4. Domain-specific graphs (Material Editor, Niagara, Shader Graph, VFX Graph, Geometry Nodes, Houdini) and why they succeed

### Takeaway
Domain-specific dataflow graphs succeed because they are pure functions of inputs. They compile to an efficient target (shader code, GPU sim kernels, geometry ops), have no hidden state or control flow, preview live, and match how artists think. General-purpose gameplay graphs reproduce a programming language badly and inherit all of its problems.

### Cited Findings
- Unity's own investment pivot is to Graph Toolkit for building *custom domain graphs* that compile to runtime models, not to generic VS. — [Unity GTK manual](https://docs.unity3d.com/Manual/gtk/gtk-index.html)
- Rust/Bevy ecosystem activity is likewise concentrated in domain graphs: animation graphs (bevy_animation_graph_editor), shader graphs (bevy_shader_graph, node_engine). — [bevy_animation_graph](https://github.com/mbrea-c/bevy_animation_graph); [node_engine](https://docs.rs/crate/node_engine/0.6.0); [bevy_shader_graph](https://docs.rs/crate/bevy_shader_graph/0.0.2)
- **[background]** The UE Material Editor compiles the graph to HLSL; the graph *is* the shader and there is no VM at runtime. Niagara compiles module graphs to VM bytecode (CPU) or HLSL compute (GPU). Shader Graph and VFX Graph generate shader and compute code. Shader Graph saves `.shadergraph` as JSON, which is diffable-ish. Blender Geometry Nodes evaluates a lazy dataflow DAG of fields. Houdini's SOP and VEX networks are procedural dataflow, and Houdini can save `.hip` as expanded text via hscript/`hotl` or HDA expand. Houdini is treated as the gold standard for node-based authoring.

### Inferences
- Success factors: (1) pure dataflow, so no execution order to reason about; (2) compile to a fast target, so no runtime interpretive penalty; (3) instant visual feedback; (4) users are artists, for whom text isn't the alternative; (5) node granularity matches domain operations (blur, noise, add force), not language primitives.
- Gameplay VS fails when it has (1) mutable state plus imperative exec order, leading to "spaghetti"; (2) poor abstraction tools (functions, generics, refactoring); (3) a binary or one-line storage format, so no review, diff or merge; (4) an interpreted runtime; (5) users who can type, so the text alternative is better.

### Gaps
- No primary-source postmortems were fetched for Material Editor, Niagara or Geometry Nodes design rationale. The points above are from background knowledge.

---

## 5. Dataflow vs control-flow (exec pin) graphs

### Takeaway
Pure dataflow graphs are declarative, easy to parallelize and compile, cacheable, and diff better (order-free). Exec-pin control flow, as in Blueprint and UVS flow graphs, is needed for imperative, event-driven, latent gameplay logic, but it creates two edge types, implicit ordering of data-pin evaluation, and the "spaghetti" problem.

### Cited Findings
- Unity's Graph Toolkit explicitly separates editor front-end from "runtime models" with no built-in execution backend. That leaves the semantics (dataflow vs control flow) to the domain tool. — [Unity GTK manual](https://docs.unity3d.com/Manual/gtk/gtk-index.html)
- egui-snarl stores "only the graph with placed nodes and wires" and is typed data-only, so semantics are left to the host. — [docs.rs egui_snarl](https://docs.rs/egui-snarl/latest/egui_snarl/)
- **[background]** Blueprint has pure nodes (no exec pin, re-evaluated per consumer pull, a known perf trap) and impure nodes (exec-ordered, cached outputs). Latent nodes (Delay, async) need coroutine-like state, which the ubergraph provides. Blender and Houdini are pure dataflow. Unreal StateTree, Behavior Trees and animation state machines are structured control flow: trees and states, not arbitrary exec wires. That structure is a middle ground that tends to work well.

### Inferences
- For an ECS engine, dataflow maps naturally onto systems (queries in, writes out). Structured control (state machines, behavior trees, sequences) beats free exec wiring for gameplay orchestration.

### Gaps
- No quantitative studies comparing comprehension or maintainability of the two styles were found.

---

## 6. Text-serializable graph formats and diff/merge friendliness

### Takeaway
No major engine stores general-purpose gameplay visual scripts in a genuinely diff- and merge-friendly text format. Blueprint is binary `.uasset`. Unity VS is a JSON blob inside YAML. Godot's VisualScript was text `.vs` but is dead. Shader Graph JSON is text but noisy. The 2026 industry answer is to move gameplay to text languages (Verse) and use agent tooling (MCP) or text projections for AI access.

### Cited Findings
- Third-party Unreal MCP tooling exists precisely to give agents a "compact text" projection of binary assets to read and edit "the way it edits source code". This shows binary graphs need a text projection layer for agents. — [Fab: Jutsu Unreal MCP](https://www.fab.com/listings/98a763fb-85bd-43f1-a8f5-aee7bd2d39a1)
- Unity's smart merge excludes `.asset` by default. — [Unity Smart Merge docs](https://docs.unity.com/en-us/engine/current/manual/get-started/project-configuration/version-control/smart-merge)
- egui-snarl's separation of graph data from UI makes serde serialization straightforward. — [egui-snarl GitHub](https://github.com/zakarumych/egui-snarl)
- **[background]** Diff-friendly format practices: stable node IDs (UUID or monotonic), nodes in a sorted map keyed by ID, edges as `(from_node.pin -> to_node.pin)` lines sorted deterministically, editor-only layout data (x/y positions, comments, colors) separated from semantic data (ideally a separate section or sidecar file so moving nodes doesn't create semantic diffs), named pins rather than indices, and one item per line.

### Inferences
- With RON as the asset format, we can avoid the Unity trap (an opaque blob) by making the graph a first-class RON structure with deterministic ordering.

### Gaps
- No engine was found that ships a dedicated 3-way merge tool for visual scripts.

---

## 7. Rust ecosystem: node graph editor crates and visual scripting projects

### Takeaway
UI-level node editors exist and are reasonably maintained. **egui-snarl** is the clear leader (0.12.0, Aug 2026). egui_graph_edit is a maintained fork of the abandoned egui_node_graph. There is **no mature general-purpose Rust/Bevy visual scripting runtime**. Existing Bevy graph projects are domain-specific: animation, shaders, workflows.

### Cited Findings
- **egui-snarl** (zakarumych): latest 0.12.0, released 2026-08-26. About 77.8k total and 28.7k recent downloads. Typed data-only nodes, generic `Snarl<T>`, context menus, serializable graph. — [crates.io API](https://crates.io/api/v1/crates/egui-snarl); [GitHub](https://github.com/zakarumych/egui-snarl); [docs.rs](https://docs.rs/egui-snarl/latest/egui_snarl/)
- **egui_node_graph** (setzer22): last version 0.4.0 (2022-12-10). Every version shows as yanked on crates.io, so it is effectively abandoned. — [crates.io API](https://crates.io/api/v1/crates/egui_node_graph); [GitHub](https://github.com/setzer22/egui_node_graph)
- **egui_graph_edit** (kamirr, fork of egui_node_graph): 0.9.1, 2026-07-13. About 6k total and 174 recent downloads, so maintained but niche. — [crates.io API](https://crates.io/api/v1/crates/egui_graph_edit); [GitHub](https://github.com/kamirr/egui-graph-edit)
- **egui_graph** (mitchmindtree) also exists (0.7.0 on docs.rs). Maturity not checked. — [docs.rs](https://docs.rs/crate/egui_graph/0.7.0)
- **bevy_animation_graph / _editor**: animation graphs and state machines. Custom Rust nodes are auto-registered in the editor. Up to 0.9.0. — [GitHub](https://github.com/mbrea-c/bevy_animation_graph); [docs.rs 0.9.0](https://docs.rs/crate/bevy_animation_graph_editor/0.9.0)
- **node_engine**: shader- and geometry-graph-style node engine; 0.6 supports Bevy 0.16. — [docs.rs](https://docs.rs/crate/node_engine/0.6.0)
- **bevy_shader_graph** 0.0.2 (very early). — [docs.rs](https://docs.rs/crate/bevy_shader_graph/0.0.2)
- **crossflow / crossflow_diagram_editor** 0.0.x: a Bevy-based workflow engine with a browser diagram editor. — [docs.rs](https://docs.rs/crate/crossflow_diagram_editor/0.0.2/source/README.md)
- The search found no general-purpose Bevy visual scripting crate. — search summary (bevy visual scripting node editor crate)

### Inferences
- Build the editor UI on egui-snarl (it fits a bevy_egui-based editor). The runtime, semantics and serialization must be our own. egui-snarl's model of a data-only graph decoupled from UI matches a "RON is the truth, UI is a view" architecture.

### Gaps
- GitHub stars and issue activity for these crates were not checked. Bevy's official editor status and whether it plans node graphs were not researched in this session.

---

## 8. AI agents and visual scripts

### Takeaway
Agents work on text. Binary graphs need bespoke MCP bridges or text projections, and Epic is now explicitly using AI to migrate Blueprints to text (Verse) and adding MCP and Python build paths. A graph format that is already readable, compact text with stable names is the cheapest way to make visual scripts agent-editable.

### Cited Findings
- Epic: AI-assisted Blueprint-to-Verse conversion tools; building via MCP and Python in UE6. Sweeney reports AI raised Epic productivity "1.5 to four times" in programming, debugging and level design. — [Inven Global, 2026-11](https://www.invenglobal.com/articles/28098/epic-games-will-remove-blueprints-and-actors-from-unreal-engine-6)
- Epic adds MCP integrations for Claude and Gemini (June 2026). A commentator argues Epic is "banking on LLMs being relatively widely available throughout the lifecycle of UE6" and that non-visual scripting is "generally simpler to maintain" (opinion). — [80.lv](https://80.lv/articles/state-of-unreal-ue6-reactions-hype-skepticism-and-what-it-means-for-game-devs)
- Third-party UE MCP servers (Jutsu, Blueprint Forge, MCPBlueprint, a UE5 Python MCP server) bridge agents to Blueprints, in some cases by projecting them to compact text. — [Fab Jutsu](https://www.fab.com/listings/98a763fb-85bd-43f1-a8f5-aee7bd2d39a1); [MCPBlueprint](https://forums.unrealengine.com/t/mengzhishanghun-mcpblueprint/2747538); [MCP Market ue5](https://mcpmarket.com/server/ue5-1)
- Sweeney acknowledges models "saw little Verse organically during training". This is a training-data problem for any new DSL, and it applies to a custom graph format too. — [Inven Global](https://www.invenglobal.com/articles/28098/epic-games-will-remove-blueprints-and-actors-from-unreal-engine-6)

### Inferences
- A custom graph DSL is new to LLMs. Keep it schema-validated, self-describing (named node types and pins, not opaque indices), and close to familiar shapes (RON structs and maps), and provide a node catalog an agent can query, e.g. an auto-generated reference of node types and pin types from Rust reflection.
- An agent can edit a graph reliably only if the toolchain gives fast validation feedback (type-check and compile the graph headlessly from CLI).

### Gaps
- No empirical study on LLM accuracy editing node graphs vs text code was found.

---

## 9. Recommendations for our engine (Rust, ECS/bevy_ecs-style, RON assets, human + AI users)

### Takeaway
Do not build a general-purpose, Blueprint-style gameplay visual scripting language as a core feature. Rust plus a text scripting path is the primary gameplay authoring route. Build a **generic typed-graph infrastructure** (RON format, validator, compiler-to-closures, egui-snarl view) and use it for **domain-specific dataflow and structured-control graphs**: materials/shaders, VFX, animation graphs, state machines and behavior trees, dialogue/quest flow. Treat RON text as the single source of truth, and treat the node editor as just one view of it.

### Cited Findings (evidence base for recommendations)
- Industry exits from general-purpose VS: Godot removed it (0.5% usage) — [Godot](https://godotengine.org/article/godot-4-will-discontinue-visual-scripting/). Unity VS is in maintenance and Unity invests in Graph Toolkit — [Unity Discussions](https://discussions.unity.com/t/will-unity-visual-scripting-receive-any-major-updates-in-the-future/1710695). Epic removes Blueprints in UE6 for Verse — [Inven Global](https://www.invenglobal.com/articles/28098/epic-games-will-remove-blueprints-and-actors-from-unreal-engine-6)
- Transpiling graphs to native code was abandoned (BP nativization removed; Bolt 2 codegen cancelled) — [UE forum](https://forums.unrealengine.com/t/why-was-blueprint-nativization-removed-no-code-preaching/232490); [Unity Discussions](https://discussions.unity.com/t/bolt-perf/936802)
- Reflection- and boxing-based interpreters are slow, about 5-10x (UVS) — [Unity Discussions](https://discussions.unity.com/t/performance-troubles-unity-visual-scripting-compared-with-unreal-blueprints-and-direct-c/883750)
- egui-snarl is the maintained Rust node-editor UI — [crates.io](https://crates.io/api/v1/crates/egui-snarl)

### Inferences (concrete recommendations)
1. **Scope**: Phase 1 is no general gameplay VS. Gameplay logic is Rust systems (with hot reload) plus, if adopted, a text scripting language. Visual graphs are reserved for domains where dataflow or structured control is natural: shader/material, VFX, animation blend trees and state machines, AI behavior trees/StateTree-like, dialogue/quest flow. (For UE users: think "Material Editor / AnimBP AnimGraph / StateTree", not "Event Graph".)
2. **Single source of truth is RON text**, designed for diffs:
   - Nodes go in a map keyed by a stable, human-readable ID (`"spawn_timer"` or a short UUID), never by vector index.
   - Edges are explicit `(from: "node.pin", to: "node.pin")` entries sorted deterministically. Use named pins, never positional indices.
   - Editor layout (positions, colors, comments, collapsed state) goes in a **separate section or sidecar file** (`foo.graph.ron` + `foo.graph.layout.ron`), so moving nodes never shows up as a logic diff.
   - Canonical formatting: the serializer always emits sorted, pretty, one-entry-per-line output; add a `fmt` CLI and a CI check.
   - Version the schema (`version: 1`) with migration functions.
3. **Typed node catalog from Rust reflection**: node types are registered Rust types (bevy_reflect-style), and pin types come from the type registry. Auto-generate a machine-readable node catalog (RON/JSON plus markdown) so AI agents and humans can discover nodes. This avoids the "LLM never saw this DSL" problem.
4. **Headless validation and compile CLI**: `engine graph check foo.graph.ron` type-checks, finds dangling pins and cycles in dataflow graphs, and reports errors with node IDs and line numbers. This is the agent feedback loop and also the CI gate.
5. **Execution model**: do not build a reflection-plus-boxing interpreter (the UVS mistake). Compile graphs at load time into a flat, typed program: a topologically sorted dataflow schedule of pre-resolved boxed closures or a small register-based bytecode with typed slots. Make nodes **coarse-grained** (call into an engine system or operation), not language primitives. For shader graphs, generate WGSL. Map dataflow graphs onto ECS naturally: a graph instance is a component holding its compiled program, and one system evaluates all instances, cache-friendly.
6. **No graph-to-Rust transpiler** (the nativization lesson). If a graph becomes hot, a human or agent rewrites it as a Rust node or system. Make "promote a subgraph to a Rust node" an easy, documented workflow.
7. **Control flow**: prefer structured control (state machines, behavior trees, sequence/selector) over free exec wires. If exec pins are ever added, keep pure nodes cacheable per evaluation (avoid Blueprint's pure-node re-evaluation trap) and implement latent/async nodes as explicit state-machine states.
8. **Editor**: build on egui-snarl (0.12, Aug 2026, actively maintained) inside a bevy_egui editor. The editor loads RON, edits the in-memory model, and writes canonical RON. Hot-reload graph assets through the normal asset pipeline, so an agent editing the RON on disk updates the running game and the open editor.
9. **AI-agent ergonomics**: document the format, ship examples, and expose MCP-style tools (list node types, validate graph, apply patch) as thin wrappers over the CLI. Also provide a small semantic diff tool that lists added/removed nodes and changed edges, for code review.
10. **Revisit trigger**: reconsider general gameplay VS only if real non-programmer users appear and the domain graphs plus data-driven RON components are insufficient. Even then, build on the same infrastructure with high-level nodes (the Godot lesson: a 1:1 API mirror fails).

### Gaps
- Bevy's own editor and graph plans and the status of `bevy_reflect`-based node registration were out of scope and need follow-up.
- No benchmark was found comparing Rust closure-compiled graphs vs bytecode VMs. A prototype measurement is recommended.
