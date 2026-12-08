# `swift-app/` — file structure

Generated from the tree on disk. **302 files**: folder-structures 40, design-rules 83, code-structures 55, comment-structures 123, compliance 1.

```text
swift-app/ (302 files)
├── code-structures/ (55 files)
│   └── swift/ (55 files)
│       ├── composition_root/ (18 files)
│       │   └── _template/ (18 files)
│       │       ├── app_delegate.toml
│       │       ├── app_dependencies.toml
│       │       ├── app_gate.toml
│       │       ├── app_route.toml
│       │       ├── app_state.toml
│       │       ├── app_tags.toml
│       │       ├── app_text.toml
│       │       ├── application.toml
│       │       ├── entitlements.toml
│       │       ├── info_plist.toml
│       │       ├── notification_routing.toml
│       │       ├── package_manifest.toml
│       │       ├── privacy_manifest.toml
│       │       ├── root_scene.toml
│       │       ├── root_view.toml
│       │       ├── technical_adapter.toml
│       │       ├── xcconfig.toml
│       │       └── xcode_project.toml
│       ├── core/ (15 files)
│       │   └── _template/ (15 files)
│       │       ├── common/ (4 files)
│       │       │   ├── concurrency.toml
│       │       │   ├── logging.toml
│       │       │   ├── platform.toml
│       │       │   └── surface.toml
│       │       ├── designsystem/ (3 files)
│       │       │   ├── components.toml
│       │       │   ├── icons.toml
│       │       │   └── theme.toml
│       │       ├── preferences/ (4 files)
│       │       │   ├── app_group.toml
│       │       │   ├── constants.toml
│       │       │   ├── contracts.toml
│       │       │   └── storage.toml
│       │       └── testing/ (4 files)
│       │           ├── fakes.toml
│       │           ├── fixtures.toml
│       │           ├── rules.toml
│       │           └── snapshots.toml
│       ├── extensions/ (2 files)
│       │   └── _template/ (2 files)
│       │       ├── extension_product.toml
│       │       └── extension_target.toml
│       ├── features/ (15 files)
│       │   └── _template/ (15 files)
│       │       ├── presentation/ (12 files)
│       │       │   ├── components.toml
│       │       │   ├── constants.toml
│       │       │   ├── dependencies.toml
│       │       │   ├── formatting.toml
│       │       │   ├── mappers.toml
│       │       │   ├── navigation.toml
│       │       │   ├── previews.toml
│       │       │   ├── screens.toml
│       │       │   ├── state.toml
│       │       │   ├── ui_models.toml
│       │       │   ├── validation.toml
│       │       │   └── viewmodels.toml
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
├── comment-structures/ (123 files)
│   ├── composition_root/ (11 files)
│   │   ├── case.toml
│   │   ├── class.toml
│   │   ├── enum.toml
│   │   ├── file.toml
│   │   ├── function.toml
│   │   ├── method.toml
│   │   ├── property.toml
│   │   ├── protocol.toml
│   │   ├── static-let.toml
│   │   ├── struct.toml
│   │   └── view.toml
│   ├── core/ (64 files)
│   │   └── _template/ (64 files)
│   │       ├── common/ (19 files)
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
│   │       │   │   ├── static-let.toml
│   │       │   │   └── struct.toml
│   │       │   ├── platform/ (3 files)
│   │       │   │   ├── file.toml
│   │       │   │   ├── static-let.toml
│   │       │   │   └── struct.toml
│   │       │   └── surface/ (5 files)
│   │       │       ├── file.toml
│   │       │       ├── method.toml
│   │       │       ├── property.toml
│   │       │       ├── protocol.toml
│   │       │       └── struct.toml
│   │       ├── designsystem/ (13 files)
│   │       │   ├── components/ (4 files)
│   │       │   │   ├── file.toml
│   │       │   │   ├── property.toml
│   │       │   │   ├── struct.toml
│   │       │   │   └── view.toml
│   │       │   ├── icons/ (3 files)
│   │       │   │   ├── enum.toml
│   │       │   │   ├── file.toml
│   │       │   │   └── static-let.toml
│   │       │   ├── previews/ (1 files)
│   │       │   │   └── file.toml
│   │       │   └── theme/ (5 files)
│   │       │       ├── file.toml
│   │       │       ├── property.toml
│   │       │       ├── static-let.toml
│   │       │       ├── struct.toml
│   │       │       └── view.toml
│   │       ├── preferences/ (18 files)
│   │       │   ├── app_group/ (4 files)
│   │       │   │   ├── file.toml
│   │       │   │   ├── method.toml
│   │       │   │   ├── property.toml
│   │       │   │   └── struct.toml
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
│   ├── extensions/ (3 files)
│   │   ├── file.toml
│   │   ├── method.toml
│   │   └── struct.toml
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
│           │   ├── screens/ (3 files)
│           │   │   ├── file.toml
│           │   │   ├── property.toml
│           │   │   └── view.toml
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
│           │   └── viewmodels/ (4 files)
│           │       ├── class.toml
│           │       ├── file.toml
│           │       ├── method.toml
│           │       └── property.toml
│           └── resources/ (1 files)
│               └── privacy_manifest/ (1 files)
│                   └── file.toml
├── compliance-test-prompts-for-llm-agent/ (1 files)
│   └── design-rules-compliance-prompts.md
├── design-rules/ (83 files)
│   ├── _cross_cutting/ (42 files)
│   │   ├── comment-conventions/ (4 files)
│   │   │   ├── formatting.toml
│   │   │   ├── inline-comments.toml
│   │   │   ├── none-vs-na.toml
│   │   │   └── prefixes.toml
│   │   ├── dependencies/ (3 files)
│   │   │   ├── external-dependencies.toml
│   │   │   ├── external-dependency-wrapping.toml
│   │   │   └── version-management.toml
│   │   ├── error-handling/ (2 files)
│   │   │   ├── error-messages.toml
│   │   │   └── error-propagation.toml
│   │   ├── naming/ (4 files)
│   │   │   ├── file-naming.toml
│   │   │   ├── function-naming.toml
│   │   │   ├── resource-naming.toml
│   │   │   └── type-naming.toml
│   │   ├── organization/ (6 files)
│   │   │   ├── feature-vs-core.toml
│   │   │   ├── folder-structure-rules.toml
│   │   │   ├── module-communication.toml
│   │   │   ├── new-project-setup.toml
│   │   │   ├── swift-package-conventions.toml
│   │   │   └── xcode-project-conventions.toml
│   │   ├── patterns/ (7 files)
│   │   │   ├── concurrency.toml
│   │   │   ├── dependency-injection.toml
│   │   │   ├── lifecycle.toml
│   │   │   ├── navigation-pattern.toml
│   │   │   ├── observation.toml
│   │   │   ├── sdk-access.toml
│   │   │   └── state-hoisting.toml
│   │   ├── type-system/ (1 files)
│   │   │   └── exhaustive-enums.toml
│   │   ├── validation/ (1 files)
│   │   │   └── input-validation.toml
│   │   ├── accessibility.toml
│   │   ├── app-review-policy.toml
│   │   ├── constants-placement.toml
│   │   ├── external-libraries.toml
│   │   ├── graphics.toml
│   │   ├── layer-dependencies.toml
│   │   ├── localization.toml
│   │   ├── no-inline-literals.toml
│   │   ├── performance.toml
│   │   ├── primitive-wrapping.toml
│   │   ├── security-and-privacy.toml
│   │   ├── separation-of-concerns.toml
│   │   ├── sign-off-ux.toml
│   │   └── theming.toml
│   ├── common/ (4 files)
│   │   ├── _common_rules.toml
│   │   ├── concurrency.toml
│   │   ├── logging.toml
│   │   └── platform.toml
│   ├── composition_root/ (1 files)
│   │   └── _composition_root_rules.toml
│   ├── designsystem/ (4 files)
│   │   ├── _designsystem_rules.toml
│   │   ├── icons.toml
│   │   ├── previews.toml
│   │   └── theme.toml
│   ├── extensions/ (1 files)
│   │   └── _extensions_rules.toml
│   ├── preferences/ (5 files)
│   │   ├── _preferences_rules.toml
│   │   ├── app_group.toml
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
│   │   ├── screens.toml
│   │   ├── state.toml
│   │   ├── ui_models.toml
│   │   ├── validation.toml
│   │   └── viewmodels.toml
│   ├── resources/ (4 files)
│   │   ├── _resources_rules.toml
│   │   ├── assets.toml
│   │   ├── privacy_manifest.toml
│   │   └── strings.toml
│   └── testing/ (9 files)
│       ├── _testing_rules.toml
│       ├── architecture_tests.toml
│       ├── fakes.toml
│       ├── fixtures.toml
│       ├── rules.toml
│       ├── snapshots.toml
│       ├── ui_tests.toml
│       ├── unit_tests.toml
│       └── viewmodel_tests.toml
└── folder-structures/ (40 files)
    ├── common/ (4 files)
    │   ├── concurrency.toml
    │   ├── logging.toml
    │   ├── platform.toml
    │   └── surface.toml
    ├── composition_root/ (3 files)
    │   ├── app_extensions.toml
    │   ├── app_shell.toml
    │   └── app_target.toml
    ├── designsystem/ (3 files)
    │   ├── icons.toml
    │   ├── previews.toml
    │   └── theme.toml
    ├── preferences/ (4 files)
    │   ├── app_group.toml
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
    │   ├── screens.toml
    │   ├── state.toml
    │   ├── ui_models.toml
    │   ├── validation.toml
    │   └── viewmodels.toml
    ├── resources/ (3 files)
    │   ├── assets.toml
    │   ├── privacy_manifest.toml
    │   └── strings.toml
    ├── testing/ (8 files)
    │   ├── architecture_tests.toml
    │   ├── fakes.toml
    │   ├── fixtures.toml
    │   ├── rules.toml
    │   ├── snapshots.toml
    │   ├── ui_tests.toml
    │   ├── unit_tests.toml
    │   └── viewmodel_tests.toml
    ├── build_logic.toml
    ├── dependency_owner.toml
    └── module_layout.toml
```
