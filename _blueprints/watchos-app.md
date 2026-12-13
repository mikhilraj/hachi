# Blueprint: watchos-app (SwiftUI watchOS companion) — revision 3 (4th-Nov-2026)

Stack blueprint. The generated config under `stack/watchos-app/` will be the source of truth for this
target; this file keeps the design rationale. Product sections live in the product layer (the split
step 9 rule: a stack file carries no product's surfaces, labels or feature ids).

Target folder: `.code-generation-config/stack/watchos-app/` (185 files, generated 5th-Nov-2026; `ios/watchos-app/` is not scaffolded yet).
Model to follow: `.code-generation-config/stack/swift-app/` (291 files; `swift-app.md` §7), with `stack/swift-app/design-rules/_cross_cutting/` as the depth reference for every cross-cutting rule.
Shared config: `.code-generation-config/config/{project,mode,developer,reviewer}.toml`.
Arbiter: `stack/_blueprints/_cross_target.md`. Where this blueprint and `_cross_target` disagree, `_cross_target` wins; every deviation this blueprint needs from `_cross_target`, from `swift-app.md` or from the assumed relay contract with `swift-app` is listed once, in §9a, as a change request, and is never applied silently.
Decisions: `.code-generation-config/stack/_blueprints/DECISIONS.md` is the one decisions ledger. This target applies **S-16** (the shared onboarding: the id, the root `ios/watchos-app/`, `status = "active"`, `mirror = false`, the `watchos` build and job) and **S-20** (the companion shape, watchOS 10, Xcode 26.1.1, no Rust, the one JSON relay fixture, phone-owned notifications, snapshot plus `reloadTimelines`, the build-time embed edge and `watchos-app = []`), plus **S-4** (Swift 6 and the Xcode 26 pin), **S-6** (automatic signing from `{PROJECT}_DEVELOPMENT_TEAM`), **S-7** (the precedent for the one new ledger row §9a requests), **S-8** (the workspace rule), **S-13** (the performance-test mechanism) and **L-07** / **L-110**. No value in this blueprint is confirm-later: S-20 decides the target's open questions, and the remaining values are this target's own decisions (§10) or product data read at generation time. No confirm-later marker appears here.

Revision state: revision 3 (4th-Nov-2026). This is the first blueprint for the target. `stack/watchos-app/` was generated on 5th-Nov-2026 (185 files); `ios/watchos-app/` is not scaffolded yet.

Tokens used throughout (never hard-code the name):

| Token | Source | Example / use |
|---|---|---|
| `{project}` | `config/project.toml [project].name` (L-01; the value is product data) | the scheme `{project}-watch` and the bundle-id base |
| `{Project}` | PascalCase of `{project}` (derived; the derivation is defined once in `_cross_target` `design-rules/naming/project-identity.toml [tokens]`) | code identifiers only, never user-facing text: `{Project}WatchShell`, `{Project}WatchRelay`, `{Project}WatchUI` |
| `{PROJECT}` | `[project].env_prefix` | CI environment variables only (`{PROJECT}_XCODE_VERSION`, `{PROJECT}_DEVELOPMENT_TEAM`, `{PROJECT}_MARKETING_VERSION`) |
| `{project_package}` | `[project].kotlin_base_package` (the identity value is product data; the token mechanism is L-01) | read at generation time, never inlined; the source of `{bundle_id}` and nothing else here |
| `{bundle_id}` | the reverse-DNS root of `{project_package}` (defined once in `project-identity.toml`) | `PRODUCT_BUNDLE_IDENTIFIER` of the iOS app; the watch derives `{bundle_id}.watchkitapp` and `{bundle_id}.watchkitapp.widgets`, and the App Group `group.{bundle_id}.watchkitapp` |
| `{display_name}` | `[project].display_name` (a primary token) | user-facing text only; it expands into the watch app's `CFBundleDisplayName` and nowhere else (D24) |
| `{watch_simulator}` | `artefacts.toml [watchos] watch_simulator` (read at generation time; a scaffold-time fact, not a ledger value) | the `-destination` device name in the `watchos` test recipe |
| `{category_dir}` | derived: the last segment of `{category}` in PascalCase (`ui_models` → `UiModels`) | the folder a category's files live in; the config keeps the lower_snake spelling |
| `{swift_module_prefix}` | swift-sdk's token (`swift-sdk.md` §2.3) | the SDK's modules; the watch names none of them |
| `{Screen}` | screen name, PascalCase, no suffix | `Snapshot` → `SnapshotRoute`, `SnapshotScreen`, `SnapshotViewModel`, `SnapshotUiState`, `SnapshotUiEvent`, `WatchRoute.snapshot`, `SnapshotTags` |
| `{Component}`, `{Name}` | PascalCase primary declaration of a file | `RenewalRow`, `PendingRenewalUiModel`, `RelayEnvelope` |

The watch's own modules are `{Project}Watch` + their component (`{Project}WatchShell`, `{Project}WatchRelay`, `{Project}WatchUI`, `{Project}WatchDesignSystem`, `{Project}WatchComplications`, `{Project}WatchCommon`, `{Project}WatchTesting`). The only added token is `{watch_simulator}`; it joins `project-identity.toml [tokens]` when the watch recipe is generated. `{Project}Watch*` is a name pattern, and §9a adds it to position 15 of `project-identity.toml [enforcement] positions`.

---

## 1. Role and scope

**What this target governs.** All Swift, SwiftUI and WidgetKit code of the watchOS companion: the one
Xcode watch app target, the one WidgetKit extension target, the app's one SwiftPM package (the shell,
the relay, the UI, the design system, the complications, the common ports and the testing support), the
Xcode project, its xcconfigs, its scheme and test plan, the app's test targets, the relay codec and
snapshot store, the complications, and its own root under `ios/`. It governs how that code is
laid out, which Apple frameworks each target may name, how the relay envelope is versioned and decoded,
how a snapshot is stored and cleared, how a sign-off reaches the phone and how its outcome returns, how
the complication reads the snapshot, how the app behaves with no phone in reach, and how every element is
commented.

**The shape S-20 fixes.** A **dependent companion**, not an independent app, a watch-only app or
`swift-watch`. It runs no Rust: no UniFFI, no generated binding, no `.xcframework`, no `{Project}Sdk`
product and no `.watchOS` platform in `ios/swift-sdk/` or `ios/swift-app/`. The phone's SDK stays the
one device-side client of the wire contract (L-07); the watch reaches the backend only through the
phone, over one versioned WatchConnectivity relay whose contract is one committed JSON fixture.
Notifications are owned by the phone and forwarded by the system; the watch adds no scheduler, no
permission request and no push transport. Complications are a snapshot plus
`WidgetCenter.reloadTimelines`. The floor is watchOS 10 with Xcode 26.1.1, pairing with the iOS 17 floor
(S-4).

**Where the code lives.** `ios/watchos-app/`, a new root under the existing `ios/` tree entry
(`repo.toml:193`, `:215`), beside `ios/swift-sdk/` and `ios/swift-app/` and depending on neither.
The one inter-target edge is the build-time embed `swift-app -> watchos-app` (S-20): the iOS release
archive builds and embeds the watch app; there is no source edge, no shared Swift package and no Swift
import across the two roots. `[dependency_flow.edges]` keeps `watchos-app = []`; the embed is recorded
in a separate `build_time_edges` list (§9a).

```
ios/watchos-app/
├── {Project}Watch.xcodeproj/             # ONE project: the watch app target and the widget extension target
├── {Project}Watch.xcworkspace/           # the project and the package root, so every package test target is a test-plan member (S-8)
├── {Project}Watch.xctestplan             # the one test plan: the five unit/snapshot bundles and the architecture bundle
├── Package.swift                         # the app's ONE package: seven library targets and six test targets (four test-template shapes, §7.3)
├── App/                                  # the watch app target: {Project}WatchApp.swift (@main), WatchExtensionDelegate.swift, Info.plist, {Project}Watch.entitlements, PrivacyInfo.xcprivacy, Assets.xcassets
├── Widgets/{Project}WatchWidget/          # the WidgetKit extension target: one @main bundle file, Info.plist, {Project}WatchWidget.entitlements
├── Sources/
│   ├── {Project}WatchShell/              # the composition root's code (§2.5), Platform/ adapters included
│   ├── {Project}WatchUI/                 # the presentation layer: four screens, components, view models, state, models, constants
│   ├── {Project}WatchRelay/              # the relay's pure code: envelope, contract, codec, snapshot/action models, App Group store
│   ├── {Project}WatchDesignSystem/       # tokens, the three components, the icon facade, preview support
│   ├── {Project}WatchComplications/      # the timeline provider, the Widget, the two family views, the entry
│   ├── {Project}WatchCommon/             # Logger and the closed AppLogField set, AppInfo, the widget kind, the reload port
│   └── {Project}WatchTesting/            # fakes, fixtures, the snapshot harness; never a dependency of a main target
├── Tests/
│   ├── {Project}WatchArchitectureTests/  # the mechanical enforcer (the Konsist counterpart)
│   └── {Target}Tests/                    # one test target per library target that has behaviour (§2.2)
├── Config/                               # Shared.xcconfig, Debug.xcconfig, Release.xcconfig
├── scripts/                              # check-boundaries.sh, check-manifests.sh, check-embed.sh
└── .swift-format                         # the one formatter configuration (100 columns)
```

**What this target's code must never contain:**

- Rust, UniFFI, a generated binding file, the `.xcframework`, `dlopen`, a `{Project}Sdk*` product or any
  generated type. The watch links no SDK and names no `sdk/` artefact (S-20; `_cross_target` D19).
- An HTTP, WebSocket, gRPC or DNS client, a base URL, a bearer token, an API key, a device token, a
  cookie or any network call. The relay is the only transport, and it terminates at the phone (L-07).
- A database, a key-value store, the Keychain, `Security.framework` or `CryptoKit`. The only persisted
  value is the last snapshot, in the App Group file of D20.
- A notification scheduler, a `UNUserNotificationCenter` reference, a push entitlement, a
  `WKBackgroundModes` entry or a notification service extension. The phone owns notifications and the
  system forwards them (S-20; `_cross_target` D34).
- A second scheduler or a background refresh request: no `scheduleBackgroundRefresh`, no
  `WKApplicationRefreshBackgroundTask` request. A background wake is a bonus, and every
  `WKWatchConnectivityRefreshBackgroundTask` is completed exactly once (D17).
- A model, provider, prompt, token, cost or routing concept, in code, a catalog, a log line or a
  complication. The watch renders outcomes only (`model-opacity`).
- A second spelling of a shared value. The relay's status, decision and outcome spellings are the
  fixture's wire spellings, mirrored by one test (D18); the watch declares no kernel type.
- A per-feature module set, a domain/application/data layer, a repository, a use case, a view-model
  factory or a DI container. The watch has one presentation target and one relay target (D1, D3, D4).
- Inline user-visible text, inline colours, sizes, durations or typography, and inline configuration
  values (§5, `no-inline-literals`, `theming`).
- A person name, a free-text note, a message, a receipt, an amount or a token in a snapshot, a log, a
  complication or a notification payload. The snapshot is counts, ids, short object labels, a status,
  a deadline and a correlation id (D21).
- Business rules of a sign-off (whether a renewal may be approved, whether a decision is final). The
  backend decides, the phone's SDK enforces; the watch presents, asks the user and relays the decision.

**Build and CI.** A new `watchos` build and `[ci.jobs.watchos]` on `macos-26` with the pinned Xcode and
no `build-sdk-ios` (S-16, S-20). The iOS release archive is the one place the two roots meet; it runs
`just archive-ios`, which checks that the two apps' versions agree and that the archive contains
`Watch/{Project}Watch.app` (§2.7, §9a).

---

## 2. Project layout

### 2.1 Mapping to swift-app's conventions

| swift-app | watchos-app | Why it changes |
|---|---|---|
| one SwiftPM package + one Xcode project (`swift-app.md` §2.1–§2.2) | one SwiftPM package + one Xcode project, plus one WidgetKit extension target | The watch has no extension targets beyond the widget, and the widget is its own Xcode target |
| one target per feature, one per core module (§2.2) | one presentation target (`{Project}WatchUI`), one relay, one design system, one complications library, one common, one shell, one testing | Four screens do not justify a module each; the relay and the widget are the two real seams and each gets a target (D1) |
| `{Project}Sdk` is the app's application layer (D4) | the phone is the application layer; the watch's "application layer" is the relay contract | No SDK, no network, no Rust (S-20) |
| `{Project}CorePreferences` + the App Group snapshot for extensions (§2.7) | one App Group snapshot, written by the relay and read by the app and the widget | The snapshot is the one record; no preferences store (D20) |
| feature `Presentation` + core targets (§3.2) | `presentation` (UI) + `relay` + `designsystem` + `common` + `complications` + `shell` | `relay` and `complications` are layers the iOS app does not have |
| one Xcode app target + extension targets (§2.7) | one watch app target + one widget extension target, embedded in the watch app | watchOS's only extension point used here is WidgetKit |
| `check-manifests.sh`, `check-boundaries.sh` (§2.8) | the same two scripts plus `check-embed.sh` | The embed is a second build definition the watch must keep honest |

### 2.2 The package and target map

One SwiftPM package at `ios/watchos-app/Package.swift`, owned by this target. Every module is a target
and a product. `swift-tools-version: 6.2`, one platform `.watchOS(.v10)` (read from
`generated/artefacts.toml [watchos]`, D9), Swift 6 language mode with complete concurrency checking, and
`defaultIsolation(MainActor.self)` on the UI, shell, shell's adapters and complications targets.

| Target (product name = target name) | Kind | Depends on (first-party products) | Swift settings | Why it exists |
|---|---|---|---|---|
| `{Project}WatchCommon` | library | nothing first-party | no default isolation | The technical ports with no product meaning: `Logger`, the closed `AppLogField` set, `LogEvents`, `AppInfo`, `WidgetKind`, the `ComplicationReloading` port and the `AppClock` helper |
| `{Project}WatchRelay` | library | `{Project}WatchCommon` | no default isolation | The relay's pure code: `RelayContract`, `RelayEnvelope`, `RelayKind`, `WatchSnapshot`, `WatchRenewal`, `WatchEvent`, `WatchAction`, `WatchReply`, `WatchRequest`, `WatchRelaying`, `RelayCodec`, `RelayError`, `SnapshotStore`, `SnapshotStoreError`. Foundation only; no WatchConnectivity |
| `{Project}WatchDesignSystem` | library | nothing first-party | `defaultIsolation(MainActor.self)` | Tokens (`{Project}WatchColors`, `{Project}WatchTypography`, `{Project}WatchSpacing`, `{Project}WatchSizes`, `{Project}WatchMotion`), `{Project}WatchTheme`, the three components (`{Project}WatchButton`, `{Project}WatchCard`, `{Project}WatchStatusBadge`), `{Project}WatchIcons`, `PreviewSupport`. Knows no relay type and no product model |
| `{Project}WatchUI` | library | `{Project}WatchDesignSystem`, `{Project}WatchCommon`, `{Project}WatchRelay` (the models and the `WatchRelaying` port; never the session implementation) | `defaultIsolation(MainActor.self)` | The presentation layer: the four Route/Screen pairs, components, view models, UiState/UiEvent, UiModels, mappers, the deadline/count formatters, the tags, the previews |
| `{Project}WatchComplications` | library | `{Project}WatchDesignSystem`, `{Project}WatchCommon`, `{Project}WatchRelay` | `defaultIsolation(MainActor.self)` | `SnapshotEntry`, `SnapshotTimelineProvider`, `SnapshotWidget`, `CircularComplicationView`, `RectangularComplicationView`, `ComplicationPlaceholder`; linked only by the widget target |
| `{Project}WatchShell` | library | `{Project}WatchDesignSystem`, `{Project}WatchUI`, `{Project}WatchRelay`, `{Project}WatchCommon` | `defaultIsolation(MainActor.self)` | `WatchAppState`, `WatchDependencies`, `RootScene`, `RootView`, `WatchRoute`, `WatchGate`, `Platform/WatchSessionClient.swift`, `Platform/WidgetCenterReloader.swift`, `Platform/OSLogLogger.swift` |
| `{Project}WatchTesting` | library | `{Project}WatchCommon`, `{Project}WatchRelay`, `{Project}WatchUI`, `{Project}WatchDesignSystem` | `defaultIsolation(MainActor.self)` | `FakeRelaySession`, `FakeSnapshotStore`, `FakeAppClock`, `RecordingLogger`, `SnapshotFixtures`, `SnapshotHarness`, `TestLifetime`. Declared only by test targets |
| `{Project}WatchArchitectureTests` | test | nothing | none | The mechanical enforcer: imports, naming, placement, firewall, the one WatchConnectivity and one WidgetKit importer, comment templates, localisation parity, no inline literals |
| `{Target}Tests` | test | its one module, `{Project}WatchTesting` | `defaultIsolation(MainActor.self)` | One unit/snapshot target per library target with behaviour: Common, Relay, UI, Complications, Shell |

Two Xcode targets sit outside the package and link its products:

| Xcode target | Links | Holds |
|---|---|---|
| `{Project}Watch` (app) | `{Project}WatchShell` | `App/{Project}WatchApp.swift` (`@main`), `App/WatchExtensionDelegate.swift`, `Info.plist`, `{Project}Watch.entitlements`, `PrivacyInfo.xcprivacy`, `Assets.xcassets` |
| `{Project}WatchWidget` (extension) | `{Project}WatchComplications` | `Widgets/{Project}WatchWidget/{Project}WatchWidget.swift` (the `@main` `WidgetBundle`, at most 40 lines), `Info.plist`, `{Project}WatchWidget.entitlements` |

One test target per library target: five unit/snapshot bundles plus the architecture bundle. The shell
and the relay carry the behaviour; the design system has no test target of its own (its components are
covered by the UI snapshots), so the count is five, not seven.

### 2.3 The four surfaces and the one presentation target

The product layer names the surfaces; the stack fixes the mechanism. This blueprint's examples use the
lending sample domain (`GENERATION.md` §4): a pending **approval sign-off**, a due date, a decision.

| Surface | Route file | Screen file | UiState | What it renders |
|---|---|---|---|---|
| The glance | `SnapshotRoute.swift` | `SnapshotScreen.swift` | `SnapshotUiState` | The pending count, the nearest item, the session state, the phone's reachability, the snapshot's age; the two ways on (the list, About) |
| The list | `RenewalsRoute.swift` | `RenewalsScreen.swift` | `RenewalsUiState` | Up to five pending items as rows: the short label, the relative deadline, the status |
| One sign-off | `RenewalDetailRoute.swift` | `RenewalDetailScreen.swift` | `RenewalDetailUiState` | One item's label, deadline and status; the two decisions behind one confirmation; the "waiting for your iPhone" state and its outcome |
| About | `AboutRoute.swift` | `AboutScreen.swift` | `AboutUiState` | The app version, the relay contract version, the last correlation reference, the paired-phone state, the sign-in hand-off note |

Navigation is one `NavigationStack(path: [WatchRoute])` owned by `WatchAppState`; `WatchRoute` has one
case per surface plus `renewalDetail(ApprovalId)`. There is no tab bar, no page style and no per-feature
navigation enum (D6). A gate is a state of `RootScene`, not a surface: `loading` (no snapshot yet),
`noPhone` (no activation and no snapshot), `stale` (a snapshot older than 24 hours), `signedOut` and
`contractMismatch` (D18). The four screens are the only screens; a new surface is a new case, a new
Route/Screen pair and a product row.

### 2.4 The relay, the design system, the complications and the common ports

| Target | Depends on (first-party) | Why it exists |
|---|---|---|
| `{Project}WatchRelay` | `{Project}WatchCommon` | The relay's pure code and the App Group store. It owns `RELAY_CONTRACT_VERSION`, the envelope's three keys, the five kinds, the body types, the codec's unknown handling, the 16 KiB cap, the label cap, the pending cap, the reply timeout and the store's file protection. It imports Foundation only, so the widget can link it without linking WatchConnectivity (D3) |
| `{Project}WatchDesignSystem` | nothing | Tokens, `{Project}WatchTheme` and its `EnvironmentValues`, the three components, the SF Symbols facade and the preview matrix. It imports SwiftUI and the token files only; it never names a relay type, so the visual language stays product-agnostic and the widget can use it |
| `{Project}WatchComplications` | `{Project}WatchDesignSystem`, `{Project}WatchCommon`, `{Project}WatchRelay` | The timeline provider, the `Widget` and the two family views. It reads the store and renders; it never sends, never imports WatchConnectivity and never shows an action |
| `{Project}WatchCommon` | nothing | The technical ports: `Logger` and the closed `AppLogField` set (exactly the `observability-correlation` allow-list subset the watch uses, each keyed by its allow-list string), `LogEvents`, `AppInfo` (the one `Bundle.main` reader), `WidgetKind` (the one string the app and the widget share), `ComplicationReloading` and the `AppClock` port. Foundation only |

`{Project}WatchRelay` never imports WatchConnectivity, WidgetKit or SwiftUI. `{Project}WatchUI` imports
`{Project}WatchRelay` for the models and the `WatchRelaying` port, never for the session implementation. `{Project}WatchComplications` imports
`{Project}WatchRelay` for the store and the snapshot, never for the codec. The design system imports no
first-party target.

### 2.5 The app target and the shell

```
ios/watchos-app/App/                          # the watch app target: no logic
├── {Project}WatchApp.swift         # @main: @WKExtensionDelegateAdaptor(WatchExtensionDelegate.self) + WindowGroup { RootScene() }
├── WatchExtensionDelegate.swift    # WKExtensionDelegate: hands every WKWatchConnectivityRefreshBackgroundTask to the shell; no UI and no decoding
├── Info.plist                      # CFBundleDisplayName, WKApplication, WKCompanionAppBundleIdentifier, WKRunsIndependentlyOfCompanionApp = NO, CFBundleLocalizations; no WKBackgroundModes and no usage description
├── {Project}Watch.entitlements     # com.apple.security.application-groups = [group.{bundle_id}.watchkitapp]
├── PrivacyInfo.xcprivacy           # NSPrivacyTracking = false, no collected data, no required-reason API
└── Assets.xcassets/                # AppIcon, AccentColor, the launch background
```

```
ios/watchos-app/Sources/{Project}WatchShell/
├── WatchAppState.swift        # @Observable @MainActor: [WatchRoute] path, gate, snapshot, pending action, reachability, last reply
├── WatchDependencies.swift    # the one value the shell hands down: the relay port, the store, the clock, the logger, the reloader
├── RootScene.swift            # builds WatchAppState from WatchDependencies, applies {Project}WatchTheme, switches on the gate
├── RootView.swift             # NavigationStack(path: $state.path) + navigationDestination(for: WatchRoute.self)
├── WatchRoute.swift           # enum WatchRoute: Hashable { snapshot, renewals, renewalDetail(ApprovalId), about }
├── WatchGate.swift            # the exclusive gates of §2.3 and their one order
├── Platform/WatchSessionClient.swift   # the ONLY WatchConnectivity importer: activation, sends, deliveries, background-task completion
├── Platform/WidgetCenterReloader.swift # the ONLY WidgetKit importer in the app: WidgetCenter.reloadTimelines(ofKind: WidgetKind.snapshot)
└── Platform/OSLogLogger.swift          # the ONLY os.Logger call site; the AppLogField key and text are the log payload
```

The shell's sanctioned reads are the relay's, not the SDK's: (1) `WatchSessionClient` activates the
session and receives; (2) `WatchDependencies` builds the relay port and the store once; (3)
`WatchAppState` applies every snapshot, event and reply and drives the gate; (4) `WatchSessionClient`
completes every `WKWatchConnectivityRefreshBackgroundTask` after the last pending delivery. There is no
SDK object to sanction, and the architecture test allows exactly these four.

### 2.6 The widget extension

The extension target is thin: `Widgets/{Project}WatchWidget/{Project}WatchWidget.swift` is a `@main`
`WidgetBundle` with one `SnapshotWidget()` and at most 40 lines, counted from its first non-comment
line; the same 40-line rule as `swift-app`'s extension targets (S-11's counting rule). Its `Info.plist`
carries the one `NSExtension` dictionary (`NSExtensionPointIdentifier = com.apple.widgetkit-extension`)
and no usage description; the App Group entitlement is its only entitlement. Everything else
lives in `{Project}WatchComplications`:

- `SnapshotWidget.swift` — the `Widget` with `kind = WidgetKind.snapshot`, `supportedFamilies([.accessoryCircular, .accessoryRectangular])`, `SnapshotTimelineProvider()` and its previews. Two families at launch; `accessoryInline` and `accessoryCorner` are later (D16, §11).
- `SnapshotTimelineProvider.swift` — reads `SnapshotStore`, returns one `SnapshotEntry` and `.never`; `getSnapshot` returns the last entry or the placeholder; a `WidgetCenter.reloadTimelines` call is the only way a new entry arrives (D16).
- `SnapshotEntry.swift` — the `TimelineEntry`: `date` + `WatchSnapshot?`.
- `CircularComplicationView.swift` — the pending count as a `Gauge` over the cap, with `.accessoryWidgetBackground`.
- `RectangularComplicationView.swift` — the count, the nearest label and the relative deadline.
- `ComplicationPlaceholder.swift` — the redacted sample the system shows before the first snapshot.

Every view carries `.containerBackground(for: .widget)`, which watchOS 10 requires. The widget reads the
snapshot through the same `SnapshotStore` the app writes; it never names an action, a session or a
network type.

### 2.7 The Xcode project, build settings, bundle ids and the embed

One project, `ios/watchos-app/{Project}Watch.xcodeproj`, hand-maintained (no XcodeGen, no Tuist: a
generator is a second build definition and one more tool the stack would pin, D25). It holds the app
target and the widget extension target and uses **synchronized folders**
(`PBXFileSystemSynchronizedRootGroup`) so a new source file is a new file on disk, never a `.pbxproj`
edit. The build settings live in three xcconfig files and the project's own settings are limited to what
an xcconfig cannot express.

| Setting | Value | Why |
|---|---|---|
| `SDKROOT` | `watchos` | The one platform |
| `WATCHOS_DEPLOYMENT_TARGET` | `10.0` (S-20, decided) | Pairs with the iOS 17 floor and reaches older watches; Observation needs watchOS 10, and `NavigationStack` is available from watchOS 9 |
| `TARGETED_DEVICE_FAMILY` | `4` | watchOS's device family |
| `SWIFT_VERSION` | `6.0`; `SWIFT_STRICT_CONCURRENCY = complete` (S-4) | Swift 6 language mode makes a data race a compile error; `swift-tools-version: 6.2` is the manifest's |
| `SWIFT_DEFAULT_ACTOR_ISOLATION` | `MainActor` (the app, UI, shell, complications targets) | A UI target's default isolation is the main actor |
| `SWIFT_TREAT_WARNINGS_AS_ERRORS` | `YES` | A warning is a defect in a generated codebase |
| `CODE_SIGN_STYLE`, `DEVELOPMENT_TEAM` | `Automatic`; `{PROJECT}_DEVELOPMENT_TEAM` from CI (S-6) | No team id in the repo |
| `PRODUCT_BUNDLE_IDENTIFIER` | `{bundle_id}.watchkitapp` (app); `{bundle_id}.watchkitapp.widgets` (widget) | The iOS app keeps `{bundle_id}`; the watch derives its two ids (D24) |
| `MARKETING_VERSION`, `CURRENT_PROJECT_VERSION` | `{PROJECT}_MARKETING_VERSION`, `{PROJECT}_CURRENT_PROJECT_VERSION` | The watch ships in the iOS app's one App Store record and keeps its version in step (S-20); `just archive-ios` asserts equality |
| `WKCompanionAppBundleIdentifier` / `WKRunsIndependentlyOfCompanionApp` (in `App/Info.plist`) | `{bundle_id}` / `NO` | The one companion reference; the dependent shape is explicit |
| `GENERATE_INFOPLIST_FILE` | `NO` for both targets; the plists are committed | The keys above are reviewed in a diff |
| `ENABLE_USER_SCRIPT_SANDBOXING` | `YES` | No build phase writes outside the build directory |
| `LOCALIZATION_PREFERS_STRING_CATALOGS`, `STRING_CATALOG_GENERATE_SYMBOLS` | `YES` | String Catalogs are the one string source, and their keys become typed symbols |
| `ASSETCATALOG_COMPILER_GENERATE_SWIFT_ASSET_SYMBOL_EXTENSIONS` | `YES` | Asset names become typed symbols |

**The embed (S-20).** `ios/swift-app/{Project}.xcworkspace` gains a third reference,
`group:../watchos-app/{Project}Watch.xcodeproj`, and the iOS app target gains a target dependency on
`{Project}Watch` plus an **Embed Watch Content** copy phase whose destination is
`$(CONTENTS_FOLDER_PATH)/Watch`. That is the build-time edge: the iOS archive builds the watch app and
embeds it; neither project imports the other. The watch app declares
`WKCompanionAppBundleIdentifier = {bundle_id}` and `WKRunsIndependentlyOfCompanionApp = NO`; the iOS app
declares nothing about the watch. `ios/watchos-app/scripts/check-embed.sh` asserts the four settings
that make the embed true (the workspace reference, the target dependency, the copy phase and the two
bundle ids), `check-embed.sh project` runs before `xcodebuild archive`, and `check-embed.sh
archive <path>` runs on the produced `.xcarchive` to assert the embedded app and the version
parity of the two apps inside it.

**App Groups.** The watch app and its widget share `group.{bundle_id}.watchkitapp`, a watch-only group;
the iOS app's `group.{bundle_id}` is untouched. The phone and the watch cannot share a container —
WatchConnectivity is the only path between them — so a shared group would be a false claim.

### 2.8 Build ownership and the scripts

`ios/watchos-app/Package.swift`, the Xcode project, the xcconfigs, the scheme, the test plan and
`ios/watchos-app/scripts/` are this target's files. `ios/swift-app/` is `swift-app`'s; the changes
there are the two relay adapters (`Sources/{Project}AppShell/Platform/WatchRelay.swift` and
`Platform/WatchRelayCodec.swift`), the `publishWatchSnapshot` field on
`{Feature}Dependencies`, the `Tests/{Project}AppShellTests/Platform/WatchRelayTests.swift` test, and
the workspace reference and embed phase §2.7 names. All are change requests to that target (§9a).
Three scripts, and nothing else:

- `check-manifests.sh` — asserts the package's platform, Swift version, language mode, warning settings
  and default isolation, and the two Xcode targets' copies of the same values.
- `check-boundaries.sh` — reads `Package.swift` and greps every `import` line; fails an edge the firewall
  does not allow (§5.4) and any import of WatchConnectivity outside `Platform/WatchSessionClient.swift`
  or of WidgetKit outside `Platform/WidgetCenterReloader.swift` and the complications target.
- `check-embed.sh` — the four embed assertions of §2.7 in `project` mode before `xcodebuild
  archive`, and the archive assertions in `archive <path>` mode on the produced `.xcarchive`
  (the embedded watch app and the two versions), both run by `just archive-ios`.

No script runs at Xcode build time: a build needs no network, no generated source and no second
definition.

### 2.9 Justfile and CI additions (proposed only, never applied here)

The repo's Justfile is generated from `_cross_target` `repo.toml [justfile_recipes]` (L-106), so this
target proposes rows, it does not edit the file. The `watchos` build is its own; it does not join the
`ios` fan-out, so a watch failure is not buried in the SDK build (S-16).

| Row | Proposed value |
|---|---|
| `[justfile_recipes.fan_out.watchos]` `lint` | `cd ios/watchos-app && xcrun swift-format lint --strict --recursive App Sources Tests Widgets Package.swift && ./scripts/check-manifests.sh && ./scripts/check-boundaries.sh` |
| `[justfile_recipes.fan_out.watchos]` `test` | `cd ios/watchos-app && rm -rf build/watch.xcresult && xcodebuild test -workspace {Project}Watch.xcworkspace -scheme {project}-watch -testPlan {Project}Watch -destination 'platform=watchOS Simulator,name={watch_simulator},OS=latest' -derivedDataPath build/DerivedData -resultBundlePath build/watch.xcresult` |
| `[justfile_recipes.fan_out.watchos]` `fmt` | `cd ios/watchos-app && xcrun swift-format format --in-place --recursive App Sources Tests Widgets Package.swift` |
| `[justfile_recipes.by_workspace]` `archive-ios` | `cd ios/watchos-app && ./scripts/check-embed.sh project && cd ../swift-app && xcodebuild archive -workspace {Project}.xcworkspace -scheme {project} -archivePath build/{Project}.xcarchive -destination 'generic/platform=iOS' -derivedDataPath build/DerivedData && cd ../watchos-app && ./scripts/check-embed.sh archive ../swift-app/build/{Project}.xcarchive` (owner `swift-app`; the project mode reads the iOS workspace and project read-only, the archive mode reads the `.xcarchive` the same invocation just produced; the archive must contain `Watch/{Project}Watch.app` and equal versions) |
| `[ci.jobs.watchos]` | `fan_out = "watchos"`, `runs = ["lint", "test"]`, `runner = "macos-26"`, `before = ["sudo xcode-select -s /Applications/Xcode_26.app"]`. No `build-sdk-ios` and no Rust targets: the watch links nothing from `sdk/` |

`xcodebuild` needs a workspace only if the package's test targets must be scheme members; for this
package the Xcode project lists the package as its one local package reference, and S-8's finding (a
package's test targets are not test-plan members unless the package root is in the workspace) applies
here too, so `ios/watchos-app/{Project}Watch.xcworkspace` lists the project and the package root,
exactly as `swift-app`'s does. It is a second workspace, not the iOS app's: the iOS workspace lists the
watch project for the embed (§2.7). The simulator device name is a scaffold-time fact recorded in
`artefacts.toml [watchos] watch_simulator`, like `[ios] xcode` in `artefacts.toml`, and it moves
with the pinned Xcode release.

---

## 3. Layer model

### 3.1 Layers

| Layer / target kind | Responsibility | Contains | Must not contain | Analogue |
|---|---|---|---|---|
| `relay` (`{Project}WatchRelay`) | The relay's pure code and the snapshot store | Envelope, contract constants, codec, the snapshot/event/action/reply/request models, `SnapshotStore` | WatchConnectivity, WidgetKit, SwiftUI, any view, any SDK type, any network type | swift-app's `Application`+`Data` edge, reduced to a codec and a file |
| `presentation` (`{Project}WatchUI`) | Rendering and user intent | Route/Screen views, components, view models, UiState/UiEvent, UiModels, mappers, formatters, tags, previews | the session, the store, `Task.detached`, `UserDefaults`, inline literals, a model/provider name | swift-app's feature `Presentation` |
| `designsystem` | Visual primitives | Tokens, `{Project}WatchTheme`, three components, icons, preview support | a product model, a relay type, a screen | swift-app's `{Project}CoreDesignSystem` |
| `common` | Technical ports | `Logger`, `AppLogField`, `LogEvents`, `AppInfo`, `WidgetKind`, `ComplicationReloading`, `AppClock` | any UI, any relay type, any product meaning | swift-app's `{Project}CoreCommon` |
| `complications` | The widget's read-only presentation | Timeline provider, `Widget`, entry, two family views, placeholder | any action, any session, WatchConnectivity, a screen | swift-app's extension product, one layer deep |
| `shell` (`{Project}WatchShell` + `App/` + the widget target) | Wiring and the platform host | `@main`, the extension delegate, dependencies, state, route, gate, root scene/view, `Platform/` adapters, plists, entitlements, assets | business rules, a screen of its own, a second decoder | swift-app's composition root |
| test targets | Verification | Unit, snapshot, contract and architecture tests | any main target depending on `{Project}WatchTesting` | swift-app's test targets |

There is no domain, application or infrastructure layer of the watch's own. The relay is the watch's
outside world: it receives a snapshot and sends a decision; everything between is presentation. A
repository, a use case or a mapper tier over the relay would each have one implementation, which P12
forbids; the one app-owned port is `ComplicationReloading`, because it has two real implementations
(`WidgetCenterReloader` and `FakeComplicationReloader`).

### 3.2 Dependency directions (`layer-dependencies.toml`)

Flow: `UI → DesignSystem + Common + Relay (models)`, `Complications → DesignSystem + Common + Relay`,
`Shell → UI + Relay + Common`, `App → Shell`, `Widget → Complications`, `Testing → all`, and no main
target → `Testing`. SwiftPM enforces the target rows; `{Project}WatchArchitectureTests` enforces the
file- and declaration-level rows.

| Layer / target | can_import_from (first-party) | cannot_import_from | allowed_frameworks (beyond the standard library) |
|---|---|---|---|
| `relay` | `{Project}WatchCommon` | UI, DesignSystem, Complications, Shell, Testing; WatchConnectivity, WidgetKit, SwiftUI | Foundation only (`JSONEncoder`, `JSONDecoder`, `FileManager`, `Data`) |
| `presentation` | `{Project}WatchDesignSystem`, `{Project}WatchCommon`, `{Project}WatchRelay` (the models and the `WatchRelaying` port, never the session implementation) | another layer's internals, Shell, Testing, the store | SwiftUI, Observation, Foundation |
| `designsystem` | — | everything first-party | SwiftUI, Foundation |
| `common` | — | everything else first-party; Testing in every source set | Foundation only |
| `complications` | `{Project}WatchDesignSystem`, `{Project}WatchCommon`, `{Project}WatchRelay` | UI, Shell, Testing, WatchConnectivity | SwiftUI, WidgetKit, Foundation |
| `shell` | every library product but `{Project}WatchTesting` and `{Project}WatchComplications` | Testing in main; Complications (the app never links the widget's views) | SwiftUI, Observation, Foundation, WatchKit (the extension delegate), WatchConnectivity (`Platform/WatchSessionClient.swift` only), WidgetKit (`Platform/WidgetCenterReloader.swift` only), OSLog (`Platform/OSLogLogger.swift` only) |
| app target | `{Project}WatchShell` | the package's other products, Testing | SwiftUI, WatchKit |
| widget target | `{Project}WatchComplications` | everything else | SwiftUI, WidgetKit |
| `{Project}WatchTesting` | Common, Relay, UI, DesignSystem | Shell, Complications, any store write | SwiftUI (`ImageRenderer`), ImageIO (the committed reference PNG), Foundation, Swift Testing |
| test targets | their module, `{Project}WatchTesting` | another module's internals | Swift Testing, SwiftUI for snapshots |

Imports: a Swift file imports what it names; there is no relative form. Across targets only `public`
declarations are reachable. The code-structures `[imports.rules]` keys are
`same_target = "no import"`, `other_target = "import the module; public declarations only"`.

### 3.3 Composition root and the layer rule

- Composition root = `App/` + `{Project}WatchShell` + the widget target's one file. The shell's four
  sanctioned reads are listed in §2.5; `folder-structures/composition_root/app_shell.toml` and
  `SdkAccessTests`' watch counterpart, `RelayAccessTests`, allow exactly them.
- Dependency injection is **constructor injection with one assembled value**: `WatchDependencies` is an
  immutable `struct` built once by `WatchDependencies.live()`; the view models take their ports in
  `init` and never reach a global. `@Environment(\.watchDependencies)` exists for the shell's own views
  only and is a defect in a screen (D4).
- Placement: used by two or more screens → the lowest shared target (`{Project}WatchUI`'s
  `Components/` or `Models/`; a visual primitive → `{Project}WatchDesignSystem`; a technical port →
  `{Project}WatchCommon`; the envelope, the codec or the store → `{Project}WatchRelay`). Used by one
  screen → that screen's folder. A category is generated only where a concrete first user exists.
- Communication: the screens never call each other; shared state lives in `WatchAppState` (the snapshot,
  the pending action, the route) and the store. Cross-surface moves are `WatchRoute` pushes wired in
  `RootView`; there is no `NotificationCenter` bus and no singleton.

---

## 4. Category inventory

Path shorthands (relative to `ios/watchos-app/`): `U` = `Sources/{Project}WatchUI`, `R` =
`Sources/{Project}WatchRelay`, `D` = `Sources/{Project}WatchDesignSystem`, `C` =
`Sources/{Project}WatchCommon`, `X` = `Sources/{Project}WatchComplications`, `S` =
`Sources/{Project}WatchShell`, `T` = `Tests/`. Every category file carries `[paths]` with the target
folder it emits into and `[files] main_file`; folder names are the PascalCase `{category_dir}`.

### 4.1 Layer `presentation`

| Category | Path pattern | File naming | Purpose (one line) |
|---|---|---|---|
| `screens` | `U/Screens/` | `{Screen}Route.swift`, `{Screen}Screen.swift` | Route = stateful entry (`@State` model, a `.task` that asks for a snapshot on appear, navigation callbacks); Screen = stateless view taking `uiState` + `onEvent` |
| `components` | `U/Components/` | `{Component}.swift` | Stateless views used by more than one screen: `RenewalRow`, `PendingCountBadge`, `DeadlineText`, `ReachabilityChip`, `GateView` |
| `viewmodels` | `U/ViewModels/` | `{Screen}ViewModel.swift`, `{Screen}UiState.swift`, `{Screen}UiEvent.swift` | `@Observable @MainActor final class`; the UiState/UiEvent enums live beside it in one folder, because a watch screen has one small state machine (D7); the Route forwards `WatchAppState`'s last reply to the model's `onReply(_:)` |
| `models` | `U/Models/` | `{Name}UiModel.swift`, `{Name}UiMapper.swift`, `{Name}Formatter.swift` | Display-ready structs built only by mappers (`PendingRenewalUiModel`, `SnapshotUiModel`), the snapshot→UiModel mappers and the deadline/count formatters |
| `constants` | `U/Constants/` | `{Screen}Tags.swift`, `WatchUIConstants.swift` | Accessibility identifiers and animation names; never user text, sizes or colours |
| `previews` | `U/Previews/` | `{Screen}Previews.swift`, `{Component}Previews.swift` | `#Preview` declarations under `#if DEBUG` for every state in the §8 matrix; they are the snapshot inputs (D11) |

### 4.2 Layer `relay`

| Category | Path pattern | File naming | Purpose |
|---|---|---|---|
| `contract` | `R/Contract/` | `RelayContract.swift`, `RelayEnvelope.swift`, `RelayKind.swift`, `WatchSnapshot.swift`, `WatchRenewal.swift`, `WatchEvent.swift`, `WatchAction.swift`, `WatchReply.swift`, `WatchRequest.swift`, `WatchRelaying.swift` | The version, the envelope's three keys, the five kinds and the five body types, with explicit `CodingKeys` per field so the JSON spelling is visible in one place (D18). A reply's `outcome` and `reason` are the relay's own closed enums; a reply's `code` is a registry `ErrorCode` string when a transport or SDK call failed, never a new code (D19) |
| `codec` | `R/Codec/` | `RelayCodec.swift`, `RelayError.swift` | `encode(_:)`/`decode(_:)` over `Data`; the 16 KiB cap; an unknown enum raw value becomes `.unknown`, never a throw; a malformed envelope is `RelayError.malformed(kind:)` |
| `store` | `R/Store/` | `SnapshotStore.swift`, `SnapshotStoreError.swift` | The App Group file store: one file, atomic write, `.complete` protection, excluded from backup, deleted on sign-out; a read of a missing file is `nil`, not an error (D20) |

### 4.3 Layer `complications`

| Category | Path pattern | File naming | Purpose |
|---|---|---|---|
| `complications` | `X/` | `SnapshotWidget.swift`, `SnapshotTimelineProvider.swift`, `SnapshotEntry.swift`, `CircularComplicationView.swift`, `RectangularComplicationView.swift`, `ComplicationPlaceholder.swift` | The two families, the snapshot timeline and the placeholder; read-only, no action (D16) |

### 4.4 Resources (target-level, layer-less)

| Category | Path pattern | File naming | Purpose |
|---|---|---|---|
| `resources/strings` | `Sources/{Target}/Resources/Localizable.xcstrings` (UI, Complications, DesignSystem, Shell) | `Localizable.xcstrings` | Every user-visible string in a String Catalog with one source locale and the app's shipped translations (`product/contracts/market.toml`); key prefixes `snapshot_`, `renewals_`, `detail_`, `about_`, `gate_`, `comp_`, `core_`. JSON: no comment header |
| `resources/assets` | `Sources/{Target}/Resources/Assets.xcassets`; `App/Assets.xcassets` | `{Name}.imageset`, `{Name}.colorset`, `AppIcon.appiconset` | Colour and image assets; icons are SF Symbols through `{Project}WatchIcons`; no raster image at launch beyond the app icon |
| `resources/privacy_manifest` | `App/PrivacyInfo.xcprivacy` | `PrivacyInfo.xcprivacy` | `NSPrivacyTracking = false`, no collected data, no required-reason API. The widget ships none, because it declares none (D21) |

### 4.5 Layer `designsystem`

| Category | Path pattern | File naming | Purpose |
|---|---|---|---|
| `theme` | `D/Theme/` | `Color.swift`, `Typography.swift`, `Spacing.swift`, `Sizes.swift`, `Motion.swift`, `Theme.swift` | The token set and `{Project}WatchTheme`: the always-dark palette, the watch type ramp with Dynamic Type, the 4/8/12 pt spacing scale, the 44 pt target and 24 pt icon sizes, the short motion durations; the `\.watchTheme` accessors |
| `components` | `D/Components/` | `{Project}WatchButton.swift`, `{Project}WatchCard.swift`, `{Project}WatchStatusBadge.swift` | The three product-agnostic primitives, each with every state previewed |
| `icons` | `D/Icons/` | `{Project}WatchIcons.swift` | `enum {Project}WatchIcons { static let approve: Image = ... }`: the only namer of SF Symbols and the design system's asset images |

### 4.6 Layer `common`

| Category | Path pattern | File naming | Purpose |
|---|---|---|---|
| `logging` | `C/Logging/` | `Logger.swift`, `AppLogField.swift`, `LogEvents.swift` | `protocol Logger { func debug/info/warn/error(_ event: String, _ fields: [AppLogField]) }`; `AppLogField` is a closed enum with exactly five cases (`correlationId`, `status`, `errorCode`, `durationMillis`, `actionKind`), each carrying its allow-list key (`var key: String`) and its rendered `text`; an exhaustive test makes an allow-list field with no case a failure |
| `platform` | `C/Platform/` | `AppInfo.swift`, `WidgetKind.swift`, `ComplicationReloading.swift`, `AppClock.swift` | The one `Bundle.main` reader (`AppInfo.displayName`, `version`, `build`, `locale`); the one widget kind string; the reload port; the `AppClock` protocol and its `SystemClock` |

### 4.7 Test categories (layer `testing`)

| Category | Path pattern | File naming | Purpose |
|---|---|---|---|
| `testing/fixtures` | `T/{Target}Tests/Fixtures/`; `Sources/{Project}WatchTesting/Fixtures/` | `{Name}Fixtures.swift`, `Fake{Name}.swift` | Canonical valid snapshots/actions/replies (`SnapshotFixtures`, `ActionFixtures`, `ReplyFixtures`), `FakeRelaySession`, `FakeSnapshotStore`, `FakeAppClock`, `RecordingLogger`; fakes exercise the public contract and carry no logic (D13) |
| `testing/snapshots` | `T/{Project}WatchUITests/Snapshots/`, `T/{Project}WatchComplicationsTests/Snapshots/`; `Sources/{Project}WatchTesting/Snapshots/` | `{Screen}SnapshotTests.swift`, `{Family}ComplicationSnapshotTests.swift`, `SnapshotHarness.swift`, `SnapshotMatrix.swift` | `ImageRenderer` at a fixed scale and size, a pixel comparison with a stated tolerance, reference PNGs read from `__Snapshots__/`, and the §8 matrix |
| `testing/contract_tests` | `T/{Project}WatchRelayTests/Contract/`, `T/{Project}WatchCommonTests/Logging/` | `RelayContractFixtureTests.swift`, `RelayCodecTests.swift`, `RelayVersionTests.swift`, `RelayVocabularyMirrorTests.swift`, `LogFieldParityTests.swift` | The fixture decode/round-trip; every enum's `.unknown`; the version refusal; the caps; the watch's relay vocabulary against the fixture; every `AppLogField.key` in the allow-list (a test-time config read) |
| `testing/architecture_tests` | `T/{Project}WatchArchitectureTests/` | `LayerDependenciesTests.swift`, `NamingTests.swift`, `PlacementTests.swift`, `FirewallTests.swift`, `RelayAccessTests.swift`, `ComplicationTests.swift`, `CommentTemplateTests.swift`, `LocalizationParityTests.swift`, `InlineLiteralTests.swift` | Swift Testing scans of `Sources/`, `App/` and `Widgets/`: the mechanical enforcer of §3.2, §4, §5 and §6 |

### 4.8 Composition root files and roles

| File (`S/` unless noted) | Role (`comment-structures/composition_root/file.toml [roles]`) | Required header sections beyond title + description |
|---|---|---|
| `App/{Project}WatchApp.swift` | `application` | "Scene", "Launch Path" |
| `App/WatchExtensionDelegate.swift` | `extension_delegate` | "Background Tasks", "Completion", "Time Budget" |
| `WatchDependencies.swift` | `app_dependencies` | "Bindings Provided", "Lifetime" |
| `WatchAppState.swift` | `app_state` | "Gates", "Navigation State", "Relay State" |
| `WatchGate.swift` | `app_gate` | "Gates", "Precedence" |
| `WatchRoute.swift` | `app_route` | "Destinations", "Trust Boundary" |
| `RootScene.swift` | `root_scene` | "Scene Provides" |
| `RootView.swift` | `root_view` | "Navigation", "State Application" |
| `Platform/WatchSessionClient.swift` | `technical_adapter` | "Implements", "Isolation", "Background Completion" |
| `Platform/WidgetCenterReloader.swift` | `technical_adapter` | "Implements", "Isolation" |
| `Platform/OSLogLogger.swift` | `technical_adapter` | "Implements", "Isolation" |
| `App/Info.plist`, `App/{Project}Watch.entitlements`, `Widgets/.../Info.plist`, `Widgets/.../{Project}WatchWidget.entitlements` | `manifest_and_config` | XML `<!-- -->` header with title, description and stakeholder lines |
| `App/PrivacyInfo.xcprivacy` | `privacy_manifest` | XML `<!-- -->` header with title, description, the APIs declared and their reasons |
| `Config/*.xcconfig` | `xcconfig` | `//` header with title, description, stakeholder lines |
| `Package.swift` | `package_manifest` | `//` header with title, description, stakeholder lines; one `//` line per target naming its owner |
| `{Project}Watch.xcodeproj/project.pbxproj` | `xcode_project` | `// !$*UTF8*$!` is the first line; no generated comment block; documented in `build_logic.toml` |
| `{Project}Watch.xctestplan`, the shared scheme | `test_plan` | JSON and XML take no comment block; documented in `build_logic.toml` |
| `Widgets/{Project}WatchWidget/{Project}WatchWidget.swift` | `widget_bundle` | "Widgets Bundled", "Why One File" |
| `scripts/*.sh` | `repo_script` | `#` header with title, description, stakeholder lines |
| `.swift-format` | `formatter_config` | JSON: no comments; documented in `comment-conventions/formatting.toml` |

`extension_delegate` and `widget_bundle` are this target's role additions; the other ten roles are
already in `swift-app`'s `comment-structures/composition_root/file.toml:422-441`. The generated
`comment-structures/composition_root/file.toml` supplies the shared `file` sections and the `Role` line;
the role-specific sections in this table (`Keys`, `Companion`, `Entitlements`, `Why`, `Data Types`,
`Required Reason APIs`) are recorded in each code template's `[documentation] sections` and elaborated in
its prose, not as separate `[[sections]]` of the comment template.

### 4.9 File and declaration naming

Swift files are PascalCase and named after the primary declaration (`RenewalDetailViewModel.swift`), as
the Swift API Design Guidelines expect. Config-side category spelling stays lower_snake (`ui_models`,
`relay/contract`); the emitted folder is `{category_dir}`. One primary declaration per file, with the
explicit exceptions `{Screen}UiState.swift`/`{Screen}UiEvent.swift` (one enum each, so no exception in
fact), `{Screen}Tags.swift` and `WatchUIConstants.swift` (many `static let`s in one `enum`), the theme
token files (`Color.swift`, `Typography.swift`, …) and `*Previews.swift` (many `#Preview` declarations).

Type prefixes: `{Project}Watch` is used for the package's products, the shell's types and the theme; the
design system's components and icons keep it (`{Project}WatchButton`, `{Project}WatchIcons`); the
`Logger`/`AppLogField`/`LogEvents` types carry no prefix (they are technical). No `Manager`, `Helper`,
`Util`, `Service` or `Coordinator`. Test names use `@Test("given … when … then …")` display names; no
test names with spaces outside the display string. `{Project}WatchUITests` is the test target of
`{Project}WatchUI`, not a UI-test bundle: the watch ships no XCUITest target (D12).

### 4.10 Categories deliberately not used

| swift-app category | Why not here |
|---|---|
| `preferences/*` (four categories) | The watch persists one snapshot and no preference; the app group store is the whole of `relay/store` (D20) |
| `validation/*` | The watch has no typed input: two buttons and no field. A validator would have no subject (P12) |
| `navigation/*` per feature | One `WatchRoute` enum and `RootView` are the whole navigation; a builder per screen would be one line each (D6) |
| `dependencies/*` per feature | One `WatchDependencies` value; a per-screen struct would repeat the same three fields |
| feature modules, extension products | The watch has no per-feature modules and one extension target (D1) |
| `graphics`, `sign-off-ux` (the device-credential part), `theme` light variants | No Metal, no biometrics on the wrist, and watchOS has no light appearance; the sign-off's confirmation is the two-tap dialog (D7, D16) |

---

## 5. Dependency firewall

### 5.1 Principle

Every Apple framework has ONE owning target that imports it and is the only target that may name it,
unless the table marks it "language": SwiftUI, Foundation and Observation are the language of a SwiftUI
app. A third-party package is not adopted at all: the watch's only dependencies are Apple's frameworks,
so the firewall has no version catalogue and the supply-chain question is closed by construction (D14).
Adding a package means a new ledger row, a decision and a change here, never a `Package.swift` line.

### 5.2 Framework shortlist (purpose, owner, who may import)

| Framework | Purpose | Owner (the one target that may import it) | May be imported in |
|---|---|---|---|
| Swift standard library, Foundation, Observation | Language, `Date`/`FormatStyle`, `JSONEncoder`/`JSONDecoder`, `FileManager`, `@Observable` | every target (language) | everywhere; `URLSession`, `URLRequest`, `NWConnection` and `Network` are banned everywhere (§5.3) |
| SwiftUI | Views, `NavigationStack`, `@State`/`@Bindable`, `.task`, `ImageRenderer` | every UI target (language) | UI, DesignSystem, Complications, Shell, previews |
| WatchKit | `WKExtensionDelegate`, `WKRefreshBackgroundTask` | `{Project}WatchShell` (`Platform/WatchSessionClient.swift`), the app target | those two only |
| WatchConnectivity | `WCSession`, the delegate, the deliveries | `{Project}WatchShell` | `Platform/WatchSessionClient.swift` only |
| WidgetKit | `Widget`, `WidgetBundle`, `TimelineProvider`, `WidgetCenter` | `{Project}WatchComplications`; `Platform/WidgetCenterReloader.swift` in the shell | the widget target, the complications library, and that one shell file |
| OSLog | The debug logger | `{Project}WatchShell` | `Platform/OSLogLogger.swift` only |
| Swift Testing | Unit, contract, snapshot and architecture assertions | every test target (test language) | `Tests/` |

### 5.3 Banned (never added, scanned for)

- Networking: `URLSession`, `URLRequest`, `NWConnection`, `Network.framework`, any WebSocket, gRPC or
  DNS client, any third-party HTTP package. The relay terminates at the phone (L-07, S-20).
- Notifications and push: `UserNotifications`, `UNUserNotificationCenter`, a push entitlement,
  `WKBackgroundModes`, a notification service extension. The phone owns notifications (S-20, `_cross_target` D34).
- Scheduling and background work: `WKExtension.scheduleBackgroundRefresh`, a
  `WKApplicationRefreshBackgroundTask` request, a `Timer` that outlives its view, `Task.detached`.
- Persistence and secrets: SwiftData, Core Data, SQLite, a hand-rolled database, `UserDefaults`,
  `Keychain`, `Security.framework`, `CryptoKit`, any key generation. One file in the App Group (D20).
- Media, sensors and health: `HealthKit`, `CoreMotion`, `AVFoundation`, `AVFAudio`, `CoreLocation`,
  `CoreBluetooth`, `StoreKit`, `CloudKit`, `MapKit`, `WebKit`, `SafariServices`. The watch needs none.
- Reactive and architecture frameworks: Combine for new code, RxSwift, The Composable Architecture,
  any coordinator or navigation library, `ObservableObject`/`@Published`, `@EnvironmentObject`.
- Injection, mocking and test frameworks: Swinject, Factory, Resolver, swift-dependencies, Cuckoo,
  OHHTTPStubs, pointfree `swift-snapshot-testing`. Fakes only (D13).
- UI packages: Lottie, any third-party design system, any view-introspection library. The stack uses
  Apple's APIs only.
- Analytics, ads, attribution, crash reporting and A/B SDKs, `AppTrackingTransparency`, IDFA
  (`_cross_target` D15).
- Language-level escapes: `Task.detached`, `DispatchQueue.*`, `@unchecked Sendable`,
  `@preconcurrency import`, `@_exported import`, `unsafeBitCast`, `withUnsafe*`, `fatalError` in a main
  target, `try!`/`as!` in a main target, `NSLocalizedString`, `Bundle.main` outside `AppInfo`,
  `Text("literal")` (use a localised key), `Color(red:green:blue:)`/`Font.system(size:)` outside
  `Theme/`.
- Build-time generation and script phases: no `Run Script` that generates source, no Sourcery/SwiftGen,
  no XcodeGen/Tuist.

### 5.4 Enforcement

SwiftPM makes the target-level firewall mechanical (a target that does not declare a product cannot
import it; the manifest is the one dependency list). The declaration-level rules (WatchConnectivity in
one file, WidgetKit in two places, no `UNUserNotificationCenter` anywhere, `@Observable` only in
`ViewModels/`, `#Preview` only in `Previews/` and `#if DEBUG`, `Bundle.main` only in `AppInfo`,
`UserDefaults` nowhere, `#if os(iOS)` nowhere) are enforced by `{Project}WatchArchitectureTests`, which
scans the source tree, and by `ios/watchos-app/scripts/check-boundaries.sh`, which reads `Package.swift`
and greps every import. `swift-format lint --strict` is the formatting gate. The compliance prompts
(§7.5) scan the same rules and tell the agent to run the mechanical checks first.

---

## 6. Element types and comment syntax

### 6.1 Element mapping

The element set is the Swift column of `_cross_target` `comment-structures/_element_map.toml`, plus the
`view` row that `swift-app` added and **two rows this target adds**: `widget` (a `struct` conforming to
WidgetKit's `Widget`) and `timeline_provider` (a `struct` conforming to `TimelineProvider`). The reason
is the one that added `view`: their sections (`Kind`, `Families`, `Timeline`, `Entries`, `Policy`,
`Placeholders`) are no plain struct's, and putting them in `struct.toml` would force them onto the
snapshot entry too. The request is §9a item 4. `trait_impl` folds into the type header and
`impl-constant` into `static let`, as in `swift-app`.

| swift-app element | watchos-app element | Construct it governs | Comment syntax |
|---|---|---|---|
| `file.toml` | `file.toml` | The header of every `.swift` file in the category | `//` lines with `#`/`##` section lines, before the first `import` |
| `struct.toml` | `struct.toml` | `struct` (snapshots, actions, replies, requests, the store, UiModels, `WatchDependencies`, `AppInfo`, `SnapshotEntry`, fixtures, token holders, the `@main` App); a type conforming to a protocol takes the same template with `Implements:` | DocC `///` |
| `class.toml` | `class.toml` | `class`, `final class`, `@Observable final class` (the four view models, `WatchAppState`, the fakes) | DocC `///` |
| `enum.toml` | `enum.toml` | `enum` (UiState, UiEvent, `WatchRoute`, `WatchGate`, `RelayKind`, `RelayDecision`, `RelayOutcome`, `AppLogField`, `LogEvents`, `{Project}WatchIcons`) | DocC `///` |
| `extension.toml` | `struct.toml` (folded) | `extension` (a protocol conformance written apart from the type) takes the struct template with `Implements:`; the 57-file inventory has no separate `extension.toml` | DocC `///` |
| `protocol.toml` | `protocol.toml` | `Logger`, `ComplicationReloading`, `AppClock` | DocC `///` |
| `method.toml` | `method.toml` | Member functions (`onEvent`, codec methods, mapper methods, store methods, `Logger` methods) | DocC `///` |
| `function.toml` | `function.toml` | Top-level and static functions (`encode`, `decode`, `WatchDependencies.live()`) | DocC `///` |
| `view.toml` | `view.toml` | Any `struct` conforming to `View`: Route, Screen, component, the theme modifier, the complication views | DocC `///` |
| — | `widget.toml` (this target; §9a item 4) | A `struct` conforming to `Widget` | DocC `///` |
| — | `timeline_provider.toml` (this target; §9a item 4) | A `struct` conforming to `TimelineProvider` | DocC `///` |
| `property.toml` | `property.toml` | Stored and computed properties, `@State`/`@Environment`/`@Bindable`, the view-model `state` | one-line DocC above the property (two at most) |
| `case.toml` | `case.toml` | `enum` cases and their associated values, including every `.unknown` | one-line DocC |
| `static-let.toml` | `static-let.toml` | `static let`/`static var` (contract constants, tags, log events, icons) | two-line DocC (`description - justification` / `Used by: …`) |
| `typealias.toml` | `typealias.toml` | `typealias`; the watch declares none and generates no template for it | DocC `///` |

The full template applies by declaration kind regardless of access level. The rust `[private_helpers]`
rule covers only `private` members, `private` top-level functions, a view's `body`, `#Preview`
declarations and protocol-requirement members. Test code is exempt except the file header. A file
header is written for test files too. Fallback: an element whose category folder has no template takes
`comment-structures/composition_root/{element}.toml`, which holds every kind the watch uses, so the
chain terminates; `file.toml` is in every layer.

### 6.2 Rendering rules (`comment-conventions/formatting.toml`)

The per-language comment syntax, the date format, the stakeholder block and the language-neutral section
grammar are `_cross_target`'s and are cited through `[cross_cutting] must_read`, never restated. The line
length is `_rendering.toml`'s Swift row (100 columns); the only restatement allowed is the same value.
`watchos-app`'s `formatting.toml` holds only what is specific to this target:

```toml
[cross_cutting]                    # the only citation mechanism: root-anchored paths, content never restated
must_read = [
  ".code-generation-config/stack/_cross_target/comment-structures/_rendering.toml",                 # block form, headings, stakeholder line, line length per language
  ".code-generation-config/stack/_cross_target/comment-structures/_stakeholder_metadata.toml",      # the eight lines every template includes, and the date format (DD-MMM-YYYY)
  ".code-generation-config/stack/_cross_target/comment-structures/_element_map.toml",               # the Swift rows, plus widget and timeline_provider
  ".code-generation-config/stack/_cross_target/design-rules/comments/cross-language-comments.toml", # every language's comment obligations
]

[watchos_formats]
file_header        = "//"            # one "// " line per line, "#"/"##" section lines as text; no /* */ block
element_doc        = "///"           # DocC; one "/// " line per output line
inline_doc         = "///"           # one line (two at most) for a property or case; two for a static let
body_comment       = "//"            # implementation comments with the prefixes of prefixes.toml
no_block_tags      = true            # no "- Parameter"/"- Returns"/"- Throws": they swallow the stakeholder lines
no_comment_in_json = true            # .xcstrings, .xctestplan, .swift-format, project.pbxproj and .xcscheme
line_length        = 100             # the _rendering.toml Swift value, restated only with the same value
header_blank_lines = 1               # one blank "//" line between the header and the first import

[private_helpers]
applies_to = ["private members and private top-level functions", "a view's body", "#Preview declarations", "protocol-requirement members"]
content    = "One DocC line saying what the helper does; no stakeholder lines"

[test_code]
targets       = ["Tests/"]
module_header = "the full file header: title, description, Provides, Related Files, layer, context, Swift Package, team and the eight stakeholder lines"
exempt_elements = ["test methods and @Test functions", "test fixtures local to the file", "#expect/#require lines"]

[module_header]
fallback = "A file no category template governs (Package.swift, project.pbxproj, Info.plist, entitlements, xcconfig, scripts, .swift-format) takes composition_root/file.toml with the matching [roles] entry"

[domain_expert_defaults]            # the only sanctioned override of mode.toml's 'Product Owner'
lookup_order = ["file_markers", "target", "layer_category", "mode_default"]   # first match wins
mode_default = "config/mode.toml's Product Owner"
[domain_expert_defaults.file_markers]
"Relay"     = "Security Lead"        # the relay contract carries ids and the version
"Snapshot"  = "Security Lead"        # the stored snapshot and its deletion
"Privacy"   = "Security Lead"
[domain_expert_defaults.layer_category]
"presentation/*"  = "Product Owner"
"relay/*"         = "watchOS Platform Lead"
"complications/*" = "Design Lead"
"designsystem/*"  = "Design Lead"
"resources/strings" = "Localization Lead"
"common/*"        = "watchOS Platform Lead"
"testing/*"       = "watchOS Platform Lead"
"composition_root/*" = "watchOS Platform Lead"
```

A file header and an element header, rendered (the lending sample):

```swift
//
// # Renewal Detail Screen
// Renders one pending approval sign-off and collects one explicit decision on the wrist. The deadline
// string comes from the formatter, the status from the relay's decoded spelling, and the confirm
// control from the view model; the screen builds no request and reads no store.
//
// ## Provides
// - `RenewalDetailRoute`: the stateful entry wired by `RootView`
// - `RenewalDetailScreen`: the stateless screen rendered from `RenewalDetailUiState`
//
// ## Related Files
// - `WatchRoute.swift`: the destination the route is registered under
// - `{Project}WatchButton` and `{Project}WatchCard`: the shared primitives
//
// ## Architecture Layer: Presentation (watch)
// ## Bounded Context: renewals
// ## Swift Package: {Project}WatchUI
// ## Team: AI Developer
//
// Created_on: 4th-Nov-2026
// Created_by: Rusty
// … (the eight stakeholder lines)
//
import SwiftUI
```

```swift
/// Applies one user intent from the renewal detail screen to the state and, for a decision, to the relay.
///
/// Purpose: `approveConfirmed` sends one `WatchAction` with `.approved` and enters `waiting`; the
/// reply moves the screen to `decided` or back to `pending` with the mapped message. A second confirm
/// while `waiting` is ignored, so one tap is one action and one `action_id`.
///
/// Parameters:
/// - `event: RenewalDetailUiEvent`: the intent the screen raised (approveConfirmed, declineConfirmed,
///   retryTapped)
///
/// Returns: Void; the result arrives as the next `state` and, for a rejection, as the reply's code.
///
/// Isolation: main actor; the relay call is awaited in the model's own task.
///
/// Created_on: 4th-Nov-2026
/// Created_by: Rusty
/// Updated_on: N/A
/// Updated_by: N/A
/// Reviewed_by: Tech Lead
/// Review_date: N/A
/// Domain_expert: Product Owner
/// Related_tickets: N/A
func onEvent(_ event: RenewalDetailUiEvent) async
```

### 6.3 Stakeholder metadata block

Every element template ends with ONE `[[sections]] type = "include" path =
".code-generation-config/stack/_cross_target/comment-structures/_stakeholder_metadata.toml"` entry,
placed where `swift-app` places order 9, and nothing else: a generator expands it to the eight lines.
Their order, sources (`config:config/developer.toml:…`, `config:config/reviewer.toml:…`, system date),
`config/mode.toml` behaviour and Swift line form (`/// Created_on: {date}`) are `_cross_target`'s. The
`source` key is never overloaded. Placement: the last lines of the DocC block, after every content
section, preceded by a blank `///` line; in a file header, the last `//` lines before the blank line
above the first `import`.

### 6.4 Section sets per element

- `view.toml`: `State:`, `Body:`, `Accessibility:`, `Strings & Tokens:`, `Previews:` (the `swift-app` set, unchanged).
- `widget.toml`: `Kind:` (the one `WidgetKind` constant), `Families:` (which `WidgetFamily` values and why), `Configuration:` (`StaticConfiguration`, no intent), `Timeline:` (which provider and policy), `Placeholders:` (what the system shows before the first entry), `Previews:`.
- `timeline_provider.toml`: `Entries:` (what an entry carries), `Policy:` (why `.never` and what triggers a reload), `Snapshot:` (the `getSnapshot` behaviour), `Placeholders:` (the redacted sample), `Reload Triggers:` (who calls `reloadTimelines`).
- `ViewModels/class.toml`: `UI State:`, `Events Handled:` (one per event), `Relay Operations:` (the sends it may make and their one-at-a-time rule), `Isolation:`, `Cancellation:` (which task is cancelled when), `Error Handling:` (which `RelayError` or reply code becomes which localised text).
- `state`/`enum.toml`: `Cases:`, `Invariants:`, `Stability:` (`Equatable`, `Sendable`), `Initial State:`.
- `relay/contract/struct.toml`: `Fields:`, `Invariants:`, `JSON Keys:` (the snake_case spellings and why explicit `CodingKeys`), `Stability:`.
- `relay/contract/enum.toml`: `Cases:`, `Unknown Handling:` (the `.unknown` case and what the UI does with it), `Stability:`.
- `relay/store/struct.toml`: `Implements:`, `Isolation:`, `File:` (path, name, protection class), `Deletion:` (sign-out, uninstall).
- `relay/codec/struct.toml`: `Implements:`, `Isolation:`, `Limits:` (the 16 KiB cap, the label cap, the pending cap), `Unknown Handling:`.
- `common/logging/*`: `Fields Allowed:` (one entry per `AppLogField` case with its allow-list key), `Never Logged:`.
- `common/*/protocol.toml`: `Requirements:`, `Implementations:`, `Isolation:`.
- Composition root roles: §4.8.

---

## 7. File inventory

Sub-folders keep rust-backend's five names: `folder-structures/`, `design-rules/`,
`code-structures/swift/`, `comment-structures/`, `compliance-test-prompts-for-llm-agent/`. Totals:
**27 + 67 + 33 + 57 + 1 = 185 files**, **66 `rule_id`s** and **70 compliance rows**. The count is this
target's: it has the relay and the widget as two new layers, no preferences, no validation and no
per-feature modules. It is 64% of `swift-app`'s 291, above the research's 42% estimate because that
estimate counted 12 folder-structures and one comment template set per language, while the stack's
per-category folder-structures and per-layer element sets give 27 and 57 (see §7.6 and the report).

### 7.1 `folder-structures/` (27 files)

Same TOML shape as `swift-app`'s category files: `[category] name / layer / description`; `[paths]` with
the emitted target folder and, where a category is shared, more than one; `[files] main_file`;
`[structure] creates_directory / nesting_level / file_per_entity / folder_segment = "{category_dir}"`;
`[examples]`; `[package_template]`; `[swift_target]`. `layer` is one of `presentation`, `relay`,
`complications`, `resources`, `designsystem`, `common`, `testing`, `composition_root` (defined once in
`organization/folder-structure-rules.toml [layer_values]`).

| Group | Files |
|---|---|
| Top level (3) | `module_layout.toml` (the target map of §2.2, `[swift]`: tools 6.2, watchOS 10.0, Swift 6, default isolation, warnings as errors, one package, synchronized folders, the scheme/test plan, the three scripts, the `[watchos]` values read from `artefacts.toml`), `dependency_owner.toml` (the §5.2 table, `[banned]`, `[catalog_fragment]`: no third-party row at launch), `build_logic.toml` (project, xcconfigs, scheme, test plan, bundle ids, the embed phase, version parity, the scripts and recipes) |
| `composition_root/` (3) | `app_target.toml` (the app target's files and roles, the `Info.plist` allowlist, the entitlements, the privacy manifest, the assets), `app_shell.toml` (the shell's files and roles, the four sanctioned relay reads, `WatchDependencies` factories, the two `Platform/` adapters), `widget_extension.toml` (the one extension target, its one file, its bundle id, its plist, the App Group, the 40-line rule) |
| `presentation/` (6) | `screens.toml`, `components.toml`, `viewmodels.toml`, `models.toml`, `constants.toml`, `previews.toml` |
| `relay/` (3) | `contract.toml`, `codec.toml`, `store.toml` |
| `complications/` (1) | `complications.toml` |
| `resources/` (3) | `strings.toml`, `assets.toml`, `privacy_manifest.toml` |
| `designsystem/` (3) | `theme.toml`, `components.toml`, `icons.toml` |
| `common/` (1) | `common.toml` (the logging and platform categories, two code templates) |
| `testing/` (4) | `fixtures.toml`, `snapshots.toml`, `contract_tests.toml`, `architecture_tests.toml` |

### 7.2 `design-rules/` (67 files; 66 `rule_id`s)

`[metadata]`: `rule_id`, `layer`, `category`, `severity`, `applies_to`, `version`; `[rule] name /
description`; the rule tables; `[quick_check]`; `[example]` in Swift. The layer indices are
`_{layer}_rules.toml`; `[cross_cutting] inherit_from` is a one-element list of root-anchored `.toml`
paths, never a bare rule id and never `../`. Every `_cross_target` citation is a `[cross_cutting] must_read` root-anchored `.toml` path,
never restated.

**`_cross_cutting/` (37)**

| File | `rule_id` | Purpose (rule keys) |
|---|---|---|
| `layer-dependencies.toml` | `layer-dependencies` | The §3.2 table; target-level product rules; WatchConnectivity in one file; WidgetKit in two places; `must_read` of `_cross_target` `monorepo-layout.toml [dependency_flow]` |
| `separation-of-concerns.toml` | `separation-of-concerns` | The decision list ("decodes JSON? → relay; decides if a renewal may be approved? → not the watch; formats a deadline? → models/formatting; needs the session? → the shell") |
| `no-inline-literals.toml` | `no-inline-literals` | Text → a catalog key; colour/size/duration/font → tokens; everything else → `Constants/`; the `""` idiom; `[enforcement_mapping]` naming `InlineLiteralTests` |
| `constants-placement.toml` | `constants-placement` | Narrowest scope; the relay caps live in `RelayContract`; the widget kind in `WidgetKind`; the duplicate-value `grep` checks |
| `primitive-wrapping.toml` | `primitive-wrapping` | `ApprovalId` stays typed from the decoder to the action; primitives only in the JSON body and the store envelope; UiModels hold display `String`s |
| `theming.toml` | `theming` | Tokens only; always dark; `Color(`, `Font.system(size:` and raw pt only in `Theme/`; minimum contrast; `Differentiate Without Colour` |
| `accessibility.toml` | `accessibility` | Labels, hints, values, traits; `accessibilityIdentifier` from `Tags`; 44 pt targets; Dynamic Type to AX3 must not clip; VoiceOver order; the two-tap confirm instead of a hold; `isLuminanceReduced` behaviour |
| `localization.toml` | `localization` | The shipped UI locales (product data in `resources/strings.toml`); the watch follows the paired iPhone's language; positional placeholders; plural variations; no concatenation; `FormatStyle` with the app locale; parity test; the relay's label is displayed verbatim and is never re-localised |
| `performance.toml` | `performance` | `[budgets]`: launch ≤ 1.0 s, snapshot decode ≤ 50 ms, store write ≤ 20 ms, resident ≤ 30 MB, envelope ≤ 16 KiB, complication reload ≤ 1 s, on the Apple Watch SE (2nd generation) class device; the tests run in CI and gate at release (S-13) |
| `glance-ux.toml` | `glance-ux` | A watch surface shows one thing in two lines; no scrolling on the glance; the top item only; the decision is one confirmation away; the outcome is shown before the screen closes; the screen never lies about a stale snapshot |
| `security-and-privacy.toml` | `security-and-privacy` | No secret, token, key or PII; the snapshot's fields (counts, ids, a short object label, a status, a deadline, a correlation id); the label cap and the "never a person name" rule; the store's protection and deletion; the complication shows no personal value; the app's manifest declares no tracking |
| `app-review-policy.toml` | `app-review-policy` | The watch is reviewed with the iOS app; one App Store record; no permission prompt, no background mode and no usage description on the watch; each entitlement justified (the App Group only); the complication's content; the version parity |
| `relay-contract.toml` | `relay-contract` | The envelope (`contract_version`, `kind`, `body`), the five kinds, the five body schemas, the 16 KiB cap, the label cap, the pending cap, the reply timeout, the fixture's shape and location, the two tests that read it, the additive rule and the unknown rule |
| `relay-session.toml` | `relay-session` | Activation (`isSupported`, `default`, `delegate`, `activate`), `updateApplicationContext` for the snapshot, `transferUserInfo` for events/actions/replies, `sendMessage` with reply when reachable, the reachability chip, the one-send-at-a-time rule, the queued fallback, no local outbox, the background-task completion and its timeout |
| `complications.toml` | `complications` | The two families, the snapshot timeline and `.never`, the `reloadTimelines` call sites, the placeholder, the caps, `containerBackground`, no action and no session in the widget |
| `notifications.toml` | `notifications` | Phone-owned and forwarded: no scheduler, no permission request, no APNs token, no `WKNotificationScene`; a forwarded notification's action runs the phone's delegate; the watch only displays it; the compliance grep |
| `external-libraries.toml` | `external-libraries` | Apple's frameworks only; the "no third-party package at launch" rule; what an adoption would need (a ledger row, a decision, a change here) |
| `dependencies/external-dependency-wrapping.toml` | `external-dependency-wrapping` | The firewall of §5: one owner target per framework; the facade rule; enforcement by SwiftPM, the architecture tests and `check-boundaries.sh` |
| `error-handling.toml` | `error-handling` | `RelayError` and the reply codes → `ErrorMessageMapper` → a localised text; a `CancellationError` is rethrown; a retryable error offers Retry; an unknown code shows the generic text and the correlation reference; log once with `correlationId` and `errorCode` |
| `naming/file-naming.toml` | `file-naming` | PascalCase file = primary declaration; the multi-declaration exceptions; config spelling vs `{category_dir}`; test file suffixes; asset names; String Catalog key form |
| `naming/type-naming.toml` | `type-naming` | `{Screen}Route/Screen/ViewModel/UiState/UiEvent`, `{Name}UiModel`, `{Name}UiMapper`, `{Name}Formatter`, `Fake{Name}`, `WatchRoute`, `WatchGate`, `Relay{Kinds}`, the `{Project}Watch` prefix, no `Manager/Helper/Util/Service/Coordinator` |
| `naming/function-naming.toml` | `function-naming` | `body`; `onEvent`; `on{Noun}{Verb}` closures; event cases as intents (`approveConfirmed`, `declineConfirmed`); `make{Name}` factories; `@Test` display names in the given/when/then form |
| `organization/folder-structure-rules.toml` | `folder-structure-rules` | §2 in rule form: the target map, `[layer_values]`, folder = `{category_dir}`, the test layout, what the shell may hold, forbidden layouts (`domain/`, `data/`, `utils/`, a per-screen module) |
| `organization/module-communication.toml` | `module-communication` | The screens never import each other; state through `WatchAppState` and the store; cross-surface moves through `WatchRoute`; no `NotificationCenter` bus and no singleton |
| `organization/new-project-setup.toml` | `new-project-setup` | The steps to stand up the build: the package manifest, the xcconfigs, the project and the workspace, the scheme and test plan, the first library target, the app target, the widget target, the embed, the CI job |
| `organization/swift-package-conventions.toml` | `swift-package-conventions` | The shape of `Package.swift` (one package, one platform, one product per target, resources processed, no versioned Apple frameworks), the one `swift-tools-version`, and the check `check-manifests.sh` runs |
| `organization/xcode-project-conventions.toml` | `xcode-project-conventions` | What the project may hold (two targets, synchronized folders, one package reference, the scheme), what lives in the xcconfigs, the embed phase, and the rule that `project.pbxproj` is committed and never regenerated |
| `patterns/observation.toml` | `observation` | `@Observable @MainActor final class`, `private(set) var state`, `func onEvent`, SwiftUI reads properties directly; no `ObservableObject`/`@Published`; `@State` owns the model in a Route; `@Bindable` only for a two-way control; state is a value |
| `patterns/concurrency.toml` | `concurrency` | Main actor by default; structured concurrency only; `.task(id:)` owns the lifetime; cancellation propagates and `CancellationError` is rethrown; `Task.detached` and `DispatchQueue` banned; `Sendable` models; one send at a time |
| `patterns/dependency-injection.toml` | `dependency-injection` | `WatchDependencies` (one struct, `live()`/`test` factories), constructor injection, `@Environment(\.watchDependencies)` in the shell only; no container, no service locator |
| `patterns/navigation-pattern.toml` | `navigation-pattern` | `NavigationStack(path: [WatchRoute])` owned by `WatchAppState`; `navigationDestination(for:)` in `RootView`; no `NavigationLink(destination:)`, no string routes; the back stack is not persisted |
| `patterns/lifecycle.toml` | `lifecycle` | `scenePhase` applies the store on `.active`; `isLuminanceReduced` hides the controls on the detail screen; a memory warning drops previews only; no work is started that cannot be cancelled |
| `type-system/exhaustive-enums.toml` | `exhaustive-enums` | A `switch` over a relay enum is exhaustive with `.unknown` handled explicitly; `if case`/`guard case` for one case; no stringly-typed state; `RawRepresentable` only for the JSON spelling |
| `comment-conventions/formatting.toml` | `comment-conventions` | The file of §6.2 |
| `comment-conventions/prefixes.toml` | `comment-prefixes` | `TODO`, `FIXME`, `NOTE`, `WARNING`, `PERF`, `SECURITY` with the date and owner: `// TODO(4th-Nov-2026): …` |
| `comment-conventions/inline-comments.toml` | `inline-comments` | Why, not what; `// MARK: -` only in a file with more than one declaration group; no commented-out code |
| `comment-conventions/none-vs-na.toml` | — (no `rule_id`) | `None` for an absent type/parameter, `N/A` for a field the mode does not fill, extended with the watch's section names |

**`presentation/` (7)**

`_presentation_layer_rules.toml` (`presentation`: the layer index, allowed frameworks, the file-per-
declaration rule, the preview rule), `screens.toml`, `components.toml`, `viewmodels.toml`, `models.toml`,
`constants.toml`, `previews.toml` — one per §4.1 category, each with the §7.2 key set, `[quick_check]` and a Swift
example (`RenewalDetailRoute`, `RenewalRow`, `RenewalDetailViewModel`, `PendingRenewalUiModel`,
`RenewalDetailTags`, `RenewalDetailPreviews`).

**`relay/` (4)**

`_relay_layer_rules.toml` (`relay`: the layer index, no WatchConnectivity, Foundation only, the envelope
is the layer's public edge), `contract.toml` (`RelayContract`, `WatchSnapshot`, `RelayKind`), `codec.toml`
(`RelayCodec`, `RelayError`), `store.toml` (`SnapshotStore`).

**`complications/` (2)**

`_complications_layer_rules.toml` (`complications-layer`: the layer index; read-only, no action, no session, the two families),
`complications.toml` (`SnapshotWidget`, `SnapshotTimelineProvider`).

**`resources/` (4)**

`_resources_rules.toml` (`resources`: catalogs only, no `NSLocalizedString`, the key rules, parity), then
`strings.toml`, `assets.toml`, `privacy_manifest.toml`.

**`designsystem/` (4)**

`_designsystem_rules.toml` (product-agnostic, no relay imports, tokens/primitives/icons only, every
component previewed), `theme.toml`, `components.toml`, `icons.toml`.

**`common/` (3)**

`_common_rules.toml` (technical only, no UI, Foundation only, tests use `{Project}WatchTesting`),
`logging.toml`, `platform.toml`.

**`testing/` (5)**

`_testing_rules.toml` (fakes not mocks, the snapshot coverage rule, the contract fixture rule, the
architecture suite, naming, no flaky sleeps), `fixtures.toml`, `snapshots.toml`, `contract_tests.toml`,
`architecture_tests.toml`.

**`composition_root/` (1)**

`_composition_root_rules.toml` (`composition-root`: wiring only, the four sanctioned reads of §2.5, the
gate order, `WatchDependencies` provides the graph, the extension delegate completes every task, the
plist/entitlements allowlists, the privacy manifest, no logic in the app target).

### 7.3 `code-structures/swift/` (33 files)

Keep rust-backend's file shape: `[metadata] category / layer / description` + `swift_type`, `[formatting]`
(4 spaces, trailing commas, 100 columns, `comment_style = "docc"`), `[template] access / name_pattern /
mutability`, `[attributes]` (`@MainActor`, `@Observable`, `@State`, `@Binding`, `@Environment`,
`@WKExtensionDelegateAdaptor`, `@main`, `Sendable`), `[properties]`, `[methods]`, `[concurrency]`,
`[imports]` with `[imports.rules]` and `[imports.ordering]`, `[documentation] comment_structure_ref`,
`[examples] output_example` with a complete commented file.

| Path | Files |
|---|---|
| `composition_root/_template/` (12) | `application.toml`, `app_shell.toml`, `widget_bundle.toml`, `extension_delegate.toml`, `technical_adapter.toml`, `info_plist.toml`, `entitlements.toml`, `privacy_manifest.toml`, `xcconfig.toml`, `package_manifest.toml`, `xcode_project.toml`, `test_plan.toml` |
| `presentation/_template/` (6) | `screens.toml` (Route + Screen), `components.toml`, `viewmodels.toml` (view model + UiState + UiEvent), `models.toml` (UiModel + mapper + formatter), `constants.toml`, `previews.toml` |
| `relay/_template/` (3) | `contract.toml`, `codec.toml`, `store.toml` |
| `complications/_template/` (1) | `complications.toml` (Widget + timeline provider + entry + the two views) |
| `designsystem/_template/` (3) | `theme.toml`, `components.toml`, `icons.toml` |
| `common/_template/` (2) | `logging.toml`, `platform.toml` |
| `resources/_template/` (2) | `strings.toml`, `assets.toml` (the app's `App/PrivacyInfo.xcprivacy` uses `composition_root/_template/privacy_manifest.toml`) |
| `tests/_template/` (4) | `contract_test.toml`, `snapshot_test.toml`, `architecture_test.toml`, `unit_test.toml` |

The four `tests/_template` files, the twelve `composition_root/_template` files and the 17 category
templates (6 presentation, 3 relay, 1 complications, 3 designsystem, 2 common, 2 resources) make the 33. `comment_structure_ref` for every
presentation template is `comment-structures/presentation/`, for every relay template
`comment-structures/relay/`, and so on (§7.4); the folder is resolved from the target root, so the same
one-element-set-per-layer rule holds for every category in the layer. The two `resources/` code templates
(`strings.toml`, `assets.toml`) describe a String Catalog and an asset catalog, which carry no comment
block: they keep the ref for shape, set `use_comment_structure = false` and `elements = []`, and the only
`resources/` comment template is the privacy-manifest `file.toml` of §7.4.

### 7.4 `comment-structures/` (57 files)

One element set per layer, not per category: the watch has no per-feature modules, and a category with a
different section set would only repeat the layer's `file.toml`, `view.toml` and `struct.toml`. Each file
carries `[metadata] layer / category / element_type / comment_format / line_prefix / placement /
description` and ordered `[[sections]]` (`order`, `name`, `required`, `type`, `description`,
`validation = "min_length:N"` with the unit stated, `allow_none`/`allow_na`, `example`), followed by the
single `include` entry of §6.3.

| Folder | Elements | Count |
|---|---|---|
| `presentation/` | file, view, struct, class, enum, method, function, property, case, static let | 10 |
| `relay/` | file, protocol, struct, enum, method, function, property, case, static let | 9 |
| `complications/` | file, widget, timeline_provider, struct (the entry), view | 5 |
| `designsystem/` | file, view, struct, enum, property, static let | 6 |
| `common/` | file, protocol, struct, enum, method, case, property, static let, function | 9 |
| `testing/` | file, class, struct, enum, function, method | 6 |
| `resources/` | file (the privacy manifest) | 1 |
| `composition_root/` | file (with `[roles]` of §4.8), struct, class, enum, protocol, method, function, view, property, case, static let | 11 |
| **total** | | **57** |

No element template is generated for code the comment rules exempt: `#Preview` files get their file
header only, a view's `body` takes the one-line `[private_helpers]` form, and a String Catalog takes
none. Fallback: a layer folder → `composition_root/{element}.toml`; `composition_root/` holds every kind
the watch uses, so the chain terminates. Test code: the full file header.

### 7.5 `compliance-test-prompts-for-llm-agent/` (1 file)

`design-rules-compliance-prompts.md`: scan roots for `ios/watchos-app/` (`App/`, `Sources/`, `Tests/`,
`Widgets/`, `Package.swift`, `Config/`, `scripts/`, `{Project}Watch.xcodeproj/project.pbxproj`), the
shorthand `U/{category_dir}/` for the UI's categories, the table `| Rule ID | Description | Compliance
Scan Prompt |` with one row per `rule_id` of §7.2 (66 rows) plus four rows that cite `_cross_target` rules
the watch must honour: `model-opacity` (the `[grep_patterns]` scan over `ios/watchos-app/{App,Sources,Widgets}`
including the catalogs, with `agent`/`assistant` exempt), `project-identity` (the exit code of `just
rename-check`; a match passes only inside a `[enforcement]` position, which this row cites and never
restates), `feature-scope` (every watch surface the product lock names exists, and no phase-2 surface is
present) and `security-privacy` (the `[play_policy]` scope does not bind the target; the scan covers the
privacy manifest, the absence of a tracking key, the absence of any `NS*UsageDescription`, and the
snapshot's field set). That is 70 rows. A "mechanical checks first" paragraph tells the agent to run
`just lint`, `just test` and `just check-boundaries` before manual scanning.

### 7.6 No `shared/_template` mirror

**No.** The watch has no per-feature module set and no second template group: the presentation layer is
one target, the relay one, the complications one. A mirror would duplicate the same 17 category
templates. The registry row's `mirror = false` (S-16) records it.

---

## 8. Depth calibration

| Sub-folder | Match these files in depth and shape | Section types this target needs that `swift-app` lacks |
|---|---|---|
| `folder-structures/` | `stack/swift-app/folder-structures/presentation/screens.toml` (category file: `[category]`, `[paths]`, `[files]`, `[structure]`, `[examples]`, `[package_template]`), `stack/swift-app/folder-structures/module_layout.toml` (the `[swift]` block), `stack/rust-backend/folder-structures/dependency_owner.toml` (owner table with consumers and not-owned lists) | `[watchos]` in `module_layout.toml` (platform, simulator, the two bundle ids), `[embed]` in `build_logic.toml`, `[extension]` in `widget_extension.toml`, `[fixture]` in `relay/contract.toml`, `[store]` in `relay/store.toml` |
| `design-rules/_cross_cutting/` | `stack/swift-app/design-rules/_cross_cutting/layer-dependencies.toml` (per-layer tables with one key schema), `no-inline-literals.toml` (forbidden/required pairs, exceptions, `[agent_instructions]`, a long example), `constants-placement.toml` (decision matrix, verification commands), `dependencies/external-dependency-wrapping.toml` (invariant, owner table, enforcement) | `[budgets]` (performance), `[kinds]` and `[body_schemas]` (relay-contract), `[session]` and `[background]` (relay-session), `[families]` and `[timeline]` (complications), `[grep]` (notifications), `[locales]`, `[enforcement_mapping]` |
| `design-rules/{layer}/` | `stack/swift-app/design-rules/presentation/screens.toml` and `relay`'s sibling (category rule: `[metadata]`, `[cross_cutting] inherit_from`, `[{category}_rules]` with 6–10 keyed rules, `[quick_check]`, `[example]` with a complete sample) | `[stability_rules]`, `[isolation_rules]`, `[unknown_rules]` in the relay categories; `[family_matrix]` in `complications.toml`; `[test_expectations]` per category |
| `code-structures/swift/` | `stack/swift-app/code-structures/swift/features/_template/presentation/screens.toml` (metadata, formatting, template, attributes, parameters, methods, imports, documentation, a long commented `output_example`), `composition_root/_template/root_scene.toml` | `[attributes]` for `@WKExtensionDelegateAdaptor`, `@main`, `@Observable`; `[parameters]` ordering for views; `[json_keys]` in the relay templates; `[timeline]` in the complications template; `[plist]`/`[xcconfig]` tables |
| `comment-structures/` | `stack/swift-app/comment-structures/features/_template/presentation/screens/view.toml` (content sections with minimum word counts and rich examples), `.../viewmodels/class.toml`, `stack/swift-app/comment-structures/composition_root/file.toml` (`[roles]` + `[role_requirements]` + complete examples), `.../static-let.toml` (the two-line pattern) | `widget.toml` (`Kind`, `Families`, `Timeline`, `Placeholders`), `timeline_provider.toml` (`Entries`, `Policy`, `Snapshot`, `Reload Triggers`), `relay/struct.toml` (`JSON Keys`, `File`, `Deletion`), `relay/enum.toml` (`Unknown Handling`) |
| `compliance-test-prompts-for-llm-agent/` | `stack/swift-app/compliance-test-prompts-for-llm-agent/design-rules-compliance-prompts.md` (scan roots, the shorthand, one table row per rule, the master prompt) | rows for the relay contract and the complication families, the four `_cross_target` citation rows, and the "mechanical checks first" paragraph |

**Word minimums.** Each template copies the per-section `validation` values of the `swift-app` template
its element maps to, section by section, and states the unit: `min_length:N` counts words for prose;
the `static-let.toml` section `validation = "min_length_per_line:30"` counts characters; inline docs are at least 10
words within one DocC line that wraps onto a second at most. Analogue pairs (our file ← the
`stack/swift-app/comment-structures/` file it copies): `presentation/class.toml` ←
`features/_template/presentation/viewmodels/class.toml`; `presentation/method.toml` ←
`.../viewmodels/method.toml`; `presentation/view.toml` ← `.../screens/view.toml`; `relay/struct.toml` ←
`core/_template/preferences/contracts/struct.toml`; `relay/enum.toml` ←
`core/_template/common/logging/enum.toml`; `relay/method.toml` ← `core/_template/preferences/storage/method.toml`;
`common/protocol.toml` ← `core/_template/preferences/contracts/protocol.toml`; `complications/view.toml` ←
`features/_template/presentation/screens/view.toml`, and `complications/widget.toml` /
`timeline_provider.toml` ← `core/_template/testing/snapshots/struct.toml` for their struct sections;
every `file.toml` ← the analogue category's `file.toml`.

| New section | Minimum | Unit |
|---|---|---|
| `Kind`, `Families`, `Configuration`, `Timeline`, `Placeholders` (widget) | 20 | words each |
| `Entries`, `Policy`, `Snapshot`, `Reload Triggers` (timeline provider) | 25 | words each |
| `JSON Keys`, `File`, `Deletion`, `Limits`, `Unknown Handling` (relay) | one entry per key/limit/unknown; 10 | words per entry when prose |
| `Relay Operations` (view model) | one entry per send; 10 | words per entry |
| `Strings & Tokens`, `Previews` (view) | one list entry per key/token/preview; 10 | words per entry when prose |
| `State`, `Body`, `Accessibility` (view) | 25 | words |
| `UI State`, `Isolation`, `Cancellation`, `Error Handling` (view model) | 25 | words |
| `Fields Allowed`, `Never Logged` (logging) | one entry per field; 6 | words per entry |

**Performance budgets.** The watch has no baseline profile, and the `XCTest` metrics are not a hosted
runner's gate: watchOS launch is dominated by the system, and a simulator timing would not predict a
device. So the budgets of `performance.toml [budgets]` are measured on the reference device (Apple Watch
SE 2nd generation class) at release, recorded in `artefacts.toml [watchos] release_check`, and the CI
job runs the unit/snapshot suites only. A regression is a new ledger row or a release-gate failure, never
a silently raised number. The one measurement a unit test can make is the snapshot's encoded size and
decode time on the simulator, and the contract test asserts both against the caps.

---

## 9. Boundary obligations (from `stack/_cross_target/`)

The 20 verdicts below are the proposal for onboarding step 4. Sixteen bind `watchos-app`; four exclude
it at file level. Four of the inner-scope exclusions are from safety-critical scopes (`redaction:redaction_points`,
`security-privacy:play_policy`, `cross-workspace-owners:banned.rust_workspaces` and
`cross-workspace-owners:banned.android_manifests`), and S-20 does not name a scope; §9a requests
**S-23** to record them,
mirroring S-7 for the two Swift targets. Until that row is written, `check_config.py` will reject those
four inner-scope verdicts, as it should. The sweep itself is one script, `stack/scripts/add_target_verdicts.py`
(S-16), over these 20 files and their inner scopes; the other targets' design-rules files keep the id
lists they were generated with and are not swept.

### 9.1 The 20 file verdicts

| # | File (`rule_id`) | Verdict | One-line reason |
|---|---|---|---|
| 1 | `_cross_target_rules.toml` (`cross-target-rules`) | **binds** | Every registry id is in its `binds` and `excludes = {}`; the watch joins by `[onboarding]` like every target, and its `[onboarding]` line at `:212` is where a new target is added |
| 2 | `comments/cross-language-comments.toml` (`cross-language-comments`) | **binds** | The watch's Swift files carry the DocC and file-header blocks; `[metadata.excludes]` gains nothing |
| 3 | `contracts/c-abi-contract.toml` (`c-abi-contract`) | **excludes** | No C ABI, no Rust and no `{c_prefix}_*` symbol in the watch; it links no `sdk/` artefact (S-20; §9.2.4, `_cross_target` D19) |
| 4 | `contracts/error-code-registry.toml` (`error-code-registry`) | **binds** | The watch uses registry codes verbatim for a transport or SDK failure (`OFFLINE`, `UNAUTHENTICATED`, `TOKEN_EXPIRED`, `RATE_LIMITED`) and invents none; a sign-off's terminal state is the relay's own `reason` enum, not a code |
| 5 | `contracts/model-opacity.toml` (`model-opacity`) | **binds** | The watch's code, catalogs and complications carry outcomes only; `[grep_patterns]` binds because its roots are scanned |
| 6 | `contracts/shared-vocabularies.toml` (`shared-vocabularies`) | **binds** | The relay's status/decision/outcome spellings are the wire spellings, mirrored by one test against the fixture; the watch declares no second type |
| 7 | `contracts/uniffi-contract.toml` (`uniffi-contract`) | **excludes** | It links no generated Swift and no `{Project}Core.xcframework`; no `.watchOS` platform is added to `swift-sdk` (S-20; §9.2.3, `_cross_target` D19) |
| 8 | `contracts/versioning-compatibility.toml` (`versioning-compatibility`) | **binds** | The relay envelope carries `RELAY_CONTRACT_VERSION = 1` and the additive rule; §9a adds the `relay` seam row |
| 9 | `contracts/wire-contract.toml` (`wire-contract`) | **excludes** | No HTTP or WebSocket client; the phone's SDK is the one device-side client of `/api/v1` and the watch speaks only the relay (L-07; §9.2.1, D3) |
| 10 | `naming/naming-translation.toml` (`naming-translation`) | **binds** | The watch's Swift type and member spellings follow the `swift` column; the relay's JSON field names are its `json` spelling |
| 11 | `naming/project-identity.toml` (`project-identity`) | **binds** | The watch writes the identity only as tokens; §9a adds position 15 for `{Project}Watch*`, the two bundle ids and the App Group |
| 12 | `observability/observability-correlation.toml` (`observability-correlation`) | **binds** | The watch logs the allow-list fields (the phone's correlation id, status, error code, duration, action kind), never mints one, and ships no telemetry |
| 13 | `organization/contracts-workspace.toml` (`contracts-workspace`) | **excludes** | No Cargo workspace and no `contracts/` crate under `ios/watchos-app/`; the relay's vocabulary comes from the fixture (S-20; §3.1) |
| 14 | `organization/cross-workspace-owners.toml` (`cross-workspace-owners`) | **binds** | The framework and library bans reach the watch's code; `[banned.single_client_path]` binds it because it holds no HTTP client |
| 15 | `organization/generated-artefacts.toml` (`generated-artefacts`) | **binds** | The watch generates nothing at build time; the relay fixture is hand-authored, committed, and its parity test is the drift check |
| 16 | `organization/monorepo-layout.toml` (`monorepo-layout`) | **binds** | The watch has its `[dependency_flow.edges]` entry, its root under the `ios/` tree entry, and its build-time embed edge; `[android_build]` excludes it |
| 17 | `principles/principle-matrix.toml` (`principle-matrix`) | **binds** | P1–P13 apply in the watch's idiom; each `[[principles]]` row binds it |
| 18 | `product/feature-scope.toml` (`feature-scope`) | **binds** | Every watch surface traces to a product feature; the product lock needs a watch module/feature row (product data) |
| 19 | `security/redaction.toml` (`redaction`) | **binds** | The watch redacts what it logs and never logs a label or a PII class; `[redaction_points]` excludes it because the two points are rust-sdk and the backend |
| 20 | `security/security-privacy.toml` (`security-privacy`) | **binds** | No secret, token or PII in the watch; the committed-file scans cover `ios/`; `[play_policy]` excludes it because it has no Android manifest or Play surface |

### 9.2 The inner scopes of the files that bind it

| File | Table | Verdict | One-line reason |
|---|---|---|---|
| `monorepo-layout` | `[android_build]` | **excludes** | The watch builds with SwiftPM and Xcode, never with the Gradle build (S-20; §2.1) |
| `cross-workspace-owners` | `[banned.rust_workspaces]` | **excludes** | `ios/watchos-app/` has no `Cargo.toml`; it links no Rust and no SDK (**S-23**; L-110; §3.1) |
| `cross-workspace-owners` | `[banned.model_provider]` | **binds** | No provider SDK or model call in the watch |
| `cross-workspace-owners` | `[banned.any_client]` | **binds** | No ads, push, analytics, crash-reporting or payment-provider SDK in the watch |
| `cross-workspace-owners` | `[banned.single_client_path]` | **binds** | No HTTP, WebSocket or gRPC client; the relay is the only transport (L-07, S-20) |
| `cross-workspace-owners` | `[banned.android_manifests]` | **excludes** | No `AndroidManifest.xml` under `ios/watchos-app/` (**S-23**; L-110; §1.3) |
| `model-opacity` | `[grep_patterns]` | **binds** | The provider and model word scan covers the watch's roots |
| `security-privacy` | `[play_policy]` | **excludes** | No Android manifest or Play surface on watchOS; **S-23**, mirroring S-7 |
| `redaction` | `[redaction_points]` | **excludes** | The two points are rust-sdk and the backend; the watch holds none; **S-23**, mirroring S-7 |
| `principle-matrix` | each `[[principles]]` row | **binds** | All thirteen rows bind the watch; P9 and P11, which exclude `_cross_target` and `c-lib`, gain nothing else |

### 9.3 The boundary obligations in prose

| Concern | What `watchos-app` must honour | Who owns the artefact |
|---|---|---|
| Relay contract | One `contract_version`, one envelope, five kinds, one JSON fixture read by both test targets; additive within version 1; unknown enum values explicit; a 16 KiB cap; no second contract | this target (`relay-contract.toml`, `relay/contract`) and `swift-app` (the phone's encoding; §9a) |
| Wire contract | Never implemented or named: no wire DTO, route, header, JSON body of the backend, `PROTOCOL_VERSION`, base URL or client | rust-backend + the `contracts/` crates; swift-sdk exposes them to the phone |
| Model opacity | No model, provider, prompt, token, cost or routing concept in code, catalogs, logs or complications; the `[grep_patterns]` row scans the watch's roots | `_cross_target` publishes the patterns; the watch enforces them in its strings and code |
| UniFFI and C ABI | Not visible: no `uniffi`, no generated Swift, no `.xcframework`, no `{c_prefix}_*` symbol and no C header | rust-sdk / swift-sdk; c-lib for C |
| Versioning | The relay's one number is `RELAY_CONTRACT_VERSION`; the watch refuses a version it does not know and shows the `contractMismatch` gate; a new optional field is additive; a removed or renamed field is a version bump | this target; the phone writes the same number (§9a) |
| Security and privacy | No secret, token, key or PII; the snapshot's field set; the label cap and the "never a person name" rule; the store's `.complete` protection, backup exclusion and deletion; the complication shows no personal value; no tracking | `_cross_target` owns the policy; the watch owns its rendering, store and permission-free posture |
| Observability | The phone's `CorrelationId` arrives in the snapshot and every reply, appears in every watch log line and on About as the reference; only the allow-list fields; OSLog in debug; no telemetry and no vendor SDK | `_cross_target` owns the id format and field names; the phone mints the id; the watch logs and displays |
| Shared vocabularies | Consumed, never mirrored: the relay's status, decision, outcome and event spellings are the fixture's; the ids (`ApprovalId`, `CorrelationId`) arrive as text and stay typed in the UI; every enum handles `unknown` | `_cross_target` owns the vocabulary; the fixture carries the watch's subset; the watch's `RelayCodec` mirrors it |
| Notifications | Phone-owned and forwarded: no scheduler, no permission request, no APNs token, no notification code; a forwarded notification's action is the phone's; the watch only displays it | `_cross_target` D34; `swift-app` (the phone's delegate); the watch's `notifications.toml` |
| Complications | A snapshot plus `reloadTimelines`; two families at launch; `.never`; the phone's 50-a-day transfer only for a high-value change; no action and no session in the widget | this target (`complications.toml`); the phone chooses a high-value transfer (§9a) |
| Background | No scheduled refresh; every `WKWatchConnectivityRefreshBackgroundTask` completed exactly once, when `hasContentPending` is false or the timeout expires; a wake is a bonus | this target (`relay-session.toml`, `WatchSessionClient`) |
| App Review declarations | The watch is reviewed with the iOS app; one record and one build; no permission prompt, no background mode, no usage description; the App Group is the only entitlement; the privacy manifest declares no tracking | this target (`app-review-policy.toml`); `swift-app` owns the iOS record |
| Product feature scope | Every watch surface the product lock names exists; a phase-2 surface is recorded and not generated; a new surface is a new Route/Screen pair and a product row | the product layer (the feature lock and the watch module row); this target renders |
| Build infrastructure | `Package.swift`, the project, the workspace, the xcconfigs, the scheme and test plan are this target's; the iOS app gains only the workspace reference and the embed phase; the repo adds the registry row, the edge, the build and the job | this target; `swift-app` (§9a); `_cross_target` (the registry and CI) |
| Comment artefacts | Element map rows (`widget`, `timeline_provider`), rendering rules, the stakeholder block: cited through `must_read` and the `include` entry, never restated | `_cross_target` |

### 9a. Change requests for onboarding steps 3 to 6

These were change requests; the branch applies those that do not wait for activation. Each changes a file this blueprint does not own; the line numbers are the 4th-Nov-2026 writing, and the named table or key is authoritative where one is given.

**1. The registry row** — `repo.toml`, after `[targets.swift-app]` (`repo.toml:149-160`):

```toml
[targets.watchos-app]
# The SwiftUI watchOS companion (S-16, S-20; watchos-app.md revision 2): one SwiftPM package, one
# Xcode project and its WidgetKit extension at ios/watchos-app/, embedded in the iOS app at archive
# time (build-time edge swift-app -> watchos-app, no source edge) and reaching the backend only
# through the phone (single client path, L-07). status = "active": the folder was generated on 5th-Nov-2026.
roots = ["ios/watchos-app/"]
languages = ["swift"]
builds = ["watchos"]
status = "active"
mirror = false
```

**2. The `[tree]` entry** — no new root entry: `ios/` is already listed (`repo.toml:193`) and
`ios/watchos-app/` starts with it. `repo.toml:215` (the `"ios/"` description) gains `and watchos-app
(ios/watchos-app/, one SwiftPM package, one Xcode project and one WidgetKit extension, S-16 and S-20;
not scaffolded yet)`.

**3. The dependency edges** — `design-rules/organization/monorepo-layout.toml`:

| Line | Today | Change |
|---|---|---|
| `:154` | `swift-app = ["swift-sdk"]` | add, after it, `watchos-app = []` with a comment: no first-party source dependency; the relay fixture is a test-time read, not an edge |
| `:124-128` | `build_time_reads = [...]` | add, after the list, a `[dependency_flow]` `build_time_edges` list with one row: `{ from = "swift-app", to = "watchos-app", kind = "embed", what = "the built {Project}Watch.app under the archive's Watch/ folder", via = "a target dependency and an Embed Watch Content phase in ios/swift-app/{Project}.xcodeproj, with the watch project listed in ios/swift-app/{Project}.xcworkspace", decision = "S-20", why_not_a_source_edge = "[dependency_flow.edges] keeps watchos-app = []" }` |
| `:160` | `[forbidden_edges]` | add `watchos_to_backend = "ios/watchos-app/ -> backend/ is forbidden; the watch has no HTTP client (L-07, S-20)"`, `watchos_to_sdk = "ios/watchos-app/ -> sdk/, contracts/, c/ or workers/ is forbidden as a source or SwiftPM path; the watch links no generated type and no XCFramework (S-20, _cross_target D19)"`, and `watchos_to_swift = "ios/watchos-app/ -> ios/swift-app/ or ios/swift-sdk/ is forbidden as a source or SwiftPM path; the relay fixture is the shared contract (S-20)"` |
| `:191` | `ios_source_edges` | extend with `ios/watchos-app/ -> ios/swift-app/, ios/swift-sdk/, sdk/, backend/, contracts/ or workers/ is forbidden as a source or SwiftPM path; its only edge is the build-time embed, a [dependency_flow] build_time_edges row` |
| `:47` | `[invariant].single_client_path` names rust-sdk and the react-web user web app | add the browser extension as the third client and the watch as relay-only: "the watchOS companion holds no client and reaches the backend only through the phone's relay (L-07, S-20)" |
| `:227-234` | `[android_build.excludes]` | add `watchos-app = "§2.1, S-20: ios/watchos-app/ builds with SwiftPM and Xcode, never with the Gradle build"` |
| `:118-122` | `test_time_reads` | add two rows: the relay fixture (readers `ios/swift-app/Tests/{Project}AppShellTests/Platform/WatchRelayTests.swift` and `ios/watchos-app/Tests/{Project}WatchRelayTests/Contract/**`), and `.code-generation-config/product/contracts/observability.toml [log_field_allowlist]` (reader `ios/watchos-app/Tests/{Project}WatchCommonTests/Logging/LogFieldParityTests.swift`) |

`scripts/check_boundaries.sh` (`:441-447`) gains the watch's package check in the iOS block, and `:459`'s
`git ls-files 'ios/*'` loop already covers `ios/watchos-app/`; the script reads `build_time_edges` and
fails an embed the list lacks.

**4. The verdict edits and the `[coverage]` cells** — the 20 files of §9.1, by line (append
`"watchos-app"` to `binds`, or add one exclusion entry with the reason §9.1/§9.2 gives):

| File:line | Edit |
|---|---|
| `_cross_target_rules.toml:17` | append to `binds`; the index's `[scope_convention] registry` at `:172` lists all sixteen, and `[onboarding]` at `:212` drops the stale "the two Swift rows stay later" |
| `comments/cross-language-comments.toml:14` | append to `binds` |
| `contracts/c-abi-contract.toml:19` | add to `[metadata.excludes]`: `watchos-app = "S-20; §9.2.4, _cross_target D19: the watch links no sdk/ artefact and no C header"` |
| `contracts/error-code-registry.toml:17` | append to `binds` |
| `contracts/model-opacity.toml:18` and `:102` | append to the file's and `[grep_patterns]`'s `binds` |
| `contracts/shared-vocabularies.toml:18` | append to `binds`; the projection text is in the coverage table below |
| `contracts/uniffi-contract.toml:21` | add to `[metadata.excludes]`: `watchos-app = "S-20; §9.2.3, _cross_target D19: no generated Swift, no XCFramework and no .watchOS platform"` |
| `contracts/versioning-compatibility.toml:14` | append to `binds`; the `relay` seam row is item 5 |
| `contracts/wire-contract.toml:22` | add to `[metadata.excludes]`: `watchos-app = "S-20; §9.2.1, D3, L-07: no HTTP or WebSocket client; the phone's SDK is the device-side client and the watch speaks only the relay"` |
| `naming/naming-translation.toml:18` | append to `binds` |
| `naming/project-identity.toml:17` | append to `binds`; position 15 is item 7 |
| `observability/observability-correlation.toml:14` | append to `binds` |
| `organization/contracts-workspace.toml:19` | add to `[metadata.excludes]`: `watchos-app = "S-20; §3.1: no Cargo workspace and no contracts/ crate under ios/watchos-app/"` |
| `organization/cross-workspace-owners.toml:19`, `:141`, `:163`, `:177` | append to the file's, `[banned.model_provider]`'s, `[banned.any_client]`'s and `[banned.single_client_path]`'s `binds` |
| `organization/cross-workspace-owners.toml:132` and `:208` | add to `[banned.rust_workspaces.excludes]`: `watchos-app = "S-23; L-110; §3.1: no Cargo.toml under ios/watchos-app/; it links no Rust and no SDK"`, and to `[banned.android_manifests.excludes]`: `watchos-app = "S-23; L-110; §1.3: no AndroidManifest.xml under ios/watchos-app/"` |
| `organization/generated-artefacts.toml:18` | append to `binds` |
| `organization/monorepo-layout.toml:18` | append to `binds`; `:227` gets `watchos-app = "§2.1, S-20: SwiftPM and Xcode, never the Gradle build"` |
| `principles/principle-matrix.toml:17`, `:45`, `:53`, `:61`, `:69`, `:77`, `:85`, `:93`, `:101`, `:109`, `:117`, `:125`, `:133`, `:141` | append to the file's and each `[[principles]]` row's `binds` (all thirteen rows bind the watch) |
| `product/feature-scope.toml:14` | append to `binds` |
| `security/redaction.toml:14` and `:78` | append `"watchos-app"` to the file's `binds` at `:14`, and add to `[redaction_points.excludes]` at `:78`: `watchos-app = "S-23; L-110; §9.2.6: the two redaction points are rust-sdk and the backend; the watch redacts what it logs or exports and holds no point"` |
| `security/security-privacy.toml:15` and `:114` | append to the file's `binds` at `:15`, and add to `[play_policy.excludes]` at `:114`: `watchos-app = "S-23; L-110; §1.3: no Android manifest or Play surface on watchOS"` |

The watch's only language is `swift`, and every coverage table already has a `swift` cell, so no new
cell is owed. These edits keep the cells true (the non-Swift `_rendering.toml` lists at `:16`, `:31`
and `:68` are the other targets' requests and are not repeated here):

| File:line | Change |
|---|---|
| `_cross_target/comment-structures/_rendering.toml:88` | `targets = ["swift-sdk", "swift-app", "macos-app", "watchos-app"]` (the macOS request adds its own id to the same line; apply both once) |
| `_cross_target/comment-structures/_element_map.toml:7` and `:17` | the header comment and the `languages` note add `macos-app`, `watchos-app` and `wear-app`; the Kotlin line names `wear-app`, the TypeScript line `browser-extension`, and the Swift line `swift-sdk`, `swift-app`, `macos-app` and `watchos-app` |
| `_cross_target/comment-structures/_element_map.toml:75` and `:119` | `composable.toml for @Composable (the Kotlin app targets)` and `none (the Kotlin apps' @Composable is composable.toml, a Kotlin-only element)` |
| `_cross_target/comment-structures/_element_map.toml [element_map.view]` (`:122`) and `[element_map.language_only]` (`:162`) | both `swift` cells open with "view.toml (every SwiftUI target: swift-app, macos-app and watchos-app): ..."; `[element_map.view]` keeps the State/Body/Accessibility/Strings & Tokens/Previews list, and `[element_map.language_only]` keeps the no-`string-entry` clause |
| `_cross_target/comment-structures/_element_map.toml:127` | `string-entry.toml (the Kotlin targets): ...` |
| `_cross_target/comment-structures/_element_map.toml [element_map.view]` (after) | add four rows, `scene`, `command`, `widget` and `timeline_provider`; the watch's two are `widget` and `timeline_provider`, each with `swift = "widget.toml"`/`"timeline_provider.toml"` and `none` in the rust, kotlin, c and typescript cells |
| `_blueprints/_cross_target.md:357` and `:822` | "kotlin-app only" → "the Kotlin app targets" |
| `_cross_target/design-rules/contracts/shared-vocabularies.toml:171` | extend the `swift` projection: "... and `ios/watchos-app/Tests/{Project}WatchRelayTests/Contract/RelayVocabularyMirrorTests.swift` keeps the watch's relay subset in step with the fixture; the watch declares no `{Project}SdkKernel` mirror" |
| `_cross_target/design-rules/naming/naming-translation.toml:124-128` | no change: the `swift` cell of every `[translation.*]` row already covers the watch; its note keeps "a target with a new language adds a column cell" |

**5. The seam host tables and the new seam** — the watch hosts no generated seam: no
`uniffi-contract.toml [hosts.watchos-app]` (it links no UniFFI) and no
`c-abi-contract.toml [hosts.watchos-app]` (it links no C ABI). Both files gain the id in
`[metadata.excludes]` (`uniffi-contract.toml:21`, `c-abi-contract.toml:19`). The relay **is** a new seam
with one version number, so `versioning-compatibility.toml` gains a `[[seams]]` row after the `c-abi` row
(`:85-91`):

```toml
[[seams]]
seam = "relay"
contract = ".code-generation-config/stack/watchos-app/design-rules/_cross_cutting/relay-contract.toml"
version = "RELAY_CONTRACT_VERSION: u32"
home = "ios/watchos-app/Sources/{Project}WatchRelay/Contract/RelayContract.swift; the phone's encoder carries the same literal in ios/swift-app/Sources/{Project}AppShell/Platform/WatchRelayCodec.swift"
carried_by = "the `contract_version` key of every WatchConnectivity envelope, both directions; the fixture's `contract_version` is the third copy both tests compare"
initial = "RELAY_CONTRACT_VERSION = 1 at first release"
notes = "Neither side re-decodes the same envelope: the phone encodes a snapshot/event/reply and decodes an action/request; the watch encodes an action/request and decodes a snapshot/event/reply. The fixture is the only artefact both read."
```

`:94` `independent` becomes `"The nine numbers are independent: a change on one seam never bumps another"`.
`:96` `new_seam` names all three new rows and their decisions: `desktop-ipc` (S-18), `relay` (S-20) and
`wear-companion` (S-21); the watch's is the `relay` row above. `[quick_check]` at `:148-150` names nine:
`(wire, uniffi, c-abi, wasm, jni-graphics, wasm-graphics, desktop-ipc, relay, wear-companion)`.

**6. Recipes, CI, artefacts and the rest of the registry wiring** (all in `repo.toml` unless stated;
the rows marked *at activation* wait until `stack/watchos-app/` exists, step 7):

| Line | Change |
|---|---|
| after `:383` (*at activation*) | `[justfile_recipes.fan_out.watchos]` with `owner = "watchos-app"`, `lint`, `test` and `fmt` as §2.9 gives them; no `build-sdk-ios` step |
| after `:501` (*at activation*) | `[justfile_recipes.by_workspace.archive-ios]` (`workspace = "ios/swift-app"`, `owner = "swift-app"`) running `check-embed.sh` and `xcodebuild archive` as §2.9 gives it |
| after `:582` (*at activation*) | `[ci.jobs.watchos]` with `fan_out = "watchos"`, `runs = ["lint", "test"]`, `runner = "macos-26"`, `before = ["sudo xcode-select -s /Applications/Xcode_26.app"]`; no `build-sdk-ios` and no Rust target |
| `artefacts.toml`, after `:317` (*at activation*) | a `[watchos]` table: `min_watchos = "10.0"`, `swift_language_mode = "6"`, `swift_tools_version = "6.2"`, `xcode = "26.1.1"` (S-20), `watch_simulator` (a scaffold-time read of the pinned Xcode's runtime, like `[ios] xcode` at `:303`; not a ledger value), `project = "{Project}Watch.xcodeproj"`, `workspace = "{Project}Watch.xcworkspace"`, `scheme = "{project}-watch"`, `test_plan = "{Project}Watch"`, `watch_bundle_suffix = ".watchkitapp"`, `widget_bundle_suffix = ".watchkitapp.widgets"`, `app_group = "group.{bundle_id}.watchkitapp"`, `embed_phase = "Embed Watch Content, $(CONTENTS_FOLDER_PATH)/Watch"`, `release_check = "the S-13 reference device (Apple Watch SE 2nd generation class) and the budgets of performance.toml [budgets]"` |
| `.gitignore`, after `:56` | `/ios/watchos-app/.build/`, `/ios/watchos-app/build/`, `/ios/watchos-app/DerivedData/`, `/ios/watchos-app/.swiftpm/*` with the same `xcode/xcshareddata` negations, `/ios/watchos-app/**/xcuserdata/`, `/ios/watchos-app/*.xcresult` |
| `STACK.md:3` and `:11-25` | cite `:3` for the count and `:11-25` for the list. Leave `:3` at "eleven generated target folders" through A3; add `swift-sdk/` and `swift-app/` to the list in the same pass; insert `wear-app/` after `kotlin-app/` (`:16-17`) and `desktop/` after `graphics/` (`:21`); increment once per generation and end at sixteen. Do not write "twelve". The watch adds no list line in A3; its line and its increment arrive at step 7 |

**7. The exact lines of other blueprints and rules that must change:**

| File:line | Today | Change |
|---|---|---|
| `_cross_target/design-rules/naming/project-identity.toml [enforcement] positions` | positions 1-12 (position 5, position 9); the `[enforcement]` quick_check says "fifteen" | Append three positions in S-16 order, after position 12 and before the closing `]`: **13 browser-extension** covers `{extension_id}`, `{gecko_id}`, `{safari_bundle_id}`, `{chrome_key}` and the store identifiers; **14 desktop** covers `{project}-desktop`, `{project}.desktop`, the MSIX `Identity Name`/`PackageFamilyName`, the window title/`productName`/MSIX `DisplayName`/tray tooltip/notification app name, the Linux `.desktop`/mutex/autostart names, the log/data/cache folder names and the keyring service/account names; **15 watchos-app** is: "The watchOS companion's identifiers and paths (S-16, S-20): the modules `{Project}WatchShell`, `{Project}WatchRelay`, `{Project}WatchUI`, `{Project}WatchDesignSystem`, `{Project}WatchComplications`, `{Project}WatchCommon` and `{Project}WatchTesting` wherever a manifest, a project, a scheme or a source file names one; the file names `{Project}Watch.xcodeproj`, `{Project}Watch.xcworkspace`, `{Project}Watch.xctestplan` and `{Project}Watch.entitlements`; the project name in `project.pbxproj` (`PBXProject "{Project}Watch"`); the scheme `{project}-watch`; the `xcodebuild` arguments `-scheme {project}-watch`, `-testPlan {Project}Watch` and `-workspace {Project}Watch.xcworkspace` in the Justfile, a script or CI; the watch app and widget bundle ids `{bundle_id}.watchkitapp` and `{bundle_id}.watchkitapp.widgets`; the App Group `group.{bundle_id}.watchkitapp`; and the embedded `Watch/{Project}Watch.app` path in the iOS archive." Position 10 adds the extension tokens `@{project}/extension` and `{project}-extension/<version>`. Position 5 appends `{project}.wear.*` to the Gradle convention-plugin ids. Position 9 adds the extension manifest `name`/`short_name` and the store listing title, and adds the macOS `CFBundleName` value beside `CFBundleDisplayName`. `[invariant] user_facing` and position 9 replace "the one place" with "the one place per platform: `app_name` on Android, `CFBundleDisplayName` (and `CFBundleName` on macOS) on Apple platforms, and the extension manifest `name` on the browser extension." the `[enforcement]` quick_check counts fifteen. |
| `_blueprints/swift-app.md:1011`, `:1021`, `:1022` | `:1011` lists iPad, Mac Catalyst, "Designed for iPad", visionOS, watchOS and tvOS out of scope; `:1021` says "the two apps share the SDK"; `:1022` lists "A watchOS companion, CarPlay, and the reporting extensions ..." | One merged edit: remove `watchOS` from `:1011` and add "macOS is `macos-app`; this target stays iPhone-only."; change `:1021` to "the Apple apps share the SDK"; remove the watch clause from `:1022` and keep CarPlay out of scope. |
| `_blueprints/swift-sdk.md:618` | "A Mac Catalyst, visionOS, watchOS or tvOS slice … is a new target or a product decision, not a SwiftPM target in this package" | keep the rule and add "the watchOS companion is `stack/watchos-app/` (S-20) and links no SDK product" |
| `swift-sdk/design-rules/_cross_cutting/build/swiftpm-package.toml:106` | "iOS only; macOS, watchOS, visionOS or Catalyst needs a new target registry row and blueprint; a newer API is `@available(iOS 18, *)` with a fallback" | the merged text is `only = "iOS 17 and macOS 14 in one package; Catalyst and visionOS still need their own target registry row and blueprint, and watchOS is stack/watchos-app/, which links no SDK product; a newer API is @available(iOS 18, macOS 15, *) with a fallback"`; A3 leaves the line unchanged until `macos-app`'s activation (the swift-sdk widening is deferred) |
| `swift-app/design-rules/_cross_cutting/layer-dependencies.toml:77` | `[modules.app_shell].allowed_frameworks` lists SwiftUI, UIKit, UserNotifications, OSLog, Observation | add `"WatchConnectivity (Platform/WatchRelay.swift only)"` |
| `swift-app/design-rules/_cross_cutting/layer-dependencies.toml:58` | the `forbidden` list | add `"any target or file but {Project}AppShell/Platform/WatchRelay.swift -> WatchConnectivity"` |
| `swift-app/folder-structures/dependency_owner.toml:117-122` | the last `[[owners]]` row is Metal, then the BANNED section at `:124-125` | add a `[[owners]]` row: `framework = "WatchConnectivity"`, `purpose = "the versioned relay to the watch"`, `owner_target = "{Project}AppShell"`, `importable_in = "Platform/WatchRelay.swift only"`, `restriction = "no other target or file names it"` |
| `swift-app/design-rules/composition_root/_composition_root_rules.toml:91` | `[files].entries` lists the shell's files | add `Platform/WatchRelay.swift` and `Platform/WatchRelayCodec.swift` |
| `swift-app/design-rules/composition_root/_composition_root_rules.toml:104-109` | `[sdk_uses]` has the four uses | keep the four exactly, and add a `[watch_relay]` table after `:109`: the adapter's two files, the `WatchSnapshotSource` port the shell publishes, the bounded applied-`action_id` set (64, per app session), the high-value `transferCurrentComplicationUserInfo` flag, and the rule that the relay names no `{Project}Sdk` type and adds no SDK-object use |
| `swift-app/folder-structures/composition_root/app_shell.toml:148-153` | the last `[[files]]` entry is `Platform/UITestTasks.swift` | add two `[[files]]` entries: `Platform/WatchRelay.swift` (role `technical_adapter`, `declares = "final class WatchRelay: WCSessionDelegate, the one WatchConnectivity adapter"`, sections `["Implements", "Isolation", "Background Completion"]`) and `Platform/WatchRelayCodec.swift` (role `technical_adapter`, `declares = "struct WatchRelayCodec, the envelope framing and the five kinds"`, sections `["Implements", "Isolation"]`) |
| `swift-app/folder-structures/composition_root/app_shell.toml:155-158` | `[sanctioned_uses]` has the four | add a `[watch_relay]` table: the feed port, the dedupe set, the version and the fixture |
| `swift-app/design-rules/presentation/dependencies.toml` | the `{Feature}Dependencies` fields | add a `publishWatchSnapshot: (WatchSnapshotSource) -> Void` field, default no-op, so the sign-off feature publishes the pending list it already holds; the relay never reads a surface |
| `swift-app/design-rules/testing/architecture_tests.toml:66` | `named_tests` lists the eight suites | add `WatchRelayBoundaryTests` (one WatchConnectivity importer, one file, no HTTP, the feed is the only channel, the dedupe set is bounded) |
| `_blueprints/_cross_target.md:335` | the `[banned.model_provider]` note says "all eleven" | "all sixteen" |
| `_blueprints/_cross_target.md:452` | "all eleven" / "the ten non-worker" / "the nine active" | "all sixteen" / "the fifteen non-worker" / "the eleven active plus the five later"; the id list gains `browser-extension`, `desktop`, `macos-app`, `watchos-app` and `wear-app` with S-16's sweep (applied in A3), and the watch's own verdicts are §9 above |
| `_blueprints/_cross_target.md:456-475` | the 20 file rows | each row's `binds`/`excludes` gains the five new verdicts with S-16's sweep (applied in A3); the watch's are §9.1, with `S-23` in its four safety-critical reasons |
| `_blueprints/_cross_target.md:478-492` | the inner-scope rows | each row gains the five new verdicts; the watch's are §9.2 |
| `_blueprints/_cross_target.md:859` | D3 names the client-side targets | add the browser extension as the third client and "the watchOS companion relays through the phone and holds no client (S-20)" |
| `_blueprints/_cross_target.md:890` | D34 | add "Answered on 4th-Nov-2026 by S-20 for `watchos-app`: the phone owns notifications and the system forwards them to the paired watch; the watch adds no scheduler, permission request or push transport; direct APNs is only for a future independent app." |
| `_cross_target/design-rules/_cross_target_rules.toml:17` | the index's `binds` | the S-16 sweep adds the five ids; the watch's own addition is one id |
| `_cross_target/design-rules/_cross_target_rules.toml:172` | the registry id list | add `watchos-app`; the merged list has all sixteen |
| `_cross_target/design-rules/_cross_target_rules.toml:212` | the `[onboarding]` note at `:213` says the two Swift rows "stay `status = \"later\"` until step 7's generation" | correct it: `swift-sdk` and `swift-app` are `active` (their folders are generated); the five S-16 ids stay `later` until step 7 |
| `_blueprints/GENERATION.md:48` and `:52-70` | §3 "Expected file counts" is at `:52-70` (table `:56-65`); `:48` is the "target outside this table" paragraph | name the five new targets at `:48`; at step 7 add five rows: `stack/browser-extension/` 20 / 40 / 30 / 55 / 1 = **146**; `stack/desktop/` 14 / 45 / 26 / 39 / 1 = **125**; `stack/macos-app/` 41 / 79 / 48 / 117 / 1 = **286** (78 `rule_id`s, 82 compliance rows); `stack/watchos-app/` 27 / 67 / 33 / 57 / 1 = **185** (66 `rule_id`s, 70 compliance rows); `stack/wear-app/` 31 / 62 / 34 / 83 / 1 = **211** (61 `rule_id`s and 4 citation rows) |
| `_blueprints/DECISIONS.md`, after S-22 | — | **S-23 (written in A3):** the safety-critical exclusions for `watchos-app` are `security-privacy:play_policy`, `redaction:redaction_points`, `cross-workspace-owners:banned.rust_workspaces` and `cross-workspace-owners:banned.android_manifests`. `ios/watchos-app/` has no Android manifest or Play surface and no Cargo workspace; the two redaction points are rust-sdk and the backend, and the watch redacts only what it logs or exports. `S-20` names the target; this row names the scopes. |
| `product/_blueprints/swift-app.md` §9a and `product/contracts/watch-relay.json` | — | the product layer adds the fixture and the phone's snapshot mapping: the pending list's field set, the short label's source, and the high-value flag. Product data, not a stack row |

The `macos-app` request touches the same `_rendering.toml:88` targets list and the same
`_cross_target.md:452` counts; apply both ids in one edit, not two. The five S-16 requests also meet in
`project-identity.toml` positions 13-15 and in the versioning seam rows; apply those in one pass.

---

## 10. Decisions and assumptions

Every decision below is this target's own unless it cites a ledger row. A decided row carries no marker;
no row here is confirm-later (see the header).

| # | Decision | Reason |
|---|---|---|
| D1 | One SwiftPM package with seven library targets, one Xcode project with the watch app and the widget extension, and one test target per library with behaviour; no per-feature module and no second app target | The watch has four screens and one transport; a module per feature would be four files each. The relay and the widget are the two edges that need a target, and each has one |
| D2 | The relay contract is one JSON fixture at `.code-generation-config/product/contracts/watch-relay.json`, read by the phone's tests and the watch's tests; no shared Swift package, no source edge and no shared `.swift` file | S-20's decision. A shared package would be a source edge and would let the watch link the phone's code; a fixture catches drift without either. The fixture's field set is product data; its shape is fixed here |
| D3 | `{Project}WatchRelay` imports Foundation only; WatchConnectivity lives in the shell's `Platform/WatchSessionClient.swift`, so the widget can link the codec and the store without the framework | A widget extension has no session; linking the framework into the widget would be dead code at best. The split is also what makes the store testable without a paired device |
| D4 | Constructor injection with one `WatchDependencies` value; no container, no service locator, no property-wrapper injection | The graph is small and static; a container would be a framework the watch does not need |
| D5 | The watch links no SDK, no Rust and no generated type; its read models are the relay's body types, and they are the only vocabulary it declares | S-20's no-Rust decision. A mapped copy of the relay types would be a second spelling with one producer |
| D6 | `NavigationStack(path: [WatchRoute])` owned by `WatchAppState`; four routes; no tab bar and no page style | watchOS's screen is one stack; a tab bar on a 40 mm display is a worse affordance and a second navigation model |
| D7 | UDF without an effect stream: `@Observable @MainActor` view model, `private(set) var state`, `func onEvent`, and the state carries `waiting(actionId:)` / `decided(outcome)`; the model sends through `WatchRelaying` and the Route forwards the shell's last reply to `onReply(_:)` | The watch has no launcher, no sheet and no navigator to send an effect to; the one one-shot ("reload the complication") is the store's job, and haptics are a view modifier. An `AsyncStream` would have no second consumer |
| D8 | The design system is tokens + `{Project}WatchTheme` + three components; always dark; no light variant; Dynamic Type to AX3; no third-party design system | watchOS has no light appearance and a small screen; three primitives cover the four screens, and the token rule is what `no-inline-literals` needs |
| D9 | The platform, tools and simulator are read from `artefacts.toml [watchos]`: watchOS 10.0, `swift-tools-version: 6.2`, Swift 6, Xcode 26.1.1 (S-20, S-4), and the simulator device `{watch_simulator}` pinned at scaffold time | One home for the numbers; `[ios]` already records its Xcode point release the same way (`artefacts.toml [ios] xcode`) |
| D10 | UI locales are String Catalogs with one source locale and the shipped translations as product data; the watch follows the paired iPhone's per-app language, with no in-app picker | watchOS has no language picker for a third-party app; the paired iPhone's setting is the one mechanism, and S-6's Q3 answer is the same on iOS |
| D11 | `#Preview` declarations under `#if DEBUG` are the snapshot inputs; no screenshot source set | The release binary contains no preview code, and SwiftPM has no screenshot source set |
| D12 | Tests: Swift Testing for unit, contract, snapshot and architecture assertions; `ImageRenderer` for snapshots; no XCUITest; one manual device checklist for pairing, reachability, a queued action and a complication reload | XCUITest on watchOS is slow and flaky, and the four screens are covered by snapshots plus view-model tests; the paired-device behaviours cannot be simulated, so they are a release checklist, not a generated test |
| D13 | Fakes, no mocks and no third-party test framework: `FakeRelaySession`, `FakeSnapshotStore`, `FakeAppClock`, `RecordingLogger` | Mirrors the sibling's fakes rule; there is no SDK surface fake to re-export |
| D14 | No third-party package at all: Apple's frameworks only | A closed supply chain, a privacy manifest with nothing to declare, and no version catalogue |
| D15 | Notifications are phone-owned and forwarded by the system; the watch implements no notification code, requests no permission, and has no `WKBackgroundModes` entry or push entitlement | S-20's decision; a second scheduler would be a second owner of the same event and a second permission prompt |
| D16 | Complications: two families (`accessoryCircular`, `accessoryRectangular`), a snapshot timeline with `.never`, `reloadTimelines` on every applied snapshot/event/reply, and the phone's capped `transferCurrentComplicationUserInfo` only for a high-value change; `accessoryInline`, `accessoryCorner` and Smart Stack relevance are later | S-20 fixes the snapshot-plus-reload mechanism. Two families cover the face and the Smart Stack; the other two and `RelevanceConfiguration` (watchOS 26+) would add untestable branches on a watchOS 10 floor |
| D17 | No scheduled background refresh; a background wake is a bonus; every `WKWatchConnectivityRefreshBackgroundTask` is completed exactly once, when `hasContentPending` is false or a 10 s timeout expires | An incomplete task consumes the budget and crashes the app; `scheduleBackgroundRefresh` is unreliable and unnecessary when every delivery refreshes the store |
| D18 | `RELAY_CONTRACT_VERSION = 1`; the envelope has three keys (`contract_version`, `kind`, `body`); five kinds (`snapshot`, `event`, `action`, `reply`, `request`); additive within 1; an unknown enum raw value decodes to `.unknown`; a different version is the `contractMismatch` gate and nothing is decoded | One number, one home each side and one fixture; the unknown rule is the shared-vocabularies `Unknown` rule applied to a seam the watch owns |
| D19 | An action carries a watch-minted `action_id` (a lowercased UUID); the phone applies it idempotently and answers `applied`, `alreadyApplied` or `rejected(reason:code:)`, where `reason` is the relay's own closed enum (`expired`, `alreadyDecided`, `notPermitted`) and `code` is a registry `ErrorCode` for a transport or SDK failure; the watch never shows a decision as done before the reply, and keeps no outbox because `transferUserInfo` queues | One tap must be one decision even across a lost reply. A terminal sign-off state is not an error code, so it is the relay's `reason`, not an invented `RENEWAL_*` code; a transport failure keeps its registry code. A local outbox would be a second state that can disagree with the phone; the system's queue is the outbox |
| D20 | The only persisted value is the last snapshot, at `group.{bundle_id}.watchkitapp/snapshot.json`, written atomically with `.complete` protection, excluded from backup, deleted on sign-out and on a version mismatch | The watch opens on the last snapshot, so it must persist one; a database, `UserDefaults` or the Keychain would each be a second store with no second need |
| D21 | The snapshot carries counts, renewal ids, a short object label (≤ 64 characters, never a person name), a status, a deadline and a correlation id; never a transcript, message, amount, token or free-text note; the complication renders only the count, the label and the deadline | The watch is a glance, and a complication is visible without unlocking; the field set is the smallest that renders the four surfaces |
| D22 | File header `//` with bare `#`/`##` text lines; element docs DocC `///`; no `/** */`; no block tags; stakeholder lines last; 100 columns | The `swift-app` rule, unchanged; DocC's directives swallow the stakeholder block when a colon is missing |
| D23 | File names PascalCase = primary declaration; config category spelling lower_snake; emitted folders use `{category_dir}` | The Swift conventions and the config's 1:1 category map |
| D24 | The identity derives as `{bundle_id}.watchkitapp` (app), `{bundle_id}.watchkitapp.widgets` (widget) and `group.{bundle_id}.watchkitapp` (App Group); `{display_name}` expands only into the watch app's `CFBundleDisplayName`; `{Project}Watch*` is added to `project-identity.toml` position 15 | One configured base, one derivation, and a rename that rewrites positions rather than files |
| D25 | The build: one project with synchronized folders, three xcconfigs, one scheme, one test plan and three scripts; no XcodeGen/Tuist, no run-script build phase and no generated source at build time | One build definition, reviewable in a diff; the embed is the one cross-project setting and it is checked by a script |
| D26 | The iOS app embeds the watch app through a workspace reference, a target dependency and an Embed Watch Content phase; `just archive-ios` runs `check-embed.sh project` before `xcodebuild archive` and `check-embed.sh archive` on the produced `.xcarchive` right after it, so the version parity is asserted on the two Info.plists inside the archive; the watch job never builds the SDK | S-20's build-time edge; the watch compiles in its own job, and the archive is the one place the two roots meet |

**Decided values** (accepted from S-20 and S-16; no marker):

| Topic | Decision | Where it lands |
|---|---|---|
| Shape, id, root (S-16, S-20) | Dependent companion, `watchos-app`, `ios/watchos-app/`, `status = "active"` (generated 5th-Nov-2026), `mirror = false`, `builds = ["watchos"]` | `repo.toml [targets.watchos-app]`; §1, §2 |
| Floor and toolchain (S-20) | watchOS 10.0, Xcode 26.1.1, Swift 6, `swift-tools-version: 6.2` | `artefacts.toml [watchos]`; §2.7 |
| No Rust (S-20) | No UniFFI, no XCFramework, no SDK product, no `.watchOS` platform in either Swift package | §1, §5.3, §9.1 rows 3 and 7 |
| Relay (S-20) | One versioned WatchConnectivity relay; one JSON fixture read by both test targets; no shared package and no source edge | §9.3, §9a, D2, D18 |
| Notifications (S-20) | Phone-owned and forwarded; direct APNs only for a future independent app | §1, §9.3, D15 |
| Complications (S-20) | A snapshot plus `reloadTimelines`; the capped transfer only for a high-value change | §2.6, D16 |
| Embed (S-20) | A build-time `swift-app -> watchos-app` edge; the iOS archive builds and embeds the app; `watchos-app = []` keeps the source edge absent | §2.7, §9a, D26 |
| Build and CI (S-16, S-20) | A separate `watchos` fan-out and `[ci.jobs.watchos]` on `macos-26`, with no `build-sdk-ios` | §2.9, §9a item 6 |
| Signing (S-6) | Automatic signing with `{PROJECT}_DEVELOPMENT_TEAM`; one App Store record with the iOS app | §2.7 |
| Safety-critical exclusions (S-7's precedent, **S-23** written in A3) | `security-privacy:play_policy`, `redaction:redaction_points`, `cross-workspace-owners:banned.rust_workspaces` and `cross-workspace-owners:banned.android_manifests` | §9.1 rows 19–20, §9.2, §9a item 7 |
| Performance gate (S-13's mechanism) | CI runs the suites, the budgets are measured on the reference device at release | §8 |

**Assumptions.** (1) The product's phone app has an `ios/swift-app/` shell that can hold one more
`Platform/` adapter and one feed port; §9a's `swift-app` edits are the mechanism. (2) The product's
sign-off feature already holds the pending list and can publish it through a `{Feature}Dependencies`
field, so the relay needs no surface of its own. This is the one place this blueprint refines the
research: the memo said the shell's state and events feed the relay, but the pending list lives in the
feature's view model, and a `publishWatchSnapshot` callback is the smallest way to reach it without a
fifth SDK-object use. (3) The product layer will own the fixture's field set and the short label's
source, because they are product data. (4) The watch's App Group is a watch-only group; the iOS app's
group is untouched, because a shared container between phone and watch does not exist. (5) S-16's order
places this target after `browser-extension`, `desktop` and `macos-app`, on the Apple track; nothing here
depends on that order except that the `swift-app` edits of §9a land before the watch is generated.

---

## 11. Out of scope and later

- An independent watch app, a watch-only app (`WKWatchOnly`), `WKRunsIndependentlyOfCompanionApp = YES`,
  and the App Store record that shape needs. S-20 rejects all three for slice 1.
- The Rust core on the watch: no `aarch64-apple-watchos` or `arm64_32-apple-watchos` build, no watchOS
  XCFramework slice, no `.watchOS` platform in `swift-sdk` or `swift-app`. If independence becomes a
  requirement, it is a narrow `watch` feature/crate on a watchOS 27 floor (S-20), and a new ledger row.
- Direct APNs to the watch, a watch device token, a notification service or content extension, and any
  notification action handled on the watch. Phone-owned and forwarded only (S-20).
- `accessoryInline`, `accessoryCorner`, Smart Stack relevance (`RelevanceConfiguration`, watchOS 26+), a
  watch face and a ClockKit complication. Later, with their own rows.
- The watch's own HTTP client, a second WebSocket, a local cache of backend data, a watch database and a
  watch-local auth flow. L-07 and S-20 keep the phone's SDK the one device-side client.
- XCUITest, a device farm, a performance baseline on a hosted runner, and an accessibility conformance
  report beyond the §8 matrix. The paired-device checklist is a release step, not a generated test.
- A shared Swift package, a shared `.swift` file or a shared UI between the phone and the watch. They
  share the fixture, the values and the contract, never a view, a view model or a type (D2).
- A watchOS slice of `swift-sdk`, a watch build in the `ios` fan-out, and `build-sdk-ios` in the watch
  job.
- A second App Group, a second widget kind, a second widget extension, and a complication that writes.
- The product's surfaces, labels and feature ids: they live in the product layer, and this target reads
  them; the stack examples use the lending sample domain only.

---

## 12. Revision notes

History moved out of the published stack.
