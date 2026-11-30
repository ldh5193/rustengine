# Bidirectional Conversion Between Node Graphs and Textual Code (as of late 2026)

Scope: precedents for dual visual/textual program representations, how they stay in sync, what breaks, and the architecture that makes round-tripping work, ending in design recommendations for an ECS-based Rust engine with text RON assets that humans and AI agents both edit. Research date: 2026-11-23. Several primary sources are 2019–2023; dates are noted.

## 1. Enso (formerly Luna): the closest true dual-representation precedent

### Takeaway
Enso is the only mainstream system built from day one so that graph and text are two equivalent views of one program. It works because the graph is a projection of the parsed source (a shared parser feeds both the GUI and the engine), with layout kept in a separate ID-keyed metadata map. Its history is mostly about how hard this is. The team says it underestimated the effort, the text editor was "really broken" at launch, and by 2023 it was re-architecting which representation is canonical (text vs. tree).

### Cited Findings
- Enso is described as having "two equivalent representations that you can switch between on-demand"; the graph and text are two renderings of one parsed AST. A shared Rust parser is compiled to WebAssembly for the GUI and to a native JNI library for the JVM engine — [enso-org/enso-staging README](https://github.com/enso-org/enso-staging)
- 2020 dev blog: "Numerous bugs in the module responsible for keeping the textual and visual representations in sync have been fixed" (sync was a persistent bug source) — [Enso Dev Blog, 19 June 2020](https://medium.com/@enso_org/enso-dev-blog-19th-june-2020-335e528d50b)
- Launch HN (July 2021): a founder says they made the two representations "100% compatible", but admits they underestimated "the amount of time that is required to make the language's design consistent in both representations", and calls the text editor "really broken right now". Users complained that text edit mode kept exiting, that whitespace was significant (a space before `.map` broke things), and that diffing/version control of visual programs is hard — [Launch HN: Enso (YC S21)](https://news.ycombinator.com/item?id=27748738)
- Layout storage: node IDs are stored in an `idMap` of code spans (character offsets) to IDs. Node metadata (position, open visualization) is keyed by those IDs and stored with the file. On first open, the ydoc server resolves the idMap spans against a stored code `snapshot` in the metadata, not against the file's current code, whenever the two differ. If a span no longer matches, "the node got a fresh id, its metadata (position, open visualization) was dropped." (This is a fork PR, so it is evidence of upstream behavior but not an official spec.) — [jdunkerley/enso PR #482](https://github.com/jdunkerley/enso/pull/482)
- Enso discussion #8233 (Nov 2023), "New frontend AST":
  - "The IDE must support graph-driven edits and text edits (codemirror, external file changes); this implies multiple representations… we choose a representation to use as the single source of truth."
  - Text had been canonical in GUI1 and GUI2. The proposal is to "change to a tree-structured canonical representation", translating the parser's `Tree` into a GUI-specific editable tree.
  - The ID map must be maintained through raw text edits with a diff algorithm, which can also "repair the metadata map after raw text edits".
  - "Only AST-based synchronization can ensure that when edits are merged, syntax is respected"; `Y.Text` (CRDT plain-text) conflict resolution is "wrong for our purposes".
  - After an AST edit, "a print-parse process is used to normalize the modified subtree".
  - Pushback in the replies: AST-based editors are "not suitable for humans", and external textual edits are "big bang" changes that must map to reasonably sized tree changes. The main motivation is single-user editing across three representations: graph editor, built-in code editor, and file on disk.
  - Source: [enso-org/enso Discussion #8233](https://github.com/enso-org/enso/discussions/8233)
- Status: the company is now Enso Analytics, selling a data-prep/workflow product. The latest release found is 2025.3 (Dec 18, 2025: geospatial, DuckDB). No 2026 release news was found — [Enso Analytics news](https://www.ensoanalytics.com/news/enso-2025-3-geospatial-analysis)

### Inferences
- Enso's pattern is: language text on disk, a parser shared by every consumer, node identity defined by code spans mapped to UUIDs, and layout kept in a separate metadata map keyed by UUID. The weak point is identity across external text edits. When spans shift and the diff can't match them, nodes lose their positions. Any design that ties layout to source offsets inherits this.
- The swing from text-canonical to tree-canonical, while keeping text on disk, is the key lesson. The storage form can be text while the editing model is a tree with stable IDs. Text edits are then reconciled by parse + diff into tree edits.
- Enso pivoted toward a narrow domain (data prep), and its general-purpose dual-language ambition never reached mass adoption. That is a cautionary data point on cost.

### Gaps
- I could not retrieve an official spec of the current `.enso` on-disk metadata format (historically a trailing `#### METADATA ####` section with JSON; I could not confirm this from a primary source in this session, so treat it as unverified). It is also unknown whether the 2023 tree-canonical proposal fully shipped.

## 2. Blockly / Scratch / MakeCode: blocks to text, and MakeCode's decompiler with "grey blocks"

### Takeaway
Blockly and Scratch are one-way: blocks generate code. MakeCode is the main bidirectional production system. Blocks compile to Static TypeScript (STS), and a decompiler maps STS back to blocks. Code that has no block form is kept verbatim in an opaque, non-editable "grey JavaScript block" that round-trips back to the original text. Round-trips only work cleanly for text written in the exact shape the block generator emits.

### Cited Findings
- Blockly has no built-in way to convert JavaScript back into blocks. Blockly doesn't support all JS features, and custom blocks can generate arbitrary code, so code→blocks is hard in general. Community attempts (a "degenerate" contribution; Blocklify) are incomplete: no variable support and no comment support — [Blockly group: Convert js to blocks](https://groups.google.com/g/blockly/c/voIBg5FfQo4); [Blockly "degenerate" code to blocks](https://groups.google.com/g/blockly/c/cyBuNvOcNlw); [Blocklify](https://github.com/carloslfu/blocklify)
- Blockly moved to the Raspberry Pi Foundation in November 2025 — [Blockly code generation docs (notice)](https://developers.google.com/blockly/guides/get-started/code-generation?hl=ko)
- MakeCode: "Both Blocks and Static Python are converted to Static TypeScript before being compiled"; Blocks are built on Blockly. STS is a TypeScript subset (no `var`, `async`, `for…in`, or prototype inheritance; nominal classes) — [MakeCode Languages](https://makecode.com/language)
- The mapping from APIs to blocks is metadata-driven: comment annotations on TypeScript functions define the block shape, and the return type decides statement vs. expression block — [Ball & Chatra, SPLASH-E 2019](https://microsoft.com/en-us/research/uploads/prod/2019/10/splashws19splashemain-p8-p-41a6cf2-42682-final.pdf); [Static TypeScript MPLR'19](https://www.microsoft.com/en-us/research/uploads/prod/2019/09/static-typescript-draft2.pdf)
- Grey blocks: when the decompiler meets code it can't represent, PXT "creates a grey JavaScript block to preserve it". Switching back to text converts it "right back into the original JavaScript". Grey blocks can be moved, copied and deleted but not edited. Trivial shape differences trigger them; for example, a for-loop using `>` instead of `<`/`<=`, a different increment variable, or a missing clause won't convert. Docs advise writing code that "closely matches the JavaScript the equivalent block generates", or authoring in blocks first — [MakeCode: JavaScript Block](https://makecode.microbit.org/blocks/javascript-blocks)
- Users report blocks→JS→blocks producing grey blocks (a maintainer confirmed a bug), switch statements having no block form, large programs being too big to decompile, and comments disappearing — [forum: JS won't translate back](https://forum.makecode.com/t/javascript-wont-translate-back-to-blocks/11786); [forum: code too big to decompile](https://forum.makecode.com/t/my-code-seems-to-big-to-be-decompile-in-block/28637); [forum: comments disappear](https://forum.makecode.com/t/makecode-blocks-comments-disappear/38464)

### Inferences
- MakeCode's architecture is: text (STS) is the language of record and compiler input; blocks are a projection onto a subset; an opaque passthrough node handles everything outside that subset. This gives total round-trip (nothing is lost) without total editability.
- The strict-pattern decompiler (only canonical generator output maps to rich blocks) is the main pitfall. Users experience "I changed `<` to `>` and my blocks turned grey". A tolerant decompiler (normalize semantically equivalent forms) or a richer graph vocabulary reduces this.

### Gaps
- No primary source found on how MakeCode stores block positions when text is canonical (I believe it keeps a blocks XML/JSON alongside `main.ts` in the project, but this was not confirmed this session). No Scratch-specific text round-trip source was retrieved; Scratch has no official text view.

## 3. One-way generators: Houdini VOP→VEX, Unity Shader Graph→HLSL, Unreal Material/Blueprint, Node-RED JSON, Godot VisualScript

### Takeaway
Nearly every production DCC/engine node system is graph-canonical and generates code one way. You can view the generated code but not edit it back, and the reverse direction is manual. The graph text formats that do exist (Node-RED JSON, UE Blueprint clipboard text, Shader Graph files) serialize the graph data structure (nodes, pins, wires, x/y), not a readable program.

### Cited Findings
- Houdini: each VOP node's `getCode()` string is appended to the generated VEX, and the result is cached — [SideFX HDK: VOP data flow](https://www.sidefx.com/docs/hdk/_h_d_k__data_flow__v_o_p.html). You can inspect it via VEX/VOP Options → View VEX Code. VEX→VOP is not automated: "you are out of luck. You have to do that manually" — [SideFX forum](https://sidefx.com/forum/post/442142); [rn-works memo (Houdini 18)](https://scrapbox.io/rn-works/Houdini%E3%83%A1%E3%83%A2_:_%E6%A4%9C%E8%A8%BC_:_VOP%E3%82%B3%E3%83%B3%E3%83%91%E3%82%A4%E3%83%AB%E5%BE%8C%E3%81%AEVEX%E3%82%B3%E3%83%BC%E3%83%89%E3%82%92%E7%A2%BA%E8%AA%8D%E3%81%99%E3%82%8B)
- Unity Shader Graph: "Show Generated Code" lets you save output to a .shader file, but you must copy it elsewhere "so your changes don't get overwritten by subsequent code generation" (2019–2020 thread). Generated shaders also still depend on the Shader Graph package — [Unity forum](https://forum.unity.com/threads/converting-shader-graphs-to-editable-usable-shader-code.709007/). Unity: "Neither Shader Graph, nor URP supports upgrading generated shaders"; regenerate from the graph instead — [Unity issue tracker](https://issuetracker.unity3d.com/issues/selecting-a-shader-throws-an-invalid-conditional-expression-error-from-varyings-dot-hlsl). Comments inside HLSL nodes once corrupted the generated code — [Unity issue](https://issuetracker.unity3d.com/issues/generated-visual-effects-shader-graph-code-becomes-corrupted-when-a-hlsl-node-contains-code-with-comments)
- Unreal Blueprint clipboard text (T3D-style `Begin Object Class=/Script/BlueprintGraph…` / `End Object`): it can be copied out and pasted back, but it contains internal GUIDs and object references that users call "not human readable". Variables may need to be recreated after pasting, and one user reported a crash on paste — [UE forum: convert blueprints to text and back](https://forums.unrealengine.com/t/is-there-a-way-to-convert-blueprints-to-text-and-convert-text-back-to-blueprints/1534975). A Dec 2024–Jun 2025 thread proposing LLM training on this text produced no tested results — [UE forum: training GenAI on Blueprint ASCII](https://forums.unrealengine.com/t/training-genai-to-script-with-blueprints-ascii-text/2236668)
- Unreal Blueprint→C++ "nativization" (a graph→code path) was removed in UE 5.0: "Removed underlying framework and support for the Blueprint nativization feature". Forum consensus (not official) cites bugginess and small gains — [UE forum: Why was nativization removed](https://forums.unrealengine.com/t/why-was-blueprint-nativization-removed-no-code-preaching/232490)
- AI agents and UE Blueprints (2025–2026): one Unreal MCP package states Blueprint node graphs cannot be authored from Python because "EdGraph.Nodes is protected, pins are not exposed and there is no linking API". Servers that do author graphs use C++ plugins (Flopperam, UEBlueprintMCP for UE 5.7+). Epic ships an in-editor MCP server covering actors/lighting/materials, not clearly Blueprint authoring — [unreal-engine-mcp (PyPI)](https://pypi.org/project/unreal-engine-mcp/); [UEBlueprintMCP](https://github.com/lilklon/UEBlueprintMCP); [Epic: Unreal MCP in editor](https://dev.epicgames.com/documentation/unreal-engine/unreal-mcp-in-unreal-editor)
- Node-RED flows are a JSON array of node, group, subflow and tab objects. Each node has `id`, `type`, `x`, `y`, `z` (the tab/subflow it belongs to) and `wires` (output connections), plus type-specific fields. Layout and semantics share one object — [Node-RED admin API types](https://nodered.org/docs/api/admin/types). Users ask for tools to auto-position nodes in hand-written flows.json, so text authoring has no layout story — [Node-RED discourse](https://discourse.nodered.org/t/read-flows-json-and-position-the-nodes-in-most-efficient-readable-way/78158)
- Godot removed VisualScript in 4.0 (2022). It "never gained traction"; only ~0.5% of 5,000+ poll respondents used it as their main language. Users found GDScript a better fit, a general-purpose engine without high-level components made visual scripting of little use, docs were poor, and it was a maintenance burden — [Godot blog](https://godotengine.org/article/godot-4-will-discontinue-visual-scripting)

### Inferences
- The industry default is graph canonical, code generated, never edited back. Systems that tried to let generated code be edited (Shader Graph users, Blueprint nativization) hit overwrite and maintenance problems.
- A graph serialization format (Node-RED, T3D) is technically text but is not a programming language. It is diffable but not pleasant to read or write, and it mixes layout with semantics. That makes it poor for LLMs and humans alike (see Section 6).
- Godot's experience warns that a visual scripting layer which merely mirrors a text language 1:1 (low-level nodes) gives little value over the text. Graphs win when nodes are high-level domain operations.

### Gaps
- No primary sources gathered this session for Unreal Material graph→HLSL internals, Blender nodes↔Python (third-party "Node To Python" add-ons exist, unverified here), Grasshopper (GH files are binary/XML; scripting via C#/Python components, unverified here), or LabVIEW (G source is binary .vi, unverified here). The report writer should treat these as uncovered.

## 4. Projectional/structure editors (JetBrains MPS, Hazel) and AST-first editing

### Takeaway
Projectional editors make the AST the only source of truth, with every view (text-like, tabular, diagram) a projection. Round-tripping between views is then trivial, but the cost moves to storage and tooling: MPS needs custom merge drivers and model-level diff. Hazel shows how typed holes keep every incomplete edit state meaningful, which matters for graphs with unconnected pins.

### Cited Findings
- MPS installs VCS merge drivers for its model files (`*.mps`) and offers node-level diffs, tracking of moved nodes, and hiding of node-ID/resolve-info changes so the merge treats them as non-conflicting (help pages 2019–2022) — [MPS: Resolve conflicts](https://jetbrains.com/help/mps/resolving-conflicts.html); [MPS: Version control (2019.1)](https://jetbrains.com/help/mps/2019.1/version-control.html)
- Hazel: a live functional environment that can typecheck, manipulate, and run incomplete programs with holes. Its structure editor inserts holes automatically (Hazelnut edit-action calculus) so every editor state has a possibly incomplete type — [Live Functional Programming with Typed Holes (POPL'19)](https://arxiv.org/abs/1805.00155v4); [hazelgrove.github.io](https://hazelgrove.github.io). Livelits (2021) fill typed holes with live GUIs, i.e. embedded visual widgets inside text code — same project site. Pantograph (POPL 2025) argues that requiring whole typed terms in structure editors is burdensome — per search summary of POPL 2025 work (not fetched directly).
- Hazel's group presented work on human–AI collaboration in a live typed environment — [Jane Street tech talk](https://www.janestreet.com/tech-talks/trustworthy-human-ai-collaboration-in-a-live-type-theoretic-computational-commons) (date not confirmed)

### Inferences
- An "AST-first" approach maps onto our engine as: a script IR is the canonical model; the text language and the node graph are two projections; holes (unconnected pins / `_` placeholders) are first-class in both so half-edited graphs still serialize to valid text.
- Livelits suggest a hybrid: text code can contain embedded graph or literal widgets, and graph nodes can contain text expressions. This is the escape hatch for constructs that exist in only one view.

### Gaps
- No 2025–2026 MPS-specific material on text round-trip found.

## 5. Bidirectional transformation (BX / lens) theory relevant to graph↔text sync

### Takeaway
Lens laws formalize what "lossless round-trip" means. GetPut: reading a view and writing it back unchanged changes nothing. PutGet: what you write into the view is what you read back. Graph↔text is not an isomorphism, because each side has information the other lacks (layout vs. formatting/comments). So the practical target is a symmetric lens with "complements": each side stores its private data, keyed by stable IDs.

### Cited Findings
- PutGet requires a change made to the view to be fully reflected when read back; GetPut is the opposite direction; a pair satisfying both is a "well-behaved lens" — [Voigtländer: Three complementary approaches to bidirectional programming](https://jvoigtlaender.github.io/papers/ThreeComplementaryApproachesToBidirectionalProgramming.pdf)
- Lens laws fall into GetPut, PutGet and PutPut families; except WeakPutGet, every law is weaker than or equal to StrongGetPut, PutGet or PutPut — [Towards a Complete Picture of Lens Laws](https://ar5iv.arxiv.org/html/1910.10421). PutGet + GetPut imply PutTwice — [Pacheco & Cunha MPC'15](https://www.dcc.fc.up.pt/~hpacheco/publications/mpc15.pdf). "Very well-behaved" lenses add PutPut — [Bidirectionalization for the Common People (2025)](https://arxiv.org/pdf/2502.18954)
- General background — [Wikipedia: Bidirectional transformation](https://en.wikipedia.org/wiki/Bidirectional_transformation)

### Inferences
- Concrete laws for our engine, with `IR` the semantic model, `T` the text and `G` the graph:
  - `parse(print(ir)) == ir` (semantic text round-trip)
  - `from_graph(to_graph(ir)) == ir` (semantic graph round-trip)
  - GetPut for each view: re-printing unchanged IR must reproduce the user's text byte-for-byte, and re-projecting must keep positions. This needs complements: the text CST trivia and the graph layout table.
- PutPut-style composability matters for live sync: two consecutive edits in one view must equal their combined edit, or undo/redo across views diverges.

### Gaps
- No paper found that applies lenses specifically to node-graph↔text sync in game engines; the connection is inferred.

## 6. Design techniques and AI-agent implications

### Takeaway
Every system that round-trips successfully uses one canonical semantic model and stable IDs, keeps layout and formatting in separate complement data, and uses an opaque passthrough for unrepresentable constructs. For AI agents, evidence (ComfyUI research, 2025–2026) shows LLMs do better emitting a code-like textual form than graph JSON, and text-canonical storage plus a validator is the pattern that works.

### Cited Findings
- ComfyUI-R1 converts workflow JSON into "a sequence of Python-like function calls in topological order" with a reverse parser. Code beat JSON in an SFT ablation on every metric: format validity 0.95 vs 0.92, node F1 0.60 vs 0.57, graph F1 0.48 vs 0.45. The authors argue code is "more compact and semantically rich" — [ComfyUI-R1 (arXiv 2506.09790)](https://arxiv.org/html/2506.09790v1)
- ComfyMind converts workflow JSON to Python-like pseudo-code and back. Other works report direct text-to-graph-config generation as "highly unreliable", with hallucinations at the node, graph and parameter levels. Practical pipelines use generate-logical-graph → validate node names against the installed catalog → build executable JSON — per search summary of [ComfyGPT](https://arxiv.org/html/2503.17671v1), [ComfyUI-Copilot](https://arxiv.org/html/2506.05010v1), [ComfyUI WorkflowGenerator](https://github.com/DanielPFlorian/ComfyUI-WorkflowGenerator) (individual claims not all verified by fetch)
- Enso's 2023 design: single source of truth, tree-structured, ID map maintained through text edits by diff, print-parse normalization of modified subtrees, AST-aware merge instead of text CRDT — [Enso #8233](https://github.com/enso-org/enso/discussions/8233)

### Inferences (techniques, synthesized)
1. **Canonical semantic IR, two projections.** Text and graph are both lossy views of a typed script IR. Neither the T3D-style graph dump nor the raw text is "the program"; the IR is.
2. **Stable node IDs that live in the text.** Enso's offset-based idMap breaks on external edits. A more robust choice is embedding short IDs in the text itself (e.g. `@n7` annotations or a statement-label syntax), or a deterministic ID derived from the semantic path plus a diff-based matcher as fallback. If IDs are in the text, an LLM or human editing the file keeps them, and layout survives.
3. **Separate layout from semantics.** Positions, colors, comment boxes, reroute nodes and collapsed state go in a sidecar layout map keyed by node ID (or a clearly delimited trailing section). Missing entries are auto-laid-out; orphaned entries are garbage-collected. Never derive semantics from positions (Node-RED's mixed objects are the anti-pattern).
4. **Formatting preservation via CST/trivia.** For graph→text, re-print only the subtrees that changed (Enso's "print-parse normalize the modified subtree"), keeping the original concrete syntax (comments, blank lines) for untouched nodes. Comments must map to IR nodes (attached trivia) so they survive into the graph as node comments. MakeCode users report comments disappearing.
5. **Constructs in only one view.**
   - Text-only (complex expressions, closures, early returns): represent them as an opaque "code node" holding verbatim text (MakeCode grey block), ideally still showing typed input/output pins derived from free variables, and editable as text inside the node (Livelits/Enso-style inline text).
   - Graph-only (exec-flow spaghetti, parallel/latent nodes like Delay, reroutes): design the text language to have a construct for each (e.g. `await delay(1.0)`, `on Event {}` blocks), or forbid them in the graph.
   - Holes: unconnected pins map to a hole literal (`_` / `todo!()`) in text (Hazel).
6. **Tolerant decompiler.** Normalize semantically equivalent text forms to the same graph shape, to avoid MakeCode's "`>` instead of `<` → grey block" cliff.
7. **Auto-layout for text→graph.** Use a layered (Sugiyama-style) DAG layout for data flow and a vertical sequence for exec flow. Layout runs only for nodes without saved positions, so stable IDs make layout incremental. (General technique; no specific source fetched.)
8. **Merge/diff.** Text-canonical storage gets git diff/merge for free. Graph-canonical storage needs MPS-style custom merge drivers. Enso found that even CRDT text merge is wrong for structured edits.

### Gaps
- I found no production game engine (as of late 2026) shipping full bidirectional node-graph ↔ script-text round-tripping. The closest are MakeCode (education) and Enso (data). No measured data was found on how often grey-block fallbacks occur in practice.

---

## Design recommendations for our Rust engine (end of notes)

These are synthesized recommendations, inferred from the findings above.

1. **Canonical storage = text script language (one `.script`/RON-adjacent file per script), not graph JSON.** Rationale: git diff/merge works, LLM agents emit code better than graph JSON (ComfyUI-R1), and MakeCode/Enso both keep text on disk. The graph is a projection. (UE analogy: imagine Blueprints saved as a readable C++-like file, with the Blueprint editor as a view over it.)
2. **In memory, a typed script IR (AST with stable IDs) is the single source of truth while editing.** Text edits → parse → diff against the IR → minimal IR edits. Graph edits → IR edits → re-print only the changed subtrees. This is Enso's 2023 direction.
3. **Stable IDs are written into the text,** e.g. a compact trailing annotation per statement/expression node that the formatter keeps (or can hide in the editor). When an agent writes new code without IDs, assign them on first parse. When IDs collide or are missing after a big external edit, fall back to diff-based matching (Enso).
4. **Layout lives in a sidecar** (e.g. `foo.script.layout.ron`) keyed by node ID: positions, comment boxes, colors, reroutes, collapsed groups. It must be semantically irrelevant: deleting it yields the same program, just auto-laid-out. Agents can ignore it entirely.
5. **Language and graph vocabulary must be co-designed so that the following hold for lossless round-trip:**
   - (a) `parse(print(ir)) ≡ ir` and `graph_to_ir(ir_to_graph(ir)) ≡ ir` for every IR, enforced by property-based tests (proptest) over generated IRs.
   - (b) Every IR construct has a graph form. Where one is impractical, an opaque "code node" holds the verbatim text with inferred pins, editable inline (MakeCode grey block, made editable).
   - (c) Every graph construct has a text form (exec flow, events, latent/async nodes, reroutes as no-ops in layout only).
   - (d) Unconnected pins ↔ hole literals.
   - (e) Comments attach to IR nodes.
   - (f) Untouched text keeps its formatting (CST trivia), or else adopt a mandatory canonical formatter (`rustfmt`-style) so "formatting loss" is defined away. The formatter is the cheaper and more robust choice.
   - (g) Evaluation order is explicit in the IR (exec edges ↔ statement order). Pure data nodes have no order, so text printing uses a deterministic topological order to avoid diff churn.
6. **Make the decompiler tolerant** (normalize equivalent forms), and report "why this became a code node" to the user.
7. **Don't build a node graph that is just text with boxes** (the Godot VisualScript lesson). Graph nodes should be high-level engine/ECS operations (query, spawn, on-event, timeline), and complex math should stay in expression nodes.
8. **For AI agents,** expose: the text file (primary edit surface); a validate/parse tool that returns diagnostics plus resolved node catalog (ComfyUI lesson: validate names against the catalog); and optionally a graph-level edit API keyed by stable IDs. Agents never touch the layout sidecar.
9. **Scope warning:** Enso spent years and calls this its hardest problem; MakeCode restricts the language (STS subset). Start with a small expression/statement language and grow it under the round-trip property tests, rather than trying to cover a full general-purpose language.
