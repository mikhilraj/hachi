# Structure maps

Generated documentation: one file tree and one count table per active config target, plus the
planned repository layout, the sample generated project and the Python worker's layout. The
generator reads the current tree on disk and the active rows of
`_cross_target/folder-structures/repo.toml [targets]`; it does not read `config/project.toml`
and writes no app display name. These pages are documentation, not generation inputs.

From the Hachi repository root, regenerate the Markdown maps, HTML index and explorer together.
Use `--check` to report stale or missing pages without writing them.

```sh
cargo run --manifest-path cli/Cargo.toml -p hachi-devtools -- structures --stack-root .
cargo run --manifest-path cli/Cargo.toml -p hachi-devtools -- structures --check --stack-root .
```

To browse the explorer with live file contents, run the following command and open
<http://127.0.0.1:8765/_blueprints/structures/explorer.html>.

```sh
cargo run --manifest-path cli/Cargo.toml -p hachi-devtools -- serve --stack-root .
```

| Target | Total | folder-structures | design-rules | code-structures | comment-structures | compliance |
|---|---:|---:|---:|---:|---:|---:|
| [`_cross_target`](_cross_target.md) | 37 | 10 | 23 | 0 | 3 | 1 |
| [`rust-backend`](rust-backend.md) | 782 | 54 | 93 | 114 | 520 | 1 |
| [`rust-sdk`](rust-sdk.md) | 614 | 38 | 88 | 79 | 408 | 1 |
| [`kotlin-sdk`](kotlin-sdk.md) | 493 | 34 | 87 | 81 | 290 | 1 |
| [`kotlin-app`](kotlin-app.md) | 254 | 34 | 76 | 42 | 101 | 1 |
| [`c-lib`](c-lib.md) | 176 | 20 | 61 | 30 | 64 | 1 |
| [`python-worker`](python-worker.md) | 72 | 25 | 16 | 17 | 13 | 1 |
| [`react-web`](react-web.md) | 296 | 36 | 52 | 52 | 155 | 1 |
| [`graphics`](graphics.md) | 144 | 16 | 37 | 26 | 64 | 1 |
| [`swift-sdk`](swift-sdk.md) | 451 | 31 | 84 | 73 | 262 | 1 |
| [`swift-app`](swift-app.md) | 302 | 40 | 83 | 55 | 123 | 1 |
| [`browser-extension`](browser-extension.md) | 149 | 20 | 40 | 31 | 57 | 1 |
| [`desktop`](desktop.md) | 137 | 15 | 46 | 34 | 41 | 1 |
| [`macos-app`](macos-app.md) | 287 | 41 | 79 | 49 | 117 | 1 |
| [`watchos-app`](watchos-app.md) | 198 | 27 | 67 | 35 | 68 | 1 |
| [`wear-app`](wear-app.md) | 217 | 31 | 62 | 37 | 86 | 1 |
| [`rust-runtime`](rust-runtime.md) | 93 | 18 | 22 | 16 | 36 | 1 |
| [`typescript-sdk`](typescript-sdk.md) | 99 | 19 | 22 | 17 | 40 | 1 |
| [`wasm-runtime`](wasm-runtime.md) | 77 | 19 | 20 | 14 | 23 | 1 |
| [`cpp-backend`](cpp-backend.md) | 107 | 18 | 22 | 22 | 44 | 1 |
| [`cpp-sdk`](cpp-sdk.md) | 104 | 19 | 22 | 22 | 40 | 1 |
| [`cpp-runtime`](cpp-runtime.md) | 102 | 18 | 22 | 21 | 40 | 1 |
| [`c-backend`](c-backend.md) | 107 | 18 | 22 | 22 | 44 | 1 |
| [`c-sdk`](c-sdk.md) | 107 | 19 | 22 | 25 | 40 | 1 |
| [`c-runtime`](c-runtime.md) | 96 | 18 | 22 | 19 | 36 | 1 |
| [`goose-backend`](goose-backend.md) | 110 | 18 | 22 | 25 | 44 | 1 |
| [`goose-sdk`](goose-sdk.md) | 100 | 19 | 22 | 18 | 40 | 1 |
| [`goose-runtime`](goose-runtime.md) | 97 | 18 | 22 | 20 | 36 | 1 |

**5808 files across the 28 generated target folders.**

## Planned repository layout

From `stack/_blueprints/_cross_target.md` §2.1 — what the config generates into:

```text
<repo root>/                              # may be renamed; nothing depends on its name
├── Justfile                              # every per-workspace recipe cd's into one workspace (source-project precedent); lint/test fan out; the only cross-workspace entry point
├── CLAUDE.md                             # repo notes for agents: points at .code-generation-config/ as authoritative; required sections in monorepo-layout [root_claude_md]
├── REASONIX.md                           # the other coding agent's notes file; required, not subject to [root_claude_md] (L-140)
├── README.md                             # the human-facing repo README (audit §6, written before scaffold)
├── LICENSE                               # License for redistribution
├── NOTICE                                # Required attribution notices
├── CONTRIBUTING.md                       # Contribution and commit guidelines
├── SECURITY.md                           # Private reporting instructions
├── docs/                                 # Project documentation and assets
├── .gitignore                            # ignores the built native outputs, jniLibs/ (main and debug), c/lib/ and the iOS XCFramework (§4.5), never *.so
├── .github/                              # the CI workflows of repo.toml [ci] (L-106)
├── .code-generation-config/              # this config: config/, product/, stack/_cross_target/, the registered target folders, stack/_blueprints/, stack/scripts/, stack/repo-scripts/
├── scripts/                              # repo-root shell scripts only (check_boundaries.sh, check_module_files.sh, rename.sh, box_gate.sh); no product code
│
├── contracts/                            # CARGO WORKSPACE 1 (members only, no root package; S-65, S-66): cross-target vocabulary + wire contract
│   ├── Cargo.toml                        # [workspace] members = the seven strictly DDD-layered crates below + xtask; [workspace.dependencies] thiserror, serde, serde_json (+ ts-rs behind ts-export)
│   ├── Cargo.lock                        # committed (the workspace has tests; its consumers lock it again in their own lock files)
│   ├── .cargo/config.toml                # [alias] xtask = "run -p xtask --" (each workspace with an xtask carries its own, §5.1 [xtasks])
│   ├── schemas/
│   │   ├── action.schema.json            # HAND-AUTHORED source of truth (constrained decoding); kept in step with ActionDto by `cargo xtask check-schemas`
│   │   └── error_codes.json              # GENERATED + committed by `cargo xtask export-error-codes` from shared-api-domain's registry (the same run renders android/sdk/kernel/.../generated/ErrorCodes.kt); CI fails on drift
│   ├── xtask/                            # dev tool: export-error-codes (error_codes.json + ErrorCodes.kt), export-feature-flags (FeatureFlags.kt), check-schemas (ActionDto + shared-api-infrastructure <-> shared-api-presentation wire JSON parity)
│   └── crates/shared/                    # strictly enclosed in {domain, application, infrastructure, presentation} (S-65, S-66)
│       ├── kernel/
│       │   └── domain/                   # package shared-kernel-domain,              lib shared_kernel_domain              (std + thiserror only)
│       ├── serialization/
│       │   ├── presentation/             # package shared-serialization-presentation, lib shared_serialization_presentation (wire serde + serde_json + optional ts-export)
│       │   └── infrastructure/           # package shared-serialization-infrastructure, lib shared_serialization_infrastructure (infra serde + serde_json; never ts-rs)
│       └── api/
│           ├── domain/                   # package shared-api-domain,                 lib shared_api_domain                 (vocabulary, specifications, ERR_* registry; std + thiserror + shared-kernel-domain)
│           ├── application/              # package shared-api-application,            lib shared_api_application            (pure application boundary, PATH_*/HEADER_*/limits/FEATURE_* single source of truth; zero serde)
│           ├── infrastructure/           # package shared-api-infrastructure,         lib shared_api_infrastructure         (outbound wire DTOs via shared-serialization-infrastructure; S-66)
│           └── presentation/             # package shared-api-presentation,           lib shared_api_presentation           (inbound wire DTOs + optional ts-rs via shared-serialization-presentation)
│
├── contracts.lock.json                   # Pinned contract bundle provenance for artifact consumers (S-69)
│
├── backend/                              # CARGO WORKSPACE 2: rust-backend, strict 4-layer DDD (S-65, S-66; root package = server composition root)
│   ├── Cargo.toml                        # [workspace] members + root [package] "{project}-backend"; [workspace.dependencies] path deps on the seven ../contracts/crates/shared/*/{layer} crates
│   ├── dependency-owners.toml            # registry of this workspace's layered capability crates
│   ├── src/                              # composition root outside crates/: main.rs, lib.rs, bootstrap/, server/, bin/
│   ├── crates/{module}/{layer}/          # business modules (product/product.toml): {layer} = domain | application | infrastructure | presentation
│   ├── crates/shared/{module}/{layer}/   # backend-only shared DDD subsystems (common (incl. PII redaction), events, identity, storage, notify, ledger, quota, llm, speech, scheduler, realtime)
│   ├── crates/shared/{capability}/{layer}/ # backend-only layered capability crates ({id,time,async,observability,crypto}/{domain,application,infrastructure}, {persistence,http,cache,regex,supervision,oidc}/{domain,infrastructure}, errors/domain, web/presentation; zero flat crates)
│   ├── xtask/                            # the mechanical enforcer of rust-backend rules
│   └── migrations/, configs/, tests/
│
├── workers/                              # backend-owned, non-Rust: the Python media worker ({worker_package}/), behind the backend's internal worker contract (L-118, L-111)
│
├── sdk/                                  # CARGO WORKSPACE 3: rust-sdk, strict 4-layer DDD (S-65, S-66); root package "{project}-core" = FFI composition root, crate-type ["cdylib", "staticlib", "rlib"] -> lib{project}_core.so / .a
│   ├── Cargo.toml                        # [workspace] members + root [package] "{project}-core"; [workspace.dependencies] path deps on the six SDK-consumed ../contracts/crates/shared/*/{layer} crates (omitting shared-api-presentation, S-66); [profile.*] panic = "unwind"
│   ├── Cargo.lock                        # committed (the library ships as a binary artefact)
│   ├── rust-toolchain.toml               # pinned channel + Android and iOS targets
│   ├── dependency-owners.toml
│   ├── uniffi.toml                       # the ONE bindings config, passed to uniffi-bindgen with --config: [bindings.kotlin] package_name = "{project_package}.sdk.shared.ffi", cdylib_name = "{project}_core"; [bindings.swift] module_name
│   ├── src/                              # composition root outside crates/: lib.rs (uniffi::setup_scaffolding!("{project}_core") + pub use of every presentation crate), core.rs ({Project}Core), bootstrap/, wiring/; NO src/bin/ and NO `cli` feature
│   ├── crates/{module}/{layer}/          # manifest modules + stack modules (vision, rules, routes, decide, agent, audio, store, sync, tasks, account); {layer} = domain | application | infrastructure | presentation (S-65)
│   ├── crates/shared/{module}/{layer}/   # sdk-only shared DDD modules (common, screen, actions, step, events, gateway, cabi, wasm); shared/common/presentation holds UniFFI custom types; shared/cabi/presentation holds EVERY extern "C" export and #[repr(C)] type; shared/wasm/presentation holds wasm-bindgen redactor; shared/gateway/infrastructure is the sole sdk importer of shared-api-infrastructure (zero shared-api-presentation in sdk/, S-66)
│   ├── crates/shared/{capability}/{layer}/ # sdk-only layered capability crates ({async,id,observability,secrets}/{domain,application,infrastructure}, {sqlite,http,websocket,image,codec,hash,signature,native}/{domain,infrastructure}; zero flat crates)
│   └── xtask/                            # rust-sdk's enforcer (`cargo xtask check`) + `export-bindings` (`uniffi` cli) + `export-header` (`cbindgen`) + `route-keys` + `size-gate`
│
├── android/                              # ONE Gradle build: settings.gradle.kts, build.gradle.kts, gradle.properties, gradle/libs.versions.toml and the build-logic/ skeleton are owned by _cross_target (monorepo-layout [android_build]); build-logic/convention/src/main/kotlin/{sdk,app,graphics,wear}/
│   ├── sdk/                              # kotlin-sdk: 31 Gradle projects in the sample (kotlin-sdk §2.1, D18): runtime/ (:sdk:runtime, composition root, the ONE host coordinate {project}-sdk), kernel/ (:sdk:kernel), {module}/{layer}/ (:sdk:{module}:{layer} for domain, application, infrastructure and api, with no infrastructure for members), shared/{core,observability}/{domain,application,infrastructure}/, shared/gate/domain/, shared/common/{infrastructure,api}/, shared/{ffi,keystore}/infrastructure/, testing/, testing-android/, fixture/; dependency-owners.toml
│   ├── app/                              # kotlin-app composition root (:app)
│   ├── feature/{feature}/                # kotlin-app feature modules (:feature:*)
│   ├── core/{name}/                      # kotlin-app core modules (:core:*)
│   ├── baselineprofile/                  # kotlin-app baseline-profile generator (:baselineprofile)
│   ├── graphics/                         # graphics target Gradle library project (:graphics; optional, L-154)
│   └── wear/                             # wear-app Wear OS modules (:wear:*; S-21)
│
├── c/                                    # c-lib: the C ABI deliverable + hand-written C
│   ├── include/{project}_core.h          # GENERATED by cbindgen (`just export-header` → `cargo xtask export-header` in sdk/) + committed; CI fails on drift; the only public header; include guard {C_PREFIX}_CORE_H
│   ├── cbindgen.toml                     # language C, cpp_compat, documentation_style doxy, parse over sdk/crates/shared/cabi/presentation only; no symbol prefixing (names are final in Rust); no [enum] table (§9.2.4, S-65)
│   ├── CMakeLists.txt                    # builds c/tests and c/examples against lib{project}_core from c/lib/ (never the hot paths: `cc` does that); CTest; check-format/format targets
│   ├── .clang-format                     # the one C style (c-lib owns); .gitignore ignores lib/
│   ├── toolchain/                        # cflags.txt, cflags_werror.txt, cflags_sanitize.txt, cxxflags.txt, versions.txt, {c_prefix}_flags.cmake (c-lib owns)
│   ├── lib/                              # lib{project}_core.{so,dylib,a} (host suffix) for the host triple, built by `just build-sdk-c`; git-ignored, never committed (§4.5)
│   ├── src/{feature}/                    # hand-written C hot paths (audio DSP) [deferred], compiled by sdk/crates/shared/native/infrastructure's build.rs (owner of `cc`)
│   ├── tests/                            # C and C++ tests against the header (tests/abi, tests/support); tests/{feature} [deferred]
│   ├── fuzz/{feature}/                   # libFuzzer harnesses and seeds of a hot path [deferred]
│   └── examples/
│
├── web/                                  # react-web: one pnpm workspace (L-149, S-17, S-18); apps/{staff-console,web,desktop}, extensions/browser-extension, packages/{ui,api-client,i18n,generated-types,wasm-redactor,audio,charts,wasm-graphics}, tooling/
│
├── graphics/                             # CARGO WORKSPACE 4 (optional heavy-graphics stack, L-150/L-154, S-65): strict 4-layer DDD, zero path deps on other workspaces
│   ├── Cargo.toml                        # [workspace] virtual manifest; Cargo.lock, rust-toolchain.toml, dependency-owners.toml
│   ├── crates/graphics/{domain,application}/               # pure deterministic scene/layout/timeline/Renderer port + frame stepping/codec
│   ├── crates/shared/math/{domain,infrastructure}/         # pure std math types + glam/bytemuck gate
│   ├── crates/shared/testing/infrastructure/               # dev-only golden/test harness gating png
│   ├── crates/{vulkan,webgpu,metal}/infrastructure/        # platform Renderer implementations (ash, web-sys, objc2-metal)
│   ├── crates/{android,webgpu}/presentation/               # JNI/NDK and wasm-bindgen presentation crates (depend strictly on graphics-application)
│   ├── android-cdylib/, webgpu-cdylib/   # platform cdylib composition roots outside crates/ (lib{project}_graphics.so, {project}_graphics_web)
│   ├── xtask/                            # naga shader translation, check, size-gate
│   └── shaders/, tests/golden/
│
├── desktop/                              # CARGO WORKSPACE 5 (Tauri 2 shell, S-18, S-65, S-66): strict 4-layer DDD; consumes built web/apps/desktop/dist
│   ├── Cargo.toml                        # [workspace] virtual manifest; sole cross-workspace path `{project}-core = { path = "../sdk", features = ["cabi"] }` consumed strictly by shell-infrastructure
│   ├── src-tauri/                        # pure composition root outside crates/: main.rs, lib.rs, app/{composition_root,window,tray}.rs (package {project}-desktop)
│   ├── crates/shell/{domain,application,infrastructure,presentation}/ # strict 4-layer DDD shell (S-66): domain ports, AppState/ShellError, core/ C-ABI + platform/ OS adapters, commands/ + ipc/
│   ├── crates/shared/{tauri/{presentation,infrastructure},json/{presentation,infrastructure},platform/{domain,infrastructure},logging/{domain,application,infrastructure}}/ # layered capability crates (S-65)
│   ├── xtask/, tests/                    # cargo xtask {check,check-header,check-ipc,check-acl}; contract tests ({project}-desktop-tests)
│   └── fixtures/ipc/, packaging/
│
├── runtime/                              # Rust runtime, portable core and native hosts (S-70)
├── ts-sdk/                               # TypeScript SDK with an optional WebAssembly package (S-71)
├── wasm/                                 # Rust WebAssembly exports and the TypeScript host in worker/ (S-72)
├── cpp-backend/                          # C++23 server with web and database adapters (S-75)
├── cpp-sdk/                              # C++23 client SDK with include/{project}/sdk.hpp (S-76)
├── cpp-runtime/                          # C++23 portable core and native hosts (S-77)
├── c-backend/                            # C17/C23 server with web and database adapters (S-78)
├── c-sdk/                                # C17/C23 client SDK with include/{project}/sdk.h (S-79)
├── c-runtime/                            # C17/C23 freestanding core and native hosts (S-80)
├── goose-backend/                        # Goose backend with native adapters (S-81)
├── goose-sdk/                            # Goose client SDK with a shared library entry point (S-82)
├── goose-runtime/                        # Goose portable core and native hosts (S-83)
│
├── macos/                                # macos-app (S-19): native SwiftUI macOS app at macos/macos-app/ (SwiftPM package + Xcode project, local path to ios/swift-sdk/)
│
└── ios/                                  # swift-sdk (ios/swift-sdk/, S-2), swift-app (ios/swift-app/, S-3) and watchos-app (ios/watchos-app/, S-20)
```

## Sample generated project

Module names from the phase-1 sets; file names from the element rules.

```text
<repo root>/
├── CLAUDE.md
├── Justfile
├── .gitignore
│
├── contracts/                                  # Cargo workspace 1: members only, no root package (S-65, S-66)
│   ├── Cargo.toml                              # [workspace] members = the seven crates + xtask
│   ├── xtask/
│   │   ├── Cargo.toml
│   │   └── src/main.rs                         # export-error-codes, check-schemas (infra <-> pres parity), check-drift
│   └── crates/shared/
│       ├── kernel/
│       │   └── domain/                         # package shared-kernel-domain, lib shared_kernel_domain
│       │       ├── Cargo.toml
│       │       └── src/
│       │           ├── lib.rs
│       │           ├── models/{aggregates,entities,value_objects,types}/
│       │           │   └── types/identifiers.rs     # TaskId, RunId, AccountId …
│       │           ├── interfaces/{repositories,services,technical_contracts}.rs
│       │           ├── errors.rs
│       │           └── specifications.rs
│       ├── api/
│       │   ├── domain/                         # package shared-api-domain (owns ERR_*)
│       │   │   ├── Cargo.toml
│       │   │   └── src/{lib.rs, models/, errors.rs, constants.rs}
│       │   ├── application/                    # package shared-api-application (zero serde, owns PATH_*/HEADER_*/limits, re-exports ERR_*)
│       │   │   ├── Cargo.toml
│       │   │   └── src/{lib.rs, dtos/, transformation/, errors/, constants/{paths.rs, headers.rs, limits.rs}}
│       │   ├── infrastructure/                 # package shared-api-infrastructure (outbound wire DTOs via shared-serialization-infrastructure; S-66)
│       │   │   ├── Cargo.toml
│       │   │   └── src/{lib.rs, dtos/, requests/, responses/, websocket/, constants/, errors/}
│       │   └── presentation/                   # package shared-api-presentation (inbound wire DTOs + ts-rs via shared-serialization-presentation)
│       │       ├── Cargo.toml
│       │       └── src/
│       │           ├── lib.rs
│       │           ├── dtos/{account_dto.rs, task_dto.rs, plan_dto.rs, loan_dto.rs}
│       │           ├── responses/{handshake_response.rs, task_response.rs, error_response.rs}
│       │           └── requests/{create_task_request.rs, approve_step_request.rs}
│       └── serialization/
│           ├── presentation/                   # package shared-serialization-presentation (wire serde + optional ts-export)
│           │   ├── Cargo.toml
│           │   └── src/lib.rs
│           └── infrastructure/                 # package shared-serialization-infrastructure (infra serde/serde_json)
│               ├── Cargo.toml
│               └── src/lib.rs
│
├── backend/                                    # Cargo workspace 2: root package {project}-backend
│   ├── Cargo.toml
│   ├── Cargo.lock
│   ├── dependency-owners.toml
│   ├── migrations/{0001_init.sql, 0002_consent.sql}
│   ├── configs/
│   ├── tests/
│   ├── xtask/
│   │   ├── Cargo.toml
│   │   └── src/main.rs                         # dependency-owners, folder-structure, mod-file checks
│   ├── src/                                    # the composition root
│   │   ├── main.rs
│   │   ├── lib.rs
│   │   ├── bin/{project}_admin.rs
│   │   ├── bootstrap/{config.rs, database.rs, telemetry.rs, migrate.rs}
│   │   └── server/{mod.rs, router.rs, middleware.rs, state.rs, wiring/{task_wiring.rs, call_wiring.rs}}
│   ├── crates/{module}/                        # one business module (the shape every module repeats)
│   │   ├── domain/
│   │   │   ├── Cargo.toml                      # package task-domain
│   │   │   └── src/
│   │   │       ├── lib.rs
│   │   │       ├── constants.rs
│   │   │       ├── errors.rs                   # TaskError
│   │   │       ├── events.rs                   # TaskCreatedEvent, TaskCompletedEvent
│   │   │       ├── specifications.rs
│   │   │       ├── models/
│   │   │       │   ├── aggregates/task.rs
│   │   │       │   ├── entities/task_step.rs
│   │   │       │   ├── value_objects/{task_title.rs, task_amount.rs}
│   │   │       │   └── types/{collections.rs, enums.rs, identifiers.rs, primitives.rs}
│   │   │       └── interfaces/
│   │   │           ├── repositories/task_repository.rs
│   │   │           ├── services/task_pricing_service.rs
│   │   │           └── technical_contracts/{task_gateway_contract.rs, task_event_contract.rs}
│   │   ├── application/
│   │   │   ├── Cargo.toml                      # package task-application
│   │   │   └── src/
│   │   │       ├── lib.rs
│   │   │       ├── constants.rs
│   │   │       ├── dtos/{task_dto.rs, loan_summary_dto.rs}
│   │   │       ├── errors.rs
│   │   │       ├── messages/{commands/create_task_command.rs, queries/list_tasks_query.rs}
│   │   │       ├── orchestration/{handlers/create_task_handler.rs, services/create_task_service.rs}
│   │   │       └── transformation/{factories/, mappers/task_mapper.rs, validators/create_task_validator.rs}
│   │   ├── infrastructure/
│   │   │   ├── Cargo.toml                      # package task-infrastructure
│   │   │   └── src/
│   │   │       ├── lib.rs
│   │   │       ├── actors/
│   │   │       ├── adapters/task_gateway_adapter.rs
│   │   │       ├── constants.rs
│   │   │       ├── models/{config/mod.rs, persistence/task_model.rs}
│   │   │       ├── repositories/postgres_task_repository.rs
│   │   │       └── services/{clients/, factories/}
│   │   └── presentation/
│   │       ├── Cargo.toml                      # package task-presentation
│   │       └── src/
│   │           ├── lib.rs
│   │           ├── constants.rs
│   │           ├── endpoints/{controllers/task_controller.rs, handlers/{create_task_handler.rs, list_tasks_handler.rs}}
│   │           ├── extractors/
│   │           ├── middleware/
│   │           ├── requests/{create_task_body.rs}
│   │           ├── responses/{task_response.rs, task_list_response.rs}
│   │           ├── websocket/
│   │           └── commands/{args/, errors/, handlers/, printers/, readers/}   # the ops binary
│   ├── crates/{module}/   # same shape
│   ├── crates/shared/{common,events,identity,storage,notify,ledger,quota,llm,speech,scheduler,realtime}/
│   │   └── {domain,application,infrastructure,presentation}/                    # strict 4-layer DDD (S-65)
│   ├── crates/shared/{id,time,async,observability,crypto}/{domain,application,infrastructure}/
│   ├── crates/shared/{persistence,http,cache,regex,supervision,oidc}/{domain,infrastructure}/
│   ├── crates/shared/errors/domain/                                             # tier-3 macro_rules! replacing derive_more
│   └── crates/shared/web/presentation/                                          # axum, tower, tower-http gate
│
├── sdk/                                        # Cargo workspace 3: root package {project}-core
│   ├── Cargo.toml
│   ├── Cargo.lock
│   ├── rust-toolchain.toml                     # pinned 1.97.1 + the Android targets
│   ├── uniffi.toml                             # package_name, cdylib_name
│   ├── dependency-owners.toml
│   ├── src/                                    # composition root: no bin, no cli feature
│   │   ├── lib.rs                              # uniffi::setup_scaffolding!("{project}_core")
│   │   ├── core.rs                             # the exported {Project}Core object
│   │   ├── bootstrap/{runtime.rs, store.rs, config.rs}
│   │   └── wiring/{task_wiring.rs, event_wiring.rs}
│   ├── xtask/
│   │   └── src/{main.rs, export_bindings.rs, export_header.rs, size_gate.rs}
│   ├── crates/{vision,rules,routes,decide,agent,audio,store,sync,tasks,account}/
│   │   └── {layer}/{src,…}                     # layer = domain | application | infrastructure | presentation (S-65)
│   ├── crates/{lending,members,kiosk,entry}/                                   # the sample app's modules
│   └── crates/shared/
│       ├── common/{domain,application,infrastructure,presentation}/            # RunId, StepId, RunStatus
│       ├── screen/{domain,application,infrastructure}/                         # UiNodeTree, ScreenSnapshot
│       ├── actions/{domain}/                                                   # ResolvedAction
│       ├── step/{domain}/                                                      # StepContext, Decision
│       ├── events/{domain,application,infrastructure}/                         # StepCompletedEvent …
│       ├── gateway/{domain,application,infrastructure}/                        # the one backend client
│       ├── cabi/presentation/                                                  # every extern "C" export
│       ├── wasm/presentation/                                                  # wasm-bindgen redactor via rules-application
│       └── {async,id,observability,secrets}/{domain,application,infrastructure}/  # + {sqlite,http,websocket,image,codec,hash,signature,native}/{domain,infrastructure}/
│
├── android/                                    # one Gradle build
│   ├── settings.gradle.kts
│   ├── build.gradle.kts
│   ├── gradle.properties
│   ├── gradle/libs.versions.toml               # navigation 1.2.0, jna 5.19.1, kotlin 2.4.21 …
│   ├── build-logic/convention/src/main/kotlin/{sdk,app}/                      # the six convention plugins
│   ├── sdk/                                    # 31 projects (strict 4-layer DDD, S-68)
│   │   ├── runtime/                            # :sdk:runtime — the one host coordinate
│   │   ├── kernel/                             # :sdk:kernel — LoanStatus, SharingPurpose, Outcome
│   │   ├── device/{domain,application,infrastructure,api}/
│   │   ├── agent/{domain,application,infrastructure,api}/
│   │   ├── access/{domain,application,infrastructure,api}/
│   │   ├── account/{domain,application,api}/
│   │   ├── shared/core/{domain,application,infrastructure}/
│   │   ├── shared/gate/domain/
│   │   ├── shared/common/{infrastructure,api}/
│   │   ├── shared/ffi/infrastructure/          # generated bindings + jna + jniLibs
│   │   ├── shared/keystore/infrastructure/
│   │   ├── shared/observability/{domain,application,infrastructure}/
│   │   ├── testing/                            # contract fakes
│   │   ├── testing-android/                    # Fake{Surface}
│   │   └── fixture/
│   ├── app/                                    # :app
│   │   └── src/main/kotlin/{project_package_path}/app/
│   │       ├── {Project}Application.kt
│   │       ├── MainActivity.kt
│   │       ├── composition_root/{AppState.kt, {Project}NavDisplay.kt, AppComposable.kt}
│   │       └── res/{values/strings.xml, values-cy/strings.xml}
│   ├── feature/{lending,renewals,members,fines,...}/
│   │   └── src/main/kotlin/{project_package_path}/feature/{name}/
│   │       ├── presentation/{LendingScreen.kt, LendingRoute.kt, LendingViewModel.kt, LendingNavigation.kt}
│   │       ├── presentation/mappers/LendingUiMapper.kt
│   │       └── res/values/strings.xml
│   └── core/{ui,designsystem,common,testing}/
│       └── src/main/kotlin/{project_package_path}/core/{module}/
│           ├── ui/components/{LoanStatusBadge.kt, PermissionStep.kt, RenewalKindIcon.kt}
│           └── designsystem/{Theme.kt, Color.kt, Type.kt}
│
├── c/                                          # the C ABI surface
│   ├── CMakeLists.txt
│   ├── cbindgen.toml
│   ├── .clang-format
│   ├── toolchain/{cflags.txt, cflags_ci.txt, versions.txt}
│   ├── include/{project}_core.h                # generated by just export-header
│   ├── tests/
│   │   ├── test_core.c
│   │   ├── test_abi_version.c
│   │   └── support/{assert.h, fixture.h}
│   ├── examples/{host.c, async_host.c}
│   └── src/                                    # deferred: the native fast path (L-82)
│
├── desktop/                                    # Cargo workspace 5: Tauri 2 shell (S-18, S-65, S-66)
│   ├── Cargo.toml                              # [workspace] members = shell/*, shared/*, src-tauri, xtask, tests
│   ├── src-tauri/                              # pure composition root outside crates/ (no commands/core/ipc/platform)
│   │   ├── Cargo.toml
│   │   └── src/{main.rs, lib.rs, app/{mod.rs, composition_root.rs, window.rs, tray.rs}}
│   ├── crates/shell/
│   │   ├── domain/                             # package shell-domain (CorePort, TrayPort, EventSink, LogSink, zero serde)
│   │   ├── application/                        # package shell-application (AppState, ShellError, zero tauri/FFI/serde)
│   │   ├── infrastructure/                     # package shell-infrastructure (core/ C-ABI + platform/ OS adapters)
│   │   └── presentation/                       # package shell-presentation (commands/ + ipc/; depends strictly on shell-application)
│   ├── crates/shared/
│   │   ├── tauri/{presentation,infrastructure}/
│   │   ├── json/{presentation,infrastructure}/
│   │   ├── platform/{domain,infrastructure}/
│   │   └── logging/{domain,application,infrastructure}/
│   ├── xtask/
│   └── tests/
│
└── workers/                                    # the Python media relay
    └── {project}_worker/
        ├── pyproject.toml
        ├── ruff.toml
        ├── README.md
        ├── src/{project}_worker/
        │   ├── __init__.py
        │   ├── main.py                         # app factory + uvicorn entry
        │   ├── api/{routes/session_routes.py, routes/health_routes.py, schemas/session_request.py}
        │   ├── application/{services/media_session_service.py, ports/backend_event_port.py, errors.py}
        │   └── infrastructure/{telephony/media_client.py, speech/{stt_client.py, tts_client.py},
        │                        http/client.py, config/settings.py, signing/hmac_signer.py}
        └── tests/{conftest.py, api/test_session_routes.py, application/test_media_session_service.py}
```

## The Python worker's layout

From `stack/_blueprints/python-worker.md` §2:

```text
workers/{worker_package}/
├── pyproject.toml          # project metadata, deps, ruff, mypy (strict), pytest
├── ruff.toml               # the lint/format rule set
├── README.md
├── src/{worker_package}/
│   ├── __init__.py
│   ├── main.py             # the app factory and uvicorn entry (api layer)
│   ├── api/                # FastAPI routers, pydantic schemas, dependencies
│   ├── application/        # session orchestration, ports, errors
│   ├── constants/          # worker_contract.py and errors.py, the shared spellings
│   └── infrastructure/     # telephony, speech, http, config, signing
└── tests/                  # pytest suites, conftest, fakes
```
