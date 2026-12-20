# Blueprint: wear-app (Kotlin/Compose for Wear OS) — revision 3 (4th-Nov-2026)

Stack blueprint. The generated config under `stack/wear-app/` is the source of truth for the stack; this file keeps the design rationale. Product sections live in `product/_blueprints/` (split step 9).

Target folder (to be generated after onboarding steps 3 to 6): `.code-generation-config/stack/wear-app/`
Model to follow: `.code-generation-config/stack/kotlin-app/` and `stack/_blueprints/kotlin-app.md` (34 + 77 + 41 + 101 + 1 files); its section structure, compressed to §1–§12 and with §9a added as the brief requires.
Shared config: `.code-generation-config/config/{project,mode,developer,reviewer}.toml`.
Arbiter: `stack/_blueprints/_cross_target.md`. Where this blueprint and `_cross_target` disagree, `_cross_target` wins; every change this blueprint needs from `_cross_target`, `kotlin-app` or `kotlin-sdk` is listed once, in §9a, and is never applied silently.
Decisions: this blueprint applies **S-21** (the target, its roots, `builds = ["android"]`, the in-process core, the Wear manifest overlay, standalone `true`, the tile and the ongoing activity, pairing and the device code, the watch-owned work of D34, the Wear AVD and FTL lane, and Horologist on the 0.7.x line), **S-16** (the shared onboarding, the registry row, the 20-file verdict rule and the one migration script), **L-07** (single client path), **L-110** (the registry and the explicit rule scope), **D33** (unchanged), **D34** (amended by S-21), **L-15** (`minSdk` 30), **L-21** (`:sdk:testing-android` is the test edge), **L-38** (UniFFI), **L-40** (`[android_build]`), **L-41** (`:sdk:kernel`), **L-13** and **L-14** (16 KB pages and the `.so` budget), **L-107** (toolchain pins), **L-01** (tokens), **L-05** (role names) and **L-106** (CI). The Horologist patch and the Wear APK budget stay `[confirm] (S-27)`.

Revision state: revision 3, first drafted on 4th-Nov-2026 from S-21, S-16, the Wear OS research memo and the consolidation, fixed in the same day's fix round (§12), and brought in line with the applied change list by A3. `stack/wear-app/` was generated on 5th-Nov-2026 (211 files) and the registry row is `status = "active"`. This draft writes no ledger row; the open values, Horologist's exact patch and the Wear APK budget, carry `[confirm] (S-27)`. The two safety-critical exclusions are recorded by the S-21 amendment applied in A3 (§9a.8).

How to read this blueprint:

- Paths written `wear/...` are relative to `android/`. Paths written `design-rules/...`, `folder-structures/...`, `comment-structures/...` are relative to the future `stack/wear-app/` config folder. Other repo paths (`android/sdk/`, `contracts/`, `sdk/`, `android/app/`) are relative to the repo root.
- §1–§9 and §10–§12 follow the model's structure; §9a holds every change request as one list.
- Example data is synthetic and uses the stack's neutral library-lending sample domain: loans, due dates, renewals, fines, member cards. It illustrates a rule and is never a product feature.

Tokens used throughout (never hard-code the name; `just rename-check` fails a literal):

| Token | Source | Use in this target |
|---|---|---|
| `{project}` | `config/project.toml [project].name` | the convention-plugin ids `{project}.wear.*`, the Gradle project paths and the resource prefix base; a derived-identifier position |
| `{Project}` | PascalCase of `{project}` (`project-identity.toml [tokens]`) | code identifiers only: `{Project}WearApplication`, `{Project}WearApp`, `{Project}WearAppState` |
| `{PROJECT}` | `[project].env_prefix` | CI and build variables only |
| `{display_name}` | `[project].display_name` | user-facing text only; it expands only into the app's `app_name` string resource, and every other surface takes the name at run time as a `%1$s` argument |
| `{project_package}` | `[project].kotlin_base_package` | the package root; never inlined in config text |
| `{project_package_path}` | `{project_package}` with `.` → `/` | source folders |
| `{feature}` / `{Feature}` | feature module name, lower_snake / PascalCase | `renewals`, `loans`, `desk`, `enrolment` / `Renewals`, `Loans` |
| `{core_module}` | core module name | `designsystem`, `ui`, `common`, `preferences`, `data`, `testing` |
| `{category}` / `{category_pkg}` | config category path / the same with `/` → `.` and every underscore removed | `ui_models` → `uimodels` |
| `{Screen}` / `{Component}` / `{Name}` | PascalCase primary declaration of a file | `LoanDetail` → `LoanDetailRoute`, `LoanDetailScreen`, `LoanDetailViewModel`; `RenewalCard`; `LoanSummaryUiModel` |

---

## 1. Role and scope

**What this target governs.** All Kotlin, Compose, ProtoLayout, Gradle and Android resource code of the watch app: the `:wear:app` composition root, the six core modules, the product's `:wear:feature:*` modules, `:wear:tile`, the recorded-but-not-generated `:wear:complication`, the Wear convention plugins in the `wear/` sub-package of `build-logic`, and the watch test source sets (JVM, Robolectric, screenshot, instrumented, tile). It governs how that code is laid out, which libraries and SDK projects each module may name, how state flows, how the watch's own background work and ongoing activity are bounded, how the tile reads a snapshot without starting the core, how sign-in works without a keyboard, and how every element is commented.

**Where the code lives.** One Gradle build at `android/`, shared with kotlin-sdk, kotlin-app and graphics; `builds = ["android"]`, no second build (S-21). The code root is `android/wear/` and the Wear plugin sub-package is `android/build-logic/convention/src/main/kotlin/wear/` (S-16).

```
android/                                  # ONE Gradle build (all Android targets)
├── settings.gradle.kts                   # shared build infrastructure, _cross_target-owned; the wear include lines are added by PR (§2.7)
├── build.gradle.kts, gradle.properties, gradle/libs.versions.toml    # shared, _cross_target-owned
├── build-logic/convention/src/main/kotlin/
│   ├── sdk/                              # kotlin-sdk's plugins ({project}.sdk.*)
│   ├── app/                              # kotlin-app's plugins ({project}.app.*)
│   └── wear/                             # THIS target ({project}.wear.*)
├── sdk/                                  # kotlin-sdk (not governed here)
├── app/, feature/, core/, baselineprofile/   # kotlin-app (not governed here)
├── graphics/                             # graphics (not governed here)
└── wear/                                 # THIS target
    ├── app/                              # :wear:app composition root
    ├── core/{designsystem,ui,common,preferences,data,testing}/   # :wear:core:*
    ├── feature/{feature}/                # :wear:feature:* (the product's watch features; the stack ships the template)
    ├── tile/                             # :wear:tile (ProtoLayout tile service)
    └── complication/                     # recorded for the later phase; no module, no include (S-21)
```

Package roots: `{project_package}.wear` for `:wear:app`, `{project_package}.wear.core.{core_module}`, `{project_package}.wear.feature.{feature}`, `{project_package}.wear.tile` and, later, `{project_package}.wear.complication`. Each module's Android `namespace` equals its package root and is written by the `{project}.wear.*` convention plugins, never in a module's `build.gradle.kts`. The `applicationId` is the shared base package, so a Wear APK of a product with a phone app uses the same package and signing key as the phone app; a watch-only product uses its own base package, which is product data (S-21). Resource prefix `{project}_wear_`.

**The SDK edge.** The watch declares exactly two SDK Gradle projects in `main` source sets: `:sdk:runtime` (the one coordinate that exposes `:sdk:kernel`, the four `:sdk:{module}:api` projects and `:sdk:shared:common:api` with `api(...)`) and `:sdk:kernel` (declared directly only by `:wear:core:common`, `:wear:core:data` and `:wear:tile`, which are pure Kotlin, need kernel enums or read the snapshot's enums). The feature plugin and the `:wear:app` build file declare `:sdk:testing-android` alongside `:wear:core:testing` in test configurations only (L-21). For current builds, this wiring supersedes the earlier re-export described in D17. `hachi boundaries` rejects `:sdk:testing-android` in every Wear main configuration. `:sdk:testing` is never declared. Every other `:sdk:*` project is forbidden, by kotlin-sdk's names: `:sdk:{module}:{domain,application,infrastructure}` for `lending`, `members`, `kiosk`, `entry`, `:sdk:shared:core:{domain,infrastructure}`, `:sdk:shared:gate:domain`, `:sdk:shared:common:{infrastructure,api}`, `:sdk:shared:ffi`, `:sdk:shared:observability`, `:sdk:shared:keystore`, `:sdk:testing` and `:sdk:fixture`. The edge is narrower than `_cross_target` §2.2, and a narrower edge never fails `hachi boundaries`.

**What this target's code must never contain:**

- An HTTP, WebSocket or gRPC client, a JSON wire model of the backend, a base URL, an API key, a model or provider name, a prompt, or any network call of its own. The watch reaches the backend only through `:sdk:runtime`, and so through rust-sdk (single client path, L-07). The watch never opens a checkout URL or a payment-app intent: payments and top-ups stay on the phone.
- JNI, UniFFI bindings, `System.loadLibrary`, `.so` files or any generated binding type; that is kotlin-sdk's job.
- A phone-only component the Wear overlay removes: `AccessibilityService`, `NotificationListenerService`, `CallScreeningService`, an overlay window, `AudioRecord`, a `UsageStatsManager` read, a `RoleManager` call or telephony code. `:wear:app`'s manifest removes exactly the three components named in `:sdk:runtime`'s `PHONE_ONLY_COMPONENTS` meta-data list with `tools:node="remove"`, and `KioskController` answers `Unsupported` on Wear (S-21; W2 in §9a.9).
- Business rules of the circulation: whether a renewal may proceed, what a fine is, which loan is due. The backend decides, the rust-sdk enforces the hard rules, the watch presents and asks.
- A second spelling of the shared vocabulary. `Money(minorUnits, currency)`, `CurrencyCode`, `Timestamp`, `DurationMillis`, `LanguageTag`, `PhoneNumber`, `ErrorCode`, `CorrelationId`, `TaskId`, `RunId`, `ApprovalId`, `QuestionId`, `RecordingId`, `ApprovalKind`, `ApprovalDecision`, `LoanStatus`, `LoanKind`, `PlanTier`, `SharingPurpose`, `Outcome`, `ErrorCodes`, `Clock` and the log-field keys `LogField` are imported from `:sdk:kernel`, never re-declared.
- A repository, use-case or "data layer" tier over the SDK: ViewModels call the SDK's public surfaces directly (the model's no-repository rule, carried into this target). The two app-owned stores are `PreferencesRepository` and `WearSnapshotStore` (a derived cache, §3.4); each has two real implementations.
- Inline user-visible text, colours, sizes, durations, typography or configuration values.
- Persistence of the SDK's data (no Room, no SQLDelight, no raw SQLite). Loans, renewals, receipts and the desk are read from the SDK's encrypted store; the snapshot holds counts, statuses and ids only, never text or PII, and is cleared on sign-out.
- A username or password field, a phone-number field, an OTP field or a payment PIN on the watch. Sign-in is companion pairing and a device-authorization code (S-21); the device code is displayed by the watch and approved elsewhere, never typed as an OTP.
- Reminders, alarms or background workers of its own beyond the one sanctioned `WorkManager` use of §3.5; no `AlarmManager`, no exact alarms, no periodic work, and no foreground service or ongoing notification for work the watch did not start (D34 as amended by S-21).
- Watch faces, WFF, `androidx.wear.watchface` or a watch-face artefact of any kind; a watch face is a separate product with its own quality rules.
- Phone Material3, phone Material2, `androidx.wear.compose:compose-material` (Wear M2) or `androidx.wear:wear` (the legacy Wear support library).

**Standalone and distribution.** The `com.google.android.wearable.standalone` meta-data defaults to `true`: core features work without a phone, and the optional Data Layer pairing/settings seam is never the data path (S-21). A product sets `false` only when its core features genuinely need the phone, and accepts the Play discoverability cost. The Wear APK is separate, uploaded under the same listing, package and signing key as the phone app when one exists; a watch-only product gets its own listing and package; an embedded Wear APK is rejected (S-21). The release ABI is `arm64-v8a`; `x86_64` is emulator-only; the APK is 64-bit and 16 KB-aligned; `minSdk` 30, `compileSdk`/`targetSdk` 37 (L-15, L-107). The manifest declares `<uses-feature android:name="android.hardware.type.watch"/>` and the standalone meta-data, and no permission `_cross_target` bans.

---

## 2. Project layout

### 2.1 Mapping to kotlin-app's conventions

| kotlin-app | wear-app | Note |
|---|---|---|
| `android/{app,core,feature}` | `android/wear/{app,core,feature}` | One Gradle build; the nested root is `wear-app`'s, the shared files stay `_cross_target`'s |
| `:app` | `:wear:app` | Composition root; SDK initialisation moves from `Application.onCreate` to `MainActivity` (§3.3) |
| `:core:{designsystem,ui,common,preferences,testing}` | `:wear:core:{designsystem,ui,common,preferences,data,testing}` | `:wear:core:data` is new: the derived snapshot, the companion transport port and the auth port |
| `:feature:{feature}` | `:wear:feature:{feature}` | One presentation layer per feature; the same feature-vs-core rule |
| `:baselineprofile` | none at launch | A Wear baseline profile is a later addition (§11) |
| phone Material3, bottom navigation | Compose for Wear M3, `SwipeDismissableNavHost` | The Wear idiom replaces the phone shell; no bottom bar, no phone `NavHost` |
| notifications posted by the SDK, none by the app | the app posts one ongoing notification for work it starts | The new D34 answer (S-21); phone-started work keeps the phone's notification and is bridged |
| `{project}.app.*` plugins | `{project}.wear.*` plugins | Namespaced so the plugin sets cannot clash |

### 2.2 Module map

| Module | Kind / plugin | Depends on (first-party) | Purpose |
|---|---|---|---|
| `:wear:app` | Android application, `{project}.wear.application` | every `:wear:core:*`, every phase-1 `:wear:feature:*`, `:wear:tile` (the tile update request only), `:sdk:runtime` | Composition root: activity, root composable, Wear nav host, intent routing, DI, the ongoing service and notification, the snapshot writer, the Data Layer companion transport, the SDK start |
| `:wear:core:designsystem` | Android library, Compose, `{project}.wear.library.compose` | nothing first-party | Wear M3 theme tokens (`{Project}WearTheme`, colours, typography, shapes, spacing, sizes, motion), `{Project}WearIcons`, the `@{Project}WearPreviews` multipreview annotation; black background, 192 dp round safe area, 12 sp minimum, 48×48 dp targets |
| `:wear:core:ui` | Android library, Compose | `:wear:core:designsystem`, `:wear:core:common`, `:sdk:runtime` (types only, never surfaces) | Shared Wear components: `WearScaffold`, `WearTimeText`, `WearScalingLazyColumn` (the Horologist `ResponsiveScalingLazyColumn` wrapper), `WearChip`, `WearCard`, `WearConfirmation`, `WearPositionIndicator`, `SecureScreen`, `WearDialog`, `UiText`, `ErrorMessageMapper`, `MoneyFormatter`, `RelativeTimeFormatter` |
| `:wear:core:common` | Kotlin JVM, `{project}.wear.jvm` | `:sdk:kernel` only | `@Dispatcher` qualifier and `{Project}WearDispatchers`, `Logger` and the closed `WearLogField` set (the observability allow-list with typed payloads) |
| `:wear:core:preferences` | Android library, `{project}.wear.library`, `{project}.wear.hilt` | `:wear:core:common` | The app's own UI preferences only: `PreferencesRepository`, `WearPreferences` (onboarding finished, last surface, tile prompt shown), the enum `WearDestination`, the DataStore implementation, the two Hilt modules, the keys |
| `:wear:core:data` | Android library, `{project}.wear.library`, `{project}.wear.hilt` | `:wear:core:common`, `:sdk:kernel` | The derived cache and the device ports: `WearSnapshot` and its `WearSnapshotStore` (typed DataStore, no JSON; two implementations), `AuthState` and the `WearAuth` port (the gate's sealed type, the app's implementations and the fakes), `CompanionTransport`, `CompanionProtocol` (`WEAR_COMPANION_PROTOCOL_VERSION`); never the SDK's data path, never Play services |
| `:wear:core:testing` | Android library, `{project}.wear.library` | `:wear:core:data`, `:wear:core:preferences`, `:wear:core:common`, `:sdk:runtime`, test libraries (`api`) | Provides `FakePreferencesRepository`, `FakeWearSnapshotStore`, `FakeCompanionTransport`, `FakeWearAuth`, `FakeClock`, `RecordingLogger`, `WearFixtures`, `MainDispatcherRule`; fakes, never mocks |
| `:wear:feature:{feature}` | Android library, Compose, `{project}.wear.feature` | `:wear:core:ui`, `:wear:core:designsystem`, `:wear:core:common`, `:wear:core:preferences` (only the port, only when it reads a preference), `:wear:core:data` (only the auth/snapshot ports, when it needs them), `:sdk:runtime` | One presentation layer per watch feature; the stack ships the template and the product names the features |
| `:wear:tile` | Android library, `{project}.wear.library`, `{project}.wear.hilt` | `:wear:core:data`, `:wear:core:designsystem`, `:wear:core:common`, `:sdk:kernel` | The ProtoLayout tile: Horologist's suspending tile service (Horologist's `SuspendingTileService`), the layout builders, the glanceable state mapper, the preview; reads `WearSnapshot` only, never starts the SDK |
| `:wear:complication` | recorded, no module now | — | Generated with the later complication phase (S-21); no include, no catalog row, no manifest |

`WearDestination` is an enum of the watch's top-level surfaces (the product's list; the stack ships `LOANS`, `RENEWALS`, `DESK`, `PREFERENCES` as the sample), declared in `:wear:core:preferences` so the preference is typed. It is not a phone bottom bar: the watch uses a horizontal pager or the tile's tap, and the enum only names the start surface.

### 2.3 Feature module layout (one per `{feature}`)

```
wear/feature/{feature}/
├── build.gradle.kts                      # {project}.wear.feature; deps: :wear:core:{ui,designsystem,common}, :wear:core:preferences (only when a preference is read),
│                                         # :wear:core:data (only the auth/snapshot ports), :sdk:runtime; test and screenshotTest use :wear:core:testing and :sdk:testing-android
└── src/
    ├── main/
    │   ├── AndroidManifest.xml           # empty manifest; no components, no permissions
    │   ├── kotlin/{project_package_path}/wear/feature/{feature}/presentation/
    │   │   ├── screens/                  # {Screen}Route.kt (stateful) + {Screen}Screen.kt (stateless)
    │   │   ├── components/               # {Component}.kt (+ {Component}State.kt)
    │   │   ├── viewmodels/               # {Screen}ViewModel.kt
    │   │   ├── state/                    # {Screen}UiState.kt, {Screen}UiEvent.kt, {Screen}UiEffect.kt
    │   │   ├── uimodels/                 # {Name}UiModel.kt (config category ui_models; package segment uimodels, §4.7)
    │   │   ├── mappers/                  # {Name}UiMapper.kt, {Feature}ErrorMessages.kt
    │   │   ├── formatting/               # {Name}Formatter.kt (feature-only formatting; shared formatters live in :wear:core:ui)
    │   │   ├── validation/               # {Name}Validator.kt (the device-code and pairing-code validators live here)
    │   │   ├── navigation/               # {Feature}WearNavigation.kt: @Serializable {Screen}Key + the SwipeDismissableNavHost entry builder
    │   │   └── constants/                # {Feature}Tags.kt, {Feature}PresentationConstants.kt
    │   └── res/
    │       ├── values/strings.xml        # default; keys prefixed {feature}_
    │       └── values-{lang}/strings.xml # every translated locale of the app's UI locale list (product/contracts/market.toml); key parity enforced by localeParityCheck
    ├── test/kotlin/{project_package_path}/wear/feature/{feature}/presentation/
    │   ├── viewmodels/                   # {Screen}ViewModelTest.kt
    │   ├── screens/                      # {Screen}ScreenTest.kt (Robolectric Compose)
    │   └── {mappers,formatting,validation}/   # pure JVM tests
    └── screenshotTest/kotlin/{project_package_path}/wear/feature/{feature}/presentation/previews/
                                          # {Screen}Previews.kt, {Component}Previews.kt; round, square, 1.3 and 2.0 font scale
```

### 2.4 Core modules and their justification

| Module | rust-backend / kotlin-app analogue | Why it exists |
|---|---|---|
| `:wear:core:designsystem` | kotlin-app `:core:designsystem`; rust `shared-web` owner | The watch has its own visual language: black background, a 192 dp round safe area, 12 sp minimum, 48×48 dp targets. Phone Material3 cannot supply it, and mixing the two systems in one module graph is what the target exists to prevent |
| `:wear:core:ui` | kotlin-app `:core:ui`; rust `shared-common-presentation` | Product-level shared Wear UI and the one code → `UiText` table; shared by 2+ features |
| `:wear:core:common` | kotlin-app `:core:common`; rust `shared-async` / `shared-observability` | Technical ports with no product meaning: dispatchers, the logger and the closed field set, the clock |
| `:wear:core:preferences` | kotlin-app `:core:preferences` | The watch's own UI preferences (onboarding finished, last surface, tile prompt); DataStore; two Hilt modules |
| `:wear:core:data` | new (no kotlin-app analogue) | The derived cache and the device ports. It is not a data layer over the SDK: it holds no SDK surface, no network call, and no SDK data. The tile and the complication cannot start the core or open SQLCipher, so they read this cache (§3.4) |
| `:wear:core:testing` | kotlin-app `:core:testing` | Provides the watch's doubles and fixtures. Tests declare the SDK surface fakes separately. |
| `:wear:tile` | new | ProtoLayout is not Compose and has a tight time budget; keeping it out of `:wear:app` makes the "no core, no feature" rule a module edge, not a code review |

`:wear:core:designsystem` depends on nothing first-party. `:wear:core:common` is the only pure-JVM module and may see `:sdk:kernel` but not `:sdk:runtime`. `:wear:core:data` sees `:sdk:kernel` for the status enums but never `:sdk:runtime`. No module except `:wear:app` references the `{Project}Sdk` object. `:wear:tile` and `:wear:complication` never see `:sdk:runtime`.

### 2.5 `:wear:app` composition root layout

```
wear/app/
├── build.gradle.kts                  # {project}.wear.application, {project}.wear.hilt; every :wear:core:*, every :wear:feature:*, :wear:tile, :sdk:runtime,
│                                     # WorkManager, wear-ongoing, play-services-wearable; testImplementation :wear:core:testing, :sdk:testing-android, hilt-android-testing, Robolectric, Konsist
└── src/
    ├── main/
    │   ├── AndroidManifest.xml       # <uses-feature android.hardware.type.watch/>; the standalone meta-data; MainActivity (launcher, exported);
    │   │                             # the Wear manifest overlay: tools:node="remove" on exactly the three phone-only components named in :sdk:runtime's PHONE_ONLY_COMPONENTS meta-data list;
    │   │                             # the ongoing service with foregroundServiceType="dataSync"; POST_NOTIFICATIONS; no banned permission;
    │   │                             # plus AppCompat's AppLocalesMetadataHolderService metadata holder (L-58)
    │   ├── kotlin/{project_package_path}/wear/app/
    │   │   ├── {Project}WearApplication.kt   # @HiltAndroidApp; creates the notification channel; does NOT initialise the SDK
    │   │   ├── MainActivity.kt               # @AndroidEntryPoint AppCompatActivity for the per-app-language delegate (the L-58 mechanism);
    │   │   │                                 # setContent { {Project}WearApp(appState) }; starts {Project}Sdk once, signed-out, with SdkConfig(isWear = true)
    │   │   │                                 # and no deviceToken (the SDK restores its own stored token); the auth gate then drives Account's pairing/device-code methods
    │   │   ├── ui/{Project}WearApp.kt        # root composable: {Project}WearTheme, Scaffold, TimeText, the Wear nav host, the auth gate
    │   │   ├── ui/{Project}WearAppState.kt   # rememberWearAppState(): nav state, start surface, the SDK state and the auth gate
    │   │   ├── navigation/{Project}WearNavHost.kt   # the SwipeDismissableNavHost; composes every feature's entry builder
    │   │   ├── navigation/IntentRouting.kt   # tile and notification taps; ids only; extras keys from :sdk:runtime
    │   │   ├── auth/{WearAuthGate,CompanionPairingAuth,DeviceCodeAuth}.kt   # the auth gate and the two WearAuth implementations; the SDK is started signed-out, so the gate drives Account's device-code/pairing methods
    │   │   ├── di/AppModule.kt               # dispatchers, Clock, Logger
    │   │   ├── di/SdkModule.kt               # every SDK surface and {Project}Sdk.state the features inject
    │   │   ├── di/AuthModule.kt              # WearAuth and CompanionTransport bindings
    │   │   ├── platform/JvmClock.kt          # the kernel Clock over System.currentTimeMillis()
    │   │   ├── platform/LogcatLogger.kt      # debug Logger; the only android.util.Log call site
    │   │   ├── platform/SdkForwardingLogger.kt   # release Logger -> Diagnostics.log, every field under its kernel key
    │   │   ├── platform/DataLayerCompanionTransport.kt  # play-services-wearable, pairing/settings only, never the data path
    │   │   ├── ongoing/WearOngoingService.kt # the one foreground service; user-started work only
    │   │   ├── ongoing/WearOngoingNotification.kt  # the one ongoing notification; OngoingActivity on Wear 7
    │   │   └── snapshot/WearSnapshotWriter.kt      # maps SDK models to WearSnapshot and writes :wear:core:data
    │   └── res/
    │       ├── values/strings.xml (+ values-{lang}/)   # app_name (= {display_name}), shell labels
    │       ├── values/themes.xml                       # a minimal AppCompat DayNight theme for the per-app-language delegate; no phone widgets
    │       └── mipmap-anydpi/                          # adaptive launcher icon only
    ├── test/kotlin/{project_package_path}/wear/app/
    │   ├── architecture/             # Konsist: WearLayerDependenciesTest, WearNamingTest, WearPlacementTest, WearFirewallTest, WearSdkAccessTest, WearSurfacesTest
    │   ├── navigation/               # NavigationSmokeTest + TestSdkModule
    │   └── ongoing/                  # WearOngoingNotificationTest (Robolectric)
    └── androidTest/kotlin/{project_package_path}/wear/app/
        ├── ongoing/WearOngoingServiceTest.kt
        └── auth/AuthGateTest.kt
```

`:wear:app` is the only module that posts a notification and the only module that starts a foreground service. The service starts only from an explicit user action in a feature and stops when that run ends; the app records "started here" against the `RunId` the SDK returned when the user started the run, so a run that arrives from the SDK's event stream without that record is phone-started and is never given a second ongoing notification (§3.5).

### 2.6 `:wear:tile` layout

```
wear/tile/
├── build.gradle.kts                  # {project}.wear.library, {project}.wear.hilt; :wear:core:data, :wear:core:designsystem, :wear:core:common,
│                                     # :sdk:kernel, androidx.wear.tiles:tiles, protolayout, Horologist tiles; test: tiles-testing
└── src/
    ├── main/
    │   ├── AndroidManifest.xml       # the TileService with the BIND_TILE_PROVIDER permission and the preview metadata; no other component
    │   ├── kotlin/{project_package_path}/wear/tile/
    │   │   ├── service/WearTileService.kt    # SuspendingTileService; reads WearSnapshot, never the SDK
    │   │   ├── layout/WearTileLayouts.kt     # ProtoLayout builders: one glanceable state, no scrolling
    │   │   └── state/WearTileState.kt        # signed-out / empty / needs-you / clear mapper
    │   └── res/
    │       ├── drawable/tile_preview.xml     # the preview asset the tile picker shows
    │       └── values/strings.xml            # short tile labels; the same key discipline as the app
    ├── test/kotlin/{project_package_path}/wear/tile/   # tiles-testing layout tests, snapshot-state mapper tests
    └── androidTest/kotlin/{project_package_path}/wear/tile/WearTileServiceTest.kt
```

The tile shows one state: signed-out (a prompt to sign in), empty, needs-you (a count), or clear. It does not scroll, does not fetch, does not start the core, and requests a refresh no more often than the system allows (two hours or slower). A tap launches `:wear:app` with the top id when there is one.

### 2.7 Build logic ownership

`_cross_target` owns the shared Gradle files and the `build-logic` skeleton (`monorepo-layout.toml [android_build]`, L-40). kotlin-sdk owns `sdk/`, kotlin-app owns `app/`, graphics owns `graphics/`; this target owns `android/build-logic/convention/src/main/kotlin/wear/` with these plugin ids:

| Plugin id | Applied to | What it configures |
|---|---|---|
| `{project}.wear.application` | `:wear:app` | `com.android.application`, Compose, the shared `minSdk`/`compileSdk`/`targetSdk`/`jvmToolchain` rows (L-15, L-107), the namespace and applicationId, R8 full mode, resource shrinking, ktlint, Lint with the Wear literal detector, the screenshot-test flag |
| `{project}.wear.feature` | every `:wear:feature:*` | `{project}.wear.library.compose` + Hilt + serialization; the standard `:wear:core:{ui,designsystem,common}`/`:sdk:runtime` dependencies; `testImplementation` and `screenshotTestImplementation` add `:wear:core:testing` and `:sdk:testing-android` |
| `{project}.wear.library` | `:wear:core:{preferences,data,testing}`, `:wear:tile` | `com.android.library`, namespace, SDK levels from the catalog, Kotlin options, unit-test defaults |
| `{project}.wear.library.compose` | `:wear:core:{designsystem,ui}` (and via `.feature`) | the library plugin + Compose + the stability configuration + screenshot testing |
| `{project}.wear.jvm` | `:wear:core:common` | `kotlin("jvm")`, the same `jvmToolchain`, the four JVM test libraries |
| `{project}.wear.hilt` | `:wear:app`, features, `:wear:core:preferences`, `:wear:core:data`, `:wear:tile` | Hilt + KSP |

The shared include block is a `_cross_target` edit to `android/settings.gradle.kts`, after the kotlin-app block at line 112:

```kotlin
// wear-app: the watch root (S-21). :wear:complication is not included until its phase.
include(":wear:app")
include(":wear:tile")
val wearCoreModules = listOf("designsystem", "ui", "common", "preferences", "data", "testing")
wearCoreModules.forEach { module -> include(":wear:core:$module") }
// :wear:feature:* includes are product data: one line per watch feature the product ships.
```

The `:wear:*` catalog rows (Compose Wear, Horologist, tiles, protolayout, ongoing, Data Layer, WorkManager, Wear navigation, `tiles-testing`) are added to `android/gradle/libs.versions.toml` by PR to the `_cross_target`-owned file; no module names a version.

### 2.8 The complication is recorded, not generated

`:wear:complication` is a later phase (S-21). This blueprint records its shape — `android/wear/complication/`, package `{project_package}.wear.complication`, `SuspendingComplicationDataSourceService`, `watchface-complications-data-source-ktx:1.3.0`, the same `WearSnapshot` read path, no core and no network — but the registry row, the settings include, the catalog rows, the manifest entry and the files are generated only when its phase starts. The stack generates no complication module now, and no watch face ever.

---

## 3. Layer model

### 3.1 Layers

| Layer / module kind | Responsibility | Contains | Must not contain |
|---|---|---|---|
| feature `presentation` (the only layer inside a feature) | Rendering and user intent; calling the SDK's surfaces | Route/Screen composables, components, ViewModels, UiState/UiEvent/UiEffect, UiModels, mappers, formatters, validators, navigation builders, constants; previews in `screenshotTest` | the `{Project}Sdk` object, `Dispatchers.*` literals, DataStore, business rules, raw error text, inline literals, `Intent` construction, any Android type in a ViewModel or UiState |
| `:wear:core:*` modules | Shared Wear facades, shared UI and technical ports; the derived cache | per §2.4 | product rules, feature-specific UI, the `{Project}Sdk` object, SDK surfaces (the SDK provides surface fakes directly to test configurations) |
| composition root (`:wear:app`) | Wiring; the SDK start; the watch's own work; the snapshot write; the companion transport | Application, Activity, root composable, nav host, app state, intent routing, Hilt modules, the `platform/` adapters, the ongoing service, the notification, the snapshot writer, manifest and themes | business rules, feature screens beyond the shell, SDK calls other than the sanctioned uses of §3.3 |
| `:wear:tile` | The system-bound glance | the tile service, the ProtoLayout builders, the state mapper, the preview | the SDK, a feature, `:wear:app`, the network, a coroutine that outlives the tile request, text or PII in the snapshot |
| `:wear:complication` (later) | A system-bound data source | the data-source service, the `ComplicationData` mapper, the preview | the SDK, a feature, `:wear:app`, the network |

There is no app-side domain, application or data layer. The SDK is the watch's application layer, exactly as it is kotlin-app's: its surfaces are coroutine/Flow APIs over the backend and the device, with `Outcome<T, SdkError>` results and stable public models. `:wear:core:data` is not an exception to that rule: it owns a derived cache and its device ports, not a repository over the SDK (§3.4). The one app-owned preference port stays because it has two real implementations, the same retention kotlin-app keeps (L-50).

### 3.2 Dependency directions

Flow: `feature presentation → :wear:core:* → (:sdk:runtime, :sdk:kernel)`, `:wear:app → everything`, `:wear:tile → :wear:core:{data,designsystem,common}`. Gradle enforces the module rows; Konsist enforces the package rows.

| Layer / module | `can_import_from` (first-party) | `cannot_import_from` | `allowed_sdk_projects` | `allowed_libraries` (beyond the stdlib) |
|---|---|---|---|---|
| feature `presentation` | `:wear:core:ui`, `:wear:core:designsystem`, `:wear:core:common`, `:wear:core:preferences` (port only, only when read), `:wear:core:data` (auth/snapshot ports only) | any other feature; `:wear:core:testing` in `main`; `:wear:app`; `:wear:tile`; the `{project_package}.sdk.{Project}Sdk` object | `:sdk:runtime` (surfaces ONLY as `@Inject constructor` parameter types in `viewmodels/`; models, enums, errors anywhere), `:sdk:kernel` everywhere; the feature plugin adds `:sdk:testing-android` and `:wear:core:testing` in tests | Compose for Wear (`compose-material3`, `compose-foundation`), lifecycle-viewmodel-compose, lifecycle-runtime-compose, Hilt, Wear navigation (`androidx.wear.compose:compose-navigation`) and kotlinx-serialization-core (route keys and `SavedStateHandle` reads), kotlinx-coroutines, kotlinx-collections-immutable |
| `:wear:core:designsystem` | — | everything first-party | none | Compose, `androidx.wear.compose:compose-material3` (`api`), `compose-foundation`, ui-tooling-preview (`api`, for `@{Project}WearPreviews`) |
| `:wear:core:ui` | `:wear:core:designsystem`, `:wear:core:common` | features, `:wear:core:preferences`, `:wear:core:data`; `:wear:core:testing` in `main` | `:sdk:runtime` types only (`SdkError`, `ErrorCodes`, public models for `ErrorMessageMapper`, `MoneyFormatter`); never a surface | Compose, lifecycle-runtime-compose, Horologist `compose-layout`, kotlinx-collections-immutable, activity-compose (`SecureScreen` only) |
| `:wear:core:common` | — | everything else first-party; `:wear:core:testing` in every source set | `:sdk:kernel` only (`LogField`, `CorrelationId`, `TaskId`, `RunId`, `ErrorCode`, `LoanStatus`, `LanguageTag`, `DurationMillis`, `Clock`), declared `api` | kotlinx-coroutines-core, javax.inject; tests: JUnit 4, kotlin-test, kotlinx-coroutines-test, Turbine from `{project}.wear.jvm` |
| `:wear:core:preferences` | `:wear:core:common` | features, `:wear:core:ui`, `:wear:core:designsystem`, `:wear:core:data`; `:wear:core:testing` in `main` | none | datastore-preferences, Hilt, kotlinx-coroutines |
| `:wear:core:data` | `:wear:core:common` | features, `:wear:core:ui`, `:wear:core:designsystem`; `:wear:core:testing` in `main` | `:sdk:kernel` only (`LoanStatus`, `ApprovalKind`, `TaskId`, `RunId`, `Timestamp`), never `:sdk:runtime` | DataStore (typed), kotlinx-coroutines, Hilt; no Play services, no JSON |
| `:wear:core:testing` | `:wear:core:common`, `:wear:core:preferences`, `:wear:core:data` | features, `:wear:core:ui`, `:wear:core:designsystem` | `:sdk:runtime` (fixtures), `:sdk:kernel`. No SDK test project in `main`. | junit4, kotlinx-coroutines-test (`api`); kotlin-test and Turbine reach consumers from the convention plugins |
| `:wear:app` | every core and phase-1 feature, `:wear:tile` | `:wear:core:testing` in `main` | `:sdk:runtime`: the sanctioned uses of §3.3 | activity-compose (`setContent`), appcompat (`MainActivity` only, for the per-app-language delegate), Hilt, Compose, Wear navigation, `wear-ongoing`, WorkManager, `play-services-wearable` (the companion transport only) |
| `:wear:tile` | `:wear:core:data`, `:wear:core:designsystem`, `:wear:core:common` | `:wear:app`, every feature, `:wear:core:ui`, `:sdk:runtime` | `:sdk:kernel` only (the snapshot's enums) | tiles, protolayout, Horologist `tiles`, material3 tile theming, Hilt; tests: `tiles-testing` |
| `:wear:complication` (later) | `:wear:core:data`, `:wear:core:designsystem` | `:wear:app`, every feature, `:sdk:runtime` | `:sdk:kernel` only | `watchface-complications-data-source-ktx`, Hilt |

Imports: declarations in the same package need no import; inside one Gradle module imports are fully qualified and `internal` declarations are reachable; across modules only public declarations are reachable. The code-structures `[imports.rules]` keys are `same_package = "no import"`, `same_gradle_module = "fully qualified; internal allowed"`, `other_gradle_module = "fully qualified public package only"`.

### 3.3 Composition root and the feature-versus-core rule

- Composition root = `:wear:app` (§2.5). Its sanctioned SDK uses, each an act only `:wear:app` performs: (1) `{Project}Sdk.initialize(context, SdkConfig(..., isWear = true))` in `MainActivity`, once and signed-out; the SDK restores its own stored token at start, so the watch passes no `deviceToken`, and a token that arrives later over the Data Layer is adopted through `Account`, so the SDK is never initialised twice; the `Err` of `initialize` reports only a synchronous failure and is logged as a start-up failure; (2) `di/SdkModule` reads every entry-object surface and `{Project}Sdk.state` off the object and provides them; (3) `{Project}WearAppState` collects `state` and the SDK's event flow for the gates (`SdkState.Failed` with `SdkError.CoreIncompatible`, update required, connectivity, auth required); (4) the release `SdkForwardingLogger` forwards to `Diagnostics.log`; (5) `WearSnapshotWriter` reads the public models the snapshot needs and writes `:wear:core:data`; (6) `WearOngoingService` keeps the process alive for a user-started run and cancels the ongoing notification when that run ends. The `_composition_root_rules.toml` lists exactly these six. `Support`'s redacted-log export is a feature use: `:wear:feature:preferences` injects `Diagnostics` and calls `exportRedactedLogs()`.
- Hilt placement: `@Provides` lives in `:wear:app/di` (dispatchers, `Clock`, `Logger`, the SDK surfaces and `state`, `WearAuth`, `CompanionTransport`) and in `:wear:core:preferences/di` (the `DataStore<Preferences>` instance) and `:wear:core:data/di` (the typed `DataStore<WearSnapshot>` instance). `@Binds` lives in `:wear:core:preferences/di` (the preference port), `:wear:core:data/di` (the snapshot store port) and `:wear:app/di/AuthModule` (the auth and companion ports). No `@Module` anywhere else; constructor `@Inject` everywhere else; `@HiltViewModel` only in `viewmodels/`.
- Feature versus core: used by 2+ features → the lowest core module every user may import (a Wear primitive → `:wear:core:designsystem`; a product-meaning composable or the error table → `:wear:core:ui`; a technical port → `:wear:core:common`; a UI preference → `:wear:core:preferences`; the snapshot/auth ports → `:wear:core:data`; a fake or fixture → `:wear:core:testing`). Used by one feature → that feature. A category is generated only where a concrete first user exists.
- Module communication: features never import each other; shared state lives in the SDK or in the two app-owned stores; cross-feature moves are callbacks wired in `:wear:app`; no event bus.
- The tile and the complication communicate with the app only through `WearSnapshot` (written by the app, read by them); there is no direct call from the tile into the app or a feature.

### 3.4 The snapshot cache: the only derived state

The core's encrypted SQLCipher store is the source of truth; the watch reads cached loans and renewals from the SDK and queues writes there. Tiles and complications are system-bound service components with tight time limits; they must not start the core or open SQLCipher. So `:wear:core:data` keeps a small `WearSnapshot`:

| Field | Type | Why |
|---|---|---|
| `generatedAt` | `Timestamp` | Freshness for the tile's "as of" line; the tile never shows a stale count as live |
| `signedIn` | `Boolean` | The signed-out tile state (S-21's WO-V9 requirement) |
| `needsYou` | `Int` | The one glanceable count |
| `waiting` | `Int` | The second count (circulation working / waiting) |
| `nextDueAt` | `Timestamp?` | The next due date, if one is known |
| `topTaskId` | `TaskId?` | The tap target; an id, never text |
| `topStatus` | `LoanStatus?` | The status label the tile maps to a short string |

The snapshot holds no text, no PII, no transcript and no amount. `WearSnapshotWriter` (in `:wear:app`) maps the SDK's public models to this shape and writes it through `WearSnapshotStore` whenever the app is foreground and the SDK state changes; a `WorkManager` job may write it after a `flushNow` (§3.5). Sign-out writes the empty snapshot and cancels the work. `:wear:tile` and the later complication read the store, never the SDK. The cache is never the source of truth, and a write failure is logged and shown as a stale tile, never as a crash.

### 3.5 The watch's own work (D34, amended by S-21)

The watch owns only the work it starts. A run the user starts on the watch may use one foreground service and one ongoing notification (`wear-ongoing`), and may keep the SDK alive while it runs. A run started on the phone keeps the phone's notification and is bridged to the watch by the system; the watch never posts a second notification for it, and never starts a foreground service for it. The app records the `RunId` the SDK returned when the user started the run in `:wear:core:data`'s `StartedHereStore` (an in-memory set of `RunId`s, cleared on process death); a run that arrives from the SDK's event flow without that record is phone-started.

`WorkManager` is used only for deferrable work: a one-time `flushNow` when the watch is charging and on Wi-Fi, with a unique-work name and a backoff policy, never a periodic request, never an exact alarm. `AlarmManager`, `JobScheduler`, `setExact*`, a wake lock and a second foreground service are banned. The tile and the complication request a refresh no more often than the system allows; the app requests a tile update after a snapshot write through `TileService.getUpdater(context).requestUpdate(...)`, never a periodic ping. The ongoing notification carries ids only, uses `RemoteInput` for a reply where the SDK's notification does, and is cancelled when the run ends, fails or is cancelled.

---

## 4. Category inventory

Path shorthands (relative to `android/`): `F` = `wear/feature/{feature}/src/main/kotlin/{project_package_path}/wear/feature/{feature}/presentation`, `FT` = the same under `src/test/kotlin`, `FS` = the same under `src/screenshotTest/kotlin`, `C({core_module})` = `wear/core/{core_module}/src/main/kotlin/{project_package_path}/wear/core/{core_module}`, `A` = `wear/app/src/main/kotlin/{project_package_path}/wear/app`, `T` = `wear/tile/src/main/kotlin/{project_package_path}/wear/tile`. File names are PascalCase and match the primary declaration, as in kotlin-app.

### 4.1 Layer `presentation`

| Category | Path pattern | File naming | Purpose |
|---|---|---|---|
| `screens` | `F/screens/` | `{Screen}Route.kt`, `{Screen}Screen.kt` | Route = stateful entry (`hiltViewModel()`, `collectAsStateWithLifecycle`, effect collection, nav callbacks, `SecureScreen` where an approval sign-off or a device/pairing code is shown); Screen = stateless composable taking `uiState` + `onEvent` + callbacks |
| `components` | `F/components/`; core: `C(ui)/components/`, `C(designsystem)/components/` | `{Component}.kt` (+ `{Component}State.kt`) | Stateless Wear composables; designsystem components are product-agnostic primitives, `:wear:core:ui` components carry product meaning (`RenewalCard`, `LoanRow`, `PermissionStep`, `SecureScreen`) |
| `viewmodels` | `F/viewmodels/` | `{Screen}ViewModel.kt` | `@HiltViewModel`; injected SDK surfaces, the preference port, the auth/snapshot ports, formatters, `@Dispatcher` qualifiers, `SavedStateHandle`; exposes `uiState: StateFlow<{Screen}UiState>`, `effects: Flow<{Screen}UiEffect>`, `onEvent({Screen}UiEvent)` |
| `state` | `F/state/`; core: `C(ui)/state/` | `{Screen}UiState.kt`, `{Screen}UiEvent.kt`, `{Screen}UiEffect.kt` | `@Immutable` state (collections as `ImmutableList`), sealed events, sealed one-off effects; no Android types |
| `ui_models` | `F/uimodels/`; core: `C(ui)/uimodels/` (`UiText`) | `{Name}UiModel.kt`; named exception `UiText.kt` | Display-ready immutable models; `UiText` is the resource-or-plain text every mapper returns |
| `mappers` | `F/mappers/`; core: `C(ui)/mappers/` (`ErrorMessageMapper`) | `{Name}UiMapper.kt`, `{Feature}ErrorMessages.kt` | Pure SDK model → UiModel and `SdkError`/`ErrorCodes` → `UiText`; the only place a code becomes words |
| `formatting` | `F/formatting/`; core: `C(ui)/formatting/` | `{Name}Formatter.kt` | Locale-aware rendering of kernel types (`Money` → a formatted amount in the app's formatting locale, `Timestamp` → "2 min ago"); injectable so tests fix the locale |
| `validation` | `F/validation/` (the feature that has typed input: enrolment, preferences) | `{Name}Validator.kt` → `object {Name}Validator { fun validate(...): ValidationResult }` | Pure validation of the device code, the pairing code and any typed preference; limits come from the SDK's kernel constants, never an app constant |
| `navigation` | `F/navigation/` | `{Feature}WearNavigation.kt` | `@Serializable` route keys named `{Screen}Key` (primitives only) and the feature's `SwipeDismissableNavHost` entry builder with cross-feature callbacks |
| `previews` | `FS/previews/`; core: `core/{ui,designsystem}/src/screenshotTest/.../previews/` | `{Screen}Previews.kt`, `{Component}Previews.kt`, `{Name}PreviewParameterProvider.kt` | `@{Project}WearPreviews` previews of every Screen and component state; they ARE the screenshot tests and stay out of the release APK |
| `constants` | `F/constants/`; core: `C(ui)/constants/` | `{Feature}Tags.kt`, `{Feature}PresentationConstants.kt` | Test tags, saved-state keys, animation labels; never user text, sizes or colours |

### 4.2 Resources (module-level, layer-less)

| Category | Path pattern | File naming | Purpose |
|---|---|---|---|
| `resources/strings` | `wear/feature/{feature}/src/main/res/values[-{lang}]/strings.xml`; core/app/tile equivalents | `strings.xml` (plurals in the same file) | Every user-visible string; key prefix `{feature}_` / `core_ui_` / `core_designsystem_` / `wear_` / `tile_`; error keys `error_{code_lower}` in `:wear:core:ui`; key parity across the locale set enforced by `localeParityCheck`; short strings, no fixed widths, 12 sp minimum |
| `resources/drawables` | `…/res/drawable/` | `ic_{feature}_{name}.xml`, `img_{feature}_{name}.xml`, `tile_preview.xml` | Vector drawables only; the tile preview and the complication preview (later); no raster |

### 4.3 Core-only categories

| Category | Path pattern | File naming | Purpose |
|---|---|---|---|
| `designsystem/theme` | `C(designsystem)/theme/` | `Color.kt`, `Type.kt`, `Shape.kt`, `Spacing.kt`, `Sizes.kt`, `Motion.kt`, `Theme.kt` | The Wear token set: black background, a 192 dp round safe area, 12 sp minimum, 48×48 dp touch targets, 24 dp icons, per-script line heights; `{Project}WearTheme(content)` and its accessors |
| `designsystem/icons` | `C(designsystem)/icons/` | `{Project}WearIcons.kt` | The only importer of the icon artefact and the designsystem's vector icons; features name icons through it |
| `designsystem/annotations` | `C(designsystem)/annotations/` | `{Project}WearPreviews.kt` | The one multipreview annotation: round, square, light, dark, a translated locale, font scale 1.3 and 2.0 |
| `common/dispatchers` | `C(common)/dispatchers/` | `Dispatcher.kt`, `{Project}WearDispatchers.kt` | The qualifier and the enum; the dispatchers are provided by `:wear:app/di/AppModule` |
| `common/logging` | `C(common)/logging/` | `Logger.kt`, `WearLogField.kt`, `LogEvents.kt` | The port and the closed field set (exactly the observability allow-list, typed payloads, each carrying its kernel `LogField` key and its text); no free text |
| `preferences` | `C(preferences)/` | `PreferencesRepository.kt`, `WearPreferences.kt`, `WearDestination.kt`, `DataStorePreferencesRepository.kt`, `PreferencesProvidesModule.kt`, `PreferencesBindsModule.kt`, `WearPreferenceKeys.kt` | The one UI-preference port + its model, enum, DataStore implementation, Hilt modules and keys; no SDK data, no secrets |
| `data/snapshot` | `C(data)/snapshot/`, `C(data)/companion/`, `C(data)/auth/` | `WearSnapshot.kt`, `WearSnapshotStore.kt`, `WearSnapshotSerializer.kt`, `DataStoreWearSnapshotStore.kt`, `StartedHereStore.kt`, `CompanionTransport.kt`, `CompanionProtocol.kt`, `WearAuth.kt` | The derived cache (§3.4), the started-here record (§3.5), the companion transport port and protocol version, the auth port; no SDK surface, no Play services, no JSON |

### 4.4 `:wear:tile`

| Category | Path pattern | File naming | Purpose |
|---|---|---|---|
| `tile/service` | `T/service/` | `WearTileService.kt` | Horologist's `SuspendingTileService`; reads `WearSnapshot`, maps the state, returns a `Tile`; no core, no network |
| `tile/layout` | `T/layout/` | `WearTileLayouts.kt` | ProtoLayout builders: one state, a title, a count and a tap target; no scrolling, no list |
| `tile/state` | `T/state/` | `WearTileState.kt` | The signed-out / empty / needs-you / clear mapper and its short strings |

### 4.5 Test source-set categories (layer `testing`)

| Category | Path pattern | File naming | Purpose |
|---|---|---|---|
| `testing/viewmodel_tests` | `FT/viewmodels/` | `{Screen}ViewModelTest.kt` | Given fakes (the `:sdk:testing-android` surface fakes and the watch's own doubles), when `onEvent`, then `uiState`/`effects` (Turbine) |
| `testing/ui_tests` | `FT/screens/` (Robolectric, `@GraphicsMode(NATIVE)`); `wear/app/src/test/.../wear/app/navigation/` | `{Screen}ScreenTest.kt`, `NavigationSmokeTest.kt`, `TestSdkModule.kt` | Render the stateless Screen with a given UiState; assert semantics, touch target sizes, the round/square safe area, and that an approval sign-off cannot be enabled before review |
| `testing/screenshot_tests` | the `previews` source set | `{Screen}Previews.kt` | Compose Preview Screenshot Testing: round, square, light, dark, a translated locale, font scale 1.3 and 2.0 |
| `testing/architecture_tests` | `wear/app/src/test/kotlin/{project_package_path}/wear/app/architecture/` | `WearLayerDependenciesTest.kt`, `WearNamingTest.kt`, `WearPlacementTest.kt`, `WearFirewallTest.kt`, `WearSdkAccessTest.kt`, `WearSurfacesTest.kt` | Konsist scans of the whole build: §3.2, §4.1, §5 |
| `testing/unit_tests` | `FT/{mappers,formatting,validation}/`; `core/{ui,preferences,common,data}/src/test/…` | `{Name}UiMapperTest.kt`, `{Name}FormatterTest.kt`, `{Name}ValidatorTest.kt`, `DataStorePreferencesRepositoryTest.kt`, `WearSnapshotSerializerTest.kt` | Pure JVM tests; the snapshot serializer round-trips and rejects an unknown version |
| `testing/instrumented_tests` | `wear/app/src/androidTest/kotlin/...`; `wear/tile/src/androidTest/...` | `WearOngoingServiceTest.kt`, `WearTileServiceTest.kt`, `AuthGateTest.kt` | The Wear AVD lane: the ongoing service starts and stops for a watch-started run and not for a phone-started one, the tile renders from the snapshot, the auth gate reaches the device-code screen |

### 4.6 Composition root files and roles

| File (`A/` unless noted) | Role (`comment-structures/composition_root/file.toml [roles]`) | Required header sections beyond title + description |
|---|---|---|
| `{Project}WearApplication.kt` | `application` | "Process Start-up", "Notification Channels" |
| `MainActivity.kt` | `activity` | "Window & Locale Set-up", "SDK Start", "Auth Gate" |
| `ui/{Project}WearApp.kt` | `root_composable` | "Shell Provides" |
| `ui/{Project}WearAppState.kt` | `app_state` | "Gates", "Navigation State" |
| `navigation/{Project}WearNavHost.kt` | `nav_host` | "Feature Sections Wired", "Cross-feature Callbacks" |
| `navigation/IntentRouting.kt` | `intent_routing` | "Accepted Intents", "Trust Boundary" |
| `di/AppModule.kt`, `di/SdkModule.kt`, `di/AuthModule.kt` | `di_module` | "Bindings Provided" |
| `platform/{JvmClock,LogcatLogger,SdkForwardingLogger,DataLayerCompanionTransport}.kt` | `technical_adapter` | "Implements", "Threading" (for the transport: "Trust Boundary", "Protocol Version") |
| `ongoing/WearOngoingService.kt` | `foreground_service` | "Lifecycle", "Ongoing Activity", "Stop Conditions", "What It Never Does" |
| `ongoing/WearOngoingNotification.kt` | `notification` | "Channel", "Actions", "Ids Only" |
| `snapshot/WearSnapshotWriter.kt` | `snapshot_writer` | "Fields Written", "When It Writes", "What It Never Writes" |
| `AndroidManifest.xml`, `res/values/themes.xml` | `manifest_and_config` | XML `<!-- -->` header with title, description, stakeholder lines |
| `build.gradle.kts` of any module | `gradle_build_file` | title + description only |
| `build-logic/convention/src/main/kotlin/wear/*.kt` | `convention_plugin` | "Plugin Id", "Applies", "Configures" |
| `gradle/libs.versions.toml` rows the app adds | `catalog_fragment` | row comment only (the file is `_cross_target`'s) |
| `wear/app/src/androidTest/...`, `wear/tile/src/androidTest/...` | test code | title line only (`[test_code]`) |

### 4.7 File and declaration naming

Kotlin files are PascalCase and named after the primary declaration. The config-side category spelling stays lower_snake; the emitted package segment is `{category_pkg}` (underscores removed). One primary declaration per file, with the same exception list as kotlin-app: `{Feature}WearNavigation.kt`, the theme token files, `{Feature}Tags.kt`/`{Feature}PresentationConstants.kt`, `{Screen}UiState.kt` when its variants are nested, `*Previews.kt`, `WearLogField.kt`. Type prefixes: `{Project}` only in `:wear:core:designsystem` and `:wear:app`, with two named exceptions: `{Project}WearDispatchers` in `:wear:core:common` and the convention-plugin classes (`{Project}WearApplicationPlugin`, …). Services end in `Service`; the tile service is `WearTileService`; the snapshot is `WearSnapshot`; the auth port is `WearAuth`.

### 4.8 Categories deliberately not used

| kotlin-app category | Why not here |
|---|---|
| `:baselineprofile` and its two categories | A Wear baseline profile is a later addition; no measured cold-start budget exists yet (§11) |
| `designsystem/theme` phone tokens (light/dark Material3) | The watch has one black, high-contrast set; there is no light theme and no dynamic colour |
| a bottom-bar `TopLevelDestination` shell | The watch has no bottom bar; `WearDestination` types the start surface only |
| `:feature:{feature}`'s phone `SignIn` and `OtpEntry` | The watch has no phone-number or OTP field; enrolment is pairing + device code |
| `:core:model`, `:core:domain`, `:core:data` as a repository tier | The SDK is the application layer; the one data module is the derived cache (§3.4) |
| Room/SQLDelight categories | No app-owned database; the SDK owns the encrypted store |
| media3, image loaders, ads, analytics | Out of scope on the watch, and banned by §5.3 |

---

## 5. Dependency firewall

### 5.1 Principle

Every third-party library has ONE owner module that declares it in its `build.gradle.kts` (through the version catalog) and is the only module that may import it, unless the table marks it "plugin": a library Compose cannot be written without is declared by the convention plugin for the module kind and may be imported where §3.2 allows. Versions live only in `android/gradle/libs.versions.toml`; no `build.gradle.kts` names a version. Adding a library means a catalog row (by PR to the shared file) and either an owner-module facade or a convention-plugin entry, never an ad-hoc dependency in a feature.

The kotlin-sdk is first-party and is treated like rust-backend's `shared-{module}-application` crates: `:sdk:runtime` is importable from presentation (surfaces only through constructor injection in ViewModels; types anywhere), from `:wear:core:ui` (types), from `:wear:core:testing` (fixtures) and from `:wear:app` (initialisation, surface and `state` provision, gates, log forwarding, snapshot writing, ongoing service). `:sdk:kernel` is importable in `:wear:core:common` and `:wear:core:data` directly and in every module transitively. Every other SDK project is forbidden (§1).

### 5.2 Library shortlist (purpose, owner, who may import)

| Library | Purpose | Owner / declared by | May be imported in |
|---|---|---|---|
| Kotlin stdlib, kotlinx-coroutines-core (and `-android` in Android modules) | Language, structured concurrency, Flow | every module (plugin) | everywhere (`Dispatchers.*` literals only in `:wear:app/di/AppModule` and `:wear:core:testing`; `GlobalScope`, `runBlocking` banned) |
| kotlinx-collections-immutable | `ImmutableList`/`ImmutableMap` for stable UI state | feature plugin and `:wear:core:ui` | presentation, `:wear:core:ui` |
| kotlinx-serialization Gradle plugin + `-core` | `@Serializable` route keys | `{project}.wear.feature` plugin | `presentation/navigation`, `presentation/screens`, `presentation/viewmodels` (route reads) only; `-json` is banned |
| Compose runtime, ui, foundation, animation; ui-tooling-preview | UI; preview annotations | `{project}.wear.library.compose` plugin; ui-tooling-preview also `:wear:core:designsystem` (`api`) | presentation, `:wear:core:ui`, `:wear:core:designsystem`, `:wear:app`; `@Preview` functions only in `screenshotTest` |
| `androidx.wear.compose:compose-material3` 1.5.0 | The Wear M3 components and colour scheme | `:wear:core:designsystem` (`api`) | presentation, `:wear:core:ui` (under the token rule) |
| `androidx.wear.compose:compose-foundation` 1.5.0 | `ScalingLazyColumn`, `TimeText`, `PositionIndicator`, `SwipeToDismissBox` | `:wear:core:designsystem` / `:wear:core:ui` | presentation, `:wear:core:ui`, `:wear:core:designsystem` |
| `androidx.wear.compose:compose-navigation` 1.5.0 | `SwipeDismissableNavHost`, the Wear nav controller | `{project}.wear.feature` plugin; `:wear:app` | `presentation/navigation`, `presentation/screens`, `:wear:app/navigation`, `:wear:app/ui` |
| Horologist 0.7.x `compose-layout`, `tiles`, `auth`, `datalayer` (the last only in `:wear:app`) | Responsive scaling lists, tile helpers, auth helpers, the Data Layer helper | `:wear:core:ui`, `:wear:tile`, `:wear:app`; version `[confirm] (S-27)` | the modules that declare them; `datalayer` only in `:wear:app/platform` |
| `androidx.wear.tiles:tiles` 1.6.2, `androidx.wear.protolayout:protolayout` 1.4.2 | The tile and its layouts | `:wear:tile` | `:wear:tile` only |
| `androidx.wear:wear-ongoing` 1.1.0 | `OngoingActivity` for the watch-owned run | `:wear:app` | `:wear:app/ongoing` only |
| `androidx.wear.watchface:watchface-complications-data-source-ktx` 1.3.0 (later) | The complication data source | `:wear:complication` (later) | that module only; no watch-face artefact |
| `com.google.android.gms:play-services-wearable` 20.0.1 | The Data Layer transport for pairing/settings | `:wear:app` | `:wear:app/platform/DataLayerCompanionTransport.kt` only; never the data path |
| `androidx.work:work-runtime-ktx` | One-time `flushNow` when charging and on Wi-Fi | `:wear:app` | `:wear:app` only; no periodic request, no second worker |
| Hilt (hilt-android, KSP compiler), javax.inject | DI | `{project}.wear.hilt` plugin; javax.inject also in `:wear:core:common` | `@Inject constructor` anywhere injectable; `@Module` only in `:wear:app/di` and `:wear:core:{preferences,data}/di`; `@HiltViewModel` only in `viewmodels/`; `@Qualifier` in `:wear:core:common/dispatchers` |
| DataStore (typed and preferences) | The snapshot and UI preferences | `:wear:core:data`, `:wear:core:preferences` | those modules' implementations and DI only; never in presentation |
| lifecycle-viewmodel-compose, lifecycle-runtime-compose, lifecycle-viewmodel-savedstate | ViewModel, `collectAsStateWithLifecycle`, `SavedStateHandle` | feature plugin | `presentation/viewmodels`, `presentation/screens`; `:wear:core:ui` |
| activity-compose | `setContent`, `SecureScreen` | `:wear:core:ui` (`api`) | `:wear:core:ui/components/SecureScreen.kt`, `:wear:app/MainActivity.kt` |
| appcompat | The per-app-language delegate below API 33 | `:wear:app` | `:wear:app/MainActivity.kt` only (the same mechanism as kotlin-app's L-58 precedent) |
| `:sdk:runtime` (artefact `{project}-sdk`) | Everything the backend and device do | feature plugin, `:wear:core:ui`, `:wear:core:testing`, `:wear:app` | per §3.2 and §5.1 |
| `:sdk:testing-android` (artefact `{project}-sdk-testing-android`) | `Fake{Surface}` for every public surface | feature plugin and `:wear:app` build file, in test configurations only | test source sets only; `:sdk:testing` is never declared |
| JUnit4, kotlin-test, kotlinx-coroutines-test, Turbine | Unit tests | the convention plugins; `:wear:core:testing` declares JUnit 4 and coroutines-test `api` | `src/test`; `:wear:core:testing` `main` |
| Robolectric, compose-ui-test-junit4, compose-ui-test-manifest | Compose UI tests on the JVM | feature plugin and `:wear:app` | `src/test` |
| `tiles-testing` | Tile layout tests | `:wear:tile` | `:wear:tile` `src/test` |
| hilt-android-testing, Konsist | Nav smoke test, architecture tests | `:wear:app` | `wear/app/src/test` |
| Compose Preview Screenshot Testing (`com.android.compose.screenshot`) | Screenshot tests | compose plugin | `src/screenshotTest` |
| ktlint, Android Lint + the custom `checkWearLiterals` detector, `compose-lints` | Formatting and Wear rules | root build / build-logic | — |

Horologist's exact patch is the one open version: the line reads `horologist = "0.7.x"  # [confirm] (S-27)` until the generation step pins the newest 0.7.x release and records the date it checked. The rest are exact pins from S-21 and the research memo; a bump is a new ledger row. The research's weak-spots list asks for the Compose Wear, tiles, protolayout, ongoing and Data Layer pins and the 64-bit/API 37 facts to be rechecked on the day the target is generated; only Horologist's patch is `[confirm]`.

### 5.3 Banned (never added, scanned for)

- Phone UI: `androidx.compose.material3`, `androidx.compose.material` (M2), `androidx.wear.compose:compose-material` (Wear M2), `androidx.wear:wear` (legacy), `com.google.android.material`, any View-based widget, XML layouts other than the one theme.
- Networking in the watch: OkHttp, Retrofit, Ktor client, gRPC, Volley, any WebSocket client, `java.net.HttpURLConnection`, any JSON codec. Single client path through `:sdk:runtime`; the watch opens no checkout URL or payment intent.
- Payload serialization: Gson, Moshi, Jackson, `kotlinx-serialization-json`; `kotlinx-serialization-core` only for route keys.
- Local databases: Room, SQLDelight, Realm, raw SQLite.
- Image loaders: Coil, Glide, Picasso.
- Background work beyond §3.5: `AlarmManager`, `JobScheduler`, `setExact*`, `setRepeating*`, `WakeLock`, a periodic `WorkManager` request, a second foreground service, a `BroadcastReceiver` used as a scheduler, periodic Data Layer pings.
- Push and clients: a push transport and any push SDK; ads SDKs; third-party analytics or crash-reporting SDKs; payment-provider SDKs; any model or provider SDK or call.
- Watch faces: `androidx.wear.watchface`, WFF, a watch-face service or a watch-face artefact.
- Reactive/legacy: RxJava, RxKotlin, LiveData, AsyncTask, Loaders, Fragments, `material-icons-extended`.
- Logging: Timber, Logback, direct `android.util.Log` outside `:wear:app/platform/LogcatLogger`.
- Accompanist, Lottie, heavy animation/charting libraries.
- Mocking frameworks (MockK, Mockito): tests use `:wear:core:testing` for watch doubles and `:sdk:testing-android` for SDK surface fakes.
- `kotlin.Result` in app signatures (the SDK's `Outcome<T, SdkError>` is the result type), `Any`-typed event buses, `LocalContext.current.resources.getString` inside composables, a hand-written `locale_config.xml`.

### 5.4 Enforcement

Gradle makes the module-level firewall mechanical: a module that does not declare a library or project cannot import it, and the convention plugins decide who declares what. Package-level rules (`{Project}Sdk` only in `:wear:app`, surfaces only as ViewModel constructor types, `@HiltViewModel` only in `viewmodels/`, no `Dispatchers.*` outside `:wear:app/di` and `:wear:core:testing`, no `:sdk:runtime` in `:wear:tile` or a feature's `main` beyond the edge, the tile and complication never importing a feature or `:wear:app`) are enforced by Konsist in `:wear:app` and by the custom `checkWearLiterals` detector. The detector catches `Text("…")`, `.dp`/`.sp`/`Color(0x…)` outside `designsystem/theme`, a `fontSize` below 12 sp, a touch target below 48 dp, and a black-background override outside the theme. `wearCheck` is the aggregate: `:wear:app:testDebugUnitTest --tests "*.architecture.*"`, `wearScreenshotCheck`, `tileCheck`, `ongoingCheck`, `localeParityCheck` and `check16KbAlignment`. The compliance prompts (§7.5) scan the same rules and tell the agent to run the mechanical checks first.

---

## 6. Element types and comment syntax

### 6.1 Element mapping

The element set is the Kotlin column of `_cross_target` `comment-structures/_element_map.toml` (its §6.1), the same set kotlin-app uses: `file`, `class`, `enum`, `companion`, `interface`, `method`, `function`, `inline-property`, `inline-entry`, `inline-constant`, `string-entry`, plus `composable`. This target adds no element row. A system-bound component is a `class` whose local template adds the service sections of §6.4: `WearOngoingService` and `WearTileService` take `class.toml` with `Service Contract:`, `Lifecycle:`, `Time Budget:`, `State Source:` and `What It Never Does:`; the tile's layout builders are `function.toml`, the notification builder is `class.toml`.

| Element file | Kotlin construct it governs | Comment syntax |
|---|---|---|
| `file.toml` | The file header of every `.kt` file | `/* … */` block before `package`, lines bare (no ` * ` prefix) |
| `class.toml` | `class`, `data class`, `abstract class`, `annotation class`, top-level `object`, and a Service class with the service sections | KDoc `/** … */` |
| `enum.toml` | `enum class` and `sealed interface`/`sealed class` hierarchies | KDoc |
| `companion.toml` | `companion object` only; a top-level `object` is a `class.toml` subject | KDoc |
| `interface.toml` | `interface` and `fun interface` | KDoc |
| `method.toml` | Member functions | KDoc |
| `function.toml` | Top-level and extension functions that are not `@Composable` | KDoc |
| `composable.toml` | Any `@Composable` function | KDoc |
| `inline-property.toml` | Properties, UiState fields, injected constructor properties, token `val`s | one-line KDoc, two lines at most |
| `inline-entry.toml` | Enum entries and sealed-hierarchy subtypes | one-line KDoc |
| `inline-constant.toml` | `const val` and token `val`s in objects | two-line KDoc (`description - justification` / `Used by: …`) |
| `string-entry.toml` | One `<string>`/`<plurals>` element, or one element of the app or tile manifest | XML `<!-- … -->` above the element |

The full template applies by declaration kind, regardless of `internal` visibility. The one-line rule covers only `private` members and private top-level functions, `@Preview` functions, and overrides of interface members. Test code under `src/test` and `src/androidTest` is exempt except the file header; a `src/screenshotTest` preview file is production preview code and takes its counted `previews` element templates (§7.4). The fallback is the same: an element whose category folder has no file of its kind takes `comment-structures/composition_root/{element}.toml`; `composition_root/` holds every element kind but `string-entry`, and `string-entry.toml` has no fallback.

### 6.2 Rendering rules (`comment-conventions/formatting.toml`)

The per-language syntax, the date format, the stakeholder block and the section grammar are `_cross_target`'s (`_rendering.toml`, `_stakeholder_metadata.toml`) and are cited through the one mechanism, a `[cross_cutting] must_read` list of root-anchored paths, never restated. The line length is `_rendering.toml`'s 100-column Kotlin row, which this file restates with the same value only because `_cross_target` §6.2 allows it. None versus N/A stays in this target's own `none-vs-na.toml`.

```toml
[cross_cutting]
must_read = [
  ".code-generation-config/stack/_cross_target/comment-structures/_rendering.toml",
  ".code-generation-config/stack/_cross_target/comment-structures/_stakeholder_metadata.toml",
  ".code-generation-config/stack/_cross_target/comment-structures/_element_map.toml",
  ".code-generation-config/stack/_cross_target/design-rules/comments/cross-language-comments.toml",
]

[wear_formats]
element_doc        = "/** ... */"    # KDoc; lines prefixed " * "
inline_doc         = "/** ... */"    # one line, two at most; two lines for constants
body_comment       = "//"
resource_comment   = "<!-- ... -->"
no_block_tags      = true            # no @param/@return/@throws; Parameters:/Returns: are plain labelled sections
line_length        = 100             # the same value as _cross_target _rendering.toml

[private_helpers]
applies_to = ["private members and private top-level functions", "@Preview functions", "overrides of interface members in an implementation class"]
content    = "One KDoc line saying what the helper does; no stakeholder lines"
not_exempt = "internal visibility: every named class, object, interface, enum, sealed hierarchy, composable and top-level or extension function carries the full template"

[test_code]
source_sets = ["src/test", "src/screenshotTest", "src/androidTest"]
module_header = "title line only"

[module_header]
fallback = "A file no category template governs (build.gradle.kts, AndroidManifest.xml, themes.xml, convention plugins) takes composition_root/file.toml with the matching [roles] entry"

[domain_expert_defaults]
lookup_order = ["file_markers", "module", "layer_category", "mode_default"]

[domain_expert_defaults.file_markers]
"Companion"  = "Security Lead"
"DeviceCode" = "Security Lead"
"AuthGate"   = "Security Lead"
"WearOngoing" = "Android Platform Lead"

[domain_expert_defaults.module]
":wear:feature:renewals" = "Security Lead"

[domain_expert_defaults.layer_category]
"presentation/*"      = "Product Owner"
"designsystem/*"      = "Design Lead"
"resources/strings"   = "Localization Lead"
"common/*"            = "Android Platform Lead"
"preferences/*"       = "Android Platform Lead"
"data/*"              = "Android Platform Lead"
"tile/*"              = "Android Platform Lead"
"testing/*"           = "Android Platform Lead"
"composition_root/*"  = "Android Platform Lead"
```

Role names are final (L-05); no role is invented. The `Security Lead` override covers pairing, the device code and approval sign-off.

### 6.3 Stakeholder metadata block

Every element template that carries stakeholder lines ends with ONE `[[sections]] type = "include" path = ".code-generation-config/stack/_cross_target/comment-structures/_stakeholder_metadata.toml"` entry, placed where the model places order 9, and nothing else; the inline templates and the XML `string-entry` follow `_cross_target`'s exemption and carry none. A generator expands it to the eight stakeholder lines; their order, sources and Kotlin line form are `_cross_target`'s. The `source` key is never overloaded.

### 6.4 Section sets per element

- `Generics:` stays (Kotlin has type parameters; `None` when absent). `Lifetimes:` is dropped.
- `Thread Safety:` becomes `Threading:`.
- `composable.toml`: `State:`, `Recomposition:`, `Accessibility:` (content descriptions, 48 dp targets, round safe area, reading order), `Strings & Tokens:`, `Previews:`, plus two Wear sections: `Round & Square:` (how the layout adapts) and `Ambient:` (what is drawn in ambient mode, and why nothing animates).
- `class.toml` of a Service: `Service Contract:` (the system contract and the intent actions), `Lifecycle:` (when it starts, what stops it, what happens on process death), `Time Budget:` (the tile/ongoing limit), `State Source:` (the snapshot or the run id), `What It Never Does:` (no core start, no network, no second notification).
- `class.toml` of a ViewModel: `UI State:`, `Events Handled:`, `Effects Emitted:`, `Surfaces Used:`, `Flows & Lifecycle:`, `Error Handling:`.
- `state/class.toml` and `state/enum.toml`: `States:` or `Fields:`, `Invariants:`, `Stability:`, `Initial State:`; for UiEffect: `Delivery:`.
- `navigation/*`: `Route Arguments:`, `Callbacks:`, `Back Stack Behaviour:` (the swipe-to-dismiss contract).
- `class.toml` of a `WearSnapshot`/store/transport/auth implementation: `Implements:`, `Threading:`, `Serialization:` or `Trust Boundary:`, `Protocol Version:` for the companion transport.
- `validation/class.toml` and `method.toml`: `Rules Checked:`, `Result Variants:`.
- `common/logging/*`: `Fields Allowed:` (one entry per `WearLogField` subtype with its payload type and kernel key), `Never Logged:`.
- `tile/service`: the service sections plus `Tile State:`, `Freshness:` and `Tap Target:`.

A file header, rendered (neutral domain):

```kotlin
/*
# Loan Detail Screen
Renders one loan and collects the member's approval decision. The screen is one
ScalingLazyColumn: the due date, the approval sign-off and the fine (if any). It
never shows a card number; the member card is masked.

## Provides
- `LoanDetailRoute`: stateful entry wired by the loans Wear navigation builder
- `LoanDetailScreen`: stateless screen rendered from `LoanDetailUiState`

## Architecture Layer: Presentation
## Bounded Context: loans
## Team: AI Developer

Created_on: 4th-Nov-2026
Created_by: Rusty
Updated_on: N/A
Updated_by: N/A
Reviewed_by: Tech Lead
Review_date: N/A
Domain_expert: Product Owner
Related_tickets: N/A
*/
package {project_package}.wear.feature.loans.presentation.screens
```

---

## 7. File inventory

Sub-folders keep rust-backend's five names: `folder-structures/`, `design-rules/`, `code-structures/kotlin/`, `comment-structures/`, `compliance-test-prompts-for-llm-agent/`. Totals: **31 + 62 + 34 + 83 + 1 = 211 files**. The research memo estimated 200–210; the shape is about four-fifths of kotlin-app (211 of 254). No `shared/_template` mirror (`mirror = false`): the target has no module/shared split.

| Sub-folder | Files | Content |
|---|---:|---|
| `folder-structures/` | 31 | module layout (3), composition root (1), the 11 presentation categories, resources (1), designsystem (3), common (2), preferences (1), data (1), tile (1), testing (7) |
| `design-rules/` | 62 | 34 cross-cutting, 10 presentation, 1 resources, 3 designsystem, 2 common, 2 preferences, 2 data, 2 tile, 5 testing, 1 composition root |
| `code-structures/kotlin/` | 34 | features 10, resources 1, core 9, tile 1, composition root 9, tests 4 |
| `comment-structures/` | 83 | features 35, resources 2, designsystem 8, common 10, preferences 5, data 4, tile 4, testing 6, composition root 9 |
| `compliance-test-prompts-for-llm-agent/` | 1 | 61 `rule_id` rows plus four `_cross_target` citation rows (65 rows), the scan roots and the "mechanical checks first" paragraph |
| **Total** | **211** | |

### 7.1 `folder-structures/` (31 files)

Same TOML shape as kotlin-app's category files: `[category] name / layer / description`, `[paths]` with `feature_path`, `core_paths` and/or `app_path` plus `source_set`, `[files] main_file`, `[structure] creates_directory / nesting_level / file_per_entity / package_segment = "{category_pkg}"`, `[examples]`, `[package_template] package_line = "package {project_package}.wear.feature.{feature}.presentation.{category_pkg}"`, `[gradle_project]` naming the module kind and plugin.

| Group | Files |
|---|---|
| root | `module_layout.toml`, `dependency_owner.toml`, `build_logic.toml` |
| composition root | `composition_root/app.toml` (the app, the ongoing service, the snapshot writer, the companion transport, the manifest allowlist including AppCompat's `AppLocalesMetadataHolderService`, L-58) |
| presentation | `screens`, `components`, `viewmodels`, `state`, `ui_models`, `mappers`, `formatting`, `validation`, `navigation`, `previews`, `constants` (11) |
| resources | `resources/strings.toml` with a `[drawables]` section (1) |
| designsystem | `theme`, `icons`, `annotations` (3) |
| common | `dispatchers`, `logging` (2) |
| preferences | `preferences.toml` (the port, model, enum, DataStore, DI and keys) (1) |
| data | `snapshot.toml` (the snapshot, the started-here store, the companion and auth ports) (1) |
| tile | `tile.toml` (1) |
| testing | `fakes`, `fixtures`, `viewmodel_tests`, `ui_tests`, `architecture_tests`, `unit_tests`, `instrumented_tests` (7) |

`module_layout.toml` holds the module map of §2.2, the SDK edge, the package roots, the convention plugin per module kind, the Wear settings include block, and `[gradle]` facts: `org.jetbrains.kotlin.plugin.compose`, the Wear screenshot-test flag, `testOptions.unitTests.isIncludeAndroidResources = true`, the real task names (`wearCheck`, `wearScreenshotCheck`, `tileCheck`, `ongoingCheck`, `localeParityCheck`, `check16KbAlignment`), and the shared catalog rows. `dependency_owner.toml` holds §5.2 as data (`[[owners]]`, `[banned]`, `[sdk]`, `[catalog_fragment]`). `build_logic.toml` holds the `wear/` plugin ids, the base-package constant, the settings include block and the ownership statement.

### 7.2 `design-rules/` (62 files)

Every rule file carries `[metadata]` (`rule_id`, `layer`, `category`, `severity`, `applies_to`, `version`), `[rule]`, rule tables, `[quick_check]`, `[example]`; `comment-conventions/none-vs-na.toml` is a convention with no `rule_id`. `[cross_cutting] inherit_from` is the folder's own index (`_presentation_layer_rules.toml`, etc.); every `_cross_target` citation is a root-anchored `must_read` path. The rule ids are 61 because `comment-conventions/none-vs-na.toml` is a convention with no `rule_id`.

**`_cross_cutting/` (34)**

| File | `rule_id` | Purpose (keys) |
|---|---|---|
| `layer-dependencies.toml` | `layer-dependencies` | The §3.2 table, separation of concerns and module communication; the SDK edge; the `:wear:tile`/`:wear:complication` bans |
| `no-inline-literals.toml` | `no-inline-literals` | Text/colour/size/duration/type rules; the 12 sp and 48 dp floors; the `checkWearLiterals` mapping |
| `primitive-wrapping.toml` | `primitive-wrapping` | Kernel types stay typed; primitives only at the route/saved-state edge |
| `external-libraries.toml` | `external-libraries` | Per-module library allowlists; the one owner per library |
| `theming.toml` | `theming` | Wear M3 tokens only; black background, round safe area, no dynamic colour, no light theme |
| `accessibility.toml` | `accessibility` | Content descriptions, 48 dp, 12 sp, round safe area, TalkBack order, swipe-to-dismiss, font scale 2.0 |
| `localization.toml` | `localization` | The UI locale list (the app's data: `product/contracts/market.toml`), `localeParityCheck`, short strings, no fixed widths, Latin digits and the app formatting locale's digit grouping, per-app language |
| `performance.toml` | `performance` | Cold start, APK and `.so` budgets, ambient cost, no background polling, `[budgets]` |
| `security-and-privacy.toml` | `security-and-privacy` | No secrets; the closed log set; `SecureScreen` on approval sign-off and pairing/device-code; the app's data-protection surfaces; snapshot has no PII |
| `play-policy.toml` | `play-policy` | The Wear quality rules, the standalone declaration, the Play form factor, the tile/complication declarations, no banned permission |
| `wear-surfaces.toml` | `wear-surfaces` | The tile, the ongoing activity and the later complication: one glanceable state, no core, no network, time budgets, preview and signed-out state |
| `background-work.toml` | `background-work` | D34's watch-owned work; the one foreground service; the one `WorkManager` use; no alarms, no periodic work, no duplicate notification |
| `auth.toml` | `auth` | Pairing + device code now, passkeys later; no phone/OTP/username field; the `WearAuth` port; the token handover; the auth gate |
| `companion-datalayer.toml` | `companion-datalayer` | The optional Data Layer seam: one capability, one message shape, `WEAR_COMPANION_PROTOCOL_VERSION`, pairing/settings only, never the data path |
| `dependencies/external-dependencies.toml` | `external-dependencies` | Allowed/forbidden per module kind; §5.3 |
| `dependencies/version-management.toml` | `version-management` | The catalog is the only version source; exact pins; Compose Wear/BOM/Horologist alignment; Horologist `[confirm]` |
| `organization/folder-structure-rules.toml` | `folder-structure-rules` | §2 in rule form; `[layer_values]`; forbidden layouts (`src/main/java`, phone `app/` modules, `utils/`) |
| `organization/feature-vs-core.toml` | `feature-vs-core` | The §3.3 decision rule; the first-concrete-user rule; cites `contracts-workspace.toml [shared_vs_modules_q0]` |
| `organization/new-project-setup.toml` | `new-project-setup` | Stand up the build: catalog rows, `wear/` plugins, core modules, first feature, app, tile, AVD lane |
| `organization/gradle-conventions.toml` | `gradle-conventions` | What each `{project}.wear.*` plugin applies; namespace/applicationId from the one base package; the verification tasks |
| `naming/file-naming.toml` | `file-naming` | PascalCase = primary declaration; the exception list; `{category_pkg}`; resource file names |
| `naming/type-naming.toml` | `type-naming` | `{Screen}Route/Screen/ViewModel/UiState/UiEvent/UiEffect/Key`, `Wear*` service/snapshot names, plugin classes, no `Manager/Helper/Util` |
| `naming/resource-naming.toml` | `resource-naming` | `{prefix}_{screen}_{element}`; `error_{code_lower}`; `tile_` and `complication_` prefixes; `app_name` only `{display_name}` |
| `error-handling/error-propagation.toml` | `error-propagation` | `Outcome` → ViewModel → `ErrorMessageMapper` → `UiText`; `CancellationException` rethrown; `retryable` |
| `error-handling/error-messages.toml` | `error-messages` | The one code → text table; registry names verbatim; unknown code → generic + reference id |
| `validation/input-validation.toml` | `input-validation` | The device-code/pairing-code/amount validators; limits from the SDK; no OTP field |
| `patterns/unidirectional-data-flow.toml` | `unidirectional-data-flow` | State down, events up; one-off effects via `Channel(BUFFERED)` with its collection contract |
| `patterns/compose-performance.toml` | `compose-performance` | Stability, `ImmutableList`, `key`/`contentType`, deferred reads, `collectAsStateWithLifecycle`, no `LazyColumn`, ambient cost |
| `patterns/navigation-pattern.toml` | `navigation-pattern` | `SwipeDismissableNavHost`, `@Serializable` keys, `SavedStateHandle`, single back stack, predictive back |
| `patterns/dependency-injection.toml` | `dependency-injection` | Hilt placement; `@HiltViewModel`; test replacement with fakes |
| `patterns/sdk-access.toml` | `sdk-access` | Surfaces injected, `Outcome` exhaustive, `stateIn`, no retry/cache wrappers, flags from the SDK, the read-only snapshot path |
| `type-system/sealed-hierarchies.toml` | `sealed-hierarchies` | Sealed UiState/events/effects/`UiText`/`AuthState`/`TileState`; `UNKNOWN` kernel entries handled |
| `comment-conventions/formatting.toml` | `comment-formatting` | §6.2; `[private_helpers]`, `[test_code]`, `[module_header]`, `[domain_expert_defaults]` |
| `comment-conventions/none-vs-na.toml` | — (convention) | None vs N/A, copied from rust-backend's |

**`presentation/` (10)** — one index plus nine category files: `_presentation_layer_rules` (`presentation-layer`), `screens` (with the preview matrix), `components`, `viewmodels`, `state` (with the constants), `ui_models`, `mappers`, `formatting`, `validation`, `navigation`. Each line carries 5–9 rule keys and one example subject, as kotlin-app's do; `screens` adds `round_and_square`, `ambient`, `secure_screen`; `viewmodels` adds `no_android_types`; `state` adds `effects_are_one_off`.

**`resources/` (1)** — `_resources_rules` (`resources`): strings, plurals, vector drawables, `localeParityCheck`, module prefixes, the tile preview, the `error_{code_lower}` exception.

**`designsystem/` (3)** — `_designsystem_rules` (`designsystem`), `theme` (`theme-tokens`: black, contrast, 12 sp, 48 dp, 192 dp, the app's scripts, no dynamic colour), `icons` (`icons`: one importer, vector drawables, `-extended` banned; it also carries the `@WearPreviews` annotation rule).

**`common/` (2)** — `_common_rules` (`common`: pure JVM, kernel only, no Hilt modules, dispatchers), `logging` (`logging`: the closed field set, typed payloads, kernel key per field, release forwarding).

**`preferences/` (2)** — `_preferences_rules` (`preferences`: UI preferences only, no SDK data, no secrets, main-safe), `preferences` (`preferences-contracts`: the port, model, enums, DataStore, DI, keys).

**`data/` (2)** — `_data_rules` (`data`: the cache is not the source of truth, no text/PII, cleared on sign-out, no SDK surface), `snapshot` (`snapshot`: the field set of §3.4, the serializer version, the started-here store, the companion/auth ports, the protocol version).

**`tile/` (2)** — `_tile_rules` (`tile`: time budget, no core, no network, one state, preview), `tile` (`tile-service`: the ProtoLayout shapes, the refresh floor, the tap target).

**`testing/` (5)** — `_testing_rules` (`testing`), `fakes_and_fixtures` (`fakes`: the watch's own doubles and fixtures; the surface fakes are kotlin-sdk's), `viewmodel_and_ui_tests` (`viewmodel-tests`; its `ui-tests` rows are test kinds, not a second id), `jvm_tests` (`unit-tests`; `architecture-tests` is a test kind), `screenshot_tile_and_instrumented_tests` (`screenshot-tests`; `tile-tests` and `instrumented-tests` are test kinds). The folder carries five `rule_id`s, and the extra labels are test categories inside those files.

**`composition_root/` (1)** — `_composition_root_rules` (`composition-root`): wiring only, the six sanctioned SDK uses of §3.3, the SDK start in `MainActivity`, the one foreground service, the one notification, the snapshot writer, the companion transport.

### 7.3 `code-structures/kotlin/` (36 files)

Same file shape as kotlin-app's: `[metadata]` + `kotlin_type`, `[formatting]`, `[template]`, `[annotations]`, `[properties]`, `[methods]`, `[dependency_injection]`, `[imports]`, `[documentation] comment_structure_ref`, `[examples] output_example` with a complete commented file.

| Path | Files |
|---|---|
| `features/_template/presentation/` | `screens` (Route + Screen in one example, with the preview contract), `components`, `viewmodels`, `state` (UiState/UiEvent/UiEffect), `ui_models`, `mappers`, `formatting`, `validation`, `navigation`, `previews` (10) |
| `features/_template/resources/` | `resources.toml` (strings + drawables) (1) |
| `core/_template/` | `designsystem/theme`, `designsystem/icons`, `designsystem/annotations`, `common/dispatchers`, `common/logging`, `preferences/preferences`, `data/snapshot`, `testing/fakes`, `testing/fixtures` (9) |
| `tile/_template/` | `tile.toml` (the service, layout builders and state mapper) (1) |
| `composition_root/_template/` | `application`, `main_activity` (with intent routing), `app_state` (with the root composable), `nav_host`, `di_module` (App/Sdk/Auth), `technical_adapter` (clock, loggers, companion transport), `ongoing_service`, `convention_plugin`, `module_build_script` (with manifest and themes) (9) |
| `tests/_template/` | `viewmodel_test`, `ui_test` (with the nav smoke test and `TestSdkModule`), `architecture_test` (with the instrumented test shape), `unit_test` (4) |

`WearSnapshotWriter` (`snapshot/`), the auth gate (`auth/WearAuthGate`, `CompanionPairingAuth`, `DeviceCodeAuth`) and `navigation/IntentRouting` are composition-root files with no separate template: the writer takes the `technical_adapter` adapter shape, `main_activity` owns intent routing, and `di_module` (App/Sdk/Auth) owns the gate and the two `WearAuth` implementations. They are inside the 34-file count, not three extra templates.

### 7.4 `comment-structures/` (83 files)

Element files per category, each with the metadata, ordered `[[sections]]` and the one stakeholder `include` entry. Test code under `src/test` and `src/androidTest` gets the file header only; a `src/screenshotTest` preview file takes its counted `previews` templates. A Service class has its own counted `composition_root/service.toml` variant, with the service sections.

| Group | Elements | Count |
|---|---|---:|
| features | screens (file, composable) 2; components (class, composable, file) 3; viewmodels (class, file, inline-property, method) 4; state (class, enum, file, inline-entry) 4; ui_models (class, enum, file, inline-entry) 4; mappers (class, file, function) 3; formatting (class, file) 2; validation (class, enum, file, method) 4; navigation (class, file, function) 3; constants (class, file, inline-constant) 3; previews (class, file, function) 3 | 35 |
| resources | file, string-entry | 2 |
| designsystem | theme (class, composable, file, inline-constant, inline-property) 5; icons (class, file, inline-property) 3; `annotations` has no comment category and takes the `composition_root/class.toml` fallback | 8 |
| common | dispatchers (class, enum, file, inline-entry) 4; logging (enum, file, inline-constant, inline-entry, interface, method) 6 | 10 |
| preferences | file, interface, class, enum, method | 5 |
| data | file, class, interface, enum (the `AuthState` enum of §4.3) | 4 |
| tile | file, class, method, function | 4 |
| testing | fakes (class, file, method) 3; fixtures (class, file, method) 3 | 6 |
| composition root | file, class, enum, method, function, composable, service (its own counted variant), inline-property, inline-constant | 9 |
| **total** | | **83** |

The fallback chain is `category file → composition_root/{element}.toml`; `composition_root/` holds exactly the nine kinds listed above (file, class, enum, method, function, composable, service, inline-property, inline-constant), so a kind outside them has no fallback, and `string-entry` has none.

### 7.5 `compliance-test-prompts-for-llm-agent/` (1 file)

`design-rules-compliance-prompts.md`: scan roots for `android/wear/` (`app/`, `core/{core_module}/`, `feature/{feature}/`, `tile/`, the `wear/` plugin sub-package, and the wear rows of `android/gradle/libs.versions.toml`; `android/sdk/`, `android/app/` and the rest of the build are out of scope and named so), the shorthand `feature/*/src/main/kotlin/**/presentation/{category_pkg}/`, the table `| Rule ID | Description | Compliance Scan Prompt |` with one row per `rule_id` of §7.2 (61 rows; `none-vs-na.toml` is a convention with no `rule_id`) plus four rows that cite `_cross_target` rules the watch must honour: `model-opacity` (the `[grep_patterns]` words over `android/wear/`, `strings.xml` exempt only for `agent`/`assistant`), `project-identity` (the exit code of `just rename-check` and the `[enforcement] positions`), `feature-scope` (the product's watch features exist, no phase-2 module is present) and `security-privacy` (`[play_policy]`: the manifest grep over every `AndroidManifest.xml` under `android/wear/`, and the Wear quality checklist). A "mechanical checks first" paragraph tells the agent to run `just lint`, `just test` and `just test-wear` (the PR lane), and names the `android` fan-out, `wearCheck`, `wearScreenshotCheck`, `tileCheck`, `ongoingCheck`, `localeParityCheck` and `check16KbAlignment`; `just wear-ftl` is the nightly run, not a PR step.

### 7.6 Is a shared/_template mirror needed?

No. The target has one module kind per category and no `modules/`/`shared/` split; `mirror = false` in the registry row.

---

## 8. Depth calibration

| Sub-folder | Match these files in depth and shape | Section types this target needs that kotlin-app lacks |
|---|---|---|
| `folder-structures/` | `stack/kotlin-app/folder-structures/module_layout.toml`, `.../dependency_owner.toml`, `stack/rust-backend/folder-structures/domain/models/value_objects.toml` | `[wear]` (min Wear API, ABIs, the surface versions), `[services]` (the foreground service and the tile), `[snapshot]` (the field set and the serializer version), `[companion]` (the protocol version and the trust boundary) |
| `design-rules/_cross_cutting/` | `stack/kotlin-app/design-rules/_cross_cutting/layer-dependencies.toml`, `.../performance.toml`, `.../security-and-privacy.toml` | `[budgets]` for cold start, APK and ambient cost; `[screen_checklist]` for round/square and ambient; `[background]`; `[auth]`; `[tile]`; `[companion]` |
| `design-rules/{layer}/` | `stack/kotlin-app/design-rules/presentation/_presentation_layer_rules.toml`, `.../screens.toml`, `.../viewmodels.toml` | `[wear_surfaces]`, `[round_square]`, `[ambient]`, `[service]`, `[tile_state]` |
| `code-structures/kotlin/` | `stack/kotlin-app/code-structures/kotlin/features/_template/presentation/screens.toml`, `.../viewmodels.toml`, `.../composition_root/_template/application.toml` | `[params]` for the Wear scaffold; `[service_contract]`; `[tile_builders]`; `[snapshot_serialization]` |
| `comment-structures/` | `stack/kotlin-app/comment-structures/features/_template/presentation/screens/composable.toml`, `.../features/_template/presentation/viewmodels/class.toml`, `.../composition_root/file.toml [roles]` | `Round & Square`, `Ambient`, `Service Contract`, `Lifecycle`, `Time Budget`, `State Source`, `Tile State`, `Freshness`, `Tap Target`, `Trust Boundary`, `Protocol Version` |
| `compliance-test-prompts-for-llm-agent/` | `stack/kotlin-app/compliance-test-prompts-for-llm-agent/design-rules-compliance-prompts.md` | Rows for the Wear quality checklist, the tile preview, the ongoing notification origin, the auth gate and the snapshot PII scan |

Word minimums follow kotlin-app's per-section inheritance: `Purpose` and `Description` count words (80 / 70 as in the analogue); inline docs are 10 words on one line; constants are two lines of 30 characters; the new sections are fixed here:

| New section | Minimum | Unit |
|---|---|---|
| `Round & Square`, `Ambient` (composable) | 25 | words |
| `Service Contract`, `Lifecycle`, `What It Never Does` | 30 | words |
| `Time Budget`, `State Source`, `Trust Boundary`, `Protocol Version` | 15 | words |
| `Tile State`, `Freshness`, `Tap Target` | 15 | words |
| `Fields Allowed`, `Never Logged` | one entry per field; 6 | words per entry |
| `string-entry` comment | 40 | characters, one line |

---

## 9. Boundary obligations (from `stack/_cross_target/`)

### 9.1 File-level verdicts (all 20 files)

| Rule (`rule_id`) | Verdict for `wear-app` | One-line reason |
|---|---|---|
| `cross-target-rules` | binds | The index and the onboarding list govern every registry id, wear-app included |
| `monorepo-layout` | binds | The root is `android/wear/` inside the one Gradle build; the new root, edge and `[android_build]` membership are §9a |
| `contracts-workspace` | binds | The watch adds no Cargo workspace and no `contracts/` crate; it consumes the vocabulary through `:sdk:kernel` |
| `cross-workspace-owners` | binds | The owner and ban scans reach `android/wear/`; `single_client_path` binds and finds no client; `banned.rust_workspaces` excludes (9.2) |
| `generated-artefacts` | binds | It consumes `ErrorCodes.kt`, `FeatureFlags.kt` and the committed bindings; it generates no new Rust artefact |
| `project-identity` | binds | Tokens only: `{project}.wear.*`, `{project_package}.wear`, `{project}_wear_`; `{display_name}` expands only into `app_name` |
| `naming-translation` | binds | The Kotlin naming column already exists; the watch adds no language |
| `principle-matrix` | binds | The principle matrix applies in the watch idiom; every `[[principles]]` row binds (9.2) |
| `wire-contract` | binds | No path, header or wire type in the watch; it reaches the backend only through kotlin-sdk and rust-sdk; the `[clients]` statement gains its name (9a) |
| `model-opacity` | binds | No provider or model word in code, resources or logs; `[grep_patterns]` binds (9.2) |
| `uniffi-contract` | excludes | S-21; only `:sdk:shared:core:infrastructure` imports generated types; the watch sees kotlin-sdk's public API, exactly as kotlin-app does (§9.2.3) |
| `c-abi-contract` | excludes | S-21; no C host on the watch; it binds through kotlin-sdk, never the C header (§9.2.4) |
| `versioning-compatibility` | binds | The wire and UniFFI seams are reached through the core; the companion Data Layer adds a new seam row (§9a.4) |
| `shared-vocabularies` | binds | Kernel `Money`, ids and enums; no second spelling; the Kotlin coverage cell already exists |
| `error-code-registry` | binds | The watch shows registry codes verbatim and mints none |
| `security-privacy` | binds | No secret; the snapshot has no PII; `[play_policy]` binds (9.2) |
| `redaction` | binds | It logs and exports through the SDK and hosts no redaction point; the file binds, `[redaction_points]` excludes (9.2) |
| `observability-correlation` | binds | The log-field allow-list and correlation ids; the release logger forwards to `Diagnostics.log` |
| `cross-language-comments` | binds | Kotlin comments, the stakeholder block, 100 columns; no new language |
| `feature-scope` | binds | Every `:wear:feature:*` module traces to a product feature; a phase-2 feature generates nothing |

Eighteen files bind at file level; two exclude (`uniffi-contract`, `c-abi-contract`). No other target's design-rules file is swept: check 10 reads only these 20 files, and the sibling folders keep the id lists they were generated with (S-16; `GENERATION.md` §7 check 10).

### 9.2 Inner scopes

| File | Table | Verdict | Reason |
|---|---|---|---|
| `monorepo-layout` | `[android_build]` | binds | `android/wear/` is built by the one Gradle build; the target owns `build-logic/.../wear/` and adds its catalog rows by PR (L-40) |
| `cross-workspace-owners` | `[banned.rust_workspaces]` | excludes | `S-21; L-110; §3.1: android/wear/ has no Cargo manifest`, so its libraries follow §5.2 and its own blueprint |
| `cross-workspace-owners` | `[banned.model_provider]` | binds | No model-provider SDK or call in the watch; the core is the only caller of the backend (S-21) |
| `cross-workspace-owners` | `[banned.any_client]` | binds | No ads, push, analytics, crash-reporting or payment-provider SDK in the watch (D15, D34) |
| `cross-workspace-owners` | `[banned.single_client_path]` | binds | The watch holds no HTTP, WebSocket or gRPC client; it goes through `:sdk:runtime` (L-07) |
| `cross-workspace-owners` | `[banned.android_manifests]` | binds | It has `AndroidManifest.xml` files, and the scan finds no banned permission; the Wear overlay removes phone-only components |
| `model-opacity` | `[grep_patterns]` | binds | No provider or model identifier in `android/wear/`; the `android/` scan root already covers it |
| `security-privacy` | `[play_policy]` | binds | The Play and Wear quality rules reach every Android target, the watch included |
| `redaction` | `[redaction_points]` | excludes | `S-21; §9.2.6: the two redaction points are rust-sdk and the backend; the watch holds none`; it redacts what it logs or exports and logs through the SDK |
| `principle-matrix` | each `[[principles]]` row | binds all thirteen rows | rows 1 and 11 §3.2; row 2 §5; row 3 §4.7; row 4 §4.1; row 5 one `SdkError`; row 6 constants in `constants/`/`designsystem`; row 7 §4.7; row 8 §6; row 9 §3.3; row 10 §4.1 validators; row 12 no speculative library; row 13 the kernel and the generated projections |

No other inner scope exists. `[contracts_owners]`, `[root_claude_md]`, `[banned]`'s note and the ordinary tables take their file's scope.

### 9.3 Forbidden edges around the watch

- `android/wear/ → backend/`, `→ sdk/` sources, `→ contracts/`, `→ workers/`, `→ web/`, `→ ios/`, `→ graphics/`, `→ c/`: forbidden. The one source edge is `wear-app → kotlin-sdk` (`:sdk:runtime`), plus the `_cross_target` shared build files.
- `android/app/`, `android/feature/`, `android/core/` → `android/wear/`: forbidden; `android/wear/` → `android/app/`, `android/feature/`, `android/core/`: forbidden. The two apps share no source; they share the SDK and the kernel.
- `android/wear/` → `android/graphics/`: forbidden; `android/wear/` → `:graphics`: forbidden (no heavy graphics on the watch).
- Inside the watch: a feature → another feature; `:wear:core:*` → a feature or `:wear:app`; `:wear:tile` → a feature, `:wear:app`, `:wear:core:ui` or `:sdk:runtime`; `:wear:app` → `:wear:core:testing` in `main`; any module but `:wear:app` → `play-services-wearable`; any module but `:wear:app` → WorkManager or `wear-ongoing`.

### 9.4 Obligations per contract

| Contract | What the watch honours | Owner |
|---|---|---|
| Wire contract | Never implemented or named: no wire DTOs, endpoints, JSON, headers or protocol versions. The watch consumes `:sdk:runtime`'s Kotlin surfaces and models; a wire change reaches it as an SDK API change. It opens no checkout URL or payment intent | rust-backend + the `contracts/` crates; kotlin-sdk exposes them |
| Model opacity | No model, provider, prompt or routing concept in code, resources, logs or UI copy ("the circulation", never "the model"); the `[grep_patterns]` row greps `android/wear/` | `_cross_target` publishes the pattern list; wear-app enforces it |
| UniFFI contract | Not visible: no `uniffi`, no generated type, no `System.loadLibrary`. If an SDK public type leaks a generated shape, the watch files an SDK issue and never maps around it | rust-sdk / kotlin-sdk |
| C ABI | None in the watch | c-lib |
| Versioning and compatibility | `:sdk:runtime` is a project (same build, same version); `APP_UPDATE_REQUIRED` and `SDK_API_MISMATCH` gate the shell with the SDK's state; the rate-limit and unavailable codes get retry/backoff driven by `SdkError.retryable`; the companion Data Layer has its own `WEAR_COMPANION_PROTOCOL_VERSION` (§9a.4) | `_cross_target` defines the policy; kotlin-sdk raises the errors; wear-app renders them |
| Security and privacy | No secret, key or signing material in the app; the pairing token is a one-time device token in the SDK's store, never logged or in saved state; the snapshot has no text or PII and is cleared on sign-out; `SecureScreen` on approval sign-off, pairing and the device-code screen; the app's data-protection surfaces come from the SDK on the phone; the watch shows the grievance contact from the SDK's handshake if a product requires it | `_cross_target` owns the policy; kotlin-sdk owns storage and consent; wear-app renders |
| Observability | `CorrelationId` from the core accompanies every call and appears as the reference id in errors; the watch logs only the allow-list, as `WearLogField`, through `Logger`; release logs forward under each kernel `LogField` key; no screen-view analytics and no vendor SDK | `_cross_target` owns the id and fields; kotlin-sdk owns `SdkLog`, redaction and export; wear-app logs through its port |
| Shared vocabularies | Consumed, never mirrored: `Money`, `Timestamp`, `DurationMillis`, `LanguageTag`, `PhoneNumber`, `ErrorCode`/`ErrorCodes`, `TaskId`, `RunId`, `ApprovalId`, `ApprovalKind`, `ApprovalDecision`, `LoanStatus`, `LoanKind`, `PlanTier`, `SharingPurpose`, `Outcome` from `:sdk:kernel`; kernel `UNKNOWN` entries handled explicitly | `_cross_target` owns the vocabulary; kotlin-sdk projects it; wear-app imports it |
| Renewals and the audit ledger | The watch's sign-off is a surface call; the SDK mints the idempotency key; the backend ledger is truth. The sign-off checklist shows the due date, the approval kind and the fine (if any); never a card number | rust-backend owns the ledger; kotlin-sdk owns the key; wear-app renders |
| Strings and locales | The UI locale set is the product's list in the convention plugin, with `generateLocaleConfig`; the circulation's speech/content languages are the SDK's server-owned list; error codes map to `error_{code_lower}`; the tile's strings are shorter and share the same key discipline | wear-app (UI locales); `_cross_target` / kotlin-sdk (tags) |
| Notifications and background | The watch owns only the work it starts (D34, S-21): one foreground service, one ongoing notification, `RemoteInput` replies, ids only; a phone-started run keeps the phone's notification and is bridged; the app never re-posts a bridged notification; `WorkManager` only for a one-time `flushNow` when charging and on Wi-Fi; no `AlarmManager` or exact alarms | `_cross_target` (D34), kotlin-sdk (posting and channels), wear-app (the watch-owned notification and routing) |
| Play policy | `_cross_target` §1.3 and `security-privacy.toml [play_policy]`: the Wear form factor, the separate APK, the standalone declaration, the tile/complication declarations, the Wear quality checklist, no SMS/call-log/media permission | wear-app (listing text and the in-app disclosure), kotlin-sdk (service metadata), `_cross_target` and counsel (policy text) |
| Product feature scope | Every `:wear:feature:*` module traces to a product feature; a phase-2 feature generates nothing; the product names the watch features and their phases in `product/features/feature-scope.toml` | `_cross_target` (`feature-scope.toml`); wear-app (the modules) |
| Build infrastructure | `settings.gradle.kts`, the root build files, the catalog and the `build-logic` skeleton are `_cross_target`'s (L-40); the watch owns `build-logic/.../wear/` and adds its catalog rows by PR | `_cross_target` (shared files), wear-app (`wear/` plugins) |
| Comment artefacts | Element map, rendering rules and the stakeholder block: cited through `[cross_cutting] must_read` and the `include` entry, never restated | `_cross_target` |

---

## 9a. Change requests for onboarding steps 3 to 6

Every item is a change request; the branch applies those that do not wait for activation. The line numbers are the files at the 4th-Nov-2026 writing, before the edits they request; the named table or key is authoritative where one is given.

### 9a.1 Registry row and `[tree]`

Add to `stack/_cross_target/folder-structures/repo.toml [targets]`, after the other four S-16 rows, in S-16 order, following `[targets.swift-app]` (`:149-161`) and before the tree comment at `:163`. S-16 puts `wear-app` last in the onboarding order, after browser-extension, desktop, macos-app and watchos-app; nothing in this blueprint depends on those four.

```toml
[targets.wear-app]
# The Wear OS app (S-21): Kotlin/Compose for Wear OS under android/wear/, built inside the existing
# android/ Gradle build (builds = ["android"], no second build). It runs the Rust core in process
# through kotlin-sdk :sdk:runtime and reaches the backend only through it (L-07). It is standalone
# by default, with the Data Layer as an optional pairing/settings seam, never the data path.
# status = "active": stack/wear-app/ was generated on 5th-Nov-2026.
roots = ["android/wear/", "android/build-logic/convention/src/main/kotlin/wear/"]
languages = ["kotlin"]
builds = ["android"]
status = "active"
mirror = false
```

No `[tree] root_entries` entry is added: `android/` is already a root entry, and the longest-root rule gives `android/wear/` to the new row while the shared `android/` files stay `_cross_target`'s. Update the `[tree.entries] "android/"` sentence (`:211`) to name the Wear app, e.g. "app/, feature/, core/, baselineprofile/ are kotlin-app's; wear/ is wear-app's". Update the tree diagram (`:54-83`) and the single-client sentence (`:47`) as in §9a.2.

### 9a.2 Dependency flow and forbidden edges

Add to `stack/_cross_target/design-rules/organization/monorepo-layout.toml [dependency_flow.edges]` (after the `swift-app` edge at `:154`, before the forbidden-edges comment at `:156`):

```toml
# The Wear app (S-21). Its one source edge is kotlin-sdk: it depends on :sdk:runtime for the
# in-process core and on :sdk:kernel for the vocabulary; the Data Layer pairing seam is not a
# dependency on web/, graphics/ or a second client.
wear-app = ["kotlin-sdk"]
```

Update the tree diagram (`:54-83`) with `android/wear/`, the `[dependency_flow]` diagram (`:96-108`) with `android/wear/  ->  android/sdk`, and the `[android_build]` table (`:204-227`): add `wear-app` to `binds` (`:205`), add `wear-app = "android/build-logic/convention/src/main/kotlin/wear/ (plugin ids {project}.wear.*)"` to `plugin_subpackages` (`:217`), and add `android/wear/` to the `android_to_sdk_projects` and `android_to_backend` sentences (`:160-181`). Add `wear-app` to the `single_client_path` invariant (`:47`), which names every target that reaches the backend only through rust-sdk. Add `wear-app` to `[android_build]`'s `binds`; it is not in `[android_build.excludes]` (`:227`, which gains browser-extension, desktop, macos-app and watchos-app, not the watch). Change the four-workspace counts at `:22`, `:26`, `:56` and `:245` to five; the `four_workspaces` key keeps its name.

No new `[tree]` entry and no new top-level folder. The settings include is a `_cross_target` edit to `android/settings.gradle.kts`, after line 112 (see §2.7).

### 9a.3 `[coverage]` cells

No new `[coverage]` cell or projection is owed: `_element_map.toml`, `_rendering.toml`, `naming-translation.toml` and `shared-vocabularies.toml` are keyed by language, Kotlin already has a cell in each, and the target adds no language and no new vocabulary column. The Kotlin cells that name this target are part of the merged comment-table change request: `_element_map.toml:17` adds `wear-app` to the Kotlin prose, `_rendering.toml:31` writes `targets = ["kotlin-sdk", "kotlin-app", "wear-app"]`, `_rendering.toml:43` says "in all three Kotlin targets' code-structure [formatting]", and the `composable`/`string-entry` cells at `_element_map.toml:75` and `:119` become "the Kotlin app targets". The Kotlin `[coverage.projections]` entries already name the generator or mirror test (`ErrorCodes.kt`, `FeatureFlags.kt`, the committed bindings and `CoreConstants.kt`), and the watch consumes the same generated files through `:sdk:kernel` or `:sdk:runtime`. Step 5 therefore adds no cell; `hachi check --binds wear-app` must still show the Kotlin cells as owed and satisfied.

### 9a.4 Seam hosts and `[[seams]]` rows

- `uniffi-contract.toml`: no `[hosts.wear-app]`. The watch is not a UniFFI host; kotlin-sdk is, and `[hosts.kotlin-sdk]` (`:93`) already names the one host. Add `wear-app` to `[metadata.excludes]` (`:21`) with: "S-21; §9.2.3: only `:sdk:shared:core:infrastructure` imports generated types; wear-app sees kotlin-sdk's public API, exactly as kotlin-app does".
- `c-abi-contract.toml`: no host table. Add `wear-app` to `[metadata.excludes]` (`:19`) with: "S-21; §9.2.4: no C host on the watch; it binds through kotlin-sdk, never the C header".
- `versioning-compatibility.toml`: S-21 puts companion pairing at launch, so the Data Layer seam ships and needs a `[[seams]]` row before it does (the `[seams_rules] new_seam` rule, `:96`). Add after the `c-abi` row (`:85-91`), before `[seams_rules]` (`:93`):

```toml
[[seams]]
seam = "wear-companion"
contract = ".code-generation-config/stack/wear-app/design-rules/_cross_cutting/companion-datalayer.toml"
version = "WEAR_COMPANION_PROTOCOL_VERSION: u32"
home = "android/wear/core/data/src/main/kotlin/{project_package_path}/wear/core/data/companion/CompanionProtocol.kt"
carried_by = "The Data Layer message path `/wear/companion` and the payload's `protocol_version`; the watch compares it before it accepts a pairing token, and a mismatch shows the device-code path instead (no `SDK_API_MISMATCH`, which is the core's seam)"
initial = "WEAR_COMPANION_PROTOCOL_VERSION = 1 at first release"
notes = "The phone side is product-layer code in this deployment; when kotlin-app ships a companion, the constant moves to :sdk:kernel and this row is updated (W1, §9a.9). The device-authorization code works without this seam."
```

Then write `[seams_rules] independent` (`:94`) as "The nine numbers are independent: a change on one seam never bumps another". Write `new_seam` (`:96`) to name all three new rows and their decisions: `desktop-ipc` (S-18), `relay` (S-20) and `wear-companion` (S-21). Write the `[quick_check]` list (`:150`) as `(wire, uniffi, c-abi, wasm, jni-graphics, wasm-graphics, desktop-ipc, relay, wear-companion)`.

### 9a.5 Recipes, CI jobs and artefact tables

Add to `stack/_cross_target/folder-structures/repo.toml`:

- `[justfile_recipes.fan_out.android]` (line 320): `contributors = ["kotlin-sdk", "kotlin-app", "graphics", "wear-app"]`; the `lint` line adds `wearCheck`; the `test` line adds `wearScreenshotCheck tileCheck ongoingCheck`. The existing `localeParityCheck` and `check16KbAlignment` already cover the new modules once their tasks are registered.
- `[justfile_recipes.by_workspace]` (`:384-385`): add `build-wear`, `test-wear`, `wear-ftl`.
  - `build-wear`: `cd android && ./gradlew :wear:app:assembleDebug :wear:app:assembleRelease`.
  - `test-wear`: create a Wear AVD from an `android-wear-signed` x86_64 image (API 34 or later), then `./gradlew :wear:app:connectedDebugAndroidTest :wear:tile:connectedDebugAndroidTest`; Linux with KVM; one AVD per PR.
  - `wear-ftl`: `gcloud firebase test android run --type instrumentation --app android/wear/app/build/outputs/apk/debug/app-debug.apk --test android/wear/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk --device model=<the Pixel Watch model>,version=<the pinned API> --use-orchestrator`; nightly only, with the battery-sensitive flows of §4.5.
- `[ci.jobs.android]` (line 535): add `"just build-wear"` and `"just test-wear"` to `extra`, and `nightly = ["wear-ftl"]`. No new `[ci.jobs.{build}]` row: the target's one build is `android`, and check 9 requires exactly that job. The Wear AVD step runs on the same Linux job with KVM; the FTL run is nightly.
- `[folder-structures/generated/artefacts.toml]` (after `:317`, the end of `[ios]`): add `[wear]`:

```toml
[wear]
min_wear_api = 30  # S-21; Wear OS 3, matching [android] min_sdk (L-15)
target_api = "[android] target_sdk"  # 37 (L-107); Wear OS 7 is Android 17
abis = ["arm64-v8a"]  # S-21: the release ABI; armeabi-v7a is dropped under the 64-bit rule
emulator_abis = ["x86_64"]
so_size_budget_bytes = "[android] so_size_budget_bytes"  # the core .so's 16 MiB arm64 budget, cited not restated
page_alignment_bytes = "[android] page_alignment_bytes"  # 16384
compose_wear = "1.5.0"  # S-21
horologist = "0.7.x"  # [confirm] (S-27): the exact patch is pinned at generation time
tiles = "1.6.2"  # S-21
protolayout = "1.4.2"  # S-21
complications = "1.3.0"  # S-21: later phase
wear_ongoing = "1.1.0"  # S-21
play_services_wearable = "20.0.1"  # S-21: the optional companion seam only
wear_apk_budget_bytes = 0  # [confirm] (S-27): provisional until measured; 0 means "not set", never a guess
```

`wear_apk_budget_bytes = 0` is deliberately not a guess: the generation step measures the first release APK and records the number, or leaves the key out until it can. The core's 16 MiB budget stays in `[android]`.

### 9a.6 The 20 `_cross_target` design-rules files: exact lines

The A3 migration (S-16) applied all five ids in one pass. This table records the `wear-app` row of that migration.

| File (path under `design-rules/`) | Line | Edit |
|---|---:|---|
| `_cross_target_rules.toml` | 17, 172, 212-213, 215 | add `"wear-app"` to `[metadata] binds` at `:17`; `[scope_convention] registry` at `:172` lists all sixteen; the `[onboarding]` note at `:213` drops the stale "the two Swift rows stay later"; step 1 at `:215` gains `browser-extension` and S-17 (`:214` is the `steps = [` line) |
| `comments/cross-language-comments.toml` | 14 | add `"wear-app"` to `binds` |
| `contracts/c-abi-contract.toml` | 17, 19 | file binds unchanged (rust-sdk, c-lib); add `wear-app = "S-21; §9.2.4: no C host on the watch; it binds through kotlin-sdk, never the C header"` to `[metadata.excludes]` |
| `contracts/error-code-registry.toml` | 17 | add `"wear-app"` to `binds` |
| `contracts/model-opacity.toml` | 18, 102 | add `"wear-app"` to `[metadata] binds` and to `[grep_patterns] binds` |
| `contracts/shared-vocabularies.toml` | 18 | add `"wear-app"` to `binds` |
| `contracts/uniffi-contract.toml` | 19, 21 | file binds unchanged; add `wear-app = "S-21; §9.2.3: only :sdk:shared:core:infrastructure imports generated types; wear-app sees kotlin-sdk's public API, exactly as kotlin-app does"` to `[metadata.excludes]` |
| `contracts/versioning-compatibility.toml` | 14, 85-91, 94, 96, 150 | add `"wear-app"` to `binds`; add the `wear-companion` `[[seams]]` row of §9a.4 after the `c-abi` row (`:85-91`); the merged list also adds `desktop-ipc` (S-18) and `relay` (S-20); write `independent` at `:94` as "The nine numbers are independent: a change on one seam never bumps another", `new_seam` at `:96` names all three, and `[quick_check]` at `:150` lists nine names |
| `contracts/wire-contract.toml` | 20, 60 | add `"wear-app"` to `binds`; add `wear-app` to the `[clients] statement` list of targets that reach the backend only through rust-sdk (never to `permitted`) |
| `naming/naming-translation.toml` | 18 | add `"wear-app"` to `binds` |
| `naming/project-identity.toml` | `binds`; `[invariant] user_facing`; `[enforcement] positions` 5, 9 and 13-15; the `[enforcement]` quick_check | add `"wear-app"` to `binds`; append `{project}.wear.*` to the Gradle convention-plugin ids at position 5. The merged list's positions 13-15 for the browser-extension, desktop and watchos-app drafts take the quick_check count to "fifteen" and rewrite `[invariant] user_facing` and position 9 to "the one place per platform"; `wear-app` adds no position of its own |
| `observability/observability-correlation.toml` | 14 | add `"wear-app"` to `binds` |
| `organization/contracts-workspace.toml` | 17 | add `"wear-app"` to `binds` |
| `organization/cross-workspace-owners.toml` | 19, 132, 141, 163, 177, 192-193 | add `"wear-app"` to the file `binds` at `:19`; add it to `[banned.model_provider]` (`:141`), `[banned.any_client]` (`:163`) and `[banned.single_client_path]` (`:177`); add it to `[banned.android_manifests]` binds (`:192`) and to its `scope_note` (`:193`); add `wear-app = "S-21; L-110; §3.1: android/wear/ has no Cargo manifest"` to `[banned.rust_workspaces.excludes]` (`:132`). Do not add it to the inner `[banned.rust_workspaces]` binds at `:120`; it is bound, never excluded, in `[banned.android_manifests]` |
| `organization/generated-artefacts.toml` | 18 | add `"wear-app"` to `binds` |
| `organization/monorepo-layout.toml` | 18, 22, 26, 47, 54-83, 56, 96-108, 133-158, 160-181, 204-227, 245 | add `"wear-app"` to the file `binds`; update the tree/diagram and the single-client sentence; add `wear-app = ["kotlin-sdk"]` to `[dependency_flow.edges]`; add `android/wear/` to the `android_to_sdk_projects` and `android_to_backend` forbidden edges; add `"wear-app"` to `[android_build] binds` (`:205`) and its `plugin_subpackages` (`:217`); `[android_build.excludes]` (`:227`) gains browser-extension, desktop, macos-app and watchos-app, never the watch; the four-workspace counts at `:22`, `:26`, `:56` and `:245` become five |
| `principles/principle-matrix.toml` | 17, 45, 53, 61, 69, 77, 85, 93, 101, 109, 117, 125, 133, 141 | add `"wear-app"` to `[metadata] binds` and to every `[[principles]]` row's `binds` (the ninth and eleventh rows keep their existing `_cross_target`/`c-lib`/`graphics` excludes) |
| `product/feature-scope.toml` | 14 | add `"wear-app"` to `binds`; the product's watch feature rows name `:wear:feature:{feature}` as owner in the product data |
| `security/redaction.toml` | 14, 78, 115-121, 122 | add `"wear-app"` to the file's `binds` at `:14`; add `wear-app = "S-21; §9.2.6: the two redaction points are rust-sdk and the backend; the watch holds none"` to `[redaction_points.excludes]` at `:78` (the table starts at `:63`); add a `wear_app` line to `[hosts_that_log]` (`:115-121`) saying it logs no device text and exports only through the SDK; `[quick_check]` at `:122` splits the token line |
| `security/security-privacy.toml` | 15, 29, 111, 112, 176 | add `"wear-app"` to the file's `binds` at `:15` and to `[play_policy] binds` at `:111`; change "two Android targets" to "three Android targets" at `:29` and `:112`; add `android/wear/` to the `[enforcement].compliance_scan` sentence at `:176` (the `[play_policy]` checks) |

### 9a.7 Other blueprints and rules that must change (file:line)

| File:line | Change |
|---|---|
| `stack/_blueprints/_cross_target.md:335` | the `[banned.model_provider]` note says "all eleven": change it to "all sixteen" |
| `stack/_blueprints/_cross_target.md:452` | "all eleven" / "the ten non-worker" / "the nine active" become "all sixteen" / "the fifteen non-worker" / "the eleven active plus the five later"; the parenthetical list gains `browser-extension`, `desktop`, `macos-app`, `watchos-app` and `wear-app` with S-16's sweep (applied in A3); the 20 file rows at `:456-475` and the inner-scope rows at `:478-492` gain the five verdicts. `status = "later"` does not change the id count |
| `stack/_blueprints/_cross_target.md:857`, `:859`, `:890` | D1 "Three Cargo workspaces" becomes five with `graphics/` and `desktop/`; D3 names the browser extension as the third client and the watch as relay-only; D34 gains the watch sentence |
| `stack/_blueprints/kotlin-app.md:923` | remove "Wear OS" from the out-of-scope bullet; the watch is this target |
| `stack/STACK.md:3`, `:11-25` | cite `:3` for the count and `:11-25` for the list. Leave `:3` at "eleven generated target folders" through A3; add `swift-sdk/` and `swift-app/` to the list in the same pass; insert `wear-app/` after `kotlin-app/` (`:16-17`) and `desktop/` after `graphics/` (`:21`); the other three S-16 rows join from their own drafts. The list names nine target folders today, so the two Swift rows and the five S-16 rows bring it to sixteen; increment once per generation and end at sixteen. Do not write "twelve" |
| `stack/_blueprints/GENERATION.md:48`, `:52-70` (table `:56-65`) | `:48` names the five new targets outside the table; at step 7 add five rows: `stack/browser-extension/` 20 / 40 / 30 / 55 / 1 = **146**; `stack/desktop/` 14 / 45 / 26 / 39 / 1 = **125**; `stack/macos-app/` 41 / 79 / 48 / 117 / 1 = **286** (78 `rule_id`s, 82 compliance rows); `stack/watchos-app/` 27 / 67 / 33 / 57 / 1 = **185** (66 `rule_id`s, 70 compliance rows); `stack/wear-app/` 31 / 62 / 34 / 83 / 1 = **211** (61 `rule_id`s and 4 citation rows) |
| `stack/_blueprints/GENERATION.md` §3 (the file-count paragraph) | the paragraph now says the eleven folders this table counts hold 3,192 files (2,239 + 146 + 125 + 286 + 185 + 211) |
| `stack/_blueprints/kotlin-sdk.md:33-35` | if the SDK gains a Wear variant or a companion-pairing method, the public-edge paragraph changes (W1-W3) |
| `stack/_blueprints/kotlin-sdk.md:101` | the 31-project paragraph changes only if a `wear` flavor or a new project joins (S-21 says a flavor is later; no change now) |
| `android/settings.gradle.kts:112` | add the Wear include block of §2.7 (a `_cross_target` edit) |
| `android/gradle/libs.versions.toml` | add the `:wear:*` catalog rows by PR to the `_cross_target`-owned file (Compose Wear 1.5.0, Horologist 0.7.x `[confirm]`, tiles 1.6.2, protolayout 1.4.2, ongoing 1.1.0, Data Layer 20.0.1, WorkManager, Wear navigation 1.5.0, `tiles-testing`) |
| `stack/_cross_target/folder-structures/generated/artefacts.toml [ios]` | add `[wear]` after `[ios]` (§9a.5) |
| `stack/_cross_target/folder-structures/repo.toml:161` | add `[targets.wear-app]` after the `[targets.swift-app]` row, before the tree comment at `:163` (§9a.1) |
| `stack/_cross_target/folder-structures/repo.toml:211` | add `wear/` to the `"android/"` tree entry |
| `stack/_cross_target/folder-structures/repo.toml:320` | the android fan-out's contributors and commands (§9a.5) |
| `stack/_cross_target/folder-structures/repo.toml:385` | add `build-wear`, `test-wear` and `wear-ftl` to the `by_workspace` recipe list (§9a.5) |
| `stack/_cross_target/folder-structures/repo.toml:535` | the android CI job's extra/nightly (§9a.5) |
| `stack/_cross_target/design-rules/security/security-privacy.toml:29`, `:112` | "two Android targets" becomes three; `:176` adds `android/wear/` to the compliance scan |
| `stack/_cross_target/design-rules/contracts/wire-contract.toml:60` | the `[clients] statement` gains wear-app as a non-client |
| `stack/_cross_target/design-rules/contracts/uniffi-contract.toml:21` | the exclusion of §9a.6 |
| `stack/_cross_target/design-rules/contracts/c-abi-contract.toml:19` | the exclusion of §9a.6 |
| `stack/_cross_target/design-rules/contracts/model-opacity.toml:18`, `:102` | add wear-app |
| `stack/_cross_target/design-rules/organization/cross-workspace-owners.toml:19`, `:132`, `:141`, `:163`, `:177`, `:192` | add wear-app to the file and the groups; add the `rust_workspaces` exclusion at `:132` with the S-21 reason of §9.2 |
| `stack/_cross_target/design-rules/organization/monorepo-layout.toml:18`, `:22`, `:26`, `:47`, `:54-83`, `:56`, `:96-108`, `:133-158`, `:160-181`, `:204-227`, `:245` | add wear-app; add `android/wear/` to the tree and flow diagrams, the single-client sentence and `[android_build]`; add the edge; the four-workspace counts become five |
| `stack/_cross_target/design-rules/organization/generated-artefacts.toml:18` | add wear-app |
| `stack/_cross_target/design-rules/contracts/versioning-compatibility.toml:14`, `:85-91`, `:94`, `:96`, `:150` | add wear-app and the `wear-companion` seam row; nine numbers and nine quick-check names |
| `stack/_cross_target/design-rules/security/redaction.toml:14`, `:63-121`, `:78` | add wear-app to the file binds and to `[redaction_points.excludes]` with the S-21 reason; add the `wear_app` line to `[hosts_that_log]` |
| `stack/_cross_target/comment-structures/_element_map.toml:7`, `:17`, `:75`, `:119`, `:121`, `:127`, `:129` | the header comment at `:7` and the language prose at `:17` name `macos-app`, `watchos-app` and `wear-app` in the Kotlin and Swift parentheticals; `:75` says "composable.toml for @Composable (the Kotlin app targets)"; `:119` says "none (the Kotlin apps' @Composable is composable.toml, a Kotlin-only element)"; `:121` and `:129` say "view.toml (every SwiftUI target: swift-app, macos-app and watchos-app)"; `:127` says "string-entry.toml (the Kotlin targets)"; the four new element rows (`scene`, `command`, `widget`, `timeline_provider`) are applied in the tree (S-16, S-20) |
| `stack/_cross_target/comment-structures/_rendering.toml:16`, `:31`, `:43`, `:68`, `:88` | `:16` `targets = ["rust-backend", "rust-sdk", "desktop"]`; `:31` `targets = ["kotlin-sdk", "kotlin-app", "wear-app"]`; `:43` "in all three Kotlin targets' code-structure [formatting]"; `:68` `targets = ["react-web", "browser-extension"]`; `:88` `targets = ["swift-sdk", "swift-app", "macos-app", "watchos-app"]` |
| `stack/_blueprints/_cross_target.md:357`, `:822` | "kotlin-app only" becomes "the Kotlin app targets" |

### 9a.8 The two safety-critical exclusions: amend S-21

`cross-workspace-owners` and `redaction` are safety-critical, and `[scope_convention] safety_critical` makes every inner scope of a listed file safety-critical too. The watch makes two inner-scope exclusions:

1. `cross-workspace-owners:banned.rust_workspaces`: `android/wear/` has no Cargo manifest.
2. `redaction:redaction_points`: the watch logs and exports through the SDK and hosts no redaction point.

The scope check in `hachi check` requires a ledger row naming `wear-app` and the full scope for either exclusion (`_cross_target.md` §7.2.1, L-110). The original S-21 lacked both clauses, and the research memo expected a separate row only for the redaction one. A cited reason is not enough for the rust-workspaces exclusion because it is an inner scope of a safety-critical file.

Before onboarding step 4, S-21 was amended (applied in A3) with the sentence:

> S-21 also records `wear-app`'s exclusions from two safety-critical scopes: `cross-workspace-owners:banned.rust_workspaces` (no Cargo manifest under `android/wear/`) and `redaction:redaction_points` (the watch logs and exports through the SDK and hosts no redaction point of its own).

With that amendment, write the two exclusion reasons exactly as: `wear-app = "S-21; L-110; §3.1: android/wear/ has no Cargo manifest"` and `wear-app = "S-21; §9.2.6: the two redaction points are rust-sdk and the backend; the watch holds none"`. Write the `[redaction_points]` exclusion in §9a.6 at `redaction.toml:78`; the earlier "do not add until a ledger row names it" no longer applies. The amendment has landed, so check 10 accepts both scopes. Q1 in §10.

### 9a.9 Change requests to kotlin-sdk (accepted by the owner on 9th-Nov-2026: W1, W2, W3 and W5)

The owner accepted W1, W2, W3 and W5 on 9th-Nov-2026 (S-52); the kotlin-sdk config now carries the public API rules for `SdkConfig`, `Account`, `KioskController` and the `:sdk:runtime` manifest note, and no Kotlin code is generated by that acceptance. W4 is already satisfied, so the section below records the accepted requests.

- **W1 — the companion-pairing token.** The SDK restores its own stored token at start, so the watch never sees or passes one and its `MainActivity` passes no `deviceToken`; `SdkConfig.deviceToken` remains the partner-embedded host's pass-through only. `Account` gains `adoptCompanionToken(token)` for the one-time token the phone sends over the Data Layer while the app is running. The core exchanges the token at start (or on adoption) instead of a phone-number sign-in. The phone side needs `Account.createCompanionToken()` (or the product's own backend call); the watch stores the token only in the SDK's store. The constant `WEAR_COMPANION_PROTOCOL_VERSION` moves from `:wear:core:data` to `:sdk:kernel` when the phone side ships, so both apps spell it once.
- **W2 — `KioskController` answers `Unsupported` on Wear.** The SDK detects the watch feature (or `SdkConfig.isWear = true`) and returns `KioskControllerException.Unsupported` from every device-control method; the watch manifest overlay removes exactly `{Project}AccessibilityService`, `{Project}NotificationListenerService` and `{Project}CallScreeningService`, the three names in `:sdk:runtime`'s `PHONE_ONLY_COMPONENTS` meta-data list. No phone accessibility, notification-listener or call-screening service is declared by the watch.
- **W3 — the Wear manifest overlay's source.** The SDK's three phone-only components are named once in `:sdk:runtime`'s manifest, in its `<meta-data android:name="{project_package}.sdk.PHONE_ONLY_COMPONENTS">` list: `{Project}AccessibilityService`, `{Project}NotificationListenerService` and `{Project}CallScreeningService`. The app's `tools:node="remove"` list cites the same three names and nothing else, and each module manifest still declares its own components. This is the SDK manifest change, not a new module.
- **W4 — no `:sdk:testing` on the watch.** `:sdk:testing-android` is enough; the watch never declares `:sdk:testing` (L-21). No new SDK project is requested.
- **W5 — the device-authorization code surface.** The SDK starts signed-out and `Account` gains `beginDeviceAuthorization()` (returns the short code and the verification URL) and `pollDeviceAuthorization()` (returns the token or `Pending`), so the watch can show a code and poll through the one client path. The current `Account.signIn(phone)`/`verifyOtp` flow cannot be used on the watch, and the watch has no HTTP client to poll with. If the backend's device-authorization route is not ready, that is a backend change request, not a `[confirm]` marker; the pairing path is independent. S-54 (12th-Nov-2026) adds `approveDeviceAuthorization(userCode)` beside these four methods: the signed-in phone approves the watch's code, because no web app is scaffolded; the `verification_url` default remains `[confirm] (S-54)`.

With S-54 (12th-Nov-2026) the request is no longer kotlin-sdk-only: the backend gains the five `account` routes (`PATH_SESSION_COMPANION_TOKENS`, `PATH_SESSION_COMPANION`, `PATH_DEVICE_AUTHORIZATIONS`, `PATH_DEVICE_AUTHORIZATION_APPROVE` and `PATH_DEVICE_AUTHORIZATION_TOKEN`), rust-sdk gains the five `AccountApi` methods and therefore their C verbs, and the wire contract gains the five constants and the `CompanionTokenResponse`, `DeviceAuthorizationResponse` and `DeviceTokenResponse` shapes. The watch remains no client of the wire contract: it reaches the routes only through the SDK. `react-web` is not involved.

---

## 10. Decisions and assumptions

| # | Decision | Reason |
|---|---|---|
| D1 | A new `wear-app` target at `android/wear/`, not a `kotlin-app` slice and not a separate build (S-21, S-16) | The watch has different surfaces, libraries, Play rules and background rules; a slice would force phone rules to grow watch exceptions |
| D2 | One Gradle build, `builds = ["android"]`; roots `android/wear/` and the `wear/` plugin sub-package (S-21, S-16) | Reuses the SDK build, the catalog and the CI fan-out; no second `just test` |
| D3 | The Rust core runs in process through `:sdk:runtime`; no HTTP, WebSocket or gRPC client (S-21, L-07) | One core, one encrypted store, one token model, one redaction point and one sync implementation |
| D4 | Standalone defaults `true`; a separate Wear APK under the same listing, package and key as the phone app; own listing for a watch-only product; no embedded APK (S-21) | Hybrid is Google's recommendation; a watch-only product must be possible |
| D5 | At launch the surfaces are a tile and an ongoing activity; the complication is later; watch faces are out (S-21) | A tile and the ongoing activity are the two surfaces the product needs; a watch face is a separate WFF artefact |
| D6 | Sign-in is companion pairing + a device-authorization code; passkeys later; no phone-number, OTP or username/password field on the watch (S-21) | A watch keyboard is the wrong place for a phone number and an OTP; credentials cannot be created on Wear |
| D7 | The watch owns only the work it starts; one foreground service and one ongoing notification for a watch-started run; phone-started work keeps the phone's notification and is bridged; `WorkManager` only for a deferrable `flushNow`; no `AlarmManager` or exact alarms (S-21, D34) | The new D34 answer; no duplicate notifications on Wear 5+ and no background work the watch cannot guarantee |
| D8 | The Data Layer is a pairing/settings seam only, never the data path; the companion transport lives in `:wear:app`, the port and protocol version in `:wear:core:data` (S-21) | The core's sync is the data path; BLE is too slow and too power-hungry for bulk data |
| D9 | A `WearSnapshot` derived cache in `:wear:core:data`; tiles and complications read it and never start the core (S-21) | System-bound components have tight time limits; SQLCipher must not open in a tile |
| D10 | `minSdk` 30, `compileSdk`/`targetSdk` 37, release ABI `arm64-v8a`, `x86_64` emulator, 16 KB alignment (L-15, L-107, L-13) | The shared Android values; Wear OS 3 is the floor; 64-bit is the Play rule |
| D11 | Compose for Wear M3 1.5.0; Horologist 0.7.x exact `[confirm] (S-27)`; tiles 1.6.2; protolayout 1.4.2; ongoing 1.1.0; Data Layer 20.0.1; complications 1.3.0 later (S-21); the tile extends Horologist's suspending tile service, so Guava is not a dependency (S-53) | The research's pins; Horologist is alpha, so its patch stays open |
| D12 | Wear navigation is `androidx.wear.compose:compose-navigation` 1.5.0 with `SwipeDismissableNavHost` and `@Serializable` `{Screen}Key` routes | The Wear idiom for swipe-to-dismiss; L-47's Navigation 3 is a kotlin-app decision and does not bind the watch |
| D13 | The watch's own visual language: black, 192 dp round safe area, 12 sp minimum, 48×48 dp targets, no dynamic colour, no light theme | The Wear quality rules and the device's battery and legibility constraints |
| D14 | Per-app language uses the AppCompat delegate, with the same mechanism as kotlin-app's L-58 precedent; the one XML theme is an AppCompat DayNight theme | `minSdk` 30 is below the platform's per-app-language API; the watch still needs the app's locale set |
| D15 | No app-owned notification except the one ongoing notification; the SDK posts the notifications for the runs it owns; the app routes taps and never duplicates a bridged one (S-21, D34) | The watch owns only its own work; a second notification for a phone-started run is a bug |
| D16 | `:wear:core:data` is not a data layer over the SDK: it holds the derived cache, the started-here set and the auth/companion ports, no SDK surface and no network | The tile needs a read path, and the SDK still owns the truth; a repository tier would have one implementation (the simplest-complete-system principle, the principle matrix's twelfth row) |
| D17 | Fakes, no mocking framework; `:sdk:testing-android` through `:wear:core:testing`; `:sdk:testing` never declared (L-21) | The SDK ships the surface fakes; the watch keeps only its own doubles |
| D18 | The test lane is JVM/Robolectric/screenshot/tile tests per PR, a Wear AVD instrumented lane per PR, and a hosted-device Pixel Watch run nightly (S-21) | Battery, ambient mode and round-screen legibility need a real watch; a PR gate needs an emulator |
| D19 | The Wear APK budget is `[confirm] (S-27)` until the first release APK is measured; the core `.so` stays under the shared 16 MiB arm64 budget (L-14) | A number without a measurement would be a guess |
| D20 | The watch never opens a checkout URL or a payment intent; payments and top-ups stay on the phone | A wrist is not a payment surface; the single client path and D34's hand-off stay on the phone |
| D21 | No `:baselineprofile` at launch; it joins when a measured cold-start budget exists (§11) | A Wear baseline profile is valuable but not a launch requirement; the profile adds a module and a device lane |
| D22 | The complication is recorded, not generated; `:wear:complication` has no include, catalog row or file now | S-21 says the complication comes later; generating it now would create dead code |
| D23 | D33 is unchanged: `data class` for `Money`, `@JvmInline value class` for single-field wrappers (S-21) | S-21 says D33 needs no change; the watch uses the same kernel types |
| D24 | No new language, no new coverage column and no new `[[seams]]` row beyond `wear-companion`; the watch consumes Kotlin and the kernel | The stack already has Kotlin; the only new seam is the optional companion protocol (9a.4) |

**Open questions for the lead.** These are the only points the blueprint cannot settle from S-21, S-16 or `_cross_target`.

| # | Question | Why it matters | Proposed answer |
|---|---|---|---|
| Q1 | Does S-21 cover `wear-app`'s exclusions from `cross-workspace-owners:banned.rust_workspaces` and `redaction:redaction_points`, or is a new `S-22` row needed? | Both files are safety-critical; an exclusion without a row naming the id and the full scope fails check 10. S-21 contains neither clause | No new `S-22` (that id is `macos-app`'s row): amend S-21 with the sentence in §9a.8 before onboarding step 4. The two exclusions are written in §9a.6 |
| Q2 | Is the companion Data Layer pairing in phase 1, and is its phone side stack code or product code? | It decides whether the `wear-companion` `[[seams]]` row and `WEAR_COMPANION_PROTOCOL_VERSION` ship now, and who owns the constant | S-21 says pairing is now, so the seam ships; the phone side is product-layer code first, and W1 moves the constant to `:sdk:kernel` when kotlin-app adopts it. **Accepted by the owner on 9th-Nov-2026 (S-52).** |
| Q3 | Does kotlin-sdk accept W1-W3 and W5 (an SDK-restored token at start with no `deviceToken` from the watch, `KioskController` `Unsupported` on Wear, the component names for the manifest overlay, and the device-authorization methods)? | The watch cannot start without a token path and must not load the phone-only components | **Accepted by the owner on 9th-Nov-2026 (S-52): W1, W2, W3 and W5 are in the kotlin-sdk config; W4 is already satisfied.** |
| Q4 | Is `androidx.wear.compose:compose-navigation` 1.5.0 the right Wear nav artefact, or does the watch use Navigation 3 with a Wear wrapper? | It decides the nav dependency and the `SwipeDismissableNavHost` shape | Wear navigation 1.5.0, aligned with Compose Wear 1.5.0; L-47 is a kotlin-app decision, not a cross-target row |
| Q5 | Is the Wear AVD lane a step in `[ci.jobs.android]` or a separate `[ci.jobs.wear]`? | Check 9 requires one job per build; the target's build is `android` | The step in `[ci.jobs.android]` with KVM, plus `nightly = ["wear-ftl"]`; no new build id |
| Q6 | What is the Wear APK budget? | The memo recommends a budget, but no number was measured | Measure the first release APK at the first slice and record the number; `0` means "not set", never a guess |
| Q7 | Does the product ship a phone app? | It decides the listing/key story (same as the phone vs a watch-only listing) and whether the companion pairing path has a phone side | Product data, not a stack row; the target supports both |

---

## 11. Out of scope and later

- The complication (`:wear:complication`): recorded in §2.8 and generated with its phase (S-21).
- Watch faces, WFF and any watch-face artefact: out of scope permanently.
- The phone app (kotlin-app) and its UI; the watch shares the SDK and the kernel, never a screen or a ViewModel.
- The Data Layer as a data path, a second HTTP client, a direct backend call, a push transport.
- Payments, checkout URLs and payment-app intents on the watch; they stay on the phone.
- Health, fitness, location and sensor features; not in the launch scope unless a product feature names them.
- Always-on ambient watch-face work, custom ambient modes beyond the Compose ambient state.
- A Wear baseline profile (D21), macrobenchmarks and a cold-start budget: later.
- Multiple watches per account, watch-to-watch transfer and multi-device switching: product decisions.
- Wear OS below API 30, the legacy Wear support library, the Wear M2 Compose library.
- A `wear` flavor of kotlin-sdk: phase 2, only if Play review or size demands it (S-21); phase 1 uses the unchanged `:sdk:runtime` and the app's manifest overlay.
- The `wear-companion` seam's phone side as stack code: the product's phone app ships it first; if kotlin-app adopts it, W1 moves the constant to `:sdk:kernel`.
- A `:wear:core:complication` helper module, a second tile, a second ongoing service.

---

## 12. Revision notes

History moved out of the published stack.
