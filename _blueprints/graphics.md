# Blueprint: graphics (optional heavy-graphics stack: `graphics-domain` and `graphics-application`, and one thin renderer per platform) — revision 2 (draft)

Stack blueprint. The generated config under `stack/graphics/` is the source of truth for the stack; this file keeps the design rationale. Product sections live in `product/_blueprints/` (split step 9).

Target folder (to be generated after the owner approves this draft): `.code-generation-config/stack/graphics/`
Model to follow: `.code-generation-config/stack/rust-sdk/` for the Rust workspace (crate layout, owner discipline, xtask enforcer, `ffi/` rules) and `stack/_blueprints/react-web.md` revision 2 (the sibling that already describes the web side, `packages/wasm-graphics` and the `webgpu-*` crates); `stack/_blueprints/kotlin-sdk.md` for how a native library is packaged and loaded on Android (`jniLibs`, `checkNativeLibraries`, 16 KB alignment, `cargo ndk`).
Shared config: `.code-generation-config/config/{project,mode,developer,reviewer}.toml`.
Arbiter: `stack/_blueprints/_cross_target.md`. Where this blueprint and `_cross_target` disagree, `_cross_target` wins; every change this blueprint needs from `_cross_target`, `kotlin-app`, `kotlin-sdk` or `react-web` is listed once, in §9.4, as a change request and is never applied silently.
Decisions: `.code-generation-config/stack/_blueprints/DECISIONS.md` is the one decisions ledger. This blueprint writes no ledger row. It applies the decided **L-150** (heavy graphics: one shared platform-neutral core — L-150's `graphics-core`, split by S-65 into `graphics-domain` and `graphics-application` — plus one thin renderer per platform calling the GPU API directly, never wgpu), **L-154** (the `graphics` target: its workspace and crates, the Gradle project `:graphics`, one WGSL shader source translated by naga as a build tool, Metal directly on iOS, GPU compute in every renderer from the start, no text drawn) and **L-155** (the Android boundary: JNI registered from `JNI_OnLoad`, table-checked handles, panics caught, lazy loading), and the decided **S-35** (the size and frame-time budgets of §17, confirmed by the owner on 9th-Nov-2026 and filling the decided L-156). It cites **L-14** (the core `.so` budget this stack stays outside), **L-148** (module files only name their children), **L-149** (the web client architecture) and the decided **L-151** (react-web budgets, confirmed on 9th-Nov-2026). The owner kept the remaining defaults; S-39 to S-49 are confirmed on 9th-Nov-2026 (§19).

Revision state: revision 2 (27th-Oct-2026) applies the owner's answers of that day (L-154, L-155 decided; L-156 decided with its numbers confirmed in S-35 on 9th-Nov-2026; G1, G10, G11 answered; §21). Revision 1 was drafted the same day from L-150 and react-web revision 2. Nothing here is generated. `graphics/` is not in `repo.toml [tree]`, so a `graphics/` or `android/graphics/` folder fails `just check-boundaries` until onboarding step 3 (§9.2). Under L-150 the code is optional: the config folder may be generated once the owner approves this draft, but `graphics/` and `android/graphics/` are scaffolded only with the first feature that meets the adoption rule (§1, §10.6).

How to read this blueprint:

- Paths written `crates/...` or `xtask/...` are relative to `graphics/`. Paths written `src/...` under the Android heading are relative to `android/graphics/`. Paths written `design-rules/...`, `folder-structures/...`, `comment-structures/...` are relative to the future `graphics/` config folder. Other repo paths are relative to the repo root.
- §1–§9 follow the siblings (`rust-sdk.md`, `react-web.md` §1–§9). §10–§17 are this target's additions (core API, Android, Vulkan, web, iOS slot, testing, recipes and CI, budgets); §18–§21 are the siblings' decisions, questions, out-of-scope and revision notes.
- Example data is synthetic and uses the neutral library-lending sample domain of `stack/examples/library/` (S-1): overdue loans, renewals, fines, holds; money in minor units converted to plain numbers by the host before it reaches this target.

Tokens used throughout (never hard-code the name; `just rename-check` fails a literal):

| Token | Source | Use in this target |
|---|---|---|
| `{project}` | `config/project.toml [project].name` | the cdylib name `{project}_graphics` and so `lib{project}_graphics.so`; the wasm output stem `{project}_graphics_web`; never in prose |
| `{Project}` | PascalCase of `{project}` (`project-identity.toml [tokens]`) | the Gradle convention plugin `{Project}GraphicsLibraryPlugin` |
| `{PROJECT}` | `[project].env_prefix` | build-time variables only: `{PROJECT}_GRAPHICS_VALIDATION` (debug builds) |
| `{project_package}`, `{project_package_path}` | `[project].kotlin_base_package` and its slash form | the Kotlin package `{project_package}.graphics`; the JNI class name `{project_package_path}/graphics/internal/NativeGraphics` that `JNI_OnLoad` registers |
| `{c_prefix}` | `[project].c_prefix` | not used: the JNI boundary is not the C ABI (§11.1); named here so a generator does not invent a use |
| `{visual}` | visual kind, lower snake case | `heatmap`, `usage_rings`, `fine_strip` |
| `{render_kind}` | `RenderKind` variant, lower snake case | `solid_fill`, `gradient`, `points`, `lines`, `mesh`, `composite` |
| `{compute_kind}` | `ComputeKind` variant, lower snake case | `bin_2d`, `min_max_decimate`, `prefix_sum`, `force_step`, `ring_tessellate` |

---

## 1. Role and scope

**What this target governs.** The optional heavy-rendering stack of L-150 on every platform: the Rust code of the Cargo workspace `graphics/` (the platform-neutral core, the Vulkan renderer, the Android JNI binding, the WebGPU renderer, its xtask), the Kotlin code of the one Gradle project `android/graphics/` (`:graphics`: the `SurfaceView` host, lazy loading of the library, the lifecycle bridge), the one WGSL shader source of every render and compute pipeline, and the per-backend shader outputs naga generates from it (SPIR-V for Vulkan, normalised WGSL for WebGPU, MSL for Metal when `metal-infrastructure` is created) (L-154). It governs how that code is laid out, which crates may name which libraries, how `unsafe` is confined, what crosses each platform boundary, how the libraries are built, sized, tested and gated.

**When it is used (the adoption rule, L-150).** UI motion and ordinary charts stay platform-native: Compose animation, `Canvas` and AGSL `RuntimeShader` on Android (kotlin-app), CSS, the Web Animations API, SVG and Canvas 2D on the web (react-web §11.1–§11.3). A feature adopts this stack only when profiling on the reference device shows the platform default misses its frame budget (§17); the trace and the numbers go in the PR that adds the first dependency on `:graphics` or `@{project}/wasm-graphics`. The platform-default version of the feature exists by construction and stays as the fallback (§11.3, §13.4). Until the first adoption none of the code exists.

**What crosses into it.** Plain numbers and the scene description: arrays of `f32`/`u32`, colours as tokens resolved by the host, durations in milliseconds, sizes in physical pixels. Never a `contracts/` type, a DTO, a `Money`, a user id, a string of user content or a correlation id: the host converts its domain values (an amount in minor units into an `f32` series, a duration count into a ring fraction) before calling. Text is never drawn by this target: `graphics-domain` returns label anchors and the host draws text in its own UI layer (Compose `Text`, DOM), which keeps the app's script shaping, its locale set and accessibility on the platform (D9).

**What this target's code must never contain:**

- A Cargo path dependency on `../sdk/`, `../backend/`, `../contracts/` or `../c/`; a Gradle dependency of `:graphics` on any `:sdk:*`, `:core:*`, `:feature:*` or `:app` project (§9.3).
- `wgpu`, or any other cross-platform GPU abstraction (L-150). `naga` appears only as a build tool inside `xtask` (validation and translation of the WGSL source), never in a shipped crate (§5.2, L-154).
- An HTTP, WebSocket or gRPC client, a socket, a file read of user data, a database (`[banned.single_client_path]`, `[banned.any_client]`); any ads, analytics, crash-reporting or model-provider SDK.
- A GPU API type in `graphics-domain`'s or `graphics-application`'s public API (§10.3); an `ash` type outside `vulkan-infrastructure`; a `jni` or `ndk` type outside `android-presentation`; a `web-sys` type outside `webgpu-infrastructure`.
- Hand-written `unsafe` outside `vulkan-infrastructure`, `android-presentation` and `android-cdylib`, and any `unsafe` block without a `// SAFETY:` line (§5.4).
- An exported symbol other than `JNI_OnLoad` in `lib{project}_graphics.so` (§11.1); `System.loadLibrary` anywhere in `android/` outside `:graphics` (kotlin-app §1 keeps its "no `System.loadLibrary`" rule).
- Business rules, PII handling, user-visible text, inline colours or durations (P3): colours and motion durations arrive from the host's tokens.

---

## 2. Project layout

### 2.1 The `graphics/` Cargo workspace (its own workspace, like `contracts/`, `backend/`, `sdk/`)

```
graphics/                                  # registry id graphics; workspace 4 (no root package, no root workspace above it)
├── Cargo.toml                             # [workspace] members, resolver = "3", [workspace.lints], [workspace.dependencies] pinned exactly, [profile.*]
├── Cargo.lock                             # committed (the libraries ship as binary artefacts)
├── rust-toolchain.toml # pinned channel; targets aarch64-linux-android, armv7-linux-androideabi, x86_64-linux-android, wasm32-unknown-unknown
├── .cargo/config.toml                     # [alias] xtask; android link-arg -z max-page-size=16384; wasm32 rustflags --cfg=web_sys_unstable_apis
├── dependency-owners.toml                 # which crate may name which external crate (§5.2); read by xtask check
├── shaders/                               # THE shader source (L-154): hand-authored WGSL, one file per kind
│   ├── render/{render_kind}.wgsl          # vs_main / fs_main
│   └── compute/{compute_kind}.wgsl        # cs_main, @workgroup_size from the kind's constant
├── crates/
│   ├── shared/
│   │   ├── math/
│   │   │   ├── domain/                    # package shared-math-domain (rlib): pure std plain-data math types
│   │   │   └── infrastructure/            # package shared-math-infrastructure (rlib): gates glam and bytemuck
│   │   └── testing/
│   │       └── infrastructure/            # package shared-testing-infrastructure (rlib, publish = false, dev-dependency only): test scenes, image compare, golden loader
│   ├── graphics/
│   │   ├── domain/                        # package graphics-domain (rlib): scene, layout, timelines, geometry, work description, frame, Renderer port, errors, constants
│   │   └── application/                   # package graphics-application (rlib): frame stepping, session orchestration, scene codec, CPU-reference compute; bridges presentation -> domain
│   ├── vulkan/
│   │   └── infrastructure/                # package vulkan-infrastructure (rlib): the Vulkan renderer through ash; the one crate naming ash
│   │       └── shaders/
│   │           └── spirv/{kind}.{stage}.spv   # generated from shaders/ by naga (`just build-graphics-shaders`), committed, drift-checked (§2.4)
│   ├── webgpu/                            # the web split: webgpu-infrastructure renders, webgpu-presentation exports (S-65)
│   │   ├── infrastructure/                # package webgpu-infrastructure (rlib): the WebGPU renderer and compute adapter through web-sys; the one crate naming web-sys/js-sys
│   │   │   └── shaders/wgsl/{kind}.wgsl   # generated: naga's validated, normalised WGSL, include_str!-ed; committed, drift-checked
│   │   └── presentation/                  # package webgpu-presentation (rlib): the #[wasm_bindgen] exports in src/exports/
│   ├── android/
│   │   └── presentation/                  # package android-presentation (rlib): JNI/NDK adapter depending ONLY on graphics-application
│   └── metal/
│       └── infrastructure/                # later member: package metal-infrastructure (L-154): Metal directly; created with the Swift targets (§14); shaders/msl/{kind}.metal generated by naga then
├── android-cdylib/                        # package android-cdylib (cdylib, lib name {project}_graphics): the Android composition root outside crates/, wiring vulkan-infrastructure into android-presentation and exporting only JNI_OnLoad
├── webgpu-cdylib/                         # package webgpu-cdylib (cdylib + rlib, lib name {project}_graphics_web): the web composition root outside crates/, wiring webgpu-infrastructure into webgpu-presentation via a #[wasm_bindgen(start)] factory hook
├── xtask/                                 # package xtask: check, build-android, build-web, build-shaders, export-kotlin, golden, bless, bench, size-gate
└── tests/golden/{vulkan,webgpu}/{scene}.png   # blessed expected images (hand-reviewed test data, not generated artefacts); compute is checked against the CPU reference, not PNGs
```

`Cargo.toml [workspace] members = ["crates/shared/math/domain", "crates/shared/math/infrastructure", "crates/graphics/domain", "crates/graphics/application", "crates/shared/testing/infrastructure", "crates/vulkan/infrastructure", "crates/webgpu/infrastructure", "crates/android/presentation", "crates/webgpu/presentation", "android-cdylib", "webgpu-cdylib", "xtask"]`; `crates/metal/infrastructure` joins with the Swift targets (§14). `android-presentation` and `android-cdylib` are `cfg(target_os = "android")`-gated (they do not build for the host); `vulkan-infrastructure`'s surface path is gated while its offscreen path builds on the Linux host (§15.2); `webgpu-infrastructure`, `webgpu-presentation` and `webgpu-cdylib` compile only for `wasm32-unknown-unknown` (`cargo xtask check` runs their clippy with `--target wasm32-unknown-unknown`).

### 2.2 The Android project `android/graphics/` (Gradle project `:graphics`)

```
android/graphics/                          # registry id graphics (second root); one Gradle library project
├── build.gradle.kts                       # plugins { id("{project}.graphics.library") }; namespace {project_package}.graphics; no manifest file
├── consumer-rules.pro                     # keeps NativeGraphics and its external funs
└── src/
    ├── main/kotlin/{project_package_path}/graphics/
    │   ├── GraphicsSurface.kt             # @Composable: AndroidView(SurfaceView) + the fallback slot (§11.2)
    │   ├── GraphicsAvailability.kt        # sealed: Available, Unsupported(reason)
    │   ├── GraphicsRuntime.kt             # public interface: availability(), openSession()
    │   ├── DefaultGraphicsRuntime.kt      # internal implementation (L-148: one top-level type per file)
    │   ├── GraphicsSession.kt             # public interface: setScene, start, stop, close
    │   ├── DefaultGraphicsSession.kt      # render thread, Choreographer, lifecycle state machine
    │   ├── SceneEncoder.kt                # the Kotlin side of the scene codec (§10.4)
    │   ├── internal/NativeGraphics.kt     # external funs; load() with UnsatisfiedLinkError handling
    │   └── generated/GraphicsAbi.kt       # generated: API version, codec version, status codes (§2.4)
    ├── main/jniLibs/{abi}/lib{project}_graphics.so   # build input from `just build-graphics-android`; git-ignored; CI-built
    ├── test/kotlin/…                      # JVM tests: codec parity against the fixtures, lifecycle state machine
    ├── test/resources/codec/*.bin         # generated codec fixtures (§2.4)
    └── androidTest/kotlin/…               # emulator: surface create/resize/destroy cycles, pause/resume, device-lost fallback
android/build-logic/convention/src/main/kotlin/graphics/{Project}GraphicsLibraryPlugin.kt   # registry graphics (third root): jniLibs packaging, checkGraphicsLibraries
```

`settings.gradle.kts` (owned by `_cross_target`'s `[android_build]`) gains `include(":graphics")` with `project(":graphics").projectDir = file("graphics")` (change request X3). There is one project, not an api/impl split: the public surface is four types and the module has no second consumer that would justify more (P12).

### 2.3 Crates and their justification

| Crate | Role | May depend on | Justification (P12) |
|---|---|---|---|
| `shared-math-domain` | pure std plain-data math types (vectors, matrices, rects) behind the ports `graphics-domain` and `graphics-application` use | std, `thiserror` | the one place both the domain and the renderers get math types without naming `glam` (S-65) |
| `shared-math-infrastructure` | the adapter that implements those ports with `glam` and `bytemuck` (`Pod` derives on GPU-facing structs) | `shared-math-domain`, `thiserror`, `glam`, `bytemuck` | the one owner of `glam` and `bytemuck`, so no domain or renderer crate names them (§5.2) |
| `graphics-domain` | scene model, layout, animation timelines, geometry, the GPU-free description of compute work (`WorkList`), frame stepping, the `Renderer` port trait, errors and constants | std, `thiserror`, `shared-math-domain` | shared by every renderer; holds every rule that must render the same on each platform; `#![forbid(unsafe_code)]` |
| `graphics-application` | frame stepping and session orchestration, the binary scene codec, the application-boundary facade, and (feature `cpu-reference`, tests only) the CPU reference of every `ComputeKind` | `graphics-domain`, `shared-math-domain`, `thiserror`; dev: `shared-testing-infrastructure`, `criterion`, `proptest` | the application layer of S-65: presentation depends on it, never on the domain directly |
| `shared-testing-infrastructure` | the shared test scenes and compute inputs, image and buffer comparison with tolerances, golden-file loading and blessing | `graphics-domain`, `graphics-application` (with `cpu-reference`), `shared-math-domain`, `shared-math-infrastructure`, `png` | used by both renderers' golden tests and by the domain/application tests; never a normal dependency |
| `vulkan-infrastructure` | the Vulkan renderer implementing `Renderer`; instance, device, swapchain, sync, memory, pipelines | `graphics-domain`, `graphics-application`, `shared-math-domain`, `shared-math-infrastructure`, `thiserror`, `ash` | the one owner of `ash` and of every Vulkan `unsafe`; its surface path is Android-only while its offscreen path runs headless (§15.2) |
| `android-presentation` | the JNI boundary: registered natives, the session handle table, `ANativeWindow` acquisition, panic containment | `graphics-application`, `thiserror`, `jni`, `ndk` (default features off); `log` and `android_logger` behind `debug-validation` | the one owner of the JNI boundary; depends strictly on the application layer and never on a renderer (S-65) |
| `android-cdylib` | the Android composition root outside `crates/`: wires `android-presentation` with `vulkan-infrastructure` and exports only `JNI_OnLoad`; lib `{project}_graphics` | `android-presentation`, `vulkan-infrastructure`, `graphics-application` | the composition root S-65 keeps outside `crates/`; the only crate that names both the boundary and the renderer |
| `webgpu-infrastructure` | the WebGPU renderer and compute adapter implementing `Renderer` | `graphics-domain`, `graphics-application`, `shared-math-domain`, `shared-math-infrastructure`, `thiserror`, `wasm-bindgen-futures`, `js-sys`, `web-sys` (only the WebGPU, `OffscreenCanvas`, worker and `console` features) | the web renderer of L-150; the one owner of `web-sys` and `js-sys` (S-65) |
| `webgpu-presentation` | the `#[wasm_bindgen]` exports in `src/exports/` (`WebGpuSession`, `WebSceneBuilder`, `graphics_api_version`) | `graphics-application`, `thiserror`, `wasm-bindgen`, `wasm-bindgen-futures` | the web platform boundary; depends strictly on the application layer (S-65) |
| `webgpu-cdylib` | the web composition root outside `crates/`: wires `webgpu-infrastructure` into `webgpu-presentation` through a `#[wasm_bindgen(start)]` factory hook; lib `{project}_graphics_web` | `webgpu-presentation`, `webgpu-infrastructure`, `graphics-application`, `wasm-bindgen` | the composition root S-65 keeps outside `crates/`; wasm32-unknown-unknown only |
| `xtask` | the enforcer and the build driver | `naga` (WGSL front end; SPIR-V, WGSL and later MSL back ends), `png`, std process calls to `cargo ndk`, `wasm-bindgen`, `wasm-opt` | build-time only; never a dependency of a shipped crate |
| `metal-infrastructure` | the Metal renderer implementing `Renderer` (L-154); the later member | `graphics-domain`, `graphics-application`, `shared-math-domain`, `shared-math-infrastructure`, `objc2-metal` | iOS; created with the Swift targets (§14), not by an Android or web adoption |

The workspace has the 12 current members listed in §2.1; `metal-infrastructure` is the later member §14 creates with the Swift targets.

### 2.4 Generated and built outputs

| Output | Generator (recipe) | Committed | Drift / gate |
|---|---|---|---|
| `graphics/crates/vulkan/infrastructure/shaders/spirv/*.spv` and `graphics/crates/webgpu/infrastructure/shaders/wgsl/*.wgsl` (one run, every backend's output from the one source in `graphics/shaders/`) | `cd graphics && cargo xtask build-shaders` (`just build-graphics-shaders`): naga parses and validates each WGSL file, then writes SPIR-V 1.3 (Vulkan 1.1) and normalised WGSL; MSL joins with `metal-infrastructure` | yes | `just check-drift`; naga's version is fixed by `graphics/Cargo.lock`, so the output is reproducible |
| `android/graphics/src/main/kotlin/{project_package_path}/graphics/generated/GraphicsAbi.kt` and `android/graphics/src/test/resources/codec/*.bin` (one run, two outputs) | `cd graphics && cargo xtask export-kotlin` (`just export-graphics-kotlin`) | yes | `just check-drift` |
| `android/graphics/src/main/jniLibs/{abi}/lib{project}_graphics.so` | `just build-graphics-android` | no (git-ignored, CI-built) | `cargo xtask size-gate` and `checkGraphicsLibraries` (size, 16 KB alignment, one exported symbol) |
| `web/packages/wasm-graphics/pkg/` (`.wasm`, JS glue, `.d.ts`) | `just build-graphics-web` | no (git-ignored, CI-built) | `cargo xtask size-gate` (gzip size) |

The outputs are committed rather than built in `build.rs`, so `cargo build`, `cargo ndk` and the wasm build need no shader tool, a reviewer sees what each GPU will run, and a release build is reproducible from the lock file (D11, L-154). `.gitignore` gains `android/graphics/src/main/jniLibs/` (the path, not `*.so`, as for the core library) (change request X4).

---

## 3. Layer model

### 3.1 Layers (crates, inside the workspace)

| Layer | Crates | Analogue in rust-sdk | Holds |
|---|---|---|---|
| domain + application | `graphics-domain`, `graphics-application` | domain + application | pure data and pure functions: no I/O, no clock (time arrives as `FrameTime`), no thread, no GPU, no `unsafe` |
| renderer | `vulkan-infrastructure`, `webgpu-infrastructure` (`src/render/`) | infrastructure | one adapter per GPU API implementing `graphics_domain::render::Renderer` |
| presentation | `android-presentation`, `webgpu-presentation` (`src/exports/`) | presentation | the platform boundary: handles, status codes, panic containment; never names a renderer |
| composition root | `android-cdylib`, `webgpu-cdylib` (outside `crates/`) | composition roots | wire the presentation crate to the renderer and export the one platform entry point |
| Kotlin host | `:graphics` | kotlin-sdk's `:sdk:runtime` | the `SurfaceView`, the render thread, lifecycle, lazy load, the fallback decision |

### 3.2 Dependency directions (`design-rules/layer-dependencies.toml`)

`presentation → application → domain`; `infrastructure → domain` (and `infrastructure → application`); `graphics-domain → shared-math-domain` (the pure-std math types of §2.3) is the one workspace edge out of the domain; presentation never names infrastructure (only the composition roots wire both). Forbidden: `domain →` anything else in the workspace; `vulkan-infrastructure ↔ webgpu-infrastructure`; any crate → `xtask`. `cargo xtask check` reads `cargo metadata` and fails any other edge, and any external crate a crate names that `dependency-owners.toml` does not grant it (§5.5).

### 3.3 Composition roots

- **Android:** `android-cdylib`'s `JNI_OnLoad` (forwarded from `android-presentation`, which registers the natives and records the API version) and its factory (builds the `VulkanRenderer`, the core `Engine`, inserts the session in the handle table). Nothing else constructs a renderer.
- **Web:** `webgpu-cdylib`'s `#[wasm_bindgen(start)]` factory registering `webgpu-presentation`'s `WebGpuSession::create(canvas)` with `webgpu-infrastructure`'s renderer.
- **Kotlin:** `DefaultGraphicsRuntime`, bound by kotlin-app's `:app` DI module as `GraphicsRuntime` (change request K2); feature code sees only the interfaces.

---

## 4. Category inventory

### 4.1 `graphics-domain` (`crates/graphics/domain/src/`) and `graphics-application` (`crates/graphics/application/src/`)

| Category | Holds | Example |
|---|---|---|
| `scene/` | the retained scene: `Scene`, `SceneBuilder`, `NodeId` (generation-checked arena index), `Node`, `NodeKind` (`Group`, `Rect`, `Path`, `Points`, `Lines`, `Mesh`), `Paint` (solid, linear and radial gradient; colours as premultiplied linear RGBA `f32`), `Transform2d` | the 7×24 cells of the borrowing heatmap |
| `layout/` | pure layout of visuals into node geometry: grids, radial rings, axis scales, label anchors | `UsageRingsLayout` |
| `timeline/` | `Timeline`, `Track<P>`, `Keyframe`, `Easing` (the motion-token curves, passed in by name and parameters), `MotionPreference` (`Full`, `Reduced`: a reduced timeline jumps to its end state) | a ring sweeping from 0 to its usage fraction over 400 ms |
| `geometry/` | tessellation of paths and rounded rects into triangles, polyline stroking, bounds, hit testing | `stroke_polyline` |
| `work/` | the GPU-free description of compute work (§10.3): `ComputeKind`, `ComputeJob`, `BufferDesc`, `BufferId`, `BufferUsage`, `WorkList`, `Readback`; workgroup-size constants per kind | a `bin_2d` job that bins 50,000 host-supplied records into the 7×24 heatmap |
| `frame/` | `Engine` (scene + timelines + layout state), `FrameTime`, `FrameOutput`, `DrawList`, `DirtyRegion`, idle detection | `Engine::step` |
| `render/` | the renderer contract: `Renderer`, `RendererCaps`, `SurfaceSize`, `SurfaceRotation`, `PipelineKind` (`Render(RenderKind)`, `Compute(ComputeKind)`), `FrameStatus`, `Vertex`, `VertexSource`, `ResourceDelta` | `trait Renderer` |
| `errors/` | `CoreError` (limits, stale nodes, geometry, work) | `CoreError::LimitExceeded` |
| `constants/` | caps: `MAX_NODES`, `MAX_VERTICES_PER_FRAME`, `MAX_FRAME_UPLOAD_BYTES`, `MAX_SCENE_UPDATE_BYTES`, `GRAPHICS_API_VERSION` | |

`graphics-application` (`crates/graphics/application/src/`): `session/` (`SessionFacade` and `SessionPort`, wrapping the domain `Engine` for the presentation crates), `codec/` (the scene codec: `SCENE_CODEC_VERSION`, `decode_scene_update`, `encode_scene_update` for tests and fixtures), `compute/` (`compute/reference/`, feature `cpu-reference`, never in a release artefact: one CPU function per `ComputeKind` with the kernel's exact semantics, used by tests and golden comparison, plus the small CPU preparation a job needs — packing inputs, choosing workgroup counts), `dtos/` (the application-boundary DTOs and re-exported contract vocabulary), `errors/` (`GraphicsApplicationError`, wrapping `CoreError` and codec validation failures), `constants/` (application-boundary re-exports of `GRAPHICS_API_VERSION`, `SCENE_CODEC_VERSION` and the frame limits).

### 4.2 Renderer and binding categories

`vulkan-infrastructure` (`crates/vulkan/infrastructure/src/`): `renderer/` (`VulkanRenderer`, the `Renderer` impl), `vk/` (the only folder with `unsafe`: `instance.rs`, `device.rs`, `surface.rs`, `swapchain.rs`, `sync.rs`, `memory.rs`, `pipeline.rs`, `compute.rs`, `commands.rs`, `debug.rs`, `teardown.rs`), `shaders/` (`include_bytes!` table keyed by `PipelineKind`), `offscreen/` (headless target for golden tests), `errors/` (`VulkanError`), `constants/` (`MAX_FRAMES_IN_FLIGHT = 2`, `ACQUIRE_TIMEOUT_NS`).
`android-presentation` (`crates/android/presentation/src/`): `exports/` (`jni_onload.rs`, one file per registered native), `session/` (`SessionTable`, `Session`), `window/` (`ANativeWindow` acquisition), `status/` (`GraphicsStatus` codes), `panic/` (`contain` around every native).
`webgpu-infrastructure/src/`: `render/` (`WebGpuRenderer`), `compute/` (compute pipelines and passes), `errors/`; `webgpu-presentation/src/exports/`: `WebGpuSession`, `WebSceneBuilder`, `graphics_api_version`.

### 4.3 Kotlin categories (`:graphics`)

Public: `GraphicsRuntime`, `GraphicsSession`, `GraphicsAvailability`, `GraphicsSurface`; internal: `Default*`, `SceneEncoder`, `internal/NativeGraphics`, `generated/GraphicsAbi`. Naming and file rules are kotlin-sdk's (`file-naming.toml`, cited, never restated).

### 4.4 File and declaration naming

Rust: rust-sdk's `file-naming` rules, cited. Shaders: `shaders/render/{render_kind}.wgsl` with `vs_main` and `fs_main`, `shaders/compute/{compute_kind}.wgsl` with `cs_main`; generated outputs `{kind}.{vert|frag|comp}.spv` and `{kind}.wgsl`. Every `PipelineKind` variant has exactly one source file and one output per active backend; `cargo xtask check` fails a missing or extra file and a source whose bindings differ from the layout the kind declares in `graphics-domain` (D10).

### 4.5 The module-file rule (L-148)

`lib.rs` and every `mod.rs` hold only `mod`/`pub mod`, `use`/`pub use`, comments and attributes. There is no sanctioned macro exception in this workspace: the exported `JNI_OnLoad` lives in `android-cdylib/src/jni_onload.rs` (declared as `pub mod jni_onload` in its `lib.rs`) and delegates to `android-presentation`'s `exports/jni_onload.rs`, which owns the registration logic; each `#[wasm_bindgen]` item lives in its own file under `exports/`. Kotlin: one top-level type per file, `{Noun}.kt` the public interface and `Default{Noun}.kt` the internal implementation. `scripts/check_module_files.sh` gains the two roots (change request X7).

---

## 5. Dependency firewall

### 5.1 Principle

Every external crate has exactly one owning crate (§2.3), and no GPU or platform type crosses out of its owner. `graphics-domain` and `graphics-application` name no owner crate of `sdk/` (L-150) and no external crate beyond `shared-math-domain`, `thiserror` and the testing/dev crates of §2.3; the sdk's owner crates (`shared-*`) are never named anywhere in `graphics/` (§9.3).

### 5.2 Library shortlist (owner, purpose)

| Crate | Owner | Purpose |
|---|---|---|
| `glam` | `shared-math-infrastructure` | vectors and matrices behind the pure-std `shared-math-domain` ports; `#[repr(C)]` types that `bytemuck` can cast |
| `bytemuck` | `shared-math-infrastructure` | `Pod` derives on `Vertex` and uniform structs, so the renderers upload bytes without `unsafe` |
| `ash` | `vulkan-infrastructure` | raw Vulkan, loaded at run time (`loaded` feature, `ash::Entry::load`), never linked against `libvulkan.so` |
| `jni` | `android-presentation` | `JNIEnv`, `RegisterNatives`, direct `ByteBuffer` access |
| `ndk` (default features off) | `android-presentation` | `NativeWindow::from_surface` with RAII release |
| `log`, `android_logger` | `android-presentation`, feature `debug-validation` only (`log` shared with `vulkan-infrastructure`) | validation-layer messages to logcat in debug builds; absent from release |
| `wasm-bindgen`, `wasm-bindgen-futures`, `js-sys`, `web-sys` | `webgpu-infrastructure` (`js-sys`, `web-sys`, `wasm-bindgen-futures`), `webgpu-presentation` (`wasm-bindgen`, `wasm-bindgen-futures`), `webgpu-cdylib` (`wasm-bindgen` for the start hook) | the WebGPU and worker bindings; `web-sys` pinned exactly, since its WebGPU API is behind `web_sys_unstable_apis` |
| `png` | `shared-testing-infrastructure`, `xtask` | golden images (dev and build only) |
| `naga` | `xtask` | the shader build tool (L-154): parses and validates the WGSL source, writes SPIR-V, normalised WGSL and later MSL; never shipped (L-150 bans wgpu, not this translator) |
| `criterion` | `graphics-domain` and `graphics-application` (dev-dependency) | CPU step benchmarks (§15.4) |

### 5.3 Banned (scanned for)

`wgpu`, `wgpu-*`, `gfx-hal`, `glow`, `glutin`, `winit`, `raw-window-handle` (no windowing layer: the host owns the window), `vulkano`, `tokio`, `async-std`, `reqwest`, `hyper`, any `serde` (the codec is hand-written and versioned, §10.4; the sdk's one serde owner is not reachable from here), `uniffi`, `cbindgen`, any crate of `sdk/`, `backend/` or `contracts/`, any shader-compiler crate in a shipped crate (`shaderc`, `naga` outside `xtask`), and any second shader source language (GLSL, HLSL, hand-written MSL or SPIR-V assembly; L-154).

### 5.4 Unsafe policy

- `graphics-domain`, `graphics-application`, `shared-math-domain`, `shared-math-infrastructure`, `shared-testing-infrastructure`, `xtask`: `#![forbid(unsafe_code)]`.
- `webgpu-infrastructure` and `webgpu-presentation`: `#![deny(unsafe_code)]` at the crate root; no hand-written `unsafe` (the `#[wasm_bindgen]` expansions are the macro's, not ours; `cargo xtask check` greps the source for the `unsafe` keyword and fails on any hit).
- `vulkan-infrastructure` (the owner-style boundary around `ash`): `unsafe` only under `src/vk/`; `ash` types are `pub(crate)` and never appear in the public API, which is `VulkanRenderer` (implementing `Renderer`), `VulkanConfig` and the `NativeWindowHandle` newtype. `NativeWindowHandle::from_raw` is the one `pub unsafe fn`; its `# Safety` doc states the contract (a valid `ANativeWindow*` with an acquired reference that outlives the surface built from it). Every Vulkan object is wrapped in an RAII owner whose `Drop` destroys it, and the destruction order is written in one place (`vk/teardown.rs`, waited on `vkDeviceWaitIdle`).
- `android-presentation` and `android-cdylib`: `unsafe` only under `android-presentation`'s `src/exports/` and `src/window/`, and `android-cdylib`'s `src/`; every registered native body runs inside `panic::contain` (`std::panic::catch_unwind`), which returns `GraphicsStatus::PANIC` and poisons the session (the next call returns `INVALID_HANDLE`, and the Kotlin host falls back). The release profile keeps `panic = "unwind"` for that reason (D12).
- Workspace lints (`[workspace.lints]`): `unsafe_op_in_unsafe_fn = "deny"`, `clippy::undocumented_unsafe_blocks = "deny"`, `clippy::multiple_unsafe_ops_per_block = "deny"`, `clippy::missing_safety_doc = "deny"`. Every `unsafe` block carries one `// SAFETY:` line naming the invariant and where it is established (for example `// SAFETY: fence was created on self.device and is not in use: wait_for_fences returned for it above`).
- Handles across JNI are not raw pointers: a `jlong` is an index plus generation into `SessionTable`, so a stale or forged handle returns `INVALID_HANDLE` instead of dereferencing freed memory (D5).

### 5.5 Enforcement

`cargo xtask check` (run by the `graphics` fan-out `lint`): the edges of §3.2 over `cargo metadata`; `dependency-owners.toml` grants (§5.2) over each crate's normal, build and dev dependencies; the banned list of §5.3 over `cargo tree --target all`; the `unsafe` placement and `// SAFETY:` rules of §5.4 (the clippy lints plus a folder check); the shader set and binding-layout checks of §4.4; the exported-symbol check of `lib{project}_graphics.so` (`llvm-nm -D --defined-only` lists exactly `JNI_OnLoad`). `scripts/check_boundaries.sh` covers the cross-workspace edges (§9.3).

---

## 6. Element types and comment syntax

### 6.1 Element mapping

Rust elements take rust-sdk's element files unchanged (`module.toml` `//!`, `struct`/`enum`/`trait`/`impl`/`trait_impl`/`method`/`function` `/* */`, `inline-field`/`inline-variant`/`inline-constant` `///`); Kotlin elements take kotlin-sdk's (KDoc blocks). One element file is new and lives in this target's own `comment-structures/shaders/`, because `_element_map.toml` has no WGSL column and none is proposed (shaders are one target's files, P12): `wgsl-module.toml` (a `//` header block at the top of each source `.wgsl`, plus a `//` line above each entry point and each binding). naga's outputs carry no stakeholder block (§6.2).

### 6.2 Rendering rules

As rust-sdk §6 and kotlin-sdk §6. Shader headers use `//` lines only (block comments are legal in both languages, but a `//` header survives every preprocessor and minifier the build uses). The generated `.spv`, the normalised `.wgsl` (naga drops comments, so xtask prepends the banner), the later `.metal` and `GraphicsAbi.kt` carry the generated-file banner of `generated-artefacts`, not the stakeholder block.

### 6.3 Stakeholder metadata block

Every element template ends with one `[[sections]] type = "include" path = ".code-generation-config/stack/_cross_target/comment-structures/_stakeholder_metadata.toml"` entry where rust-backend puts order 9; the generator expands the eight lines from `config/developer.toml`, `config/reviewer.toml` and `config/mode.toml`, dates written like `27th-Oct-2026`. A trait, as the generator renders it (synthetic):

```rust
/*
Purpose: The boundary between the platform-neutral frame model and one GPU API. graphics-domain
produces a DrawList of plain vertices, indices and pipeline kinds for each frame; a renderer
uploads it and draws it with its own API (Vulkan on Android, WebGPU on the web). The trait names
no GPU type, so a host's borrowing heatmap renders from the same DrawList on both.

Contract:
- resize is called before the first render and after every surface size change
- surface_size is the target's own size and pre-rotation, which a resize or a render that
  recreated the target may change: the binding lays each frame out on it, so the projection and
  the scissor turn by the rotation the target was created with
- render never blocks longer than one acquire timeout; a lost surface or device is a FrameStatus
- upload receives every resource change queued since the last submitted frame: a frame the
  renderer did not submit is delivered again with the same changes first

Errors:
- Self::Error carries the backend's own failure; FrameStatus::DeviceLost and SurfaceLost are not
  errors but states the binding acts on

Thread Safety:
- Not Send across frames by contract: the binding calls every method from its one render thread

Created_on: 27th-Oct-2026
Created_by: {developer.name}
Updated_on: N/A
Updated_by: N/A
Reviewed_by: Tech Lead
Review_date: N/A
Domain_expert: Product Owner
Related_tickets: N/A
*/
pub trait Renderer { /* … */ }
```

(`{developer.name}` stands for the value the generator reads from `config/developer.toml`.)

### 6.4 Section sets per element (added to the rust-sdk and kotlin-sdk sets)

- Every `function`/`method` containing `unsafe`, and every `unsafe fn`: `Safety` (the invariants the caller upholds, the `// SAFETY:` lines it relies on), required.
- `vulkan-infrastructure` `struct`/`impl` of a Vulkan owner: `Lifetime & Teardown` (what it owns, what must be destroyed first, which fence or idle wait guards it), `GPU Synchronisation` (semaphores, fences, barriers it records or waits on).
- `android-presentation` `function` (each registered native): `JNI Signature` (as `RegisterNatives` declares it), `Calling Thread` (the render thread only, or any thread for `nativeApiVersion`), `Panic Safety`, `Status Codes`.
- `graphics-domain` `method` of `Engine` and `layout` functions: `Frame Budget` (the CPU cost per frame against §17, and the cap constant that bounds it), `Determinism` (same inputs and `FrameTime` give the same `DrawList` and `WorkList`).
- `graphics-domain` `ComputeKind` variants and `graphics-application` `compute/reference/` functions: `Kernel Semantics` (inputs, outputs, element types, the exact rule the GPU kernel and the CPU reference both follow), `Tolerance` (exact for integer outputs, the stated relative error for float outputs), `Workgroup` (size and the dispatch-count formula).
- `webgpu-presentation` exports: `JS Signature`, `Worker Only` (the export runs in the dedicated worker), `Device Loss`.
- Kotlin `GraphicsSession`/`DefaultGraphicsSession`: `Lifecycle` (which surface and lifecycle callbacks drive which native call), `Threading`.
- `wgsl-module.toml`: `Pipeline` (the `PipelineKind`), `Entry Points`, `Bindings` (group, binding, type, read or read-write), `Inputs & Outputs` (locations and formats; for compute, the buffers read and written), `Portability` (features avoided because a back end cannot translate them: no float atomics, no subgroup operations, `f16` only behind a capability), `Reference` (for a compute kind, the CPU reference function), then the stakeholder lines.
- Word minimums copy the rust-backend analogue per section, as rust-sdk §8 does; `Safety` takes 20 words minimum.

---

## 7. File inventory (the `graphics/` config folder; estimates, fixed at generation)

| Sub-folder | Files (estimate) | Contents |
|---|---|---|
| `folder-structures/` | 15 | `workspace.toml` (§2.1), `android_project.toml` (§2.2), one file per crate (`core`, `application`, `testing`, `render_vulkan`, `android`, `render_webgpu`, `xtask`, `render_metal` marked not yet created), `shaders.toml`, `shader_outputs.toml`, `generated.toml`, `dependency_owner.toml` |
| `design-rules/` | 33 | `_cross_cutting/` (`external-crates.toml`, `unsafe-policy.toml`, `no-inline-literals.toml`, `file-naming.toml` citing rust-sdk, `performance-budgets.toml`, `adoption-rule.toml`), `layer-dependencies.toml`, `core/` (`scene`, `timeline`, `layout`, `geometry`, `work-description`, `cpu-reference`, `frame`, `render-contract`, `codec`), `vulkan/` (`instance-device`, `swapchain`, `synchronisation`, `memory`, `pipelines`, `compute`, `validation`, `device-loss`), `android/` (`jni-boundary`, `session-table`, `surface-lifecycle`, `native-library`), `web/` (`webgpu-renderer`, `webgpu-compute`, `worker-exports`, `wasm-build`), `shaders/` (`wgsl-source`, `naga-translation`), `testing/` (`golden-images`, `compute-reference`, `benchmarks`) |
| `code-structures/` | 24 | `rust/` templates per category of §4.1–§4.2 with full commented `output_example`s (the `Renderer` trait, `Engine::step`, a `ComputeKind` with its CPU reference, a `vk/` owner with `Drop`, a Vulkan compute dispatch with its barrier, a registered native, a `#[wasm_bindgen]` export), `kotlin/` (`GraphicsSurface`, `DefaultGraphicsSession`), `shaders/` (a render WGSL module, a compute WGSL module) |
| `comment-structures/` | 57 | the rust-sdk Rust element files for the four layers of §3.1, the kotlin-sdk Kotlin element files for `:graphics`, `shaders/wgsl-module.toml` |
| `compliance-test-prompts-for-llm-agent/` | 1 | `design-rules-compliance-prompts.md`, scan roots `graphics/crates/**`, `graphics/xtask/`, `android/graphics/**`, `android/build-logic/convention/src/main/kotlin/graphics/` |

About 130 files ; `mirror = false` (no `shared/_template` mirror: the workspace has no business modules).

---

## 8. Depth calibration

Generated files match the rust-sdk files of the same role in depth and tone: `stack/rust-sdk/design-rules/_cross_cutting/dependencies/external-dependency-wrapping.toml` for `external-crates.toml` and `unsafe-policy.toml`; rust-sdk's `ffi/` and `c-abi-conventions` files for `jni-boundary.toml` (the panic, handle and status rules); kotlin-sdk's `ffi/native-libraries.toml` for `native-library.toml`; rust-backend's `no-inline-literals.toml` (forbidden patterns with ❌/✅ pairs) for the shader rules; rust-sdk's `code-structures` error and service templates for the Rust templates. The Vulkan rules carry worked examples in the neutral library-lending sample domain (the usage-rings frame: acquire, record, submit, present, with the fence and semaphores named).

---

## 9. Boundary obligations (from `stack/_cross_target/`)

### 9.1 Obligations per contract

| Concern | What graphics honours | Owner |
|---|---|---|
| Wire contract, single client path | None of its code speaks to the backend; it holds no network client at all | `_cross_target` |
| Model opacity | The `[grep_patterns]` scan covers both roots; nothing here names a model or provider | `_cross_target` |
| Security and privacy | No user content enters (§1): hosts pass numbers and anchors; the debug-only validation logs carry Vulkan object names, never data; release builds log nothing; Play's 16 KB page rule and the "no code loaded from outside the APK" rule apply to `lib{project}_graphics.so` | `_cross_target` |
| Redaction | Nothing to redact: no text and no user identifiers cross in (L-154: the stack never draws text); the rule's logging and export clauses bind, `[redaction_points]` does not (§9.2, open item O1) | `_cross_target` |
| Observability | Status codes and frame statistics only (frame time, GPU time when the device reports timestamps, dropped frames), handed to the host, which logs them under its own allow-list; no correlation id is needed because no operation crosses the wire | `_cross_target` |
| Versioning | Two new seams: `jni-graphics` (`GRAPHICS_API_VERSION`, compared by `NativeGraphics.load()` with `GraphicsAbi.API_VERSION`, mismatch → `Unsupported(VersionMismatch)`) and `wasm-graphics` (`graphics_api_version()` compared by `packages/wasm-graphics` on worker start); `SCENE_CODEC_VERSION` travels in every scene update | `_cross_target` |
| Generated artefacts | §2.4 rows: committed, generated by one recipe, drift-checked | `_cross_target` |
| Product scope | Adopted per feature in `_cross_target` §1.1 only, under the adoption rule | `_cross_target` |

### 9.2 Registry row and scope verdicts (onboarding steps 3–5)

Registry row (`repo.toml [targets.graphics]`): `roots = ["graphics/", "android/graphics/", "android/build-logic/convention/src/main/kotlin/graphics/"]`, `languages = ["rust", "kotlin"]` (WGSL is an asset of this target's own comment and design rules, not a registry language, so no `_cross_target` `[coverage]` table owes a shader cell), `builds = ["graphics", "android"]`, `status = "later"` until the `graphics/` config folder exists, `mirror = false`. `[tree] root_entries` gains `"graphics/"`. `[workspaces.graphics]` is added beside the three workspaces (`root_package` none, `artefacts = ["lib{project}_graphics.so", "{project}_graphics_web_bg.wasm"]`, `contracts_path_dependencies = []`, lock file committed, `target = "graphics"`). `[dependency_flow.edges]`: `graphics → none`; `kotlin-app → graphics` (Gradle project `:graphics` from `android/feature/*` and `:app` only); `react-web → graphics` (the built `pkg/` only, as react-web §9.2 already proposes under the id `graphics-core`, renamed by change request W1).

The id is `graphics`, not L-150's working name `graphics-core`: the target owns the 12-member workspace of §2.1 and a Kotlin project, and L-150's one shared crate is split by S-65 into `graphics-domain` and `graphics-application`, so no crate is named `graphics-core` (L-154 records the id).

| Rule (`rule_id`) | Verdict for `graphics` | Reason |
|---|---|---|
| `cross-target-rules` | binds | every registry id |
| `monorepo-layout` | binds; `[android_build]` binds it | `:graphics` is a project of the one Gradle build (§2.2) |
| `contracts-workspace` | excludes | L-154; §2.2: `graphics/` declares no path dependency on `contracts/`, and its inputs are plain numbers converted by the host (§1) |
| `cross-workspace-owners` | binds; `[banned.rust_workspaces]` binds (a Cargo workspace); `[banned.model_provider]`, `[banned.any_client]` and `[banned.single_client_path]` bind (no client of any kind, §1); `[banned.android_manifests]` binds (`:graphics` has no manifest file, §2.2) | safety-critical scopes: all bound, no exclusion needed |
| `generated-artefacts` | binds | §2.4 rows |
| `project-identity` | binds | `{project}_graphics`, `{project_package}.graphics`, `{Project}GraphicsLibraryPlugin` are derived-identifier positions (change request X6) |
| `naming-translation` | binds | owes no new column: `rust` and `kotlin` exist |
| `principle-matrix` | binds P1–P10, P12, P13; excludes it from P11 | P11: L-154; §1: like `contracts/`, the workspace has no business modules for features to meet through; it is adopted per feature by the hosts |
| `wire-contract` | excludes | L-150, L-154; D3: no owner crate and no network crate in the closure; the backend is never reached from here |
| `model-opacity` | binds; `[grep_patterns]` binds it | safety-critical; scan roots of §7 |
| `uniffi-contract` | excludes | L-155; §9.2.3: the Android boundary is JNI with `RegisterNatives`, not UniFFI (§11.1) |
| `c-abi-contract` | excludes | L-155; §9.2.4: no C header is generated and no C host links `lib{project}_graphics.so`; its one export is `JNI_OnLoad` |
| `versioning-compatibility` | binds | two `[[seams]]` rows, `jni-graphics` and `wasm-graphics` (change request X5) |
| `shared-vocabularies` | excludes | L-154; §9.2.8: no wire vocabulary crosses into this target |
| `error-code-registry` | excludes | L-154; §9.2.8: a graphics failure never reaches the wire or the user as a code; the host falls back to its platform-default visual and logs the `GraphicsStatus` name |
| `security-privacy` | binds; `[play_policy]` **excludes it** (S-50) | the `.so` ships in the app bundle (§11.6), so the 16 KB page rule lives in `generated-artefacts.toml [page_alignment]`, not `[play_policy]`; graphics/ has no Android manifest or Play surface |
| `redaction` | binds; `[redaction_points]` **excludes it** | safety-critical inner scope: no user text or identifier enters (§1; L-154: no text drawn), so there is nothing to redact at a point; the logging clauses still bind. §7.2.1 requires a ledger row whose text names `graphics` and this scope; L-154 as recorded does not name it, so `check_config.py` check 10 will fail until the owner amends L-154 or records a row for it (open item O1) |
| `observability-correlation` | binds | §9.1 row |
| `cross-language-comments` | binds | the `rust` and `kotlin` rows apply; shader comment files live in this target's folder (§6.1) |
| `feature-scope` | binds | adoption is per feature of §1.1 |

### 9.3 Forbidden edges (graphics's part of `[forbidden_edges]`)

As Cargo path or manifest edges: `graphics/ → sdk/`, `→ backend/`, `→ contracts/`, `→ c/`, `→ workers/`, `→ web/`, `→ android/`; and `sdk/`, `backend/`, `contracts/`, `c/`, `workers/` → `graphics/`. `web/ → graphics/` as source (react-web reaches only `web/packages/wasm-graphics/pkg/`, the built output). In Gradle: `:graphics →` any `:sdk:*`, `:core:*`, `:feature:*`, `:app`; any `:sdk:*` project → `:graphics` (the device core never draws); `android/core/*` → `:graphics` (only features and the app wire it); a direct dependency on the `.so` or a `jniLibs` copy anywhere but `android/graphics/src/main/jniLibs/`. `System.loadLibrary("{project}_graphics")` outside `:graphics`. The sdk's rules on `extern "C"` (exports only in `shared-cabi-bindings`, import blocks only in `shared-native`) are scoped to `sdk/`; in `graphics/` the equivalent is §5.4–§5.5 (one export, `JNI_OnLoad`; no hand-written `extern` block) (change request X2).

### 9.4 Change requests this blueprint raises (never applied silently)

Against `_cross_target`:

- **X1** Onboarding steps 3–5: the registry row, `[tree] root_entries` `"graphics/"`, `[workspaces.graphics]`, the three `[dependency_flow.edges]` entries of §9.2, a verdict for `graphics` in every scope of §9.2, `[justfile_recipes.fan_out.graphics]` and `[ci.jobs.graphics]` (§16) when the row turns active, `android` fan-out `contributors += ["graphics"]` and `checkGraphicsLibraries` in its `lint` line.
- **X2** `[forbidden_edges]` of §9.3, and scoping the two `extern "C"` placement rules to `sdk/` explicitly.
- **X3** `[android_build]`: `include(":graphics")` in `settings.gradle.kts`; catalog rows only for what `:graphics` adds (none beyond Compose UI and lifecycle, which the catalog has).
- **X4** `generated/artefacts.toml`: the §2.4 rows and a `[graphics]` table (`abis`, `so_size_budget_bytes`, `wasm_gzip_budget_bytes`, `page_alignment_bytes` cited from `[android]`, `vulkan_api_version = "1.1"`, `spirv_version = "1.3"`, `shader_source = "graphics/shaders/"`); the `.gitignore` line.
- **X5** `versioning-compatibility.toml [[seams]]`: `jni-graphics` and `wasm-graphics`.
- **X6** `project-identity.toml [enforcement] positions`: `{project}_graphics`, `lib{project}_graphics.so`, `{project}_graphics_web`, `{project}.graphics.library`.
- **X7** `scripts/check_module_files.sh` roots and `scripts/check_boundaries.sh` Gradle and Cargo reads for the new roots.
- **X8** `[justfile_recipes.by_workspace]` (§16.1) and `check-drift`'s list (§2.4).

Against `kotlin-app`:

- **K1** A graphics rule (L-150 names "kotlin-app graphics rules"): Compose animation, `Canvas` and AGSL `RuntimeShader` first; `:graphics` only under the adoption rule; a feature that adopts it keeps its Compose version as the `GraphicsSurface` fallback; text, semantics and the data-table alternative stay in Compose (§11.2).
- **K2** `:app`'s DI module binds `GraphicsRuntime` to `DefaultGraphicsRuntime` (one line, created with the first adoption).
- **K3** `:baselineprofile`: a journey with `FrameTimingMetric` over each adopting screen (§15.4); `check16KbAlignment` already covers the merged bundle; `performance.toml [budgets]` notes that the AAB per-ABI budget now includes `lib{project}_graphics.so`.

Against `kotlin-sdk`: none. `:graphics` is not an sdk project and `checkNativeLibraries` keeps reading only `lib{project}_core.so` (L-14 unchanged).

Against `react-web`:

- **W1** Rename the target id `graphics-core` to `graphics` in §2.4, §9.2, §11.4 and X9; rename the recipe `build-wasm-graphics` to `build-graphics-web` (§16.1), and `cargo xtask build-wasm-webgpu` to `cargo xtask build-web`.
- **W2** `packages/wasm-graphics` compares `graphics_api_version()` on worker start (the `wasm-graphics` seam, X5) and calls the `WebSceneBuilder` export instead of encoding bytes (§13.2).
- **W3** Q16 is answered by L-154: one WGSL source translated by naga, not shaders per backend; react-web §11.4's "Shaders" bullet and D25 cite L-154, and its tests gain the compute golden of §15.2. §11.4's "heavy compute of `graphics-core`" now runs as GPU compute described by `graphics-domain` (L-154).

---

## 10. The `graphics-domain` and `graphics-application` public API

### 10.1 Scene description

A retained scene graph built once and patched: `SceneBuilder::new(limits)` → `add(parent, NodeKind, Paint, Transform2d) -> NodeId`, `set_paint`, `set_transform`, `set_points(NodeId, &[f32])` (interleaved x, y), `remove`; `build() -> Scene`. `NodeId` is a generation-checked index, so a stale id is an error, never a wrong node. Caps (`MAX_NODES`, `MAX_VERTICES_PER_FRAME`) are checked at insertion and return `CoreError::LimitExceeded`. Visual layouts in `layout/` (`HeatmapLayout`, `UsageRingsLayout`, `FineStripLayout`) take plain data (`&[f32]`, row and column counts, a `SurfaceSize`) and write nodes into a builder; they also return `LabelAnchor { id: u32, x, y, align }` values for the host's text overlay.

### 10.2 Timelines and frame stepping

`Timeline` holds `Track<P>`s over animatable properties (`Opacity`, `Transform`, `SweepFraction`, `PaintMix`), each a list of `Keyframe { at_ms, value, easing }`; `Easing` is the host's motion token resolved to a cubic-bézier or spring parameter set (the host passes the numbers, so tokens stay in one place, P3). `Engine` owns a `Scene`, its timelines and a `MotionPreference`:

```rust
impl Engine {
    pub fn new(scene: Scene, motion: MotionPreference) -> Self;
    pub fn apply(&mut self, update: SceneUpdate) -> Result<(), CoreError>;     // from the codec or a builder
    pub fn play(&mut self, timeline: Timeline, start: FrameTime);
    pub fn step(&mut self, now: FrameTime, surface: SurfaceSize) -> FrameOutput<'_>;
    pub fn hit_test(&self, x: f32, y: f32) -> Option<NodeId>;
}
pub struct FrameOutput<'a> { pub work: &'a WorkList, pub draw_list: &'a DrawList, pub resources: ResourceDelta<'a>, pub dirty: DirtyRegion, pub idle: bool }
```

`step` is deterministic: the same scene, timelines and `FrameTime` produce the same `WorkList` and `DrawList` byte for byte, which makes the core snapshot tests and the cross-backend golden tests possible. `idle == true` when no timeline is running and nothing changed since the last frame: the host then stops requesting frames (no continuous rendering, D8). `FrameTime` is monotonic nanoseconds from the host (Choreographer's frame time on Android, `requestAnimationFrame`'s timestamp on the web); the core reads no clock.

### 10.3 The renderer trait boundary

```rust
pub trait Renderer {
    type Error: std::error::Error + 'static;
    fn capabilities(&self) -> RendererCaps;                    // max texture size, msaa samples, timestamp support
    fn resize(&mut self, size: SurfaceSize) -> Result<(), Self::Error>;   // the host's physical pixels, no turn
    fn surface_size(&self) -> Option<SurfaceSize>;             // the next frame's target: its pixels and pre-rotation
    fn upload(&mut self, delta: &ResourceDelta<'_>) -> Result<(), Self::Error>;
    fn render(&mut self, frame: &FrameOutput<'_>) -> Result<FrameStatus, Self::Error>;  // the frame's compute jobs, then its draws
    fn compute(&mut self, work: &WorkList) -> Result<(), Self::Error>;                    // compute only, no surface
    fn poll_readback(&mut self, id: BufferId) -> Result<Option<Vec<u8>>, Self::Error>;    // never blocks
    fn frame_stats(&self) -> FrameStats;                       // cpu_ns, gpu_ns and compute_ns (when supported), dropped
}
pub enum FrameStatus { Presented, Skipped, SurfaceLost, DeviceLost }
```

`resize` passes the host's physical pixels and never a turn (`SurfaceRotation::Identity`); the backend recreates its target at that size with its own transform. `surface_size` is the surface the next frame is laid out for: the target's physical pixels as the user sees them and the clockwise turn its content is pre-rotated by (the swapchain's `preTransform` on Vulkan, §12.2; always `Identity` on WebGPU), `None` while no target can be drawn. A `resize`, or a `render` that recreated the target (a suboptimal or out-of-date swapchain, which is how a half turn arrives), changes it, so the binding passes it to `Engine::step` for every frame, its last `resize` size while it is `None`. `SurfaceSize::clip_transform()` turns every draw and `Rect::scissor` every clip by that rotation: a pre-rotated target receives its content already turned, and a layout never turns its own geometry.

```rust
// render/ and work/ (plain data; L-154: compute work is described, never executed, by graphics-domain)
pub enum PipelineKind { Render(RenderKind), Compute(ComputeKind) }
pub enum RenderKind { SolidFill, Gradient, Points, Lines, Mesh, Composite }
pub enum ComputeKind { Bin2d, MinMaxDecimate, PrefixSum, ForceStep, RingTessellate }
pub struct BufferDesc { pub id: BufferId, pub size: u64, pub usage: BufferUsage }   // Storage, Uniform, Vertex, Index, Readback (flags)
pub struct ComputeJob { pub kind: ComputeKind, pub reads: Vec<BufferId>, pub writes: Vec<BufferId>, pub workgroups: [u32; 3], pub params: UniformBlock }
pub struct WorkList { pub buffers: Vec<BufferDesc>, pub uploads: Vec<(BufferId, Range<u64>)>, pub jobs: Vec<ComputeJob>, pub readbacks: Vec<BufferId> }
pub enum VertexSource { DrawList(Range<u32>), Buffer { id: BufferId, count: u32 } }  // a draw may consume a compute output
```

`compute` runs a `WorkList` with no surface (headless jobs and tests); `poll_readback` never blocks, because WebGPU's `mapAsync` and Metal's completion handlers are asynchronous, and a readback is never on the frame path. Inside `render`, a backend runs the frame's `WorkList` jobs in order before the draws, with the barriers its API needs (§12.3); the core states only which job reads and writes which buffer. `RendererCaps` gains `max_storage_buffer_bytes`, `max_workgroup_invocations` and `max_workgroups_per_dimension`; a `ComputeJob` that exceeds them is split under `graphics-domain`'s work rules, as prepared by `graphics-application`, before it reaches a backend. Every `ComputeKind` declares its workgroup size (64, within every back end's minimum limit), its binding layout and its CPU reference function in `graphics-application`'s `compute/reference/` (feature `cpu-reference`), which states the exact semantics: integer kernels are exact, float kernels fix their reduction order and use no float atomics, so a GPU result is comparable with the CPU reference (§15.2).

What the trait does not contain: any handle, format, queue, buffer object, bind group or shader type (a `BufferId` is an index the core assigns). `DrawList` is plain data: `Vec<Vertex>` (`#[repr(C)]`; its `bytemuck::Pod` upload adapters live in `shared-math-infrastructure`, never in `graphics-domain`), `Vec<u32>` indices, and `DrawCommand { pipeline: PipelineKind, index_range, clip: Option<Rect>, uniforms: UniformBlock }`. Each backend maps a `PipelineKind` to its own pipeline and shader; a new visual effect or kernel is a new `RenderKind` or `ComputeKind` variant with its WGSL file, its CPU reference (for compute) and the regenerated outputs in the same PR (§4.4). Colour: premultiplied linear RGBA in, sRGB-encoded attachments out on both backends (Vulkan `*_SRGB` swapchain formats; WebGPU a `-srgb` view format), so blending matches across platforms.

### 10.4 Scene codec (the Android update path)

On Android one JNI call per scene update carries a direct `ByteBuffer`: a little-endian, length-prefixed, versioned encoding of `SceneUpdate` (header `SCENE_CODEC_VERSION: u16`, then tagged operations: add node, set paint, set transform, set points, remove, play timeline). `graphics_application::codec` (in `graphics-application`) is the decoder and the reference encoder; `SceneEncoder.kt` is the Kotlin encoder. Parity is mechanical: `cargo xtask export-kotlin` writes `GraphicsAbi.kt` (codec version, operation tags, status codes, API version) and a set of fixture files (`codec/*.bin`) encoded by the Rust encoder from the shared test scenes; the Kotlin JVM test encodes the same scenes and compares bytes. The decoder rejects an unknown version, an unknown tag, a length over `MAX_SCENE_UPDATE_BYTES` or a truncated operation with a `GraphicsApplicationError`, never a panic (fuzzed, §15.1). The web needs no codec: the worker calls the `WebSceneBuilder` export directly (W2).

### 10.5 Errors

`CoreError` (`LimitExceeded { cap }`, `StaleNode`) in `graphics-domain` and `GraphicsApplicationError` (wrapping `CoreError` and the codec failures) in `graphics-application`; `VulkanError` and `WebGpuError` in the renderers; the bindings map each to one `GraphicsStatus` code (`OK`, `SURFACE_LOST`, `DEVICE_LOST`, `UNSUPPORTED`, `INVALID_HANDLE`, `CODEC_MISMATCH`, `LIMIT_EXCEEDED`, `PANIC`), generated into `GraphicsAbi.kt` and returned as an `Int` across JNI, as a typed JS error on the web.

### 10.6 Adoption mechanics

The first adopting feature creates the workspace, the crates it needs (always `graphics-domain` and `graphics-application`; `vulkan-infrastructure`, `android-presentation` and `android-cdylib` for an Android feature; `webgpu-infrastructure`, `webgpu-presentation` and `webgpu-cdylib` for a web feature) and the Kotlin project or the web package, and every renderer it creates carries the compute path from the start (L-154), even if its first feature dispatches no job; a later feature adds a layout and, when needed, a `RenderKind` or `ComputeKind`. `metal-infrastructure` is created with the Swift targets, not by an Android or web adoption.

---

## 11. Android integration

### 11.1 The boundary: JNI with `RegisterNatives`, not UniFFI (L-155, decided)

UniFFI's Kotlin bindings go through JNA and cannot pass an `android.view.Surface`: turning a `Surface` into an `ANativeWindow` needs `ANativeWindow_fromSurface(JNIEnv*, jobject)`, so a JNI entry point is required anyway. The per-frame call (`nativeFrame`) is also the hottest crossing in the app, and a JNI call is cheaper than JNA's reflective dispatch. The surface is small and stable (ten functions), so UniFFI's generator buys little. `RegisterNatives` from `JNI_OnLoad` (instead of `Java_…` symbol names) keeps `JNI_OnLoad` the only exported symbol, keeps the package token out of Rust symbol names, and fails at load, not at first call, when a signature is wrong. Registered natives (`internal/NativeGraphics.kt`, `external fun`):

| Native | Thread | Effect |
|---|---|---|
| `nativeApiVersion(): Int` | any | returns `GRAPHICS_API_VERSION` |
| `nativeCreate(cacheDir: String, debug: Boolean): Long` | render | builds instance and device lazily on first surface; returns a handle |
| `nativeSurfaceCreated(h: Long, surface: Surface): Int` | render | acquires the `ANativeWindow`, creates `VkSurfaceKHR` and the swapchain |
| `nativeSurfaceChanged(h: Long, width: Int, height: Int): Int` | render | recreates the swapchain at the new size and transform |
| `nativeSurfaceDestroyed(h: Long): Int` | render | waits idle, destroys swapchain and surface, releases the window, before returning |
| `nativeApplyScene(h: Long, update: ByteBuffer, length: Int): Int` | render | decodes and applies a `SceneUpdate` |
| `nativeFrame(h: Long, frameTimeNanos: Long): Int` | render | `Engine::step` + `Renderer::render`; returns the status, bit 16 set when idle |
| `nativeFrameStats(h: Long, out: LongArray): Int` | render | cpu, gpu, dropped |
| `nativeTrimMemory(h: Long, level: Int): Int` | render | frees caches and staging memory |
| `nativeDestroy(h: Long)` | render | drops the session; the handle becomes invalid |

### 11.2 The Kotlin project `:graphics`

`GraphicsRuntime.availability(): GraphicsAvailability` (suspend, on `Dispatchers.Default`): checks `PackageManager.FEATURE_VULKAN_HARDWARE_VERSION` ≥ 1.1 (`0x401000`), loads the library (§11.3), compares the API version, and caches the answer for the process. `GraphicsSurface(session, modifier, fallback)` is a composable: when the runtime is `Available` it hosts a `SurfaceView` through `AndroidView`, otherwise it renders `fallback()` (the feature's Compose version). The feature keeps text, semantics and the accessible data-table alternative in Compose, drawn over or beside the surface from the label anchors (K1). `GraphicsSession` (`applyScene`, `play`, `start`, `stop`, `close`, `stats: StateFlow<FrameStats>`, `failures: Flow<GraphicsStatus>`) is the one handle a feature's view model holds; on `DEVICE_LOST` twice or any `PANIC`, the session reports `Unsupported` and `GraphicsSurface` switches to the fallback for the rest of the process.

### 11.3 Loading the `.so` lazily

`NativeGraphics.load()` calls `System.loadLibrary("{project}_graphics")` once, on first `availability()`, never at process start or in `Application.onCreate`; it catches `UnsatisfiedLinkError` (missing ABI split, failed `JNI_OnLoad`) and returns `Unsupported(MissingLibrary)`. A screen that never adopts graphics never maps the library. Play Feature Delivery (an on-demand module) is not used at launch.

### 11.4 Lifecycle

| Event | Kotlin source | Native call | Renderer effect |
|---|---|---|---|
| surface created | `SurfaceHolder.Callback.surfaceCreated` | `nativeSurfaceCreated` | window acquired, `VkSurfaceKHR`, swapchain |
| size or quarter turn | `surfaceChanged` | `nativeSurfaceChanged` | `resize` to the host's physical pixels: swapchain recreated (`oldSwapchain` passed) at the new size with the current transform; `surface_size` reports the new turn |
| half turn | none: the size does not change | `nativeFrame` | the present returns `VK_SUBOPTIMAL_KHR` (or the acquire `VK_ERROR_OUT_OF_DATE_KHR`); the swapchain is recreated with the new transform and the next frame is laid out on the new `surface_size` |
| surface destroyed | `surfaceDestroyed` (blocks until the render thread confirms) | `nativeSurfaceDestroyed` | `vkDeviceWaitIdle`, swapchain and surface destroyed, window released, then the callback returns |
| pause | lifecycle `ON_STOP` | none: the Choreographer callback is removed | no frames; device and pipelines kept |
| resume | lifecycle `ON_START` | `nativeFrame` on the next vsync | frames resume; an out-of-date swapchain is recreated on acquire |
| memory pressure | `onTrimMemory` | `nativeTrimMemory` | staging buffers and the pipeline cache's in-memory copy freed |
| device lost | a `DEVICE_LOST` status | `nativeDestroy` then `nativeCreate` once | full re-creation; a second loss → `Unsupported(DeviceLost)` and the fallback |
| view detached | `onDetachedFromWindow` / `close()` | `nativeDestroy` | everything dropped; the pipeline cache written to `cacheDir` |

### 11.5 Threading

`DefaultGraphicsSession` owns one `HandlerThread` per session, the render thread; every native but `nativeApiVersion` is called on it, and the Rust side holds no thread, no runtime and no lock beyond the handle table's. Frames are driven by `Choreographer.postFrameCallback` on that thread and stop when `nativeFrame` reports idle; `applyScene` or `play` re-arms the callback. `surfaceDestroyed` posts to the render thread and waits on a latch, because the window must be released before the callback returns.

### 11.6 Packaging

`lib{project}_graphics.so` is built by `just build-graphics-android` (`cargo ndk`, the ABIs of `generated/artefacts.toml [graphics] abis`, minimum API from `[android] min_sdk`) into `android/graphics/src/main/jniLibs/{abi}/`, git-ignored and CI-built like the core library. It is outside the core `.so` budget of L-14 and has its own (§17). `{Project}GraphicsLibraryPlugin` registers `checkGraphicsLibraries`: the size budget per ABI, 16 KB `LOAD` alignment (`llvm-readelf -l`), exactly one exported symbol, and in release variants the absence of any validation-layer library. Default ABIs: `arm64-v8a` and `x86_64` (emulator); `armeabi-v7a` devices fall back to Compose , since Vulkan drivers on 32-bit low-end devices are the least reliable and the library would grow their download for little gain.

---

## 12. The Vulkan renderer (`vulkan-infrastructure`)

### 12.1 Instance and device

- `ash::Entry::load()`; a missing loader is `UNSUPPORTED`. Instance at API 1.1 (the floor every 64-bit device launched on Android 10 or later supports; minimum API 30), extensions `VK_KHR_surface`, `VK_KHR_android_surface`, plus `VK_EXT_debug_utils` in debug.
- Physical device: the first that reports API ≥ 1.1, `VK_KHR_swapchain`, and a queue family with `GRAPHICS` and present support for the surface; an integrated GPU is preferred when several exist. No optional feature is required; `timestampPeriod` and `timestampComputeAndGraphics` enable GPU timing when present.
- One logical device, one queue (graphics + compute + present: Vulkan guarantees a family with both graphics and compute when graphics is supported; a family without compute is not selected). A device deny-list for known-bad drivers is a hook in `availability()`, empty at launch.

### 12.2 Swapchain

Format: the first supported of `R8G8B8A8_SRGB`, `B8G8R8A8_SRGB` with `SRGB_NONLINEAR`; present mode `FIFO` (always available; vsync; battery); image count `max(minImageCount + 1, 3)` clamped to `maxImageCount`; `preTransform = currentTransform`, with the rotation applied in the projection, so the compositor does no extra rotation pass: the images keep the display's natural orientation, `Renderer::surface_size` reports the surface with that turn, and `SurfaceSize::clip_transform` and `Rect::scissor` turn every draw and clip by it; `compositeAlpha` `INHERIT` when supported, else `OPAQUE`. `VK_ERROR_OUT_OF_DATE_KHR` on acquire recreates before drawing; `VK_SUBOPTIMAL_KHR` presents and recreates after.

### 12.3 Synchronisation

`MAX_FRAMES_IN_FLIGHT = 2`. Per frame in flight: a command pool and buffer (reset per frame), an `image_available` semaphore and an `in_flight` fence (waited before the slot is reused). Per swapchain image: a `render_finished` semaphore, so a semaphore is never reused while a present may still wait on it. Upload, compute and draw are one submission: the frame's compute jobs are recorded first, outside the render pass, each followed by a buffer memory barrier from `COMPUTE_SHADER` write to the stage that reads it next (`VERTEX_INPUT`, `VERTEX_SHADER`, `COMPUTE_SHADER` or `TRANSFER` for a readback); then one render pass (Vulkan 1.1 has no dynamic rendering) with the colour attachment cleared on load. MSAA 4× through a transient, lazily allocated attachment resolved in the same pass , which costs little on tile-based mobile GPUs. There is no hand-written barrier outside `vk/commands.rs`, which derives every barrier from the jobs' `reads`/`writes` lists.

### 12.4 Memory and pipelines

A small in-crate allocator: one device-local block per resource class (storage buffers for compute inputs and outputs included, sized from the `WorkList`'s `BufferDesc`s), one host-visible, coherent ring buffer of `MAX_FRAME_UPLOAD_BYTES` per frame slot for uploads and uniforms, and host-visible cached memory for readbacks; no third-party allocator at launch . One `VkPipeline` per `PipelineKind` (graphics pipelines and compute pipelines, each with its descriptor-set layout from the kind's binding layout), created at session start from the committed SPIR-V through a `VkPipelineCache` persisted in the app's `cacheDir` (`nativeCreate`'s argument) and discarded when its header's vendor id, device id or pipeline-cache UUID differs.

### 12.5 Validation layers

Debug builds only: the Gradle `debug` variant packages `libVkLayer_khronos_validation.so` from the pinned Khronos release in `src/debug/jniLibs/` (fetched by `cargo xtask fetch-validation-layers`, git-ignored) and builds the library with the `debug-validation` feature, which enables the layer when present and routes `VK_EXT_debug_utils` messages to logcat; a validation error fails the androidTest suite. Release variants contain neither the layer nor the feature; `checkGraphicsLibraries` fails a release bundle that contains the layer.

### 12.6 Shaders

One WGSL source per kind in `graphics/shaders/` (L-154). `cargo xtask build-shaders` has naga parse and validate it, then write SPIR-V 1.3 to `shaders/spirv/` (committed); `src/shaders/` embeds the files with `include_bytes!`. The build never compiles shaders, and no GLSL exists. A source change without regenerated outputs fails `just check-drift`. The debug androidTest run with validation layers and the cross-backend goldens (§15.2) are the checks that naga's translation behaves as the WGSL does on WebGPU.

---

## 13. The web renderer and build (`webgpu-infrastructure`, `webgpu-presentation` and `webgpu-cdylib`)

### 13.1 Renderer

WebGPU through `web-sys` (`--cfg=web_sys_unstable_apis` in `graphics/.cargo/config.toml`; `web-sys` pinned exactly), running in a dedicated module Worker on an `OffscreenCanvas` the page transfers (react-web §11.4). `requestAdapter` → `requestDevice` with default limits; the canvas configured with `navigator.gpu.getPreferredCanvasFormat()` plus an sRGB view format and `alphaMode: "premultiplied"`; one render or compute pipeline per `PipelineKind` from the naga-normalised WGSL (§2.4); one command encoder per frame with the compute passes first and the render pass after (WebGPU orders the passes' buffer use itself); one submit per frame. Readbacks go through a `MAP_READ` staging buffer and `mapAsync`. `device.lost` is forwarded to the TypeScript side, which recreates once and then degrades to the TypeScript Canvas 2D / SVG version. No WebGL2 path (react-web D18). Threads stay off (no `SharedArrayBuffer`, react-web §11.4).

### 13.2 Exports

`#[wasm_bindgen]` in `src/exports/`, one item per file: `graphics_api_version() -> u32`; `WebGpuSession::create(canvas: OffscreenCanvas) -> Promise<WebGpuSession>`; `resize(width, height)`; `scene() -> WebSceneBuilder` (the builder of §10.1 with typed-array setters such as `set_points(id, Float32Array)`); `play(timeline_spec)`; `frame(time_ms) -> u32` (status, idle bit); `stats()`; `free()`. Panics are not contained on the web: the `wasm-release` profile uses `panic = "abort"` (smaller), a panic traps, and the worker's `RuntimeError` handler degrades the feature.

### 13.3 Build (`just build-graphics-web`)

One line, `cd graphics && cargo xtask build-web`: `cargo build -p webgpu-cdylib --profile wasm-release --target wasm32-unknown-unknown` (`opt-level = "s"`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, `strip = true`) ; `wasm-bindgen --target web --out-name {project}_graphics_web` with `wasm-bindgen-cli` checked to equal the locked `wasm-bindgen` version; `wasm-opt -Oz`; the size gate (gzip of `.wasm` plus glue against `[graphics] wasm_gzip_budget_bytes`); copy into `web/packages/wasm-graphics/pkg/` (git-ignored). The shaders it embeds are naga's validated output (§2.4); the golden tests also read `createShaderModule`'s compilation info and fail on any message.

---

## 14. iOS: the reserved slot

Decided (L-154): iOS renders through Metal directly, never through MoltenVK. `crates/metal/infrastructure/` (package `metal-infrastructure`, the workspace's later member) is created with the Swift targets (`_cross_target` §11, D19): a thin renderer implementing `Renderer` with render and compute pipelines (`MTLRenderPipelineState`, `MTLComputePipelineState`), through `objc2-metal` . Its shaders are the same WGSL source: `cargo xtask build-shaders` gains naga's MSL back end and writes `shaders/msl/{kind}.metal`, committed and drift-checked, compiled into a `.metallib` by the iOS build. The Swift ↔ Rust boundary and the iOS packaging are decided with the Swift targets. No type in `graphics-domain` assumes Vulkan or WebGPU, so the Metal renderer adds a backend and changes no core API. `ios/` is a registry root entry, not a reserved slot: `[tree] reserved` is empty.

---

## 15. Testing

### 15.1 `graphics-domain` and `graphics-application` (host `cargo test`, no GPU)

Unit tests per category with fixed synthetic inputs (the three layout scenes: a 7×24 heatmap of amounts in minor units converted to `f32`, five rings and a three-bar strip); `WorkList` tests (buffer read/write sets, job splitting against `RendererCaps` limits, workgroup counts); CPU reference tests per `ComputeKind` against hand-computed expectations; `DrawList` snapshot tests (a stable text dump per test scene under `crates/graphics/domain/tests/snapshots/`, reviewed on change, the same scenes the renderers draw); determinism tests (`step` twice at the same `FrameTime` gives equal bytes); timeline tests (each easing at its keyframes, `Reduced` motion jumping to end); codec round-trip and fuzzing in `graphics-application` (`cargo fuzz` target `decode_scene_update`, run nightly); property tests for tessellation (triangle count bounds, no degenerate triangles) for `proptest` as a dev-dependency.

### 15.2 Golden images per backend (headless where possible)

`shared-testing-infrastructure` holds the test scenes and compares an RGBA readback with a blessed PNG: a pixel passes when every channel differs by at most 2, and a scene passes when at most 0.5 % of pixels fail . **Vulkan:** `vulkan-infrastructure`'s `offscreen/` target renders into an image with no swapchain and reads it back; on the Linux CI host the job uses Mesa's software Vulkan driver (lavapipe), pinned. **WebGPU:** `wasm-bindgen-test` in headless Chromium with WebGPU on its software adapter, rendering to an `OffscreenCanvas` and reading back through `copyTextureToBuffer`. **Cross-backend parity:** the Vulkan and WebGPU goldens of one scene are compared with a looser tolerance (channel ≤ 4, ≤ 1 % pixels) , which checks naga's two translations of the one source against each other. **Compute goldens:** each `ComputeKind` runs on each backend through `Renderer::compute` over fixed inputs (50,000 synthetic transactions for `bin_2d`, a 1,000-node graph for `force_step`), the output is read back and compared with the CPU reference: integer outputs exactly, float outputs within a relative error of 1e-5 ; a render golden that draws from a compute output covers the barrier path. `cargo xtask bless <backend> <scene>` rewrites a golden; a blessed change is reviewed as an image diff in the PR.

### 15.3 Android

JVM tests: `SceneEncoder` against the generated fixtures (byte equality); the lifecycle state machine of `DefaultGraphicsSession` with a fake native layer. `androidTest` on the `x86_64` emulator in a nightly job: 50 create/resize/destroy cycles, rotation, pause and resume, a forced `DEVICE_LOST` (debug-only native hook) proving the fallback, and validation-layer silence. A real-device run on the reference device is a manual release gate.

### 15.4 Performance benchmarks

`criterion` benches of `Engine::step` and of the CPU reference per `ComputeKind` (the baseline a GPU kernel must beat to be worth dispatching), and GPU timings of each kernel from `FrameStats.compute_ns` in the golden harness (CI reports, never gates: shared runners are noisy). On the reference device: kotlin-app's Macrobenchmark journey with `FrameTimingMetric` over each adopting screen (K3) and react-web's manual frame-time gate on the web (react-web §11.4); both compare against §17 and are release gates.

---

## 16. Justfile recipes and CI

### 16.1 Recipes

`[justfile_recipes.fan_out.graphics]` (owner `graphics`):

- `lint = "test ! -f graphics/Cargo.toml || (cd graphics && cargo fmt --all --check && cargo clippy --workspace --exclude android-presentation --exclude android-cdylib --exclude webgpu-infrastructure --exclude webgpu-presentation --exclude webgpu-cdylib --all-targets -- -D warnings && { test ! -f android-cdylib/Cargo.toml || cargo clippy -p android-presentation -p android-cdylib --target aarch64-linux-android -- -D warnings; } && { test ! -f webgpu-cdylib/Cargo.toml || cargo clippy -p webgpu-infrastructure -p webgpu-presentation -p webgpu-cdylib --target wasm32-unknown-unknown -- -D warnings; } && cargo xtask check)"`
- `test = "test ! -f graphics/Cargo.toml || (cd graphics && cargo test --workspace --exclude android-presentation --exclude android-cdylib --exclude webgpu-infrastructure --exclude webgpu-presentation --exclude webgpu-cdylib && { test ! -f android-cdylib/Cargo.toml || cargo xtask golden vulkan; })"`
- `fmt = "cd graphics && cargo fmt --all"`

The `:graphics` Gradle tasks run in the `android` fan-out (`contributors += ["graphics"]`, `checkGraphicsLibraries` in its `lint`; its JVM tests in `test`). By workspace (`workspace = "graphics"`, one `cd` line each): `build-graphics-android` → `cd graphics && cargo xtask build-android` (`cargo ndk -t arm64-v8a -t x86_64 -P 30 -o ../android/graphics/src/main/jniLibs build --release -p android-cdylib`, then strip and size-gate); `build-graphics-web` → `cd graphics && cargo xtask build-web`; `build-graphics-shaders` → `cd graphics && cargo xtask build-shaders`; `export-graphics-kotlin` → `cd graphics && cargo xtask export-kotlin`. `check-drift` gains the SPIR-V, `GraphicsAbi.kt` and the codec fixtures (each regenerated to a temp location and diffed). `rename-check` covers both roots through the registry.

### 16.2 CI

`[ci.jobs.graphics]`: `fan_out = "graphics"`, `runs = ["lint", "test"]`, `before` installs the pinned lavapipe (naga comes from the lock file, no shader tool is installed), `extra = ["cd graphics && cargo xtask golden webgpu", "just build-graphics-android", "just build-graphics-web"]` (the last two prove the release builds and their size gates). `[ci.jobs.android]` `before` gains `just build-graphics-android` once `:graphics` exists. `[ci.jobs.web]` (react-web) `before` gains `just build-graphics-web` once `packages/wasm-graphics` exists. `[ci.jobs.audit]` gains `cd graphics && cargo audit`. `[ci.jobs.drift]` is unchanged (it runs `just check-drift`, now covering §2.4). A nightly job runs the codec fuzzer and the Android emulator suite. Until the first adoption the workspace does not exist and none of these lines run; the recipes and jobs are added with the scaffold (onboarding step 3: only when the row turns active).

---

## 17. Size and performance budgets (every number confirmed by the owner on 9th-Nov-2026)

| Budget | Value | Gate |
|---|---|---|
| `lib{project}_graphics.so`, stripped, each ABI | ≤ 1.5 MiB | `cargo xtask size-gate`, `checkGraphicsLibraries` |
| `webgpu-cdylib` `.wasm` gzip + glue | ≤ 500 KB, inside react-web's per-route ≤ 1.5 MB (L-151) | `cargo xtask size-gate` |
| Frame time, 60 Hz display (p95 over the journey) | ≤ 16.7 ms; janky frames ≤ 5 % | Macrobenchmark / manual web gate |
| Frame time, 90 or 120 Hz display | the display's interval at p90; the session may cap at 60 fps under thermal pressure | same |
| CPU per frame (`Engine::step` + recording) | ≤ 4 ms p95 on the reference device | Macrobenchmark trace sections |
| GPU per frame (when timestamps are supported), compute included | ≤ 8 ms p95, of which compute ≤ 4 ms | `FrameStats.gpu_ns`, `compute_ns` |
| One-off compute job off the frame path (`Renderer::compute`) | ≤ 50 ms for the largest supported input | golden harness timing on the reference device |
| Compute vs CPU reference | a kernel ships only when it beats its CPU reference on the reference device | §15.4 benches |
| Session start to first frame | ≤ 300 ms cold (pipeline cache miss), ≤ 120 ms warm | androidTest timing on the reference device |
| GPU memory per session (storage buffers included) | ≤ 64 MiB | allocator accounting, asserted in androidTest |
| Idle cost | zero frames submitted while `idle` | androidTest, golden harness frame counter |

The reference devices are the ones react-web and kotlin-app name (a mid-range Android phone of the launch market); the numbers live once in `generated/artefacts.toml [graphics]` (sizes) and in this target's `performance-budgets.toml` (frame times) and are never restated in code.

---

## 18. Decisions and assumptions

L-154 and L-155 are decided; L-156 is decided and S-35 is confirmed by the owner on 9th-Nov-2026; the G2-G9 and G12-G14 defaults are S-39 to S-49, confirmed on the same day.

| # | Decision | Reason |
|---|---|---|
| D1 | One target `graphics` (L-154) with a fourth Cargo workspace `graphics/` and the Gradle project `android/graphics/` | L-150: optional and separately loaded; not in `sdk/` (its lock file, audit, `xtask check` and L-14 budget stay untouched), not in `web/` (a cross-workspace path dependency is forbidden, `_cross_target` §2.2) |
| D2 | `graphics-domain` and `graphics-application`: std + `thiserror` + `shared-math-domain` only (`glam` and `bytemuck` stay gated in `shared-math-infrastructure`, S-65), `forbid(unsafe_code)`, no GPU type, no clock, deterministic `step`; compute work described as plain data (`WorkList`) (L-154) | L-150; determinism makes snapshot and cross-backend golden tests possible |
| D3 | `Renderer` trait over a plain-data `WorkList` and `DrawList` and a closed `PipelineKind` set (`Render` and `Compute` families) | the GPU abstraction never leaks into core; each backend owns its pipelines and shaders |
| D4 | Android boundary is JNI with `RegisterNatives` (L-155) | a `Surface` → `ANativeWindow` needs JNI; the per-frame call is hot; one exported symbol |
| D5 | Generation-checked handle table instead of raw pointers across JNI | a stale or forged handle is an error, not memory unsafety |
| D6 | The web renderer is `webgpu-infrastructure` and the wasm-bindgen exports are `webgpu-presentation`, composed by the root `webgpu-cdylib`; Android has the same split (`vulkan-infrastructure`, `android-presentation`, `android-cdylib`) | strict 4-layer DDD (S-65) keeps renderers in infrastructure and platform boundaries in presentation, and the cdylib roots outside `crates/` own the platform wiring; `jni`/`ndk` never reach a renderer that must run headless on Linux |
| D7 | Text never drawn by this target; label anchors to the host's UI | script shaping, the app's locale set and accessibility stay on the platform; no font stack shipped |
| D8 | Idle detection; frames only while something moves | battery on the low-end reference device |
| D9 | Host converts domain values to plain numbers; no `contracts/` edge | keeps the target outside every wire rule; `graphics → none` in the edge table |
| D10 | One WGSL source per `PipelineKind`, translated by naga in xtask to SPIR-V, normalised WGSL and later MSL (L-154) | one shader to write and review; naga is a build tool, never shipped |
| D11 | Every naga output committed and drift-checked; naga pinned by `graphics/Cargo.lock` | `cargo build` needs no shader tool; reproducible releases |
| D12 | Android `panic = "unwind"` with `catch_unwind` at every native; web `panic = "abort"` | unwinding across JNI is undefined behaviour; on the web a trap is caught by the worker |
| D13 | Vulkan 1.1 floor, FIFO, 2 frames in flight, per-image `render_finished` semaphores, classic render pass, pre-rotation | the 64-bit Android floor at minimum API 30; battery; validation-clean semaphore use; no compositor rotation pass |
| D14 | Validation layers in debug variants only, checked absent in release | Play size and the no-debug-code-in-release rule |
| D15 | Lazy `System.loadLibrary` on first `availability()`; Compose fallback always present | the library costs nothing on screens that do not use it; L-150's adoption rule |
| D16 | `:graphics` is one Gradle project consumed by `:feature:*` and `:app` only | P12; keeps the device core and `:core:*` free of a renderer |
| D17 | GPU compute in every renderer from the start (L-154): `ComputeKind` pipelines beside the render pipelines, compute before draws in one submission, a CPU reference per kernel for tests | heavy visual compute moves to the GPU; the reference makes a kernel testable without a GPU and comparable across backends |
| D18 | iOS through Metal directly with `metal-infrastructure`, shaders from the same WGSL through naga's MSL back end (L-154) | one shader source on three APIs; no MoltenVK layer |

Assumptions: Vulkan 1.1 is present on the launch market's mid-range 64-bit devices; the CI host can install a pinned lavapipe; naga translates the WGSL features this target uses to SPIR-V and MSL faithfully (§4.4 portability limits); headless Chromium's software WebGPU adapter is good enough for goldens; react-web adopts the W1/W2 renames.

### 18.1 Ledger rows applied

- **L-154 (decided)**: the target, its workspace and crates, `:graphics`, one WGSL source through naga, Metal on iOS, GPU compute from the start, no text drawn (§1, §2, §10, §12.6, §14). Open item **O1**: §7.2.1 requires the row excluding `graphics` from the safety-critical `redaction:[redaction_points]` to name the id and the scope; L-154's text does not yet, so `check_config.py` check 10 fails until the owner amends it or records a row. The other exclusions of §9.2 are not safety-critical and cite L-154 and a `_cross_target` section.
- **L-155 (decided)**: JNI from `JNI_OnLoad`, table-checked handles, panics caught, lazy load (§11).
- **S-35 (decided, filling the decided L-156)**: the numbers of §17 and the tolerances of §15.2, confirmed by the owner on 9th-Nov-2026.

---

## 19. Questions: answered and still open

Answered by L-150: direct GPU APIs, never wgpu; Vulkan via `ash` into an `ANativeWindow` from a `SurfaceView`; a separate `.so` outside L-14; WebGPU via `web-sys` in a Worker on an `OffscreenCanvas`. Answered by the owner on 27th-Oct-2026 and recorded in L-154 (no longer open): **G1** one WGSL source translated to SPIR-V (and MSL) by naga as a build tool only, every output committed and drift-checked, no `glslc` (§2.4, §12.6); this also answers react-web Q16 (W3); **G10** iOS through Metal directly with `metal-infrastructure`, consuming the same WGSL through naga's MSL back end (§14); **G11** GPU compute now: compute pipelines in every renderer from the start, `graphics-domain` describing the work as plain data, a CPU reference per kernel for tests and goldens (§10.3, §12.3, §13.1, §15.2, §17). The workspace root `graphics/` (react-web Q14) is fixed by L-154.

Defaults the owner confirmed on 9th-Nov-2026 (S-39–S-49):

| # | Topic | Adopted default |
|---|---|---|
| G2 | Play Feature Delivery for the `.so` | not used; base bundle, lazy load |
| G3 | ABIs | `arm64-v8a`, `x86_64`; `armeabi-v7a` falls back to Compose |
| G4 | core external crates | none in `graphics-domain` or `graphics-application` beyond `thiserror` (and `shared-math-domain`): `glam` and `bytemuck` are gated in `shared-math-infrastructure` (S-65); `proptest` dev-only |
| G5 | GPU memory allocator | in-crate ring and block allocator; no third-party crate |
| G6 | driver deny-list | an empty hook at launch |
| G7 | MSAA | 4× with a transient attachment |
| G8 | web profile | `opt-level = "s"` |
| G9 | config folder size | about 130 files |
| G12 | TypeScript codec fixtures | none: the web worker uses the `WebSceneBuilder` export, so no TypeScript encoder exists |
| G13 | sign-off per adoption | the profile attached to the PR, reviewed like any dependency addition; no ledger row per feature |
| G14 | Metal binding crate (new, from G10's answer) | `objc2-metal`; fixed with the Swift targets |

Still open: **O1**, the ledger wording for the `[redaction_points]` exclusion (§18.1). The numbers of §17 are confirmed under S-35.

---

## 20. Out of scope and later

- 3D scenes, text rendering (L-154), image decoding and video: none at launch (D7).
- A software rasteriser fallback inside this target: the fallback is the platform-default version of the feature.
- On-demand delivery of the `.so` (G2), multi-threaded rendering, ray tracing and any Vulkan 1.3-only feature.
- The Metal renderer and its Swift boundary: created with the Swift targets (§14, L-154).
- Desktop targets and a WebGL2 renderer (react-web D18).

---

## 21. Revision notes

History moved out of the published stack.
