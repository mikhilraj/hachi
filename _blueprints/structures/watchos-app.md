# `watchos-app/` — file structure

Generated from the tree on disk. **198 files**: folder-structures 27, design-rules 67, code-structures 35, comment-structures 68, compliance 1.

```text
watchos-app/ (198 files)
├── code-structures/ (35 files)
│   └── swift/ (35 files)
│       ├── common/ (2 files)
│       │   └── _template/ (2 files)
│       │       ├── logging.toml
│       │       └── platform.toml
│       ├── complications/ (1 files)
│       │   └── _template/ (1 files)
│       │       └── complications.toml
│       ├── composition_root/ (12 files)
│       │   └── _template/ (12 files)
│       │       ├── app_shell.toml
│       │       ├── application.toml
│       │       ├── entitlements.toml
│       │       ├── extension_delegate.toml
│       │       ├── info_plist.toml
│       │       ├── package_manifest.toml
│       │       ├── privacy_manifest.toml
│       │       ├── technical_adapter.toml
│       │       ├── test_plan.toml
│       │       ├── widget_bundle.toml
│       │       ├── xcconfig.toml
│       │       └── xcode_project.toml
│       ├── designsystem/ (3 files)
│       │   └── _template/ (3 files)
│       │       ├── components.toml
│       │       ├── icons.toml
│       │       └── theme.toml
│       ├── presentation/ (6 files)
│       │   └── _template/ (6 files)
│       │       ├── components.toml
│       │       ├── constants.toml
│       │       ├── models.toml
│       │       ├── previews.toml
│       │       ├── screens.toml
│       │       └── viewmodels.toml
│       ├── relay/ (3 files)
│       │   └── _template/ (3 files)
│       │       ├── codec.toml
│       │       ├── contract.toml
│       │       └── store.toml
│       ├── resources/ (2 files)
│       │   └── _template/ (2 files)
│       │       ├── assets.toml
│       │       └── strings.toml
│       ├── testing/ (2 files)
│       │   └── _template/ (2 files)
│       │       ├── fixtures.toml
│       │       └── snapshots.toml
│       └── tests/ (4 files)
│           └── _template/ (4 files)
│               ├── architecture_test.toml
│               ├── contract_test.toml
│               ├── snapshot_test.toml
│               └── unit_test.toml
├── comment-structures/ (68 files)
│   ├── common/ (9 files)
│   │   ├── case.toml
│   │   ├── enum.toml
│   │   ├── file.toml
│   │   ├── function.toml
│   │   ├── method.toml
│   │   ├── property.toml
│   │   ├── protocol.toml
│   │   ├── static-let.toml
│   │   └── struct.toml
│   ├── complications/ (8 files)
│   │   ├── file.toml
│   │   ├── method.toml
│   │   ├── property.toml
│   │   ├── static-let.toml
│   │   ├── struct.toml
│   │   ├── timeline_provider.toml
│   │   ├── view.toml
│   │   └── widget.toml
│   ├── composition_root/ (12 files)
│   │   ├── case.toml
│   │   ├── class.toml
│   │   ├── enum.toml
│   │   ├── extension.toml
│   │   ├── file.toml
│   │   ├── function.toml
│   │   ├── method.toml
│   │   ├── property.toml
│   │   ├── protocol.toml
│   │   ├── static-let.toml
│   │   ├── struct.toml
│   │   └── view.toml
│   ├── designsystem/ (9 files)
│   │   ├── case.toml
│   │   ├── enum.toml
│   │   ├── extension.toml
│   │   ├── file.toml
│   │   ├── method.toml
│   │   ├── property.toml
│   │   ├── static-let.toml
│   │   ├── struct.toml
│   │   └── view.toml
│   ├── presentation/ (10 files)
│   │   ├── case.toml
│   │   ├── class.toml
│   │   ├── enum.toml
│   │   ├── file.toml
│   │   ├── function.toml
│   │   ├── method.toml
│   │   ├── property.toml
│   │   ├── static-let.toml
│   │   ├── struct.toml
│   │   └── view.toml
│   ├── relay/ (10 files)
│   │   ├── case.toml
│   │   ├── enum.toml
│   │   ├── extension.toml
│   │   ├── file.toml
│   │   ├── function.toml
│   │   ├── method.toml
│   │   ├── property.toml
│   │   ├── protocol.toml
│   │   ├── static-let.toml
│   │   └── struct.toml
│   ├── resources/ (1 files)
│   │   └── file.toml
│   └── testing/ (9 files)
│       ├── case.toml
│       ├── class.toml
│       ├── enum.toml
│       ├── file.toml
│       ├── function.toml
│       ├── method.toml
│       ├── property.toml
│       ├── static-let.toml
│       └── struct.toml
├── compliance-test-prompts-for-llm-agent/ (1 files)
│   └── design-rules-compliance-prompts.md
├── design-rules/ (67 files)
│   ├── _cross_cutting/ (37 files)
│   │   ├── comment-conventions/ (4 files)
│   │   │   ├── formatting.toml
│   │   │   ├── inline-comments.toml
│   │   │   ├── none-vs-na.toml
│   │   │   └── prefixes.toml
│   │   ├── dependencies/ (1 files)
│   │   │   └── external-dependency-wrapping.toml
│   │   ├── naming/ (3 files)
│   │   │   ├── file-naming.toml
│   │   │   ├── function-naming.toml
│   │   │   └── type-naming.toml
│   │   ├── organization/ (5 files)
│   │   │   ├── folder-structure-rules.toml
│   │   │   ├── module-communication.toml
│   │   │   ├── new-project-setup.toml
│   │   │   ├── swift-package-conventions.toml
│   │   │   └── xcode-project-conventions.toml
│   │   ├── patterns/ (5 files)
│   │   │   ├── concurrency.toml
│   │   │   ├── dependency-injection.toml
│   │   │   ├── lifecycle.toml
│   │   │   ├── navigation-pattern.toml
│   │   │   └── observation.toml
│   │   ├── type-system/ (1 files)
│   │   │   └── exhaustive-enums.toml
│   │   ├── accessibility.toml
│   │   ├── app-review-policy.toml
│   │   ├── complications.toml
│   │   ├── constants-placement.toml
│   │   ├── error-handling.toml
│   │   ├── external-libraries.toml
│   │   ├── glance-ux.toml
│   │   ├── layer-dependencies.toml
│   │   ├── localization.toml
│   │   ├── no-inline-literals.toml
│   │   ├── notifications.toml
│   │   ├── performance.toml
│   │   ├── primitive-wrapping.toml
│   │   ├── relay-contract.toml
│   │   ├── relay-session.toml
│   │   ├── security-and-privacy.toml
│   │   ├── separation-of-concerns.toml
│   │   └── theming.toml
│   ├── common/ (3 files)
│   │   ├── _common_rules.toml
│   │   ├── logging.toml
│   │   └── platform.toml
│   ├── complications/ (2 files)
│   │   ├── _complications_layer_rules.toml
│   │   └── complications.toml
│   ├── composition_root/ (1 files)
│   │   └── _composition_root_rules.toml
│   ├── designsystem/ (4 files)
│   │   ├── _designsystem_rules.toml
│   │   ├── components.toml
│   │   ├── icons.toml
│   │   └── theme.toml
│   ├── presentation/ (7 files)
│   │   ├── _presentation_layer_rules.toml
│   │   ├── components.toml
│   │   ├── constants.toml
│   │   ├── models.toml
│   │   ├── previews.toml
│   │   ├── screens.toml
│   │   └── viewmodels.toml
│   ├── relay/ (4 files)
│   │   ├── _relay_layer_rules.toml
│   │   ├── codec.toml
│   │   ├── contract.toml
│   │   └── store.toml
│   ├── resources/ (4 files)
│   │   ├── _resources_rules.toml
│   │   ├── assets.toml
│   │   ├── privacy_manifest.toml
│   │   └── strings.toml
│   └── testing/ (5 files)
│       ├── _testing_rules.toml
│       ├── architecture_tests.toml
│       ├── contract_tests.toml
│       ├── fixtures.toml
│       └── snapshots.toml
└── folder-structures/ (27 files)
    ├── common/ (1 files)
    │   └── common.toml
    ├── complications/ (1 files)
    │   └── complications.toml
    ├── composition_root/ (3 files)
    │   ├── app_shell.toml
    │   ├── app_target.toml
    │   └── widget_extension.toml
    ├── designsystem/ (3 files)
    │   ├── components.toml
    │   ├── icons.toml
    │   └── theme.toml
    ├── presentation/ (6 files)
    │   ├── components.toml
    │   ├── constants.toml
    │   ├── models.toml
    │   ├── previews.toml
    │   ├── screens.toml
    │   └── viewmodels.toml
    ├── relay/ (3 files)
    │   ├── codec.toml
    │   ├── contract.toml
    │   └── store.toml
    ├── resources/ (3 files)
    │   ├── assets.toml
    │   ├── privacy_manifest.toml
    │   └── strings.toml
    ├── testing/ (4 files)
    │   ├── architecture_tests.toml
    │   ├── contract_tests.toml
    │   ├── fixtures.toml
    │   └── snapshots.toml
    ├── build_logic.toml
    ├── dependency_owner.toml
    └── module_layout.toml
```
