# `kotlin-app/` — file structure

Generated from the tree on disk. **254 files**: folder-structures 34, design-rules 76, code-structures 42, comment-structures 101, compliance 1.

```text
kotlin-app/ (254 files)
├── code-structures/ (42 files)
│   └── kotlin/ (42 files)
│       ├── composition_root/ (12 files)
│       │   └── _template/ (12 files)
│       │       ├── app_composable.toml
│       │       ├── app_state.toml
│       │       ├── application.toml
│       │       ├── baseline_profile.toml
│       │       ├── convention_plugin.toml
│       │       ├── di_module.toml
│       │       ├── intent_routing.toml
│       │       ├── main_activity.toml
│       │       ├── manifest_and_themes.toml
│       │       ├── module_build_script.toml
│       │       ├── nav_host.toml
│       │       └── technical_adapter.toml
│       ├── core/ (13 files)
│       │   └── _template/ (13 files)
│       │       ├── common/ (2 files)
│       │       │   ├── dispatchers.toml
│       │       │   └── logging.toml
│       │       ├── designsystem/ (3 files)
│       │       │   ├── annotations.toml
│       │       │   ├── icons.toml
│       │       │   └── theme.toml
│       │       ├── preferences/ (4 files)
│       │       │   ├── constants.toml
│       │       │   ├── contracts.toml
│       │       │   ├── datastore.toml
│       │       │   └── di.toml
│       │       ├── testing/ (3 files)
│       │       │   ├── fakes.toml
│       │       │   ├── fixtures.toml
│       │       │   └── rules.toml
│       │       └── ui/ (1 files)
│       │           └── components.toml
│       ├── features/ (13 files)
│       │   └── _template/ (13 files)
│       │       ├── presentation/ (11 files)
│       │       │   ├── components.toml
│       │       │   ├── constants.toml
│       │       │   ├── formatting.toml
│       │       │   ├── mappers.toml
│       │       │   ├── navigation.toml
│       │       │   ├── previews.toml
│       │       │   ├── screens.toml
│       │       │   ├── state.toml
│       │       │   ├── ui_models.toml
│       │       │   ├── validation.toml
│       │       │   └── viewmodels.toml
│       │       └── resources/ (2 files)
│       │           ├── drawables.toml
│       │           └── strings.toml
│       └── tests/ (4 files)
│           └── _template/ (4 files)
│               ├── architecture_test.toml
│               ├── ui_test.toml
│               ├── unit_test.toml
│               └── viewmodel_test.toml
├── comment-structures/ (101 files)
│   ├── composition_root/ (11 files)
│   │   ├── class.toml
│   │   ├── companion.toml
│   │   ├── composable.toml
│   │   ├── enum.toml
│   │   ├── file.toml
│   │   ├── function.toml
│   │   ├── inline-constant.toml
│   │   ├── inline-entry.toml
│   │   ├── inline-property.toml
│   │   ├── interface.toml
│   │   └── method.toml
│   ├── core/ (48 files)
│   │   └── _template/ (48 files)
│   │       ├── common/ (12 files)
│   │       │   ├── dispatchers/ (4 files)
│   │       │   │   ├── class.toml
│   │       │   │   ├── enum.toml
│   │       │   │   ├── file.toml
│   │       │   │   └── inline-entry.toml
│   │       │   └── logging/ (8 files)
│   │       │       ├── class.toml
│   │       │       ├── enum.toml
│   │       │       ├── file.toml
│   │       │       ├── inline-constant.toml
│   │       │       ├── inline-entry.toml
│   │       │       ├── inline-property.toml
│   │       │       ├── interface.toml
│   │       │       └── method.toml
│   │       ├── designsystem/ (10 files)
│   │       │   ├── annotations/ (2 files)
│   │       │   │   ├── class.toml
│   │       │   │   └── file.toml
│   │       │   ├── icons/ (3 files)
│   │       │   │   ├── class.toml
│   │       │   │   ├── file.toml
│   │       │   │   └── inline-property.toml
│   │       │   └── theme/ (5 files)
│   │       │       ├── class.toml
│   │       │       ├── composable.toml
│   │       │       ├── file.toml
│   │       │       ├── inline-constant.toml
│   │       │       └── inline-property.toml
│   │       ├── preferences/ (16 files)
│   │       │   ├── constants/ (3 files)
│   │       │   │   ├── class.toml
│   │       │   │   ├── file.toml
│   │       │   │   └── inline-constant.toml
│   │       │   ├── contracts/ (7 files)
│   │       │   │   ├── class.toml
│   │       │   │   ├── enum.toml
│   │       │   │   ├── file.toml
│   │       │   │   ├── inline-entry.toml
│   │       │   │   ├── inline-property.toml
│   │       │   │   ├── interface.toml
│   │       │   │   └── method.toml
│   │       │   ├── datastore/ (3 files)
│   │       │   │   ├── class.toml
│   │       │   │   ├── file.toml
│   │       │   │   └── inline-property.toml
│   │       │   └── di/ (3 files)
│   │       │       ├── class.toml
│   │       │       ├── file.toml
│   │       │       └── method.toml
│   │       └── testing/ (10 files)
│   │           ├── fakes/ (4 files)
│   │           │   ├── class.toml
│   │           │   ├── file.toml
│   │           │   ├── inline-property.toml
│   │           │   └── method.toml
│   │           ├── fixtures/ (3 files)
│   │           │   ├── class.toml
│   │           │   ├── file.toml
│   │           │   └── method.toml
│   │           └── rules/ (3 files)
│   │               ├── class.toml
│   │               ├── file.toml
│   │               └── method.toml
│   └── features/ (42 files)
│       └── _template/ (42 files)
│           ├── presentation/ (39 files)
│           │   ├── components/ (3 files)
│           │   │   ├── class.toml
│           │   │   ├── composable.toml
│           │   │   └── file.toml
│           │   ├── constants/ (3 files)
│           │   │   ├── class.toml
│           │   │   ├── file.toml
│           │   │   └── inline-constant.toml
│           │   ├── formatting/ (3 files)
│           │   │   ├── class.toml
│           │   │   ├── file.toml
│           │   │   └── method.toml
│           │   ├── mappers/ (4 files)
│           │   │   ├── class.toml
│           │   │   ├── file.toml
│           │   │   ├── function.toml
│           │   │   └── method.toml
│           │   ├── navigation/ (4 files)
│           │   │   ├── class.toml
│           │   │   ├── file.toml
│           │   │   ├── function.toml
│           │   │   └── inline-property.toml
│           │   ├── previews/ (1 files)
│           │   │   └── file.toml
│           │   ├── screens/ (2 files)
│           │   │   ├── composable.toml
│           │   │   └── file.toml
│           │   ├── state/ (5 files)
│           │   │   ├── class.toml
│           │   │   ├── enum.toml
│           │   │   ├── file.toml
│           │   │   ├── inline-entry.toml
│           │   │   └── inline-property.toml
│           │   ├── ui_models/ (5 files)
│           │   │   ├── class.toml
│           │   │   ├── enum.toml
│           │   │   ├── file.toml
│           │   │   ├── inline-entry.toml
│           │   │   └── inline-property.toml
│           │   ├── validation/ (5 files)
│           │   │   ├── class.toml
│           │   │   ├── enum.toml
│           │   │   ├── file.toml
│           │   │   ├── inline-entry.toml
│           │   │   └── method.toml
│           │   └── viewmodels/ (4 files)
│           │       ├── class.toml
│           │       ├── file.toml
│           │       ├── inline-property.toml
│           │       └── method.toml
│           └── resources/ (3 files)
│               ├── drawables/ (1 files)
│               │   └── file.toml
│               └── strings/ (2 files)
│                   ├── file.toml
│                   └── string-entry.toml
├── compliance-test-prompts-for-llm-agent/ (1 files)
│   └── design-rules-compliance-prompts.md
├── design-rules/ (76 files)
│   ├── _cross_cutting/ (39 files)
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
│   │   ├── organization/ (5 files)
│   │   │   ├── feature-vs-core.toml
│   │   │   ├── folder-structure-rules.toml
│   │   │   ├── gradle-conventions.toml
│   │   │   ├── module-communication.toml
│   │   │   └── new-project-setup.toml
│   │   ├── patterns/ (7 files)
│   │   │   ├── async-patterns.toml
│   │   │   ├── compose-performance.toml
│   │   │   ├── dependency-injection.toml
│   │   │   ├── navigation-pattern.toml
│   │   │   ├── sdk-access.toml
│   │   │   ├── state-hoisting.toml
│   │   │   └── unidirectional-data-flow.toml
│   │   ├── type-system/ (1 files)
│   │   │   └── sealed-hierarchies.toml
│   │   ├── validation/ (1 files)
│   │   │   └── input-validation.toml
│   │   ├── accessibility.toml
│   │   ├── constants-placement.toml
│   │   ├── external-libraries.toml
│   │   ├── layer-dependencies.toml
│   │   ├── localization.toml
│   │   ├── no-inline-literals.toml
│   │   ├── performance.toml
│   │   ├── play-policy.toml
│   │   ├── primitive-wrapping.toml
│   │   ├── security-and-privacy.toml
│   │   ├── separation-of-concerns.toml
│   │   └── theming.toml
│   ├── common/ (3 files)
│   │   ├── _common_rules.toml
│   │   ├── dispatchers.toml
│   │   └── logging.toml
│   ├── composition_root/ (1 files)
│   │   └── _composition_root_rules.toml
│   ├── designsystem/ (4 files)
│   │   ├── _designsystem_rules.toml
│   │   ├── annotations.toml
│   │   ├── icons.toml
│   │   └── theme.toml
│   ├── preferences/ (5 files)
│   │   ├── _preferences_rules.toml
│   │   ├── constants.toml
│   │   ├── contracts.toml
│   │   ├── datastore.toml
│   │   └── di.toml
│   ├── presentation/ (12 files)
│   │   ├── _presentation_layer_rules.toml
│   │   ├── components.toml
│   │   ├── constants.toml
│   │   ├── formatting.toml
│   │   ├── mappers.toml
│   │   ├── navigation.toml
│   │   ├── previews.toml
│   │   ├── screens.toml
│   │   ├── state.toml
│   │   ├── ui_models.toml
│   │   ├── validation.toml
│   │   └── viewmodels.toml
│   ├── resources/ (3 files)
│   │   ├── _resources_rules.toml
│   │   ├── drawables.toml
│   │   └── strings.toml
│   └── testing/ (9 files)
│       ├── _testing_rules.toml
│       ├── architecture_tests.toml
│       ├── fakes.toml
│       ├── fixtures.toml
│       ├── rules.toml
│       ├── screenshot_tests.toml
│       ├── ui_tests.toml
│       ├── unit_tests.toml
│       └── viewmodel_tests.toml
└── folder-structures/ (34 files)
    ├── common/ (2 files)
    │   ├── dispatchers.toml
    │   └── logging.toml
    ├── composition_root/ (2 files)
    │   ├── app.toml
    │   └── baselineprofile.toml
    ├── designsystem/ (3 files)
    │   ├── annotations.toml
    │   ├── icons.toml
    │   └── theme.toml
    ├── preferences/ (4 files)
    │   ├── constants.toml
    │   ├── contracts.toml
    │   ├── datastore.toml
    │   └── di.toml
    ├── presentation/ (11 files)
    │   ├── components.toml
    │   ├── constants.toml
    │   ├── formatting.toml
    │   ├── mappers.toml
    │   ├── navigation.toml
    │   ├── previews.toml
    │   ├── screens.toml
    │   ├── state.toml
    │   ├── ui_models.toml
    │   ├── validation.toml
    │   └── viewmodels.toml
    ├── resources/ (2 files)
    │   ├── drawables.toml
    │   └── strings.toml
    ├── testing/ (7 files)
    │   ├── architecture_tests.toml
    │   ├── fakes.toml
    │   ├── fixtures.toml
    │   ├── rules.toml
    │   ├── ui_tests.toml
    │   ├── unit_tests.toml
    │   └── viewmodel_tests.toml
    ├── build_logic.toml
    ├── dependency_owner.toml
    └── module_layout.toml
```
