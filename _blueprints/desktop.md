# Blueprint: desktop (Tauri 2 shell for Windows and Linux) — revision 3 (4th-Nov-2026)

Stack blueprint. The generated config under `stack/desktop/` is the source of truth for the stack; this file keeps the design rationale. Product sections live in `product/_blueprints/desktop.md` (split step 9). A stack file carries no product's module list, screens, routes or feature ids.

Target folder: `.code-generation-config/stack/desktop/`
Model to follow: `stack/c-lib/` (174 files: 20 folder-structures, 61 design-rules, 30 code-structures, 62 comment-structures, 1 compliance prompt) for a host that binds the C ABI at the C boundary, with `stack/rust-sdk/` for the Rust conventions and `stack/react-web/` for the UI it consumes; the section structure follows `stack/c-lib.md` §1–§12, with the §9a section shaped like `stack/swift-sdk.md`'s.
Shared config: `config/project.toml` (`{project}`, `{PROJECT}`, `{c_prefix}`, `{display_name}`), `config/mode.toml`, `config/developer.toml`, `config/reviewer.toml`.
Arbiter: `stack/_blueprints/_cross_target.md`. Where this blueprint and `_cross_target` disagree, `_cross_target` wins. Every change this blueprint needs from `_cross_target`, `c-lib`, `rust-sdk` or `react-web` is listed once, in §9a, as a change request and is never applied silently.
Decisions: `.code-generation-config/stack/_blueprints/DECISIONS.md` is the one decisions ledger. This blueprint applies **S-16** (the target id, root `desktop/`, `status = "active"`, its place as the alternative to `macos-app`) and **S-18** (Tauri 2, the built `dist`, the transport port, the in-process `cabi` core, the first real C host, the bans, MSIX first, Windows 11 22H2+, x64 and arm64, tray and `StartupTask`, WCAG 2.2 AA, `rustls`). It applies the cross-target rows **L-07** (single client path), **L-12** (TLS trust), **L-22** (C ABI callbacks), **L-108** (C ABI records and results), **L-110/D40** (target registry and explicit scope) and the stakeholder rows **L-05** and **L-06**. It decides nothing the ledger already holds; a value still open carries `[confirm] (S-25)`.

Tokens used in this blueprint and in every generated file:

| Token | Meaning | Source |
|---|---|---|
| `{project}` | lower-case project identifier | `config/project.toml [project] name` |
| `{Project}` | PascalCase of `{project}` (`{Project}Desktop`, `{Project}DesktopApplication`) | `_cross_target` `naming/project-identity.toml [tokens]` |
| `{PROJECT}` | upper-case environment prefix (`{PROJECT}_DESKTOP_*` CI keys) | `config/project.toml [project] env_prefix` |
| `{c_prefix}` | C symbol prefix | `config/project.toml [project] c_prefix` |
| `{C_PREFIX}` | upper-case of `{c_prefix}` (`{C_PREFIX}_API`, `{C_PREFIX}_ABI_VERSION`) | `_cross_target` `project-identity.toml [tokens]` |
| `{display_name}` | user-facing product name; on desktop it expands only into the window title, `productName`, the MSIX `DisplayName`, the tray tooltip and the notification app name (position 14) | `config/project.toml [project] display_name` |

Fixed names, spelled inline because `project-identity.toml [tokens]` defines no token for them: the app package `{project}-desktop` and binary `{project}-desktop.exe`; the Tauri identifier and AUMID `{project}.desktop`; the MSIX `Identity Name` (a Store-reserved value, product data, `[confirm] (S-25)`); the IPC version constant `DESKTOP_IPC_VERSION`; the C ABI version `{C_PREFIX}_ABI_VERSION`; the C header `c/include/{project}_core.h`; the core library `lib{project}_core`; the web app `web/apps/desktop`.

Reading rule for the generating team: every file listed in §7 is produced by copying the model file of the same role (c-lib for the C-host boundary, rust-sdk for a Rust crate, react-web for the TypeScript it consumes, rust-backend for the generic TOML shape), keeping its keys (`[metadata]` with `rule_id`, `[rule]`, `[quick_check]`/`[quick_checklist]`, `[[sections]]`, `[paths]`, `[files]`, `[structure]`, `[template]`, `[derives]`, `[imports]`, `[examples]`) and replacing the content with the rules and the vocabulary stated here. Where this blueprint is silent, the model file wins. A rule `_cross_target` owns is cited by its root-anchored path in `[cross_cutting] must_read` (`_cross_target` §7.2) and never restated.

---

## 1. Role and scope

**What this target governs.** The Rust shell of a Tauri 2 desktop application at `desktop/`: the Cargo workspace, the Tauri app crate at `desktop/src-tauri/`, the Tauri configuration, the capability file, the icons, the tray and window lifecycle, the IPC contract between the webview and the Rust shell, the first real C ABI host in the repo, the OS adapters (keyring, notifications, startup, single instance, paths, logging), the packaging (MSIX for the Store, `.appinstaller` for direct download, NSIS as the fallback), the build recipes and the tests. The UI is **not** here: it is the third app of the `web/` pnpm workspace, `web/apps/desktop`, owned by `react-web` and consumed as a built `dist` artefact (S-16, S-18).

**What it runs on.** Windows 11 22H2 (build 22621) and later, x64 and arm64, both built and gated from day one (S-18). Linux x64 is the second OS at launch, on Ubuntu 24.04 and WebKitGTK 4.1 `[confirm] (S-25)`; Linux arm64 is later. The crate is OS-neutral so it can widen to macOS; a product picks `desktop` or `macos-app`, never both (S-16).

**How it reaches the core.** The shell links the Rust core `{project}-core` in process through the C ABI: one Cargo path entry `{project}-core = { path = "../../sdk", features = ["cabi"] }` (S-18; `_cross_target` §2.2 and D24). The shell declares the `{c_prefix}_*` functions in one `extern "C"` block and calls them as a C host would; the linker resolves them from the rlib. The C header, the C tests and the C ABI contract remain `c-lib`'s; the shell is the first real C host and the reason `[hosts.desktop]` exists (S-18). There is no private Rust API, no UniFFI binding and no second core copy.

**How it reaches the backend.** It does not. The core's `shared-gateway-infrastructure` is the only HTTP/WebSocket client in the **desktop target** (L-07); the web app's `api-client` is the other sanctioned browser client (L-149). The shell holds no HTTP, WebSocket or gRPC client, and the webview's CSP allows no network origin. The UI reaches the shell through Tauri IPC; the shell reaches the core through the C ABI; the core reaches the backend. `tauri-plugin-http`, `tauri-plugin-updater` and the `shell:allow-execute` capability are banned (S-18), as is any HTTP client crate.

**Distribution.** MSIX first, through the Microsoft Store; `.appinstaller` for direct download; NSIS as the fallback if certification or the Store path slips (S-18). There is no in-app updater in v1: the Store, the `.appinstaller` URI or winget updates the app, and Windows performs the check, not the app. Store re-signing is the default; Azure Artifact Signing is added only if direct download requires it; an OV certificate is not part of the recommended path (S-18).

**Presence.** A tray process plus a `StartupTask`; no MSIX background task and no `Task Scheduler` task in v1 (S-18). Closing the window hides it to the tray; Quit exits. The startup task is off until the user asks for it.

**Accessibility.** WCAG 2.2 AA in the UI (the react-web bar), plus a UIA/Narrator walkthrough per release on Windows and a best-effort Orca/AT-SPI check on Linux `[confirm] (S-25)`. Native controls only if procurement demands them (S-18); the UI is web content in the system WebView2 (Windows) or WebKitGTK (Linux).

**TLS.** The shell has no TLS stack. The core uses `rustls` + `webpki-roots` (L-12; D25); `rustls-platform-verifier` is only for a named enterprise network and needs a new ledger row (S-18). A TLS crate anywhere in `desktop/` is a violation.

**What this target must never contain.**

- A second UI codebase: no `desktop/ui/`, no `package.json` or `src/` with TSX under `desktop/`, no copy of the design system or the i18n catalogs. The UI is `web/apps/desktop` (S-16, S-18).
- An HTTP, WebSocket or gRPC client: no `reqwest`, `hyper`, `ureq`, `curl`, `isahc`, `tokio-tungstenite`, `tonic`, no `tauri-plugin-http`, no `tauri-plugin-updater`, no `shell:allow-execute`, no `http:*`, `shell:*` or `updater:*` permission (S-18, L-07). No `fetch(` or `WebSocket` in the app either: the Tauri transport replaces them.
- A model provider, a model name, a prompt, a model SDK or a routing hint (`_cross_target` `model-opacity`).
- A backend secret or the client credential: the `device_token` lives in the core's encrypted store and never crosses the C ABI into the shell; the shell sees only the database key it reads from the OS keyring and hands to `_new` once (D26 pattern).
- A second store, a second database or a second log ring: the core's encrypted SQLite is the only product store; the shell has a local log file for shell errors only and never logs a command payload, a token or user text.
- Business rules: the shell maps a command to one or more C ABI verbs, converts and returns; it never decides a policy, a price, a permission or a status.
- `unsafe` outside `core/` (the C ABI calls) and `shared-platform` (the OS FFI), `unwrap`/`expect`/`panic!` outside tests, `std::process::Command`, `std::net` or a global shortcut outside the UI.
- A committed `dist`: `web/apps/desktop/dist/` is built and gitignored, like `jniLibs/` and `c/lib/`.

---

## 2. Project layout

The target owns one Cargo workspace at `desktop/`, the Tauri app crate at `desktop/src-tauri/`, four owner crates, one xtask, one test program, the IPC fixtures and the packaging inputs. It owns no TypeScript.

```
desktop/                                      # Cargo workspace root (virtual manifest, no root package)
├── Cargo.toml                                # [workspace] members = ["src-tauri", "crates/shared/{tauri,json,platform,logging}", "xtask", "tests"]; resolver = "3"; [workspace.dependencies] pins; [profile.*] panic = "unwind"
├── Cargo.lock                                # committed (the app ships as a binary)
├── rust-toolchain.toml                       # pinned stable channel + x86_64-pc-windows-msvc, aarch64-pc-windows-msvc, x86_64-unknown-linux-gnu (aarch64-unknown-linux-gnu later)
├── .cargo/config.toml                        # [alias] xtask = "run -p xtask --"
├── dependency-owners.toml                    # the firewall registry: owner crate -> wrapped external crates
├── src-tauri/
│   ├── Cargo.toml                            # package "{project}-desktop"; [[bin]] name = "{project}-desktop"; build = "build.rs"; the ONE path dependency {project}-core = { path = "../../sdk", features = ["cabi"] }
│   ├── build.rs                              # tauri_build::build(); no network, no codegen beyond the Tauri schema
│   ├── tauri.conf.toml                       # productName, identifier "{project}.desktop", frontendDist, CSP, window, tray, bundle (TOML so the file can carry comments; .json5 is the fallback, [confirm] (S-25))
│   ├── capabilities/default.json             # the one capability: core window/event/menu/tray/app only; no http, shell, updater, fs, dialog, notification
│   ├── icons/                                # 32x32.png, 128x128.png, 128x128@2x.png, icon.ico, icon.png; the MSIX logos live under packaging/msix/assets/
│   └── src/
│       ├── main.rs                           # #![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]; fn main() { {Project}Desktop::run() }
│       ├── lib.rs                            # mod app; mod commands; mod core; mod ipc; mod platform; pub fn run()
│       ├── app/                              # composition_root.rs, window.rs, tray.rs, lifecycle.rs
│       ├── commands/                         # one module per core area: session.rs, loans.rs, holds.rs, fines.rs, account.rs, settings.rs, diagnostics.rs; error.rs
│       ├── core/                             # port.rs, adapter.rs, handle.rs, status.rs, callbacks.rs, events.rs, json.rs
│       ├── ipc/                              # commands.rs, events.rs, errors.rs, version.rs
│       └── platform/                         # keyring.rs, notifications.rs, startup.rs, single_instance.rs, paths.rs, logging.rs
├── crates/shared/
│   ├── tauri/                                # owner: tauri, tokio (async_runtime + oneshot)
│   ├── json/                                 # owner: serde, serde_json
│   ├── platform/                             # owner: windows, zbus, keyring, zeroize, getrandom
│   └── logging/                              # owner: tracing, tracing-subscriber, tracing-appender
├── xtask/                                    # check, check-header, check-ipc, check-acl; exactly these four subcommands
├── tests/                                    # package "{project}-desktop-tests": Cargo.toml and the ONE test program main.rs + support/ (FakeCore, FakeKeyStore, FakeNotifier, FakeStartup, temp dirs)
├── fixtures/ipc/                             # versioned command and event JSON examples, read by the Rust and the UI contract tests
└── packaging/
    ├── msix/                                 # AppxManifest.xml, assets/, StoreAssociation.json (product data)
    ├── appinstaller/                         # {project}.appinstaller (XML)
    └── nsis/                                 # installer.nsi and the licence/asset inputs
```

`desktop/tests` is a Cargo package, so `cargo test --workspace` builds `tests/main.rs` and its `FakeCore`: `tests/Cargo.toml` declares package `{project}-desktop-tests` and the one `[[test]] name = "contract"` at path `main.rs`.

`desktop/src-tauri/gen/` (the Tauri-generated capability schema) is generated by `tauri dev`/`tauri build` and gitignored. None of `desktop/` is committed as a build output: the exe, the MSIX, the NSIS installer and the `.appinstaller` package are built by their recipes.

The UI build is consumed, never produced:

```
web/apps/desktop/                             # react-web's third app
├── src/                                      # app/, routes/, features/, entities/, shared/, ipc/, transport/tauri.ts
├── dist/                                     # built by react-web; gitignored; tauri.conf.toml frontendDist points here
└── package.json                              # @{project}/desktop; depends on @tauri-apps/api and the workspace packages
```

The Tauri config path from `desktop/src-tauri/` to the built UI is `../../web/apps/desktop/dist`; the shell never imports a file under `web/`.

---

## 3. Layer model

Five layers. Dependencies point inward; the build enforces the edge with Cargo path dependencies and one firewall check.

```
app            composition root and Tauri host
 ├── commands  one #[tauri::command] per core use case
 │    ├── core      CorePort and the C ABI adapter
 │    └── platform  OS adapters behind traits
 ├── ipc       the webview contract: types, names, version
 └── owners    shared-tauri, shared-json, shared-platform, shared-logging
```

| Layer | Folder | May depend on | May name | Must not contain |
|---|---|---|---|---|
| `app` | `src-tauri/src/app/` | `commands`, `core`, `platform`, `ipc`, `shared-tauri`, `shared-logging` | `tauri` through `shared-tauri`, the owner facades | business logic; a second constructor of the core; a direct `{c_prefix}_*` call |
| `commands` | `src-tauri/src/commands/` | `core` (the `CorePort` trait), `platform` (traits), `ipc` | `tauri` through `shared-tauri` (the command macro, `State`, `AppHandle`), `shared-json` | `{c_prefix}_*` symbols; an OS crate; a direct SQLite or file call |
| `core` | `src-tauri/src/core/` | `ipc`, `shared-json`, `shared-tauri` (the runtime handle only) | the C ABI (`{c_prefix}_*`), `serde_json` through `shared-json` | `tauri`; an OS crate; a widget or window type; business rules |
| `platform` | `src-tauri/src/platform/` | `shared-platform`, `shared-logging` | the OS crates through the owner only | `tauri`; the C ABI; a window or webview type; user text |
| `ipc` | `src-tauri/src/ipc/` | `shared-json` | serde through the owner | `tauri`; the C ABI; an OS crate; a runtime or I/O call |

Rules:

1. **`ipc` is pure data.** It holds `#[derive(Serialize, Deserialize)]` request, response and event types, the command and event name constants, `DESKTOP_IPC_VERSION` and the error payload. It has no behavior beyond a `validate()` that checks a length or a range.
2. **`core` is the only layer that names a `{c_prefix}_*` symbol.** `app` and `commands` see `Arc<dyn CorePort>`; the one `extern "C"` block is `core/adapter.rs`, and the callback trampolines are `core/callbacks.rs`; `xtask check` greps for `{c_prefix}_` everywhere else.
3. **`platform` is the only module that names an OS crate.** The four owner crates wrap the OS; the layer rule is `platform -> shared-platform` only.
4. **`commands` orchestrates, never decides.** A command may call two C ABI verbs for one user action (sign-in is `login` then `verify_otp`); it may not apply a policy, compute a price or choose a status. The core returns the outcome; the command converts it to `ipc`. The one approval-decision command is `decide_approval`: its request is `{ approval_id, decision }` with `decision` `approved` or `denied`, it calls `{c_prefix}_core_approve_step` or `{c_prefix}_core_deny_step`, and it never decides policy: it relays the user's decision and returns the approval record's fields.
5. **`app` is the composition root.** It is the only place that constructs `CabiCore`, `KeyStore`, `Notifier`, `Startup`, `SingleInstance`, `Paths` and `ShellLog`, registers the `generate_handler!` list, builds the tray and the window, and runs the event loop. It owns the shutdown order: `core.shutdown()` (a C ABI verb), drop the `CoreHandle` (`_free`), then destroy the tray and exit. A second `CabiCore` in one process is a startup error (`CORE_ALREADY_CREATED` from the core).
6. **No cycles.** `ipc` names nothing; `core` names `ipc`; `platform` names neither; `commands` names both; `app` names all. `core` and `platform` never name each other.
7. **The `tauri` macro exception.** `shared-tauri` is the only crate that depends on `tauri`; it re-exports the crate as `shared_tauri::tauri`. `commands` uses `#[shared_tauri::tauri::command]`, `tauri::State` and `tauri::AppHandle` through that re-export; `app` uses the whole re-exported API. `core`, `platform` and `ipc` may not. `shared-tauri` is also the only owner of the runtime primitives.
8. **One runtime.** The shell uses Tauri's async runtime (`tauri::async_runtime`, re-exported by `shared-tauri`); it builds no second tokio runtime. The C ABI call runs on `spawn_blocking`; the network-backed result is awaited on a `oneshot` with `COMMAND_TIMEOUT_MS` (`[confirm] (S-25)`, provisional 30 s).
9. **One error path.** Every fallible layer returns its own typed error (`CoreError`, `PlatformError`, `IpcError`); `commands` maps them to `IpcError`. No `anyhow`, no string error, no `unwrap` outside tests.
10. **The C ABI's panic boundary is the shell's too.** Every callback body is wrapped in `catch_unwind`; a panic in a callback is logged and swallowed, never unwound into the core (D24; `c-abi-contract` `[panic_boundary]`).

---

## 4. Category inventory

Eighteen categories in five layers. Each is a folder the generator creates; a category with no member at generation time is still generated with its template and an empty module list.

| # | Category | Layer | Owns | Must not contain |
|---|---|---|---|---|
| 1 | `composition_root` | `app` | `run()`, the Tauri builder, managed `AppState`, `generate_handler!`, the setup hook, the `RunEvent` loop, the single-instance handoff, the shutdown order | a command body; a `{c_prefix}_*` call; a business rule |
| 2 | `window_and_tray` | `app` | the main window, the menu, the tray icon and menu, hide-on-close, show/focus on second launch, the localized tray labels the UI sets | a notification payload; a core call; a webview evaluation |
| 3 | `command` | `commands` | one `#[tauri::command]` per use case, its argument validation, its `CorePort` call, its `ipc` conversion | a `{c_prefix}_*` symbol; a SQL query; a policy |
| 4 | `error` | `commands` | `IpcError`, the mapping from `CoreError`/`PlatformError`, the registry code, the correlation id, the `details` allow-list | a stack trace; a token; user text; a server `message` |
| 5 | `port` | `core` | `CorePort` (one method per command), `CoreEvent`, `EventSink` (the `app` implements it over the Tauri `AppHandle`, so `core` stays Tauri-free), `LogSink` (the `app` implements it over `platform::ShellLog`), `CoreError`, the `BoxFuture` alias | `tauri`; a platform type; a wire DTO |
| 6 | `adapter` | `core` | `CabiCore`, the `extern "C"` block, `_new`/`_set_callbacks`/`_shutdown`/`_free`, the verb calls, JSON decode, the pending-completion map | a second handle; a background thread of its own; a `tauri` type |
| 7 | `handle` | `core` | the RAII `CoreHandle`, `Send + Sync`, `Drop` (`_shutdown` then `_free`), the null check | a clone of the raw pointer; a public raw handle |
| 8 | `callbacks` | `core` | the five `extern "C"` callbacks, `user_data` -> `CallbackSink` (which holds the `EventSink` and `LogSink` ports), the copy of borrowed views, the `UNSUPPORTED` answers, the panic guard | a long call on the callback thread; a core call back into the ABI |
| 9 | `events` | `core` | the event pump: parse `AgentEventRecord` JSON, map to `ipc::Event`, order, bound the queue, resolve `OPERATION_COMPLETED` by correlation id, emit through the `EventSink` port | a duplicate completion event to the UI; unbounded buffering; a blocking send |
| 10 | `commands` | `ipc` | the command name constants, request/response types, `DESKTOP_IPC_VERSION`, the `hello` payload | a Tauri import; a core type; a field named after a product feature |
| 11 | `events` | `ipc` | the event name constants, the `Event` enum, the envelope (`v`, `data`), the unknown-event rule | a core type; a model name; a raw pointer |
| 12 | `errors` | `ipc` | the error payload (`code`, `correlation_id`, `details`), the desktop-only codes, the `ErrorCode` bridge | a `message` from the server; a stack trace; PII |
| 13 | `keyring` | `platform` | `KeyStore`, the Windows Credential Manager (DPAPI-backed) adapter, the Linux Secret Service adapter, the 32-byte key generate/read/delete, zeroize | a plaintext file; a log of the key; a fallback that stores the key unencrypted |
| 14 | `notifications` | `platform` | `Notifier`, the Windows toast adapter (`AppNotification` when the pinned crates expose it, WinRT `ToastNotificationManager` otherwise; packaged), the Linux `org.freedesktop.Notifications` adapter, the activation route to the window | a notification body from free text; a token; a network call |
| 15 | `startup` | `platform` | `Startup`, the Windows MSIX `StartupTask` adapter and the unpackaged Startup-folder shortcut, the Linux `.desktop` autostart adapter, enable/disable/query | a silent enable; a Task Scheduler job; a second autostart entry |
| 16 | `single_instance` | `platform` | the Windows named mutex plus named pipe, the Linux lock file plus Unix socket, the forward-then-exit path | a network listener; a second window; a busy wait |
| 17 | `paths` | `platform` | the data, cache, log and config directories (`%LOCALAPPDATA%`, `%APPDATA%`, `$XDG_DATA_HOME`, `$XDG_STATE_HOME`), the app folder names | a path literal outside the constants; a write outside the app folders |
| 18 | `logging` | `platform` | `ShellLog`, the rolling local file, the redacting formatter, the allow-listed fields, the rotation caps | a command payload; a token; user text; a third-party sink |

---

## 5. Dependency firewall

The rule, the tiers and the `[owner_facades]` table of rust-backend's `external-dependency-wrapping.toml` are kept in structure. Every external crate is named only inside its owner crate (`desktop/crates/shared/{functionality}/`) and pinned once in `desktop/Cargo.toml [workspace.dependencies]`; `desktop/dependency-owners.toml` is the registry, read by `cargo xtask check`. Owner crates are not shared with `sdk/`: a name may appear in both workspaces only when both wrap the same crate behind the same facade core.

| Owner crate (lib) | Wraps | Purpose in the shell | Tier | Facade surface |
|---|---|---|---|---|
| `shared-tauri` (`shared_tauri`) | `tauri`, `tokio` (the runtime primitives Tauri already uses) | the Tauri builder, the window/menu/tray types, the async runtime handle, `oneshot`, `Mutex` | 1 | `shared_tauri::{Builder, App, AppHandle, Window, WebviewWindow, Menu, TrayIcon, Manager, Emitter, Listener}`, `shared_tauri::async_runtime`, `shared_tauri::oneshot`, `shared_tauri::Mutex`; no `reqwest`, no `http` client |
| `shared-json` (`shared_json`) | `serde`, `serde_json` | the C ABI record JSON and the IPC payload JSON | 1 | `shared_json::{Serialize, Deserialize}`, `shared_json::{Value, from_str, to_string, to_vec}`; `serde`/`serde_json` are not re-exported whole |
| `shared-platform` (`shared_platform`) | `windows`, `zbus`, `keyring`, `zeroize`, `getrandom` | the Windows Credential Manager (DPAPI-backed), named mutex/pipe, the Windows toast, `StartupTask`, the Linux Secret Service, `org.freedesktop.Notifications`, autostart, the 32-byte key | 1 | `KeyStore`, `Notifier`, `Startup`, `SingleInstance`, `Paths`, `PlatformError`; the OS crates never cross the facade |
| `shared-logging` (`shared_logging`) | `tracing`, `tracing-subscriber`, `tracing-appender` | the local rolling log, the redacting formatter, the `LogSink` bridge | 1 | `init_log(path, level, max_files, max_bytes)`, `ShellLog`, `LogField`, `LogLevel`; the tracing macros are re-exported, the subscriber is not |

Named exceptions: `thiserror` (every crate; the stack's one named exception) and `tauri-build` (the Tauri build script; a build-only dependency of `src-tauri` and of no other crate). `tauri` is a dependency of `shared-tauri` only, and `app` and `commands` name it through the `shared_tauri::tauri` re-export.

**Banned anywhere in `desktop/`** (compliance-scanned):

- Any HTTP client: `reqwest`, `hyper`, `ureq`, `curl`, `isahc`, `surf`, `awc`; any WebSocket client: `tokio-tungstenite`, `tungstenite`, `ws`; any gRPC client: `tonic`, `grpcio`, `prost` with a transport. `tauri-plugin-http`, `tauri-plugin-updater`, `tauri-plugin-shell`, and every `tauri-plugin-*` that opens a socket, spawns a process or downloads a file (S-18, L-07).
- The capabilities `http:*`, `shell:*` (including `shell:allow-execute`), `updater:*`, `fs:*`, `dialog:*`, `notification:*`, `process:*`; `dangerousDisableAssetCspModification`; `withGlobalTauri = true` (S-18).
- Any ads, push, third-party analytics, crash-reporting or payment-provider SDK (`_cross_target` `cross-workspace-owners [banned.any_client]`).
- `openssl`, `native-tls`, `rustls-native-certs`, `rustls-platform-verifier` (L-12; D25). The shell has no TLS.
- `anyhow`, `async-trait`, `rayon`, `lazy_static`, `once_cell` (std `OnceLock`/`LazyLock`), `log` (direct), `env_logger`, a second `serde`/`serde_json` owner, a `tauri` dependency outside `shared-tauri`, a second `tracing` subscriber.
- `unsafe` outside `core/` (the C ABI calls and the callback trampolines) and `shared-platform` (the OS FFI); `#![deny(unsafe_code)]` everywhere else, with `// SAFETY:` on every unsafe block that remains.
- `std::process::Command`, `std::net`, `std::thread::spawn` outside `shared-tauri`'s runtime, `std::sync::mpsc` across an await (use `shared_tauri::oneshot`), a `block_on` inside a command, a lock held across an await.
- A `[features]` table outside `desktop/src-tauri/Cargo.toml` (the app's one `custom-protocol` feature is Tauri's; no other feature exists), a second `[[bin]]`, a `build.rs` outside `src-tauri/` and the owner crates, a `panic = "abort"` profile, `strip = "symbols"` on the release profile (the C ABI panic guard needs unwind and the symbol names in a crash report).
- A local definition of a C ABI constant (`{C_PREFIX}_ABI_VERSION`, a status name), a wire constant or a registry code: they are read from the C ABI's `{c_prefix}_abi_version()` or the `IpcError` code, never respelled.

**Enforcement.** `cargo xtask check` greps every `Cargo.toml` and `.rs` under `desktop/` for a crate outside its owner, validates `dependency-owners.toml` against the manifests, checks the workspace members, the `mod.rs` chains, the folder structure, the layer edges, the one `extern "C"` block in `core/adapter.rs`, the one `#[tauri::command]` location, the capability file's permission list, the `tauri.conf.toml` `frontendDist` and CSP, the IPC fixture set and the header declarations. `cargo audit` runs on `desktop/Cargo.lock` in the `audit` CI job. Every `#[allow]` carries `// reason:`.

---

## 6. Element types and comment syntax

The target's language is Rust. The UI's TypeScript is `react-web`'s and is not generated here. The config and packaging files are data formats and carry the stakeholder block only where the format allows a comment.

**Rust.** `//!` module headers; `/* ... */` blocks (no asterisks) above structs, enums, traits, impls, trait impls, public functions and methods; `///` above fields, variants, constants and private helpers; `//` with the prefixes of `prefixes.toml` inside bodies; `// SAFETY:` above every `unsafe` block; `// reason:` above every `#[allow]`. Line length 100. Dates follow `date-format.toml`; `N/A` versus `None` follows `none-vs-na.toml`. The stakeholder block is `_cross_target`'s eight sections, included once per element template that carries stakeholder lines; the `inline-field`, `inline-variant` and `inline-constant` templates carry none, and the generated-header module template carries none (`stakeholder_block = "none"`):

```
[[sections]]
type = "include"
path = ".code-generation-config/stack/_cross_target/comment-structures/_stakeholder_metadata.toml"
```

The include sits after the element's own sections; a generator expands it into the eight lines (`Created_on`, `Created_by`, `Updated_on`, `Updated_by`, `Reviewed_by`, `Review_date`, `Domain_expert`, `Related_tickets`). `Domain_expert` uses `comment-conventions/formatting.toml [domain_expert_defaults]`: `Platform Engineer` for `app`, `core`, `platform`, `ipc` and `build`; `Product Owner` for `commands` (the user-facing command surface). `Related_tickets` is a full tracker URL or `N/A` (L-06).

**Element map.** The Rust elements are the `_element_map.toml` rows; the target adds no language and no coverage cell. The `file` element is the target's local element for the data formats (it is not an `_element_map` row): it documents `tauri.conf.toml`, `AppxManifest.xml`, the `.appinstaller` and `installer.nsi`.

| Element | Desktop construct | Format |
|---|---|---|
| `module` | every `.rs` file of a category; `main.rs`, `lib.rs`, `mod.rs` | `//!` |
| `struct` | a struct, the `AppState`, a `CoreHandle`, an adapter, an `IpcError` payload builder | `/* */` |
| `enum` | `CoreError`, `PlatformError`, `IpcError` code enum, `ipc::Event` | `/* */` |
| `trait` | `CorePort`, `KeyStore`, `Notifier`, `Startup`, `SingleInstance`, `Paths`, `ShellLog` | `/* */` |
| `impl` | an inherent impl, a constructor, a `Drop` | `/* */` |
| `trait_impl` | `impl KeyStore for WindowsKeyStore`, `impl Notifier for LinuxNotifier`, `impl CorePort for CabiCore` | `/* */` |
| `method` | a method, a `#[tauri::command]` function's body helper | `/* */` |
| `function` | a free function, the `extern "C"` callback bodies, `run()` | `/* */` |
| `inline-field` | a struct field, an `IpcError` field, a config field | `///` |
| `inline-variant` | an enum variant, an `ipc::Event` variant | `///` |
| `inline-constant` | a `const`, the command/event names, `DESKTOP_IPC_VERSION`, `COMMAND_TIMEOUT_MS` | `///` |
| `file` | `tauri.conf.toml`, `AppxManifest.xml`, `.appinstaller`, `installer.nsi` | `#` (TOML), `<!-- -->` (XML), `;` (NSIS) |

**Config and packaging formats.** `tauri.conf.toml` uses `#` comments and carries the stakeholder block at the top. The MSIX manifest and the `.appinstaller` are XML; both take the one `build/msix_manifest.toml` `file` shape, an `<!-- ... -->` block after the XML declaration, and the `.appinstaller` adds no separate template. `installer.nsi` carries it as `;` lines. `capabilities/default.json` is strict JSON and cannot carry a comment: it is the one exception, and its owning template `build/tauri-and-msix.toml [files]` records the same stakeholder values in the generated file's review note. The `icons/` binaries carry no comment; they are assets, not source.

**Section sets.** The Rust templates carry the source sections (`Purpose`, `Responsibilities`, `Collaborators`, `Invariants`, `Thread Safety`, `Error Handling`, `Performance Considerations`, `Examples`, then the stakeholder group). The target adds:

- `Platform Support` on every adapter and on `app`: `Windows`, `Linux`, `macOS later`; the exact API and the fallback.
- `IPC Contract` on `ipc` types: the command or event name, the direction, the version.
- `Privilege` on a command or adapter that touches the keyring, a notification, startup or the single-instance socket: what it can do and what it never does.
- `Accessibility` on `app/window_and_tray` and on `commands`: the keyboard path, the focus behaviour, the screen-reader label source.
- `Packaging` on a `build` file: which artefact consumes it (MSIX, `.appinstaller`, NSIS) and whether it is shipped.

---

## 7. File inventory

All paths relative to `.code-generation-config/stack/desktop/`. Five sub-folders, same names as the model. Counts: folder-structures 14, design-rules 45, code-structures 28, comment-structures 39, compliance-test-prompts-for-llm-agent 1. **Total 127 files.** `mirror = false`: the target has no shared DDD modules and keeps no `shared/_template` mirror of `modules/_template`.

### 7.1 folder-structures (14)

- `workspace.toml` — the Cargo workspace, the app crate, the four owners, `xtask`, `tests/`, `fixtures/ipc/`, `rust-toolchain.toml`, `.cargo/config.toml`, `dependency-owners.toml`, the profile rules (`panic = "unwind"`).
- `dependency_owner.toml` — the four owners, their wrapped crates, `not_an_owner` (the app crate, `core`, `platform`, `ipc`), `reserved_names`, `consumers`.
- `app/composition_root.toml` — `run()`, the builder, `AppState`, the handler list, the setup hook, the shutdown order.
- `app/window_and_tray.toml` — the main window, the menu, the tray, hide-on-close, the localized labels.
- `commands/command.toml` — one command module, the function shape, the argument validation, the `CorePort` call, the `ipc` conversion.
- `commands/error.toml` — `IpcError`, the mapping table, the desktop-only codes, the `details` allow-list.
- `core/port.toml` — `CorePort`, `CoreEvent`, `EventSink`, `LogSink`, `CoreError`, the `BoxFuture` alias.
- `core/adapter.toml` — `CabiCore`, the `extern "C"` block, the lifecycle, the verb map, the pending-completion map.
- `core/handle.toml` — the RAII handle, `Send + Sync`, `Drop`.
- `core/callbacks.toml` — the five callbacks, `user_data` -> `CallbackSink` (with the `EventSink` and `LogSink` ports), the copy rules, the `UNSUPPORTED` answers, the panic guard.
- `core/events.toml` — the event pump, the ordering, the bound, the completion resolution, the webview emit.
- `ipc/contract.toml` — commands, events, errors, `DESKTOP_IPC_VERSION`, the envelope, the unknown-event rule.
- `platform/adapters.toml` — keyring, notifications, startup, single instance, paths, logging: the traits and the two OS adapters each.
- `build/packaging.toml` — `tauri.conf.toml`, `capabilities/default.json`, `icons/`, `AppxManifest.xml`, `{project}.appinstaller`, `installer.nsi`, the recipes that build them.

### 7.2 design-rules (45)

`_cross_cutting/` (30 files; 25 rule_ids and the 5 comment-convention files):

| Group | Files | rule_ids |
|---|---|---|
| `comment-conventions/` | `date-format.toml`, `formatting.toml`, `inline-comments.toml`, `none-vs-na.toml`, `prefixes.toml` (5) | none |
| `dependencies/` | `external-dependencies.toml`, `external-dependency-wrapping.toml` (2) | 2 |
| `error-handling/` | `ipc-errors.toml`, `core-errors-and-propagation.toml` (2) | 2 |
| `naming/` | `file-naming.toml`, `function-naming.toml`, `type-naming.toml` (3) | 3 |
| `organization/` | `folder-structure-rules.toml`, `new-project-setup.toml` (2) | 2 |
| `platform/` | `windows-support.toml`, `linux-support.toml`, `packaging-and-signing.toml`, `notifications-tray-and-startup.toml`, `accessibility.toml` (5) | 5 |
| `security/` | `model-opacity-and-single-client-path.toml`, `capabilities-and-acl.toml`, `secrets-and-keyring.toml` (3) | 3 |
| single files | `layer-dependencies.toml`, `separation-of-concerns.toml`, `no-inline-literals.toml`, `primitive-wrapping.toml`, `constants-placement.toml`, `ipc/command-and-event-contract.toml`, `testing/testing-strategy.toml`, `observability/logging-and-correlation.toml` (8) | 8 |
| **total** | **30** | **25** |

Per layer (5): `app/_app_layer_rules.toml`, `commands/_commands_layer_rules.toml`, `core/_core_layer_rules.toml`, `platform/_platform_layer_rules.toml`, `ipc/_ipc_layer_rules.toml`, each with `allowed_imports`, `forbidden_imports`, `allowed_crates`, `layer_edge`, `dependency_firewall`.

Per category (10): `app/composition_root.toml`, `app/window_and_tray.toml`, `commands/commands.toml`, `commands/errors.toml`, `core/port-and-adapter.toml`, `core/callbacks-and-events.toml`, `ipc/contract.toml`, `platform/adapters.toml`, `build/tauri-and-msix.toml`, `build/nsis-and-appinstaller.toml`.

### 7.3 code-structures/rust (28)

- `modules/_template/{layer}/{category}.toml` (20): `app/{composition_root,window_and_tray}`, `commands/{command,error}`, `core/{port,adapter,handle,callbacks,events,json}`, `ipc/{commands,events,errors,version}`, `platform/{keyring,notifications,startup,single_instance,paths,logging}`. Keys: `[metadata] rust_type`, `[formatting]`, `[template] name_pattern`, `[derives]`, `[fields]`, `[methods]`, `[dependency_injection]`, `[imports]` + `[imports.rules]` + `[imports.ordering]`, `[documentation] comment_structure_ref`, `[examples] output_example` (a complete, commented lending example per file).
- `shared/_template/dependency_owner/{tauri_owner,json_owner,platform_owner,logging_owner}.toml` (4): the four owner shapes, `[owner] wraps`, `[facade]`, `[consumers]`, `[examples]`.
- `build/{tauri_config,msix_manifest,nsis_script}.toml` (3): the `tauri.conf.toml`, `AppxManifest.xml` and `installer.nsi` templates, with the placeholders for the Store identity, the architectures and the version.
- `testing/fake_core.toml` (1): `FakeCore` (scripted `CorePort` responses, recorded calls, `emit(event)`), `FakeKeyStore`, `FakeNotifier`, `FakeStartup`; no mocking library.

### 7.4 comment-structures (39)

`modules/_template/{layer}/{category}/{module,element}.toml` (36; two per category: a module header and one file named for the category's primary element, e.g. `struct.toml`, `function.toml`, `enum.toml` or `trait.toml`, as `_element_map.toml` resolves it). The primary element per category: `struct` for `composition_root`, `window_and_tray`, `adapter`, `handle`, `events`, `ipc/commands`, `single_instance`, `logging`; `function` for `command`, `callbacks`, `paths`; `enum` for `error`, `ipc/events`, `ipc/errors`; `trait` for `port`, `keyring`, `notifications`, `startup`. The build files take `build/{tauri_config,msix_manifest,nsis_script}.toml` (3). Each carries `[metadata]` (`layer`, `category`, `element_type`, `comment_format`, `line_prefix`, `description`), `[format]`, `[[sections]]` with the source minimums, the desktop sections of §6 where they apply, and the one `include` entry: all 39 templates carry the stakeholder block (the inline templates of §6 are Rust element shapes, none of which is in this inventory).

### 7.5 compliance-test-prompts-for-llm-agent (1)

`design-rules-compliance-prompts.md`: the scan roots for `desktop/` (`src-tauri/src/**`, `src-tauri/tauri.conf.toml`, `src-tauri/capabilities/**`, `src-tauri/Cargo.toml`, `src-tauri/build.rs`, `crates/shared/**`, `xtask/**`, `tests/**`, `fixtures/ipc/**`, `packaging/**`, `Cargo.toml`, `dependency-owners.toml`, `rust-toolchain.toml`), the table `| Rule ID | Description | Compliance Scan Prompt |` with one row per `rule_id` (40: 25 `_cross_cutting`, 5 layer and 10 category) plus a `comment-conventions` row keyed by folder name (41 rows), and the master prompt pointing at `.code-generation-config/stack/desktop/design-rules/`. The scan-roots prose spells `src-tauri/tauri.conf.toml`; the table rows call it "the Tauri configuration", because check 5 treats a `*.toml` name in a row as a config path and the file is a generated repo config, not one of this tree's files. Every prompt names the mechanical check that already covers the rule (`cargo xtask check`, `cargo xtask check-header`, `cargo xtask check-ipc`, `cargo xtask check-acl`, `cargo test`) so the agent reconciles a scan finding with the mechanical result. Greps use the tokens `{project}`, `{c_prefix}` and `{C_PREFIX}`, never a literal project name.

### 7.6 Totals

14 + 45 + 28 + 39 + 1 = **127 files**. The app's generated `dist`, the exe, the MSIX, the `.appinstaller` package and the NSIS installer are build outputs, not config files, and are not counted.

---

## 8. Depth calibration

Each generated file matches the depth of the model file it mirrors, read before writing:

| Kind | Model file | Lines | What carries over |
|---|---|---|---|
| folder-structures category | `stack/c-lib/folder-structures/abi/functions.toml` | 50 | `[category]` description that states the rule; every path form; the file and test names |
| folder-structures owner | `stack/rust-sdk/folder-structures/dependency_owner.toml` | 74 | `consumers`, `reserved_names`, `not_an_owner`, the examples table |
| layer rules | `stack/c-lib/design-rules/_cross_cutting/layer-dependencies.toml` | 203 | one table per layer, ✅/❌ examples, the enforcer named |
| cross-cutting rule | `stack/c-lib/design-rules/_cross_cutting/no-inline-literals.toml` | 241 | the constant kinds, the naming conventions, the scan, one worked example |
| category rule | `stack/rust-sdk/design-rules/domain/errors.toml` (131), `.../infrastructure/adapters.toml` (155) | 131–155 | named rules, `[quick_check]`, one full worked example in the lending domain |
| code-structures template | `stack/c-lib/code-structures/c/modules/_template/abi/functions.toml` (209), `.../handles.toml` (213) | 209–213 | complete, commented `output_example`s, `[functions]` with signatures, the `[rendered.*]` examples and the `[examples]` table, import rules |
| owner template | `stack/rust-sdk/code-structures/rust/shared/_template/dependency_owner/tier1_facade.toml` | 150 | the facade shape and the "only importer" rule |
| comment element (function) | `stack/c-lib/comment-structures/modules/_template/abi/functions/method.toml` | 332 | the full section set, the stakeholder include, the `@param`/`@return`/`@retval` form |
| comment element (file) | `stack/c-lib/comment-structures/shared/_template/abi/header/module.toml` | 153 | the file header, the provenance; no stakeholder block (the generated header is exempt) |
| compliance prompts | `stack/c-lib/compliance-test-prompts-for-llm-agent/design-rules-compliance-prompts.md` | 152 | the scan-roots paragraph, one row per `rule_id`, the master prompt |

Example vocabulary for every generated example: the library-lending sample domain of `stack/examples/library/` (S-1): loans, renewals, holds, fines, receipts, reading logs, the desk; `LoanId`, `LoanKind`, `KioskController`, `Circulation`, `Desk`, `Fines`, `ReadingLog`, `Receipt`, `Notices`. Never the source model's e-commerce examples, and never this product's features.

---

## 9. Boundary obligations (from `_cross_target`)

The 20 `_cross_target` design-rules files, the verdict for `desktop`, and the one-line reason. An exclusion from a safety-critical scope cites the ledger row that names it; the three such exclusions are the subject of §9a item 1.

| # | File (`rule_id`) | Verdict | Reason |
|---|---|---|---|
| 1 | `_cross_target_rules.toml` (`cross-target-rules`) | **binds** | D40: every registry id; the id list and the prose example gain `desktop` |
| 2 | `organization/monorepo-layout.toml` (`monorepo-layout`) | **binds**; `[android_build]` **excludes** | §2.1, D1: `desktop/` builds with Cargo and Tauri, never Gradle |
| 3 | `organization/contracts-workspace.toml` (`contracts-workspace`) | **binds** | §3.4, D2: it consumes contract vocabulary across the C ABI and copies none of it into a desktop type |
| 4 | `organization/cross-workspace-owners.toml` (`cross-workspace-owners`) | **binds**; `[banned.android_manifests]` **excludes** | §5.3, L-07: the file binds; four inner groups (`rust_workspaces`, `model_provider`, `any_client`, `single_client_path`) bind, and `banned.android_manifests` excludes |
| 5 | `organization/generated-artefacts.toml` (`generated-artefacts`) | **binds** | §4.5, D4: a new `[desktop]` table and the IPC fixtures; the `dist` and the binaries are built, not committed |
| 6 | `naming/project-identity.toml` (`project-identity`) | **binds** | §9.4, L-01: the `{project}-desktop` identifier and the `{project}.desktop` package identity/AUMID |
| 7 | `naming/naming-translation.toml` (`naming-translation`) | **binds** | §9.2.8, §9.2.9: the `rust` and `json` cells exist; the IPC payloads follow them |
| 8 | `principles/principle-matrix.toml` (`principle-matrix`) | **binds** P1–P13 | §9.1: each principle in the shell's own idiom; P9 has a composition root, P11 has the IPC/CorePort contract |
| 9 | `contracts/wire-contract.toml` (`wire-contract`) | **binds**; `[clients]` unchanged | it is not a client; `permitted` stays `rust-sdk`, `react-web`, and the statement adds `desktop` to the targets that reach the backend only through the core (L-07, D3) |
| 10 | `contracts/model-opacity.toml` (`model-opacity`) | **binds**; `[grep_patterns]` **binds** | §9.2.2, D17: the shell, the IPC and the packaging carry no model/provider/prompt word; the Rust and config files are scanned |
| 11 | `contracts/uniffi-contract.toml` (`uniffi-contract`) | **excludes** | §9.2.3, §9.2.4: it is a C host; it has no generated bindings and no `sdk_api_version()` check (S-18) |
| 12 | `contracts/c-abi-contract.toml` (`c-abi-contract`) | **binds**; new `[host_obligations]` and `[hosts.desktop]` | it is the first real C host: statuses, callbacks, ABI version, thread rules (S-18, L-22, L-108) |
| 13 | `contracts/versioning-compatibility.toml` (`versioning-compatibility`) | **binds**; new `[[seams]]` | §9.2.5, D40: `desktop-ipc` is a seam like `wasm`; the `c-abi` seam already exists |
| 14 | `contracts/shared-vocabularies.toml` (`shared-vocabularies`) | **binds** | §9.2.8, D2: the C ABI's vocabulary arrives through the core's re-export; no desktop-owned spelling |
| 15 | `contracts/error-code-registry.toml` (`error-code-registry`) | **binds** | §9.2.8, D13: codes cross as strings in the C ABI event/error JSON and become the `IpcError.code` |
| 16 | `security/security-privacy.toml` (`security-privacy`) | **binds**; `[play_policy]` **excludes** | the committed-file scans cover `desktop/`; the Play rules are Android-only (S-18, §1.3) |
| 17 | `security/redaction.toml` (`redaction`) | **binds**; `[redaction_points]` **excludes** | the shell logs through `LogSink` and redacts what it logs; it holds no redaction point (S-18; D16, §9.2.6) |
| 18 | `observability/observability-correlation.toml` (`observability-correlation`) | **binds** | §9.2.7: the correlation id is in every command and event; the local log uses the allow-listed fields |
| 19 | `comments/cross-language-comments.toml` (`cross-language-comments`) | **binds** | §6.1, §6.2: the Rust element set and the stakeholder include; no new language |
| 20 | `product/feature-scope.toml` (`feature-scope`) | **binds** | §1.1, D38: the shell exposes the phase-1 features the product's `module_ownership` gives it; no feature module is invented |

**Inner scopes.** Each inner scope of a file that binds `desktop` gets its own verdict:

| File:table | Verdict | Reason |
|---|---|---|
| `monorepo-layout:android_build` | **excludes** | §2.1, D1: Cargo and Tauri, never the Gradle build |
| `cross-workspace-owners:banned.rust_workspaces` | **binds** | §5.3, L-110: `desktop/` has a `Cargo.toml`; the Rust workspace bans apply (anyhow, async-trait, openssl, the platform verifiers, a second kernel). The one clarification is §9a item 8 (the desktop's one serde owner). |
| `cross-workspace-owners:banned.model_provider` | **binds** | §5.3, D17: no model-provider SDK or call; the core is the only caller |
| `cross-workspace-owners:banned.any_client` | **binds** | §5.3, D15, D30, D34: no ads, push, analytics, crash-reporting or payment SDK |
| `cross-workspace-owners:banned.single_client_path` | **binds** | no HTTP, WebSocket or gRPC client; the UI talks to the shell, the shell to the core (L-07, S-18) |
| `cross-workspace-owners:banned.android_manifests` | **excludes** | §1.3: `desktop/` has no `AndroidManifest.xml`; the scope is safety-critical, so S-18 names it (§9a item 1) |
| `model-opacity:grep_patterns` | **binds** | §9.2.2, D17: the scan covers `desktop/`; the UI is scanned under `react-web` |
| `security-privacy:play_policy` | **excludes** | §1.3: no Android manifest and no Play surface; safety-critical, so S-18 names it (§9a item 1) |
| `redaction:redaction_points` | **excludes** | D16, §9.2.6: the two points are the core and the backend; the shell logs through `LogSink`; safety-critical, so S-18 names it (§9a item 1) |
| `principle-matrix:principles` P1–P8, P10, P12, P13 | **binds** | §9.1: each in the shell's idiom |
| `principle-matrix:principles` P9 | **binds** | §9.1: `app/composition_root` is a composition root; the shell has no business modules |
| `principle-matrix:principles` P11 | **binds** | §9.1, §3: the layers meet only at `ipc` and `CorePort`, the shell's contract |

The three safety-critical exclusions are recorded by S-18's amendment, applied in A3. S-18 accepts the research memo, whose §5.4 proposes exactly these three; §7.2.1 requires the row's text to name the id and the scope, and the row now carries the one sentence. `check_config.py --binds desktop` lists the exclusions with the S-18 reason and check 10 accepts them.

### 9a. Change requests for onboarding steps 3 to 6

The seven steps of `_cross_target` §7.2.1, and where this blueprint prepares each: **(1)** the ledger rows S-16 and S-18 are written, and S-18's amendment has landed; item 1 below records it; **(2)** this blueprint; **(3)** the registry row, the `[tree]` entry, the workspace, the edges, the recipes and the CI job are items 2–5; **(4)** a verdict in every file-level and inner scope is §9 and item 6; **(5)** the coverage cells are item 7; **(6)** the seam host tables are item 9; **(7)** `check_config.py` and `check_config.py --binds desktop` are the review gate after the config folder exists. The rest of this section is the change request for each; the branch applies those that do not wait for activation. The line numbers are the 4th-Nov-2026 writing, and the named table or key is authoritative where one is given.

**1. Ledger amendment (step 1 follow-up; applied in A3).** S-18 accepts the research memo and its answer now spells the three safety-critical exclusions: "`desktop` is excluded from `security-privacy:play_policy`, `redaction:redaction_points` and `cross-workspace-owners:banned.android_manifests` because it has no Android manifest, no Play surface and no redaction point; it binds the rest of each file." Without that sentence the three exclusions fail the §7.2.1 rule that a safety-critical exclusion cites a row naming the id and the scope. `[confirm] (S-25)`

**2. Registry row, root entry and workspace** (step 3; `_cross_target` §7.2.1). Add to `stack/_cross_target/folder-structures/repo.toml [targets]`, after `[targets.swift-app]` (line 160):

```toml
[targets.desktop]
roots = ["desktop/"]
languages = ["rust"]
builds = ["desktop"]
status = "active"         # generated 5th-Nov-2026 (repo.toml [targets] header; _cross_target §7.2.1 step 3)
mirror = false
```

Add `"desktop/"` to `[tree] root_entries` after `"c/"` (line 190) and a `[tree.entries]` line ("Cargo workspace 5: the Tauri 2 shell ..."). Add `[workspaces.desktop]` beside `[workspaces.graphics]` (lines 270–286): `path = "desktop/"`, `root_package = "none"` (virtual workspace), `members = ["src-tauri", "crates/shared/tauri", "crates/shared/json", "crates/shared/platform", "crates/shared/logging", "xtask", "tests"]`, `contracts_path_dependencies = []`, `dependency_owners_registry = "desktop/dependency-owners.toml"`, `lock_file = "committed"`, `cargo_alias = ".cargo/config.toml [alias] xtask = \"run -p xtask --\""`, `target = "desktop"`.

**3. Dependency-flow edges and forbidden edges** (step 3; `monorepo-layout.toml`). Add `desktop = ["rust-sdk", "react-web"]` after `swift-app` (line 154). The `rust-sdk` edge is the one Cargo path entry `{project}-core = { path = "../../sdk", features = ["cabi"] }`; the `react-web` edge is artefact-only, the built `web/apps/desktop/dist`. Add a `[dependency_flow.test_time_reads]` entry for the header parity check (`reader = "desktop/xtask/** (check-header)"`, `reads = "c/include/{project}_core.h"`, `via = "std::fs::read_to_string"`, `purpose = "the hand-written extern block is compared with the header declarations; read-only, never written"`); this is a check-time read, not a build edge. Do not add a `build_time_reads` entry for `desktop/src-tauri/build.rs`: the Tauri build reads no committed file outside `desktop/`, and `frontendDist` is a runtime path. In `[forbidden_edges]` (lines 171–191): widen `cross_workspace_path` (line 181) to allow the one `../../sdk` entry in `desktop/src-tauri/Cargo.toml`; split `targets_to_web` (line 187) into the two named exceptions of S-16 (`desktop -> react-web` artefact-only; `browser-extension -> react-web` source `packages/*` only); add `desktop_to_backend` ("`desktop/` -> `backend/` is forbidden as a source, path or manifest edge") and `desktop_to_web_source` ("`desktop/` -> `web/` is allowed only as the built `dist`; no TS import, `package.json`, `tsconfig` path or Vite alias"). The check in `scripts/check_boundaries.sh` must attribute `tauri.conf.toml`'s `frontendDist` to the named artefact edge, not to a source edge.

**4. The fifth Cargo workspace** (D1, and the prose that counts workspaces and registry ids). D1 (`_cross_target.md:857`) says "Three Cargo workspaces"; `monorepo-layout.toml` says four and `repo.toml` says four, already one behind `graphics/`. Change to five with `desktop/` named: `_cross_target.md:857` (D1), `monorepo-layout.toml:22`, `:26`, `:46`, `:56`, `:245`; `repo.toml:2`, `:166`, `:218`, `:588`; `stack/scripts/clean_targets.txt:4-14` gains `desktop`. Add `desktop = "desktop/Cargo.toml: [workspace] members = ...; no root package"` to `monorepo-layout.toml [tree.workspaces]` (`:85-90`) and `desktop/Cargo.lock` to `lock_files` (`:90`). Then the registry-id counts in `_cross_target.md`: `:335` and `:452` read "all sixteen / the fifteen non-worker / the eleven active plus the five later"; `:452` lists the five new ids; every file row (`:456-475`) and inner-scope row (`:478-492`) gains the five verdicts. `status = "later"` does not change the id count.

**5. Recipes and CI** (step 3, once the row is active; `repo.toml`). Add `[justfile_recipes.fan_out.desktop]` after `[justfile_recipes.fan_out.ios]` (line 383) with `owner = "desktop"`, `lint = "cd desktop && cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo xtask check"`, `test = "cd desktop && cargo test --workspace"`, `fmt = "cd desktop && cargo fmt --all"`; the `cargo nextest` profile can join later. Add `[justfile_recipes.by_workspace]` entries `build-desktop` (requires `web/apps/desktop/dist`, fails with "run `just build-desktop-ui`" when absent), `build-desktop-ui` (`cd web && pnpm install --frozen-lockfile && pnpm --filter @{project}/desktop build`), `pack-msix`, `pack-nsis`, `check-ipc-drift` and `check-header`, and add those six names to the `recipes` list at `:385`; extend `build-sdk-c` (lines 440–447) with the Windows branch and the per-triple `c/lib/` output. Add `[ci.jobs.desktop]` after `[ci.jobs.ios]` (line 582): `fan_out = "desktop"`, `runs = ["lint", "test"]`, a **matrix** over `windows-2025` x64, `windows-11-arm` arm64 and `ubuntu-24.04` x64, `before = ["just build-desktop-ui"]`, `extra = ["just pack-msix", "just pack-nsis"]` on Windows, `nightly = ["tauri-driver-smoke"]` (the Narrator/UIA walkthrough is a release checklist, not a CI job). The current `[ci.jobs.*]` schema has a string `runner`; the matrix needs a `runner = { os = [...], arch = [...] }` key or a `runners` list `[confirm] (S-25)`. The `[ci.jobs.audit]` line (`cd desktop && cargo audit`, lines 586–602) waits for activation; A3 does not add it. The C ABI DLL and `check_exports` run in a Windows lane of the `c` job (CD-6), not in the `desktop` job: the shell links the rlib, so the desktop job proves the Rust link, and the C job proves the DLL contract.

**6. The 20 verdicts** (step 4). Step 4 applies these edits through the one migration script `stack/scripts/add_target_verdicts.py` (S-16), which writes all five ids in one pass; the table below is the script's specification, not a hand-edit list. The exact edits, file and line:

| File | Line(s) | Edit |
|---|---|---|
| `_cross_target_rules.toml` | 17, 172 | add `desktop` to `binds`; `[scope_convention] registry` (`:172`) lists all sixteen |
| `monorepo-layout.toml` | 18, 227 | add `desktop` to `binds`; add it to `[android_build.excludes]` at `:227` with the §2.1/D1 reason |
| `contracts-workspace.toml` | 17 | add `desktop` to `binds` |
| `cross-workspace-owners.toml` | 19, 120, 141, 163, 177, 208 | add `desktop` to the file `binds` and the four inner `binds` at `:120`, `:141`, `:163` and `:177`; add it to `[banned.android_manifests.excludes]` at `:208` |
| `generated-artefacts.toml` | 18, 179 | add `desktop` to `binds`; the host-library fields live in the `[[artefacts]]` row of the data file; the data-file table is item 14 |
| `project-identity.toml` | 17, 208 | add `desktop` to `binds`; new position 14 (positions 13-15 in S-16 order) |
| `naming-translation.toml` | 18 | add `desktop` to `binds` |
| `principle-matrix.toml` | 17, 45–141 | add `desktop` to the file `binds` and to every `[[principles]]` row |
| `wire-contract.toml` | 20, 58–62 | add `desktop` to `binds`; add `desktop` to the `[clients] statement` (not `permitted`) |
| `model-opacity.toml` | 18, 102, 148 | add `desktop` to `binds` and to `[grep_patterns] binds`; `[scan_roots].today` (`:148`) gains `desktop/` |
| `uniffi-contract.toml` | 19–28 | add `desktop` to `[metadata.excludes]` with the §9.2.3/§9.2.4 reason |
| `c-abi-contract.toml` | 17, 238–244 | add `desktop` to `binds`; new `[host_obligations]` and `[hosts.desktop]` after `:238` and before `:244` |
| `versioning-compatibility.toml` | 14, 87–91 | add `desktop` to `binds`; new `[[seams]]` rows for `desktop-ipc`, `relay` and `wear-companion` after the `c-abi` row |
| `shared-vocabularies.toml` | 18 | add `desktop` to `binds` |
| `error-code-registry.toml` | 17 | add `desktop` to `binds` |
| `security-privacy.toml` | 15, 114 | add `desktop` to `binds`; `[play_policy.excludes]` at `:114` gets `desktop` |
| `redaction.toml` | 14, 78, 115 | add `desktop` to `binds`; `[redaction_points.excludes]` at `:78` gets `desktop`; `[hosts_that_log]` at `:115` gains the desktop shell line |
| `observability-correlation.toml` | 14 | add `desktop` to `binds` |
| `comments/cross-language-comments.toml` | 14 | add `desktop` to `binds` |
| `feature-scope.toml` | 14 | add `desktop` to `binds` |

**7. Coverage cells and the comment tables** (step 5). `desktop`'s only language is `rust`; `shared-vocabularies.toml [coverage]` (line 161) and `naming-translation.toml [coverage]` (line 124) already carry the `rust` cell, so no new cell, column or projection is owed; the check passes once `desktop` is in the files' `binds`. The comment tables still omit the new ids: `_rendering.toml:16` becomes `targets = ["rust-backend", "rust-sdk", "desktop"]`; `:31` becomes `["kotlin-sdk", "kotlin-app", "wear-app"]` and `:43` says "in all three Kotlin targets' code-structure [formatting]"; `:68` becomes `["react-web", "browser-extension"]`; `:88` becomes `["swift-sdk", "swift-app", "macos-app", "watchos-app"]`. `_element_map.toml:17` adds `macos-app`, `watchos-app` and `wear-app` to the language prose, and the header comment at `:7` names them too; `:75` reads "composable.toml for @Composable (the Kotlin app targets)"; `:119` "none (the Kotlin apps' @Composable is composable.toml, a Kotlin-only element)"; `:121` and `:129` "view.toml (every SwiftUI target: swift-app, macos-app and watchos-app)"; `:127` "string-entry.toml (the Kotlin targets)". `_cross_target.md:357` and `:822` read "the Kotlin app targets", not "kotlin-app only". No new `[coverage]` cell or projection is owed; every language already has one. The product's `[module_ownership]` in `product/features/feature-scope.toml` gains a `desktop` entry per feature (the command that exposes it, or `none`); the values are product data and are not stated here.

**8. Cross-workspace-owners clarifications** (step 4). `[banned.rust_workspaces]` (line 120) binds `desktop` and its item "a second serde owner (any crate other than `contracts/crates/shared/serialization` naming serde or serde_json)" is read per workspace: `desktop/crates/shared/json` is the desktop workspace's one serde owner, and `sdk/` still names no serde. Add the clause to the item and `desktop` to the `binds` list. `[banned.single_client_path]` (line 176) adds `desktop` to `binds`; its `items` gain `tauri-plugin-http`, `tauri-plugin-updater`, `shell:allow-execute` and `tauri-plugin-shell` as named examples, and its `scope_note` gains "the desktop shell's UI calls the shell, and the shell calls the core; the webview's CSP allows no network origin".

**9. The C ABI host** (step 6; `c-abi-contract.toml`). Add `[host_obligations]` and `[hosts.desktop]` after the end of `[callbacks.status_mapping]` (line 238) and before `[blocking]` (line 244):

```toml
[host_obligations]
statement = "Every C host meets the seven obligations below and names how in its own [hosts.{id}] table"
"1_wrap" = "It wraps every {c_prefix}_* call in one adapter layer and imports them nowhere else"
"2_abi_version" = "It compares {C_PREFIX}_ABI_VERSION with {c_prefix}_abi_version() before {c_prefix}_core_new and refuses to start on a mismatch"
"3_header" = "It commits its declarations and drift-checks them against c/include/{project}_core.h"
"4_json" = "It parses every record as UTF-8 JSON and maps an unknown enum value to its own error, never a panic"
"5_errors" = "It maps every {c_prefix}_status_t to its own error type and keeps the registry code from {c_prefix}_last_error_detail"
"6_threads" = "It calls no verb on the UI thread, returns from every callback within CALLBACK_TIMEOUT_MS, and never calls back into the ABI from a callback"
"7_events" = "A network-backed verb returns OK with out_correlation_id; its result is the one OPERATION_COMPLETED event, matched by that id"

[hosts.desktop]
"1_wrap" = "desktop/src-tauri/src/core/ is the one layer naming a {c_prefix}_* symbol; core/adapter.rs holds the one extern block and core/callbacks.rs the trampolines; CorePort is the public edge"
"2_abi_version" = "hello reports {c_prefix}_abi_version() and compares it with EXPECTED_ABI_VERSION, a hand-maintained constant that cargo xtask check-header compares with the header's {C_PREFIX}_ABI_VERSION; a mismatch is CORE_INCOMPATIBLE and the window shows the update-required state"
"3_header" = "the extern block is hand-written and cargo xtask check-header diffs it against c/include/{project}_core.h"
"4_json" = "shared-json parses the record; an unknown kind is dropped with a log line (an event) or mapped to INVALID_ARGUMENT (a command)"
"5_errors" = "IpcError keeps the code from {c_prefix}_last_error_detail, read on the same spawn_blocking thread before it returns; the status name is a fallback only"
"6_threads" = "every verb runs on tauri::async_runtime::spawn_blocking; on_event and on_log copy the borrowed payload at once and return; read_screen, take_screenshot and perform answer UNSUPPORTED"
"7_events" = "the adapter keeps correlation id -> oneshot and forwards every other event to the webview in order"
abi_version = "{C_PREFIX}_ABI_VERSION"
header = "c/include/{project}_core.h"
library = "lib{project}_core (rlib linked in process; the .dll/.so is c-lib's test artefact)"
lifecycle = "_new, then _set_callbacks, then the first verb; _shutdown, then _free"
threading = "callbacks are one-directional; a re-entrant verb from a callback is refused by the core (CONFLICT)"
```

The `read_screen`, `take_screenshot` and `perform` members return `UNSUPPORTED` because a Windows or Linux shell cannot read another application's screen or act in it. The desktop's own webview is not a device screen. The core therefore falls back to its tree-only/no-device operation; the product's desktop scope must not require cross-app control (product data).

**10. The `desktop-ipc` seam** (step 6; `versioning-compatibility.toml`). Add after the `c-abi` row (lines 87–91):

```toml
[[seams]]
seam = "desktop-ipc"
contract = ".code-generation-config/stack/desktop/design-rules/_cross_cutting/ipc/command-and-event-contract.toml"
version = "DESKTOP_IPC_VERSION: u32"
home = "desktop/src-tauri/src/ipc/version.rs"
carried_by = "the hello command returns it; every event envelope carries it; the UI compares it on mount and shows the update-required state on a mismatch"
initial = "DESKTOP_IPC_VERSION = 1 at first release"
notes = "The contract fixtures are desktop/fixtures/ipc/*.json, read at test time by the Rust contract test and by web/apps/desktop's Vitest test"
```

The `uniffi` and `c-abi` rows are unchanged; `desktop` hosts the `c-abi` row and adds no `uniffi` host. The merged change adds three seams: `desktop-ipc` (S-18), `relay` (S-20) and `wear-companion` (S-21), each with its own `[[seams]]` row after the `c-abi` row. Write `[seams_rules] independent` (line 94) as "The nine numbers are independent: a change on one seam never bumps another"; write `new_seam` (line 96) to name all three rows and their decisions; write the `[quick_check]` list (line 150) as `(wire, uniffi, c-abi, wasm, jni-graphics, wasm-graphics, desktop-ipc, relay, wear-companion)`. The `[[seams]]` rows stay ordered as they are; the three new rows follow `c-abi`.

**11. The C header, the PE export check and MSVC** (c-lib; `c-lib.md` §1, §4.1 and §5.2, and `:301`). The deferred `{C_PREFIX}_API` item is now due:

- **CD-1 `{C_PREFIX}_API` and friends.** The generated header gets a prelude after the include guard: `{C_PREFIX}_API` (`__declspec(dllexport)` when `{C_PREFIX}_CORE_BUILD` is defined, `__declspec(dllimport)` for a consumer, empty when `{C_PREFIX}_CORE_STATIC` is defined, empty on non-Windows), `{C_PREFIX}_CALL` (`__cdecl` on Windows, empty elsewhere) and `{C_PREFIX}_MUST_USE` (`_Check_return_` when `_MSC_VER` and `_Check_return_` are defined, `__attribute__((warn_unused_result))` on GCC/Clang, empty otherwise). Every function declaration is `{C_PREFIX}_API <return> {C_PREFIX}_CALL name(...);`. cbindgen 0.29.4's `[fn]`/`[export]` keys may not place the macro; `sdk/xtask export-header` post-processes the rendered header deterministically and `just check-drift` covers it. If the pinned cbindgen gains the key, the post-pass is removed. The header still includes only `<stdint.h>`, `<stddef.h>` and `<stdbool.h>`. the prelude sits in `c-lib.md` §1, §4.1 and §5.2; D26 records the macro and the static/consumer switch.
- **CD-2 PE/COFF support in `check_exports.cmake`.** `c-lib.md:301` and `c/tests/abi/check_exports.cmake` know ELF (`--dynamic --defined-only --extern-only`) and Mach-O (`-gU`) only. Add a `SYSTEM` `Windows` branch: `dumpbin /nologo /exports "$LIB"` (or `llvm-readobj --coff-exports`), parse the ordinal/hint/RVA/name table, apply the same `^_?({c_prefix}_|uniffi_|ffi_)` allowlist and the same commented toolchain allowlist, and assert no `^_?{c_prefix}_native_` symbol. `c/CMakeLists.txt` finds `dumpbin` (or `llvm-readobj`) with `find_program` and passes `-DDUMPBIN=<path>`; script mode still reads only `NM`/`DUMPBIN`, `LIB` and `SYSTEM`. The `.dll` is the `LIB` argument on Windows; the import `.lib` is not an export table.
- **CD-3 MSVC build.** `c/CMakeLists.txt` and `c/toolchain/` gain an MSVC branch: `cflags_msvc.txt` (`/W4 /WX /permissive- /std:c11 /guard:cf /DYNAMICBASE /NXCOMPAT`), `cxxflags_msvc.txt` (`/std:c++17`), `{C_PREFIX}_SANITIZE=address` only (MSVC has no UBSan), and `test_header_cpp.cpp` builds with MSVC. `c/toolchain/versions.txt` gains the MSVC/Windows SDK pins.
- **CD-4 Per-triple `c/lib/`.** `c/lib/` becomes `c/lib/` so x64 and arm64 import libraries never collide; `{C_PREFIX}_CORE_LIB_DIR` points at the triple's folder; the imported CMake target gains `IMPORTED_IMPLIB` for the `.lib` and `IMPORTED_LOCATION` for the `.dll`. `c-lib.md:137` and `:175` follow.
- **CD-5 `build-sdk-c` Windows branch.** The `_cross_target` recipe (owned by rust-sdk) builds `cargo build -p {project}-core --release --features cabi --target {triple}` and copies `{project}_core.dll`, `{project}_core.dll.lib` (MSVC) and the optional `.pdb` into `c/lib/`. The C ABI's `panic = "unwind"` profile is unchanged.
- **CD-6 A host DLL is still a C host.** `tests/abi` on Windows links the imported target, not `dlopen`; the `check_exports` test runs on the `.dll`; `test_layout.c` asserts the LLP64 widths (the header already uses fixed-width types; `long` is never a data type). `c-lib.md:640` (RS-5) gains Windows as a host, not only Linux/macOS. Add a Windows lane to `[ci.jobs.c]` (or a `c-windows` job) that runs `just build-sdk-c` and the `c` fan-out, so `check_exports` sees a PE `.dll`; the `desktop` job does not run it.

**12. Rust-sdk changes** (S-18; `rust-sdk.md:57` (the `cabi` feature), `:60` (the toolchain targets), `:68` (xtask), `:84` (the `shared-cabi-bindings` layer); `c-lib.md:640` (RS-5)).

- **RD-1 toolchain.** `sdk/rust-toolchain.toml` adds `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc` and `x86_64-unknown-linux-gnu` (`aarch64-unknown-linux-gnu` later). No crate, source or feature change.
- **RD-2 header prelude.** `sdk/xtask export-header` emits CD-1's prelude and per-declaration macros. `sdk/crates/shared/cabi/bindings` changes only its doc/attribute surface if the macro needs a `#[must_use]`-style annotation; the `extern "C"` signatures do not change.
- **RD-3 Windows/Linux host class.** The sdk's `cfg(target_os)` owner seams gain the non-Android, non-iOS host class and compile on MSVC and GNU Linux. Device-only adapters stay stubbed; the `cabi` exports still build. `sdk/xtask check` and the `cabi` smoke tests run on Windows in the `desktop` CI job.
- **RD-4 `build-sdk-c`.** The recipe's Windows branch (CD-5); `c/lib/`; the `.dll`/`.lib` are built, never committed.
- **RD-5 no new feature.** `cabi` stays the only root feature (default off; the desktop enables it). The desktop's profile keeps `panic = "unwind"` because the sdk's `catch_unwind` needs it.
- **RD-6 `sdk/uniffi.toml` unchanged.** The desktop is not a UniFFI host; no `[bindings.*]` entry is added for it.

**13. react-web changes** (S-16, S-18; `react-web.md:112` (the `api-client` row), `:473` (features call one mutation each), §2.2, §9.2, §10.3).

- **RW-1 third app.** Add `web/apps/desktop` to the `web/` workspace: `web/pnpm-workspace.yaml` already matches `apps/*`; `stack/react-web/folder-structures/web-workspace.toml` header description and `[apps] staff_console_note`/`user_web_note`/`desktop_note` change "two apps" to "three apps" and name `apps/desktop`; `[workspace.workspace_file] packages` gains `extensions/*` for the browser extension only and no desktop edit; `[apps].shared_shape` reads "all three apps have the same src/ layers"; `[apps].no_app_imports` adds `apps/desktop`. Add `desktop_note = "apps/desktop/ (app 3: the Tauri UI, S-18)"` under `[apps]` and a `[apps.desktop]` table mirroring `[apps.staff_console]` with `packages = ["ui", "api-client", "i18n", "generated-types"]` and `never = ["wasm-redactor", "audio", "charts", "wasm-graphics", "FetchTransport"]`; `[packages].count` stays 8. The app is an app, not a third target: its manifest, routes, features, entities and shared helpers follow react-web's app rules. The app's build target is `build` in its `package.json`; the output is `web/apps/desktop/dist/`; its Vite config sets `base: "./"` so the Tauri `frontendDist` loads with relative asset paths, and it registers no service worker.
- **RW-2 the transport port.** `web/packages/api-client` gains `ApiTransport` (the typed operation surface: one method per operation the features already call), `ApiOperation`, `ApiResult` and the existing `ApiError` union. `createApiClient({ transport })` takes the port; `FetchTransport` is the default for `apps/web` and keeps the HTTP path, headers, idempotency, retry and SSE code. `apps/desktop` provides `TauriTransport` (`web/apps/desktop/src/transport/tauri.ts`) using `@tauri-apps/api/core` (`invoke`) and `@tauri-apps/api/event` (`listen`); it maps an operation to one shell command and does not retry (the core owns retries and idempotency). `apps/desktop` may not import `FetchTransport`, call `fetch`, open a `WebSocket` or an `EventSource`; an ESLint rule in `web/eslint.config.js` enforces it. The feature layer is reused unchanged.
- **RW-3 the UI contract test.** `web/apps/desktop/src/ipc/` has the runtime parsers for the command responses and the event envelope; a Vitest test reads `desktop/fixtures/ipc/*.json` at test time. Add a `monorepo-layout.toml [dependency_flow.test_time_reads]` entry for that read (`reader = "web/apps/desktop/src/ipc/** (Vitest)"`, `reads = "desktop/fixtures/ipc/*.json"`, `via = "test resource read"`, `purpose = "the desktop-ipc contract test; read-only, never written"`). The app's runtime reads no file outside `web/`.
- **RW-4 build and artefact.** `react-web.md` §2.5 and `stack/react-web/folder-structures/generated.toml` gain the `web/apps/desktop/dist` output: built by `pnpm --filter @{project}/desktop build`, gitignored, consumed by `desktop` as the built `dist` (S-16's named exception). The `web` CI job builds it; the `desktop` job builds it again or downloads the artefact; no second `pnpm` install is added to the repo.
- **RW-5 app rules.** `react-web.md` §9.2's registry table and §9.3's forbidden edges gain the `apps/desktop` row: it may import `@{project}/*` packages, `@tauri-apps/api` and its own `transport/`, never `FetchTransport`, `wasm-redactor` (the core redacts) or `audio` (the desktop has no microphone capture in v1; the app has no audio package). It has no SSE and no WebSocket.
- **RW-6 accessibility.** The app carries the WCAG 2.2 AA bar of §10.8 plus the desktop-specific checks: keyboard-only operation, visible focus not obscured by the tray/window chrome, 200% text and 200% OS scaling, Windows high-contrast (`forced-colors`), reduced motion, a screen-reader name for every control and a Narrator walkthrough script per release. The tray menu and the window title are the only native labels; the UI sets the tray labels through a `shell_set_tray_labels` command on mount and on locale change.

**14. Generated artefacts** (step 6; both files). The rule file is `stack/_cross_target/design-rules/organization/generated-artefacts.toml` (`binds` at `:18`); the data file is `stack/_cross_target/folder-structures/generated/artefacts.toml` (`[[artefacts]]` rows). In the rule file add `desktop` to `binds`. In the data file add the host-library and extension-locales `[[artefacts]]` rows beside the existing rows, add `[desktop]` after the `[ios]` table (the merged change also adds `[extension]`, `[macos]`, `[watchos]` and `[wear]`), and add the macOS fields to `[ios]` while `committed_generated_files = 34` stays:

```toml
[desktop]
architectures = ["x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc"]
min_windows = "11 22H2 (10.0.22621.0)"
webview2 = "Evergreen, the version shipped with Windows 11 22H2+"   # [confirm] (S-25): record the exact floor at scaffold
dll_size_budget_bytes = 0        # [confirm] (S-25): the stripped lib{project}_core.dll, per arch; set before the first release
exe_size_budget_bytes = 0        # [confirm] (S-25): the {project}-desktop.exe, per arch
msix_size_budget_bytes = 0       # [confirm] (S-25)
dist_path = "web/apps/desktop/dist"   # built by react-web, gitignored, never committed
msix_source = "desktop/packaging/msix/AppxManifest.xml"              # committed
msix_output = "desktop/packaging/out/{project}-desktop_{version}_{arch}.msix"  # built, never committed
appinstaller_source = "desktop/packaging/appinstaller/{project}.appinstaller"  # committed template
appinstaller_output = "desktop/packaging/out/{project}.appinstaller"           # built/signed, never committed
nsis = "desktop/packaging/out/{project}-desktop_{version}_{arch}-setup.exe"   # built, never committed
ipc_version = 1
store_identity = "[confirm] (S-25): Identity Name, Publisher and PackageFamilyName from Partner Center"
linux = "Ubuntu 24.04 x64, WebKitGTK 4.1; AppImage at launch, .deb/.rpm/Flatpak later [confirm] (S-25)"
```

Write the IPC fixtures as `[hand_authored.desktop_ipc_fixtures]` in the data file with `path = "desktop/fixtures/ipc/"`, `why = "the versioned command and event contract examples"`, `check = "cargo xtask check-ipc + the web app's Vitest contract test"`, `assertions = [...]` and `readers = "the Rust contract test and web/apps/desktop's Vitest test"`; they are not a new `[[artefacts]]` row and carry no `name`/`generator`/`owner_target`/`committed`/`drift_check` keys. The root `.gitignore` gains `desktop/target/`, `desktop/src-tauri/gen/`, `desktop/packaging/out/` and `web/apps/desktop/dist/` (the last one belongs to react-web's `.gitignore` too; one home is enough).

**15. Project identity positions** (step 6; `project-identity.toml [enforcement] positions`). Add position 14 (the middle of the three new positions: 13 browser-extension, 14 desktop, 15 watchos-app): the `{project}-desktop` Cargo package/binary and the `{project}.desktop` Tauri identifier/AUMID; the MSIX `Identity Name` and `PackageFamilyName` (Store-reserved, `[confirm] (S-25)`); the window title, `productName`, MSIX `DisplayName`, tray tooltip and notification app name (`{display_name}`, the one user-facing expansion on desktop); the Linux `.desktop` file name, the single-instance mutex/socket name and the autostart file name; the log, data and cache folder names; the keyring service/account names. `scripts/rename.sh` rewrites them and `just rename-check` accepts them. No new token: `{project}.desktop` is a derived identifier, not a config key. The merged edit also adds `{project}.wear.*` to position 5, adds the extension manifest `name`/`short_name` and the store listing title to position 9, adds the extension package/version tokens to position 10, rewrites `[invariant] user_facing` and position 9 to "the one place per platform: `app_name` on Android, `CFBundleDisplayName` (and `CFBundleName` on macOS) on Apple platforms, and the extension manifest `name` on the browser extension", and changes the `[enforcement]` quick_check count to "fifteen".

**16. CI, audit and the lock file** (step 3; the audit line waits for activation). `repo.toml [ci.jobs.audit]` gains `cd desktop && cargo audit` when the target activates; the audit job installs `cargo-audit` if the runner lacks it (it already runs the Rust audits). A3 does not add the line (appendix §3). The `desktop/Cargo.lock` is committed and audited. The `desktop` job's `before` builds the UI only (`just build-desktop-ui`); its `cargo test` builds the sdk rlib with `cabi`, which is the shell's link. The C ABI DLL and `check_exports` run in the `c` job's Windows lane (CD-6).

**17. Repo notes and counts** (step 3). `GENERATION.md:48` names the five targets outside the table, and §3 (`:52-70`, table `:56-65`) gains five rows: browser-extension 20/40/30/55/1 = 146, desktop 14/45/26/39/1 = 125, macos-app 41/79/48/117/1 = 286, watchos-app 27/67/33/57/1 = 185, wear-app 31/62/34/83/1 = 211. `STACK.md:3` and `:11-25` cite `:3` for the count and `:11-25` for the list; leave `:3` at "eleven generated target folders" through A3; add `swift-sdk/` and `swift-app/` to the list in the same pass; insert `desktop/` after `graphics/` (`:21`) and `wear-app/` after `kotlin-app/` (`:16-17`); increment once per generation and end at sixteen. Do not write "twelve". `CLAUDE.md:20-28` gains a `desktop/` row and `:30` "five workspaces"; `:46-48` gains the desktop recipes; `:49` already lists the per-workspace recipes; `:61` gains the MSIX/NSIS/`dist` outputs. `README.md:3` and `:48` counts. `REASONIX.md` is the other agent's file and is not touched.

**18. The `tauri.conf.toml` format and the capability schema** (generation-time). Tauri 2 reads `tauri.conf.toml` (TOML, so comments and the stakeholder block survive); if the pinned 2.x release does not, use `tauri.conf.json5` (JSON5 comments) and record the switch in `build/tauri-and-msix.toml`. The capability file is strict JSON and has no comment block; its `build/tauri-and-msix.toml [files]` entry carries the review note. `[confirm] (S-25)`

---

## 10. Decisions and assumptions

Every decision here is this target's own unless it cites a ledger row. A `[confirm]` marker is a confirm-later value that stays until the ledger records a new answer; a decided row carries none. Numbers are stable: a revision adds numbers, never renumbers.

1. **One Cargo workspace at `desktop/`, a virtual root, the app crate at `desktop/src-tauri/`, four owner crates.** Reason: the app is a binary, the owners are the firewall, and the Tauri CLI expects `src-tauri/`. `mirror = false` (S-16).
2. **Tauri 2 only.** Compose Multiplatform (a KMP refactor of ~15 AAR projects) and .NET/WinUI 3 (no evaluated Linux path) are rejected (S-18). The exact Tauri 2.x release is pinned at generation `[confirm] (S-25)`.
3. **The UI is a third `react-web` app, consumed as a built `dist`.** No UI source under `desktop/`; the design system and the UI locale catalogs of `market.toml [market] locales` are not duplicated (S-16, S-18).
4. **The transport port is at the typed operation level, not at the raw HTTP request level.** `api-client` exposes `ApiTransport`; `FetchTransport` keeps the HTTP details, `TauriTransport` maps operations to shell commands. A raw request proxy would leak the wire contract into the shell and would make the shell a second client (S-18, L-07).
5. **The core is linked in process through the C ABI (`cabi`), as one Cargo path entry,** not the private Rust API and not a UniFFI C# generator (S-18). The shell is the first real C host; `[hosts.desktop]` records its obligations (L-22, L-108).
6. **No second HTTP/WebSocket/gRPC client; `tauri-plugin-http`, `tauri-plugin-updater` and `shell:allow-execute` are banned.** The webview CSP allows no network origin; the feature layer reaches the shell, and the shell reaches the core (S-18, L-07).
7. **MSIX first through the Store, `.appinstaller` for direct download, NSIS as the fallback, no in-app updater.** Store re-signing is the default; Azure Artifact Signing is added only if direct download requires it; an OV certificate is not the recommended path (S-18).
8. **Windows 11 22H2+ on x64 and arm64, both gated from day one.** Windows 10 22H2 is added only for a named customer. Linux x64 at launch; Linux arm64 later (S-18).
9. **A tray process plus a `StartupTask`; no MSIX background task and no Task Scheduler job in v1.** Closing the window hides it to the tray; the startup task is off until the user asks (this target's decision).
10. **WCAG 2.2 AA in the UI plus a UIA/Narrator walkthrough per release; native controls only if procurement demands them.** Linux uses Orca/AT-SPI as a best-effort check `[confirm] (S-25)`.
11. **`rustls` + `webpki-roots` in the core; the shell has no TLS.** `rustls-platform-verifier` is only for a named enterprise network and needs a new ledger row (S-18, L-12; D25).
12. **The C ABI callbacks return `UNSUPPORTED` for screen reading, screenshots and cross-app actions.** A desktop shell cannot read another app's screen; the core falls back to tree-only/no-device operation. The product's desktop scope must not require cross-app control (product data).
13. **The database key is generated once and held in the OS keyring:** the Windows Credential Manager (DPAPI-backed) on Windows, Secret Service on Linux, 32 bytes, zeroized after `_new`. No plaintext fallback; a missing keyring is `PLATFORM_UNAVAILABLE` (D26 pattern).
14. **The command layer may sequence two C ABI verbs for one user action** (sign-in is `login` then `verify_otp`); it never implements a business rule. Every network-backed verb returns at once with `out_correlation_id`; the result is the one `OPERATION_COMPLETED` event, matched by that id (L-108).
15. **`DESKTOP_IPC_VERSION` is 1; the envelope is versioned and the app shows the update-required state on a mismatch.** The app and shell ship together; the check catches a stale `dist` in development and a partly updated install. The fixtures are the shared contract examples (our decision; the seam is item 10).
16. **The tray labels are set by the UI**, not by a second i18n catalog in Rust: the UI sends them on mount and on locale change. The shell's default labels are English constants until then.
17. **Notifications use the event's user-facing text and the app name; the shell adds no localized body.** Windows uses the toast adapter in the packaged path (package identity): `AppNotification` when the pinned crates expose it, WinRT `ToastNotificationManager` otherwise; the NSIS path uses tray balloons/in-app toasts because it has no identity. Cold toast activation from a not-running app is later; v1 handles activation in the running tray process `[confirm] (S-25)`.
18. **The MSIX is the only identity-bearing package.** The Store or the `.appinstaller` installs it; `runFullTrust` is the one required capability, and `internetClient` is declared only if packaging validation demands it `[confirm] (S-25)`; no `broadFileSystemAccess`, microphone, webcam or location.
19. **The `.appinstaller` is served from the product's HTTPS endpoint; Windows performs the check, not the app.** The app has no updater and never fetches the URI (S-18).
20. **The Linux bundle is an AppImage at launch; `.deb`, `.rpm` and Flatpak are later.** The AppImage relies on the system WebKitGTK 4.1; Flatpak would need portals and a different keyring/notification story `[confirm] (S-25)`.
21. **`desktop` is the alternative to `macos-app`, never both for one product.** A cross-platform product uses `desktop` on all three; an Apple-native product uses `macos-app` and may ship no Windows build (S-16).
22. **The shell is OS-neutral at the crate level:** `cfg(target_os)` lives only in `platform/` and the one `app` selection; widening to macOS is a new `platform` adapter and a new bundle, not a rewrite.
23. **No second log ring and no telemetry.** The shell logs shell errors to a local rotating file with the allow-listed fields; the core owns the redacted ring and `export_redacted_logs`. No analytics, no crash reporting (D15; the research memo's no-third-party rule, accepted by S-18).

Assumptions: `sdk/` builds `{project}-core` with `cabi` on Windows MSVC and Linux GNU, and the Windows runner has the MSVC, Perl and NASM toolchain that SQLCipher's vendored OpenSSL needs; the sdk's `panic = "unwind"` profile is kept when it is a dependency of the desktop workspace; the C ABI's `{C_PREFIX}_ABI_VERSION` is the compatibility number the shell checks; `c/include/{project}_core.h` is committed and drift-checked; `web/apps/desktop/dist` is built before `tauri build`, and `tauri.conf.toml` sets `beforeBuildCommand = ""` and `beforeDevCommand = ""` so the desktop build never runs pnpm; the product's Store identity, URLs, privacy policy and support contact are product data; the Windows arm64 runner is available (S-18 says gated from day one; the runner is a public preview `[confirm] (S-25)`).

---

## 11. Out of scope and later

- A macOS build of the same crate: the crate is OS-neutral, but the macOS adapters, bundle, notarization and App Store path are a later widening; a product that needs native macOS uses `macos-app` instead (S-16).
- Windows 10 22H2 support (only for a named customer), Windows on 32-bit ARM, and Linux arm64 (later).
- An in-app updater (`tauri-plugin-updater`), a delta updater and a custom update server. Store, `.appinstaller` and winget are the update paths; the app never checks.
- An MSIX background task with a COM activator, a Task Scheduler job, a Windows service, or a cold-start toast activator. v1 is a tray process plus `StartupTask`.
- Native WinUI 3 controls or a native shell; the UI is web content. Native controls are revisited only if procurement demands them (S-18).
- A fixed-version WebView2 runtime, a bundled Chromium, or a custom webview.
- `rustls-platform-verifier`, the system CA store or certificate pinning (L-12; a named enterprise network needs a new ledger row).
- A C++ RAII wrapper header (`c-lib` keeps it later), hand-written C hot paths (deferred, L-82), a C# host or a UniFFI C# generator.
- A Flatpak/Snap/`.deb`/`.rpm` package, a Linux systemd user unit, or a Linux service.
- A second UI under `desktop/`, a second design system, a second i18n catalog, or a second store.
- Telemetry, third-party analytics, crash reporting, ads, push or a payment-provider SDK (`cross-workspace-owners [banned.any_client]`).
- Store listing assets, screenshots, the privacy policy text and the support site: product data.
- The C ABI's `{C_PREFIX}_API`/PE work and the Windows `check_exports.cmake` branch are **in scope now** as change requests (§9a item 11), not later.

---

## 12. Revision notes

History moved out of the published stack.

### Revision 3 (4th-Nov-2026)

History moved out of the published stack.

### Revision 2 (4th-Nov-2026)

History moved out of the published stack.

### Revision 1 (draft, 4th-Nov-2026)

History moved out of the published stack.
