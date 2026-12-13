# Blueprint: macos-app (SwiftUI macOS app) — revision 3

| Field | Value |
|---|---|
| Title | `macos-app` (SwiftUI macOS app, Swift 6.2, AppKit at the seams) |
| Revision | revision 3 (4th-Nov-2026) |
| Target folder | `.code-generation-config/stack/macos-app/` (287 files, generated 5th-Nov-2026) |
| Code root | `macos/macos-app/`, with a new `macos/` tree entry (S-16) |
| Model to follow | `.code-generation-config/stack/swift-app/` (291 files; section structure and depth, not its platform) |
| Arbiter | `.code-generation-config/stack/_blueprints/_cross_target.md` |
| Decisions | S-16, S-19 (target and SDK widening); S-2, S-3 (the Swift targets), S-4 (Swift 6.2 / iOS 17 floor), S-5 (the SDK's products and slices), S-6 (app defaults), S-7 (the precedent for S-22), S-22 (the safety-critical exclusions); L-07, L-77, L-110; `_cross_target` D3, D19, D34, D40 |

Stack blueprint. The generated config under `stack/macos-app/` will be the source of truth for the stack; this file keeps the design rationale. Product sections live in `product/_blueprints/macos-app.md` (split step 9: a stack file carries no product's module list, screens, feature ids or signing account values).

Tokens used throughout (never hard-code the name):

| Token | Source | Use |
|---|---|---|
| `{project}` | `config/project.toml [project].name` | the scheme `{project}`, the app bundle stem `{project}.app` |
| `{Project}` | PascalCase of `{project}` (defined once in `_cross_target` `naming/project-identity.toml [tokens]`) | code identifiers: `{Project}AppShell`, `{Project}CoreUI`, `{Project}Feature{Feature}`, `{Project}Core.xcframework` |
| `{PROJECT}` | `[project].env_prefix` | CI environment keys only (`{PROJECT}_XCODE_VERSION`, `{PROJECT}_DEVELOPMENT_TEAM`, `{PROJECT}_NOTARY_PROFILE`) |
| `{project_package}` | `[project].kotlin_base_package` | the source of `{bundle_id}`; read at generation time, never inlined |
| `{bundle_id}` | derived: `{project_package}` (S-5, S-6) | `PRODUCT_BUNDLE_IDENTIFIER`; the one app identity |
| `{display_name}` | `[project].display_name` | user-facing text only: `CFBundleDisplayName`, and the proposed macOS exception `CFBundleName` (§9a.5) `[confirm] (S-26)`; never part of an identifier |
| `{swift_module_prefix}` | `{Project}Sdk` (swift-sdk's token) | the SDK's products and modules; the app's own modules are `{Project}` + their component |
| `{category_dir}` | last segment of `{category}` in PascalCase | the emitted folder (`ui_models` → `UiModels`, `windows` → `Windows`) |
| `{feature}` / `{Feature}` | feature module name, lower_snake / PascalCase | the stack's examples: `loans`, `renewals`, `holds`, `fines`, `notices`, `receipts`, `preferences`, `enrolment` / `Loans`, `Renewals` |
| `{Screen}` | screen name, PascalCase, no suffix | `RenewalDetail` → `RenewalDetailRoute`, `RenewalDetailScreen`, `RenewalDetailViewModel`, `RenewalDetailUiState` |
| `{Component}`, `{Name}` | PascalCase primary declaration | `RenewalStatusBadge`, `RenewalReviewUiModel` |

---

## 1. Role and scope

**What this target governs.** Every Swift, SwiftUI and Xcode file of the user-facing macOS app: the one Xcode app target, the app's one SwiftPM package, the workspace, the app's test targets (unit, snapshot, UI, architecture), the two distribution configurations, the xcconfigs, the entitlements, the notarization and release scripts, and the `macos/` half of the repo. It does not govern `ios/swift-sdk/` (its own target) or `ios/swift-app/` (its own target). It consumes the SDK; it never owns the core, the wire contract or the store.

**Where the code lives.** `macos/macos-app/`, a new root under the new `macos/` tree entry (S-16, S-19). The app's package is macOS-only; swift-sdk's package at `ios/swift-sdk/` is widened to iOS 17 and macOS 14, and the app depends on it by local SwiftPM path. One Xcode project and one workspace hold the app target and the local package. The app's folder split mirrors the built `android/{app,feature,core}` split: the Xcode target is `:app`'s counterpart, one SwiftPM target per feature is `:feature:*`'s, and one per core module is `:core:*`'s.

**The SDK edge.** The app imports exactly one swift-sdk product in its feature and core targets, `{Project}Sdk` (the façade), which re-exports `{Project}SdkKernel`, `{Project}SdkCommonApi` and the `{Project}Sdk{Module}Api` products. `{Project}CoreCommon` is the one main target that may declare `{Project}SdkKernel` directly; the test-support `{Project}CoreTesting` declares it too (§2.2, §3.2). `{Project}CoreCommon` must not pull the SDK's whole graph. `{Project}CoreTesting` is the one target that declares `{Project}SdkTestingSurfaces`; no main target does. Every other SDK target, the generated bindings, the C header and `{Project}Core.xcframework` are forbidden as declared dependencies. The edge is checked by the manifests, the architecture tests and `macos/macos-app/scripts/check-boundaries.sh`.

**Two distribution configurations, one app.** Developer ID and notarization ship first. A sandboxed Mac App Store configuration is designed from day one: its own entitlements, provisioning profile and export options, and sandbox-capable code from the first commit (files through `NSOpenPanel` and security-scoped bookmarks). The same `{bundle_id}` is used for both, because a product ships one configuration at a time; the MAS build is the same app with the sandbox entitlement. The exact account values (team, profile, App Store Connect key) are environment data, never repo data.

**What this target's code must never contain:**

- An HTTP, WebSocket or gRPC client, `URLSession`, `URLRequest`, `NWConnection`, a JSON wire model, a base URL, an API key, a model or provider name, a prompt, or any network call of its own. The app reaches the backend only through `{Project}Sdk` (single client path, L-07, `_cross_target` D3).
- UniFFI, a generated binding, the `.xcframework`, `dlopen`, or the C header. The app links `{Project}Sdk`, never the binary (L-77, `_cross_target` D19).
- Accessibility, ScreenCaptureKit, `CGEvent`, Apple Events or any other cross-app control in the app target. The SDK's device controller lives in swift-sdk, behind its capability flag; the app only reads `{Project}Sdk.capabilities`, shows consent, and hides entry points (S-19).
- A repository, use-case or data tier over the SDK. View models call the SDK's public surfaces directly (D4). The app's two ports are `PreferencesRepository` and `BookmarkStore`, both UI preferences; neither holds agent data.
- Agent data, a database, an encrypted store, a keychain item, a secret, a PIN field or a payment secret. The SDK's store is the one record; the app persists only UI preferences and security-scoped bookmarks.
- A model provider, an analytics SDK, a crash reporter, an attribution or ads SDK, or a third-party package of any kind (`_cross_target` D15).
- An updater: no Sparkle, no `SUUpdater`, no update feed, no `URLSession` check, no auto-download. The SDK's `APP_UPDATE_REQUIRED` gate is a compatibility gate, not an updater (S-19).
- A daemon, launch agent, launch daemon, helper, XPC service, login-item helper or background task. `SMAppService.mainApp` is the one login item, off by default (S-19).
- An app extension of any kind at v1: no Share, Finder Sync, Quick Look, Safari, widget or notification-service extension. The menu bar extra is a scene in the same app, not a helper.
- A shared view, view model or design system with `ios/swift-app/`. The three neutral core modules are copied at v1, then diverge (S-19).
- Inline user-visible text, colours, sizes, durations or configuration values (the `no-inline-literals` rule).
- A second spelling of `Money`, `CurrencyCode`, `Timestamp`, `DurationMillis`, `LanguageTag`, `PhoneNumber`, `ErrorCode`/`ErrorCodes`, `CorrelationId`, the ids, `LoanStatus`, `LoanKind`, `ApprovalKind`, `ApprovalDecision`, `SharingPurpose`, `Outcome`, `Clock` or `LogField`. They are imported from `{Project}SdkKernel` (D5). SDK public models are the app's read models; there is no app-side copy.

**What it gives up.** No shared UI, no shared package, no auto-update, no menu-bar-only mode, no MAS device control at v1, and a second Apple signing pipeline to keep in step. `desktop` and `macos-app` are alternative stack targets: a product picks one desktop strategy, never both. A cross-platform product uses `desktop` on all three; an Apple-native product uses `macos-app` and may ship no Windows build (S-16; consolidation §2.2). Those are S-19's accepted costs.

---

## 2. Project layout

### 2.1 Mapping to rust-backend conventions

| rust-backend | macos-app | Note |
|---|---|---|
| workspace root `Cargo.toml` + `crates/` | `macos/macos-app/Package.swift` + `{Project}.xcodeproj` + `{Project}.xcworkspace` | One package, one project, one workspace; swift-sdk's package is at `ios/swift-sdk/` |
| `crates/{module}/{layer}/` (one crate per module-layer) | one SwiftPM target per feature (`{Project}Feature{Feature}`) holding one layer, `Presentation`; one per core module | The app has one layer of its own; its application and data layers are the SDK |
| `shared-{module}-application` crates any module may call | the `{Project}Sdk` surfaces injected into view models | The SDK is first-party and stability-bound; calling it directly is what rust-backend allows for shared application crates (D4) |
| `crates/shared/kernel/` | `{Project}SdkKernel`, re-exported by `{Project}Sdk`; declared directly only by `{Project}CoreCommon` | Never re-declared (D5) |
| `crates/shared/{functionality}/` (dependency owners) | the core targets of §2.4 | No owner target per framework: an Apple framework is owned by the one core target whose purpose it serves |
| root package `src/{main.rs,lib.rs,bootstrap/,server/,bin/}` | `App/{Project}App.swift` (`@main`) + `{Project}AppShell` (`AppDelegate`, `AppDependencies`, `AppState`, `RootScene`, `RootView`, `AppGate`, `AppRoute`, `AppCommands`, `MenuBarPanel`, `LoginItemController`, `NotificationRouting`, `Platform/*`) | Wiring only, no business logic, no layer folders |
| `crates/{module}/presentation/src/commands/` | the app's menu commands (`AppCommands`) | The macOS UI's command surface, not a CLI adapter |
| `crates/{module}/application/prompts/` | none | The app sends no prompts (model opacity) |
| `tests/main.rs` per crate | one `Tests/{Target}Tests` target per library target, plus `{Project}ArchitectureTests` and the XCUITest target | SwiftPM test targets and one Xcode UI-test bundle |
| `xtask` mechanical enforcer | `{Project}ArchitectureTests`, `scripts/check-manifests.sh`, `scripts/check-boundaries.sh`, `scripts/check-entitlements.sh`, `swift-format lint`, the test plan | |

### 2.2 The package and target map

One SwiftPM package at `macos/macos-app/Package.swift`, owned by this target. Every module is a target and a product in it. The Xcode app target links `{Project}AppShell`; each test target links its module and `{Project}CoreTesting`. A package per module was rejected for the reason swift-app gives (one platform, one tools version, one `.build`, one graph); the fallback is one package per module and one package reference per module in the project.

The app's `Package.swift` declares `.package(name: "{Project}Sdk", path: "../../ios/swift-sdk")`; every feature and core target that needs the SDK takes `.product(name: "{Project}Sdk", package: "{Project}Sdk")`. No other path and no binary target for the XCFramework is allowed (S-19, §1).

| Target (product name = target name) | Kind | Depends on (first-party) | Swift settings | Why it exists |
|---|---|---|---|---|
| `{Project}AppShell` | library | every core and phase-1 feature product, `{Project}Sdk` | `defaultIsolation(MainActor.self)` | The composition root (§2.6); the app target is a three-line shell |
| `{Project}CoreDesignSystem` | library | nothing first-party | `defaultIsolation(MainActor.self)` | Tokens, components, icons and preview support; no product model, no SDK type |
| `{Project}CoreUI` | library | `{Project}CoreDesignSystem`, `{Project}CoreCommon`, `{Project}Sdk` (types only) | `defaultIsolation(MainActor.self)` | The AppKit twin: `WindowAccessor`, `FilePanelLauncher`, `LinkLauncher`, `FileRevealer`, `SystemSettingsLauncher`, `ShareLauncher`, `SecureWindow`, `MenuBarStatusFallback`, `UiText`, `ErrorMessageMapper`, formatters, `ObserveEffects` |
| `{Project}CoreCommon` | library | `{Project}SdkKernel` only | no default isolation | Technical ports with no product meaning: `Logger`, `AppLogField`, `AppInfo`, `LaunchArguments`, task/stream helpers, `AppCapability`, `DeviceControlGate` |
| `{Project}CorePreferences` | library | `{Project}CoreCommon` | `defaultIsolation(MainActor.self)` | UI preferences and file access: `PreferencesRepository`, `AppPreferences`, `BookmarkStore`, `SecurityScopedBookmark`, the two `UserDefaults` stores, keys |
| `{Project}CoreTesting` | library | `{Project}CoreCommon`, `{Project}CorePreferences`, `{Project}Sdk`, `{Project}SdkKernel`, `{Project}SdkTestingSurfaces` | `defaultIsolation(MainActor.self)` | Test doubles, fixtures, the snapshot harness, the async recorder; never a dependency of a main target |
| `{Project}Feature{Feature}` | library | `{Project}CoreUI`, `{Project}CoreDesignSystem`, `{Project}CoreCommon`, `{Project}CorePreferences` (only when it reads a preference or a bookmark), `{Project}Sdk` | `defaultIsolation(MainActor.self)` | One feature's presentation layer (§2.3) |
| `{Project}ArchitectureTests` | test | nothing | none | The mechanical enforcer: imports, naming, placement, comment templates, localization parity, no inline literals, the AppKit seam, entitlements |
| `{Target}Tests` | test | its one module, `{Project}CoreTesting` | `defaultIsolation(MainActor.self)` | Unit and snapshot tests of one module |

One test target per library target: the product companion fixes the count (the shell, the five core targets and the phase-1 feature modules), plus the architecture-tests target. A module with no behaviour of its own carries no test target. The three neutral core modules (`CoreDesignSystem`, `CoreCommon`, `CorePreferences`) are copied from `ios/swift-app/` at generation time, file for file, and then diverge; there is no shared package, no path dependency and no sync script (S-19). `CoreUI` is not copied: it is the AppKit twin.

### 2.3 Feature module layout (one per `{feature}`)

```
macos/macos-app/Sources/{Project}Feature{Feature}/
├── Windows/              {Screen}Route.swift (stateful: owns the model, sets window chrome, toolbar, size) + {Screen}Screen.swift (stateless)
├── Components/           {Component}.swift: stateless views used by this feature only
├── ViewModels/           {Screen}ViewModel.swift: @Observable @MainActor final class
├── State/                {Screen}UiState.swift, {Screen}UiEvent.swift, {Screen}UiEffect.swift
├── UiModels/             {Name}UiModel.swift (folder `UiModels`, §4.6)
├── Mappers/              {Name}UiMapper.swift (SDK model → UiModel), {Feature}ErrorMessages.swift
├── Formatting/           {Name}Formatter.swift (feature-only; shared formatters live in {Project}CoreUI)
├── Validation/           {Name}Validator.swift: a struct with a pure validate returning ValidationResult (only where typed input exists)
├── Navigation/           {Feature}Destination.swift, {Feature}Navigation.swift, {Feature}Callbacks.swift
├── Dependencies/         {Feature}Dependencies.swift (the surfaces and ports the app hands the feature)
├── Previews/             {Screen}Previews.swift, {Component}Previews.swift (#if DEBUG only)
├── Constants/            {Feature}PresentationConstants.swift, {Feature}Tags.swift
└── Resources/            Localizable.xcstrings, PrivacyInfo.xcprivacy
```

`Tests/{Project}Feature{Feature}Tests/` mirrors it (`ViewModels/`, `Windows/`, `Mappers/`, `Formatting/`, `Validation/`, `Snapshots/`, `__Snapshots__/`). There is no `domain/` or `data/` folder: the SDK is both (D4). A feature never declares an app extension.

### 2.4 Core modules (the "shared" side) and their justification

| Target | Depends on (first-party) | rust-backend analogue | Why it exists |
|---|---|---|---|
| `{Project}CoreDesignSystem` | nothing | `shared-web` owner (framework facade) | `{Project}Theme` and its tokens (macOS control sizes, window-chrome colours, menu metrics, spacing, typography, motion, materials), `{Project}Icons`, the base components (`{Project}Button`, `{Project}Toolbar`, `{Project}Sidebar`, `{Project}Table`, `{Project}Sheet`, `{Project}SettingsPane`, `{Project}FocusRing`), and the preview matrix. It imports SwiftUI and nothing of the product or the SDK |
| `{Project}CoreUI` | `CoreDesignSystem`, `CoreCommon`, `{Project}Sdk` (types only) | `shared-common-presentation` | The one AppKit seam: `WindowAccessor` (`NSViewRepresentable` to set `NSWindow` size, toolbar and sharing type), `PanelController` (`NSPanel`), `FilePanelLauncher` (`NSOpenPanel`/`NSSavePanel`), `LinkLauncher` (`NSWorkspace.open`), `FileRevealer` (`NSWorkspace.activateFileViewerSelecting`), `SystemSettingsLauncher` (`x-apple.systempreferences:`), `ShareLauncher` (`NSSharingServicePicker`), `SecureWindow` (`NSWindow.sharingType = .none`), `MenuBarStatusFallback` (`NSStatusItem`, not used at v1), `UiText`, `ErrorMessageMapper`, `MoneyFormatter`, `RelativeTimeFormatter`, `PermissionStep`, `ConsentScreen`, `ObserveEffects`, `GraphicsHostView` (the Metal seam; placeholder at v1), `DeviceControlStatusView` (reads the capability gate, imports no device framework) |
| `{Project}CoreCommon` | `{Project}SdkKernel` only | `shared-async`, `shared-observability` owners | `Logger`, the closed `AppLogField` set, `LogEvents`, `AppInfo` (the one reader of `Bundle.main`), `LaunchArguments`, task/stream helpers, `AppCapability` (the app-level flag), `DeviceControlGate` (a pure value built from the flag, `{Project}Sdk.capabilities` and the TCC state the SDK reports) |
| `{Project}CorePreferences` | `{Project}CoreCommon` | `infrastructure/models/config` + adapters | `PreferencesRepository` (theme, first-run, show menu bar extra, login item requested, last route, window frame), `AppPreferences`, `ThemeMode`, `WindowLayout`, `BookmarkStore` (security-scoped bookmark `Data` by key), `SecurityScopedBookmark`, `UserDefaultsPreferencesRepository`, `UserDefaultsBookmarkStore`, `PreferenceKeys`, `BookmarkKeys`. UI language is not here: macOS stores the per-app language and the app reads `Locale` (D10) |
| `{Project}CoreTesting` | `CoreCommon`, `CorePreferences`, `{Project}Sdk`, `{Project}SdkKernel`, `{Project}SdkTestingSurfaces` | the shared testing crate | Re-exports the SDK's surface fakes and keeps the app's doubles: `FakePreferencesRepository`, `FakeBookmarkStore`, `FakeClock`, `RecordingLogger`, fixtures (`LoanFixtures`, `RenewalFixtures`, `MoneyFixtures`, `DeskFixtures`), `SnapshotHarness` (`ImageRenderer`), `AsyncSequenceRecorder`, `TestLifetime`. Fakes, never mocks (D13) |

Core targets never depend on a feature. `CoreDesignSystem` depends on nothing first-party. `CoreCommon` is the only main target that may see `{Project}SdkKernel` without `{Project}Sdk`. `CoreTesting` is never declared by a main target. No target except `AppShell` references `{Project}Sdk` (the composition-root object). The three copied modules keep no `ios/` import and no `#if os(iOS)` branch.

### 2.5 Feature modules and their justification

Moved to the product layer: `product/_blueprints/macos-app.md` §2.4. The stack file fixes the module shape, the target naming and the dependency rules; the product companion fixes which `{feature}` modules exist in phase 1.

### 2.6 The app target and the shell package

```
macos/macos-app/App/                                  # the Xcode app target: no logic
├── {Project}App.swift                    # @main: @NSApplicationDelegateAdaptor({Project}AppDelegate.self) + Window + Settings + optional MenuBarExtra
├── Info.plist                            # CFBundleDisplayName, CFBundleName, {Project}DownloadURL, {Project}AppStoreID, LSMinimumSystemVersion 14.0, NSAppleEventsUsageDescription, LSUIElement false
├── InfoPlist.xcstrings                   # every shipped locale for every usage-description key
├── PrivacyInfo.xcprivacy                 # no tracking; UserDefaults CA92.1; no collected data
├── {Project}-DeveloperID.entitlements    # Apple Events only; hardened runtime is a build setting; Automation is a TCC prompt
├── {Project}-MAS.entitlements            # app-sandbox; network.client; user-selected files; app-scope bookmarks
├── Assets.xcassets/                      # AppIcon (macOS sizes), AccentColor
└── Resources/                            # the shell's Localizable.xcstrings
```

```
macos/macos-app/Sources/{Project}AppShell/
├── AppDelegate.swift          # NSApplicationDelegate: launch, reopen, terminate, UNUserNotificationCenter delegate; no UI
├── AppDependencies.swift      # the one dependency value: every surface and port the shell hands out, built once
├── AppState.swift             # @Observable @MainActor: window id, route, gate, preferences, capability snapshot, pending notification
├── AppGate.swift              # the exclusive gates: loading, first run, ready, offline, update required, start failed, core incompatible
├── AppRoute.swift             # enum AppRoute: Hashable { case {feature}({Feature}Destination) ... }
├── RootScene.swift            # builds AppState from AppDependencies, applies {Project}Theme, switches on the gate
├── RootView.swift             # the window content: split view, navigation, sheets, panels
├── AppCommands.swift          # .commands: the app menu, File/Edit/View/Window/Help, keyboard shortcuts
├── MenuBarPanel.swift         # the MenuBarExtra content; no logic
├── LoginItemController.swift  # SMAppService.mainApp register/unregister/status; off by default
├── NotificationRouting.swift  # UNNotificationResponse → AppRoute; ids only, extras keys from the SDK
├── Platform/SystemClock.swift
├── Platform/OSLogLogger.swift
└── Platform/SDKForwardingLogger.swift
```

The four sanctioned SDK uses of the shell, the mirror of swift-app §2.6: (1) `{Project}Sdk.initialize(...)` in `AppDelegate.applicationDidFinishLaunching`; (2) `AppDependencies` reading every surface, `state` and `capabilities` off the object; (3) `AppState` observing `state`, the event stream and the capability set for the gates; (4) the release `SDKForwardingLogger` forwarding each `AppLogField` through `Diagnostics.log`. The support screen's redacted-log export is the preferences feature's call to `Diagnostics.exportRedactedLogs()`, not a shell use.

### 2.7 The Xcode project, build settings, scenes, menu bar and login item

One project, `macos/macos-app/{Project}.xcodeproj`, hand-maintained (no XcodeGen, no Tuist), and one workspace that lists the project and the package root so every package test target is a plan member. It holds the app target and one UI-test target, and uses synchronized folders so a new source file is a new file on disk, never a `.pbxproj` edit. Build settings live in four xcconfigs; the project's own settings are limited to what an xcconfig cannot express.

| Setting | Value | Why |
|---|---|---|
| `MACOSX_DEPLOYMENT_TARGET` | 14.0 (S-19) | `MenuBarExtra`, `Window`, `SMAppService`, `Observation` and `ImageRenderer` all exist on 14.0; matches the iOS 17 floor |
| `SWIFT_VERSION` | 6.0, `SWIFT_STRICT_CONCURRENCY = complete` (S-4) | Swift 6 language mode; the compiler is Xcode 26.x's Swift 6.2 |
| `SWIFT_DEFAULT_ACTOR_ISOLATION` | `MainActor` (app target and every UI target) | A UI target's default isolation is the main actor; a background call is an explicit `nonisolated` decision |
| `SWIFT_TREAT_WARNINGS_AS_ERRORS` | `YES` | A warning is a defect in a generated codebase |
| `CODE_SIGN_STYLE`, `DEVELOPMENT_TEAM` | `Automatic`; the team from `{PROJECT}_DEVELOPMENT_TEAM` (S-6) | No team id in the repo |
| `PRODUCT_BUNDLE_IDENTIFIER` | `{bundle_id}` | The one app identity; the MAS build uses the same id |
| `PRODUCT_NAME` | `{Project}` | The binary and the bundle stem; the display name is a plist value |
| `ENABLE_HARDENED_RUNTIME` | `YES` (all release configurations) | Developer ID and MAS both sign a hardened app |
| `ENABLE_APP_SANDBOX` | `NO` (Debug, Release-DeveloperID); `YES` (Release-MAS) | The MAS configuration is sandboxed; the Developer ID build opts out (S-19) |
| `DEVICE_CONTROL_ENABLED` | `NO` default; `YES` in Debug and Release-DeveloperID | Device control is Developer ID only at first (S-19) |
| `SWIFT_ACTIVE_COMPILATION_CONDITIONS` | `$(inherited) DEVICE_CONTROL` when enabled | The capability code compiles out of the MAS build |
| `ENABLE_USER_SCRIPT_SANDBOXING` | `YES` | No build phase runs a script |
| `LOCALIZATION_PREFERS_STRING_CATALOGS`, `STRING_CATALOG_GENERATE_SYMBOLS` | `YES` | String Catalogs are the one string source |
| `ASSETCATALOG_COMPILER_GENERATE_SWIFT_ASSET_SYMBOL_EXTENSIONS` | `YES` | An asset name is never a string literal |
| `ARCHS` | `arm64 x86_64` in Release; `ONLY_ACTIVE_ARCH = YES` in Debug | Universal release; a single-arch build is a local choice |
| `CODE_SIGN_IDENTITY` | `Developer ID Application` (Release-DeveloperID); `Apple Distribution` (Release-MAS) | Two identities, two configurations |
| `{PROJECT}_DOWNLOAD_URL`, `{PROJECT}_APP_STORE_ID` | empty by default; set in `Config/Release.xcconfig` and copied to `Info.plist` as `{Project}DownloadURL` / `{Project}AppStoreID` | the update gate's one action; no URL literal, no network call |

**Scenes.** The app is a Dock app: `Window("...", id: "main")` for the one main window, `Settings` for preferences, and an optional `MenuBarExtra` scene. The main window is single-instance; `NSApplicationDelegate.applicationShouldHandleReopen` activates it and opens it if closed. Multi-window, document-based scenes and `WindowGroup` are out of scope at v1.

**Menu bar.** `MenuBarExtra("...", systemImage: "...", isInserted: $preferences.showMenuBarExtra) { MenuBarPanel() }` with `.menuBarExtraStyle(.window)`. It is off by default and the user turns it on in preferences. `CoreUI`'s `MenuBarStatusFallback` (`NSStatusItem`) is the seam if a future right-click menu cannot be expressed; it is not used at v1. The extra has no separate process and no agent.

**Login item.** `LoginItemController` uses `SMAppService.mainApp`: `status`, `register()`, `unregister()`, and `openSystemSettingsLoginItems()` when the status is `.requiresApproval`. It is off by default; only the user's toggle calls `register()`. There is no helper, no launch agent, no daemon and no auto-start. A failed registration is shown inline and logged once; it never blocks launch.

**Dock icon and activation.** `Assets.xcassets/AppIcon.appiconset` carries the macOS sizes (16/32/128/256/512 at 1x and 2x). `LSUIElement` is `false`; the activation policy is `.regular`. `applicationShouldTerminateAfterLastWindowClosed` is `false`, so closing the window leaves the menu bar extra alive if the user enabled it; quitting is explicit.

**No updater.** No Sparkle, no feed, no `URLSession` check. The SDK's `APP_UPDATE_REQUIRED` gate renders `UpdateRequiredScreen`; its action opens the product's download page (`{PROJECT}_DOWNLOAD_URL`) or the Mac App Store listing (`{PROJECT}_APP_STORE_ID`) when configured, and otherwise shows the minimum version with no action and logs one field. The app never downloads or installs an update.

### 2.8 Distribution, signing and notarization

| Configuration | Signing | Sandbox | Device control | Output |
|---|---|---|---|---|
| `Debug` | Automatic, Apple Development | No | Yes | a local `.app` |
| `Release-DeveloperID` | `Developer ID Application`, hardened runtime, secure timestamp | No | Yes | `.xcarchive` → `.app` → notarized `.zip` |
| `Release-MAS` | `Apple Distribution`, hardened runtime, MAS provisioning profile | Yes | No | `.xcarchive` → `.app` → App Store upload |

- **Developer ID first.** `scripts/release-devid.sh` archives, exports with `Distribution/DeveloperID/ExportOptions.plist`, submits with `xcrun notarytool submit` using the keychain profile named by `{PROJECT}_NOTARY_PROFILE`, and waits, staples with `xcrun stapler staple`, and gates on `codesign --verify --deep --strict` and `spctl --assess --type execute`. The `.zip` is made with `ditto -c -k --keepParent`.
- **Mac App Store designed in.** `scripts/release-mas.sh` archives with `Release-MAS`, exports with `Distribution/MAS/ExportOptions.plist`, and uploads with `xcrun altool --upload-app` using an App Store Connect API key from the environment. The App Store performs review and distribution; the app does not notarize a MAS build.
- **Entitlements.** `App/{Project}-DeveloperID.entitlements` enables only `com.apple.security.automation.apple-events`: the Apple Events exception the hardened runtime requires before Automation can request TCC consent, which `NSAppleEventsUsageDescription` describes. Hardened runtime is a build setting, not an entitlement. The file is committed so both configurations have an explicit entitlements file. `App/{Project}-MAS.entitlements` carries `com.apple.security.app-sandbox`, `com.apple.security.network.client`, `com.apple.security.files.user-selected.read-write` and `com.apple.security.files.bookmarks.app-scope`, and the automation entitlement is forbidden there; Accessibility and Screen Recording are off in both. There is no app group and no keychain access group at v1: no extension needs one, and the SDK uses the legacy keychain on macOS.
- **No secrets in the repo.** Team id, notary profile, App Store Connect key id/issuer/key path and the MAS provisioning profile are environment values. The scripts fail with a clear message when one is absent; they never embed a value.
- **`[confirm] (S-26)`.** The MAS provisioning-profile name and the App Store Connect team key are account values that do not exist until the product's App Store Connect record does; the configuration is designed, the values are filled at scaffold/release time.

### 2.9 Build ownership and the scripts

`macos/macos-app/Package.swift`, the Xcode project, the workspace, the xcconfigs, the scheme, the test plan, the entitlements, the distribution files and `scripts/` are this target's files. swift-sdk owns `ios/swift-sdk/Package.swift`. The scheme `{project}` has one Test action listing every `{Target}Tests` target, `{Project}ArchitectureTests` and `{Project}UITests`; `{Project}.xctestplan` carries the performance tests and their budgets (§8). Scripts, and nothing else:

- `check-manifests.sh` — asserts every SwiftPM target's platform, Swift version, language mode and warning settings are the values §2.7 fixes.
- `check-boundaries.sh` — reads `Package.swift` (target dependencies and products) and greps every `import` line; fails an edge the firewall does not allow (§5.4), an `ios/` import, or a device-control framework import in the app.
- `check-entitlements.sh` — compares the two entitlements files with the allowlist in `folder-structures/build_logic.toml [entitlements]`, and fails a key that is neither in the allowlist nor in the MAS-only set.
- `release-devid.sh`, `release-mas.sh`, `verify-release.sh` — the release entry points; each is one `set -euo pipefail` script with no secrets.

No script runs at Xcode build time. The SDK's `.xcframework` is built before Xcode by the extended `just build-sdk-ios` (§9a), so a build needs no network and no generated source.

### 2.10 Justfile and CI additions (proposed only, never applied here)

The repo's Justfile is generated from `_cross_target` `repo.toml [justfile_recipes]` (L-106), so this target proposes rows; it does not edit the file. The SDK-side recipes are §9a's edits to swift-sdk; this table lists the app's rows and the app steps that join the one `macos` fan-out and the one `macos` job.

| Row | Proposed value |
|---|---|
| `[justfile_recipes.by_workspace] build-macos` | `cd macos/macos-app && xcodebuild build -workspace {Project}.xcworkspace -scheme {project} -configuration Debug -destination 'platform=macOS' -derivedDataPath build/DerivedData` |
| `[justfile_recipes.by_workspace] test-macos` | `cd macos/macos-app && rm -rf build/app.xcresult && xcodebuild test -workspace {Project}.xcworkspace -scheme {project} -testPlan {Project} -destination 'platform=macOS' -derivedDataPath build/DerivedData -resultBundlePath build/app.xcresult` |
| `[justfile_recipes.by_workspace] test-sdk-macos` | `cd ios/swift-sdk && swift test` |
| `[justfile_recipes.by_workspace] release-macos-devid` | `cd macos/macos-app && ./scripts/release-devid.sh` |
| `[justfile_recipes.by_workspace] release-macos-mas` | `cd macos/macos-app && ./scripts/release-mas.sh` |
| `[justfile_recipes.fan_out.macos]` | contributors `["swift-sdk", "macos-app"]`; `lint` = `swift-format lint --strict` plus the SDK's boundary script and the app's three checks; `test` = `test-sdk-macos` then `test-macos`; `fmt` = both formatters |
| `[ci.jobs.macos]` | GitHub Actions, `runs-on: macos-26`, Xcode 26 selected and checked against `{PROJECT}_XCODE_VERSION`, then `just build-sdk-ios`, `just build-macos`, `just lint`, `just test`; the `.xcresult` is uploaded on failure |
| `[ci.jobs.release-macos]` | tag-triggered, protected environment: `release-macos-devid` on every release tag, `release-macos-mas` on a manual dispatch; the Developer ID leg notarizes and staples, the MAS leg uploads |

`just test-macos` runs after `just build-sdk-ios` on a clean checkout. The `macos` job never runs `build-ios`, and the `ios` job does not run `build-macos`; both share the extended `build-sdk-ios`, which now writes all three slices.

---

## 3. Layer model

### 3.1 Layers

| Layer | Targets | What it holds | May import |
|---|---|---|---|
| `Presentation` | `{Project}Feature{Feature}` | one feature's windows, components, view models, state, ui models, mappers, formatting, validation, navigation, dependencies, previews, constants | SwiftUI, `{Project}CoreDesignSystem`, `{Project}CoreUI`, `{Project}CoreCommon`, `{Project}CorePreferences` (only when needed), `{Project}Sdk` (surfaces as `init` parameters) |
| `DesignSystem` | `{Project}CoreDesignSystem` | tokens, base components, icons, preview support | SwiftUI, Foundation |
| `Common` | `{Project}CoreCommon` | logging, platform facts, concurrency helpers, the capability gate | Foundation, `{Project}SdkKernel` |
| `Preferences` | `{Project}CorePreferences` | preferences and bookmark ports, the two `UserDefaults` stores, keys | Foundation, `{Project}CoreCommon` |
| `CompositionRoot` | `{Project}AppShell` | the app delegate, dependency graph, state, gate, routes, scenes, menus, menu bar, login item, notification routing, logger adapters | every first-party target, `{Project}Sdk`, SwiftUI, AppKit, ServiceManagement, UserNotifications, OSLog |
| `Testing` | `{Project}CoreTesting` and every test target | fakes, fixtures, the snapshot harness, test rules | `{Project}SdkTestingSurfaces` through `CoreTesting` only |
| `Distribution` | no Swift target | xcconfigs, entitlements, export options, release scripts | none (configuration) |

### 3.2 Dependency directions (the `layer-dependencies.toml` table)

```
{Project}AppShell  ->  every feature, every core, {Project}Sdk
{Project}Feature*  ->  {Project}CoreUI, CoreDesignSystem, CoreCommon, CorePreferences (conditional), {Project}Sdk
{Project}CoreUI    ->  CoreDesignSystem, CoreCommon, {Project}Sdk (types only)
{Project}CoreDesignSystem -> (nothing first-party)
{Project}CoreCommon -> {Project}SdkKernel (only)
{Project}CorePreferences -> CoreCommon
{Project}CoreTesting -> CoreCommon, CorePreferences, {Project}Sdk, {Project}SdkKernel, {Project}SdkTestingSurfaces
{Target}Tests -> its module, CoreTesting
{Project}ArchitectureTests -> (nothing)
```

- A feature never imports a feature; cross-feature moves go through `{Feature}Callbacks` wired in `{Project}AppShell`.
- A core target never imports a feature.
- The `{Project}Sdk` façade value is used only in `{Project}AppShell`; a feature declares the product for its surface types and receives the surfaces it needs in its `{Feature}Dependencies` `init` parameters.
- `{Project}SdkKernel` is declared directly only by `{Project}CoreCommon` and `{Project}CoreTesting`; every other main target sees it through `{Project}Sdk`'s re-export.
- `{Project}SdkTestingSurfaces` is declared only by `{Project}CoreTesting`; no main target declares it.
- No target names `ios/swift-app/`, `ios/swift-sdk/`'s generated targets, the XCFramework or the C header.
- AppKit is imported only by `{Project}CoreUI` and `{Project}AppShell`; a feature imports SwiftUI only.
- The three copied core modules (`CoreDesignSystem`, `CoreCommon`, `CorePreferences`) have no import of `ios/` and no `#if os(iOS)` branch.

### 3.3 Composition root, feature versus core

`AppDependencies` is one struct built once in `App.live()` and handed to `RootScene`; `AppState` is the one observable object; `RootScene` resolves the gate; `RootView` composes the window. A feature receives `{Feature}Dependencies` and returns its `{Screen}Route` through `{Feature}Navigation`. No container, no service locator, no `@EnvironmentObject`.

The feature-versus-core rule is swift-app's, cited from `_cross_target` `organization/contracts-workspace.toml [shared_vs_modules_q0]`: a category is generated in core only when a second feature needs it; a value used by one feature stays in that feature. The app has no `domain/` or `data/` layer: the SDK is both. The one app-owned port per concern is `PreferencesRepository` (UI preferences) and `BookmarkStore` (security-scoped bookmarks), both in `CorePreferences`.

### 3.4 The AppKit seam

| AppKit API | Owner | Allowed in | Purpose |
|---|---|---|---|
| `NSApplication`, `NSApplicationDelegateAdaptor`, `NSApplicationDelegate` | `{Project}AppShell` | `App/{Project}App.swift`, `AppDelegate.swift` | Launch, reopen, terminate, activation |
| `NSWindow`, `NSWindowController` | `{Project}CoreUI` | `WindowAccessor.swift`, `SecureWindow.swift` | Window size, toolbar, titlebar, sharing type |
| `NSPanel` | `{Project}CoreUI` | `PanelController.swift` | A floating panel or a menu-bar window fallback |
| `NSStatusItem` | `{Project}CoreUI` | `MenuBarStatusFallback.swift` | The fallback only; not used while `MenuBarExtra` suffices |
| `NSMenu`, `NSMenuItem` | `{Project}CoreUI` | `MenuBarStatusFallback.swift` | The status-item fallback's menu; not used while `MenuBarExtra` suffices |
| `NSWorkspace` | `{Project}CoreUI` | `LinkLauncher.swift`, `FileRevealer.swift`, `SystemSettingsLauncher.swift` | Open a URL, reveal a file, open System Settings |
| `NSOpenPanel`, `NSSavePanel` | `{Project}CoreUI` | `FilePanelLauncher.swift` | The only file picker; returns a `SecurityScopedBookmark` |
| `NSSharingService`, `NSSharingServicePicker` | `{Project}CoreUI` | `ShareLauncher.swift` | Share a file or text; no network |
| `SMAppService` | `{Project}AppShell` | `LoginItemController.swift` | The one login item; off by default |
| `UNUserNotificationCenter` | `{Project}AppShell`, `{Project}CoreUI` | `AppDelegate.swift`, `NotificationPermissionRequester.swift` | Authorization and tap routing; the SDK posts |
| `Accessibility`, `ScreenCaptureKit`, `CGEvent`, Apple Events | **not the app** | `ios/swift-sdk/` only | The SDK's macOS device controller, behind its capability flag (S-19) |

A framework not in this table is not imported by the app. The architecture test `AppKitSeamTests` reads every `import AppKit` and fails one outside `CoreUI`/`AppShell`; `DeviceFrameworkTests` fails `import ApplicationServices`, `import ScreenCaptureKit` or `import CoreGraphics` in `macos/` (the SDK owns them).

---

## 4. Category inventory

Shorthand: `F/` is `Sources/{Project}Feature{Feature}/`, `FT/` is `Tests/{Project}Feature{Feature}Tests/`, and `C(module)/` is `Sources/{Project}Core{Module}/` (`C(ui)/` is `Sources/{Project}CoreUI/`). The config text uses the shorthand; the emitted paths are the full ones. The app target's `App/` is the Xcode target (§2.6).

### 4.1 Presentation

| Category | Path pattern | File naming | Purpose | rust-backend analogue |
|---|---|---|---|---|
| `windows` | `F/Windows/` | `{Screen}Route.swift`, `{Screen}Screen.swift`; `{Name}Panel.swift` | Route = stateful entry (owns the model, sets window chrome, toolbar, `.defaultSize`, `.windowResizability`, collects effects); Screen = stateless view; Panel = a sheet or `NSPanel` | `presentation/endpoints/controllers` + `handlers` |
| `components` | `F/Components/`; core: `C(ui)/Components/`, `C(designsystem)/Components/` | `{Component}.swift` | Stateless views; designsystem components are product-agnostic primitives, CoreUI components carry product meaning | `presentation/responses/responses` |
| `viewmodels` | `F/ViewModels/` | `{Screen}ViewModel.swift` | `@Observable @MainActor final class`; surfaces and ports in `init`; `private(set) var state`, `var effects: AsyncStream`, `func onEvent(_:)`; no AppKit | `application/orchestration/services` |
| `state` | `F/State/` | `{Screen}UiState.swift`, `{Screen}UiEvent.swift`, `{Screen}UiEffect.swift` | UiState (enum or `Equatable` struct), UiEvent (user intents), UiEffect (`openWindow`, `showSheet`, `openPanel`, `openLink`, `showSettings`, `showMessage`) | `presentation/responses` + `requests`; effects are new |
| `ui_models` | `F/UiModels/`; core: `C(ui)/UiModels/` (`UiText`) | `{Name}UiModel.swift`; exception `UiText.swift` | Display-ready immutable structs, built only by mappers; `UiText` is the localised-or-plain text | `presentation/responses` DTOs |
| `mappers` | `F/Mappers/`; core: `C(ui)/Mappers/` (`ErrorMessageMapper`) | `{Name}UiMapper.swift`, `{Feature}ErrorMessages.swift` | Pure SDK model → UiModel; `SdkError`/`ErrorCodes` → `UiText`; the only place codes become words | `application/transformation/mappers` |
| `formatting` | `F/Formatting/`; core: `C(ui)/Formatting/` | `{Name}Formatter.swift` | Locale-aware rendering of kernel types (`Money`, `Timestamp`, `DurationMillis`) through `FormatStyle`; injectable locale/calendar | new |
| `validation` | `F/Validation/` (only where typed input exists) | `{Name}Validator.swift` | A stateless struct with a pure `validate` returning `ValidationResult`; limits come from the SDK, never app constants | `application/transformation/validators` |
| `navigation` | `F/Navigation/` | `{Feature}Destination.swift`, `{Feature}Navigation.swift`, `{Feature}Callbacks.swift` | A `Hashable` destination enum; the builder maps it to a Route view; the callbacks carry cross-feature moves. No `NavigationLink(destination:)`, no string route | `presentation/endpoints/controllers` route registration |
| `dependencies` | `F/Dependencies/` | `{Feature}Dependencies.swift` | The struct of surfaces and ports the feature uses, built by `AppDependencies`; the feature's only view of the SDK | composition-root wiring |
| `previews` | `F/Previews/`; core: `C(ui)/Previews/`, `C(designsystem)/Previews/` | `{Screen}Previews.swift`, `{Component}Previews.swift` | `#Preview` for every Screen and component state in the §8 matrix; the snapshot inputs; `#if DEBUG` | new |
| `constants` | `F/Constants/`; core: `C(ui)/Constants/` | `{Feature}PresentationConstants.swift`, `{Feature}Tags.swift` | Accessibility identifiers, animation names, saved-state keys; never user text, sizes or colours | `presentation/constants` |

### 4.2 Resources (target-level, layer-less)

| Category | Path pattern | File naming | Purpose |
|---|---|---|---|
| `resources/strings` | `Sources/{Target}/Resources/Localizable.xcstrings`; `App/InfoPlist.xcstrings` | `Localizable.xcstrings`, `InfoPlist.xcstrings` | Every user-visible string in a String Catalog with one source locale and the app's shipped translations (`product/contracts/market.toml`); keys prefixed `{feature}_`, `core_ui_`, `core_designsystem_`, `app_`; error texts `error_{code_lower}`; every key carries a translator comment. `InfoPlist.xcstrings` localises `NSAppleEventsUsageDescription` by plist key |
| `resources/assets` | `Sources/{Target}/Resources/Assets.xcassets`; `App/Assets.xcassets` | `{Name}.imageset`, `AppIcon.appiconset`, `AccentColor.colorset` | Colour/image assets with light/dark appearances; the app icon's macOS sizes; icons normally come from `{Project}Icons` |
| `resources/privacy_manifest` | `Sources/{Target}/Resources/PrivacyInfo.xcprivacy`; `App/PrivacyInfo.xcprivacy` | `PrivacyInfo.xcprivacy` | `NSPrivacyTracking = false`, no collected data, `UserDefaults` reason `CA92.1`; a module that uses none ships no manifest |

### 4.3 Core-only categories

| Category | Path pattern | File naming | Purpose |
|---|---|---|---|
| `designsystem/theme` | `C(designsystem)/Theme/` | `Color.swift`, `Typography.swift`, `Shape.swift`, `Spacing.swift`, `Sizes.swift`, `Motion.swift`, `Theme.swift` | The token set: window-chrome colours, control sizes (regular 28 pt, small 22 pt, mini 18 pt), menu metrics, spacing, typography with Dynamic Type, materials, focus ring, motion; `{Project}Theme` and the `\.theme` accessors. Raw colours, font sizes and points live only here |
| `designsystem/components` | `C(designsystem)/Components/` | `{Project}Button.swift`, `{Project}Toolbar.swift`, … | Product-agnostic primitives with slot APIs, every state previewed; they import SwiftUI and the tokens only |
| `designsystem/icons` | `C(designsystem)/Icons/` | `{Project}Icons.swift` | The only namer of SF Symbols and the designsystem's asset images |
| `common/concurrency` | `C(common)/Concurrency/` | `TaskCancellation.swift`, `AsyncStream.swift` | `Task.checkCancellation()`, `AsyncStream` buffering policy, `withTimeout`; no `DispatchQueue`, no `Task.detached` |
| `common/logging` | `C(common)/Logging/` | `Logger.swift`, `AppLogField.swift`, `LogEvents.swift` | `Logger` port; `AppLogField` is the closed `_cross_target` allow-list with typed payloads and the kernel `LogField` key; event names in `LogEvents` |
| `common/platform` | `C(common)/Platform/` | `AppInfo.swift`, `LaunchArguments.swift` | The one reader of `Bundle.main` (display name, version, build, locale), the launch-argument parser for UI tests; no `NSApplication` |
| `common/capability` | `C(common)/Capability/` | `AppCapability.swift`, `CapabilitySnapshot.swift`, `DeviceControlGate.swift` | The app-level flag: build flag + `{Project}Sdk.capabilities` + the permission state the SDK reports; `DeviceControlGate.isEnabled` and the reasons it is off; imports no device framework. `AppCapability` is the app's gate (does the app expose the entry point?), not a mirror of the SDK's `Capability` set; the gate maps one to the other |
| `preferences/contracts` | `C(preferences)/Contracts/` | `PreferencesRepository.swift`, `AppPreferences.swift`, `ThemeMode.swift`, `WindowLayout.swift`, `BookmarkStore.swift`, `SecurityScopedBookmark.swift` | The two ports, the immutable preferences model, the theme and window-layout enums, the bookmark value |
| `preferences/storage` | `C(preferences)/Storage/` | `UserDefaultsPreferencesRepository.swift`, `UserDefaultsBookmarkStore.swift` | `UserDefaults` suite injected; atomic bookmark writes; key mapping; an `AsyncStream` per change |
| `preferences/constants` | `C(preferences)/Constants/` | `PreferenceKeys.swift`, `BookmarkKeys.swift` | The `UserDefaults` and bookmark key names |
| `testing/fakes` | `C(testing)/Fakes/` | `FakePreferencesRepository.swift`, `FakeBookmarkStore.swift`, `FakeClock.swift`, `RecordingLogger.swift` | In-memory doubles with `failNextWith(…)`; no logic; no SDK surface fake (those are the SDK's) |
| `testing/fixtures` | `C(testing)/Fixtures/` | `{Aggregate}Fixtures.swift` | Canonical valid SDK models (`LoanFixtures`, `RenewalFixtures`, `MoneyFixtures`, `DeskFixtures`) |
| `testing/rules` | `C(testing)/Rules/` | `TestLifetime.swift` | `@MainActor` test helpers: cancel tasks, fail on an un-awaited effect, reset `AppDependencies` |
| `testing/snapshots` | `C(testing)/Snapshots/` | `SnapshotHarness.swift`, `SnapshotMatrix.swift` | `ImageRenderer` at a fixed scale, a pixel comparison with a stated tolerance, reference PNGs in `__Snapshots__/` |

### 4.4 Test categories (layer `testing`)

| Category | Path pattern | File naming | Purpose |
|---|---|---|---|
| `testing/viewmodel_tests` | `FT/ViewModels/` | `{Screen}ViewModelTest.swift` | Given fakes, when `onEvent`, then `state`/`effects`; one `@Suite` per view model; `AsyncSequenceRecorder`; `@MainActor` |
| `testing/ui_tests` | `UITests/` (XCUITest) | `{Screen}UITests.swift`, `NavigationSmokeUITests.swift`, `MenuBarUITests.swift` | Launch with `-uiTestFixture <name>`; assert by accessibility identifier; smoke the main window, the settings pane, the menu bar extra (when enabled) and the login-item toggle (with a launch argument that disables registration) |
| `testing/snapshot_tests` | `FT/Snapshots/` + `__Snapshots__/` | `{Screen}SnapshotTests.swift` | The `#Preview` states through `SnapshotHarness`: light/dark, the source and a translated locale, regular/small control size, 1280×800 and 1024×768 |
| `testing/architecture_tests` | `Tests/{Project}ArchitectureTests/` | `LayerDependenciesTests.swift`, `NamingTests.swift`, `PlacementTests.swift`, `FirewallTests.swift`, `SdkAccessTests.swift`, `AppKitSeamTests.swift`, `DeviceFrameworkTests.swift`, `CommentTemplateTests.swift`, `LocalizationParityTests.swift`, `InlineLiteralTests.swift`, `EntitlementTests.swift` | Swift Testing scans of `macos/macos-app/Sources` and `App`: the mechanical enforcer of §3, §4.6 and §5 |
| `testing/unit_tests` | `FT/{Mappers,Formatting,Validation}/`; `Tests/{Project}CoreUITests/...`; `Tests/{Project}CorePreferencesTests/...` | `{Name}UiMapperTests.swift`, `{Name}FormatterTests.swift`, `{Name}ValidatorTests.swift`, `UserDefaultsBookmarkStoreTests.swift`, `DeviceControlGateTests.swift` | Pure Swift tests of mappers, formatters, validators, the two stores and the capability gate |

### 4.5 Composition root files and roles

| File (`S/` unless noted) | Role | Required header sections beyond title + description |
|---|---|---|
| `App/{Project}App.swift` | `application` | "Scenes", "Launch Path" |
| `AppDelegate.swift` | `app_delegate` | "SDK Initialisation", "Process Start-up", "Notification Delegate", "Reopen and Terminate" |
| `AppDependencies.swift` | `app_dependencies` | "Bindings Provided", "Lifetime" |
| `AppState.swift` | `app_state` | "Gates", "Window State", "Capability Snapshot" |
| `AppGate.swift` | `app_gate` | "Gates", "Precedence" |
| `AppRoute.swift` | `app_route` | "Destinations", "Trust Boundary" |
| `RootScene.swift` | `root_scene` | "Scene Provides" |
| `RootView.swift` | `root_view` | "Window Content", "Navigation", "Effect Collection" |
| `AppCommands.swift` | `app_commands` | "Menus", "Shortcuts", "Validation" |
| `MenuBarPanel.swift` | `menu_bar_panel` | "Presence", "Content", "Fallback" |
| `LoginItemController.swift` | `login_item` | "Default", "Registration", "Status", "Failure" |
| `NotificationRouting.swift` | `notification_routing` | "Accepted Notifications", "Trust Boundary" |
| `Platform/SystemClock.swift`, `OSLogLogger.swift`, `SDKForwardingLogger.swift` | `technical_adapter` | "Implements", "Isolation"; `SDKForwardingLogger` also "Field Mapping" |
| `App/Info.plist`, `App/{Project}-*.entitlements` | `manifest_and_config` | XML `<!-- -->` header with title, description, stakeholder lines |
| `App/PrivacyInfo.xcprivacy`, `Sources/*/Resources/PrivacyInfo.xcprivacy` | `privacy_manifest` | XML header with the APIs declared and their reasons |
| `Config/*.xcconfig` | `xcconfig` | `//` header with title, description, stakeholder lines |
| `Package.swift` | `package_manifest` | `//` header; one line per target naming its owner |
| `{Project}.xcodeproj/project.pbxproj` | `xcode_project` | `// !$*UTF8*$!` first; no generated comment block |
| `{Project}.xctestplan`, the shared scheme | `test_plan` | JSON/XML take no comment block; documented in `build_logic.toml` |
| `Distribution/**/*.plist` | `manifest_and_config` | XML `<!-- -->` header with title, description, stakeholder lines |
| `scripts/*.sh` | `repo_script` | `#` header with title, description, stakeholder lines |
| `.swift-format` | `formatter_config` | JSON: no comments; documented in `comment-conventions/formatting.toml` |

`application`, `app_delegate`, `app_dependencies`, `app_state`, `app_gate`, `app_route`, `root_scene`, `root_view`, `app_commands`, `menu_bar_panel`, `login_item`, `manifest_and_config`, `privacy_manifest`, `xcconfig`, `package_manifest`, `xcode_project`, `test_plan`, `repo_script`, `formatter_config` are this target's role list. The first eleven are the shell's and the composition root's; the rest are build and distribution files.

### 4.6 File and declaration naming (deviation from rust-backend)

Swift files are PascalCase and named after the primary declaration (`RenewalDetailViewModel.swift`). The config-side category spelling stays lower_snake (`ui_models`, `designsystem/theme`); the emitted folder is `{category_dir}` (`UiModels`, `Theme`). One primary declaration per file, with these named exceptions: `{Feature}Destination.swift`, `{Feature}Callbacks.swift`, `{Feature}Dependencies.swift`, `{Feature}Tags.swift`, `{Feature}PresentationConstants.swift`, theme token files, `*Previews.swift`, `AppLogField.swift`, `AppCommands.swift` (one `Commands` type with nested command groups), and `AppRoute.swift` (one enum with nested cases).

Type prefixes: `{Project}` is used in `{Project}CoreDesignSystem`, `{Project}CoreUI`, `{Project}CoreCommon`, `{Project}CorePreferences`, `{Project}CoreTesting`, `{Project}AppShell`, the package's product names and the app target. Three named exceptions keep or drop the prefix: `{Project}AppInfo` (the bundle reader), `{Project}Icons` (the symbol facade) and the unprefixed `Logger`/`AppLogField`/`LogEvents` in `{Project}CoreCommon`. macOS-specific names: `WindowAccessor`, `PanelController`, `FilePanelLauncher`, `LinkLauncher`, `FileRevealer`, `SystemSettingsLauncher`, `ShareLauncher`, `SecureWindow`, `MenuBarStatusFallback`, `MenuBarPanel`, `LoginItemController`, `DeviceControlGate`, `SecurityScopedBookmark`, `BookmarkStore`.

Test names: `@Test("given … when … then …")` display names; `test{Subject}_{Condition}_{Expected}` method names in XCUITest.

### 4.7 rust-backend categories deliberately not used

| rust-backend category | Why not here |
|---|---|
| the whole `domain` layer | The app owns no aggregate, invariant or vocabulary: kernel types come from `{Project}SdkKernel`, read models from `{Project}Sdk` (D5). Its two ports are `preferences/contracts` files |
| the whole `application` layer | The SDK is the app's application layer (D4). Orchestration of one window is its view model; input validation is `Presentation/Validation`; mapping is `Presentation/Mappers` |
| the whole `infrastructure` layer except what `CorePreferences` keeps | No adapters of its own: the SDK adapts the backend and the device. No actors, no clients, no persistence models, no keychain |
| `presentation/{requests,responses/errors,middleware,extractors,websocket,commands}` | HTTP/CLI concepts. Their roles map to UiEvent, `ErrorMessageMapper`, and the macOS `AppCommands` |
| `dependency_owner` tiers 2 and 3 | The app declares no macro; `@Observable` is Apple's |
| `composition_root/{bootstrap,server,bin}` | Replaced by the macOS roles of §4.5 |

### 4.8 rust-backend, kotlin-app and swift-app rule files deliberately not used, folded or renamed

| Source rule file | Disposition | Reason |
|---|---|---|
| `swift-app` `presentation/screens.toml` | renamed `presentation/windows.toml` | The macOS unit is a window with chrome, toolbar and size, not a phone screen |
| `swift-app` `extensions/`, `app_group.toml`, `notification_service` rules | dropped | No extension target, no app group and no notification service at v1 |
| `swift-app` `app-review-policy.toml` | adapted to `app-review-policy.toml` (macOS) | MAS rules 2.4.5(i)–(vii), 2.5.14, the sandbox and the two configurations |
| `swift-app` `sign-off-ux.toml` | kept, with macOS interactions | The sample domain keeps renewals; the hold/two-tap mechanism and the device credential are the same, with a keyboard equivalent and a `LocalAuthentication` fallback |
| `swift-app` `graphics.toml` | kept as a seam only | `GraphicsHostView` is an `NSViewRepresentable` in `CoreUI`; no Metal at launch (L-150, L-154) |
| `swift-app` `gradle`-shaped rules | renamed `swift-package-conventions.toml`, `xcode-project-conventions.toml` | SwiftPM and Xcode, not Gradle |
| `patterns/builder-pattern.toml`, `strategy-pattern.toml`, `factory-pattern.toml` | dropped or folded into `dependency-injection.toml` | Memberwise initialisers, default arguments and `AppDependencies` cover construction |
| `validation/business-validation.toml`, `constraint-validation.toml` | dropped; typed input validation is the `presentation/validation.toml` category rule | The app owns no business invariant; the SDK owns business validation |
| `error-handling/domain-errors.toml`, `application-errors.toml` | folded into `error-handling/error-messages.toml` | The app has no error hierarchy; errors are `SdkError` with kernel codes |
| `type-system/newtype-pattern.toml`, `phantom-types.toml` | replaced by `exhaustive-enums.toml` | Kernel types are the newtypes; the app's concern is the exhaustive `switch` |
| `external-crates.toml` | renamed `external-dependencies.toml` | Swift has packages |
| `organization/shared-vs-modules.toml` | renamed `feature-vs-core.toml` | The same decision rule, with macOS wording |
| `comment-conventions/date-format.toml` | cited, not copied | The date format is `_cross_target`'s |
| `kotlin-app`'s Compose and Play rules | replaced by `observation.toml`, `concurrency.toml`, `app-review-policy.toml` | SwiftUI and macOS review duties |

`organization/new-project-setup.toml`, `organization/module-communication.toml`, `patterns/state-hoisting.toml` and `patterns/lifecycle.toml` are folded into `xcode-project-conventions.toml`, `folder-structure-rules.toml`, `observation.toml` and `window-and-scene-model.toml`; they add no file. `input-validation.toml` is folded into the `presentation/validation.toml` category.

---

## 5. Dependency firewall

### 5.1 Principle

Every Apple framework has ONE owning target that imports it and is the only target that may name it, unless the table marks it "language". SwiftUI, Foundation and Observation are the language of a SwiftUI app and are imported wherever the layer table allows. A third-party package is not adopted at launch at all: the app's dependencies are Apple's frameworks and swift-sdk's products, so the supply-chain question is closed by construction (D14). Adding a package means a new ledger row, a decision and a change here, never a `Package.swift` line in a feature.

The SDK is first-party and treated like rust-backend's shared application crates: `{Project}Sdk` is importable from presentation (surfaces only through `init` parameters; types anywhere), from `{Project}CoreUI` (types), from `{Project}CoreTesting` (the models its fixtures build; it re-exports `{Project}SdkTestingSurfaces`) and from `{Project}AppShell` (initialisation, surface provision, gates, log forwarding). `{Project}SdkKernel` is importable everywhere, directly only in `{Project}CoreCommon` and `{Project}CoreTesting`.

### 5.2 Framework shortlist (purpose, owner, who may import)

| Framework / product | Purpose | Owner | May be imported in |
|---|---|---|---|
| Swift standard library, Foundation | Language, collections, `Date`/`Locale`/`FormatStyle` | every target (language) | everywhere; `URLSession`, `URLRequest` and `NWConnection` are banned (§5.3) |
| Observation | `@Observable` | every target that declares an `@Observable` type: view models, `AppState`, the observable stores | those files and their tests only |
| SwiftUI | Windows, scenes, `Settings`, `MenuBarExtra`, `@State`/`@Bindable`, `.commands`, `.task` | every UI target (language) | features, CoreUI, CoreDesignSystem, AppShell, previews |
| AppKit | `NSApplication`, `NSWindow`, `NSPanel`, `NSMenu`, `NSStatusItem`, `NSWorkspace`, `NSOpenPanel`, `NSSavePanel`, `NSSharingService` | `{Project}CoreUI` (the AppKit twin) and `{Project}AppShell` (the delegate) | those two only; **never a feature** |
| ServiceManagement | `SMAppService.mainApp` | `{Project}AppShell` | `LoginItemController.swift` only |
| UserNotifications | The authorization request and the notification delegate | `{Project}CoreUI` (`NotificationPermissionRequester`), `{Project}AppShell` (`AppDelegate`) | those two files only |
| OSLog | The debug logger | `{Project}AppShell` | `Platform/OSLogLogger.swift` only |
| UniformTypeIdentifiers | File-panel content types | `{Project}CoreUI`, `{Project}CorePreferences` | `FilePanelLauncher.swift`, `SecurityScopedBookmark.swift` |
| LocalAuthentication | Device-owner check before a high-value sign-off | the sign-off feature | `Components/DeviceCredentialGate.swift` only |
| Swift Testing | Unit, architecture and snapshot assertions | every test target | `Tests/`, `FT/` |
| XCTest | XCUITest, `XCTMetric` | the UI-test target and `{Project}CoreTesting` | `UITests/`, `Sources/{Project}CoreTesting/Rules/` |
| swift-sdk `{Project}Sdk` (with the re-exported kernel, common api and module api products) | Everything the backend and the device do | every feature, CoreUI, CoreTesting, AppShell | per §3.2 |
| swift-sdk `{Project}SdkTestingSurfaces` | A `Fake{Surface}` for every public surface | `{Project}CoreTesting` only | test targets through `CoreTesting` |
| swift-sdk `{Project}SdkTesting` | Contract fakes | no app target | not declared |
| Accessibility, ApplicationServices, ScreenCaptureKit, CoreGraphics event taps, AppleScript/OSA | Cross-app reading and control | **swift-sdk's macOS device controller only** | `ios/swift-sdk/`; never `macos/` |

### 5.3 Banned (never added, scanned for)

- Networking in the app: `URLSession`, `URLRequest`, `NWConnection`, `Network.framework`, `WKWebView`, any WebSocket client, any third-party HTTP or GraphQL package. Links and files are opened through `NSWorkspace`, never fetched.
- Serialization of payloads: `JSONDecoder`/`JSONEncoder` over a wire model (they are allowed for the app's own preference and bookmark envelopes only), `Codable` conformance on an SDK model, any generated wire type.
- Local databases and stores: SwiftData, Core Data, Realm, GRDB, SQLite.swift, a hand-rolled file database. `UserDefaults` and security-scoped bookmarks are the only persistence.
- Image loaders: Kingfisher, SDWebImage, Nuke, any remote-image view.
- Background work and scheduling: `BGTaskScheduler`, `BackgroundTasks`, `ProcessInfo.beginActivity` as a background mode, a launch agent, a daemon, an XPC service, a login-item helper, `NSBackgroundActivityScheduler` for product work. `SMAppService.mainApp` is the only login item.
- Reactive and architecture frameworks: Combine for new code, RxSwift, ReactiveSwift, The Composable Architecture, RIBs, any MVVM/coordinator framework, any navigation library, `ObservableObject`/`@Published` (Observation only), `@EnvironmentObject` (constructor injection only).
- Dynamic-injection and mocking frameworks: Swinject, Factory, Needle, Resolver, swift-dependencies, Mockable, Cuckoo, SwiftyMocky, OHHTTPStubs. Fakes only (D13).
- UI and animation packages: Lottie, SnapKit, Hero, Charts, IQKeyboardManager, SwiftMessages, any third-party design system, any view-introspection library.
- Snapshot and test frameworks: pointfree `swift-snapshot-testing`, `iOSSnapshotTestCase`, `Quick`/`Nimble`, `ViewInspector`. The app's own harness is the snapshot tool, and Swift Testing is the assertion library.
- Logging, analytics, ads and attribution: swift-log, CocoaLumberjack, any analytics, crash-reporting, attribution, ads or A/B SDK (`_cross_target` D15), `AppTrackingTransparency` and IDFA.
- Payments: any payment-provider SDK, StoreKit or any in-app-purchase API for a credit. Payments open a backend-issued page or a payment-app URL; the result is never proof of payment.
- Updaters: Sparkle, `SUUpdater`, `Sparkle.framework`, any update feed, any `URLSession` update check, any auto-download. The SDK's `APP_UPDATE_REQUIRED` gate is not an updater (S-19).
- Secrets and key material: the Keychain, `Security.framework`, `CryptoKit` and any key generation in the app. The SDK owns the key material and the store; the app holds no secret.
- Device control in the app: `ApplicationServices`/`AXUIElement`, `ScreenCaptureKit`, `CGEvent`, `CGWindowListCreateImage`, `NSAppleScript`, `OSAScript`. The SDK's macOS device controller owns them (S-19).
- Language-level escapes that hide the architecture: `Task.detached`, `DispatchQueue.*`, `@unchecked Sendable`, `@preconcurrency import`, `@_exported import` (only the SDK's façade re-exports), `unsafeBitCast`, `withUnsafe*` outside a justified representable, `fatalError` in a main target, `try!`/`as!` in a main target, `NSLocalizedString`/`Bundle.main.localizedString`, `UserDefaults.standard` outside `CorePreferences`, `Bundle.main` outside `AppInfo`, `Color(red:green:blue:)`/`Font.system(size:)` outside `Theme/`, `Text("literal")`, `NavigationLink(destination:)`, `Process` (no helper).
- Build-time code generation and script phases: no `Run Script` build phase that generates source, no Sourcery/SwiftGen, no `xcodegen`/`tuist`.

### 5.4 Enforcement

SwiftPM makes the target-level firewall mechanical. The declaration-level rules (the `{Project}Sdk` façade value only in `AppShell`, surfaces only as `init` parameters, `@Observable` only in `ViewModels/`, `ObservableObject` nowhere, `#Preview` only in `Previews/` and only in `#if DEBUG`, AppKit only at the sites §3.4 lists, `SMAppService` only in `LoginItemController`, `UserDefaults` only in `CorePreferences`, `Bundle.main` only in `AppInfo`, device frameworks nowhere) are enforced by `{Project}ArchitectureTests`, which scans the source tree. Call-site literals are caught by `InlineLiteralTests`; the entitlement allowlist by `EntitlementTests`. `scripts/check-boundaries.sh` re-checks the import graph without Xcode, and `swift-format lint --strict` is the formatting gate. The compliance prompts (§7.5) scan the same rules and tell the agent to run the mechanical checks first.

---

## 6. Element types and comment syntax

### 6.1 Element mapping

The element set is the Swift column of `_cross_target` `comment-structures/_element_map.toml`, which now carries `swift` for the three Apple targets: `file`, `struct`, `class`, `enum`, `extension`, `protocol`, `method`, `function`, `property`, `case`, `static let`, `typealias`, `view`. This target adds **two element kinds** to that column: `scene` (a `struct` conforming to SwiftUI's `Scene`) and `command` (a `struct` conforming to SwiftUI's `Commands`, or one `Commands` group). A `Scene` needs `Windows`, `Commands` and `Restoration` sections that a plain struct does not; a `Commands` needs `Shortcuts`, `Menu Placement` and `Validation` sections. §9a asks `_cross_target` for the two rows. There is no `string-entry` for Swift: strings live in String Catalogs (`.xcstrings`, JSON), which take no comments.

| rust-backend element file | macos-app element file | Swift construct it governs | Comment syntax |
|---|---|---|---|
| `module.toml` | `file.toml` | The file header of every `.swift` file | `//` lines with `#`/`##` section lines, before the first `import` |
| `struct.toml` | `struct.toml` | Structs (UiState structs, UiModels, validators, `{Feature}Dependencies`, `{Feature}Callbacks`, `AppDependencies`, `AppPreferences`, `SnapshotHarness`, fixtures, `{Project}Icons`, theme token holders, the `@main` `App`); an implementing type takes the `Conformances:` section | DocC `///` |
| `struct.toml` | `class.toml` | `class`, `final class`, `@Observable final class` (view models, `AppState`, stores) | DocC `///` |
| `enum.toml` | `enum.toml` | `enum` (UiState with payloads, UiEvent, UiEffect, `{Feature}Destination`, `ValidationResult`, `AppLogField`, `ThemeMode`, `AppRoute`, `AppGate`, `AppCapability`) | DocC `///` |
| `impl.toml` | `extension.toml` | `extension` only: a protocol conformance written apart, a nested helper group | DocC `///` |
| `trait.toml` | `protocol.toml` | `protocol` (`Logger`, `PreferencesRepository`, `BookmarkStore`, the app's two contracts) | DocC `///` |
| `method.toml` | `method.toml` | Member functions (`onEvent`, mapper methods, `Logger` methods, `validate`, fixture builders) | DocC `///` |
| `function.toml` | `function.toml` | Top-level and static functions that are not view bodies (`{feature}Destination(…)`, `AppDependencies.live()`, task helpers) | DocC `///` |
| — | `view.toml` | Any `struct` conforming to `View`: Route, Screen, component, `{Project}Theme`, `RootView`, `SecureWindow`, `MenuBarPanel` | DocC `///` |
| — | `scene.toml` (this target) | Any `struct` conforming to `Scene`: `RootScene`, a feature's scene declaration; the `@main` `App` struct takes `struct.toml` | DocC `///` |
| — | `command.toml` (this target) | Any `struct` conforming to `Commands`: `AppCommands`, a feature's command group | DocC `///` |
| `inline-field.toml` | `property.toml` | Stored and computed properties, `@State`/`@Environment`/`@Bindable`, `let` fields, view-model `state`/`effects` | one-line DocC (two at most) |
| `inline-variant.toml` | `case.toml` | Enum cases and their associated values | one-line DocC |
| `inline-constant.toml` + `impl-constant.toml` | `static-let.toml` | `static let`/`static var`: theme tokens, `PreferenceKeys`, `BookmarkKeys`, `LogEvents`, `{Feature}Tags`, `{Project}Icons` | two-line DocC |
| type alias | `typealias.toml` | `typealias` (`SdkResult<T>` if the SDK declares one; the app declares none) | DocC `///` |

The full template applies by declaration kind, regardless of access level: every named `struct`, `class`, `enum`, `protocol`, `extension`, `view`, `scene` and `command`, every method and function, and every top-level or static property. The `[private_helpers]` rule (one DocC line, no stakeholder block) covers only `private` members and functions, the `body` of a view/scene/commands type, `#Preview`, and members satisfying a protocol requirement. Test code is exempt except the file header.

Fallback: an element whose category folder has no file of its kind takes `comment-structures/composition_root/{element}.toml`; `composition_root/` therefore holds every element kind, `scene` and `command` included (13 files, §7.4). `file.toml` has no fallback: it is in every category.

### 6.2 Rendering rules (`comment-conventions/formatting.toml`)

The per-language syntax, the date format, the stakeholder block and the language-neutral section grammar are `_cross_target`'s and are cited through `[cross_cutting] must_read`, never restated. The line length is 100 columns. `formatting.toml` holds only what is specific to this target:

```toml
[cross_cutting]
must_read = [
  ".code-generation-config/stack/_cross_target/comment-structures/_rendering.toml",
  ".code-generation-config/stack/_cross_target/comment-structures/_stakeholder_metadata.toml",
  ".code-generation-config/stack/_cross_target/comment-structures/_element_map.toml",
  ".code-generation-config/stack/_cross_target/design-rules/comments/cross-language-comments.toml",
]

[macos_app_formats]
file_header        = "//"
element_doc        = "///"
inline_doc         = "///"
body_comment       = "//"
no_block_tags      = true            # Parameters:/Returns:/Throws:/Isolation: are plain labelled lines
no_comment_formats  = true           # JSON (.xcstrings, .xctestplan, .swift-format), project.pbxproj and .xcscheme take none; Distribution/**/*.plist is XML and takes the <!-- --> header of §4.5
line_length        = 100
header_blank_lines = 1

[private_helpers]
applies_to = ["private members and private top-level functions", "the body property of a view, scene or command type", "#Preview declarations", "members satisfying a protocol requirement"]
content    = "One DocC line saying what the helper does; no stakeholder lines"

[test_code]
targets     = ["Tests/", "FT/", "UITests/"]
module_header = "the full file header: title, description, Provides, Related Files, layer, context, Swift Package, team and the eight stakeholder lines"
exempt_elements = ["test methods and @Test functions", "test fixtures local to the file", "#expect/#require lines"]

[domain_expert_defaults]
lookup_order = ["file_markers", "target", "layer_category", "mode_default"]

[domain_expert_defaults.file_markers]
"Privacy"       = "Security Lead"
"Consent"       = "Security Lead"
"DeviceControl" = "Security Lead"
"LoginItem"     = "Security Lead"
"Entitlement"   = "Security Lead"
"Sandbox"       = "Security Lead"

[domain_expert_defaults.layer_category]
"presentation/*"     = "Product Owner"
"designsystem/*"     = "Design Lead"
"resources/strings"  = "Localization Lead"
"resources/assets"   = "Design Lead"
"common/*"           = "macOS Platform Lead"
"preferences/*"      = "macOS Platform Lead"
"testing/*"          = "macOS Platform Lead"
"composition_root/*" = "macOS Platform Lead"
"distribution/*"     = "Security Lead"
```

`Distribution/**/*.plist` is XML and takes the `<!-- -->` header of §4.5; only JSON, `project.pbxproj`, `.xcscheme`, `.xctestplan` and `.swift-format` take none.

A rendered element header (`ViewModels/method.toml`, `onEvent` of `RenewalDetailViewModel`):

```swift
/// Applies one user intent from the renewal detail window to the window state.
///
/// Purpose: A `holdConfirmed` event on a reviewed approval calls `Circulation.approveStep(approvalId)`
/// once and emits the `CheckoutHandoff` it returns as `openCheckout`; `denyClicked` calls
/// `Circulation.denyStep(approvalId)`. An approval the SDK no longer lists becomes `expired` rather than
/// an error, and a decision made elsewhere becomes `alreadyDecided`.
///
/// Parameters:
/// - `event: RenewalDetailUiEvent`: the intent the window raised
///
/// Returns: Void; the result arrives as the next `state` value and, for a hand-off, as
/// `RenewalDetailUiEffect.openCheckout`.
///
/// Isolation: main actor; the call is awaited in the model's own task.
///
/// Created_on: 4th-Nov-2026
/// Created_by: Rusty
/// Updated_on: N/A
/// Updated_by: N/A
/// Reviewed_by: Tech Lead
/// Review_date: N/A
/// Domain_expert: Security Lead
/// Related_tickets: N/A
func onEvent(_ event: RenewalDetailUiEvent) async
```

A rendered file header:

```swift
//
// # Renewal Detail Window
// Renders one pending approval and collects the user's explicit decision. The window sets its
// own chrome and toolbar; the body comes from the mapper and the view model.
//
// ## Provides
// - `RenewalDetailRoute`: the stateful entry wired by the renewals destination builder
// - `RenewalDetailScreen`: the stateless window content
//
// ## Related Files
// - `RenewalsDestination.swift`: the destination the route is registered under
// - `{Project}CoreUI`'s `ObserveEffects` and `SecureWindow`: the shared helpers
//
// ## Architecture Layer: Presentation (feature)
// ## Bounded Context: renewals
// ## Swift Package: {Project}FeatureRenewals
// ## Team: AI Developer
//
// Created_on: 4th-Nov-2026
// Created_by: Rusty
// … (the eight stakeholder lines)
//
import SwiftUI
```

### 6.3 Stakeholder metadata block

Every element template ends with ONE `[[sections]] type = "include" path = ".code-generation-config/stack/_cross_target/comment-structures/_stakeholder_metadata.toml"` entry, placed last, after every content section and a blank `///` line; a file header places it as the last `//` lines before the blank line above the first `import`. The eight lines, their order, their sources and the date format are `_cross_target`'s. The `source` key is never overloaded.

### 6.4 Section sets per element

- `view.toml`: `State:`, `Body:`, `Accessibility:`, `Strings & Tokens:`, `Previews:` (swift-app's set).
- `scene.toml`: `Scene:` (what the scene declares), `Windows:` (which window ids and which features), `Commands:` (which command groups), `Restoration:` (what is restored and what is not), `State:` (the scene reads which preferences).
- `command.toml`: `Commands:` (one entry per command), `Shortcuts:` (the key equivalents and their conflicts), `Menu Placement:` (which menu), `Validation:` (when a command is disabled), `Accessibility:`.
- `windows` Route: `Window Chrome:`, `Toolbar:`, `Size:` (min/ideal/max), `Focus:`, `Restoration:`.
- `ViewModels/class.toml`: `UI State:`, `Events Handled:`, `Effects Emitted:`, `Surfaces Used:`, `Isolation:`, `Cancellation:`, `Error Handling:`.
- `State/enum.toml` and `struct.toml`: `Cases:`/`Fields:`, `Invariants:`, `Stability:`, `Initial State:`; for a UiEffect: `Delivery:`.
- `Navigation/enum.toml` and `function.toml`: `Route Arguments:`, `Callbacks:`, `Back Stack Behaviour:` (on macOS: which window or sheet a destination opens).
- Implementing types: `Conformances:`, `Isolation:`; for `UserDefaultsPreferencesRepository` and `UserDefaultsBookmarkStore` also `Keys:`; for fakes `Switches:`; for `SDKForwardingLogger` `Field Mapping:`.
- `common/capability`: `Capabilities:`, `Build Flag:`, `TCC:`, `Fallback:`, `Never:`.
- `preferences/app_group` is not used; `preferences/storage` adds `Bookmark Lifetime:` and `Atomic Write:`.
- `distribution` roles: §4.5. `build_logic.toml` carries `[configurations]`, `[entitlements]`, `[notarization]`, `[mas]` and `[release_gates]`.

---

## 7. File inventory

Sub-folders keep rust-backend's five names: `folder-structures/`, `design-rules/`, `code-structures/swift/`, `comment-structures/`, `compliance-test-prompts-for-llm-agent/`. The composition root is `composition_root` in all four structured sub-folders. Totals: **41 + 79 + 49 + 117 + 1 = 287 files**, **78 `rule_id`s** and **82 compliance rows**. The count is this target's: more macOS categories (windows, presence, distribution, sandbox, file access, device control) than swift-app, fewer extension and notification-service files, no mirror.

### 7.1 `folder-structures/` (41 files)

`[category] name / layer / description` (`layer` is one of `presentation`, `resources`, `designsystem`, `common`, `preferences`, `testing`, `composition_root`, `distribution`); `[paths]` with `feature_path` (optional), `core_paths`, `app_path` (optional), `source_set`; `[files] main_file`; `[structure] creates_directory / nesting_level / file_per_entity / folder_segment = "{category_dir}"`; `[examples]`; `[package_template]` with `module_line = "// target: {Target}"`; `[swift_target]` naming the target kind and its product.

| File | Content |
|---|---|
| `module_layout.toml` | The Xcode target and SwiftPM target map of §2.2; `[swift]`: tools 6.2, macOS 14.0, Swift 6 mode, `defaultIsolation(MainActor.self)`, warnings as errors, one package, synchronized folders, `.xcconfig` ownership, the scheme and `.xctestplan`, the scripts, the `swift-format` invocation, the deployment/toolchain values from `generated/artefacts.toml [ios]` and `[macos]` |
| `dependency_owner.toml` | The §5.2 table as data: `[[owners]] framework / purpose / owner_target / importable_in`; `[banned]` with reasons; `[sdk]` (allowed `{Project}Sdk`; `{Project}SdkKernel` directly from `CoreCommon` and `CoreTesting` only; `{Project}SdkTestingSurfaces` in tests through `CoreTesting` only; forbidden = every SDK implementation target, the bindings and the binary); `[catalog_fragment]` (no third-party row) |
| `build_logic.toml` | The project, workspace, xcconfig, scheme, test-plan and distribution facts: `[configurations]` (Debug, Release-DeveloperID, Release-MAS), `[entitlements]` (the two files and their keys), `[signing]` and `[release_gates]` (both carry `{Project}DownloadURL` and `{Project}AppStoreID`, empty by default), `[notarization]`, `[mas]`, `[targets]`, `[scripts]`, the `PRODUCT_BUNDLE_IDENTIFIER` derivation, the `{PROJECT}_*` environment keys |
| `composition_root/app_target.toml` | The Xcode app target's files of §2.6 with roles, the `Info.plist` allowlist (`CFBundleDisplayName`, `CFBundleName`, `{Project}DownloadURL`, `{Project}AppStoreID`, `LSMinimumSystemVersion`, `NSAppleEventsUsageDescription`, `LSUIElement`), the two entitlements files, `PrivacyInfo.xcprivacy`, `Assets.xcassets`, `InfoPlist.xcstrings`, and the rule that the target holds no logic |
| `composition_root/app_shell.toml` | `{Project}AppShell`'s file list with roles, the four sanctioned SDK uses (§2.6), `AppDependencies` factories, the `Platform/` adapters, and the shell's test targets |
| `composition_root/app_scenes.toml` | The single main `Window`, `Settings`, the optional `MenuBarExtra`, scene phase, window restoration, `applicationShouldHandleReopen`, and the rule that a second window is later work |
| `composition_root/app_menus.toml` | The main menu and `.commands`: App/File/Edit/View/Window/Help, the shortcut table, validation, Services, context menus, and the AppKit bridge in `AppCommands` |
| `presentation/windows.toml` | §4.1 `windows`: Route + Screen pair, panels, sheets, popovers, window chrome, toolbar, size |
| `presentation/components.toml` | Feature-local stateless components |
| `presentation/viewmodels.toml` | The Observation view model shape |
| `presentation/state.toml` | UiState, UiEvent, UiEffect |
| `presentation/ui_models.toml` | Display-ready UiModels and `UiText` |
| `presentation/mappers.toml` | SDK model → UiModel; error code → `UiText` |
| `presentation/formatting.toml` | Feature-only formatters |
| `presentation/validation.toml` | Typed-input validators and `ValidationResult` |
| `presentation/navigation.toml` | Destination enum, builder, callbacks |
| `presentation/dependencies.toml` | `{Feature}Dependencies` |
| `presentation/previews.toml` | `#if DEBUG` previews, the snapshot inputs |
| `presentation/constants.toml` | Tags, animation names, saved-state keys |
| `resources/strings.toml` | `Localizable.xcstrings`, `InfoPlist.xcstrings`, `[locales]`, key prefixes |
| `resources/assets.toml` | Asset-catalog naming; the AppIcon's macOS sizes |
| `resources/privacy_manifest.toml` | The required-reason API table per module |
| `designsystem/theme.toml` | macOS tokens: control sizes, window chrome, menu metrics, materials, focus ring |
| `designsystem/components.toml` | The base primitives |
| `designsystem/icons.toml` | The SF Symbols facade |
| `common/concurrency.toml` | Task/stream helpers |
| `common/logging.toml` | The `Logger` port and `AppLogField` |
| `common/platform.toml` | `AppInfo`, `LaunchArguments` |
| `common/capability.toml` | `AppCapability`, `CapabilitySnapshot`, `DeviceControlGate` |
| `preferences/contracts.toml` | `PreferencesRepository`, `AppPreferences`, `BookmarkStore`, `SecurityScopedBookmark`, enums |
| `preferences/storage.toml` | The two `UserDefaults` stores |
| `preferences/constants.toml` | `PreferenceKeys`, `BookmarkKeys` |
| `testing/fakes.toml`, `fixtures.toml`, `rules.toml`, `snapshots.toml` (4) | `CoreTesting` categories |
| `testing/viewmodel_tests.toml`, `ui_tests.toml`, `snapshot_tests.toml`, `architecture_tests.toml`, `unit_tests.toml` (5) | The five test kinds |

### 7.2 `design-rules/` (79 files; 78 `rule_id`s)

`[metadata]`: `rule_id`, `layer`, `category`, `severity`, `applies_to`, `version`; `layer` is the folder's `[layer_values]` entry (`cross_cutting` for `_cross_cutting/`); every file keeps `[rule] name / description`, rule tables, `[quick_check]` and `[example]`. Every file has a `rule_id` except `none-vs-na.toml`. `[cross_cutting] inherit_from` is the one-element list of the folder index, resolved against the declaring file's directory; `composition_root/` and `_cross_cutting/**` carry no `inherit_from`. Every `_cross_target` citation is a `[cross_cutting] must_read` root-anchored path, never a restatement.

**`_cross_cutting/` (38)**

| File | rule_id | Purpose (rule keys) |
|---|---|---|
| `layer-dependencies.toml` | `layer-dependencies` | The §3.2 table: `can_import_from`, `cannot_import_from`, `allowed_sdk_products`, `allowed_frameworks`; target-level product rules; surfaces only as `init` parameter types; the `{Project}Sdk` façade value only in `AppShell`; the one test-time SDK edge |
| `separation-of-concerns.toml` | `separation-of-concerns` | What belongs in presentation / core / shell: "formats money? → formatting; opens a panel? → CoreUI; reads `NSApp`? → AppShell; decides a payment? → not the app" |
| `no-inline-literals.toml` | `no-inline-literals` | Text → catalog key; colour/size/duration/font → token; everything else → `Constants/`; `[enforcement_mapping]` naming `InlineLiteralTests` |
| `theming.toml` | `theming` | Tokens only; `{Project}Theme`, environment accessors, macOS control sizes, window-chrome colours, materials, dark mode mandatory, contrast, raw `Color(`/`Font.system(size:` only in `Theme/` |
| `accessibility.toml` | `accessibility` | Labels, hints, values, traits; identifiers from `{Feature}Tags`; keyboard navigation and focus order; VoiceOver and Switch Control walkthroughs; Reduce Motion and Differentiate Without Colour; the menu bar extra's accessible label |
| `localization.toml` | `localization` | UI locales as String Catalogs and `CFBundleLocalizations`; per-app language follows the system; `InfoPlist.xcstrings` for usage descriptions; positional placeholders, plurals, no concatenation; parity test |
| `performance.toml` | `performance` | The §8 budgets: cold start to first window, memory, download, resize and scroll; the reference Mac; the test plan that gates them (D9) |
| `sign-off-ux.toml` | `sign-off-ux` | The sample domain's approval sign-off: one feature; one UiState case per kind; two-step confirm (review → hold 600 ms); never preselected; disabled while loading or non-pending; the SDK mints the idempotency key; `LocalAuthentication` as an extra factor with a fallback; a keyboard and VoiceOver two-tap equivalent |
| `security-and-privacy.toml` | `security-and-privacy` | No secrets, keys or provider names; `SecureWindow` on the sign-off and receipt windows and on the app-switcher snapshot; PII cannot be logged by construction; the app's data-protection checklist; the app declares no tracking; no agent data in preferences or bookmarks |
| `app-review-policy.toml` | `app-review-policy` | MAS rules 2.4.5(i)–(vii), 2.5.14 and 3.1.1/3.1.3; the entitlement list and why each is needed; the consent screen and App Review note for device control; no background mode, no daemon, no third-party updater; the privacy manifest per module; in-app account deletion through `Account.requestDataErasure` |
| `distribution-signing.toml` | `distribution-signing` | The two configurations of §2.8; the Developer ID archive → export → notarize → staple → verify flow; the MAS archive → upload flow; identities, team, profile, API key; no secret in the repo; the release gates |
| `sandbox-and-entitlements.toml` | `sandbox-and-entitlements` | The MAS sandbox keys; the Developer ID file is empty; `com.apple.security.network.client` because the Rust core's TLS socket runs in-process; `files.user-selected.read-write` and `files.bookmarks.app-scope`; no app group, no keychain group; the allowlist check |
| `file-access.toml` | `file-access` | Files only through `NSOpenPanel`/`NSSavePanel`; a security-scoped bookmark per grant; `startAccessingSecurityScopedResource`/`stop` in a `withSecurityScopedURL` helper; no free path strings; no `FileManager` outside `CoreUI`/`CorePreferences`; a revoked or stale bookmark shows a re-pick action |
| `presence.toml` | `presence` | Dock app (`LSUIElement = false`, `.regular`); optional `MenuBarExtra`, off by default; login item off by default via `SMAppService.mainApp`; no menu-bar-only mode, no helper, no daemon; activation and reopen |
| `window-and-scene-model.toml` | `window-and-scene-model` | One main `Window`, `Settings`, optional `MenuBarExtra`; `.defaultSize`, `.windowResizability`, `.windowToolbarStyle`; `NSWindow` restoration; `scenePhase`; no `WindowGroup`, no document scenes, no tabs at v1 |
| `menu-and-commands.toml` | `menu-and-commands` | The main menu and `.commands`; every command has a `KeyboardShortcut` or no shortcut; validation; no duplicate key equivalents; Services; context menus; the AppKit bridge |
| `device-control.toml` | `device-control` | The capability flag: `{Project}Sdk.capabilities`, `DEVICE_CONTROL_ENABLED`, the consent screen, the TCC states, the Developer ID-only rule, the MAS off switch, the App Review note; the app imports no device framework |
| `graphics.toml` | `graphics` | The Metal seam only: `CoreUI`'s `GraphicsHostView` is the one file that may import `Metal`/`MetalKit`, ships a placeholder until the graphics target lands, and is never a first-frame dependency (L-150, L-154) |
| `dependencies/external-dependency-wrapping.toml` | `external-dependency-wrapping` | One owner target per framework; the façade rule; the SDK first-party rule; enforcement by SwiftPM, the architecture tests and `check-boundaries.sh` |
| `dependencies/external-dependencies.toml` | `external-dependencies` | Allowed and forbidden frameworks per target kind; the §5.3 banned list with reasons; no third-party package at launch |
| `error-handling/error-propagation.toml` | `error-propagation` | `SdkError` → view model → `ErrorMessageMapper` → `UiText` → Screen; `CancellationError` rethrown; `retryable` decides the Retry affordance; `unauthenticated`/`tokenExpired` → `onSignInRequired`; log once with `correlationId` and `errorCode` |
| `error-handling/error-messages.toml` | `error-messages` | The one code → `UiText` table; `error_{code_lower}` keys; feature overrides; never show backend text; unknown code → generic message + short correlation reference + "Report" |
| `naming/file-naming.toml` | `file-naming` | PascalCase file = primary declaration; the multi-declaration exceptions; config category spelling vs `{category_dir}`; test suffixes; resource and asset names |
| `naming/type-naming.toml` | `type-naming` | `{Screen}Route/Screen/ViewModel/UiState/UiEvent/UiEffect`; `{Feature}Destination/Callbacks/Dependencies`; `{Name}UiModel/UiMapper/Formatter/Validator`; `Fake{Name}`; the macOS names of §4.6; no `Manager/Helper/Util`, no `Service`, no `Coordinator` |
| `organization/folder-structure-rules.toml` | `folder-structure-rules` | §2 in rule form: the feature/core target map, `{category_dir}`, the test layout, `[layer_values]`, forbidden layouts (`domain/`/`data/` in a feature, `utils/`, a `Package.swift` per module) |
| `organization/feature-vs-core.toml` | `feature-vs-core` | The §3.3 decision rule; "first concrete user"; the Q0 citation to `contracts-workspace.toml [shared_vs_modules_q0]` |
| `organization/swift-package-conventions.toml` | `swift-package-conventions` | One `Package.swift`, `platforms: [.macOS(.v14)]` for the app, one product per library target, `.target`/`.testTarget` with `swiftSettings`, resources processed, the local SDK path, no manifest version of an Apple framework |
| `organization/xcode-project-conventions.toml` | `xcode-project-conventions` | What the project and workspace may hold (targets, synchronized folders, the one package reference, the scheme), what lives in the xcconfigs, the `Info.plist`/entitlements allowlists, the committed `project.pbxproj`, no generator |
| `patterns/observation.toml` | `observation` | `@Observable @MainActor final class` view models; `private(set) var state`; `func onEvent`; `var effects`; no `ObservableObject`/`@Published`/`@EnvironmentObject`; `@State` owns the model; `Equatable` state |
| `patterns/concurrency.toml` | `concurrency` | `@MainActor` by default; structured concurrency; `.task` lifetime; cancellation propagates to the SDK call; `Task.detached`/`DispatchQueue` banned; `Sendable` models; the SDK's two dispatch classes |
| `patterns/dependency-injection.toml` | `dependency-injection` | `AppDependencies` (`live()`/`test` factories), `{Feature}Dependencies`, constructor injection; no container, no service locator, no property-wrapper injection |
| `patterns/navigation-pattern.toml` | `navigation-pattern` | `AppRoute` owned by `AppState`; a destination opens a window, a sheet or a panel; `openWindow(id:)`; no `NavigationStack` for the main flow; no string routes; the last route is persisted, the window stack is not |
| `patterns/sdk-access.toml` | `sdk-access` | Surfaces in `init` only; one call per user intent; `await` in the model's task; no SDK type in a public main signature other than a model; no `{Project}Sdk` façade value outside the shell (a feature declares the product for its surface types) |
| `type-system/exhaustive-enums.toml` | `exhaustive-enums` | A `switch` over an app enum is exhaustive with no `default`; an SDK enum's `unknown` case is handled explicitly; no stringly-typed state; `RawRepresentable` only for a persisted key |
| `comment-conventions/formatting.toml` | `comment-conventions` | §6.2 |
| `comment-conventions/prefixes.toml` | `comment-prefixes` | `TODO`, `FIXME`, `NOTE`, `WARNING`, `PERF`, `SECURITY` with date and owner; no bare `//!` |
| `comment-conventions/inline-comments.toml` | `inline-comments` | Why, not what; `// MARK: -` only for more than one declaration group; no commented-out code |
| `comment-conventions/none-vs-na.toml` | — | `None` vs `N/A`, copied from rust-backend |

**Layer files (41)**

| Folder | Files |
|---|---|
| `presentation/` (13) | `_presentation_layer_rules.toml`; `windows.toml`, `components.toml`, `viewmodels.toml`, `state.toml`, `ui_models.toml`, `mappers.toml`, `formatting.toml`, `validation.toml`, `navigation.toml`, `dependencies.toml`, `previews.toml`, `constants.toml` |
| `resources/` (4) | `_resources_layer_rules.toml`; `strings.toml`, `assets.toml`, `privacy_manifest.toml` |
| `designsystem/` (4) | `_designsystem_layer_rules.toml`; `theme.toml`, `components.toml`, `icons.toml` |
| `common/` (5) | `_common_layer_rules.toml`; `concurrency.toml`, `logging.toml`, `platform.toml`, `capability.toml` |
| `preferences/` (4) | `_preferences_layer_rules.toml`; `contracts.toml`, `storage.toml`, `constants.toml` |
| `testing/` (10) | `_testing_rules.toml`; `fakes.toml`, `fixtures.toml`, `rules.toml`, `snapshots.toml`, `viewmodel_tests.toml`, `ui_tests.toml`, `snapshot_tests.toml`, `architecture_tests.toml`, `unit_tests.toml` |
| `composition_root/` (1) | `_composition_root_rules.toml` |

The layer rule keys follow swift-app's: `windows` (`route_owns_state`, `window_chrome`, `toolbar`, `size`, `restoration`), `viewmodels` (`observation_class`, `state_private_set`, `one_event_entry`, `effects_one_consumer`, `cancellation`), `state` (`one_enum`, `equatable`, `effects_delivered_once`), `capability` (`build_flag`, `sdk_capabilities`, `tcc_state`, `fallback_hidden`, `developer_id_only`), `storage` (`suite_injected`, `atomic_bookmarks`, `no_agent_data`), `composition_root` (`wiring_only`, `sdk_initialise_in_the_app_delegate`, `four_sanctioned_sdk_uses`, `single_window`, `menu_bar_optional`, `login_item_off`, `no_logic_in_the_app_target`), `testing` (`fakes_not_mocks`, `surface_fakes_from_sdk`, `host_tests` (`xcodebuild test -destination 'platform=macOS'`), `snapshot_coverage_rule`, `architecture_suite`, `swift_testing_for_unit_and_xctest_for_ui`, `no_flaky_sleeps`).

### 7.3 `code-structures/swift/` (49 files)

Keep rust-backend's shape: `[metadata] category / layer / description` + `swift_type`, `[formatting]` (official style, 4 spaces, trailing commas, 100 columns, `comment_style = "docc"`), `[template] access / name_pattern / mutability`, `[attributes]`, `[properties]`, `[methods]` with `[[methods.common]]`, `[concurrency]`, `[imports]` with `[imports.rules]` and `[imports.ordering]`, `[documentation] comment_structure_ref`, `[examples] output_example` with a complete commented file and, where a core target holds the category, `core_output_example`.

| Path | Files |
|---|---|
| `features/_template/presentation/` | `windows.toml`, `components.toml`, `viewmodels.toml`, `state.toml`, `ui_models.toml`, `mappers.toml`, `formatting.toml`, `validation.toml`, `navigation.toml`, `dependencies.toml`, `previews.toml`, `constants.toml` (12) |
| `features/_template/resources/` | `strings.toml`, `assets.toml`, `privacy_manifest.toml` (3) |
| `core/_template/` | `designsystem/theme.toml`, `designsystem/components.toml`, `designsystem/icons.toml`, `common/concurrency.toml`, `common/logging.toml`, `common/platform.toml`, `common/capability.toml`, `preferences/contracts.toml`, `preferences/storage.toml`, `preferences/constants.toml`, `testing/fakes.toml`, `testing/fixtures.toml`, `testing/rules.toml`, `testing/snapshots.toml` (14) |
| `composition_root/_template/` | `application.toml`, `app_delegate.toml`, `app_dependencies.toml`, `app_state.toml`, `scene.toml`, `menu.toml`, `menu_bar.toml`, `login_item.toml`, `notification_routing.toml`, `technical_adapter.toml`, `info_plist.toml`, `entitlements.toml`, `package_manifest.toml`, `xcode_project.toml` (14) |
| `tests/_template/` | `viewmodel_test.toml`, `ui_test.toml`, `snapshot_test.toml`, `architecture_test.toml`, `unit_test.toml` (5) |

Categories shared by features and core (components, ui_models, mappers, formatting, previews, constants) are governed by the `features/_template` file with a `core_output_example`. No `core/_template` mirror of the feature files is generated (§7.6). The `windows` template covers the Route + Screen pair in one example, with a `panel` variant; the `capability` template covers the pure gate, not the SDK or a device framework. `scene.toml` covers `RootScene`; `RootView.swift` takes `features/_template/presentation/components.toml` with a `core_output_example` for code and the `view` element of `composition_root/view.toml` for comments (one category ref; the element is named in prose); `AppRoute.swift` takes `features/_template/presentation/navigation.toml` with a `core_output_example`; `AppCommands` takes `menu.toml`, `MenuBarPanel` `menu_bar.toml`; `app_state.toml` covers `AppState` and `AppGate`; `application.toml` covers `{Project}App.swift`.

### 7.4 `comment-structures/` (117 files)

Element files per category (`features/_template/presentation/{category}/{element}.toml`, `features/_template/resources/{category}/{element}.toml`, `core/_template/{core_module}/{category}/{element}.toml`), each with `[metadata] layer / category / element_type / comment_format / line_prefix / placement / description` and ordered `[[sections]]` (`order`, `name`, `required`, `type`, `description`, `validation`, `allow_none`/`allow_na`, `example`), followed by the single `include` entry of §6.3. No element template is generated for code the rules exempt: `#Preview` files get their file header only, the `body` of a view/scene/commands type takes the one-line `[private_helpers]` form, and a String Catalog takes none.

| Category | Elements | Count |
|---|---|---|
| `presentation/windows` | file, view (Route + Screen), property (the `@State` model) | 3 |
| `presentation/components` | file, view, property | 3 |
| `presentation/viewmodels` | file, class, method, property | 4 |
| `presentation/state` | file, enum (UiState/UiEvent/UiEffect), struct (a case's payload), property, case | 5 |
| `presentation/ui_models` | file, struct, enum (`UiText`), property, case | 5 |
| `presentation/mappers` | file, struct, function, method | 4 |
| `presentation/formatting` | file, struct, method | 3 |
| `presentation/validation` | file, struct, method, enum, case | 5 |
| `presentation/navigation` | file, enum, struct, function, case | 5 |
| `presentation/dependencies` | file, struct, property | 3 |
| `presentation/previews` | file (header only) | 1 |
| `presentation/constants` | file, enum, static let | 3 |
| `resources/strings` | — (JSON catalog) | 0 |
| `resources/assets` | — (JSON asset catalog) | 0 |
| `resources/privacy_manifest` | file | 1 |
| **presentation + resources subtotal** | | **45** |
| `core/_template/designsystem/theme` | file, struct, view, property, static let | 5 |
| `core/_template/designsystem/components` | file, view, struct, property | 4 |
| `core/_template/designsystem/icons` | file, enum, static let | 3 |
| `core/_template/common/concurrency` | file, struct, function, property | 4 |
| `core/_template/common/logging` | file, protocol, enum, method, case, static let, property | 7 |
| `core/_template/common/platform` | file, struct, static let | 3 |
| `core/_template/common/capability` | file, enum, struct, method, property | 5 |
| `core/_template/preferences/contracts` | file, protocol, method, struct, enum, case, property | 7 |
| `core/_template/preferences/storage` | file, struct, method, property | 4 |
| `core/_template/preferences/constants` | file, struct, static let | 3 |
| `core/_template/testing/fakes` | file, class, method, property | 4 |
| `core/_template/testing/fixtures` | file, enum, function | 3 |
| `core/_template/testing/rules` | file, struct, function | 3 |
| `core/_template/testing/snapshots` | file, struct, function, method | 4 |
| **core subtotal** | | **59** |
| `composition_root/` | file, struct, class, enum, protocol, method, function, view, scene, command, property, case, static let | 13 |
| **total** | | **117** |

Fallback chain (§6.1): category file → `composition_root/{element}.toml`; `composition_root/` holds every element kind used by the app, so the chain terminates. Test code: the full file header, per `comment-conventions/formatting.toml [test_code]`.

### 7.5 `compliance-test-prompts-for-llm-agent/` (1 file)

`design-rules-compliance-prompts.md`: scan roots for `macos/macos-app/` (`App/`, `Sources/`, `Tests/`, `UITests/`, `Config/`, `Distribution/`, `scripts/`, `Package.swift`, `{Project}.xcodeproj/project.pbxproj`), and the app's rows of `Package.swift`. `ios/swift-sdk/` and `ios/swift-app/` are out of scope and named so. The table `| Rule ID | Description | Compliance Scan Prompt |` has one row per `rule_id` of §7.2 (78 rows) plus four rows that cite `_cross_target` rules the app must honour: `model-opacity` (the `[grep_patterns]` scan over `macos/macos-app/{App,Sources}`, with `agent`/`assistant` exempt), `project-identity` (the exit code of `just rename-check`, the case-insensitive scan of `_cross_target` `project-identity.toml [enforcement]`; a match passes only inside a listed position, and the `CFBundleName` position is cited), `feature-scope` (every phase-1 feature target the product companion names exists, and no phase-2 target is present), and `security-privacy` (the `[play_policy]` scope does not bind the app; the scan covers the `PrivacyInfo.xcprivacy` declarations, the absence of a tracking key, the `NS*UsageDescription` copy, and the two entitlements files). That is 82 rows.

The master prompt points at `.code-generation-config/stack/macos-app/design-rules/`. A "mechanical checks first" paragraph tells the agent to run `just lint` and `just test` (whose `macos` fan-out is `swift-format lint --strict` with the three scripts, then `xcodebuild build` and `xcodebuild test`) and `just check-boundaries` before manual scanning, and to reconcile findings with those results.

### 7.6 Is a shared/_template mirror needed?

**No.** The core side has categories features lack (theme, components, icons, concurrency, logging, platform, capability, the three preferences categories, fakes, fixtures, rules, snapshots); features have six the core side lacks (windows, viewmodels, state, validation, navigation, dependencies). The shared categories are governed by the `features/_template` files with `core_paths`/`core_output_example`. A mirror would add identical files and no information. The three copied core modules are a source copy from `ios/swift-app/`, not a mirror inside this target.

---

## 8. Depth calibration

| Sub-folder | Match these rust-backend files in depth and shape | Section types this target needs that rust-backend lacks |
|---|---|---|
| `folder-structures/` | `folder-structures/domain/models/value_objects.toml`; `folder-structures/dependency_owner.toml` | `[folder_template]`, `source_set`, `[swift]`, `[locales]`, `[sdk]`, `[configurations]`, `[entitlements]`, `[notarization]`, `[mas]`, `[release_gates]` |
| `design-rules/_cross_cutting/` | `layer-dependencies.toml`; `no-inline-literals.toml`; `constants-placement.toml`; `dependencies/external-dependency-wrapping.toml` | `[configurations]`, `[entitlements]`, `[notarization]`, `[sandbox]`, `[file_access]`, `[menu_bar]`, `[login_item]`, `[scene]`, `[commands]`, `[capability]`, `[tcc]`, `[review]`, `[release_gates]`, `[enforcement_mapping]` |
| `design-rules/{layer}/` | `_presentation_layer_rules.toml`; `domain/models/value_objects.toml`; `presentation/requests.toml` | `[window_chrome]`, `[restoration]`, `[preview_matrix]`, `[shortcut_table]`, `[capability_rules]`, `[test_expectations]` |
| `code-structures/swift/` | `rust/modules/_template/application/orchestration/services.toml`; `rust/modules/_template/presentation/endpoints/controllers.toml`; `rust/shared/_template/dependency_owner/tier1_facade.toml` | `[attributes]`, `[parameters]` for views, `[window]` for the Route, `[commands]`, `[scene_body]`, `[swift_dependencies]`, `[plist]`, `[entitlements]`, `[xcconfig]`, `[preview_functions]` |
| `comment-structures/` | `modules/_template/domain/errors/enum.toml`; `modules/_template/application/orchestration/services/method.toml`; `composition_root/module.toml`; `modules/_template/domain/constants/inline-constant.toml` | `view.toml` (`State`, `Body`, `Accessibility`, `Strings & Tokens`, `Previews`); `scene.toml` (`Scene`, `Windows`, `Commands`, `Restoration`, `State`); `command.toml` (`Commands`, `Shortcuts`, `Menu Placement`, `Validation`); `windows` (`Window Chrome`, `Toolbar`, `Size`, `Focus`, `Restoration`) |
| `compliance-test-prompts-for-llm-agent/` | `design-rules-compliance-prompts.md` | rows for the entitlement and plist files, the two distribution configurations, the menu bar and login item, and the four `_cross_target` citation rows |

**Word minimums (per-section inheritance, not global numbers).** Each element template copies the per-section `validation` values of the rust-backend template its category maps to, section by section, and states the unit: `min_length:N` for `Purpose`, `Description` and other prose sections counts words; `static-let.toml [validation] min_length_per_line = 30` counts characters; inline docs (`property`, `case`) are at least 10 words within one DocC line that wraps onto a second at most. Analogue pairs are swift-app's, unchanged. Minima for the sections that have no rust analogue:

| New section | Minimum | Unit |
|---|---|---|
| `Scene`, `Window Chrome`, `Toolbar`, `Restoration` | 25 | words |
| `Commands`, `Shortcuts`, `Menu Placement`, `Validation` (command) | one entry per command/key; 10 | words per entry |
| `Capabilities`, `Build Flag`, `TCC`, `Fallback`, `Never` | 20 | words |
| `Configurations`, `Entitlements`, `Notarization`, `MAS`, `Release Gates` | one entry per configuration/key; 12 | words per entry |
| `File Access`, `Bookmark Lifetime`, `Atomic Write` | 20 | words |
| `Presence`, `Login Item` | 20 | words |
| `Window Content`, `Accessibility`, `Strings & Tokens` | 25 | words |
| `Previews`, `Preview Matrix` | one entry per state; 8 | words per entry |

**Preview and snapshot matrix.** Every Screen and component is previewed and snapshotted at light/dark × the source and a translated locale × regular/small control size × 1280×800 and 1024×768. The matrix is the `#Preview` set and the snapshot inputs; a state not in the matrix is not a shipped state.

**Performance budgets and the baseline-profile analogue.** macOS has no baseline profile. The analogue is an `XCTest` performance test with a metric and a maximum standard deviation, recorded on the reference Mac at release and committed to `{Project}.xctestplan` (mirrors S-13's iOS decision). Proposed budgets, `[confirm] (S-26)` because the numbers are not in the ledger: cold start to first interactive window ≤ 1.0 s on a 2020 MacBook Air (M1, 8 GB); resident memory ≤ 250 MB with a 1,000-loan list; download ≤ 40 MB; main-thread hitch ≤ 100 ms on the loans list; a resize of the main window holds 60 fps. The reference devices are the M1 MacBook Air and a 2018 Intel Mac mini, so the universal build is measured on both. In CI the tests run in the plan and upload their result; they fail the plan only by crashing or timing out. At release the budgets are checked on the reference Mac, where the baseline is recorded. Apple's own field metrics (App Store Connect, MetricKit) are release gates; the app ships no analytics SDK (D14).

---

## 9. Boundary obligations (from `stack/_cross_target/`)

The 20 file verdicts below are the proposal for onboarding step 4. `S-19` names the target, and S-22 (written in A3) names the four safety-critical exclusions and their full scope, so check 10 accepts them.

| # | File (`rule_id`) | Verdict | One-line reason |
|---|---|---|---|
| 1 | `_cross_target_rules.toml` (`cross-target-rules`) | **binds** | The target joins only through `[onboarding]` (S-16) |
| 2 | `organization/monorepo-layout.toml` (`monorepo-layout`) | **binds** | It adds `macos/`, one edge and the forbidden-edge prose (§9a) |
| 3 | `organization/contracts-workspace.toml` (`contracts-workspace`) | **binds** | It consumes the contract through `{Project}Sdk` and must not import or copy a contract type |
| 4 | `organization/cross-workspace-owners.toml` (`cross-workspace-owners`) | **binds** | The client bans and the ownership rule reach `macos/`; two inner scopes exclude it |
| 5 | `organization/generated-artefacts.toml` (`generated-artefacts`) | **binds** | It consumes the built XCFramework and generated SDK, and generates nothing |
| 6 | `naming/project-identity.toml` (`project-identity`) | **binds** | `{bundle_id}`, the module names and the `CFBundleName` position |
| 7 | `naming/naming-translation.toml` (`naming-translation`) | **binds** | It uses the Swift naming column |
| 8 | `principles/principle-matrix.toml` (`principle-matrix`) | **binds** | Every P1–P13 row reaches the app's layers, composition root and comments |
| 9 | `contracts/wire-contract.toml` (`wire-contract`) | **binds** | It consumes the wire contract through the SDK and speaks none of it |
| 10 | `contracts/model-opacity.toml` (`model-opacity`) | **binds** | No provider, model or prompt word may appear in code or copy |
| 11 | `contracts/uniffi-contract.toml` (`uniffi-contract`) | **excludes** | Only `ios/swift-sdk/` sees generated Swift; the app sees the `{Project}Sdk` product (S-3, §9.2.3) |
| 12 | `contracts/c-abi-contract.toml` (`c-abi-contract`) | **excludes** | The app binds through UniFFI and never names the C header (`_cross_target` D19, L-77) |
| 13 | `contracts/versioning-compatibility.toml` (`versioning-compatibility`) | **binds** | It renders `APP_UPDATE_REQUIRED` and `SDK_API_MISMATCH`; it hosts no seam |
| 14 | `contracts/shared-vocabularies.toml` (`shared-vocabularies`) | **binds** | It imports the kernel types and mirrors none |
| 15 | `contracts/error-code-registry.toml` (`error-code-registry`) | **binds** | It renders registry codes and declares no `ERR_*` constant |
| 16 | `security/security-privacy.toml` (`security-privacy`) | **binds** | The client-secret ban, the encrypted store rule and the two pattern scans reach `macos/`; `[play_policy]` excludes it |
| 17 | `security/redaction.toml` (`redaction`) | **binds** | It redacts what it logs or exports; it holds no redaction point |
| 18 | `observability/observability-correlation.toml` (`observability-correlation`) | **binds** | It logs the allow-list and shows the correlation id as the reference |
| 19 | `comments/cross-language-comments.toml` (`cross-language-comments`) | **binds** | Every hand-written file carries the Swift comment structure |
| 20 | `product/feature-scope.toml` (`feature-scope`) | **binds** | It builds only the phase-1 features the product companion names |

### 9.1 Inner scopes

| File | Table | Verdict | One-line reason |
|---|---|---|---|
| `monorepo-layout` | `[android_build]` | **excludes** | `macos/` builds with SwiftPM and Xcode, never with the Gradle build (§2.1) |
| `cross-workspace-owners` | `[banned.rust_workspaces]` | **excludes** | No `Cargo.toml` under `macos/`; **S-22**; mirroring S-7 |
| `cross-workspace-owners` | `[banned.model_provider]` | **binds** | No model-provider SDK or call; the core is the only caller |
| `cross-workspace-owners` | `[banned.any_client]` | **binds** | No ads, push, analytics, crash-reporting or payment SDK in the app |
| `cross-workspace-owners` | `[banned.single_client_path]` | **binds** | No HTTP, WebSocket or gRPC client; the SDK is the one path (L-07) |
| `cross-workspace-owners` | `[banned.android_manifests]` | **excludes** | No `AndroidManifest.xml` in `macos/`; **S-22**; mirroring S-7 |
| `model-opacity` | `[grep_patterns]` | **binds** | The provider and model word scan covers the app's roots |
| `security-privacy` | `[play_policy]` | **excludes** | No Android manifest or Play surface on macOS; **S-22** |
| `redaction` | `[redaction_points]` | **excludes** | The two points are the SDK and the backend; the app holds none; **S-22** |
| `principle-matrix` | `[[principles]]` P1 | **binds** | Layers point inward, enforced by SwiftPM and the architecture tests |
| `principle-matrix` | `[[principles]]` P2 | **binds** | Every framework has one owner; no third-party package |
| `principle-matrix` | `[[principles]]` P3 | **binds** | No inline literals; catalogs, tokens and constants |
| `principle-matrix` | `[[principles]]` P4 | **binds** | Kernel types stay typed; primitives only at the display edge |
| `principle-matrix` | `[[principles]]` P5 | **binds** | One error vocabulary: `SdkError` with kernel codes |
| `principle-matrix` | `[[principles]]` P6 | **binds** | Constants live with their widest consumer |
| `principle-matrix` | `[[principles]]` P7 | **binds** | Swift naming and one primary type per file |
| `principle-matrix` | `[[principles]]` P8 | **binds** | The stakeholder block on every element |
| `principle-matrix` | `[[principles]]` P9 | **binds** | `AppShell` wires only; no business logic |
| `principle-matrix` | `[[principles]]` P10 | **binds** | Typed input is validated at the edge; the SDK owns business validation |
| `principle-matrix` | `[[principles]]` P11 | **binds** | Features never import features; callbacks wire cross-feature moves |
| `principle-matrix` | `[[principles]]` P12 | **binds** | No speculative feature, no single-implementation interface |
| `principle-matrix` | `[[principles]]` P13 | **binds** | One representation per shared value, imported from the kernel |

No new `[[seams]]` row is needed. The UniFFI seam's version (`sdk_api_version()`) is unchanged; the app is not a host and adds no seam. `[hosts.swift-sdk]` gains the macOS platform facts (§9a), not a new host.

### 9.2 The contract with swift-sdk

swift-sdk revision 2 is the source; this target reads its names and assumes nothing. A change to one of them is a change to `swift-sdk.md` first, then to §3.2 here. A feature or a core target that needs the SDK declares one product, `{Project}Sdk`; `{Project}CoreCommon` declares only the kernel. The app sees the kernel, the common api and the module api products through the façade's re-export.

| Product | Role | What the app may do with it |
|---|---|---|
| `{Project}Sdk` | The façade and the one product a feature or a core target that needs the SDK declares; `initialize`, `state`, `version`, `capabilities`, the surface accessors | Import it; call `{Project}Sdk` only from `{Project}AppShell`; obtain the surfaces there |
| `{Project}SdkKernel` | The shared vocabulary: `Money`, `CurrencyCode`, `Timestamp`, `DurationMillis`, `LanguageTag`, `PhoneNumber`, `ErrorCode`/`ErrorCodes`, the ids, the status/kind/decision enums, `SharingPurpose`, `Capability`, `SdkResult`, `Clock`, `LogField`, `KernelConstants` | Import it anywhere; declare it directly only in `{Project}CoreCommon` and `{Project}CoreTesting` |
| `{Project}Sdk{Module}Api` | The module surfaces and public models | Only through `{Project}Sdk`'s re-export; surfaces as `init` parameter types |
| `{Project}SdkCommonApi` | `SdkError`, `SdkConfig`, `SdkState`, `SdkVersion`, `CheckoutHandoff` | Import it where an `SdkError` or a hand-off type is named |
| `{Project}SdkTesting` | Contract fakes | Not declared by the app |
| `{Project}SdkTestingSurfaces` | One `Fake{Surface}` per public surface | Declared only by `{Project}CoreTesting` |

The binary target `{Project}Core` and the generated bindings are inside swift-sdk's package; no app target names them. The Swift spelling of every member is swift-sdk §4.4/§4.5: `async throws` at the surface, `AsyncSequence` for streams, `SdkError` with `code` and `retryable`, an `unknown` case on every wire enum. The capability refusal is the one mechanism of S-5: a surface member whose capability does not exist throws `SdkError.capabilityUnsupported`, and the app hides the entry point through `AppCapability`; the app never forks on the platform.

---

## 9a. Change requests for onboarding steps 3 to 6

The rows below were change requests; the branch applies those that do not wait for activation. Each row names the file and line it was written against, or the table to add; the named table or key is authoritative where one is given. The order follows `_cross_target_rules.toml [onboarding]` (lines 212-222): step 3 (registry, tree, edges, recipes, CI), step 4 (verdicts), step 5 (coverage), step 6 (seam host).

### 9a.1 Step 3: registry, tree, edges

| File:line | Change |
|---|---|
| `_cross_target/folder-structures/repo.toml:145` | `[targets.swift-sdk] builds` is `["ios", "macos"]` (S-19); the root and the edge stay `["rust-sdk"]`. The widening, the `[justfile_recipes.fan_out.macos]` table and the `[ci.jobs.macos]` job landed with `macos-app`'s activation (the folder was generated on 5th-Nov-2026), with `macos` added to `[justfile_recipes.common].test` (CD-3) |
| `_cross_target/folder-structures/repo.toml:160-163` (after the `[targets.swift-app]` block) | add the row below |
| `_cross_target/folder-structures/repo.toml:176-193` | add `"macos/"` to `[tree] root_entries` |
| `_cross_target/folder-structures/repo.toml:215` | add the `[tree.entries]` line: `"macos/" = "macos-app (macos/macos-app/, one SwiftPM package, one Xcode project and workspace, S-19; status active)"` |
| `_cross_target/design-rules/organization/monorepo-layout.toml:153-154` | add `macos-app = ["swift-sdk"]` |
| `_cross_target/design-rules/organization/monorepo-layout.toml:191` | add `macos_source_edges`: `macos/` -> `sdk/`, `backend/`, `contracts/`, `c/`, `workers/`, `web/`, `graphics/`, `android/` and `ios/swift-app/` is forbidden as a source, path or manifest edge; `ios/swift-app/` -> `macos/` likewise; `macos/` -> `ios/swift-sdk/` is allowed only as the local SwiftPM package path for the `{Project}Sdk` product; the app never names the XCFramework, the C header or a generated binding |
| `_cross_target/design-rules/organization/monorepo-layout.toml:47` | the `single_client_path` invariant names the Kotlin path and `rust-sdk`; add the Swift path (`swift-sdk`, `swift-app`, `macos-app`) and keep `rust-sdk` as the one device-side client |
| `_cross_target/design-rules/contracts/wire-contract.toml:60` | the `[clients]` statement names `swift-app and c-lib`; add `macos-app` (it is not a client and gets no `[clients]` entry) |
| `_cross_target/design-rules/security/security-privacy.toml:50` | `client_roots` gains `"macos/"` (the app holds no provider key; the SDK holds the database key) |

The row:

```toml
[targets.macos-app]
# The native SwiftUI macOS app (S-19; macos-app.md revision 2, 4th-Nov-2026): one SwiftPM package,
# one Xcode project and workspace at macos/macos-app/, a separate root that depends on swift-sdk's
# {Project}Sdk product by local package path. It reaches the backend only through the SDK (single
# client path, L-07) and ships Developer ID first, with a sandboxed MAS configuration designed in.
# status = "active": stack/macos-app/ was generated on 5th-Nov-2026 (S-16).
roots = ["macos/macos-app/"]
languages = ["swift"]
builds = ["macos"]
status = "active"
mirror = false
```

`[tree.entries]` also needs a `"macos/"` line; the registry root check reads it. No `[tree.reserved]` entry: `macos/` is a root entry from the first commit.

### 9a.2 Step 4: the verdicts in the 20 files

Add `"macos-app"` to `binds` at these lines (file-level):

`_cross_target_rules.toml:17`, `monorepo-layout.toml:18`, `contracts-workspace.toml:17`, `cross-workspace-owners.toml:19`, `generated-artefacts.toml:18`, `project-identity.toml:17`, `naming-translation.toml:18`, `principle-matrix.toml:17`, `wire-contract.toml:20`, `model-opacity.toml:18`, `versioning-compatibility.toml:14`, `shared-vocabularies.toml:18`, `error-code-registry.toml:17`, `security-privacy.toml:15`, `redaction.toml:14`, `observability-correlation.toml:14`, `cross-language-comments.toml:14`, `feature-scope.toml:14`.

Add `macos-app = "<reason>"` to `[metadata.excludes]` at:

| File:line | Reason text |
|---|---|
| `uniffi-contract.toml:21` | `S-19, §9.2.3: only ios/swift-sdk/ sees the generated Swift and the C module; the app depends on the {Project}Sdk product` |
| `c-abi-contract.toml:19` | "S-19, §9.2.4, `_cross_target` D19, L-77: the app never depends on an sdk/ artefact or the C header; it sees swift-sdk's Swift API only" |

Add to the inner scopes:

| File:line | Table | Change |
|---|---|---|
| `monorepo-layout.toml:227` | `[android_build.excludes]` | `macos-app` joins `excludes`, reason `§2.1: macos/ builds with SwiftPM and Xcode, never with the Gradle build` |
| `cross-workspace-owners.toml:132` | `[banned.rust_workspaces.excludes]` | `macos-app` joins `excludes`, reason `S-22; L-110: macos/ has no Cargo.toml; it binds the core through the SwiftPM SDK` |
| `cross-workspace-owners.toml:141` | `[banned.model_provider]` | `macos-app` joins `binds` (it calls no model provider) |
| `cross-workspace-owners.toml:163` | `[banned.any_client]` | `macos-app` joins `binds` (no ads, push, analytics, crash-reporting or payment SDK) |
| `cross-workspace-owners.toml:177` | `[banned.single_client_path]` | `macos-app` joins `binds` (no HTTP, WebSocket or gRPC client; L-07) |
| `cross-workspace-owners.toml:208` | `[banned.android_manifests.excludes]` | `macos-app` joins `excludes`, reason `S-22; L-110: macos/ has no AndroidManifest.xml` |
| `model-opacity.toml:102` | `[grep_patterns]` | `macos-app` joins `binds` (its roots are scanned) |
| `security-privacy.toml:114` | `[play_policy.excludes]` | `macos-app` joins `excludes`, reason `S-22; §1.3: no Android manifest or Play surface on macOS` |
| `redaction.toml:78` | `[redaction_points.excludes]` | add an `excludes` entry for `macos-app`: `S-22; §9.2.6: the two points are the SDK and the backend; the app redacts what it logs or exports and holds no point` |
| `principle-matrix.toml:45,53,61,69,77,85,93,101,109,117,125,133,141` | `[[principles]]` P1-P13 | `macos-app` joins each row's `binds`; it is a client app with a composition root and modules, so P9 and P11 bind it too |

**S-22 (written in A3, after S-21), mirroring S-7:**

> **S-22:** the safety-critical exclusions for `macos-app` are `security-privacy:play_policy`, `redaction:redaction_points`, `cross-workspace-owners:banned.rust_workspaces` and `cross-workspace-owners:banned.android_manifests`. The app has no Android manifest or Play surface, no Cargo workspace, and no redaction point of its own; it redacts what it logs or exports, and the SDK owns both redaction points. `S-19` names the target; this row names the scopes, as L-110 requires.

S-22 is written; check 10 accepts the four inner-scope exclusions.

**Step 5 (coverage).** No new cell is owed. `macos-app`'s only language is `swift`, and every `[coverage]` table of every rule that binds it already has a `swift` cell, with a `swift` projection where the table declares projections. Adding `macos-app` to `binds` makes the checker read that cell for this target. The two comment-structure target lists are the only lists that grow: `_element_map`'s `languages` note and `_rendering`'s `[languages.swift] targets`.

### 9a.3 Step 6 and the deferred swift-sdk widening

The swift-sdk widening waits for `macos-app`'s activation: `[targets.swift-sdk] builds` stays `["ios"]`, no `fan_out.macos` or `ci.jobs.macos` lands in A3, `swiftpm-package.toml:106` is untouched, and the `.macOS(.v14)` platform rows in the swift-sdk rules stay unchanged. The rows below record the change request that lands then.

No new `[[seams]]` row. The UniFFI seam version is unchanged; the app is not a host. `[hosts.swift-sdk]` gains the macOS platform facts; `[hosts.macos-app]` is not created, because the app hosts no UniFFI.

| File:line | Change |
|---|---|
| `_cross_target/design-rules/contracts/uniffi-contract.toml [hosts.swift-sdk] xcframework` | the `xcframework` key names the three slices and five triples: `ios-arm64`, `ios-arm64_x86_64-simulator`, `macos-arm64_x86_64`; `aarch64-apple-darwin` and `x86_64-apple-darwin` join the three iOS triples; the macOS slice is `macos-arm64_x86_64` [confirm] (S-26), verified by the first `xcodebuild -create-xcframework` run **At `macos-app`'s activation, with the swift-sdk widening (A3 deferred it).** |
| `uniffi-contract.toml` after `:111` | add `platforms = "iOS 17 and macOS 14; the generated Swift is platform-neutral; one {Project}Core.xcframework carries the three slices; the app is not a host"` **At `macos-app`'s activation, with the swift-sdk widening (A3 deferred it).** |
| `_cross_target/folder-structures/generated/artefacts.toml [ios]` | `[ios]` gains `min_macos = "14.0"`, `macos_framework_slice = "macos-arm64_x86_64"  # [confirm] (S-26)`, `macos_rust_targets = ["aarch64-apple-darwin", "x86_64-apple-darwin"]`; `framework_slices` gains the macOS slice; `rust_targets` gains the two darwin triples; `committed_generated_files` stays 34 (the Swift bindings are platform-neutral) **At `macos-app`'s activation, with the swift-sdk widening (A3 deferred it).** |
| `artefacts.toml` after `[ios]` | add `[macos]` for the app (`min_macos` repeats `[ios] min_macos` so the app's build logic reads one table; `check_config.py` can compare them): `min_macos = "14.0"`, `xcode = "26.1.1"`, `swift_tools_version = "6.2"`, `architectures = ["arm64", "x86_64"]`, `configurations = ["Debug", "Release-DeveloperID", "Release-MAS"]`, `entitlements = ["App/{Project}-DeveloperID.entitlements", "App/{Project}-MAS.entitlements"]`, `distribution = ["developer-id", "mas"]`, `notarization = "notarytool + stapler, Developer ID only"`, `updates = "none"`, `release_artefacts = ["{Project}.app", "{Project}.zip", "{Project}.xcarchive"]` |
| `swift-sdk/design-rules/_cross_cutting/build/swiftpm-package.toml:104` | the minimum becomes `.iOS(.v17)` and `.macOS(.v14)` |
| `swiftpm-package.toml:106` | rewrite to: `only = "iOS 17 and macOS 14 in one package; Catalyst and visionOS still need their own target registry row and blueprint, and watchOS is stack/watchos-app/, which links no SDK product; a newer API is @available(iOS 18, macOS 15, *) with a fallback"` |
| `swiftpm-package.toml:82` | the settings sentence names both floors |
| `swiftpm-package.toml:196` | `one package keeps one tools version, one platform set and one graph for the checker` |
| `swiftpm-package.toml:228` | the `platforms:` example becomes `platforms: [.iOS(.v17), .macOS(.v14)]` |
| `swift-sdk/design-rules/_cross_cutting/build/xcframework.toml:58-60` | the slices sentence names the three slices and the two darwin triples |
| `xcframework.toml:72` | add step 2b: `lipo -create` the two darwin archives into one `macos-arm64_x86_64` archive |
| `xcframework.toml:84-86` | add `macos_slice`; the `device_slice` and `simulator_slice` keep their names |
| `xcframework.toml:120` | the verification lists the three slices |
| `xcframework.toml:136` | the slices key names the three; a Catalyst/visionOS slice stays a later question |
| `xcframework.toml:172` | the worked example lists the three slices |
| `swift-sdk/code-structures/swift/build/package_manifest.toml:73`, `:134` | the example and the platform key become `[.iOS(.v17), .macOS(.v14)]` |
| `package_manifest.toml:195-196` | the edge case becomes: `the platform floors are .iOS(.v17) and .macOS(.v14); macOS is the second host the package tests, and a third platform needs its own registry row` |
| `package_manifest.toml:475` | the complete example's `platforms:` line |
| `_blueprints/swift-sdk.md:595` | decision 22 adds macOS 14.0 and the `#if os(macOS)` adapter rule |
| `_blueprints/swift-sdk.md:609` | the slice decision names the third slice |
| `_blueprints/swift-sdk.md:618` | `a Mac app` leaves the out-of-scope list; the entry becomes `macos-app`'s, while Catalyst, visionOS, watchOS, tvOS and App Clips stay out |
| `_blueprints/swift-sdk.md:555` | the `build-sdk-ios` recipe gains the two darwin triples and the third `-library`; `test-sdk-macos` is committed |
| `swift-sdk/design-rules/_cross_cutting/platform/capabilities-and-permissions.toml:71`, `:81`, `:91`, `:107`, `:129` | `[capability_set]`, `[permissions]`, `[permission_kinds]`, `[probes]` and `[access_table]` gain the macOS rows: `accessibility`, `screenRecording` and `automation`; the probes read `AXIsProcessTrusted`, `CGPreflightScreenCaptureAccess`/`CGRequestScreenCaptureAccess` and the Apple Events TCC prompt; no `NS*UsageDescription` for Accessibility or Screen Recording, `NSAppleEventsUsageDescription` for Automation; iOS keeps `.unsupported`; update `declared_note` at `:95` from "five" to "seven" (the five existing plus `screenRecording` and `automation`) |
| `sdk/rust-toolchain.toml:4-9` | add `aarch64-apple-darwin` and `x86_64-apple-darwin` to the target list |
| `ios/swift-sdk/Package.swift:41` | `platforms: [.iOS(.v17), .macOS(.v14)]`; the platform adapters wrap UIKit/`AVAudioApplication` in `#if os(iOS)` and add the macOS branch; `SdkConfig`/`CapabilityProbe` gain the macOS rows |
| `ios/swift-sdk/Sources/{Project}SdkSharedCoreInfrastructure/UniffiKioskControllerAdapter.swift` (renamed from `UniffiDeviceControllerAdapter.swift` in swift-sdk, not the app) | the macOS branch implements the `KioskController` protocol with Accessibility, ScreenCaptureKit and `CGEvent`, behind `CapabilityProbe`; the iOS branch keeps `.unsupported` |

`ios/swift-sdk/Package.swift` and its sources are swift-sdk's; the two `#if os(macOS)` rows above are the minimum the app needs, and they are a change request to swift-sdk, not a change here.

### 9a.4 Recipes, CI jobs and artefact tables

| File:line | Change |
|---|---|
| `_cross_target/folder-structures/repo.toml:382` | add `[justfile_recipes.fan_out.macos]` after the `ios` table, in the same commit as the `builds` widening and the CI job (CD-3): contributors `["swift-sdk", "macos-app"]`; `lint` runs the SDK's `swift-format` and boundary script and the app's three scripts; `test` runs `test-sdk-macos` then `test-macos`; `fmt` runs both formatters |
| `repo.toml:290` | add `macos` to the `[justfile_recipes.common].test` fan-out list, in the same commit (CD-3) |
| `repo.toml:385` | the recipes list gains `build-macos`, `test-macos`, `test-sdk-macos`, `release-macos-devid`, `release-macos-mas` |
| `repo.toml` after `:501` | add `[justfile_recipes.by_workspace.build-macos]`, `[justfile_recipes.by_workspace.test-macos]`, `[justfile_recipes.by_workspace.test-sdk-macos]`, `[justfile_recipes.by_workspace.release-macos-devid]`, `[justfile_recipes.by_workspace.release-macos-mas]` (§2.10) |
| `repo.toml` after `:581` | add `[ci.jobs.macos]`, in the same commit as the widening and the fan-out table (CD-3): `fan_out = "macos"`, `runs = ["lint", "test"]`, `runner = "macos-26"`, `before = ["sudo xcode-select -s /Applications/Xcode_26.app", "just build-sdk-ios", "just build-macos"]` |
| `repo.toml` after `[ci.jobs.macos]` | add `[ci.jobs.release-macos]`: tag-triggered and protected; `release-macos-devid` on every release tag, `release-macos-mas` on a manual dispatch; the MAS leg does not notarize |
| `repo.toml:385` and the missing `[justfile_recipes.by_workspace.build-sdk-ios]` table | add the table the generated `Justfile:127-137` already carries, extended with the two darwin triples and the third `-library`; the recipe name stays `build-sdk-ios` (historical), a rename to `build-sdk-apple` is §11 |
| `Justfile:31-35` and `:53-56` | the `test` and `lint` fan-out blocks gain the `macos` build's lines (`just test-macos` and the SDK/app `swift-format` and boundary checks); the test block ends at `:35`, the lint block at `:56` |
| `Justfile:127-137` | the recipe gains `MACOSX_DEPLOYMENT_TARGET=14.0`, the two darwin `cargo build` lines, the `lipo` for the macOS archive and the third `-library` in `xcodebuild -create-xcframework` |
| `.gitignore:33-44` | add `macos/macos-app/build/`, `macos/macos-app/DerivedData/`, `macos/macos-app/**/xcuserdata/`, `macos/macos-app/*.xcresult`, `macos/macos-app/Distribution/**/*.xcarchive`; the SDK's `Artifacts/` pattern already covers the framework |
| `scripts/check_boundaries.sh:438-459` | teach the checker the `macos-app` row and the `macos-app -> swift-sdk` edge; call `macos/macos-app/scripts/check-boundaries.sh`; fail `macos/` -> `sdk/`, `backend/`, `contracts/`, `c/`, `workers/`, `web/`, `android/`, `graphics/`, `ios/swift-app/` |
| `CLAUDE.md:20-28`, `:27`, `:49` | add `macos/` to the repo map, change the queued-target list when `macos-app` is generated, and add the `macos` recipes to the entry points. `:49` already lists the per-workspace recipes; do not change it to `:51`. `REASONIX.md` is the other agent's file and is not touched |

### 9a.5 Other blueprints and rules that must change

| File:line | Change |
|---|---|
| `_blueprints/swift-app.md:1011` | remove `watchOS` from the out-of-scope list and add `macOS is macos-app; this target stays iPhone-only`; keep iPad, Catalyst, visionOS and tvOS out |
| `_blueprints/swift-app.md:1021` | `the two apps share the SDK` becomes `the Apple apps share the SDK` |
| `_blueprints/swift-app.md:1022` | remove the watch clause; CarPlay and the reporting extensions stay out, and the watchOS companion is `watchos-app`'s (S-20) |
| `_cross_target/design-rules/naming/project-identity.toml [invariant] user_facing`, `[tokens.display_name] used_in`, `[never_hard_code] user_facing_name` and `[enforcement] positions` position 9 | position (9) becomes `the app_name string resource on Android, the extension manifest name/short_name and the store listing title in the browser extension, and the CFBundleDisplayName (and CFBundleName on macOS) values in the app's Info.plist`; `[invariant] user_facing` and position 9 say `the one place per platform: app_name on Android, CFBundleDisplayName (and CFBundleName on macOS) on Apple platforms, and the extension manifest name on the browser extension`; `[tokens.display_name] used_in` and `[never_hard_code] user_facing_name` carry the same wording; the `[enforcement]` quick_check counts "fifteen" positions; the app menu reads the display name from the bundle, and `{Project}` is still never user-facing |
| `_cross_target/comment-structures/_element_map.toml:7`, `:17` | the header comment and the `languages` prose name `macos-app`, `watchos-app` and `wear-app` beside the existing targets; the header's Kotlin-target list is updated in the same pass |
| `_cross_target/comment-structures/_element_map.toml [element_map.view]` (`:122`) and `[element_map.language_only]` (`:162`) | the two Swift cells say `view.toml (every SwiftUI target: swift-app, macos-app and watchos-app)`; the two new `scene`/`command` rows are added with `source_element = "none"`, `none` for every other language, and the Swift `scene.toml`/`command.toml` for macos-app (swift-app carries neither) |
| `_cross_target/comment-structures/_rendering.toml:88` | `[languages.swift] targets` becomes `["swift-sdk", "swift-app", "macos-app", "watchos-app"]` |
| `_blueprints/_cross_target.md:335`, `:452`, `:456-475`, `:478-492` | `:335` "all eleven" becomes "all sixteen"; `:452` becomes "all sixteen / the fifteen non-worker / the eleven active plus the five later" and adds the five ids (`browser-extension`, `desktop`, `macos-app`, `watchos-app`, `wear-app`); the 20 file rows at `:456-475` and the inner-scope rows at `:478-492` gain the five verdicts. `status = "later"` does not change the id count |
| `GENERATION.md:48`, `:52-70` (table `:56-65`) | add the five rows when the folders are generated: `stack/browser-extension/` 20 / 40 / 30 / 55 / 1 = 146; `stack/desktop/` 14 / 45 / 26 / 39 / 1 = 125; `stack/macos-app/` 41 / 79 / 49 / 117 / 1 = 287; `stack/watchos-app/` 27 / 67 / 33 / 57 / 1 = 185; `stack/wear-app/` 31 / 62 / 34 / 83 / 1 = 211. The `macos-app` row has 78 `rule_id`s and 82 compliance rows |
| `_report.md:30-33` | update the size and the counts after the rows land: 1,191 lines, 19,441 words and 154,199 bytes; 287 files, 78 `rule_id`s and 82 compliance rows; 287 vs swift-app's 291 (0.99×) |
| `DECISIONS.md:256` | S-22 is written (the safety-critical row above) |

**What must not change.** The 686-file verdict sweep is not run: check 10 reads only the 20 files under `stack/_cross_target/design-rules/` (`GENERATION.md` §7 check 10, `check_config.py:1804`, S-16). swift-sdk's and swift-app's own design-rules files keep the id lists they were generated with; only the text edits above touch them. `wire-contract.toml [clients]` gains no `macos-app` entry: the app is not a client. `swift-app`'s `swift-package-conventions.toml:58` is not changed: it governs swift-app's own package, which stays iOS-only; the macOS package is this target's, and the SDK package gets both floors. This is the one place this blueprint does not follow the macOS memo (§5.4), which listed that line as changing; the memo's sentence is scoped to `swift-app`, not to the stack.

---

## 10. Decisions and assumptions

Every decision below is this target's own unless it cites a ledger row. A decided row carries no marker; a `[confirm]` marker left here is a confirm-later value and cites its `S-n`; a deferred row names when it is decided.

| # | Decision | Reason |
|---|---|---|
| D1 | One SwiftPM package (`macos/macos-app/Package.swift`), one target and product per module, one Xcode project and one workspace; no `Package.swift` per feature | Modules stay modules, the platform and Swift settings are written once, and there is one graph for the checker; the fallback is one package per module |
| D2 | One target per feature holding a single `Presentation` layer; the three neutral core modules are copied, not shared (S-19) | A target per layer per feature would multiply targets without a benefit; the copy keeps this target's rules verifiable and avoids a shared-package release train |
| D3 | Constructor injection with one `AppDependencies` value and per-feature `{Feature}Dependencies`; no container, service locator or property-wrapper injection | The graph is small, static and built once |
| D4 | `{Project}Sdk` surfaces are injected into view models and called directly; no repository, use-case or data tier; `{Project}Sdk` is touched only in `AppShell` | The SDK is the app's application layer, first-party and stability-bound |
| D5 | No mirror vocabulary and no mirror read models; kernel types from `{Project}SdkKernel`, public models from `{Project}Sdk`; no app-owned surface fake | Two `Money`/`Timestamp` definitions would drift; `CoreTesting` re-exports the SDK's surface fakes |
| D6 | Navigation: `AppRoute` owned by `AppState`; a destination opens a window, a sheet or a panel; the last route is persisted, the window stack is not | Typed destinations, no string routes; a restored window stack would restore a screen whose SDK state is gone |
| D7 | UDF: `@Observable @MainActor` view model, `private(set) var state`, `func onEvent(_:)`, one `AsyncStream<UiEffect>` consumed by the Route's `.task` | The effect stream avoids re-delivery on re-render; the contract is one consumer, `.task`-scoped |
| D8 | The design system is tokens + `EnvironmentValues` + components in `CoreDesignSystem`; macOS control sizes and window chrome are tokens; no raw colour, font size or point outside `Theme/` | The token rule is what `no-inline-literals` needs; the macOS metrics differ from iOS |
| D9 | No baseline-profile analogue: `XCTest` performance tests in `{Project}.xctestplan` with the §8 budgets, plus App Store Connect and MetricKit as release gates | Swift is ahead-of-time compiled; the closest macOS mechanism is a measured test baseline |
| D10 | UI locales: String Catalogs with the shipped locale set (`product/contracts/market.toml`), advertised through `CFBundleLocalizations`; per-app UI language follows the system; `InfoPlist.xcstrings` localises usage descriptions | macOS has no supported API for an app to change its own language at run time; a plist value is localised by its key |
| D11 | `#Preview` under `#if DEBUG` are the snapshot inputs; no screenshot source set | The release binary contains no preview code; SwiftPM has no screenshot source set |
| D12 | Swift Testing for unit, architecture and snapshot assertions; XCTest for XCUITest and the performance metrics; the app's own `SnapshotHarness`; everything runs on macOS through `xcodebuild test` | One test runner per kind, no third-party framework |
| D13 | Fakes, no mocking framework: the SDK's surface fakes re-exported by `CoreTesting`, plus the app's doubles | Fakes exercise the public contract |
| D14 | No third-party package at launch: Apple's frameworks and swift-sdk's products only; no analytics, crash-reporting, ads, attribution or A/B SDK (`_cross_target` D15) | A closed supply chain and a privacy manifest with nothing to declare |
| D15 | AppKit only at the seams of §3.4; `CoreUI` is the AppKit twin; a feature imports SwiftUI only | The UI stays SwiftUI; the AppKit surface is small, owned and testable |
| D16 | Two distribution configurations from day one; Developer ID and notarization ship first; the MAS configuration is sandboxed (S-19) | The sandbox and the two identities are cheaper to design in than to retrofit |
| D17 | Sandbox-capable code from day one: files through `NSOpenPanel`/`NSSavePanel` and security-scoped bookmarks; the Developer ID build opts out only where a capability needs it (S-19) | The same code must work in both configurations |
| D18 | Device control is enabled behind `DEVICE_CONTROL_ENABLED` and `{Project}Sdk.capabilities`; Developer ID only at first; the app shows consent, hides entry points and declares `NSAppleEventsUsageDescription`; the SDK owns Accessibility, ScreenCaptureKit, `CGEvent` and Automation (S-19) | A capability is a product decision and a TCC decision; the app must not grow a second device stack |
| D19 | Presence: Dock app (`LSUIElement = false`, `.regular`), optional `MenuBarExtra` off by default, login item off by default via `SMAppService.mainApp`, no daemon, no menu-bar-only mode (S-19) | A menu bar extra is a convenience; a login item needs consent; a daemon is a second process to review |
| D20 | No updater in v1; the SDK's `APP_UPDATE_REQUIRED` gate is a compatibility gate, not an updater; the action opens the configured download page or MAS listing (S-19) | MAS forbids third-party updaters (2.4.5(vii)); Sparkle is a new dependency row |
| D21 | One main `Window`, `Settings`, optional `MenuBarExtra`; no `WindowGroup`, document scenes, tabs or multi-window at v1 | A single-window app is the smallest complete system; multi-window joins with a product row |
| D22 | `SecureWindow` sets `NSWindow.sharingType = .none` on the sign-off and receipt windows and blurs the app-switcher snapshot; no screenshots of those windows | The macOS form of L-56's secure-screen rule; the window's sharing type is `.none` |
| D23 | No keychain, no `Security`, no `CryptoKit` in the app; the SDK holds the database key and the store | The app holds no secret |
| D24 | Preferences and bookmarks are the only persistence: `UserDefaults` for UI preferences and bookmark `Data`; no agent data, no database | The SDK's store is the one record |
| D25 | Notifications: the SDK posts every local notification; the app owns authorization and tap routing (D34) | The `_cross_target` split on macOS |
| D26 | Errors are the SDK's: `SdkError` with kernel `ErrorCodes`; no app error hierarchy; `ErrorMessageMapper` turns codes into `UiText` | One registry, one spelling |
| D27 | `Logger` port with the closed `AppLogField` set; each case carries its kernel `LogField` key and its text; OSLog in debug, `SDKForwardingLogger` in release | PII is excluded by type, not by regex |
| D28 | The app builds with one project, synchronized folders, four xcconfigs, one scheme and one test plan; no XcodeGen/Tuist, no run-script build phase, no generated source at build time | One build definition, reviewable in a diff |
| D29 | `{display_name}` expands into `CFBundleDisplayName` and, on macOS, `CFBundleName`; every other string that names the product takes `AppInfo.displayName` at run time as a `%@` argument | The app menu reads `CFBundleName` (the position is requested in §9a.5); a product name in a catalog would need a translation per locale |
| D30 | The copied `CoreDesignSystem`, `CoreCommon` and `CorePreferences` are source copies at generation time, then diverge; no shared package, no sync script | S-19; an `apple-ui` target is extracted only when a design change must be made twice |
| D31 | Comments: `//` file header, DocC `///` element docs, no block tags, stakeholder lines last, 100 columns; `scene` and `command` are new elements | DocC's directives would swallow the stakeholder block; a Scene/Commands type needs its own sections |
| D32 | Swift Package and Xcode project are this target's; the SDK package is swift-sdk's; a change reaches the other target only as a change request | One owner per file |

**Decided values (S-19, 4th-Nov-2026):**

| Topic | Decision | Where it lands |
|---|---|---|
| Target shape | New `macos-app`, Swift 6.2 + SwiftUI, AppKit at the seams; no Catalyst, no extended `swift-app`, no pure AppKit | §1, §2.2, §3.4 |
| SDK | Widen the one `swift-sdk` package; `.macOS(.v14)`, the macOS XCFramework slice, `builds = ["ios", "macos"]` | §9a.3 |
| Minimum macOS | 14.0, matching the iOS 17 floor | §2.7 |
| Distribution | Developer ID and notarization first; a sandboxed MAS configuration designed in | §2.8 |
| Sandbox | Sandbox-capable code from day one; files through `NSOpenPanel` and security-scoped bookmarks | §2.8, §4.3 |
| Device control | Accessibility, Screen Recording and Automation behind a capability flag, Developer ID only at first, with a consent screen and an App Review note | §4.3, D18 |
| Presence | Dock app with an optional `MenuBarExtra`; login item off by default; no daemon; no updater | §2.7, D19, D20 |
| Shared UI | Duplicate `CoreDesignSystem`, `CoreCommon` and `CorePreferences` at v1; extract `apple-ui` only when a design change must be made twice | §2.4, D30 |
| Root | `macos/macos-app/`; `ios/` is not renamed to `apple/` | §2.1 |

**Open values (`[confirm]`):**

| Value | Marker | Why it is open |
|---|---|---|
| The performance budgets and the two reference Macs in §8 | `[confirm] (S-26)` | S-19 decides the gate, not the numbers; they are recorded on the reference Mac at the first release |
| The MAS provisioning-profile name and the App Store Connect key id/issuer | `[confirm] (S-26)` | Account values that do not exist until the product's App Store Connect record does |
| The `macos-arm64_x86_64` XCFramework slice name | `[confirm] (S-26)` | The expected `xcodebuild -create-xcframework` output; the first run verifies it and the config follows the tool if it differs |
| The consent screen and App Review note copy | `[confirm] (S-26)` | Product- and counsel-owned text; the mechanism is fixed here |

**Assumptions:** swift-sdk's macOS slice builds from the same Rust core and its generated Swift compiles for macOS 14; the SDK's macOS device controller and `CapabilityProbe` rows land with §9a.3 before the app's device-control feature is enabled; the app's three copied modules are taken from swift-app revision 2 and then diverge; `SMAppService.mainApp` is available to a sandboxed MAS app (a helper would be a new row); the App Store Connect record exists before the MAS configuration is used.

---

## 11. Out of scope and later

- Mac Catalyst, "Designed for iPad", iOS, iPadOS, visionOS, watchOS and tvOS. `macos-app` is native macOS only.
- Shipping the Mac App Store configuration at v1. It is designed and buildable; Developer ID ships first. The MAS listing, review notes, screenshots, pricing and any in-app purchase are release engineering and product work.
- Any updater: Sparkle, an update feed, an auto-download, a silent install. The SDK's `APP_UPDATE_REQUIRED` gate is not an updater.
- A helper, daemon, launch agent, launch daemon, XPC service, login-item helper or background task. `SMAppService.mainApp` is the only login item, and it is off by default.
- App extensions: Share, Finder Sync, Quick Look, Safari, widget, notification service or content extension. A future extension is a new target row and a new blueprint, not a folder here.
- Menu-bar-only mode (`LSUIElement = true`, `.accessory`). A product that wants it needs a row and a separate configuration.
- Multi-window, document-based apps, tabs, window groups, state restoration beyond the one main window.
- Device control on the sandboxed MAS build, and any Accessibility/Screen Recording/Automation on a build that App Review has not accepted. The capability is Developer ID only at first.
- A shared `apple-ui` target or a shared package for the three neutral modules. The extraction happens only when a design change must be made twice (S-19).
- A shared design-token pipeline, a `.docc` catalogue, a doc site, a package registry publication.
- The tag-triggered `[ci.jobs.release-macos]` job: it is added at scaffold time (owner, 9th-Nov-2026), not now; the Developer ID and MAS release recipes are already proposed in §2.10.
- The product's own feature list, screens, signing account values, bundle-id suffix and App Store metadata. Those are product data.
- Renaming `ios/` to `apple/`. The naming debt stays; a rename touches every Swift path for a cosmetic gain (S-19).
- Splitting `build-sdk-ios` into `build-sdk-apple` with a platform argument. The name is historical; the recipe builds all three slices. A split is later work if the extra slice time matters.
- A rename of `artefacts.toml [ios]` to `[apple]`. The table is the Apple-platform table; its key stays for citation stability.

---

## 12. Revision notes

History moved out of the published stack.

### 12.1 What revision 1 changed from the macOS memo

History moved out of the published stack.

### 12.2 Facts to verify at generation time

1. `xcodebuild -create-xcframework` names the macOS library slice `macos-arm64_x86_64`; if it names two slices, the config follows the tool.
2. The pinned Xcode 26.1.1 builds Swift 6.2 and the macOS 14 deployment target for both `arm64` and `x86_64`.
3. `SMAppService.mainApp` registers a sandboxed MAS app without a helper; if it does not, the login item needs a helper target and a new ledger row, and it stays out of v1.
4. swift-sdk's generated Swift and its platform adapters compile for macOS 14 with the same UniFFI release; the first `swift test` on macOS is the proof.
5. The macOS Accessibility and Screen Recording TCC prompts behave as the SDK's `CapabilityProbe` expects on 14.0 and 15.x; the consent screen and the App Review note are checked against the current guidelines.
6. The three copied core modules build on macOS after the AppKit and `NSOpenPanel` additions; the first `xcodebuild build` is the proof.
