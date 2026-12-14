# Sample generated project

Stack blueprint. The generated config under `stack/` is the source of truth for the stack; this file keeps the design rationale. Product sections live in `product/_blueprints/` (split step 9).

What the config produces once scaffolded, expanded to representative files. Module names are the
sample domain's (`_cross_target.md` §2.1, `stack/examples/library/`) and the target blueprints; file
names follow each element rule (`{aggregate_name}.rs`, `{repository_name}_repository.rs`, `{message_name}_handler.rs`,
`{Screen}Route.kt`, …). A sample module is shown in full; sibling modules repeat the same shape.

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

## How the names are produced

| Piece | Rule |
|---|---|
| crate / package | `{module}-{layer}`, lib `{module}_{layer}`; shared `shared-{module}-{layer}` |
| aggregate / entity / value object | `{name}.rs` under `models/{aggregates,entities,value_objects}/` |
| repository | `{name}_repository.rs` under `interfaces/repositories/` (trait) and `repositories/` (adapter) |
| handler / service | `{message}_handler.rs` and `{name}_service.rs` under `orchestration/` |
| DTO / request / response | `{name}_dto.rs`, `{name}_request.rs`, `{name}_response.rs` |
| Gradle project | `:sdk:{module}:{layer}` → `sdk/{module}/{layer}/`; app `:feature:{name}` → `feature/{name}/` |
| Kotlin screen set | `{Screen}Route.kt`, `{Screen}Screen.kt`, `{Screen}ViewModel.kt`, `{Screen}Key` in `{Feature}Navigation.kt` |
| C header | `c/include/{project}_core.h`, one `{c_prefix}_core_t` handle |
| Python module | `src/{worker_package}/…`, snake_case, one package per layer |
