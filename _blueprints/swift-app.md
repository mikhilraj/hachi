# Blueprint: swift-app (SwiftUI iOS app) — revision 2

<!-- Updated_on: 10th-Nov-2026 -->

Stack blueprint. The generated config under `stack/swift-app/` will be the source of truth for the stack; this file keeps the design rationale. Product sections live in `product/_blueprints/swift-app.md` (the split step 9 rule: a stack file carries no product's module list, screens or feature ids).

Target folder: `.code-generation-config/stack/swift-app/` (generated 31st-Oct-2026; `ios/swift-app/` is the scaffolded app).
Model to follow: `.code-generation-config/stack/kotlin-app/` (253 files on disk; this blueprint's §8 names the reference files, section by section).
Shared config: `.code-generation-config/config/{project,mode,developer,reviewer}.toml`.
Arbiter: `stack/_blueprints/_cross_target.md`. Where this blueprint and `_cross_target` disagree, `_cross_target` wins; every deviation this blueprint needs from `_cross_target`, from `stack/_blueprints/kotlin-app.md` or from the assumed swift-sdk contract is listed once, in §9.1, as a change request and is never applied silently.
Decisions: `.code-generation-config/stack/_blueprints/DECISIONS.md` is the one decisions ledger. The rows this round wrote for this target are S-3, S-6 and S-7 (S-4 is shared with swift-sdk). A decided row is written here as a plain decision citing its `L-n`/`S-n`; a `[confirm]` marker left here is a confirm-later value, cites its `S-n`, and travels into every generated file where the value appears (`# [confirm]` in TOML, `[confirm]` in prose and comments); a deferred row names the point at which it is decided.

Revision state: revision 2, revised on 31st-Oct-2026 from the revision-1 draft of the same date. It is the Swift counterpart of kotlin-app revision 3 read against the built Android code, not only against the Kotlin blueprint (the code wins for what exists; §12.1 lists every place the two disagree). The Swift element cells, the Swift line length and the `view` element are committed in `_cross_target` §6.1–§6.2; `ios/swift-app/` exists, and the ledger rows S-3, S-6 and S-7 are written (S-4 is shared with swift-sdk); the product ledger holds the two product answers.

Tokens used throughout (never hard-code the name):

| Token | Source | Example / use |
|---|---|---|
| `{project}` | `config/project.toml [project].name` (final: L-01; the value is product data) | the scheme name `{project}` and the app's package name `{project}-app`; swift-sdk's package is the separate `{project}-sdk` at `ios/swift-sdk/` |
| `{Project}` | PascalCase of `{project}` (derived; the derivation is defined once in `_cross_target` `design-rules/naming/project-identity.toml [tokens]`) | code identifiers only, never user-facing text: `{Project}AppShell`, `{Project}Theme`, `{Project}CoreUI`; the app's own modules are `{Project}` + their component, with no separate module token |
| `{display_name}` | `[project].display_name` (a primary token of `_cross_target` `project-identity.toml [tokens]`) | user-facing text only, never part of an identifier; it expands only into the `CFBundleDisplayName` key of `Info.plist` (§2.7), and any other string that names the product takes it at run time from `Bundle.main` as a `%@` argument (D24) |
| `{PROJECT}` | `[project].env_prefix` | CI environment variables only (`{PROJECT}_XCODE_VERSION`, `{PROJECT}_DEVELOPMENT_TEAM`) |
| `{project_package}` | `[project].kotlin_base_package` (the identity value is product data; the token mechanism is L-01) | read at generation time, never inlined in config text; it is the source of `{bundle_id}` and nothing else on this target |
| `{bundle_id}` | **derived token**: `{project_package}` (the reverse-DNS root), defined in `_cross_target` `project-identity.toml [tokens]` | `PRODUCT_BUNDLE_IDENTIFIER`, the App Group `group.{bundle_id}`, and the extension bundle ids the product companion §2.7 names |
| `{swift_module_prefix}` | **swift-sdk's token** (`swift-sdk.md` §2.3): `{Project}Sdk` | the SDK's product and module names (`{Project}Sdk`, `{Project}SdkKernel`, …); the app names none of its own modules with it |
| `{category_dir}` | **derived token**: the last segment of `{category}` in PascalCase (`ui_models` → `UiModels`, `designsystem/theme` → `Theme`), defined in `_cross_target` `project-identity.toml [tokens]` | the folder a category's files live in; the config keeps the lower_snake spelling |
| `{feature}` / `{Feature}` | feature module name, lower_snake single word / PascalCase | the stack's examples use `notices`, `loans`, `renewals`, `fines`, `receipts`, `enrolment`, `preferences`, `holds`, `readinglog` (S-1) / `Notices`, `Renewals` |
| `{core_module}` | core module name (same token as kotlin-app's, so the two configs read alike) | `designsystem`, `ui`, `common`, `preferences`, `testing` |
| `{module}` | SDK business module name, as swift-sdk spells it; the swift-sdk product companion §2.4 lists this product's four | the stack's examples use `lending`, `members`, `kiosk`, `entry` (S-1) |
| `{Screen}` | screen name, PascalCase, no suffix | `RenewalDetail` → `RenewalDetailRoute` (the stateful view), `RenewalDetailScreen` (the stateless view), `RenewalDetailViewModel`, `RenewalDetailUiState`, `RenewalDetailUiEvent`, `RenewalDetailUiEffect`, `RenewalsDestination.detail` |
| `{Component}`, `{Name}` | PascalCase primary declaration of a file | `LoanStatusBadge`, `RenewalReviewUiModel` |

Everything below is written so the generating team can produce every config file without asking questions. Where this blueprint changes a kotlin-app name, the reason is stated at the point of change.

---

## 1. Role and scope

**What this target governs.** All SwiftUI, Swift and Xcode code of the user-facing iOS app: the one Xcode app target, the app's one SwiftPM package (the shell target, five core targets and the feature targets of `product/_blueprints/swift-app.md` §2.4), the app-extension targets a feature needs, the Xcode project, its xcconfigs, its scheme and test plan, the app's test targets (unit, snapshot, UI, architecture) and the half of the `ios/` build this target owns. It governs how that code is laid out, which Apple frameworks and which swift-sdk products each target may name, how UI state flows, how strings, colours and sizes are sourced, how a sign-off of every kind is presented, how SDK errors become messages, how the app behaves on the oldest supported iPhone, how it is tested, and how every element is commented. The product features it renders are the iOS column of the product's feature scope (`product/features/feature-scope.toml`, feature ids of the product layer), with the module of each feature fixed by `product/_blueprints/swift-app.md` §2.4.

**Where the code lives.** `ios/`, the reserved root of `_cross_target` §2.1, in two Swift packages: the app's package (`ios/swift-app/Package.swift`) and swift-sdk's package (`ios/swift-sdk/Package.swift`; the paths and product list are fixed by swift-sdk, §9.2). The app's folder split mirrors the built `android/{app,feature,core}` split: the Xcode target is `:app`'s counterpart, one SwiftPM target per feature is `:feature:*`'s, and one per core module is `:core:*`'s.

```
ios/swift-app/                            # the swift-app target; swift-sdk's package sits beside it at ios/swift-sdk/
├── {Project}.xcodeproj/                  # ONE project: the app target, the extension targets a feature needs, one UI-test target
├── {Project}.xctestplan                  # the test plan: which tests run, the performance budgets of §8
├── Package.swift                         # the app's ONE package: every library and test target (§2.2)
├── App/                                  # the Xcode app target: {Project}App.swift (@main), Info.plist, PrivacyInfo.xcprivacy, Assets.xcassets, {Project}.entitlements
├── Extensions/                           # one folder per extension target the product companion names (at launch: CallDirectory/, DeviceActivity/)
├── Sources/
│   ├── {Project}AppShell/                # the composition root's code (§2.6)
│   ├── {Project}CoreDesignSystem/
│   ├── {Project}CoreUI/
│   ├── {Project}CoreCommon/
│   ├── {Project}CorePreferences/
│   ├── {Project}CoreTesting/
│   └── {Project}Feature{Feature}/        # one per product companion §2.4 row
├── Tests/
│   ├── {Project}ArchitectureTests/       # the mechanical enforcer (Konsist's counterpart)
│   └── {Target}Tests/                    # one unit/snapshot test target per library target
├── UITests/                              # the XCUITest target's sources
├── Config/                               # Shared.xcconfig, Debug.xcconfig, Release.xcconfig
├── scripts/                              # check-boundaries.sh, check-manifests.sh
└── .swift-format                          # the one formatter configuration (100 columns)
```

**The SDK edge.** The app imports exactly one swift-sdk product in its feature and UI core targets, `{Project}Sdk` (swift-sdk's façade module, the counterpart of `:sdk:runtime`), which re-exports the public surface's other modules — `{Project}SdkKernel`, `{Project}SdkCommonApi` and the `{Project}Sdk{Module}Api` modules — so a feature target declares one product and sees kernel types, public models and `SdkError`/`SdkConfig`/`SdkState` transitively, exactly as kotlin-app sees them through `:sdk:runtime`'s `api(...)` (kotlin-app §2). `{Project}CoreCommon` is the app's technical module: it declares `{Project}Sdk` (its public surface protocols and models, for the app-owned `CirculationSurface`) and `{Project}SdkKernel`, and it declares no swift-sdk implementation target, generated binding or binary core (the mirror of kotlin-app's `:core:common` declaring `:sdk:kernel`, extended by one app-owned surface). `{Project}CoreTesting` is the one target that depends on `{Project}SdkTestingSurfaces`, and `{Project}CoreTesting` is itself depended on only by test targets (the mirror of `:core:testing`, `_cross_target` D18 and L-21/L-50); the app never imports `{Project}SdkTestingSurfaces` directly. Every other swift-sdk target (`{Project}Sdk`'s implementation targets, the generated bindings, the binary core) is forbidden as a declared dependency. The edge is checked by the manifests (a target that does not declare a product cannot import it), by the architecture tests (§4.4) and by `ios/swift-app/scripts/check-boundaries.sh`; it is recorded in `folder-structures/dependency_owner.toml [sdk]`.

**What this target's code must never contain:**

- An HTTP, WebSocket or gRPC client, a JSON wire model of the backend, a base URL, an API key, a model or provider name, a prompt, or any network call of its own. The app reaches the backend only through `{Project}Sdk` (single client path, L-07). The network-adjacent acts the app performs are opening a backend-issued checkout page in `SFSafariViewController` or a payment-app URL in the system handler (D16), and opening a backend-supplied https link (a disclosure card's target, the data-export link of an agent message) in `SFSafariViewController` (`LinkLauncher`, §4.3): opened, never fetched or built.
- UniFFI, the generated binding files, the `.xcframework`, `dlopen` or any generated type: that is swift-sdk's job. The app links the SDK product, never the binary.
- A screen-reader service, a notification listener, a call-screening service, a usage-stats reader or any other cross-app observation: iOS has no equivalent, and this target invents none. The device integration is swift-sdk's; what iOS does permit is an app extension the user enables; the product companion §2.7 names this product's extensions, and §2.7 confines each to a thin target whose logic lives in one feature package.
- Business rules of the agent (what a step does, whether a payment may proceed, PIN policy). The backend decides, the rust-sdk enforces the hard rules; the app presents, asks the user and relays decisions. The only app-side rules are presentation rules (what a sign-off screen must show before the confirm control is enabled) and validation of what the user types.
- A second spelling of the shared vocabulary. `Money(minorUnits:currency:)`, `CurrencyCode`, `Timestamp`, `DurationMillis`, `LanguageTag`, `PhoneNumber`, `ErrorCode`, `ErrorCodes`, `CorrelationId`, `LoanId`, `RunId`, `ApprovalId`, `QuestionId`, `ReceiptId`, `DeviceId`, `LoanStatus`, `LoanKind`, `ApprovalKind`, `ApprovalDecision`, `PlanTier`, `SharingPurpose`, `Outcome`, `Clock` and the log-field keys `LogField` (`_cross_target` §9.2.7's allow-list, §4.3) are imported from `{Project}SdkKernel`, never re-declared, mirrored or mapped (D5; `_cross_target` §9.2.8). SDK public models (`LoanSummary`, `CirculationEvent`, `PendingApproval`, `PermissionSnapshot`, `ConsentState`, `PlanSnapshot`, `Handshake`, `CheckoutHandoff`, `DisclosureCard`, `SdkState`, `SdkError`, …) are the app's read models; there is no app-side copy of them.
- A repository, use-case or "data layer" tier over the SDK: view models call the SDK's public surfaces directly (D4). The one app-owned port is `PreferencesRepository` (UI preferences in `UserDefaults`, `{Project}CorePreferences`), which has two real implementations (the real store and a fake).
- Inline user-visible text, inline colours, sizes, durations or typography, inline configuration values (§5, `no-inline-literals`, `theming`).
- Persistence of agent data (no SwiftData, Core Data, Realm, SQLite or a hand-rolled file store): loans, sign-offs, receipts, plans, transcripts and the desk, fines and holds data stay in the SDK's encrypted store on the device. The app persists only its own UI preferences and the two app-extension snapshots §2.7 defines, which are user configuration, never agent data.
- Card PINs, payment secrets, card numbers, or receipts in logs, screenshots of secure screens, or saved UI state. The app never renders a PIN or payment-secret field; the user completes payments in the payment app or the backend-issued checkout page in `SFSafariViewController` (D16). This ban covers payment secrets only: the one code field the app renders is the sign-in code the product companion §2.4 names, which goes only to `Account.verifyOtp`, is never logged and never enters saved state. Any other code the SDK shows is read from the SDK, shown on the device only, under `SecureScreen` (D19).
- Reminders, alarms, background workers or a notification service extension of its own, and any notification of its own: reminders and follow-ups are agent loans owned by the backend and surfaced through the SDK; swift-sdk posts every local notification (the mirror of `_cross_target` D34 on iOS), and the app owns only the authorization request and the tap routing.
- A model provider, an analytics SDK, a crash reporter, an attribution or ads SDK (`_cross_target` D15, the product's own decision). A backend-served disclosure card is product data, rendered by `{Project}CoreUI`'s disclosure component with a mandatory translated label (D17).

---

## 2. Project layout

### 2.1 Mapping to rust-backend conventions

| rust-backend | swift-app | Note |
|---|---|---|
| workspace root `Cargo.toml` + `crates/` | `ios/swift-app/Package.swift` (15 library targets) + `ios/swift-app/{Project}.xcodeproj` (the app and extension targets) | One package, one project; swift-sdk has its own package at `ios/swift-sdk/` |
| `crates/{module}/{layer}/` (one crate per module-layer) | one SwiftPM target per feature (`{Project}Feature{Feature}`) holding a single layer, `Presentation`; one per core module | Changed: the app has one layer of its own. Its application and data layers are the SDK (next row). *Target* rules inside a target are enforced by the architecture tests (D1) |
| `shared-{module}-application` crates that any module's application code may call directly | the `{Project}Sdk` surfaces (the swift-sdk product companion §2.4.1 names them) injected into view models | The SDK is first-party and stable; calling it directly is what rust-backend already allows for shared application crates (D4) |
| `crates/shared/kernel/` (shared-kernel) | `{Project}SdkKernel` (a swift-sdk product), re-exported by `{Project}Sdk`; declared directly only by `{Project}CoreCommon` and `{Project}CoreTesting` | Never re-declared (D5); `_cross_target` §1 "No duplicated kernel" |
| `crates/shared/{functionality}/` (dependency owners) | the core targets of §2.4 (`{Project}CoreDesignSystem`, `{Project}CoreUI`, `{Project}CoreCommon`, `{Project}CorePreferences`, `{Project}CoreTesting`, `{Project}AppShell`) | No separate owner target per framework: an Apple framework is owned by the one core target whose purpose it serves |
| root package `src/{main.rs,lib.rs,bootstrap/,server/,bin/}` (composition root) | `ios/swift-app/App/{Project}App.swift` (`@main`) + `{Project}AppShell` (`AppDelegate`, `AppDependencies`, `AppState`, `RootScene`, `RootView`, `AppRoute`, `AppGate`, `NotificationRouting`, `Platform/*`) | Wiring only, no business logic, no layer folders; the `Platform/` adapters are the root's technical adapters (§2.6) |
| `crates/{module}/presentation/src/commands/` (CLI adapter) | none | No command-line adapter in an iOS app |
| `crates/{module}/application/prompts/` | none | The app sends no prompts (model opacity) |
| `tests/main.rs` per crate | one `Tests/{Target}Tests` target per library target, plus `{Project}ArchitectureTests` and the XCUITest target | SwiftPM test targets and one Xcode UI-test bundle; no instrumented tests beyond XCUITest (D12) |
| `xtask` mechanical enforcer | `{Project}ArchitectureTests` (a Swift Testing target that scans `ios/`), `ios/swift-app/scripts/check-boundaries.sh`, `ios/swift-app/scripts/check-manifests.sh`, `swift-format lint`, the Xcode test plan (§2.8) | |

### 2.2 The package and target map

One SwiftPM package at `ios/swift-app/Package.swift`, owned by this target. Every module is a **target and a product** in it. A separate `Package.swift` per module was rejected: it would repeat the platform, Swift-version and concurrency settings once per module, give each module its own `.build` directory and dependency resolution, and turn every check into a loop over as many manifests as there are modules — the Android build keeps one `settings.gradle.kts` for the same reason. The product names are the modules' public edge: the Xcode app target links `{Project}AppShell`, and each extension target links the one feature product it needs. The other direction — one package per feature — is a mechanical change (a `Package.swift` per module and one package reference per module in the project) and changes no rule here; it is the recorded fallback if the owner prefers separate packages.

| Target (product name = target name) | Kind | Depends on (first-party products) | Swift settings | Why it exists |
|---|---|---|---|---|
| `{Project}AppShell` | library | every core and phase-1 feature product, `{Project}Sdk` | `defaultIsolation(MainActor.self)` | The composition root's code (§2.6); the app target is a three-line shell |
| `{Project}CoreDesignSystem` | library | nothing first-party | `defaultIsolation(MainActor.self)` | Tokens, components, icons and preview support; knows no product model and no SDK type (§2.4) |
| `{Project}CoreUI` | library | `{Project}CoreDesignSystem`, `{Project}CoreCommon`, `{Project}Sdk` (types only, never a surface) | `defaultIsolation(MainActor.self)` | Product-level shared UI: `UiText`, `ErrorMessageMapper`, `MoneyText`/`MoneyFormatter`, `RelativeTimeFormatter`, `LoanStatusBadge`, `RenewalKindIcon`, `DisclosureCard`, `UpdateRequiredScreen`, `PermissionStep`/`PermissionStatusRow`, `CheckoutLauncher`, `LinkLauncher`, `SystemSettingsLauncher`, `RuntimePermissionRequester`, `SecureScreen`, `ObserveEffects`, `GraphicsHostView` (§2.4) |
| `{Project}CoreCommon` | library | `{Project}Sdk` (public surface protocols and models), `{Project}SdkKernel` | no default isolation (pure `Sendable` code) | Technical ports with no product meaning: `Logger`, the closed `AppLogField` set with `LogEvents`, `Clock` helpers, `AppInfo` (`Bundle.main` display name and version), `Task` cancellation helpers, `AsyncStream` helpers, and the app-owned `CirculationSurface` over the SDK's `Approvals` and `Loans` |
| `{Project}CorePreferences` | library | `{Project}CoreCommon` | `defaultIsolation(MainActor.self)` | The app's own UI preferences and nothing else: `PreferencesRepository` port, `AppPreferences` model, `ThemeMode` and `TopLevelDestination` enums, the `UserDefaults` implementation, `AppGroupStore` for the extension snapshots (§2.7), `PreferenceKeys` |
| `{Project}CoreTesting` | library | `{Project}CoreCommon`, `{Project}CorePreferences`, `{Project}Sdk`, `{Project}SdkKernel`, `{Project}SdkTestingSurfaces` | `defaultIsolation(MainActor.self)` | The app's test doubles, fixtures, the snapshot harness and the async recorder (§4.3). Never a dependency of a `main` target of the app |
| `{Project}Feature{Feature}` | library | `{Project}CoreUI`, `{Project}CoreDesignSystem`, `{Project}CoreCommon`, `{Project}CorePreferences` (only when the feature reads a preference or writes an extension snapshot), its own `{Project}Feature{Feature}Extension` product (only when the feature writes a snapshot), `{Project}Sdk` | `defaultIsolation(MainActor.self)` | One feature's presentation layer (§2.3) |
| `{Project}Feature{Feature}Extension` | library | `{Project}CorePreferences`, `{Project}CoreCommon` (`{Project}SdkKernel` only through CoreCommon) | no default isolation | Only for a feature with a platform extension: the code the extension target calls, written so it can run without a scene; it never imports the feature's UI target (§2.7) |
| `{Project}ArchitectureTests` | test | nothing | none | The mechanical enforcer: imports, naming, placement, comment templates, localization parity, no inline literals (§4.4) |
| `{Target}Tests` | test | its one module, `{Project}CoreTesting` | `defaultIsolation(MainActor.self)` | Unit and snapshot tests of one module |

One test target per library target: the product companion fixes the count (the shell, the five core targets and one per phase-1 feature module), plus the architecture-tests target; a module with no behaviour of its own carries no test target, and the blueprint's §7 counts the template once.

### 2.3 Feature module layout (one per `{feature}`)

```
ios/swift-app/Sources/{Project}Feature{Feature}/
├── Screens/              {Screen}Route.swift (stateful: owns the model, collects effects, runs launchers) + {Screen}Screen.swift (stateless)
├── Components/           {Component}.swift: stateless views used by this feature only
├── ViewModels/           {Screen}ViewModel.swift: @Observable @MainActor final class
├── State/                {Screen}UiState.swift, {Screen}UiEvent.swift, {Screen}UiEffect.swift (one category, config name `state`)
├── UiModels/             {Name}UiModel.swift (config category `ui_models`; folder `UiModels`, §4.6)
├── Mappers/              {Name}UiMapper.swift (SDK model → UiModel), {Feature}ErrorMessages.swift (feature overrides of code → UiText)
├── Formatting/           {Name}Formatter.swift (feature-only formatting; shared formatters live in {Project}CoreUI)
├── Validation/           {Name}Validator.swift: a struct with a pure validate returning ValidationResult (only where typed input exists)
├── Navigation/           {Feature}Destination.swift (the Hashable enum), {Feature}Navigation.swift (the destination builder), {Feature}Callbacks.swift (the moves the app supplies)
├── Dependencies/         {Feature}Dependencies.swift (the surfaces and ports the app hands the feature)
├── Previews/             {Screen}Previews.swift, {Component}Previews.swift (#if DEBUG only; they are the snapshot inputs, D11)
├── Constants/            {Feature}PresentationConstants.swift, {Feature}Tags.swift (accessibility identifiers, animation names, saved-state keys)
└── Resources/            Localizable.xcstrings (every user-visible string), PrivacyInfo.xcprivacy (the module's required-reason APIs, §4.2)
```

`Tests/{Project}Feature{Feature}Tests/` mirrors it (`ViewModels/`, `Screens/`, `Mappers/`, `Formatting/`, `Validation/`, `Snapshots/`, `__Snapshots__/`). An extension-backed feature adds `Sources/{Project}Feature{Feature}Extension/`, split one file per responsibility: the snapshot payload and envelope, the configuration value, the reader, the platform activity names, the schedule plan, the schedule limits, the selection codec, the shield store, the monitor and its log (§2.7). There is no fixed file count for the product; the one-file and 40-line cap is the extension target's, not the product's. There is no `domain/` or `data/` folder: the SDK is both (D4).

### 2.4 Core modules (the "shared" side) and their justification

| Target | Depends on (first-party) | rust-backend analogue | Why it exists |
|---|---|---|---|
| `{Project}CoreDesignSystem` | nothing | `shared-web` owner (framework facade) | `{Project}Theme` and its tokens (`{Project}Colors`, `{Project}Typography`, `{Project}Shapes`, `{Project}Spacing`, `{Project}Sizes`, `{Project}Motion`), `{Project}Icons`, the base components (`{Project}Button`, `{Project}TopBar`, `{Project}Card`, `{Project}TextField`, `{Project}Chip`, `{Project}ListItem`, `{Project}LoadingIndicator`, `{Project}EmptyState`, `{Project}Snackbar`, `{Project}Sheet`), and the preview matrix (`PreviewSupport.swift`: light/dark, every shipped locale, the two Dynamic Type sizes and the two device sizes of §8). It imports SwiftUI and nothing of the product or the SDK, so the visual language stays product-agnostic |
| `{Project}CoreUI` | `{Project}CoreDesignSystem`, `{Project}CoreCommon`, `{Project}Sdk` (types only) | `shared-common-presentation` (shared responses, error body) | Product-level shared UI: `UiText` (a `LocalizedStringResource` or a plain `String`), `ErrorMessageMapper` (the one `SdkError`/`ErrorCodes` → `UiText` table; keys `error_{code_lower}`, §4.2), `MoneyFormatter`/`MoneyText` (kernel `Money` → a formatted amount in the app's formatting locale, with that locale's digit grouping and Latin digits, `localization.toml`; the locale is product data in `product/contracts/market.toml`), `RelativeTimeFormatter`, `LoanStatusBadge`, `RenewalKindIcon`, `DisclosureCard` (renders the SDK's public disclosure model with a mandatory translated label), `UpdateRequiredScreen`, `PermissionStep`/`PermissionStatusRow`, `CheckoutLauncher` (the only importer of `SafariServices` and `UIKit`'s `open` for a checkout target, D16), `LinkLauncher` (a backend-supplied https link in `SFSafariViewController`, never fetched), `SystemSettingsLauncher` (opens the SDK-supplied settings target, D29), `RuntimePermissionRequester` (microphone and notifications after their disclosure, D29), `SecureScreen` (the capture-blocking overlay, D19), `ObserveEffects` (the one effect-collection modifier), `GraphicsHostView` (the graphics seam, D15), `asString`/`asStringForLog` on `UiText` |
| `{Project}CoreCommon` | `{Project}Sdk` (the public surface protocols and models `CirculationSurface` refines), `{Project}SdkKernel` | `shared-async`, `shared-observability` owners | Technical ports with no product meaning: the `Logger` protocol and the closed `AppLogField` set (exactly the `_cross_target` `observability-correlation` allow-list with typed payloads, each keyed by its kernel `LogField` entry, §4.3), `LogEvents`, `AppInfo` (the one reader of `CFBundleDisplayName`/`CFBundleShortVersionString`), `Task` cancellation helpers and the `AsyncStream` helpers the models use. It holds no UI type and no product model |
| `{Project}CorePreferences` | `{Project}CoreCommon` | `infrastructure/models/config` + `adapters` | The app's own UI preferences and nothing else: the `PreferencesRepository` port, the `AppPreferences` model (theme mode, first-run completion, haptics, last top-level destination), the `ThemeMode` and `TopLevelDestination` enums (the tabs of D21, declared here so the preference is typed), the `UserDefaults` implementation, `AppGroupStore` (the app-group file store the two extension snapshots use, §2.7), `PreferenceKeys`. UI language is **not** here: iOS stores the per-app language itself and the app only reads `Locale` (D10) |
| `{Project}CoreTesting` | `{Project}CoreCommon`, `{Project}CorePreferences`, `{Project}Sdk`, `{Project}SdkKernel`, `{Project}SdkTestingSurfaces` | the shared testing crate rust mentions | Re-exports swift-sdk's `{Project}SdkTestingSurfaces` (a fake for every public surface) and keeps only the app's own doubles: `FakePreferencesRepository`, `FakeAppGroupStore`, `FakeClock`, `RecordingLogger`, fixtures building SDK public models (`LoanFixtures`, `RenewalFixtures`, `MoneyFixtures`, `AccountFixtures`, `DeskFixtures`), `SnapshotHarness` (`ImageRenderer` + a committed PNG comparison), `AsyncSequenceRecorder` (Turbine's counterpart), `TestLifetime` (a `@MainActor` helper that cancels on deinit). No app-owned surface fake (L-50). Fakes, never mocks (D13) |

Core targets never depend on a feature. `{Project}CoreDesignSystem` depends on nothing first-party. `{Project}CoreCommon` declares both `{Project}Sdk` and `{Project}SdkKernel`: the facade supplies the public protocols and models the app-owned `CirculationSurface` refines and the kernel supplies `LogField`, the ids and `Clock`. It declares no swift-sdk implementation target; its tests use `{Project}SdkKernel` and `{Project}CoreTesting`'s doubles only, and `{Project}CoreTesting` is not declared by it (a cycle would follow). `{Project}CoreTesting` is the other target that declares `{Project}SdkKernel` directly, because its fixtures build kernel values. No target except `{Project}AppShell` references the `{Project}Sdk` object (the composition root object).

### 2.5 Feature modules and their justification

Moved to the product layer: `product/_blueprints/swift-app.md` §2.4.

### 2.6 The app target and the shell package

```
ios/swift-app/App/                                  # the Xcode app target: no logic
├── {Project}App.swift                    # @main: @UIApplicationDelegateAdaptor({Project}AppDelegate.self) + WindowGroup { RootScene() }
├── Info.plist                            # CFBundleDisplayName = {display_name}; usage descriptions; LSApplicationQueriesSchemes; CFBundleLocalizations
├── PrivacyInfo.xcprivacy                 # the app's aggregate privacy manifest (§4.2)
├── {Project}.entitlements                # App Groups and the entitlements the product companion §2.7 lists
├── Assets.xcassets/                      # AppIcon, AccentColor, the launch background
└── Resources/                            # the shell's own Localizable.xcstrings (tab labels, gate copy)
```

```
ios/swift-app/Sources/{Project}AppShell/
├── AppDelegate.swift          # UIApplicationDelegate: {Project}Sdk.initialize at didFinishLaunching; UNUserNotificationCenter delegate; no UI
├── AppDependencies.swift      # the one dependency value: every surface and port the shell hands out, built once (live() in main; the test factory in {Project}AppShellTests)
├── AppState.swift             # @Observable @MainActor: [AppRoute] path, selected tab, gate, preferences, feature flags, pending notification route
├── AppGate.swift              # the exclusive gates: loading, ready, first run, offline, update required, start failed, core incompatible
├── AppRoute.swift             # enum AppRoute: Hashable { case {feature}({Feature}Destination) ... }
├── RootScene.swift            # builds AppState from AppDependencies, applies {Project}Theme, switches on the gate
├── RootView.swift             # TabView + NavigationStack(path: $state.path) + navigationDestination(for: AppRoute.self)
├── NotificationRouting.swift  # UNNotificationResponse → AppRoute; ids only, extras keys from the SDK
├── Platform/SystemClock.swift          # the kernel Clock over Date/ContinuousClock
├── Platform/OSLogLogger.swift          # debug Logger: the only os.Logger call site in the app
└── Platform/SDKForwardingLogger.swift  # release Logger: forwards each AppLogField through Diagnostics.log under its own key
```

The four sanctioned SDK uses of the shell, the mirror of kotlin-app §3.3: (1) `{Project}Sdk.initialize(...)` in `AppDelegate.didFinishLaunchingWithOptions` (an SDK that requires the app delegate's launch point); `initialize` reports only a synchronous failure, and the shell logs it once; (2) `AppDependencies` reading every surface and `{Project}Sdk.state` off the object and handing them out; (3) `AppState` observing `state` and the agent event stream for the gates (update required, core incompatible, connectivity); (4) the release `SDKForwardingLogger` forwarding to `Diagnostics.log`. The support screen's redacted-log export is not a shell use: the settings feature injects `Diagnostics` and calls `exportRedactedLogs()`. `folder-structures/composition_root/app_shell.toml` lists exactly these four and `{Project}ArchitectureTests` allows exactly them.

### 2.7 The Xcode project, build settings and extension targets

One project, `ios/swift-app/{Project}.xcodeproj`, hand-maintained (no XcodeGen, no Tuist: a generator is a second build definition and one more tool the stack would pin, P12). It holds the app target, one target per extension the product companion names, and one UI-test target, and it uses **synchronized folders** (`PBXFileSystemSynchronizedRootGroup`) so a new source file is a new file on disk, never a `.pbxproj` edit. The build settings live in three xcconfig files (`Config/Shared.xcconfig`, `Debug.xcconfig`, `Release.xcconfig`) and the project's own settings are limited to what an xcconfig cannot express (the target list, the synchronized folders, the package reference).

| Setting | Value | Why |
|---|---|---|
| `IPHONEOS_DEPLOYMENT_TARGET` | 17.0 (S-4, decided) | The Observation framework, `NavigationStack`'s typed path and `ImageRenderer` are all available on 17.0; iOS 17 supports iPhone XS (2018) and later, the oldest phone the product supports. `Tab` (the iOS 18 tab API) is not used: the app uses `TabView` + `.tabItem` |
| `SWIFT_VERSION` | 6.0, `SWIFT_STRICT_CONCURRENCY = complete` (S-4, decided) | Swift 6 language mode makes a data race a compile error; the compiler is Xcode 26.x's Swift 6.2 and `swift-tools-version: 6.2` is the manifest's, both S-4. The exact point release is recorded at scaffold time in `generated/artefacts.toml [ios]` |
| `SWIFT_DEFAULT_ACTOR_ISOLATION` | `MainActor` (app target and every UI target) | A UI target's default isolation is the main actor; a background call is an explicit `nonisolated` decision, not an accident (`patterns/concurrency.toml`) |
| `SWIFT_TREAT_WARNINGS_AS_ERRORS` | `YES` | A warning is a defect in a generated codebase |
| `CODE_SIGN_STYLE`, `DEVELOPMENT_TEAM` | `Automatic`; the team from `{PROJECT}_DEVELOPMENT_TEAM` (S-6) | No team id in the repo; the environment supplies it, as `JDK17_HOME` does on Android |
| `ENABLE_USER_SCRIPT_SANDBOXING` | `YES` | No build phase runs a script that writes outside the build directory |
| `LOCALIZATION_PREFERS_STRING_CATALOGS`, `STRING_CATALOG_GENERATE_SYMBOLS` | `YES` | String Catalogs are the one string source, and their keys become typed symbols |
| `ASSETCATALOG_COMPILER_GENERATE_SWIFT_ASSET_SYMBOL_EXTENSIONS` | `YES` | Asset names become typed symbols, so an asset name is never a string literal |
| `PRODUCT_BUNDLE_IDENTIFIER` | `{bundle_id}` for the app, and `{bundle_id}` plus the per-extension suffix the product companion §2.7 names for each extension target | The one derived-identity position on this target (swift-sdk §9a item 8) |

**App extensions.** iOS permits no cross-app reading, so an extension target exists only where the product's feature needs a platform capability iOS exposes that way; the product companion §2.7 names this product's extension targets (for example a call-directory provider or a device-activity monitor when the product ships that feature). Each extension target holds exactly one Swift file (`@main` plus the required protocol conformance, at most 40 lines) and links one `{Project}Feature{Feature}Extension` product from its feature package; the logic lives in that product, so the extension file never grows. The feature target imports the same product for the snapshot types and the schedule plan, so the feature-to-extension edge has one owner and no second copy; the product never imports the feature's UI target. The app writes the extension's input through `AppGroupStore` into the App Group `group.{bundle_id}`: a small, versioned, `Codable` snapshot of **user configuration** for that feature, written when it changes and never rendered by a screen; the feature's snapshot store, scheduler and reconciler may read it for bookkeeping. It is not a second source of truth: the SDK remains the record of what happened, and the snapshot carries no agent data. It may carry the opaque, device-scoped Family Activity selection and the user's own labels, because the extension applies them; they stay in the App Group and never leave the device. `folder-structures/composition_root/app_extensions.toml` and `design-rules/extensions/_extensions_rules.toml` fix the shape, the file protection (`.complete`), the allowed selection and label fields, and the rule that the snapshot is excluded from iCloud backup.

### 2.8 Build ownership and the scripts

`ios/swift-app/Package.swift`, the Xcode project, the xcconfigs, the scheme, the test plan and `ios/swift-app/scripts/` are **this target's** files, unlike Android's shared Gradle files (`_cross_target` `[android_build]`, L-40), because swift-sdk lives in its own package at `ios/swift-sdk/` and the two targets share no build file. The ownership rule of L-40's spirit still holds: one owner per file, and a change reaches the other target only as a change request. The scheme `{project}` has one Test action listing every `{Target}Tests` target, `{Project}ArchitectureTests` and `{Project}UITests`; `ios/swift-app/{Project}.xctestplan` carries the performance metrics and their budgets (§8, D9). Two scripts, and nothing else:

- `ios/swift-app/scripts/check-manifests.sh` — asserts that every SwiftPM target's platform, Swift version, language mode and warning settings are the values §2.7 fixes (the manifests are one file today, so the check guards a future split and the Xcode target's copy of the same values).
- `ios/swift-app/scripts/check-boundaries.sh` — the iOS half of the repo's boundary check: it reads `Package.swift` (target dependencies and products) and greps every `import` line, and fails an edge the firewall does not allow (§5.4). `scripts/check_boundaries.sh` calls it once the registry has an `ios` build (swift-sdk §9a items 1 and 12).

No script runs at Xcode build time (the SDK's `.xcframework` is built before Xcode by `just build-sdk-ios`, §2.9), so a build needs no network and no generated source.

### 2.9 Justfile and CI additions (committed in `repo.toml [justfile_recipes]`)

The repo's Justfile is generated from `_cross_target` `repo.toml [justfile_recipes]` (L-106), so this target proposes rows, it does not edit the file. `build-sdk-ios` and the SDK's `export-bindings-swift`/`test-sdk-ios`/`lint-sdk-ios`/drift recipes are `swift-sdk.md` §9a item 3; this table lists only the app's rows and the app steps that join the one `ios` fan-out and the one `[ci.jobs.ios]` row. The recipes follow the one-`cd`-per-workspace rule.

| Row | Value |
|---|---|
| `[justfile_recipes.by_workspace]` `build-ios` | `cd ios/swift-app && xcodebuild build -workspace {Project}.xcworkspace -scheme {project} -destination 'generic/platform=iOS Simulator' -derivedDataPath build/DerivedData` |
| `[justfile_recipes.by_workspace]` `test-ios` | `cd ios/swift-app && rm -rf build/app.xcresult && xcodebuild test -workspace {Project}.xcworkspace -scheme {project} -testPlan {Project} -destination 'platform=iOS Simulator,name=iPhone 17,OS=latest' -derivedDataPath build/DerivedData -resultBundlePath build/app.xcresult` |
| `[justfile_recipes.fan_out.ios]` `lint` | `cd ios/swift-app && swift-format lint --strict --recursive App Sources Tests UITests Extensions Package.swift && ./scripts/check-manifests.sh && ./scripts/check-boundaries.sh`; the `ios` fan-out table itself is `swift-sdk.md` §9a item 3, which also calls the SDK's lint |
| `[justfile_recipes.fan_out.ios]` `test` | the `test-ios` line above, after `build-sdk-ios`; the same fan-out table is `swift-sdk.md` §9a item 3 |
| `[justfile_recipes.fan_out.ios]` `fmt` | `cd ios/swift-app && swift-format format --in-place --recursive App Sources Tests UITests Extensions Package.swift` |
| `[ci.jobs.ios]` | the one row is swift-sdk's (§9a item 3): GitHub Actions, `runs-on: macos-26`, the pinned Xcode selected with `sudo xcode-select -s /Applications/Xcode_26.app` and checked against `{PROJECT}_XCODE_VERSION`, then `just build-sdk-ios`, `just lint`, `just test`; the app adds `just build-ios` and its `test-ios` step to the same job, and the `.xcresult` is uploaded as an artefact on failure |
| `[ci.jobs.drift]` | no new row: the SDK's generated Swift is drift-checked by swift-sdk's bindings drift recipe (§9a item 3), and the app generates nothing at build time |

`just build-ios` runs after `just build-sdk-ios` on a clean checkout, as `just test` already builds the host library before the Android host tests. The recipes are committed in `repo.toml [justfile_recipes]` and the Justfile; this section records them.

---

## 3. Layer model

### 3.1 Layers

| Layer / target kind | Responsibility | Contains | Must not contain | rust-backend analogue |
|---|---|---|---|---|
| feature `Presentation` (the only layer inside a feature) | Rendering and user intent; calling the SDK's surfaces | Route/Screen views, components, view models, UiState/UiEvent/UiEffect, UiModels, UI mappers, formatters, validators, destinations and callbacks, feature dependencies, presentation constants, `#if DEBUG` previews | the `{Project}Sdk` object, `Task.detached`, `DispatchQueue`, `UserDefaults`, business rules, raw error text, inline literals, `SFSafariViewController`/`UIApplication.open` (that lives in `{Project}CoreUI`'s launchers), any UIKit import, any `URL` fetched | `presentation` (HTTP adapter → here "SwiftUI adaptation") |
| `{Project}Core*` targets | Shared facades, shared UI and technical ports | per §2.4 | product rules, feature-specific UI, the `{Project}Sdk` object, SDK surfaces (`{Project}CoreTesting` re-exports swift-sdk's surface fakes and implements none) | `crates/shared/*` (owners, shared presentation, shared kernel consumer) |
| composition root (`ios/swift-app/App` + `{Project}AppShell`) | Wiring | `@main`, app delegate, dependencies, root scene/view, route enum, gates, notification routing, the `Platform/` adapters, `Info.plist`, entitlements, privacy manifest, assets | business rules, screens of its own beyond the shell (`UpdateRequiredScreen` comes from `{Project}CoreUI`), SDK calls other than the four sanctioned uses of §2.6 | root package `src/` |
| app-extension targets and their `Extension` products | The one platform protocol iOS requires | a `@main` extension file plus the feature's `Extension` product (snapshot read, platform call) | UI, view models, SDK surfaces other than the feature's own, any network call, any write of agent data | none (a platform host adapter) |

There is no app-side domain, application or data layer. The SDK is the app's application layer: its surfaces are `async`/`AsyncSequence` APIs over the backend and the device, with typed results (`SdkResult<T>`, the Swift projection of the kernel `Outcome`) and stable public models, owned by a first-party team under a stability contract. rust-backend already lets application code call `shared-{module}-application` crates directly; a repository protocol, a use case and a mapper per SDK call would each have exactly one production implementation, which P12 (`_cross_target` §9.1, simplest complete system) forbids. What remains app-owned is `PreferencesRepository`, because it has two real implementations (the store and a fake), and `AppGroupStore`, because the extension targets need a file the app writes and the extension reads.

### 3.2 Dependency directions (the `layer-dependencies.toml` table)

Flow: `feature Presentation → {Project}Core* → ({Project}Sdk, {Project}SdkKernel)`; `feature target → its own {Project}Feature{Feature}Extension product → {Project}CorePreferences + {Project}CoreCommon (+ {Project}SdkKernel)`; `{Project}AppShell → everything`; `extension target → its feature's Extension product`. SwiftPM enforces the target-level rows (a target that does not declare a product cannot import it); `{Project}ArchitectureTests` enforces the file- and declaration-level rows.

| Layer / target | can_import_from (first-party) | cannot_import_from | allowed_sdk_products | allowed_frameworks (beyond the Swift standard library) |
|---|---|---|---|---|
| feature `Presentation` | `{Project}CoreUI`, `{Project}CoreDesignSystem`, `{Project}CoreCommon`, `{Project}CorePreferences` (only the port and `AppPreferences`, only in features that read a preference or write an extension snapshot), its own `{Project}Feature{Feature}Extension` product (the snapshot types and the schedule plan) | any other feature; `{Project}CoreTesting`; the `{Project}Sdk` object and the SDK's bootstrap types | `{Project}Sdk` (surfaces ONLY as `init` parameter types of a view model or a `{Feature}Dependencies` field; models, enums, errors, constants anywhere in the layer), `{Project}SdkKernel` (through `{Project}Sdk`'s re-export); tests: `{Project}SdkTestingSurfaces` only through `{Project}CoreTesting` | SwiftUI, Observation, Foundation (no `URLSession`), `LocalAuthentication` in the sign-off feature's `Components/DeviceCredentialGate.swift` only, `FamilyControls` and `DeviceActivity` in the feature the product companion §2.4 gives that capability |
| `{Project}CoreDesignSystem` | — | everything first-party | none | SwiftUI, Foundation |
| `{Project}CoreUI` | `{Project}CoreDesignSystem`, `{Project}CoreCommon` | features, `{Project}CorePreferences`; `{Project}CoreTesting` in `main` (its tests use it) | `{Project}Sdk` types only (`SdkError`, `ErrorCodes`, public models and enums for `ErrorMessageMapper`, `LoanStatusBadge`, `RenewalKindIcon`, `DisclosureCard`, the `CheckoutHandoff` for `CheckoutLauncher`); never a surface | SwiftUI, UIKit (the representables), `SafariServices` (`CheckoutLauncher`, `LinkLauncher` only), `UserNotifications` (`RuntimePermissionRequester` only), `AVFAudio` (`RuntimePermissionRequester` only), Observation |
| `{Project}CoreCommon` | — | everything else first-party; `{Project}CoreTesting` in every source set | `{Project}Sdk` (the public surface protocols and models `CirculationSurface` refines) and `{Project}SdkKernel` (`LogField` as every `AppLogField`'s key; `CorrelationId`, `LoanId`, `RunId`, `ErrorCode`, `LoanStatus`, `LanguageTag`, `DurationMillis` as `AppLogField` payloads; `Clock`; the `ApprovalId` and `ApprovalOutcome` the surface names), declared as product dependencies | Foundation only: no UIKit, no SwiftUI, no Observation |
| `{Project}CorePreferences` | `{Project}CoreCommon` | features, `{Project}CoreUI`, `{Project}CoreDesignSystem`; `{Project}CoreTesting` in `main` (its tests use it) | none | Foundation (`UserDefaults`, `FileManager`, `PropertyListEncoder`) |
| `{Project}CoreTesting` | `{Project}CoreCommon`, `{Project}CorePreferences` | features, `{Project}CoreUI`, `{Project}CoreDesignSystem` in `main` | `{Project}Sdk` (the models its fixtures build), `{Project}SdkKernel`; `{Project}SdkTestingSurfaces` (re-exported for consumers: the surface fakes) | SwiftUI, UIKit (`ImageRenderer`, `UIGraphicsImageRenderer`), XCTest (`XCTMetric`, `XCTestCase` for the snapshot harness and the performance helpers), Swift Testing |
| `{Project}AppShell` | every core and phase-1 feature product | `{Project}CoreTesting` in `main` | `{Project}Sdk`: the four sanctioned uses of §2.6 (the `{Project}Sdk` object in `AppDelegate` and `AppDependencies`; the surfaces it hands out and `state`; the event stream `AppState` observes; `Diagnostics.log` in the release logger); nothing else | SwiftUI, UIKit (`AppDelegate`, `UIApplication`), `UserNotifications`, `OSLog` (`Platform/OSLogLogger.swift` only), Observation |
| extension target | its feature's `Extension` product | everything else | `{Project}SdkKernel` through the Extension product | the Apple framework the product companion §2.7 names: `CallKit` (`CXCallDirectoryProvider`) or `DeviceActivity` (`DeviceActivityMonitor`) |
| `{Project}Feature{Feature}Extension` product | `{Project}CorePreferences`, `{Project}CoreCommon` | SwiftUI, UIKit, the feature's own UI target, any other feature | `{Project}SdkKernel` through `{Project}CoreCommon` only; never a `{Project}Sdk` surface or a view model | Foundation, and the capability frameworks the product applies: `FamilyControls` and `ManagedSettings` for a device-activity product; a call-directory product's Extension product imports no capability framework (`CallKit` belongs to the extension target, not this product) |
| test targets | their module, `{Project}CoreTesting` | another feature's test target | through the module under test | Swift Testing, XCTest, UIKit for snapshots |

Imports: a Swift file imports what it names; there is no relative form. Inside one target a declaration is reachable when it is `internal` or `public`; across targets only `public` declarations are reachable (SwiftPM builds each target as its own module, and the app's targets set no `-enable-testing` in Release). The code-structures `[imports.rules]` keys are `same_target = "no import"`, `other_target = "import the module; public declarations only"`, `sdk = "import {Project}Sdk, and {Project}SdkKernel in {Project}CoreCommon and {Project}CoreTesting; never a submodule"`.

### 3.3 Composition root and the feature-versus-core rule

- Composition root = `ios/swift-app/App` (the `@main` struct, `Info.plist`, assets) + `{Project}AppShell` (§2.6). Its four sanctioned SDK uses are listed in §2.6; `folder-structures/composition_root/app_shell.toml` and `{Project}ArchitectureTests`' `SdkAccessTests` allow exactly them.
- Dependency injection is **constructor injection with one assembled value**: `AppDependencies` is an immutable `struct` of `let` properties built once by `AppDependencies.live()`; each feature receives a `{Feature}Dependencies` struct holding only what it uses, built by an `AppDependencies` factory; a view model takes its surfaces and ports in `init` and never reaches a global. The route view creates its model once with `@State(initialValue:)` from the dependencies the destination builder passes. `@Environment(\.appDependencies)` exists for the shell's own views only and is a defect in a feature. There is no container, no service locator and no property-wrapper injection (D3).
- Placement: `AppDependencies.live()` is the only place a `{Project}Sdk` surface is obtained from `{Project}Sdk`; a feature gets the surface as a protocol-typed field and cannot see the object. Tests build the same `{Feature}Dependencies` with `{Project}CoreTesting`'s fakes and the SDK's `{Project}SdkTestingSurfaces` surface fakes.
- Feature versus core (mirrors `shared-vs-modules.toml`): used by 2+ features → the lowest core target every user may import (a view with product meaning → `{Project}CoreUI`; a visual primitive → `{Project}CoreDesignSystem`; a technical port → `{Project}CoreCommon`; a UI preference → `{Project}CorePreferences`; a fake or fixture → `{Project}CoreTesting`). Used by one feature → that feature. A category is generated only where a concrete first user exists (`Validation/` exists in the features that have typed input, not in every feature). Never a `SharedRenewalCard` in a feature and never a feature-specific `RenewalTimeline` in `{Project}CoreUI`.
- Module communication: features never import each other; shared state lives in the SDK (the backend is the source of truth) or in `PreferencesRepository`; cross-feature moves are `{Feature}Callbacks` closures wired in `{Project}AppShell`; no `NotificationCenter` event bus and no shared mutable singleton.

---

## 4. Category inventory

Path shorthands (relative to `ios/`): `F` = `Sources/{Project}Feature{Feature}`, `FT` = `Tests/{Project}Feature{Feature}Tests`, `C({core_module})` = the core target's `Sources/{Project}Core{CoreModule}/` folder, `S` = `Sources/{Project}AppShell`, `A` = `App`. Every category file has `[paths] feature_path` (when features hold the category), `core_paths = { ui = "...", designsystem = "..." }` (one key per core target holding the category) and/or `app_path`. File names are PascalCase and match the primary declaration (§4.6). Per-category rule keys and example subjects are listed once, in §7.2.

### 4.1 Layer `Presentation`

| Category | Path pattern | File naming | Purpose (one line) | rust-backend analogue |
|---|---|---|---|---|
| `screens` | `F/Screens/` | `{Screen}Route.swift`, `{Screen}Screen.swift` | Route = stateful entry (`@State` model, `.task` effect collection, navigation callbacks, `CheckoutLauncher`/`LinkLauncher`/`SystemSettingsLauncher`/`RuntimePermissionRequester` hooks, `SecureScreen` where D19 asks for it); Screen = stateless view taking `uiState` + `onEvent` + callbacks | `presentation/endpoints/controllers` (Route) + `endpoints/handlers` (Screen) |
| `components` | `F/Components/`; core: `C(ui)/Components/`, `C(designsystem)/Components/` | `{Component}.swift` | Stateless views; designsystem components are product-agnostic primitives, `{Project}CoreUI` components carry product meaning (`PermissionStep`, `CheckoutLauncher`, `LinkLauncher`, `SystemSettingsLauncher`, `RuntimePermissionRequester`, `SecureScreen`, `GraphicsHostView`; `DeviceCredentialGate` and a feature's authorization gate are feature-local) | new: closest is `presentation/responses/responses` (the rendered shape) |
| `viewmodels` | `F/ViewModels/` | `{Screen}ViewModel.swift` | `@Observable @MainActor final class`; surfaces and ports in `init`; exposes `private(set) var state: {Screen}UiState`, `var effects: AsyncStream<{Screen}UiEffect>`, `func onEvent(_:)`; no UIKit, no `Task.detached` | `application/orchestration/services` (the orchestration of one screen over shared application crates) |
| `state` | `F/State/` | `{Screen}UiState.swift`, `{Screen}UiEvent.swift`, `{Screen}UiEffect.swift` | UiState: an `enum` (or a `struct` with `Equatable`) describing everything the Screen renders; UiEvent: an `enum` of user intents; UiEffect: an `enum` of one-off effects (`showMessage(UiText)`, `dismiss`, `openCheckout(CheckoutHandoff)`, `openLink(URL)`, `openSettings(SettingsTarget)`) | `presentation/responses/responses` (state) + `presentation/requests` (events); effects are new |
| `ui_models` (folder `UiModels`) | `F/UiModels/`; core: `C(ui)/UiModels/` (`UiText`, `LoanStatusText`) | `{Name}UiModel.swift`; named exceptions `UiText.swift` and `LoanStatusText.swift` in `{Project}CoreUI` (§4.6) | Display-ready immutable `struct`s (formatted money text, localised status, stable ids for lazy lists); built only by mappers; `UiText` is the localised-or-plain text every mapper returns | `presentation/responses/responses` DTOs |
| `mappers` | `F/Mappers/`; core: `C(ui)/Mappers/` (`ErrorMessageMapper`) | `{Name}UiMapper.swift`, `{Feature}ErrorMessages.swift`; named exception `ErrorMessageMapper.swift` in `{Project}CoreUI` (§4.6) | Pure functions SDK model → UiModel and `SdkError`/`ErrorCodes` → `UiText`; the only place error codes become words (code → key `error_{code_lower}`, `_cross_target` §9.2.8; feature overrides `{feature}_error_{code_lower}`) | `application/transformation/mappers` + `presentation/responses/errors` |
| `formatting` | `F/Formatting/`; core: `C(ui)/Formatting/` (`MoneyFormatter`, `RelativeTimeFormatter`) | `{Name}Formatter.swift` | Locale-aware rendering of kernel types (`Money` → a formatted amount in the app's formatting locale, `Timestamp` → "2 min ago") through `FormatStyle`; injectable so tests fix the locale and the calendar | new: a presentation concern servers leave to clients |
| `validation` | `F/Validation/` (only where typed input exists) | `{Name}Validator.swift` → `struct {Name}Validator { func validate(...) -> ValidationResult }` | A stateless struct whose pure `validate` checks typed user input and returns an `enum ValidationResult`; limits arrive as parameters (from SDK models), never as app constants, or from `{Project}SdkKernel` `KernelConstants` (for example the national-number digit limits of `PhoneNumberValidator`, and the sign-in code length the SDK publishes) | `application/transformation/validators` (input validation only) |
| `navigation` | `F/Navigation/` | `{Feature}Destination.swift`, `{Feature}Navigation.swift`, `{Feature}Callbacks.swift` | `{Feature}Destination`: a `Hashable` enum with one case per screen (typed kernel ids only); `{Feature}Navigation`: `func {feature}Destination(_:dependencies:callbacks:) -> some View`; `{Feature}Callbacks`: the app-supplied closures (cross-feature moves, sign-in required). No `NavigationLink(destination:)` and no string route | `presentation/endpoints/controllers` route registration |
| `dependencies` | `F/Dependencies/` | `{Feature}Dependencies.swift` | The `struct` of surfaces and ports the feature uses, built by `AppDependencies`; the feature's only view of the SDK | composition-root wiring, pushed down to the module that uses it (D3) |
| `previews` (`#if DEBUG`) | `F/Previews/`; core: `C(ui)/Previews/`, `C(designsystem)/Previews/` | `{Screen}Previews.swift`, `{Component}Previews.swift`, `{Name}PreviewData.swift` | `#Preview` declarations for every Screen and component state in the §8 matrix; they ARE the snapshot tests' inputs (D11) and are compiled only in `DEBUG` | new |
| `constants` | `F/Constants/`; core: `C(ui)/Constants/` | `{Feature}PresentationConstants.swift`, `{Feature}Tags.swift` | Accessibility identifiers, animation names, saved-state keys, content types; never user text, sizes or colours | `presentation/constants` |

### 4.2 Resources (target-level, layer-less)

| Category | Path pattern | File naming | Purpose | rust-backend analogue |
|---|---|---|---|---|
| `resources/strings` | `Sources/{Target}/Resources/Localizable.xcstrings` (every library target and the app target) | `Localizable.xcstrings` | Every user-visible string in a **String Catalog** with one source locale and the app's shipped translations (the locale list is product data, `product/contracts/market.toml`); key prefix `{feature}_` / `core_ui_` / `core_designsystem_` / `app_`, with one named exception: the error texts of `{Project}CoreUI` use `error_{code_lower}`, and a feature override is `{feature}_error_{code_lower}`; every key carries a translator comment. The catalog is JSON and takes no comment header (§6.1) | new: the app's realisation of `no-inline-literals` for user text |
| `resources/assets` | `Sources/{Target}/Resources/Assets.xcassets`; the app target's `Assets.xcassets` | `{Name}.imageset`, `{Name}.colorset`, `AppIcon.appiconset`, `AccentColor.colorset` | Colour and image assets with light/dark appearances; icons normally come from `{Project}Icons` (SF Symbols); an illustration is an asset. No raster image at launch beyond the app icon (D16) | `presentation/constants` for the UI |
| `resources/privacy_manifest` | `Sources/{Target}/Resources/PrivacyInfo.xcprivacy`; the app target's `PrivacyInfo.xcprivacy` | `PrivacyInfo.xcprivacy` | Apple's privacy manifest: `NSPrivacyTracking = false`, the collected-data types (none at launch), and every required-reason API the module uses with its reason code (`UserDefaults` = `CA92.1` for `{Project}CorePreferences`; the SDK ships its own). A module that uses none ships no manifest | new (Apple's declaration form of `security-privacy`'s "no data leaves the device") |

### 4.3 Core-only categories

| Category | Path pattern | File naming | Purpose | rust-backend analogue |
|---|---|---|---|---|
| `designsystem/theme` | `C(designsystem)/Theme/` | `Color.swift`, `Typography.swift`, `Shape.swift`, `Spacing.swift`, `Sizes.swift`, `Motion.swift`, `Theme.swift` | The token set: brand colours (light/dark), typography with per-script line heights and Dynamic Type scaling (`Font.system(size:weight:design:relativeTo:)`), shapes, spacing (4/8/12/16/24/32 pt), sizes (44 pt touch target, 24 pt icon), motion durations; `{Project}Theme` (a `ViewModifier` + `EnvironmentValues` entries) and the `\.theme`, `\.spacing`, `\.sizes`, `\.motion` accessors | `presentation/constants` for the UI (the only place `Color(`, `Font.system(size:` and raw pt may appear) |
| `designsystem/components` | `C(designsystem)/Components/` | `{Project}Button.swift`, `{Project}Card.swift`, … | Product-agnostic primitives with slot APIs, every state previewed; they import SwiftUI and the token files only | dependency owner facade (tier 1 re-export) |
| `designsystem/icons` | `C(designsystem)/Icons/` | `{Project}Icons.swift` | `enum {Project}Icons { static let microphone: Image = ... }`: the only namer of SF Symbols and the designsystem's asset images; features name icons through it | dependency owner facade (tier 1 re-export) |
| `common/concurrency` | `C(common)/Concurrency/` | `TaskCancellation.swift`, `AsyncStream.swift` | The app's small concurrency vocabulary: `Task.checkCancellation()` helpers, `AsyncStream` construction with a documented buffering policy, `withTimeout`; no `DispatchQueue`, no `Task.detached` | `shared-async` owner (the facade half) |
| `common/logging` | `C(common)/Logging/` | `Logger.swift`, `AppLogField.swift`, `LogEvents.swift` | `protocol Logger { func debug/info/warn/error(_ event: String, _ fields: [AppLogField]) }`; `AppLogField` is a closed `enum` carrying exactly the `_cross_target` `observability-correlation` log-field allow-list (cited through `must_read`, never restated), one case per allowed field with a typed payload, so free text and PII cannot be logged: the kernel type where `{Project}SdkKernel` has one (`loanId: LoanId`, `runId: RunId`, `correlationId: CorrelationId`, `errorCode: ErrorCode`, `status: LoanStatus`, `language: LanguageTag`, `durationMillis: DurationMillis`), a non-negative `Int` for `stepIndex`, the closed enums `AmountBucket` and `DeviceClass`, and for `appPackage`/`actionKind` a `String` copied from an SDK model field of that meaning. Every case also carries its key (`var key: LogField`, the kernel entry) and its payload as `text: String`, so each field's key is spelled once, in the kernel; an exhaustive `switch` in a unit test makes a kernel field with no case a compile error and a wrong key a test failure. Event names are constants in `LogEvents` | `shared-observability` owner (the facade half) |
| `common/surface` | `C(common)/Surface/` | `CirculationSurface.swift` | The app's one owned SDK surface: `CirculationSurface` refines the SDK's `Approvals` (its four calls `pendingApprovals()`, `listApprovals()`, `approveStep(_:)`, `denyStep(_:)`) and adds the loan surface it carries; `LiveCirculationSurface` forwards the four calls. Declared once in `{Project}CoreCommon` so the shell, every feature and `FakeCirculationSurface` inject one shape | `agent-bindings`' public surface |
| `common/platform` | `C(common)/Platform/` | `AppInfo.swift` | The one reader of the bundle: `displayName` (from `CFBundleDisplayName`), `version`, `build`, `locale`; the only file that names `Bundle.main`. Every string that names the product takes `AppInfo.displayName` as a `%@` argument (D24) | `infrastructure/models/config` |
| `preferences/contracts` | `C(preferences)/Contracts/` | `PreferencesRepository.swift`, `AppPreferences.swift`, `ThemeMode.swift`, `TopLevelDestination.swift` | The port (`var preferences: AsyncStream<AppPreferences>` plus `func set…`), the immutable model with named defaults (`lastTopLevelDestination`, `onboardingCompleted`, …), its enums (`ThemeMode`, `TopLevelDestination` — the tabs of D21; `{Project}AppShell` maps each entry to its label, icon and destination) | `domain/interfaces/repositories` + `infrastructure/models/config` |
| `preferences/storage` | `C(preferences)/Storage/` | `UserDefaultsPreferencesRepository.swift` | The `UserDefaults` implementation: suite injected (`.standard` in the app, a throwaway suite in tests), key mapping from `constants/`, `@MainActor`-safe, an `AsyncStream` continuation per change | `infrastructure/repositories` |
| `preferences/app_group` | `C(preferences)/AppGroup/` | `AppGroupStore.swift`, `AppGroupSnapshot.swift` | The App Group file store the two extension snapshots use: `func write(_ data: Data, for key: String) throws`, `func read(for key: String) -> Data?`, atomic writes, `.complete` file protection, excluded from backup; the snapshot envelope carries a schema version. It stores **user configuration only** (§2.7) | `infrastructure/repositories` |
| `preferences/constants` | `C(preferences)/Constants/` | `PreferenceKeys.swift`, `AppGroupKeys.swift` | `UserDefaults` and app-group key names and file names | `infrastructure/constants` |
| `testing/fakes` | `C(testing)/Fakes/` | `FakePreferencesRepository.swift`, `FakeAppGroupStore.swift`, `FakeClock.swift`, `FakeCirculationSurface.swift`, `RecordingLogger.swift` | In-memory implementations of the app's own ports (`AsyncStream`-backed, with `failNextWith(…)` switches where a call can fail); no logic. `FakeCirculationSurface` is the app-owned surface fake, with the SDK's four approval calls; the SDK surface fakes are swift-sdk's (`{Project}SdkTestingSurfaces`, re-exported), never declared here (L-50) | the in-memory doubles rust tests use |
| `testing/fixtures` | `C(testing)/Fixtures/` | `{Aggregate}Fixtures.swift` | `enum LoanFixtures { static func summary(status: LoanStatus = .active) -> LoanSummary }`: canonical valid SDK models | none (test support) |
| `testing/rules` | `C(testing)/Rules/` | `TestLifetime.swift` | `@MainActor` test helpers and lifetime rules: cancels the model's tasks when the test ends, fails on an un-awaited effect, resets `AppDependencies` | none (test support) |
| `testing/snapshots` | `C(testing)/Snapshots/` | `SnapshotHarness.swift`, `SnapshotMatrix.swift` | The snapshot harness: `ImageRenderer` at a fixed scale and size, a pixel comparison with a stated tolerance, reference PNGs read from `__Snapshots__/` next to the test (no bundle), and the §8 matrix (light/dark × source and translated locale × default/AX2 × 375×667 pt) | none (test support) |

### 4.4 Test categories (layer `testing`)

| Category | Path pattern | File naming | Purpose |
|---|---|---|---|
| `testing/viewmodel_tests` | `FT/ViewModels/` | `{Screen}ViewModelTest.swift` | Given fakes (the `{Project}SdkTestingSurfaces` surface fakes and `{Project}CoreTesting`'s doubles), when `onEvent`, then `state`/`effects`; one `@Suite` per view model; `AsyncSequenceRecorder` collects the effects; `@MainActor` on every suite |
| `testing/ui_tests` | `UITests/` (XCUITest) | `{Screen}UITests.swift`, `NavigationSmokeUITests.swift` | Drive the app with `-uiTestFixture <name>` (S-9); assert by accessibility identifier (`{Feature}Tags`); the smoke test walks every top-level tab and one detail of each; sign-off tests assert the confirm control is disabled until review |
| `testing/snapshot_tests` | `FT/Snapshots/` + `FT/Snapshots/__Snapshots__/` | `{Screen}SnapshotTests.swift` | The `#Preview` states rendered through `SnapshotHarness` on the simulator; light/dark, the source and a translated locale, default/AX2, iPhone SE size; reference PNGs committed; a failure is a build failure |
| `testing/architecture_tests` | `Tests/{Project}ArchitectureTests/` | `LayerDependenciesTests.swift`, `NamingTests.swift`, `PlacementTests.swift`, `FirewallTests.swift`, `SdkAccessTests.swift`, `CommentTemplateTests.swift`, `LocalizationParityTests.swift`, `InlineLiteralTests.swift` | Swift Testing scans of `ios/swift-app/Sources` and `ios/swift-app/App`: the mechanical enforcer of §3.2, §4.6, §4.2 and §5 |
| `testing/unit_tests` | `FT/{Mappers,Formatting,Validation}/`; `Tests/{Project}CoreUITests/{Mappers,Formatting}/`; `Tests/{Project}CorePreferencesTests/Storage/` | `{Name}UiMapperTests.swift`, `{Name}FormatterTests.swift`, `{Name}ValidatorTests.swift`, `UserDefaultsPreferencesRepositoryTests.swift` | Pure Swift tests of mappers, formatters, validators and the preferences implementation (a throwaway `UserDefaults` suite); no snapshot, no UI |

### 4.5 Composition root files and roles

| File (`S/` unless noted) | Role (`comment-structures/composition_root/file.toml [roles]`) | Required header sections beyond title + description |
|---|---|---|
| `App/{Project}App.swift` | `application` | "Scene", "Launch Path" |
| `AppDelegate.swift` | `app_delegate` | "SDK Initialisation", "Process Start-up", "Notification Delegate" |
| `AppDependencies.swift` | `app_dependencies` | "Bindings Provided", "Lifetime" |
| `AppState.swift` | `app_state` | "Gates" (update required, core incompatible, connectivity), "Navigation State", "Feature Flags" |
| `AppGate.swift` | `app_gate` | "Gates", "Precedence" |
| `AppRoute.swift` | `app_route` | "Destinations", "Trust Boundary" |
| `AppTags.swift` | `app_tags` | "Identifiers" |
| `AppText.swift` | `app_text` | "Catalog Keys" |
| `RootScene.swift` | `root_scene` | "Scene Provides" |
| `RootView.swift` | `root_view` | "Tabs", "Navigation", "Effect Collection" |
| `NotificationRouting.swift` | `notification_routing` | "Accepted Notifications", "Trust Boundary" |
| `Platform/SystemClock.swift`, `Platform/OSLogLogger.swift`, `Platform/SDKForwardingLogger.swift` | `technical_adapter` | "Implements", "Isolation" (and, for `SDKForwardingLogger`, "Field Mapping": every field forwarded under its `key` and `text`, with no per-field table) |
| `App/Info.plist`, `App/{Project}.entitlements` | `manifest_and_config` | XML `<!-- -->` header with title, description and stakeholder lines |
| `App/PrivacyInfo.xcprivacy`, `Sources/*/Resources/PrivacyInfo.xcprivacy` | `privacy_manifest` | XML `<!-- -->` header with title, description, the APIs declared and their reasons |
| `Config/*.xcconfig` | `xcconfig` | `//` header with title, description, stakeholder lines |
| `Package.swift` | `package_manifest` | `//` header with title, description, stakeholder lines; one `//` line per target naming its owner |
| `{Project}.xcodeproj/project.pbxproj` | `xcode_project` | `// !$*UTF8*$!` is the file's first line; no comment block is generated into a generated-by-Xcode file; the target list and settings are documented in `folder-structures/build_logic.toml` instead |
| `{Project}.xctestplan`, the shared scheme | `test_plan` | JSON (`.xctestplan`) and XML (`.xcscheme`) take no comment block; documented in `build_logic.toml` |
| `Extensions/{Name}/{Name}Provider.swift` | `extension_target` | "Platform Protocol", "Snapshot Read", "Time Budget" |
| `scripts/*.sh` | `repo_script` | `#` header with title, description, stakeholder lines |
| `.swift-format` | `formatter_config` | JSON: no comments; documented in `design-rules/_cross_cutting/comment-conventions/formatting.toml` |

`manifest_and_config` is the name kotlin-sdk's and kotlin-app's `composition_root/file.toml` use; `privacy_manifest`, `xcconfig`, `package_manifest`, `xcode_project`, `test_plan`, `extension_target`, `repo_script` and `formatter_config` are this target's additions to the role list kotlin-sdk's and kotlin-app's `composition_root/file.toml` share.

### 4.6 File and declaration naming (deviation from rust-backend)

Swift files are **PascalCase and named after the primary declaration** (`RenewalDetailViewModel.swift`), as the Swift API Design Guidelines and SwiftPM's conventions expect; a lower_snake file name would be flagged by `swift-format` and read as a C file. Config-side category spelling stays rust-backend's lower_snake (`ui_models`, `designsystem/theme`) so the category map stays 1:1 with the other targets, but the **emitted folder is `{category_dir}`**: the last segment in PascalCase (`UiModels`, `Theme`, `ViewModels`). The rule is stated once in `naming/file-naming.toml` and every folder-structures file carries `[folder_template] folder_segment = "{category_dir}"`.

One primary declaration per file, with an explicit exception list in `file-naming.toml`: `{Feature}Destination.swift` (one enum; its `Case` types are nested), `{Feature}Callbacks.swift` and `{Feature}Dependencies.swift` (one struct each), `{Feature}Tags.swift`/`{Feature}PresentationConstants.swift` (many `static let`s in one `enum`), theme token files (`Color.swift`, `Typography.swift`, … hold many top-level `static let`s), `*Previews.swift` (many `#Preview` declarations), and `AppLogField.swift` (one enum with its payload types). File name = the category noun for these.

Three `{Project}CoreUI` files are named exceptions to their category's pattern, listed in `file-naming.toml`: `UiModels/UiText.swift` (the localised-or-plain text type every mapper returns; it is no `{Name}UiModel`), `UiModels/LoanStatusText.swift` (the loan status text and its colour role; it is no `{Name}UiModel`) and `Mappers/ErrorMessageMapper.swift` (the one code → `UiText` table; it maps no SDK model, so it is no `{Name}UiMapper`). Type prefixes: `{Project}` is used only in `{Project}CoreDesignSystem`, `{Project}AppShell`, the package's product names and the app target, with three named exceptions in `type-naming.toml`: `{Project}AppInfo` (the bundle reader) and `{Project}Icons` (the symbol facade) keep the prefix because they name product-wide things, and the `Logger`/`AppLogField`/`LogEvents` types in `{Project}CoreCommon` carry no prefix at all (they are technical, as kotlin-app's `{Project}Dispatchers` was its one exception).

Test names: `@Test("given … when … then …")` display names in unit tests; `test{Subject}_{Condition}_{Expected}` method names in XCUITest (XCTest's selector rules); no test names with spaces outside the `@Test` display string.

### 4.7 rust-backend categories deliberately not used

| rust-backend category | Why not here |
|---|---|
| the whole `domain` layer (`models/*`, `specifications`, `events`, `interfaces/*`, `errors`, `constants`) | The app owns no aggregate, no invariant and no vocabulary: kernel types come from `{Project}SdkKernel`, read models from `{Project}Sdk` (D5). Its one port, `PreferencesRepository`, is a `preferences/contracts` file |
| the whole `application` layer (`messages`, `orchestration/{handlers,services}`, `transformation/{factories,validators}`, `dtos`, `errors`, `constants`) | The SDK is the app's application layer (D4). Orchestration of one screen is its view model; input validation is `Presentation/Validation`; mapping to display shapes is `Presentation/Mappers` |
| the whole `infrastructure` layer except what `{Project}CorePreferences` keeps (`repositories`, `models/config`, `constants`) | No adapters of its own: the SDK adapts the backend and the device. No actors (no background workers), no clients (single client path), no persistence models (no database) |
| `presentation/{requests,responses/errors,middleware,extractors,websocket,commands}` | HTTP/CLI concepts. Their roles map to UiEvent, `ErrorMessageMapper`, and nothing (no middleware in a UI) |
| `dependency_owner` tiers 2 and 3 (proc macros, `macro_rules!`) | Swift has a macro system, but the app declares no macro: the stack uses no user-defined macro, and a macro would need its own target and its own rule set. `@Observable` is the SDK's macro, used as Apple ships it |
| `composition_root/{bootstrap,server,bin}` roles | Replaced by the iOS roles of §4.5 |

### 4.8 rust-backend and kotlin-app rule files deliberately not used, folded or renamed

| Source rule file | Disposition | Reason |
|---|---|---|
| `patterns/builder-pattern.toml` | dropped | Swift memberwise initialisers and default arguments cover construction; preview inputs use fixtures |
| `patterns/strategy-pattern.toml` | dropped | The only interchangeable implementations are `Logger` and the fakes, both covered by `dependency-injection.toml` |
| `patterns/factory-pattern.toml` | replaced by `patterns/dependency-injection.toml` | `AppDependencies` constructs the graph; there are no factories |
| `patterns/repository-pattern.toml` + a `use-case-pattern` | replaced by `patterns/sdk-access.toml` | No repository/use-case tier (D4); the pattern that needs rules is "how presentation calls the SDK" |
| `validation/business-validation.toml` | dropped | The app owns no business invariant (brief §1); `input-validation.toml` remains |
| `validation/constraint-validation.toml` | dropped | The app declares no value type with invariants (kernel types are the SDK's) |
| `error-handling/domain-errors.toml` + `application-errors.toml` | replaced by `error-handling/error-messages.toml` | The app has no error hierarchy of its own: errors are `SdkError` with kernel `ErrorCodes` (D26); the app's error concern is turning codes into messages |
| `type-system/newtype-pattern.toml`, `phantom-types.toml` | replaced by `type-system/exhaustive-enums.toml` | No newtypes to declare; the exhaustive `switch` over an `enum` and `if case`/`guard case` are the app's type-system concern |
| `external-crates.toml` | renamed `external-libraries.toml` | Swift has packages, not crates |
| `organization/shared-vs-modules.toml` | renamed `organization/feature-vs-core.toml` | Android's word for the same decision rule, kept for a side-by-side read with kotlin-app |
| `comment-conventions/date-format.toml` | not copied; cited | The date format is `_cross_target`'s, in `comment-structures/_stakeholder_metadata.toml` (`DD-MMM-YYYY`), cited through `must_read`. The line length is `_cross_target` §6.2's `_rendering.toml` line-length row, which this target's `formatting.toml` restates only with the same value (100); None versus N/A stays a per-target `none-vs-na.toml`, copied (§9.1 item X3) |
| kotlin-app's `gradle-conventions.toml`, `compose-*` rules, `play-policy.toml` | renamed `organization/swift-package-conventions.toml`, `organization/xcode-project-conventions.toml`, `patterns/observation.toml`, `patterns/concurrency.toml`, `app-review-policy.toml` | Gradle and Compose have no Swift counterpart; Play's policy duties become App Review's, and both are the platform's declaration rules |
| all others (layer-dependencies, separation-of-concerns, no-inline-literals, primitive-wrapping, constants-placement, dependencies/*, organization/{folder-structure-rules,module-communication,new-project-setup}, naming/*, error-propagation, input-validation, comment-conventions/{formatting,prefixes,inline-comments,none-vs-na}) | adapted | see §7.2 |

---

## 5. Dependency firewall

### 5.1 Principle

Every Apple framework has ONE owning target that imports it and is the only target that may name it, unless the table below marks it "language": SwiftUI, Foundation and Observation are the language of a SwiftUI app and are imported wherever the layer table allows. A third-party package is not adopted at launch at all: the app's only dependencies are Apple's frameworks and swift-sdk's products, so the firewall has no version catalogue to manage and the supply-chain question is closed by construction (D14). Adding a package means a new ledger row, a decision and a change here, never a `Package.swift` line in a feature.

The swift-sdk is first-party and is treated like rust-backend's `shared-{module}-application` crates: `{Project}Sdk` is importable from presentation (surfaces only through `init` parameters; types anywhere), from `{Project}CoreCommon` (the public surface protocols and models `CirculationSurface` refines), from `{Project}CoreUI` (types), from `{Project}CoreTesting` (the models its fixtures build; it re-exports `{Project}SdkTestingSurfaces`) and from `{Project}AppShell` (initialisation, surface provision, gates, log forwarding). `{Project}SdkKernel` is importable everywhere, directly only in `{Project}CoreCommon` and `{Project}CoreTesting`. Every other swift-sdk target is forbidden (§1).

### 5.2 Framework shortlist (purpose, owner, who may import)

| Framework / product | Purpose | Owner (the one target that may import it) | May be imported in |
|---|---|---|---|
| Swift standard library, Foundation, Observation | Language, collections, `Date`/`Locale`/`FormatStyle`, `@Observable` | every target but `{Project}CoreCommon` (language) | everywhere; `URLSession`, `URLRequest` and `NWConnection` are banned everywhere (§5.3) |
| SwiftUI | Views, `NavigationStack`, `TabView`, `@State`/`@Bindable`, `.task`, environment | every UI target (language) | features, core UI/designsystem, AppShell, previews |
| UIKit | The window/scene, `UIApplication.open`, `UIViewRepresentable` (secure screen, graphics host), `UIGraphicsImageRenderer` | `{Project}CoreUI` (representables and launchers), `{Project}AppShell` (`AppDelegate`), `{Project}CoreTesting` (the snapshot renderer) | those three only; **never a feature** |
| SafariServices | `SFSafariViewController` for a checkout page or a backend-supplied link | `{Project}CoreUI` | `Components/CheckoutLauncher.swift`, `Components/LinkLauncher.swift` only |
| LocalAuthentication | Face ID / Touch ID / device passcode as an extra factor on a high-value sign-off | the sign-off feature | `Components/DeviceCredentialGate.swift` only |
| UserNotifications | The authorization request and the notification delegate | `{Project}CoreUI` (`RuntimePermissionRequester`), `{Project}AppShell` (`AppDelegate` as `UNUserNotificationCenterDelegate`) | those two files only |
| AVFAudio | The microphone permission probe | `{Project}CoreUI` | `Components/RuntimePermissionRequester.swift` only |
| OSLog | The debug logger | `{Project}AppShell` | `Platform/OSLogLogger.swift` only |
| CallKit | `CXCallDirectoryProvider` | the extension target the product companion §2.7 gives a call-directory capability | that extension target's one file only |
| FamilyControls | The Family Activity authorization and the app, category and domain selection | the feature the product companion §2.4 gives that capability, and its `Extension` product | the feature's authorization gate, app picker and scheduler; the Extension product's selection codec and monitor only |
| DeviceActivity | The device-activity schedule and its interval events | the feature's scheduler and the extension target | the feature's scheduler and the extension target's one file only |
| ManagedSettings | The ManagedSettings shield store | the Extension product | its shield store only |
| Swift Testing | Unit, architecture and snapshot assertions | every test target (test language) | `Tests/`, `FT/` |
| XCTest | XCUITest, `XCTMetric`, `XCTApplicationLaunchMetric` | the UI-test target and `{Project}CoreTesting`'s performance helpers | `UITests/`, `Sources/{Project}CoreTesting/Rules/` |
| swift-sdk `{Project}Sdk` (with the re-exported `{Project}SdkKernel`, `{Project}SdkCommonApi` and the `{Project}Sdk{Module}Api` products) | Everything the backend and the device do | every feature, `{Project}CoreCommon`, `{Project}CoreUI`, `{Project}CoreTesting`, `{Project}AppShell` | per §3.2 |
| swift-sdk `{Project}SdkTestingSurfaces` | A `Fake{Surface}` for every public surface | `{Project}CoreTesting` only | test targets through `{Project}CoreTesting` |
| swift-sdk `{Project}SdkTesting` | Contract fakes, for tests that implement a contract | no app target at launch | not declared; the app's test support uses `{Project}SdkTestingSurfaces` |

### 5.3 Banned (never added, scanned for)

- Networking in the app: `URLSession`, `URLRequest`, `NWConnection`, `Network.framework`, `WKWebView`, any WebSocket client, any third-party HTTP or GraphQL package. Single client path through the SDK; checkout pages and backend-supplied links are opened, never fetched.
- Serialization of payloads: `JSONDecoder`/`JSONEncoder` over a wire model (they are allowed for the app's own preference and snapshot envelopes only), `Codable` conformance on an SDK model, any generated wire type.
- Local databases and stores: SwiftData, Core Data, Realm, GRDB, SQLite.swift, a hand-rolled file database. `UserDefaults` and the app-group snapshot (§2.7) are the only persistence.
- Image loaders: Kingfisher, SDWebImage, Nuke, any remote-image view (D16: no remote images at launch).
- Background work and scheduling: `BGTaskScheduler`, `BackgroundTasks`, background URL sessions, a notification service extension, any push transport (`_cross_target` D34: no device push at launch; the SDK posts local notifications).
- Reactive and architecture frameworks: Combine for new code, RxSwift, ReactiveSwift, The Composable Architecture, RIBs, any MVVM/coordinator framework, any navigation library (FlowStacks, NavigationBackport, Stinsen), `ObservableObject`/`@Published` (Observation only), `@EnvironmentObject` (constructor injection only).
- Dynamic-injection and mocking frameworks: Swinject, Factory, Needle, Resolver, swift-dependencies, Mockable, Cuckoo, SwiftyMocky, OHHTTPStubs. Fakes only (D13).
- UI and animation packages: Lottie, SnapKit, Hero, Charts, IQKeyboardManager, SwiftMessages, any third-party design system, any view-introspection library (`Introspect` and the like): the stack uses Apple's own APIs only.
- Snapshot and test frameworks: pointfree `swift-snapshot-testing`, `iOSSnapshotTestCase`, `Quick`/`Nimble`, `ViewInspector`. The app's own harness is the snapshot tool (D11), and Swift Testing is the assertion library.
- Logging, analytics, ads and attribution: swift-log, CocoaLumberjack, any analytics, crash-reporting, attribution, ads or A/B SDK (`_cross_target` D15; a backend-served disclosure card carries a mandatory translated label, D17), `AppTrackingTransparency` and IDFA (the app never tracks).
- Payments: any payment-provider SDK, StoreKit or any in-app-purchase API for a top-up or any other credit. The product layer fixes the route to the backend checkout page (product companion §2.4; decided, no marker in this stack file); payments open a backend-issued page or a payment-app URL, and the launcher result is never proof of payment.
- Secrets and key material: the Keychain, `Security.framework`, `CryptoKit` and any key generation in the app. The SDK owns the key material and the store; the app holds no secret (`_cross_target` §9.2.6).
- Language-level escapes that hide the architecture: `Task.detached`, `DispatchQueue.*`, `@unchecked Sendable`, `@preconcurrency import`, `@_exported import` (only swift-sdk's `{Project}Sdk` re-exports), `unsafeBitCast`, `withUnsafe*` (outside a justified representable), `fatalError` in a `main` target, `try!`/`as!` in a `main` target, `NSLocalizedString`/`Bundle.main.localizedString` (use `String(localized:bundle:)`), `UserDefaults.standard` outside `{Project}CorePreferences`, `Color(red:green:blue:)`/`Font.system(size:)` outside `Theme/`, `Text("literal")` (use a localised key), `NavigationLink(destination:)`.
- Build-time code generation and script phases: no `Run Script` build phase that generates source, no Sourcery/SwiftGen (String Catalogs generate their own symbols), no `xcodegen`/`tuist`.

### 5.4 Enforcement

SwiftPM makes the target-level firewall mechanical (a target that does not declare a product cannot import it; the manifest is the one dependency list). The declaration-level rules (`{Project}Sdk` only in `{Project}AppShell`, surfaces only as `init` parameters, `@Observable` only in `ViewModels/`, `ObservableObject` nowhere, `#Preview` only in `Previews/` and only in `#if DEBUG`, `UIKit` only at the sites §5.2 lists, `LocalAuthentication` only in one file, `UserDefaults` only in `{Project}CorePreferences`, `SecureScreen` on the screens D19 lists, `#if os(iOS)` nowhere) are enforced by `{Project}ArchitectureTests` in Swift Testing, which scans the source tree. Call-site literals (`Text("…")`, `Color(`, `.font(.system(size:`, `.frame(width:` with a number) are caught by `InlineLiteralTests`, the counterpart of kotlin-app's custom `checkInlineLiterals` lint, and named honestly as a test rather than a compiler plugin in `no-inline-literals.toml [enforcement_mapping]`. `ios/swift-app/scripts/check-boundaries.sh` re-checks the import graph without Xcode for the repo's `just check-boundaries`, and `swift-format lint --strict` is the formatting gate. The compliance prompts (§7.5) scan the same rules and tell the agent to run the mechanical checks first.

## 6. Element types and comment syntax

### 6.1 Element mapping

The element set is the Swift column of `_cross_target` `comment-structures/_element_map.toml` (its §6.1), which holds the committed Swift cells: `file`, `struct`/`class`, `enum`, `extension`, `protocol`, `method`, `function`, `property`, `case`, `static let`, `typealias`, with `trait_impl` folded into the type header and `impl-constant` folded into `static let`. This target uses exactly those files, including the Swift column's **`view`** row (a `struct` conforming to SwiftUI's `View`), committed in `_cross_target` `comment-structures/_element_map.toml` for the reason kotlin-app added `composable` (kotlin-app's X5, L-61): a SwiftUI view's sections (`State`, `Body`, `Accessibility`, `Strings & Tokens`, `Previews`) are not a plain struct's; its comment structures are `comment-structures/**/view.toml`. There is no `string-entry` for Swift: the app's strings live in String Catalogs (`.xcstrings`, JSON), which take no comments; their key rules live in `design-rules/resources/strings.toml` and their parity is a test (§4.4).

| rust-backend element file | swift-app element file | Swift construct it governs | Comment syntax |
|---|---|---|---|
| `module.toml` (`//!` header) | `file.toml` | The file header of every `.swift` file in the category folder | `//` lines with `#`/`##` section lines, at the top of the file, before the first `import`; a header does not attach to a declaration, so DocC does not warn |
| `struct.toml` | `struct.toml` | `struct` (UiState structs, UiModels, validators, `{Feature}Dependencies`, `{Feature}Callbacks`, `AppDependencies`, `AppPreferences`, `SnapshotHarness`, fixtures, `{Project}Icons`, theme token holders, the `@main` `App`); a type whose purpose is conforming to a protocol (`UserDefaultsPreferencesRepository`, fakes, loggers, `AppDelegate`) takes the same template with the required `Conformances:` section (`_cross_target` §6.1: `trait_impl` folds into the type header) | DocC `///` |
| `struct.toml` | `class.toml` | `class`, `final class`, `@Observable final class` (view models, `AppState`, observable stores) | DocC `///` |
| `enum.toml` | `enum.toml` | `enum` (UiState with associated values, UiEvent, UiEffect, `{Feature}Destination`, `ValidationResult`, `AppLogField`, `ThemeMode`, `TopLevelDestination`, `AppRoute`, `AppGate`) | DocC `///` |
| `impl.toml` | `extension.toml` | `extension` only, Swift's one impl block: a protocol conformance written apart from the type, a nested helper group; not a general "group of functions" (a file of free functions is a `function.toml` subject) | DocC `///` |
| `trait.toml` | `protocol.toml` | `protocol` and a protocol with associated types (the app declares `Logger` and `PreferencesRepository`, and no protocol it does not own) | DocC `///` |
| `method.toml` | `method.toml` | Member functions (`onEvent`, mapper methods, `Logger` methods, validator `validate`, fixture builders, fake switches) | DocC `///` |
| `function.toml` | `function.toml` | Top-level and static functions that are not view bodies (`func {feature}Destination(…)`, `AppDependencies.live()`, `Task` helpers) | DocC `///` |
| — | `view.toml` (this target; `swift-sdk.md` §9a item 9) | Any `struct` conforming to `View`: Route, Screen, component, `{Project}Theme`, `RootScene`, `RootView`, `GraphicsHostView`, `SecureScreen`. New because a view needs sections no server element has | DocC `///` |
| `inline-field.toml` | `property.toml` | Stored and computed properties, `@State`/`@Environment`/`@Bindable` properties, `let` fields of a struct, view-model `state`/`effects` | one-line DocC above the property (two lines at most) |
| `inline-variant.toml` | `case.toml` | `enum` cases and their associated values | one-line DocC |
| `inline-constant.toml` + `impl-constant.toml` | `static-let.toml` | `static let`/`static var` constants, theme token values, `PreferenceKeys`, `LogEvents`, `{Feature}Tags`, `{Project}Icons` entries | two-line DocC (`description - justification` / `Used by: …`) |
| type alias (the source has no element for it) | `typealias.toml` | `typealias` (`SdkResult<T>` if the SDK declares one; the app itself declares none) | DocC `///` |

The full template applies by declaration kind, regardless of access level: every named `struct`, `class`, `enum`, `protocol`, `extension` and `view`, every method and function, and every top-level or static property carries it. The rust `[private_helpers]` rule (one DocC line, no stakeholder block) covers only `private` members and `private` top-level functions, the `body` property of a view, `#Preview` declarations, and the members of a type that satisfy a protocol requirement. Test code is exempt except the file header (as in rust `[test_code]`). A file header is written for test files too — the built Android code does this and the kotlin-app blueprint does not (§12.1).

Fallback (as rust `fallback_element_template`): an element whose category folder has no file of its kind takes `comment-structures/composition_root/{element}.toml`; `composition_root/` therefore holds every element kind, `view` included (11 files, §7.4). A view in a folder without `view.toml` takes `composition_root/view.toml`; an implementing type takes the folder's `struct.toml`/`class.toml` and its `Conformances:` section; an `extension` in a folder without `extension.toml` takes `composition_root/extension.toml`? No: `composition_root/` holds `extension.toml` (a protocol conformance is common there). `file.toml` has no fallback: it is in every category.

### 6.2 Rendering rules (`comment-conventions/formatting.toml`)

The per-language comment syntax, the date format, the stakeholder block and the language-neutral section grammar are `_cross_target`'s (`comment-structures/_rendering.toml`; `_stakeholder_metadata.toml`, which also holds the date format) and are cited through the one citation mechanism `_cross_target` §7.2 allows, a `[cross_cutting] must_read` list of root-anchored paths, never restated (a `[local_notes]` table may say where this target places a cited concept). The line length is the `_rendering.toml` line-length row (100 columns) — the Swift column holds the value; `line_length` below restates it with the same value, the only restatement §6.2 allows. None versus N/A is not a rendering concern and stays in this target's own `comment-conventions/none-vs-na.toml`, copied from rust-backend's like every other target's (`_cross_target` §6.2). swift-app's `formatting.toml` holds only what is specific to this target:

```toml
[cross_cutting]                    # the only citation mechanism (_cross_target §7.2): root-anchored paths, content never restated
must_read = [
  ".code-generation-config/stack/_cross_target/comment-structures/_rendering.toml",                 # block form, section headings, stakeholder line form and exemptions per language
  ".code-generation-config/stack/_cross_target/comment-structures/_stakeholder_metadata.toml",      # the eight lines every template pulls in through the include entry of §6.3, and the date format (DD-MMM-YYYY)
  ".code-generation-config/stack/_cross_target/comment-structures/_element_map.toml",               # the Swift element rows of §6.1
  ".code-generation-config/stack/_cross_target/design-rules/comments/cross-language-comments.toml", # the obligations of every language's comment-structures
]

[swift_app_formats]
file_header        = "//"            # one "// " line per line, with "#"/"##" section lines as text; no /* */ block
element_doc        = "///"           # DocC for struct, class, enum, protocol, extension, method, function, view; one "/// " line per output line
inline_doc         = "///"           # one line (two at most) for properties and cases; two lines for static lets
body_comment       = "//"            # implementation comments with the prefixes of prefixes.toml
no_block_tags      = true            # no "- Parameter", "- Returns", "- Throws", "- Note": DocC's symbol-graph directives are a second grammar and a missing colon changes a section into a paragraph; Parameters:/Returns:/Throws:/Isolation: are plain labelled lines as in rust-backend
no_comment_in_json = true            # .xcstrings, .xctestplan, .swift-format, project.pbxproj and .xcscheme take no comment block (§4.5)
line_length        = 100             # the value _cross_target _rendering.toml's line-length row will carry for Swift (§6.2, `swift-sdk.md` §9a item 9); matches the code-structures [formatting] 100 columns and .swift-format
header_blank_lines = 1               # one blank "//" line between the header and the first import

[private_helpers]
applies_to = ["private members and private top-level functions", "the body property of a view", "#Preview declarations", "members satisfying a protocol requirement in an implementing type"]
content    = "One DocC line saying what the helper does; no stakeholder lines"
not_exempt = "internal and public visibility: every named struct, class, enum, protocol, extension, view, method, function and static property carries the full template whatever its access level"

[test_code]
targets     = ["Tests/", "UITests/"]
module_header = "the full file header of §6.1: title, description, Provides, Related Files, layer, context, Swift Package, team and the eight stakeholder lines (the built Android code does this; §12.1)"
exempt_elements = ["test methods and @Test functions", "test fixtures local to the file", "#expect/#require lines"]

[module_header]
fallback = "A file no category template governs (Package.swift, project.pbxproj, Info.plist, entitlements, xcconfig, scripts, .swift-format) takes composition_root/file.toml with the matching [roles] entry of §4.5; a JSON or XML file that cannot carry a comment takes no block and is documented in build_logic.toml"

[domain_expert_defaults]           # the only sanctioned override of mode.toml's 'Product Owner' (_cross_target §6.3); role names are final (L-05 decided), never e-mail addresses
lookup_order = ["file_markers", "target", "layer_category", "mode_default"]   # the first match wins; mode_default is config/mode.toml's 'Product Owner'

[domain_expert_defaults.file_markers]   # per-file overrides: a file whose name starts with one of these prefixes, in any target
"Privacy"        = "Security Lead"
"Consent"        = "Security Lead"
"AgeGate"        = "Security Lead"
"SignIn"         = "Security Lead"
"CodeEntry"      = "Security Lead"
"DeviceCredential" = "Security Lead"

[domain_expert_defaults.target]
"{Project}Feature{Renewals}" = "Security Lead"   # the sign-off feature, per the product companion's mapping

[domain_expert_defaults.layer_category]  # keyed "{layer}/{category}", "*" for every category of the layer ([layer_values] of folder-structure-rules.toml)
"presentation/*"      = "Product Owner"
"designsystem/*"      = "Design Lead"
"resources/strings"   = "Localization Lead"   # a product role, final
"resources/assets"    = "Design Lead"
"common/*"            = "iOS Platform Lead"
"preferences/*"       = "iOS Platform Lead"
"testing/*"           = "iOS Platform Lead"
"composition_root/*"  = "iOS Platform Lead"
"extensions/*"        = "iOS Platform Lead"
```

A Swift element header, rendered (`ViewModels/method.toml`, the `onEvent` entry point of `RenewalDetailViewModel`; `Domain_expert` from the sign-off target key):

```swift
/// Applies one user intent from the renewal detail screen to the screen state.
///
/// Purpose: A `holdConfirmed` event on a reviewed approval calls `Circulation.approveStep(approvalId)`
/// once and, for a payment or purchase the user completes themselves, emits the `CheckoutHandoff`
/// it returns as `openCheckout`; `denyClicked` calls `Circulation.denyStep(approvalId)`. An approval the
/// SDK no longer lists becomes `expired` rather than an error, and a decision already made
/// elsewhere becomes `alreadyDecided`, so the controls never lie about a stale screen.
///
/// Parameters:
/// - `event: RenewalDetailUiEvent`: the intent the screen raised (reviewAcknowledged,
/// holdConfirmed, denyClicked, retryClicked)
///
/// Returns: Void; the result arrives as the next `state` value and, for a hand-off, as
/// `RenewalDetailUiEffect.openCheckout`. An `SdkError` whose code is
/// the app's expired-approval or already-decided-approval code becomes its `UiText` through
/// `ErrorMessageMapper`.
///
/// Isolation: main actor; the call is awaited in the model's own task; the surface calls are
/// main-safe by the SDK's contract, and cancelling the task abandons the call, never the run.
///
/// Created_on: 31st-Oct-2026
/// Created_by: Rusty
/// Updated_on: N/A
/// Updated_by: N/A
/// Reviewed_by: Tech Lead
/// Review_date: N/A
/// Domain_expert: Security Lead
/// Related_tickets: N/A
func onEvent(_ event: RenewalDetailUiEvent) async
```

A file header, rendered (the `//!` sections of rust become `#`/`##` text lines):

```swift
//
// # Renewal Detail Screen
// Renders one pending approval of any kind and collects the user's explicit decision. The body
// comes from the mapper, the gate and the in-flight flag from the view model, and the launcher
// from the shared core; the screen builds no checkout target and reads no resource for data.
//
// ## Provides
// - `RenewalDetailRoute`: the stateful entry wired by the renewals destination builder
// - `RenewalDetailScreen`: the stateless screen rendered from `RenewalDetailUiState`
//
// ## Related Files
// - `RenewalsDestination.swift`: the destination the route is registered under
// - `{Project}CoreUI`'s `CheckoutLauncher` and `ObserveEffects`: the shared launchers
//
// ## Architecture Layer: Presentation (feature)
// ## Bounded Context: renewals
// ## Swift Package: {Project}FeatureRenewals
// ## Team: AI Developer
//
// Created_on: 31st-Oct-2026
// Created_by: Rusty
// … (the eight stakeholder lines)
//
import SwiftUI
```

Inline docs, rendered:

```swift
/// The renewal the screen shows - nil until the first load; drives every other field
private(set) var renewal: RenewalUiModel?

/// The user has reviewed the mandatory fields of this kind; the confirm control becomes enabled
case reviewed

/// Hold duration of the confirm control (600 ms) - long enough to prevent slips, short enough not to feel broken
/// Used by: RenewalDetailScreen, RenewalDetailScreenTests
static let confirmHold: Duration = .milliseconds(600)
```

### 6.3 Stakeholder metadata block

Every element template ends with ONE `[[sections]] type = "include" path = ".code-generation-config/stack/_cross_target/comment-structures/_stakeholder_metadata.toml"` entry (root-anchored, `_cross_target` §6.3 and §7.2), placed where rust-backend puts order 9, and nothing else: a generator expands it to the eight lines (`Created_on` … `Related_tickets`); their order, their sources (`config:config/developer.toml:…`, `config:config/reviewer.toml:…`, system date), the `config/mode.toml` behaviour and the Swift line form (`/// Created_on: {date}`, `_rendering.toml`) are `_cross_target`'s. The `source` key is never overloaded to point at `_cross_target`. Placement: the LAST lines of the DocC block, after every content section, preceded by a blank `///` line; in a file header, the last `//` lines before the blank line above the first `import`.

### 6.4 Section sets per element (what rust's `Generics`/`Lifetimes` become)

- `Generics:` stays (Swift has generic parameters; `None` when absent). `Lifetimes:` is dropped everywhere (no such concept). `Sendable:` replaces `Thread Safety:` for a type that crosses an isolation boundary, with `Isolation:` (which actor, whether it is `@MainActor`, `Sendable`, `@unchecked Sendable` with its justification — the last one is banned, so the section says why it is not needed).
- `view.toml`: `State:` (stateless or stateful; what is hoisted, which callbacks), `Body:` (what it composes and what it must not compute), `Accessibility:` (labels, hints, values, traits, identifier, reading order, Dynamic Type behaviour), `Strings & Tokens:` (the localised keys and the theme tokens used; required so the no-inline-literals scan has a declared list), `Previews:` (the previews covering it).
- `ViewModels/class.toml`: `UI State:`, `Events Handled:` (one per event), `Effects Emitted:`, `Surfaces Used:` (the SDK surfaces and the ports injected), `Isolation:` (`@MainActor`; what runs `nonisolated`), `Cancellation:` (which task is cancelled when, and what cancellation does to the SDK call), `Error Handling:` (which error codes reach the user as which `UiText`).
- `State/enum.toml` and `struct.toml`: `Cases:` or `Fields:`, `Invariants:`, `Stability:` (`Equatable`, `Sendable`, `Identifiable`), `Initial State:`; for a UiEffect: `Delivery:` (one consumer, `.task`-scoped, never replayed).
- `Navigation/enum.toml` (`{Feature}Destination`) and `function.toml` (the builder): `Route Arguments:`, `Callbacks:` (cross-feature moves the app wires), `Back Stack Behaviour:`.
- `struct.toml` of an implementing type (`Storage`, `Fakes`, the `Platform/` adapters through `composition_root/struct.toml`): `Conformances:`, `Isolation:`; for `UserDefaultsPreferencesRepository` also `Keys:`; for fakes `Switches:` (the `failNextWith` controls); for `SDKForwardingLogger` also `Field Mapping:` (every field forwarded under its `key`, the kernel `LogField`, with its `text`; no per-field entries).
- `Validation/struct.toml` (the validator) and `method.toml` (its `validate`): `Rules Checked:`, `Result Variants:`.
- `common/logging/*`: `Fields Allowed:` (one entry per `AppLogField` case with its payload type and its kernel `key`), `Never Logged:`.
- Composition root roles: §4.5.

---

## 7. File inventory

Sub-folders keep rust-backend's five names: `folder-structures/`, `design-rules/`, `code-structures/swift/`, `comment-structures/`, `compliance-test-prompts-for-llm-agent/`. The composition root is named `composition_root` in all four structured sub-folders; the extension targets get a `extensions/` folder in the same four. Totals: **40 + 83 + 53 + 123 + 1 = 300 files**, 82 `rule_id`s and 86 compliance rows. The count is this target's, not kotlin-app's: the SwiftUI view element, the extension targets and the privacy manifest are new, and there is no `compose_compiler_config`, no screenshot source set and no mirror.

### 7.1 `folder-structures/` (40 files)

Same TOML shape as rust-backend's category files: `[category] name / layer / description` (`layer` is one of the values defined once in `organization/folder-structure-rules.toml [layer_values]`: `presentation`, `resources`, `designsystem`, `common`, `preferences`, `testing`, `composition_root`, `extensions`, and `cross_cutting`, which only the `design-rules/_cross_cutting/` files use, §7.2); `[paths]` with `feature_path` (optional: only categories features hold), `core_paths = { ui = "...", designsystem = "..." }` (one key per core target holding the category) and `app_path` (optional: composition-root files), plus `source_set` (`main` | `test`); `[files] main_file`; `[structure] creates_directory / nesting_level / file_per_entity / folder_segment = "{category_dir}"`; `[examples] feature_example / core_example / app_example`; `[package_template]` with `module_line = "// target: {Target}"` and `import_form`; `[swift_target]` naming the target kind and its product.

| File | Content |
|---|---|
| `module_layout.toml` | The Xcode target and SwiftPM target map of §2.2: the app target, the shell and core products, one feature product per product companion §2.4 row (and its `phase = 2` rows recorded, never generated), the extension targets, the test targets, and `[swift]`: the facts a generator must know (`swift-tools-version: 6.2`, platform 17.0, Swift 6 language mode, `defaultIsolation(MainActor.self)`, warnings as errors, one `Package.swift`, synchronized folders, `.xcconfig` ownership, the scheme and the `.xctestplan`, the real scripts `check-manifests.sh`, `check-boundaries.sh`, the `swift-format lint` invocation, and the deployment/toolchain values read from `generated/artefacts.toml [ios]`, D9). Analogue of `folder-structure-rules.toml [root_structure]` + the `target_naming` table |
| `dependency_owner.toml` | The §5.2 table as data: `[[owners]] framework / purpose / owner_target / importable_in`, `[banned]` with reasons, `[sdk]` (allowed: `{Project}Sdk` (the facade, re-exporting `{Project}SdkKernel`, `{Project}SdkCommonApi` and the four `{Project}{Module}Api`), `{Project}SdkKernel` directly from `{Project}CoreCommon` and `{Project}CoreTesting` only, `{Project}SdkTestingSurfaces` in test targets through `{Project}CoreTesting` only; the forbidden list = every implementation target of swift-sdk, the generated bindings and the binary core), `[catalog_fragment]` (no third-party row at launch; the file records that the app adds none) |
| `build_logic.toml` | The project, xcconfig, scheme and test-plan ownership (§2.7–§2.8): the target list, the synchronized folders, the `Config/*.xcconfig` keys, the scheme's Test action, the test plan's metrics, the two scripts, the `just` recipes the target needs (§2.9), the `PRODUCT_BUNDLE_IDENTIFIER` derivation, and the extension targets' bundle ids |
| `composition_root/app_target.toml` | The Xcode app target's files of §2.6 with roles (§4.5), the `Info.plist` allowlist (keys and usage descriptions), the entitlements allowlist, the `PrivacyInfo.xcprivacy` data types, `Assets.xcassets`, and the rule that the target holds no logic |
| `composition_root/app_shell.toml` | `{Project}AppShell`'s file list with roles, the four sanctioned SDK uses (§2.6), the `AppDependencies` factories, the `Platform/` adapters included, and the test targets that belong to the shell |
| `composition_root/app_extensions.toml` | The extension targets of §2.7: one per product companion row, each with its bundle id, its one Swift file, the `Extension` product it links, the app-group snapshot schema version and the file-protection rule |
| `presentation/screens.toml`, `components.toml`, `viewmodels.toml`, `state.toml`, `ui_models.toml`, `mappers.toml`, `formatting.toml`, `validation.toml`, `navigation.toml`, `dependencies.toml`, `previews.toml` (`source_set = "main"`, `#if DEBUG`), `constants.toml` (12) | One per §4.1 category |
| `resources/strings.toml`, `resources/assets.toml`, `resources/privacy_manifest.toml` (3) | `Localizable.xcstrings` with `[locales]` (the shipped locale list, D10) and key prefixes; asset-catalog naming; the required-reason API table per module |
| `designsystem/theme.toml`, `designsystem/components.toml`, `designsystem/icons.toml` (3) | Token files, the base components and the icon facade |
| `common/concurrency.toml`, `common/logging.toml`, `common/platform.toml`, `common/surface.toml` (4) | `{Project}CoreCommon` categories |
| `preferences/contracts.toml`, `storage.toml`, `app_group.toml`, `constants.toml` (4) | `{Project}CorePreferences` categories |
| `testing/fakes.toml`, `fixtures.toml`, `rules.toml`, `snapshots.toml`, `viewmodel_tests.toml`, `ui_tests.toml`, `architecture_tests.toml`, `unit_tests.toml` (8) | `{Project}CoreTesting` categories and the four test kinds; snapshot tests have their own file because the harness is a core category |

### 7.2 `design-rules/` (83 files)

`[metadata]`: every file carries `rule_id`, `layer`, `category`, `severity`, `applies_to`, `version` — the union kotlin-app chose (rust-backend's two shapes unified), with `layer` the folder's `[layer_values]` entry (`cross_cutting` for `_cross_cutting/` files) and `category` the file's category path or, for a cross-cutting file, its sub-folder. Every file also keeps `[rule] name / description`, rule tables, `[quick_check]`, `[example]` (Swift, or XML/JSON/Gradle-like where the subject is). The layer indices are named `_{folder}_rules.toml`; category files sit beside them. Every file has a `rule_id` except `none-vs-na.toml`, a convention copied from rust-backend.

`[cross_cutting] inherit_from` (this target's own layer index only) is a one-element list of the folder index's bare file name, resolved against the declaring file's directory (`_cross_target` §7.2 citation form; never `../`, never a bare `rule_id`): `presentation/*.toml` → `["_presentation_layer_rules.toml"]`, and the same for `resources/`, `designsystem/`, `common/`, `preferences/`, `testing/`, `extensions/`. `composition_root/` holds only its index; the index files and every `_cross_cutting/**` file carry no `inherit_from`. Every citation of a `_cross_target` rule or artefact is a `[cross_cutting] must_read` entry with a root-anchored `.code-generation-config/stack/_cross_target/...` path ending in `.toml`, optionally with `[local_notes]`; the cited content is never restated.

**`_cross_cutting/` (42)**

| File | rule_id | Purpose (rule keys) |
|---|---|---|
| `layer-dependencies.toml` | `layer-dependencies` | The §3.2 table: `can_import_from`, `cannot_import_from`, `allowed_sdk_products`, `allowed_frameworks` per row; target-level product rules; surfaces only as `init` parameter types; `{Project}Sdk` only in `{Project}AppShell`; the one test-time SDK edge, `{Project}SdkTestingSurfaces` through `{Project}CoreTesting`; `[cross_cutting] must_read` of `_cross_target` `organization/monorepo-layout.toml` (`[dependency_flow]`) |
| `separation-of-concerns.toml` | `separation-of-concerns` | What belongs in presentation / `{Project}Core*` / the shell: the decision list ("formats money? → formatting; decides if a payment may proceed? → not the app; combines two SDK streams for one screen? → the view model; needs `UIApplication.open`? → a `{Project}CoreUI` launcher") |
| `no-inline-literals.toml` | `no-inline-literals` | Text → a String Catalog key; colour/size/duration/font → tokens; everything else → `Constants/`; the `""` idiom (`isEmpty`, `?? ""`, a literal allowed only as a text-field initial value); `accessibilityLabel` for decorative views; exceptions (tests, previews' sample data, `.accessibilityIdentifier(CONSTANT)`); `[enforcement_mapping]` naming `InlineLiteralTests` as the custom check |
| `primitive-wrapping.toml` | `primitive-wrapping` | Kernel types stay typed inside the app (`LoanId`, `Money`, `Timestamp`, never unwrapped into `String`/`Int64` fields); primitives only at the destination and saved-state edge, re-wrapped in the view model; UiModels hold display `String`s; UiState booleans only for independent flags, exclusive states are an `enum` |
| `constants-placement.toml` | `constants-placement` | Narrowest scope: feature constants vs `{Project}CoreUI`/`{Project}CoreCommon`/`{Project}CorePreferences`; limits the SDK supplies (plan limits, quotas) are never app constants; shared strings live in `{Project}CoreUI`'s catalog; duplicate-value checks (`grep` commands) |
| `external-libraries.toml` | `external-libraries` | Per-target framework allowlists in firewall terms; the "no third-party package at launch" rule and what an adoption would need (a ledger row, a decision, a change here) |
| `theming.toml` | `theming` | Tokens only: `{Project}Theme`, the `EnvironmentValues` accessors, typography roles with Dynamic Type, dark mode mandatory, no dynamic colour from a photo, minimum contrast, `Color(`, `Font.system(size:` and raw pt only in `Theme/`; the asset catalog's colour assets |
| `accessibility.toml` | `accessibility` | Labels, hints, values and traits; `accessibilityIdentifier` from `{Feature}Tags`; 44 pt targets; `accessibilityElement(children:)` on rows; Dynamic Type to AX3 must not clip; focus order; VoiceOver and Switch Control walkthroughs; the two-step confirm when an assistive technology is on (cross-reference `sign-off-ux`); `Reduce Motion` and `Differentiate Without Colour` |
| `localization.toml` | `localization` | Two lists, two owners: UI locales (D10; the list is product data) as the shipped String Catalogs and `CFBundleLocalizations` (no staged locale is advertised, D10); speech/content languages from the SDK's supported-language list (`Account.supportedLanguages`, server-owned) consumed by the language picker with names from the catalog keyed by tag as overrides and, for a tag the catalog lacks, the platform display name (`Locale.localizedString(forLanguageCode:)`), so a language the server adds needs no app release; per-app UI language follows the system's per-app setting (iOS 13+), because iOS has no supported API for an app to change its own language at run time (S-6); positional `%@`/`%lld` placeholders, plural variations, no concatenation, Latin digits with the app formatting locale's digit grouping (`product/contracts/market.toml`), `FormatStyle` with the app locale, text expansion (no fixed widths or `lineLimit(1)` on translated labels), previews with a translated locale, parity test |
| `performance.toml` | `performance` | The low-end budgets of §8 (`[budgets]`): cold start to the first interactive frame, the app's binary size, memory, hitches on the loans list; the oldest device the target supports (iPhone XS class); no reflection, no dynamic loading, no third-party package; the performance tests and the test plan that gates them (D9) |
| `sign-off-ux.toml` | `sign-off-ux` | The mechanism of a sign-off (the per-kind checklist is product data, in `product/overrides/swift-app/design-rules/sign-off-ux.toml`, P3): every sign-off goes through one feature; one UiState case per kind; two-step confirm (review → hold for 600 ms); never pre-selected, never auto-approved, disabled while loading or non-pending; the SDK mints and attaches the idempotency key; the two terminal roles (the app's expired-approval code and the app's already-decided-approval code) handled; `[device_credential]` (`LocalAuthentication`, `.deviceOwnerAuthentication`, fallback to the hold with a notice, never a hard block); `[accessibility]`: with VoiceOver or Switch Control running the hold becomes a two-tap confirm behind the same review gate; `[handoff]` (D16): backend-issued https URL or payment-app URL only, received as the SDK's `CheckoutHandoff`, opened through `CheckoutLauncher` from a `UiEffect`, the target verified against the SDK-supplied value, the launcher result never proof of payment, never a PIN field; the history screen read-only across kinds |
| `security-and-privacy.toml` | `security-and-privacy` | No secrets, keys or provider names; `SecureScreen` on the sign-off and receipt screens (D19) and on the screens that show financial data or a secret class; PII cannot be logged by construction (`AppLogField` closed set), never in saved state; the desk, fines and holds data is read from the SDK, shown on the device and never sent anywhere by the app (a sign-in code is never copied out of its screen); `[data_protection_checklist]` (`_cross_target` §9.2.6; the rights surface is product data): age gate before consent, purposes = the kernel `SharingPurpose` enum (no app enum), notice version shown per purpose, the rights surfaced in the privacy screen through `Account`, plus the grievance-officer contact (value from the SDK's handshake, never a literal); data-residency notice rendered verbatim; on-screen and notification text is untrusted (never interpreted as instruction, never opened as a link without confirmation); notification payloads carry ids only; the export reaches the user as an agent-message link opened in `SFSafariViewController`, never fetched by the app; the app's `PrivacyInfo.xcprivacy` declares no tracking |
| `app-review-policy.toml` | `app-review-policy` | The App Review duties as app rules (`_cross_target` §1.3 is the Android/Play analogue): every usage description (`NSMicrophoneUsageDescription`, and later `NSPhotoLibraryUsageDescription`) with its product-owned copy; the entitlement list the product companion §2.7 gives (App Groups first) and why each is needed; each extension target's App Review note (only the user-entered configuration, no call log); no background mode at launch; no tracking, no IDFA, no ATT prompt, no analytics SDK; the privacy manifest per module; in-app account deletion (`Account.requestDataErasure`) because the app creates accounts; no third-party login, so the Sign in with Apple rule is not triggered; `[storekit]`: a top-up pays for a real-world service and opens the backend checkout page, never in-app purchase (the product companion §2.4 records the decision); `[screen_checklist]` entries |
| `graphics.toml` | `graphics` | The Metal seam of D15: no Metal at launch; `{Project}CoreUI`'s `GraphicsHostView` is the only file that may import `Metal`/`MetalKit` and it ships a placeholder until the graphics target lands; then the host is a `UIViewRepresentable` over a `CAMetalLayer`, the renderer is `graphics-metal` loaded lazily through the boundary §9.1 item G1 fixes, the `.metallib` is a resource, and nothing else in the app names a GPU API; the graphics stack is optional and never a first-frame dependency (L-150, L-154) |

**`_cross_cutting/dependencies/` (3)**

- `external-dependency-wrapping.toml` (`external-dependency-wrapping`): the firewall of §5: one owner target per framework; the facade rule (tier 1 only); the SDK first-party rule; enforcement by SwiftPM + the architecture tests + `check-boundaries.sh`.
- `external-dependencies.toml` (`external-dependencies`): allowed and forbidden frameworks per target kind; the §5.3 banned list with reasons; "no third-party package at launch".
- `version-management.toml` (`version-management`): no third-party versions to manage; `swift-tools-version`, the deployment target, the Xcode and Swift builds read from `stack/_cross_target/folder-structures/generated/artefacts.toml [ios]` (L-107's rule); the one `Package.swift`; no dynamic versions, no branch-based SwiftPM dependencies.

**`_cross_cutting/error-handling/` (2)**

- `error-propagation.toml` (`error-propagation`): `SdkError` from the surface → view model → `ErrorMessageMapper` → `UiText` → Screen; `CancellationError` rethrown; `SdkError.retryable` decides the Retry affordance; `unauthenticated`/`tokenExpired` → the `onSignInRequired` callback (D25); a refused sign-in code → the inline wrong-code text on the sign-in screen; logging once in the view model with `correlationId` and `errorCode` fields; never throw across the surface.
- `error-messages.toml` (`error-messages`): the one mapping table in `{Project}CoreUI` keyed by kernel `ErrorCodes`, each code's text under `error_{code_lower}`, feature overrides in `Mappers/` under `{feature}_error_{code_lower}`; registry names used verbatim; never show backend text; unknown code → generic message + short correlation reference + "Report"; offline banner vs inline vs snackbar decision table.

**`_cross_cutting/naming/` (4)**

- `file-naming.toml` (`file-naming`): PascalCase file = primary declaration; the multi-declaration exception list and the three named pattern exceptions `UiText.swift`, `LoanStatusText.swift`, `ErrorMessageMapper.swift`; config category spelling vs `{category_dir}` folders; test file suffixes; resource and asset names; the `+` convention for extensions is not used (one `extension` per file, named after the type it extends).
- `type-naming.toml` (`type-naming`): `{Screen}Route/Screen/ViewModel/UiState/UiEvent/UiEffect`, `{Feature}Destination`, `{Feature}Callbacks`, `{Feature}Dependencies`, `{Name}UiModel`, `{Name}UiMapper`, `{Name}Formatter`, `{Name}Validator`, `Fake{Name}`, `{Project}` prefix only in designsystem/shell/product names with the three named exceptions of §4.6, no `Manager/Helper/Util`, no `Repository` other than `PreferencesRepository`, no `Service`, no `Coordinator`, no `Interactor`.
- `function-naming.toml` (`function-naming`): view names PascalCase nouns; `body`; `on{Noun}{Verb}` closures; event cases as intents (`approveConfirmed`, `denyClicked`, `questionAnswered`, `taskReplySent`); `make{Name}` for factories (`AppDependencies.makeRenewalDependencies()`); `observe*` for an `AsyncStream`-returning SDK read the app wraps; `@Test` display names in the given/when/then form.
- `resource-naming.toml` (`resource-naming`): String Catalog keys `{prefix}_{screen}_{element}[_{qualifier}]` (`{prefix}` = `{feature}`, `core_ui`, `core_designsystem`, `app`); `CFBundleDisplayName` is the one place `{display_name}` expands, and every other string that names the product takes it at run time as a `%@` argument; the one named exception `error_{code_lower}` (`_cross_target` §9.2.8; feature overrides `{feature}_error_{code_lower}`); plural variations; asset names; accessibility identifiers `{Feature}Tags.{SCREEN}_{ELEMENT}`; `UserDefaults` and app-group keys.

**`_cross_cutting/organization/` (6)**

- `folder-structure-rules.toml` (`folder-structure-rules`): §2 in rule form: the target map (the feature targets the product companion §2.4 fixes, each citing its feature ids; a phase-2 row is recorded and never generated), folder = `{category_dir}`, the test layout, what the shell may hold, `[layer_values]`, forbidden layouts (`domain/` or `data/` folders in a feature, `utils/` folders, a `Package.swift` per module, a `Sources/` folder with no target).
- `feature-vs-core.toml` (`feature-vs-core`): the §3.3 decision rule; "first concrete user" rule for generating a category; `[cross_cutting] must_read = [".code-generation-config/stack/_cross_target/design-rules/organization/contracts-workspace.toml"]` after `[metadata]`, and one line before the first feature-versus-core question: "Q0 first: `contracts-workspace.toml [shared_vs_modules_q0]`" (Q0 is cited, never restated).
- `module-communication.toml` (`module-communication`): features never import features; state through the SDK or `PreferencesRepository`; cross-feature navigation via callbacks wired in `{Project}AppShell`; no `NotificationCenter` bus; `{Project}CoreUI` never injects a surface.
- `new-project-setup.toml` (`new-project-setup`): the steps to stand up the build: the package manifest, the xcconfigs, the project, the scheme and test plan, the first core target, the first feature, the shell, the SDK's `.xcframework`, the CI job (§2.9).
- `swift-package-conventions.toml` (`swift-package-conventions`): the shape of `Package.swift` (one `Package`, `defaultLocalization`, one platform, one product per library target, `.target`/`.testTarget` with `swiftSettings`, resources processed, the SDK path dependency), the rule that no manifest names a version of Apple's frameworks, the one `swift-tools-version`, and the check `check-manifests.sh` runs.
- `xcode-project-conventions.toml` (`xcode-project-conventions`): what the project may hold (targets, synchronized folders, the one package reference, the scheme), what lives in the xcconfigs, what may not be edited by hand (a source file list), the extension targets' shape, the `Info.plist`/entitlements allowlists, and the rule that `project.pbxproj` is committed and never regenerated by a tool.

**`_cross_cutting/patterns/` (7)**

- `observation.toml` (`observation`): `@Observable @MainActor final class` view models, `private(set) var state`, `func onEvent`, `var effects: AsyncStream`; SwiftUI reads properties directly; no `ObservableObject`/`@Published`/`@EnvironmentObject`; `@State` owns the model in a Route, `@Bindable` only for a two-way control; `Equatable` UiState; the state is a value, the model is a reference.
- `concurrency.toml` (`concurrency`): `@MainActor` by default in UI targets; structured concurrency only (`async let`, `withTaskGroup`); `.task(id:)` and `.task` own the lifetime; cancellation propagates to the SDK call and `CancellationError` is rethrown; `Task.detached` and `DispatchQueue` banned; `Sendable` models; `AsyncStream` buffering policy stated per stream; the SDK's two dispatch classes (`_cross_target` §9.2.3, L-29): a read abandoned loses only the reply, a state-changing call runs to completion and its outcome arrives as an event.
- `dependency-injection.toml` (`dependency-injection`): `AppDependencies` (one struct, `live()`/`preview`/`test` factories), `{Feature}Dependencies`, constructor injection, `@Environment(\.appDependencies)` in the shell only; no container, no service locator, no property-wrapper injection.
- `navigation-pattern.toml` (`navigation-pattern`): `NavigationStack(path: [AppRoute])` owned by `AppState`; `AppRoute` wraps each `{Feature}Destination`; `navigationDestination(for: AppRoute.self)` in `RootView`; the feature's builder maps its destination to a Route view; no `NavigationLink(destination:)`, no string routes, no third-party navigation; the back stack is not persisted, the last tab is (D6).
- `sdk-access.toml` (`sdk-access`): surfaces in `init` only, one call per user intent, `await` in the model's task, no SDK type in a public `main` signature other than a model, no `{Project}Sdk` outside the shell; the two answer paths for a server-side question (a surface's answer method, and a message sent against the loan it belongs to).
- `state-hoisting.toml` (`state-hoisting`): state lives in the view model; a view holds only presentation-local state (`@State` for a sheet, a focus, an animation); `@Binding` only for a control that edits one value; no business state in a view; previews take a state value, not a model.
- `lifecycle.toml` (`lifecycle`): `scenePhase` handling (refresh on `.active`, release on `.background`), `SecureScreen` on background (the app-switcher snapshot), memory-warning behaviour, and the rule that the app starts no work it cannot cancel.

**`_cross_cutting/type-system/` (1)**

- `exhaustive-enums.toml` (`exhaustive-enums`): a `switch` over an app enum is exhaustive with no `default`; a `switch` over an SDK enum whose Swift spelling has an `unknown` case handles it explicitly; `if case`/`guard case` for one case; no stringly-typed state; `RawRepresentable` only for a persisted key or an external token.

**`_cross_cutting/validation/` (1)**

- `input-validation.toml` (`input-validation`): typed user input (a money amount, a phone number, a sign-in code, a limit or a schedule) validated by a `struct {Name}Validator` whose pure `validate` returns an `enum ValidationResult`; limits as parameters from SDK models; the phone-number limits from `{Project}SdkKernel` `KernelConstants`; the sign-in code length from the constant the SDK publishes; no `[named_exceptions]`.

**`_cross_cutting/comment-conventions/` (4)**

- `formatting.toml` (`comment-conventions`) — the file of §6.2.
- `prefixes.toml` (`comment-prefixes`): `TODO`, `FIXME`, `NOTE`, `WARNING`, `PERF`, `SECURITY` with the date and the owner form `// TODO(31st-Oct-2026): …`; no bare `//!`.
- `inline-comments.toml` (`inline-comments`): why, not what; the `// MARK: -` sections allowed only in a file with more than one declaration group; no commented-out code.
- `none-vs-na.toml` (no `rule_id`): the copied convention (`None` for an absent type/parameter, `N/A` for a field the mode does not fill), extended with this target's section names.

**`presentation/` (13)**

- `_presentation_layer_rules.toml` (`presentation`): the layer index: allowed/forbidden frameworks, the quick checklist, the file-per-declaration rule, the preview rule.
- `screens.toml` (`screens`): Route/Screen split, `.task` effect collection, the launchers' hooks, `SecureScreen` sites, `accessibilityIdentifier` from tags. Example: `RenewalDetailRoute` + `RenewalDetailScreen`.
- `components.toml` (`components`): stateless view, slot APIs, `Previews` coverage, no product model in designsystem. Example: `{Project}Button`.
- `viewmodels.toml` (`viewmodels`): `@Observable @MainActor`, `init` injection, `state`/`effects`/`onEvent`, cancellation, error mapping. Example: `RenewalDetailViewModel`.
- `state.toml` (`state`): UiState/UiEvent/UiEffect shapes, `Equatable`, `Sendable`, the initial value, effect delivery. Example: `RenewalDetailUiState`.
- `ui_models.toml` (`ui_models`): display-ready structs, built only by mappers, `Identifiable` ids for lists. Example: `RenewalReviewUiModel`.
- `mappers.toml` (`mappers`): pure functions, one direction, error-code mapping, feature overrides. Example: `RenewalsUiMapper`.
- `formatting.toml` (`formatting`): `FormatStyle`, locale/calendar injected, the app formatting locale's digit grouping, Latin digits. Example: `MoneyFormatter`.
- `validation.toml` (`validation`): the validator struct, the result enum, limits as parameters. Example: `FineAmountValidator`.
- `navigation.toml` (`navigation`): the destination enum, the builder, the callbacks, typed ids only, no feature imports. Example: `RenewalsDestination`.
- `dependencies.toml` (`dependencies`): the feature dependency struct, protocol-typed fields, no `{Project}Sdk`. Example: `RenewalsDependencies`.
- `previews.toml` (`previews`): `#Preview` under `#if DEBUG`, the matrix, preview data, no preview in `main` code. Example: `RenewalDetailPreviews`.
- `constants.toml` (`constants`): accessibility identifiers, animation names, saved-state keys, content types. Example: `RenewalsTags`.

**`resources/` (4)**

- `_resources_rules.toml` (`resources`): catalogs only, no `NSLocalizedString`, keys from the naming rule, translator comments, parity, the asset catalog in a module's own bundle.
- `strings.toml` (`strings`): key_naming, error_code_keys, positional_placeholders, plural variations, translatable_false_allowlist (brand and technical tokens only; the disclosure label is translatable, D17), entry_comments (the translator comment of a catalog key), length_guidance, no_backend_prose, display_name_only_in_the_bundle_name, language_names_keyed_by_tag. Example: the `renewals` catalog in the shipped locales.
- `assets.toml` (`assets`): colour assets with light/dark, image assets, app icon, no raster at launch, `{Project}Icons` for symbols.
- `privacy_manifest.toml` (`privacy_manifest`): the required-reason API table per module (`UserDefaults` `CA92.1` in `{Project}CorePreferences`; the SDK's own manifest), `NSPrivacyTracking = false`, the collected-data list (empty at launch), and the rule that a module using no required-reason API ships no manifest. Example: `{Project}CorePreferences`'s `PrivacyInfo.xcprivacy`.

**`designsystem/` (4)**

- `_designsystem_rules.toml` (`designsystem`): product_agnostic, no_sdk_imports, tokens_primitives_icons_only, every_component_previewed, slot_apis. Example: `{Project}Button`.
- `theme.toml` (`theme-tokens`): token_files, light_dark_parity, non_latin_script_typography, Dynamic Type scaling, spacing_scale, motion_durations, environment keys, no_dynamic_colour. Example: `Theme.swift` + `Spacing.swift`.
- `icons.toml` (`icons`): single_namer_of_symbols, SF Symbols first, asset for a missing glyph, naming, no third-party icon set. Example: `{Project}Icons`.
- `previews.toml` (`preview-support`): the preview matrix (light, dark, every shipped locale, default and AX2 Dynamic Type, 375×667 pt and 402×874 pt), `#Preview` only under `#if DEBUG`, the shared preview data, no preview in `main`. Example: `PreviewSupport.swift`.

**`common/` (4)**

- `_common_rules.toml` (`common`): technical_only, no_ui, kernel_only_dependency, no_observable_state, tests_use_core_testing. Example: the target's file list.
- `concurrency.toml` (`concurrency-helpers`): the helpers' shape, buffering policies, timeout semantics, no detached tasks. Example: `TaskCancellation.swift`.
- `logging.toml` (`logging`): interface_shape, closed_field_set (exactly the `_cross_target` allow-list, cited through `must_read`, not restated), payload_type_per_field, kernel_key_per_field (each case's `key` names its `{Project}SdkKernel` entry and `text` renders its payload, so each key is spelled once), typed_payloads_no_free_text, event_name_constants, levels, implementations_in_the_shell, release_forwarding_to_sdk (`SDKForwardingLogger` → `Diagnostics.log`, every field under its `key` with its `text`, no mapping table), why_its_own_set (typed payloads only). Example: `Logger.swift`, `AppLogField.swift`.
- `platform.toml` (`platform`): one reader of the bundle (`AppInfo`), no other `Bundle.main` use, `CFBundleDisplayName` only, version strings never logged. Example: `AppInfo.swift`.

**`preferences/` (5)**

- `_preferences_rules.toml` (`preferences`): ui_preferences_only, no_agent_data, no_secrets, port_plus_store, keys_as_constants, main_safe_streams. Example: the target's file list.
- `contracts.toml` (`preferences-contracts`): single_protocol, app_preferences_model_with_defaults, stream_plus_setters, no_ui_types, enums_not_strings (`ThemeMode`, `TopLevelDestination`). Example: `PreferencesRepository`, `AppPreferences`.
- `storage.toml` (`preferences-storage`): `UserDefaults` suite injected, key mapping from constants, no migration at launch, change notification as an `AsyncStream`. Example: `UserDefaultsPreferencesRepository`.
- `app_group.toml` (`preferences-app-group`): user_configuration_only, schema_version, atomic_write, complete_file_protection, excluded_from_backup, read_by_the_extension_only. Example: `AppGroupStore`.
- `constants.toml` (`preferences-constants`): key_names, file_names, no_defaults_here (defaults live on the model). Example: `PreferenceKeys`.

**`testing/` (9)**

- `_testing_rules.toml` (`testing`): fakes_not_mocks, surface_fakes_from_sdk_testing_surfaces (re-exported by `{Project}CoreTesting`, never declared by a feature), simulator_tests, snapshot_coverage_rule ("every Screen × light/dark/source and translated locale/default/AX2"), architecture_suite, swift_testing_for_unit_and_xctest_for_ui, naming, comment_exemption, no_flaky_sleeps. Example: the test tree of the sign-off feature.
- `fakes.toml` (`fakes`): app_ports_only (no surface fake: those are swift-sdk's, L-50), implements_public_protocol, async_stream_backing, fail_next_with, no_logic, sdk_testing_reexported. Example: `FakePreferencesRepository`.
- `fixtures.toml` (`fixtures`): canonical_valid_instances, named_params_with_defaults, sdk_model_builders, no_randomness. Example: `LoanFixtures`.
- `rules.toml` (`test-rules`): test_lifetime, main_actor_suites, no_shared_mutable_state, timeout_policy. Example: `TestLifetime`.
- `snapshots.toml` (`snapshots`): image_renderer, fixed_scale_and_size, tolerance, reference_pngs_committed, update_recipe, failure_policy. Example: `SnapshotHarness`.
- `viewmodel_tests.toml` (`viewmodel-tests`): given_when_then, async_sequence_recorder, fakes_injected, one_suite_per_view_model, effects_asserted. Example: `RenewalDetailViewModelTests`.
- `ui_tests.toml` (`ui-tests`): launch_argument_injection, accessibility_identifier_assertions, sign_off_disabled_until_review, navigation_smoke. Example: `RenewalDetailUITests`.
- `architecture_tests.toml` (`architecture-tests`): the rule list (imports, naming, placement, firewall, SDK access, comment templates, localization parity, inline literals), run by `{Project}ArchitectureTests`, failure_is_build_failure. Example: `LayerDependenciesTests`.
- `unit_tests.toml` (`unit-tests`): mappers_formatters_validators_preferences, locale_fixed, parameterised_cases. Example: `MoneyFormatterTests`.

**`composition_root/` (1)**

- `_composition_root_rules.toml` (`composition-root`): wiring_only, sdk_initialise_in_the_app_delegate (a synchronous failure only, logged once), the four_sanctioned_sdk_uses (§2.6: `initialize`; `AppDependencies` providing the surfaces and `state`; `AppState` observing `state` and the event stream for the gates; `Diagnostics.log`), app_dependencies_provides_the_graph, app_state_reads_preferences (`firstRunCompleted`, `lastTopLevelDestination`), single_window, root_view_composes_the_stack, notification_routing_untrusted_payloads (ids only, keys from the SDK), info_plist_allowlist, entitlements_allowlist, privacy_manifest, no_logic_in_the_app_target. Example: `{Project}AppDelegate` + `AppDependencies`.

**`extensions/` (1)**

- `_extensions_rules.toml` (`extensions`): one_extension_target_per_feature, thin_target (≤ 40 lines), logic_in_the_extension_product, no_ui, no_network, snapshot_read_only, no_agent_data, time_budget, file_protection. The rule is generic; the per-extension kind, the Apple protocol it conforms to (`CXCallDirectoryProvider`, `DeviceActivityMonitor`, …), its bundle suffix and its App Review note are product data in `product/_blueprints/swift-app.md` §2.7 and, once generated, `product/contracts/swift-app-modules.toml`. Example: a provider extension for the lending sample's holds feature.

### 7.3 `code-structures/swift/` (53 files)

Keep rust-backend's file shape: `[metadata] category / layer / description` + `swift_type` (replacing `rust_type`), `[formatting]` (`swift-format` official style, 4 spaces, trailing commas, 100 columns, `comment_style = "docc"`), `[template] access / name_pattern / mutability`, `[attributes]` (replacing `[derives]`: `standard`, `swiftui` (`@State`, `@Binding`, `@Environment`, `@Observable`, `@MainActor`), `observation`, `sendable`), `[properties]`, `[methods]` with `[[methods.common]]`, `[concurrency]`, `[imports]` with `[imports.rules]` (§3.2 keys) and `[imports.ordering]` (alphabetical; `@testable` first in tests; no groups), `[documentation] comment_structure_ref`, `[examples] output_example` with a complete commented file and an optional `core_output_example` where a core target holds the category (no `[paths]` table: that schema belongs to folder-structures, as in rust-backend).

| Path | Files |
|---|---|
| `features/_template/presentation/` | `screens.toml` (Route + Screen pair in one example), `components.toml`, `viewmodels.toml`, `state.toml` (UiState + UiEvent + UiEffect), `ui_models.toml`, `mappers.toml`, `formatting.toml`, `validation.toml`, `navigation.toml` (destination + builder + callbacks), `dependencies.toml`, `previews.toml`, `constants.toml` (12) |
| `features/_template/resources/` | `strings.toml` (String Catalog JSON shape, translator comments, plural variations), `assets.toml`, `privacy_manifest.toml` (3) |
| `core/_template/` | `designsystem/theme.toml`, `designsystem/components.toml`, `designsystem/icons.toml`, `common/concurrency.toml`, `common/logging.toml`, `common/platform.toml`, `common/surface.toml`, `preferences/contracts.toml`, `preferences/storage.toml`, `preferences/app_group.toml`, `preferences/constants.toml`, `testing/fakes.toml`, `testing/fixtures.toml`, `testing/rules.toml`, `testing/snapshots.toml` (15) |
| `composition_root/_template/` | `application.toml`, `app_delegate.toml`, `app_dependencies.toml`, `app_state.toml`, `app_gate.toml`, `app_route.toml`, `app_tags.toml`, `app_text.toml`, `root_scene.toml`, `root_view.toml`, `notification_routing.toml`, `technical_adapter.toml`, `info_plist.toml`, `privacy_manifest.toml`, `entitlements.toml`, `xcconfig.toml`, `package_manifest.toml`, `xcode_project.toml` (18) — new: iOS's composition root and build have framework-dictated shapes rust's root does not |
| `tests/_template/` | `viewmodel_test.toml`, `ui_test.toml`, `snapshot_test.toml`, `architecture_test.toml`, `unit_test.toml` (5) — snapshot tests get their own template, because the harness is the app's |

Categories shared by features and core (components, ui_models, mappers, formatting, previews, constants) are governed by the `features/_template` file with a `core_output_example`. No `core/_template` mirror of the feature files is generated (§7.6).

### 7.4 `comment-structures/` (123 files)

Element files per category (`features/_template/presentation/{category}/{element}.toml`, `features/_template/resources/{category}/{element}.toml`, `core/_template/{core_module}/{category}/{element}.toml`), each with rust-backend's `[metadata] layer / category / element_type / comment_format / line_prefix / placement / description` and ordered `[[sections]]` (`order`, `name`, `required`, `type`, `description`, `validation = "min_length:N"` with the unit stated, `allow_none`/`allow_na`, `example`), followed by the single `include` entry of §6.3. No element template is generated for code the comment rules exempt (§6.1): `#Preview` files get their file header only, the `body` property of a view takes the one-line `[private_helpers]` form, and a String Catalog takes none.

| Category | Elements | Count |
|---|---|---|
| `presentation/screens` | file, view, property (the `@State` model) | 3 |
| `presentation/components` | file, view, property | 3 |
| `presentation/viewmodels` | file, class, method, property | 4 |
| `presentation/state` | file, enum (UiState/UiEvent/UiEffect), struct (a case's payload), property, case | 5 |
| `presentation/ui_models` | file, struct, enum (the sealed `UiText`), property, case | 5 |
| `presentation/mappers` | file, struct, function, method | 4 |
| `presentation/formatting` | file, struct, method | 3 |
| `presentation/validation` | file, struct (the validator), method (`validate`), enum (`ValidationResult`), case | 5 |
| `presentation/navigation` | file, enum (destination), struct (callbacks), function (builder), case | 5 |
| `presentation/dependencies` | file, struct, property | 3 |
| `presentation/previews` | file (test-adjacent: header only) | 1 |
| `presentation/constants` | file, enum (the tags/constants holder), static let | 3 |
| `resources/strings` | — (the catalog is JSON; §6.1) | 0 |
| `resources/assets` | — (asset catalogs are JSON) | 0 |
| `resources/privacy_manifest` | file | 1 |
| **features subtotal** | | **45** |
| `core/_template/designsystem/theme` | file, struct (token holders), view (the theme modifier), property, static let | 5 |
| `core/_template/designsystem/components` | file, view, struct, property | 4 |
| `core/_template/designsystem/icons` | file, enum (`{Project}Icons`), static let | 3 |
| `core/_template/designsystem/previews` | file | 1 |
| `core/_template/common/concurrency` | file, struct, function, property | 4 |
| `core/_template/common/logging` | file, struct (`Logger` is a protocol), enum (`AppLogField`), method, case, static let, property | 7 |
| `core/_template/common/platform` | file, struct, static let | 3 |
| `core/_template/common/surface` | file, protocol, struct, property, method | 5 |
| `core/_template/preferences/contracts` | file, protocol, method, struct, enum, case, property | 7 |
| `core/_template/preferences/storage` | file, struct (`Conformances:`), method, property | 4 |
| `core/_template/preferences/app_group` | file, struct, method, property | 4 |
| `core/_template/preferences/constants` | file, struct, static let | 3 |
| `core/_template/testing/fakes` | file, class (`Conformances:`, `Switches:`), method, property | 4 |
| `core/_template/testing/fixtures` | file, enum (fixture holders), function | 3 |
| `core/_template/testing/rules` | file, struct, function | 3 |
| `core/_template/testing/snapshots` | file, struct, function, method | 4 |
| **core subtotal** | | **64** |
| `composition_root/` | file (with `[roles]` of §4.5), struct, class, enum, protocol, method, function, view, property, case, static let | 11 |
| `extensions/` | file, struct, method | 3 |
| **total** | | **123** |

Fallback chain (§6.1): category file → `composition_root/{element}.toml`; `composition_root/` holds every element kind used by the app, so the chain terminates. Test code: the full file header, per `comment-conventions/formatting.toml [test_code]`.

### 7.5 `compliance-test-prompts-for-llm-agent/` (1 file)

`design-rules-compliance-prompts.md`: scan roots for `ios/swift-app/` (`App/`, `Sources/`, `Tests/`, `UITests/`, `Extensions/`, `Package.swift`, `Config/`, `scripts/`, `{Project}.xcodeproj/project.pbxproj`, and the app's rows of `Package.swift`; `ios/swift-sdk/` is out of scope and named so), the shorthand `Feature{Feature}/{category_dir}/` for every feature, the table `| Rule ID | Description | Compliance Scan Prompt |` with one row per `rule_id` of §7.2 (82 rows) plus four rows that cite `_cross_target` rules the app must honour by grep or recipe: `model-opacity` (its `[grep_patterns]` banned provider and model words, scan roots `ios/swift-app/{App,Sources,Extensions}` including the catalogs, with `agent`/`assistant` exempt), `project-identity` (the exit code of `just rename-check`, the case-insensitive scan of `_cross_target` `project-identity.toml [enforcement]`, cited through `must_read`: a match passes only inside one of that file's `[enforcement] positions`, which this row cites and never restates; `{display_name}` expands only into `CFBundleDisplayName`; any other occurrence in code, comments or catalogs fails), `feature-scope` (every phase-1 feature target the product companion §2.4 names exists, and no phase-2 target is present or declared) and `security-privacy` (`[play_policy]` does not bind this target; the row scans the app's `PrivacyInfo.xcprivacy` declarations, the absence of a tracking key, and the `NS*UsageDescription` copy). The master prompt points at `.code-generation-config/stack/swift-app/design-rules/`. A "mechanical checks first" paragraph tells the agent to run `just lint` and `just test` (whose `ios/` fan-out is `swift-format lint --strict` with the two scripts, then `xcodebuild build` and `xcodebuild test` — §2.9) and `just check-boundaries` before manual scanning, and to reconcile findings with those results.

### 7.6 Is a shared/_template mirror needed?

**No.** rust-backend mirrors `modules/_template` into `shared/_template` byte-for-byte because shared crates and module crates have the same category set. Here the core side has categories features lack (theme, components, icons, concurrency, logging, platform, the four preferences categories, fakes, fixtures, rules, snapshots) and features have six the core side lacks (screens, viewmodels, state, validation, navigation, dependencies). The shared categories are governed by the `features/_template` files with `core_paths`/`core_output_example`, and the core-only categories get their own files under `core/_template`. A mirror would add identical files and no information.

---

## 8. Depth calibration

| Sub-folder | Match these rust-backend files in depth and shape | Section types this target needs that rust-backend lacks |
|---|---|---|
| `folder-structures/` | `folder-structures/domain/models/value_objects.toml` (category file: `[category]`, `[paths]` with commented path semantics, `[files]`, `[structure]`, `[examples]`, `[mod_file_template]`), `folder-structures/dependency_owner.toml` (owner table with naming, structure, consumers, examples, not_owned/not_used lists) | `[folder_template]` instead of `[mod_file_template]`; `source_set`; `[source_sets]` in test categories; `[swift]` block in `module_layout.toml`; `[locales]` in `resources/strings.toml`; `[sdk]` in `dependency_owner.toml`; `[extension]` in `app_extensions.toml` |
| `design-rules/_cross_cutting/` | `layer-dependencies.toml` (per-layer tables with the same key schema everywhere), `no-inline-literals.toml` (forbidden/required pairs, locations, naming conventions, exceptions, quick_check, `[agent_instructions]`, long examples), `constants-placement.toml` (decision flowchart, decision matrix, verification shell commands), `dependencies/external-dependency-wrapping.toml` (invariant, owner table, enforcement, agent instructions) | `[budgets]` numeric tables (performance), `[locales]`, `[screen_checklist]` (accessibility, sign-off-ux per kind, app-review-policy, security-and-privacy data-protection), `[handoff]`, `[device_credential]`, `[entitlements]`, `[storekit]`, `[enforcement_mapping]` (which architecture test or script enforces each key) |
| `design-rules/{layer}/` | `_presentation_layer_rules.toml` (rules map, allowed/forbidden frameworks, quick checklist), `domain/models/value_objects.toml` and `presentation/requests.toml` (category rule: `[metadata]`, `[cross_cutting] inherit_from`, `[{category}_rules]` with 6–10 keyed rules (the keys of §7.2), `[quick_check]`, `[example]` with a complete code sample) | `[stability_rules]`, `[isolation_rules]` and `[accessibility_rules]` tables in the SwiftUI categories; `[preview_matrix]` in `previews.toml`/`screens.toml` (theme × locale × Dynamic Type × device); `[test_expectations]` listing the test files a category must have |
| `code-structures/swift/` | `rust/modules/_template/application/orchestration/services.toml` (metadata, formatting, template, derives, fields, methods with `[[methods.common]]`, dependency_injection, imports with ordering, documentation ref, and a long fully-commented `output_example`), `rust/modules/_template/presentation/endpoints/controllers.toml` (framework-facing example), `rust/shared/_template/dependency_owner/tier1_facade.toml` (owner facade with consumer example) | `[attributes]` replacing `[derives]`; `[parameters]` for views (ordering: data, `@Environment`, callbacks last, `@ViewBuilder content` last); `[swift_dependencies]` in `package_manifest.toml`; `[plist]` and `[xcconfig]` tables; `[preview_functions]` listing required previews per Screen |
| `comment-structures/` | `modules/_template/domain/errors/enum.toml` (content sections with minimum word counts and rich examples), `modules/_template/application/orchestration/services/method.toml` (19 content sections for a method), `composition_root/module.toml` (`[roles]` + `[role_requirements]` + section formats + complete examples), `modules/_template/domain/constants/inline-constant.toml` (two-line pattern with good/bad examples and `[validation]`) | `view.toml` sections `State`, `Body`, `Accessibility`, `Strings & Tokens`, `Previews`; `viewmodels/class.toml` sections `UI State`, `Events Handled`, `Effects Emitted`, `Surfaces Used`, `Isolation`, `Cancellation`; `file.toml [roles]` for the shell and the build files (§4.5) |
| `compliance-test-prompts-for-llm-agent/` | `design-rules-compliance-prompts.md` (scan roots paragraph, shorthand rule, one table row per rule with an exhaustive scan prompt, usage instructions, master prompt) | Rows for resources (catalog scans: locale parity, untranslatable text, placeholders), for the manifest and privacy files (§4.5 roles), for the four `_cross_target` citation rows (§7.5), and the "mechanical checks first" paragraph |

**Word minimums (per-section inheritance, not global numbers).** Each element template copies the per-section `validation` values of the rust-backend template its category maps to, section by section, and states the unit in every `[validation]` entry: `min_length:N` for `Purpose`, `Description` and other prose sections counts **words**; `static-let.toml [validation] min_length_per_line = 30` counts **characters** (rust-backend's own examples are 10–12 words, about 85 characters, per line; a 30-word line cannot coexist with the 100-column limit); inline docs (`property`, `case`) are at least 10 words within one DocC line that wraps onto a second at most. Analogue pairs that fix the inherited values (every path is a file that exists under `stack/rust-backend/comment-structures/`, `modules/_template/` unless it starts with `composition_root/`): `viewmodels/class.toml` ← `application/orchestration/services/struct.toml` (Purpose 80); `viewmodels/method.toml` ← `application/orchestration/services/method.toml`; `state/struct.toml`, `ui_models/struct.toml` ← `presentation/responses/responses/struct.toml` (Purpose 70); `state/enum.toml`, `ui_models/enum.toml`, `validation/enum.toml` ← `domain/errors/enum.toml`, and their `case.toml` ← `domain/errors/inline-variant.toml`; `mappers/*` ← `application/transformation/mappers/*`; `navigation/function.toml` ← `application/transformation/mappers/function.toml`; `validation/struct.toml`, `validation/method.toml` ← `application/transformation/validators/struct.toml`, `method.toml`; `constants/*`, `preferences/constants/*` ← `presentation/constants/*` and `infrastructure/constants/*`; `preferences/contracts/protocol.toml` ← `domain/interfaces/repositories/trait.toml`; `preferences/contracts/enum.toml`, `common/logging/enum.toml` and their `case.toml` ← `domain/models/types/enums/enum.toml`, `inline-variant.toml`; `common/logging/static-let.toml` ← `domain/constants/inline-constant.toml`; `preferences/storage/struct.toml`, `testing/fakes/class.toml` and `composition_root/struct.toml` of a `Platform/` adapter (their `Conformances:` sections) ← `infrastructure/adapters/trait_impl.toml`; `common/logging/protocol.toml` ← `domain/interfaces/technical_contracts/trait.toml`; `testing/*` and the other `composition_root/*` files ← the rust-backend `composition_root/` file of the same element; every `view.toml` takes its shared sections (`Purpose`, `Parameters`) from `composition_root/function.toml` and its own sections from the table below; every `file.toml` ← the analogue category's `module.toml` (description 60–70 words in most of rust-backend). Minima for the sections that have no rust analogue:

| New section | Minimum | Unit |
|---|---|---|
| `State`, `Body`, `Accessibility` (view) | 25 | words |
| `Strings & Tokens`, `Previews` (view) | one list entry per key/token/preview; 10 | words per entry when prose |
| `UI State`, `Isolation`, `Cancellation` (view model) | 30 | words |
| `Events Handled`, `Effects Emitted`, `Surfaces Used` (view model) | one entry per event/effect/surface; 10 | words per entry |
| `Route Arguments`, `Callbacks` (navigation) | one entry per argument/callback; 10 | words per entry |
| `Back Stack Behaviour` (navigation) | 20 | words |
| `Conformances`, `Isolation`, `Keys`, `Switches` (implementing type) | 15 | words |
| `Field Mapping` (`SDKForwardingLogger`) | 15 | words, one paragraph: every field forwarded under its `key` with its `text`; no per-field entries, the keys living in the kernel |
| `Error Mapping`, `Error Handling` | 25 | words |
| `Rules Checked`, `Result Variants` (validator) | one entry per rule/variant; 8 | words per entry |
| `Fields Allowed`, `Never Logged` (logging) | one entry per field; 6 | words per entry |
| `Delivery` (UiEffect) | 20 | words |

**Performance budgets and the baseline-profile analogue.** iOS has no baseline profile: Swift is ahead-of-time compiled, and the analogue Xcode offers is an `XCTest` performance test with a metric and a maximum standard deviation, recorded on the reference device at release and committed (S-13). So there is no `:baselineprofile` target and no generated profile artefact; instead `ios/swift-app/{Project}.xctestplan` carries the performance tests (`AppLaunchPerformanceTests` with `XCTApplicationLaunchMetric`, `ScrollPerformanceTests` with `XCTClockMetric`/`XCTHitchMetric`, `MemoryPerformanceTests` with `XCTMemoryMetric`), each with an S-6 budget: cold start to first interactive frame ≤ 1.5 s on the reference device (iPhone XS class), app download ≤ 60 MB, PSS ≤ 150 MB, hitch time ≤ 5 ms/s on the loans list; in CI the tests run in the plan and upload their result (S-13). Apple's own field metrics (App Store Connect's launch time and hang rate, MetricKit's `MXMetricPayload`) are the release gates; the app ships no analytics SDK (D14), and MetricKit is read by the developer, not uploaded by the app.

## 9. Boundary obligations (from `stack/_cross_target/`)

| Concern | What swift-app must honour | Who owns the artefact |
|---|---|---|
| Backend-to-client wire contract | Never implemented or named in the app: no wire DTOs, endpoints, JSON, protocol versions. The app consumes `{Project}Sdk`'s Swift surfaces and models only; wire changes reach the app as SDK API changes | rust-backend + the `contracts/` crates; swift-sdk exposes them |
| Model opacity | No model, provider, prompt or routing concept in code, resources, logs or UI copy ("the agent", never "the model"). The compliance table's `model-opacity` row greps the `_cross_target` `[grep_patterns]` over `ios/swift-app/{App,Sources,Extensions}` including the catalogs | `_cross_target` publishes the pattern list; swift-app enforces it in strings and code |
| UniFFI contract (rust-sdk ↔ swift-sdk) | Not visible to the app: no `uniffi`, no generated Swift, no `.xcframework` reference outside the SDK package. If an SDK public type leaks a generated shape, the app files an SDK issue; it never maps around it | rust-sdk / swift-sdk |
| C ABI | None in the app: Swift binds through UniFFI (L-77, `_cross_target` D19); the C header is c-lib's and is never imported here. The one exception is the future `graphics-metal` boundary, which is a graphics-target decision (§9.1 G1) | c-lib; the graphics target for the GPU seam |
| Versioning and compatibility | The app depends on swift-sdk by local package path (one version in the tree). Backend compatibility is the SDK's job; the app renders the registry codes verbatim: `APP_UPDATE_REQUIRED` (the backend's 426, surfaced as `SdkError.updateRequired(minAppVersion)` and the SDK's update event) and `SDK_API_MISMATCH` (the SDK/core seam mismatch, surfaced as `SdkState.failed(.coreIncompatible)`) gate the shell with `{Project}CoreUI` `UpdateRequiredScreen` from `AppState` (`_cross_target` §9.2.5); rate-limit and unavailable codes get retry/backoff UI driven by `SdkError.retryable`. The app's version comes from `Info.plist` (`CFBundleShortVersionString`/`CFBundleVersion`); `{Project}Sdk.version` is shown on About and never logged | `_cross_target` defines the compatibility policy and the code registry; swift-sdk raises the errors; swift-app renders them |
| Security and privacy | No secrets or keys in the app; PII cannot enter logs (closed `AppLogField` set) or saved state; the app's data-protection checklist of `security-and-privacy.toml` (age gate, kernel `SharingPurpose` enum, notice version per purpose from `Account.handshake`, the rights surface the product defines through `Account`, plus the grievance-officer contact from the handshake; data-residency notice verbatim); consent, App Review and notice texts are counsel-owned content supplied through `_cross_target` as catalog entries owned here; consent recorded through the SDK's `Access` surface (the backend is the record); `SecureScreen` on sign-offs and receipts (D19) and on the screens that show financial data, a secret class or call content; on-screen, notification and page text treated as untrusted; the extension snapshots carry user configuration only | `_cross_target` owns the policy, the purpose enum and the texts' home; swift-app owns their rendering and the permission flows; swift-sdk owns storage and consent passthrough |
| Observability | `CorrelationId` (format from `_cross_target`, minted by the core) accompanies every loan-related call and appears in every log line (`correlationId`), in "Report a problem" and in error references shown to users (short form). The app logs only the `_cross_target` field allow-list, as `AppLogField`, through `Logger`; OSLog in debug; in release `SDKForwardingLogger` forwards each field under its own kernel `LogField` key through `Diagnostics.log` and nothing else; "Report a problem" exports through `Diagnostics.exportRedactedLogs()`; no screen-view analytics and no vendor SDK (`_cross_target` D15) | `_cross_target` owns id format and field names; swift-sdk owns the log, redaction, `Diagnostics` and the export; swift-app logs through its port and displays |
| Shared vocabularies | Consumed, never mirrored: `Money(minorUnits:currency:)`, `Timestamp`, `DurationMillis`, `LanguageTag`, `PhoneNumber`, `ErrorCode`/`ErrorCodes`, the ids (`LoanId`, `RunId`, `ApprovalId`, `QuestionId`, `ReceiptId`, `CorrelationId`, `DeviceId`), `LoanStatus`, `LoanKind`, `ApprovalKind`, `ApprovalDecision`, `PlanTier`, `SharingPurpose`, `Outcome` from `{Project}SdkKernel`; kernel enums' `unknown` entries handled explicitly in every `switch` | `_cross_target` owns the vocabulary; swift-sdk projects it into `{Project}SdkKernel`; swift-app imports it |
| Sign-offs and the audit ledger | The app's approve/deny is a surface call (`Circulation.approveStep`/`denyStep`; the decision is the kernel `ApprovalDecision`); the SDK mints and attaches the idempotency key; the backend ledger is truth. The detail screen renders every `ApprovalKind` per the `sign-off-ux` checklist; the history screen renders ledger entries read-only across kinds; the app never computes totals the backend did not send | rust-backend owns the ledger; swift-sdk owns the key; swift-app renders |
| Payments and checkout | Payments and top-ups end in a backend-issued checkout URL or a payment-app URL supplied by the SDK as a typed `CheckoutHandoff` (from the SDK's top-up or sign-off call when the user completes the payment themselves; exactly one of URL and app URI, with its expected origin or scheme), verified against that expected value and opened by `CheckoutLauncher`; no payment-provider SDK and no StoreKit (the product companion §2.4 records the backend-page decision); the launcher result is never proof of payment (the backend confirms through the loan stream) | `_cross_target` fixes the hand-off model (§9.2.1); swift-sdk delivers it; swift-app opens it |
| Strings and locales | UI locale set (D10) is owned here as the shipped String Catalogs and `CFBundleLocalizations`; the agent's speech/content languages are the SDK's supported-language list (`Account.supportedLanguages`, server-owned), shown with names from the catalog as overrides and, for a tag without one, the platform display name; the SDK's user-facing statuses are keys the app maps to catalog entries, never prose from the backend; error codes map to `error_{code_lower}` keys | swift-app (UI locales); `_cross_target`/swift-sdk (language tags) |
| Notifications and push | No device push transport at launch (`_cross_target` D34): swift-sdk posts every local notification; the app posts none and adds no push entitlement, no APNs, no notification service extension. The app owns the notification-authorization education step and the request (`RuntimePermissionRequester`), and routes taps through `NotificationRouting` (ids only, payload keys from `{Project}Sdk`, re-read through the surface) | `_cross_target` (D34), swift-sdk (posting, categories, payload keys), swift-app (routing and education) |
| App Review declarations | `_cross_target` §1.3 is the Play/Android form; iOS's is `app-review-policy.toml`: every `NS*UsageDescription`, the entitlement list the product companion §2.7 gives, each extension's App Review note, no background mode, no tracking, the privacy manifest, in-app account deletion through `Account.requestDataErasure`, and the no-StoreKit decision (product companion §2.4) | swift-app (usage descriptions and in-app disclosure), swift-sdk (extension metadata), `_cross_target` and counsel (policy and disclosure texts) |
| Product feature scope | The app builds the screens of the features the product companion §2.4 lists, phase 1 only; a phase-2 feature is recorded and generated with its module, never before; each feature's entry points are hidden while its flag is absent (`Account.isEnabled`) | the product layer (`product/features/feature-scope.toml`, its iOS column); swift-sdk (the surfaces); swift-app (the screens) |
| Build infrastructure | `ios/swift-app/Package.swift`, the Xcode project, the xcconfigs, the scheme and test plan are this target's (§2.8); swift-sdk owns `ios/swift-sdk/Package.swift`. The repo adds the registry row, the edge, the fan-out and the CI job (swift-sdk §9a items 1 and 3) | swift-app (the app's package and project), swift-sdk (`ios/swift-sdk/`), `_cross_target` (the registry and CI) |
| Graphics | Metal only through `{Project}CoreUI`'s `GraphicsHostView`, and only once the graphics target exists (L-150, L-154); the boundary is G1; nothing else in the app names a GPU API | the graphics target (`graphics-metal`); swift-app renders its host |
| Comment artefacts | Element map rows, rendering rules, the stakeholder block: cited through `[cross_cutting] must_read` and the `include` entry, never restated (§6) | `_cross_target` |

### 9.1 Change requests this blueprint raises (never applied silently)

The brief's §9a; the kotlin-app form is §9.1. The requests that touch `_cross_target`, `repo.toml`, the Justfile, `.gitignore`, `CLAUDE.md`, `sdk/xtask` and `sdk/uniffi.toml` are shared with swift-sdk and appear once, in `swift-sdk.md` §9a; this blueprint cites them and adds only the app-specific rows. None is applied here.

**Shared requests, owned by `swift-sdk.md` §9a (cited, not repeated).**

- The registry rows, the `ios/` tree entry, the two dependency edges and the app's root `ios/swift-app/` — item 1. The app root is already in that row; no second registry request is needed.
- The `ios` Justfile fan-out, the one `[ci.jobs.ios]` row and the SDK recipes — item 3. The app's `build-ios`/`test-ios` rows and its steps in that job are §2.9 of this file.
- The derived tokens — item 8: `{swift_module_prefix}` for the SDK, `{bundle_id}` and `{category_dir}` for the app, and the rename positions. Revision 1's `{SwiftModule}` is withdrawn; the app's own modules are `{Project}` + their component.
- The Swift element map, rendering rules, the `view` element, the four coverage tables and the verdicts for both `swift-sdk` and `swift-app` — item 9 (revision 1's X1, X3, X5 and X6).
- The `.gitignore` entries for both targets — item 11. The repo boundary checker — item 12. `CLAUDE.md` — item 13. The UniFFI namespace fallback and the `[hosts.swift-sdk]` row — item 2. `sdk/xtask` and `sdk/uniffi.toml` — items 5 and 7.

**This blueprint's own requests.**

- **A1 — the app's build rows.** `repo.toml [justfile_recipes.by_workspace]` gains `build-ios` and `test-ios` (§2.9), and the one `[justfile_recipes.fan_out.ios]` table from swift-sdk §9a item 3 gains the app's lint/test/fmt lines. `build-ios` runs after `build-sdk-ios`; `test-ios` runs the app's scheme and UI tests. These are the only Justfile rows this blueprint owns; the shared table and the one `[ci.jobs.ios]` row stay in item 3.
- **A2 — the graphics boundary.** `graphics.md` §14 gains the Swift ↔ Rust boundary of `graphics-metal`: a narrow C ABI over an opaque `CAMetalLayer` handle (not UniFFI), panics caught, `.metallib` as a build resource, and `GraphicsHostView` the only app file that names a GPU API. Owner: `graphics.md` and the graphics target.
- **A3 — the product-layer rows.** The module map (`product/contracts/swift-app-modules.toml`), the iOS column of `product/features/feature-scope.toml` and the per-kind sign-off override (`product/overrides/swift-app/design-rules/sign-off-ux.toml` with its `product/compliance/swift-app.md` row) are requested in `product/_blueprints/swift-app.md` §9a P1–P3. This file reads them and keeps the mechanism only.
- **A4 — the safety-critical exclusions.** L-110 (3) requires a ledger row for an exclusion from `security-privacy:play_policy`, `redaction:redaction_points`, `cross-workspace-owners:banned.rust_workspaces` or `[banned.android_manifests]`; S-7 records them for both `swift-sdk` and `swift-app`. No request remains, and no safety-critical exclusion is claimed without that row.

**Against `swift-sdk`: settled by its revision 2.**

The revision-1 K1–K6 are no longer assumptions. The product list, the target/module names, the `@_exported` re-export, the surface spelling, the capability refusal and the test-time products are fixed in `swift-sdk.md` §2.1, §4.4 and §9a, and §9.2 below reads them. In particular: K1 is the nine products of §9.2 (including `{Project}SdkTesting` and `{Project}SdkTestingSurfaces`), K3 is the one `CAPABILITY_UNSUPPORTED` mechanism (swift-sdk §9a item 6, S-5), K4 is `NotificationIdentifiers`, K5 is `KernelConstants`, and K6 is `{Project}SdkTestingSurfaces` for the app's test support; `{Project}SdkTesting` carries contract fakes, and the app declares neither product in a `main` target. No request to swift-sdk remains.

### 9.2 The contract with swift-sdk (the names this blueprint uses everywhere)

swift-sdk revision 2 is the source; this target reads its names and assumes nothing. A change to one of them is a change to `swift-sdk.md` first, then to §3.2 here. The facade product and module are both `{Project}Sdk`; a host adds the product and imports the module.

| Product | Vended by (module/target) | Role | What the app may do with it |
|---|---|---|---|
| `{Project}Sdk` | `{Project}Sdk` (the facade actor and its target) | The facade and the one product a feature or core target declares; `initialize`, `state`, `version`, `capabilities` and the surface accessors | Import it; call `{Project}Sdk` only from `{Project}AppShell`; obtain the surfaces there |
| `{Project}SdkKernel` | `{Project}SdkKernel` | The shared vocabulary: `Money`, `CurrencyCode`, `Timestamp`, `DurationMillis`, `LanguageTag`, `PhoneNumber`, `ErrorCode`/`ErrorCodes`, the ids, the product's status/kind/decision enums, `SharingPurpose`, `SdkResult`, `Clock`, `LogField`, `LogLevel`, `KernelConstants` | Import it anywhere; declare it directly only in `{Project}CoreCommon` and `{Project}CoreTesting` |
| `{Project}SdkKioskApi` | `{Project}SdkKioskApi` | The kiosk-module surfaces, including `Overlay`, and the device capability types | Only through `{Project}Sdk`'s re-export; the app names no kiosk surface at launch |
| `{Project}SdkLendingApi` | `{Project}SdkLendingApi` | The lending-module surfaces and their public models; the swift-sdk product companion §2.4.1 lists the surfaces | Only through `{Project}Sdk`'s re-export; the surfaces as `init` parameter types |
| `{Project}SdkEntryApi` | `{Project}SdkEntryApi` | `Access` (permissions, consent) and its models | As above |
| `{Project}SdkMembersApi` | `{Project}SdkMembersApi` | `Account` (sign-in, plan, usage, flags, handshake, data rights) and its models | As above |
| `{Project}SdkCommonApi` | `{Project}SdkCommonApi` | `SdkError`, `SdkConfig`, `SdkState`, `SdkVersion`, `CheckoutHandoff` | Import it where a `SdkError` or a hand-off type is named |
| `{Project}SdkTesting` | `{Project}SdkTesting` | Contract fakes for tests that implement a contract | Not declared by the app; the app's test support uses the surface fakes |
| `{Project}SdkTestingSurfaces` | `{Project}SdkTestingSurfaces` | One `Fake{Surface}` per public surface | Declared only by `{Project}CoreTesting`; never by a feature or a `main` target |

`{Project}Sdk` re-exports `{Project}SdkKernel`, `{Project}SdkCommonApi` and the `{Project}Sdk{Module}Api` products (swift-sdk §2.1, §3.1), so a feature target declares one product and sees the whole public surface. The binary target `{Project}Core.xcframework` and the generated bindings are inside swift-sdk's package; no app target names them (swift-sdk §2.2, §3.4). The Swift spelling of every member is swift-sdk §4.4/§4.5: `async throws` at the surface, `AsyncStream`/`SdkStateStream` for the streams, `SdkError` with `code` and `retryable`, an `unknown` case on every wire enum. The capability refusal is the one mechanism of K3: a surface member whose capability does not exist on iOS throws `SdkError.capabilityUnsupported`, and the app hides the entry point through the feature flag; the app never forks on the platform.

---

## 10. Decisions and assumptions

Every decision below is this target's own unless it cites a ledger row. A decided row carries no marker; a **[confirm]** marker left here is a confirm-later value and cites its `S-n`; a deferred row names when it is decided. Numbers are stable: a revision adds numbers, never renumbers.

| # | Decision | Reason |
|---|---|---|
| D1 | One SwiftPM package (`ios/swift-app/Package.swift`) for the whole app, one **target and product per module**; one Xcode project with the app, extension and UI-test targets; no `Package.swift` per feature | Modules stay modules (a target's declared products are the edge), while the platform, Swift-version and concurrency settings are written once, there is one `.build` directory and one dependency resolution, and every check is one command. A manifest per module would repeat the settings fifteen times and turn each check into a loop. swift-sdk keeps its own package at `ios/swift-sdk/`, so no build file is shared with another target |
| D2 | One target per feature holding a single `Presentation` layer; target and folder rules enforced by `{Project}ArchitectureTests` (mirrors kotlin-app D1, L-51) | A target per layer per feature would multiply targets without a benefit; there is no app-side domain or data layer to isolate (D4) |
| D3 | Dependency injection is constructor injection with one assembled `AppDependencies` value and per-feature `{Feature}Dependencies`; no container, no service locator, no property-wrapper injection | A container would be a framework the app does not need: the graph is small, static and built once. `@Environment` is the shell's convenience only |
| D4 | `{Project}Sdk` surfaces are injected into view models and called directly; no repository, use-case or data tier; `{Project}Sdk` is touched only in `{Project}AppShell` | The SDK is the app's application layer, first-party and stability-bound; a protocol, use case and mapper per call would each have one implementation, which P12 forbids; rust-backend already lets application code call shared application crates directly |
| D5 | No mirror vocabulary and no mirror read models: kernel types from `{Project}SdkKernel`, public models from `{Project}Sdk`; no app-owned surface fake: `{Project}CoreTesting` re-exports swift-sdk's `{Project}SdkTestingSurfaces` (mirrors kotlin-app D5; L-21, L-50) | Two `Money`/`Timestamp` definitions would drift, and so would a second set of surface fakes; `_cross_target` "No duplicated kernel" |
| D6 | Navigation: SwiftUI `NavigationStack(path: [AppRoute])` owned by `AppState`; each feature declares a `Hashable` `{Feature}Destination` and a builder; `AppRoute` wraps every feature destination; the back stack is not persisted and the last tab is (D21 of kotlin-app's shape) | Typed destinations, no string routes, no third-party navigation library, and a feature that knows only its own routes; a persisted `NavigationPath` would restore a screen whose SDK state is gone |
| D7 | UDF: `@Observable @MainActor` view model with `private(set) var state`, `func onEvent(_:)` and one `AsyncStream<UiEffect>` consumed by the Route's `.task`, as a documented deviation from "events as state" | The effect stream avoids re-delivery on re-render; the contract (one consumer, `.task`-scoped, nothing the user must still see after process death) bounds the known downside |
| D8 | The design system is tokens + `EnvironmentValues` + components in `{Project}CoreDesignSystem`; SwiftUI primitives may be used with the tokens; no raw `Color(`, `Font.system(size:` or pt outside `Theme/`; dark mode mandatory; no dynamic colour from a photo | Wrapping every SwiftUI control is speculative; the token rule is what `no-inline-literals` needs |
| D9 | No baseline-profile analogue: no profile artefact exists on iOS, so the target ships `XCTest` performance tests (`XCTApplicationLaunchMetric`, `XCTClockMetric`, `XCTHitchMetric`, `XCTMemoryMetric`) in `ios/swift-app/{Project}.xctestplan` with S-6 budgets, plus App Store Connect and MetricKit as release gates (`_cross_target` `[ios]` budget row proposed in swift-sdk §9a item 10) | Swift is ahead-of-time compiled; the closest iOS mechanism is a measured test baseline, and claiming a "baseline profile" would be false |
| D10 | UI locales: String Catalogs with one source locale and the product's shipped translations (product companion §2.4), advertised through `CFBundleLocalizations`, no staged locale advertised, a parity test, and per-app UI language left to iOS's per-app setting; the agent language is an SDK setting (`Account.setLanguage`), started from the system language; decided by S-6 | iOS has no supported API for an app to change its own language at run time; advertising a locale whose catalog is absent would show English under a Tamil choice. The Android app's `UiLanguageController` has no iOS counterpart |
| D11 | `#Preview` declarations under `#if DEBUG` are the snapshot inputs; there is no screenshot source set | The release binary contains no preview code either way, and one target per feature is the point of D1; a separate `screenshotTest`-style source set does not exist in SwiftPM |
| D12 | Tests: Swift Testing for unit, architecture and snapshot assertions; XCTest for XCUITest and the performance metrics; the app's own `SnapshotHarness`; everything runs on the simulator through `xcodebuild test` | One test runner per kind, no third-party test framework; the snapshot harness is ~100 lines and avoids a dependency |
| D13 | Fakes, no mocking framework: swift-sdk's `{Project}SdkTestingSurfaces` surface fakes, re-exported by `{Project}CoreTesting`, plus `{Project}CoreTesting`'s own doubles | Mirrors rust's in-memory doubles; fakes exercise the public contract |
| D14 | No third-party package at launch: the app's dependencies are Apple's frameworks and swift-sdk's products only; no analytics, crash-reporting, ads, attribution or A/B SDK (`_cross_target` D15) | A thin client, a closed supply chain and a privacy manifest with nothing to declare; a package joins only through a ledger row |
| D15 | Graphics: no Metal, MetalKit or GPU work at launch; `{Project}CoreUI`'s `GraphicsHostView` is the seam and the only file that may import them; when the graphics target lands (`graphics-metal`, L-150, L-154) it is a lazily loaded `UIViewRepresentable` over a `CAMetalLayer` behind the C ABI of G1, never a first-frame dependency | The graphics stack is optional by construction (L-150: adopted only when profiling shows the default misses its budget), and the seam keeps the app from naming a GPU API |
| D16 | Payment hand-off: `CheckoutLauncher` in `{Project}CoreUI` opens the SDK-supplied URL in `SFSafariViewController` or hands a payment-app URL to the system; the target is verified against the SDK-supplied value; the result is never proof of payment; never a PIN field | `_cross_target`: payments open a backend-issued URL or payment-app intent, no payment-provider SDK; sign-offs and membership share the launcher |
| D17 | No ads SDK; a backend-served disclosure card is product data rendered by `{Project}CoreUI`'s disclosure component, gated by the SDK's feature flag, with a mandatory translatable label (the label's text is product UI data; its presence is not) | A thin client and a uniform disclosure; the untranslatable disclosure is the disclosure flag, not the label text |
| D18 | Two-step sign-off (review → hold-to-confirm) always; the device credential (`LocalAuthentication`, `.deviceOwnerAuthentication`) when the backend marks the sign-off high-value or the user enabled it, with a fallback to the hold and a one-line notice when unavailable; with VoiceOver or Switch Control running the hold becomes a two-tap confirm | Explicit confirmation for every sign-off; biometrics are an extra factor, never a block; assistive-technology users cannot rely on a long press |
| D19 | `SecureScreen` on sign-offs and receipts (L-56's rule, the iOS form) and on the screens that show financial data or a secret class: the capture-blocking overlay plus an app-switcher snapshot blur | Payee/amount and receipts are sensitive; the cost is losing screenshots on those screens only |
| D20 | The extension targets the product companion §2.7 names are thin (≤ 40 lines each) and their logic lives in a `{Project}Feature{Feature}Extension` product the feature target imports too; the app writes a versioned `Codable` **user-configuration** snapshot into the App Group (`AppGroupStore`), never agent data; the extension reads it, the feature's store/scheduler/reconciler may read it for bookkeeping, and its opaque device-scoped selection tokens and user labels never leave the device | iOS exposes these capabilities only through an extension; a thin target is the only way to keep one owner and one test story; the snapshot is the user's own setting, not a second record |
| D21 | Bottom navigation: `TabView` with the product's top-level destinations, with sign-offs and account entries opened from their entry points rather than as tabs; the feature surfaces are not tabs (the destinations are product data) | Sign-offs are event-driven, not a browsing destination; billing is infrequent |
| D22 | File header `//` with bare `#`/`##` text lines; element docs DocC `///`; no `/** */`; no block tags; stakeholder lines last; 100 columns | DocC's directives are a second grammar that swallows the stakeholder block when a colon is missing; `///` is what Xcode's documentation compiler reads and what `swift-format` reformats |
| D23 | File names PascalCase = primary declaration; config category spelling lower_snake; emitted folders use `{category_dir}` | The Swift API Design Guidelines and SwiftPM conventions; the config spelling stays aligned with the other targets |
| D24 | `{project_package}` is read at generation time and never inlined; `{bundle_id}` is its one derived form; `{display_name}` expands only into `CFBundleDisplayName`, and every other string that names the product takes `AppInfo.displayName` at run time as a `%@` argument (mirrors kotlin-app D32; L-01, `_cross_target` `project-identity.toml [enforcement]`) | The bundle identifier, the App Group and the extension ids derive from one configured value; a product name in a catalog would need a translation per locale |
| D25 | Sign-in is through the SDK's login methods (`Account.signIn`, `Account.verifyOtp`, `Account.signOut`; L-59's mechanism): the product companion §2.4 names the screens and the code field; the digit limits come from `{Project}SdkKernel` `KernelConstants`, the code length from the sign-in constant the SDK publishes; the first run completes only after sign-in; an unauthenticated or expired-token error raises `onSignInRequired`; a refused code shows the inline wrong-code text and never raises the callback | The SDK and the arbiter fix the mechanism; the app owns only the screens and the edge validation; one sign-in entry for first run and expiry; a refused code is distinct from an expired session |
| D26 | Errors are the SDK's: `SdkError` with kernel `ErrorCodes`, results are `SdkResult<T>`; no app error hierarchy, no `ERR_CODE_*` constants; `ErrorMessageMapper` turns codes into `UiText` | One registry, one spelling; the app's only error concern is wording |
| D27 | `Logger` port in `{Project}CoreCommon` with the closed `AppLogField` set (exactly the `_cross_target` field allow-list, typed payloads); each case carries its key (`key: LogField`, the `{Project}SdkKernel` entry) and its payload as `text`, so each field's key is spelled once; `Platform/OSLogLogger` in debug; `Platform/SDKForwardingLogger` in release, forwarding each field under its `key` through `Diagnostics.log`; no app redactor, no `screen` field, no screen-view analytics | Observability is `_cross_target`'s contract; names cannot be regex-masked, so PII is excluded by type instead: the app's set exists only for its typed payloads, which the kernel's `LogField` entries do not carry |
| D28 | The app persists only its UI preferences (`PreferencesRepository`) and the two extension snapshots (`AppGroupStore`); no agent data, no database, no secrets | The SDK's encrypted store is the one record; the app's stores are configuration |
| D29 | Permissions: `RuntimePermissionRequester` asks for notifications and the microphone after their disclosure; a special-access settings target the SDK supplies is opened through `SystemSettingsLauncher`; the app builds no settings URL | Mirrors kotlin-app D41/D42: the SDK owns which screen each capability needs, the app only asks and opens |
| D30 | Lifecycle: `scenePhase` drives refresh and release; `SecureScreen` blurs the app-switcher snapshot on `.inactive`; no work is started that cannot be cancelled; a memory warning drops previews and image caches only | The app must not hold work the user cannot stop, and a payment screen must not appear in the app switcher |
| D31 | Notifications: swift-sdk posts every local notification, the app posts none, owns the authorization step and routes taps (`NotificationRouting`, ids only) | `_cross_target` D34's mechanism on iOS; an approval with no live run reaches the user through the backend's own channels |
| D32 | The build: one project with synchronized folders, three xcconfigs, one shared scheme and one test plan, two scripts; no XcodeGen/Tuist, no run-script build phase, no generated source at build time | One build definition, reviewable in a diff; a generator would be a second definition and one more tool to pin |

**Decided values** (accepted defaults; the owner confirmed them on 31st-Oct-2026):

| Topic (revision-1 number) | Decision | Where it lands |
|---|---|---|
| In-app UI language picker (Q3, S-6) | No: UI language follows iOS's per-app language setting, and the in-app picker changes only the agent language | `localization.toml`, the first-run feature's screens, product companion §2.4 |
| Performance budgets and reference device (Q5, S-6) | Cold start to first interactive frame ≤ 1.5 s, download ≤ 60 MB, PSS ≤ 150 MB, hitch time ≤ 5 ms/s on the loans list; iPhone XS class reference device | `{Project}.xctestplan`, `performance.toml [budgets]`, `generated/artefacts.toml [ios]` |
| Signing team and bundle-identifier ownership (Q6, S-6) | `Automatic` signing with `{PROJECT}_DEVELOPMENT_TEAM` from CI; `{bundle_id}` is owned by this target and never reused by another app | `Config/Shared.xcconfig`, `build_logic.toml`, `project-identity.toml [enforcement]` (swift-sdk §9a item 8) |
| App Group extension snapshot under the app's data-protection law (Q9, S-6) | User configuration only (numbers and limits the user entered), in the App Group, `.complete` protection, excluded from backup, never read by a screen; a security review before release | `preferences/app_group.toml`, `security-and-privacy.toml`, `product/contracts/privacy.toml` |

Q1 and Q2 are decided by S-4 (iOS 17.0; Swift 6 language mode, `swift-tools-version: 6.2`, Xcode 26.x). Q4 and Q7 are product decisions recorded in the product ledger and stated in `product/_blueprints/swift-app.md` §2.4/§2.7; the stack file keeps the mechanism and carries no marker. Q8 is settled by swift-sdk's package and product list (§9.2).

---

## 11. Out of scope and later

- iPad, Mac Catalyst, "Designed for iPad", visionOS and tvOS; macOS is `macos-app`; this target stays iPhone-only. Only iPhone portrait (and landscape sanity) is in the launch scope. Adaptive layouts and multi-column navigation are later work.
- Widgets, App Clips, Live Activities, Siri/App Intents, Shortcuts, Handoff, Universal Links and associated domains, Spotlight indexing, a share extension and a document picker. Notification taps are the only entry from outside the app.
- Push (APNs), a notification service or content extension, and the push entitlement. swift-sdk posts local notifications (`_cross_target` D34); a push transport, if the product ever ships one, is the SDK's and a new row's.
- Background modes (audio, processing, fetch) and `BGTaskScheduler`: audio capture is a foreground, in-app sheet at launch; a background mode joins only with an SDK capability that needs it and an App Review justification.
- StoreKit and in-app purchase are not used (product companion §2.4); any payment-provider SDK is never used.
- The heavy-graphics stack: `graphics-metal`, the `.metallib`, the C ABI of G1 and the `GraphicsHostView` implementation are created with the graphics target (L-150, L-154), not here; at launch the host renders a placeholder.
- The features iOS cannot carry in phase 1 and the phase-2 rows of the product companion. Each joins with its module and its backend module.
- The staged UI locales beyond the shipped set: a new locale is a catalog and a `CFBundleLocalizations` entry, generated only when its translations exist (the product's Localization Lead owns the set).
- A full Switch Control and VoiceOver audit beyond the matrix of §8; a formal accessibility conformance report.
- TestFlight, App Store Connect metadata, signing certificates, provisioning profiles, screenshots for the listing and the review notes: release engineering, owned outside this config.
- Migration of Android code or any shared UI between the two apps. The Apple apps share the SDK and the product contract, never a view or a view model; Kotlin Multiplatform is not adopted.
- CarPlay and the reporting extensions of a feature beyond its phase-1 capability; the watchOS companion is `stack/watchos-app/` (S-20).

---

## 12. Revision notes

History moved out of the published stack.

### 12.1 Facts checked against the built Android code (where the code differs from `kotlin-app.md`)

History moved out of the published stack.

### 12.2 What revision 2 changed

History moved out of the published stack.
