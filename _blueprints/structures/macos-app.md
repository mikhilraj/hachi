# `macos-app/` — file structure

Generated from the tree on disk. **287 files**: folder-structures 41, design-rules 79, code-structures 49, comment-structures 117, compliance 1.

```text
macos-app/ (287 files)
├── code-structures/ (49 files)
│   └── swift/ (49 files)
│       ├── composition_root/ (14 files)
│       │   └── _template/ (14 files)
│       │       ├── app_delegate.toml
│       │       ├── app_dependencies.toml
│       │       ├── app_state.toml
│       │       ├── application.toml
│       │       ├── entitlements.toml
│       │       ├── info_plist.toml
│       │       ├── login_item.toml
│       │       ├── menu.toml
│       │       ├── menu_bar.toml
│       │       ├── notification_routing.toml
│       │       ├── package_manifest.toml
│       │       ├── scene.toml
│       │       ├── technical_adapter.toml
│       │       └── xcode_project.toml
│       ├── core/ (14 files)
│       │   └── _template/ (14 files)
│       │       ├── common/ (4 files)
│       │       │   ├── capability.toml
│       │       │   ├── concurrency.toml
│       │       │   ├── logging.toml
│       │       │   └── platform.toml
│       │       ├── designsystem/ (3 files)
│       │       │   ├── components.toml
│       │       │   ├── icons.toml
│       │       │   └── theme.toml
│       │       ├── preferences/ (3 files)
│       │       │   ├── constants.toml
│       │       │   ├── contracts.toml
│       │       │   └── storage.toml
│       │       └── testing/ (4 files)
│       │           ├── fakes.toml
│       │           ├── fixtures.toml
│       │           ├── rules.toml
│       │           └── snapshots.toml
│       ├── features/ (16 files)
│       │   └── _template/ (16 files)
│       │       ├── presentation/ (13 files)
│       │       │   ├── components.toml
│       │       │   ├── constants.toml
│       │       │   ├── dependencies.toml
│       │       │   ├── formatting.toml
│       │       │   ├── mappers.toml
│       │       │   ├── navigation.toml
│       │       │   ├── previews.toml
│       │       │   ├── state.toml
│       │       │   ├── ui_models.toml
│       │       │   ├── ui_text.toml
│       │       │   ├── validation.toml
│       │       │   ├── viewmodels.toml
│       │       │   └── windows.toml
│       │       └── resources/ (3 files)
│       │           ├── assets.toml
│       │           ├── privacy_manifest.toml
│       │           └── strings.toml
│       └── tests/ (5 files)
│           └── _template/ (5 files)
│               ├── architecture_test.toml
│               ├── snapshot_test.toml
│               ├── ui_test.toml
│               ├── unit_test.toml
│               └── viewmodel_test.toml
├── comment-structures/ (117 files)
│   ├── composition_root/ (13 files)
│   │   ├── case.toml
│   │   ├── class.toml
│   │   ├── command.toml
│   │   ├── enum.toml
│   │   ├── file.toml
│   │   ├── function.toml
│   │   ├── method.toml
│   │   ├── property.toml
│   │   ├── protocol.toml
│   │   ├── scene.toml
│   │   ├── static-let.toml
│   │   ├── struct.toml
│   │   └── view.toml
│   ├── core/ (59 files)
│   │   └── _template/ (59 files)
│   │       ├── common/ (19 files)
│   │       │   ├── capability/ (5 files)
│   │       │   │   ├── enum.toml
│   │       │   │   ├── file.toml
│   │       │   │   ├── method.toml
│   │       │   │   ├── property.toml
│   │       │   │   └── struct.toml
│   │       │   ├── concurrency/ (4 files)
│   │       │   │   ├── file.toml
│   │       │   │   ├── function.toml
│   │       │   │   ├── property.toml
│   │       │   │   └── struct.toml
│   │       │   ├── logging/ (7 files)
│   │       │   │   ├── case.toml
│   │       │   │   ├── enum.toml
│   │       │   │   ├── file.toml
│   │       │   │   ├── method.toml
│   │       │   │   ├── property.toml
│   │       │   │   ├── protocol.toml
│   │       │   │   └── static-let.toml
│   │       │   └── platform/ (3 files)
│   │       │       ├── file.toml
│   │       │       ├── static-let.toml
│   │       │       └── struct.toml
│   │       ├── designsystem/ (12 files)
│   │       │   ├── components/ (4 files)
│   │       │   │   ├── file.toml
│   │       │   │   ├── property.toml
│   │       │   │   ├── struct.toml
│   │       │   │   └── view.toml
│   │       │   ├── icons/ (3 files)
│   │       │   │   ├── enum.toml
│   │       │   │   ├── file.toml
│   │       │   │   └── static-let.toml
│   │       │   └── theme/ (5 files)
│   │       │       ├── file.toml
│   │       │       ├── property.toml
│   │       │       ├── static-let.toml
│   │       │       ├── struct.toml
│   │       │       └── view.toml
│   │       ├── preferences/ (14 files)
│   │       │   ├── constants/ (3 files)
│   │       │   │   ├── file.toml
│   │       │   │   ├── static-let.toml
│   │       │   │   └── struct.toml
│   │       │   ├── contracts/ (7 files)
│   │       │   │   ├── case.toml
│   │       │   │   ├── enum.toml
│   │       │   │   ├── file.toml
│   │       │   │   ├── method.toml
│   │       │   │   ├── property.toml
│   │       │   │   ├── protocol.toml
│   │       │   │   └── struct.toml
│   │       │   └── storage/ (4 files)
│   │       │       ├── file.toml
│   │       │       ├── method.toml
│   │       │       ├── property.toml
│   │       │       └── struct.toml
│   │       └── testing/ (14 files)
│   │           ├── fakes/ (4 files)
│   │           │   ├── class.toml
│   │           │   ├── file.toml
│   │           │   ├── method.toml
│   │           │   └── property.toml
│   │           ├── fixtures/ (3 files)
│   │           │   ├── enum.toml
│   │           │   ├── file.toml
│   │           │   └── function.toml
│   │           ├── rules/ (3 files)
│   │           │   ├── file.toml
│   │           │   ├── function.toml
│   │           │   └── struct.toml
│   │           └── snapshots/ (4 files)
│   │               ├── file.toml
│   │               ├── function.toml
│   │               ├── method.toml
│   │               └── struct.toml
│   └── features/ (45 files)
│       └── _template/ (45 files)
│           ├── presentation/ (44 files)
│           │   ├── components/ (3 files)
│           │   │   ├── file.toml
│           │   │   ├── property.toml
│           │   │   └── view.toml
│           │   ├── constants/ (3 files)
│           │   │   ├── enum.toml
│           │   │   ├── file.toml
│           │   │   └── static-let.toml
│           │   ├── dependencies/ (3 files)
│           │   │   ├── file.toml
│           │   │   ├── property.toml
│           │   │   └── struct.toml
│           │   ├── formatting/ (3 files)
│           │   │   ├── file.toml
│           │   │   ├── method.toml
│           │   │   └── struct.toml
│           │   ├── mappers/ (4 files)
│           │   │   ├── file.toml
│           │   │   ├── function.toml
│           │   │   ├── method.toml
│           │   │   └── struct.toml
│           │   ├── navigation/ (5 files)
│           │   │   ├── case.toml
│           │   │   ├── enum.toml
│           │   │   ├── file.toml
│           │   │   ├── function.toml
│           │   │   └── struct.toml
│           │   ├── previews/ (1 files)
│           │   │   └── file.toml
│           │   ├── state/ (5 files)
│           │   │   ├── case.toml
│           │   │   ├── enum.toml
│           │   │   ├── file.toml
│           │   │   ├── property.toml
│           │   │   └── struct.toml
│           │   ├── ui_models/ (5 files)
│           │   │   ├── case.toml
│           │   │   ├── enum.toml
│           │   │   ├── file.toml
│           │   │   ├── property.toml
│           │   │   └── struct.toml
│           │   ├── validation/ (5 files)
│           │   │   ├── case.toml
│           │   │   ├── enum.toml
│           │   │   ├── file.toml
│           │   │   ├── method.toml
│           │   │   └── struct.toml
│           │   ├── viewmodels/ (4 files)
│           │   │   ├── class.toml
│           │   │   ├── file.toml
│           │   │   ├── method.toml
│           │   │   └── property.toml
│           │   └── windows/ (3 files)
│           │       ├── file.toml
│           │       ├── property.toml
│           │       └── view.toml
│           └── resources/ (1 files)
│               └── privacy_manifest/ (1 files)
│                   └── file.toml
├── compliance-test-prompts-for-llm-agent/ (1 files)
│   └── design-rules-compliance-prompts.md
├── design-rules/ (79 files)
│   ├── _cross_cutting/ (38 files)
│   │   ├── comment-conventions/ (4 files)
│   │   │   ├── formatting.toml
│   │   │   ├── inline-comments.toml
│   │   │   ├── none-vs-na.toml
│   │   │   └── prefixes.toml
│   │   ├── dependencies/ (2 files)
│   │   │   ├── external-dependencies.toml
│   │   │   └── external-dependency-wrapping.toml
│   │   ├── error-handling/ (2 files)
│   │   │   ├── error-messages.toml
│   │   │   └── error-propagation.toml
│   │   ├── naming/ (2 files)
│   │   │   ├── file-naming.toml
│   │   │   └── type-naming.toml
│   │   ├── organization/ (4 files)
│   │   │   ├── feature-vs-core.toml
│   │   │   ├── folder-structure-rules.toml
│   │   │   ├── swift-package-conventions.toml
│   │   │   └── xcode-project-conventions.toml
│   │   ├── patterns/ (5 files)
│   │   │   ├── concurrency.toml
│   │   │   ├── dependency-injection.toml
│   │   │   ├── navigation-pattern.toml
│   │   │   ├── observation.toml
│   │   │   └── sdk-access.toml
│   │   ├── type-system/ (1 files)
│   │   │   └── exhaustive-enums.toml
│   │   ├── accessibility.toml
│   │   ├── app-review-policy.toml
│   │   ├── device-control.toml
│   │   ├── distribution-signing.toml
│   │   ├── file-access.toml
│   │   ├── graphics.toml
│   │   ├── layer-dependencies.toml
│   │   ├── localization.toml
│   │   ├── menu-and-commands.toml
│   │   ├── no-inline-literals.toml
│   │   ├── performance.toml
│   │   ├── presence.toml
│   │   ├── sandbox-and-entitlements.toml
│   │   ├── security-and-privacy.toml
│   │   ├── separation-of-concerns.toml
│   │   ├── sign-off-ux.toml
│   │   ├── theming.toml
│   │   └── window-and-scene-model.toml
│   ├── common/ (5 files)
│   │   ├── _common_layer_rules.toml
│   │   ├── capability.toml
│   │   ├── concurrency.toml
│   │   ├── logging.toml
│   │   └── platform.toml
│   ├── composition_root/ (1 files)
│   │   └── _composition_root_rules.toml
│   ├── designsystem/ (4 files)
│   │   ├── _designsystem_rules.toml
│   │   ├── components.toml
│   │   ├── icons.toml
│   │   └── theme.toml
│   ├── preferences/ (4 files)
│   │   ├── _preferences_layer_rules.toml
│   │   ├── constants.toml
│   │   ├── contracts.toml
│   │   └── storage.toml
│   ├── presentation/ (13 files)
│   │   ├── _presentation_layer_rules.toml
│   │   ├── components.toml
│   │   ├── constants.toml
│   │   ├── dependencies.toml
│   │   ├── formatting.toml
│   │   ├── mappers.toml
│   │   ├── navigation.toml
│   │   ├── previews.toml
│   │   ├── state.toml
│   │   ├── ui_models.toml
│   │   ├── validation.toml
│   │   ├── viewmodels.toml
│   │   └── windows.toml
│   ├── resources/ (4 files)
│   │   ├── _resources_layer_rules.toml
│   │   ├── assets.toml
│   │   ├── privacy_manifest.toml
│   │   └── strings.toml
│   └── testing/ (10 files)
│       ├── _testing_rules.toml
│       ├── architecture_tests.toml
│       ├── fakes.toml
│       ├── fixtures.toml
│       ├── rules.toml
│       ├── snapshot_tests.toml
│       ├── snapshots.toml
│       ├── ui_tests.toml
│       ├── unit_tests.toml
│       └── viewmodel_tests.toml
└── folder-structures/ (41 files)
    ├── common/ (4 files)
    │   ├── capability.toml
    │   ├── concurrency.toml
    │   ├── logging.toml
    │   └── platform.toml
    ├── composition_root/ (4 files)
    │   ├── app_menus.toml
    │   ├── app_scenes.toml
    │   ├── app_shell.toml
    │   └── app_target.toml
    ├── designsystem/ (3 files)
    │   ├── components.toml
    │   ├── icons.toml
    │   └── theme.toml
    ├── preferences/ (3 files)
    │   ├── constants.toml
    │   ├── contracts.toml
    │   └── storage.toml
    ├── presentation/ (12 files)
    │   ├── components.toml
    │   ├── constants.toml
    │   ├── dependencies.toml
    │   ├── formatting.toml
    │   ├── mappers.toml
    │   ├── navigation.toml
    │   ├── previews.toml
    │   ├── state.toml
    │   ├── ui_models.toml
    │   ├── validation.toml
    │   ├── viewmodels.toml
    │   └── windows.toml
    ├── resources/ (3 files)
    │   ├── assets.toml
    │   ├── privacy_manifest.toml
    │   └── strings.toml
    ├── testing/ (9 files)
    │   ├── architecture_tests.toml
    │   ├── fakes.toml
    │   ├── fixtures.toml
    │   ├── rules.toml
    │   ├── snapshot_tests.toml
    │   ├── snapshots.toml
    │   ├── ui_tests.toml
    │   ├── unit_tests.toml
    │   └── viewmodel_tests.toml
    ├── build_logic.toml
    ├── dependency_owner.toml
    └── module_layout.toml
```
