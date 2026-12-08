# `wear-app/` — file structure

Generated from the tree on disk. **217 files**: folder-structures 31, design-rules 62, code-structures 37, comment-structures 86, compliance 1.

```text
wear-app/ (217 files)
├── code-structures/ (37 files)
│   └── kotlin/ (37 files)
│       ├── composition_root/ (10 files)
│       │   └── _template/ (10 files)
│       │       ├── app_state.toml
│       │       ├── application.toml
│       │       ├── convention_plugin.toml
│       │       ├── di_module.toml
│       │       ├── main_activity.toml
│       │       ├── module_build_script.toml
│       │       ├── nav_host.toml
│       │       ├── ongoing_service.toml
│       │       ├── snapshot_worker.toml
│       │       └── technical_adapter.toml
│       ├── core/ (10 files)
│       │   └── _template/ (10 files)
│       │       ├── common/ (2 files)
│       │       │   ├── dispatchers.toml
│       │       │   └── logging.toml
│       │       ├── data/ (1 files)
│       │       │   └── snapshot.toml
│       │       ├── designsystem/ (3 files)
│       │       │   ├── annotations.toml
│       │       │   ├── icons.toml
│       │       │   └── theme.toml
│       │       ├── preferences/ (1 files)
│       │       │   └── preferences.toml
│       │       └── testing/ (3 files)
│       │           ├── fakes.toml
│       │           ├── fixtures.toml
│       │           └── loan_summary.toml
│       ├── features/ (12 files)
│       │   └── _template/ (12 files)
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
│       │       └── resources/ (1 files)
│       │           └── resources.toml
│       ├── tests/ (4 files)
│       │   └── _template/ (4 files)
│       │       ├── architecture_test.toml
│       │       ├── ui_test.toml
│       │       ├── unit_test.toml
│       │       └── viewmodel_test.toml
│       └── tile/ (1 files)
│           └── _template/ (1 files)
│               └── tile.toml
├── comment-structures/ (86 files)
│   ├── composition_root/ (12 files)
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
│   │   ├── method.toml
│   │   └── service.toml
│   ├── core/ (33 files)
│   │   └── _template/ (33 files)
│   │       ├── common/ (10 files)
│   │       │   ├── dispatchers/ (4 files)
│   │       │   │   ├── class.toml
│   │       │   │   ├── enum.toml
│   │       │   │   ├── file.toml
│   │       │   │   └── inline-entry.toml
│   │       │   └── logging/ (6 files)
│   │       │       ├── enum.toml
│   │       │       ├── file.toml
│   │       │       ├── inline-constant.toml
│   │       │       ├── inline-entry.toml
│   │       │       ├── interface.toml
│   │       │       └── method.toml
│   │       ├── data/ (4 files)
│   │       │   └── snapshot/ (4 files)
│   │       │       ├── class.toml
│   │       │       ├── enum.toml
│   │       │       ├── file.toml
│   │       │       └── interface.toml
│   │       ├── designsystem/ (8 files)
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
│   │       ├── preferences/ (5 files)
│   │       │   └── preferences/ (5 files)
│   │       │       ├── class.toml
│   │       │       ├── enum.toml
│   │       │       ├── file.toml
│   │       │       ├── interface.toml
│   │       │       └── method.toml
│   │       └── testing/ (6 files)
│   │           ├── fakes/ (3 files)
│   │           │   ├── class.toml
│   │           │   ├── file.toml
│   │           │   └── method.toml
│   │           └── fixtures/ (3 files)
│   │               ├── class.toml
│   │               ├── file.toml
│   │               └── method.toml
│   ├── features/ (37 files)
│   │   └── _template/ (37 files)
│   │       ├── presentation/ (35 files)
│   │       │   ├── components/ (3 files)
│   │       │   │   ├── class.toml
│   │       │   │   ├── composable.toml
│   │       │   │   └── file.toml
│   │       │   ├── constants/ (3 files)
│   │       │   │   ├── class.toml
│   │       │   │   ├── file.toml
│   │       │   │   └── inline-constant.toml
│   │       │   ├── formatting/ (2 files)
│   │       │   │   ├── class.toml
│   │       │   │   └── file.toml
│   │       │   ├── mappers/ (3 files)
│   │       │   │   ├── class.toml
│   │       │   │   ├── file.toml
│   │       │   │   └── function.toml
│   │       │   ├── navigation/ (3 files)
│   │       │   │   ├── class.toml
│   │       │   │   ├── file.toml
│   │       │   │   └── function.toml
│   │       │   ├── previews/ (3 files)
│   │       │   │   ├── class.toml
│   │       │   │   ├── file.toml
│   │       │   │   └── function.toml
│   │       │   ├── screens/ (2 files)
│   │       │   │   ├── composable.toml
│   │       │   │   └── file.toml
│   │       │   ├── state/ (4 files)
│   │       │   │   ├── class.toml
│   │       │   │   ├── enum.toml
│   │       │   │   ├── file.toml
│   │       │   │   └── inline-entry.toml
│   │       │   ├── ui_models/ (4 files)
│   │       │   │   ├── class.toml
│   │       │   │   ├── enum.toml
│   │       │   │   ├── file.toml
│   │       │   │   └── inline-entry.toml
│   │       │   ├── validation/ (4 files)
│   │       │   │   ├── class.toml
│   │       │   │   ├── enum.toml
│   │       │   │   ├── file.toml
│   │       │   │   └── method.toml
│   │       │   └── viewmodels/ (4 files)
│   │       │       ├── class.toml
│   │       │       ├── file.toml
│   │       │       ├── inline-property.toml
│   │       │       └── method.toml
│   │       └── resources/ (2 files)
│   │           ├── file.toml
│   │           └── string-entry.toml
│   └── tile/ (4 files)
│       └── _template/ (4 files)
│           └── tile/ (4 files)
│               ├── class.toml
│               ├── file.toml
│               ├── function.toml
│               └── method.toml
├── compliance-test-prompts-for-llm-agent/ (1 files)
│   └── design-rules-compliance-prompts.md
├── design-rules/ (62 files)
│   ├── _cross_cutting/ (34 files)
│   │   ├── comment-conventions/ (2 files)
│   │   │   ├── formatting.toml
│   │   │   └── none-vs-na.toml
│   │   ├── dependencies/ (2 files)
│   │   │   ├── external-dependencies.toml
│   │   │   └── version-management.toml
│   │   ├── error-handling/ (2 files)
│   │   │   ├── error-messages.toml
│   │   │   └── error-propagation.toml
│   │   ├── naming/ (3 files)
│   │   │   ├── file-naming.toml
│   │   │   ├── resource-naming.toml
│   │   │   └── type-naming.toml
│   │   ├── organization/ (4 files)
│   │   │   ├── feature-vs-core.toml
│   │   │   ├── folder-structure-rules.toml
│   │   │   ├── gradle-conventions.toml
│   │   │   └── new-project-setup.toml
│   │   ├── patterns/ (5 files)
│   │   │   ├── compose-performance.toml
│   │   │   ├── dependency-injection.toml
│   │   │   ├── navigation-pattern.toml
│   │   │   ├── sdk-access.toml
│   │   │   └── unidirectional-data-flow.toml
│   │   ├── type-system/ (1 files)
│   │   │   └── sealed-hierarchies.toml
│   │   ├── validation/ (1 files)
│   │   │   └── input-validation.toml
│   │   ├── accessibility.toml
│   │   ├── auth.toml
│   │   ├── background-work.toml
│   │   ├── companion-datalayer.toml
│   │   ├── external-libraries.toml
│   │   ├── layer-dependencies.toml
│   │   ├── localization.toml
│   │   ├── no-inline-literals.toml
│   │   ├── performance.toml
│   │   ├── play-policy.toml
│   │   ├── primitive-wrapping.toml
│   │   ├── security-and-privacy.toml
│   │   ├── theming.toml
│   │   └── wear-surfaces.toml
│   ├── common/ (2 files)
│   │   ├── _common_rules.toml
│   │   └── logging.toml
│   ├── composition_root/ (1 files)
│   │   └── _composition_root_rules.toml
│   ├── data/ (2 files)
│   │   ├── _data_rules.toml
│   │   └── snapshot.toml
│   ├── designsystem/ (3 files)
│   │   ├── _designsystem_rules.toml
│   │   ├── icons.toml
│   │   └── theme.toml
│   ├── preferences/ (2 files)
│   │   ├── _preferences_rules.toml
│   │   └── preferences.toml
│   ├── presentation/ (10 files)
│   │   ├── _presentation_layer_rules.toml
│   │   ├── components.toml
│   │   ├── formatting.toml
│   │   ├── mappers.toml
│   │   ├── navigation.toml
│   │   ├── screens.toml
│   │   ├── state.toml
│   │   ├── ui_models.toml
│   │   ├── validation.toml
│   │   └── viewmodels.toml
│   ├── resources/ (1 files)
│   │   └── _resources_rules.toml
│   ├── testing/ (5 files)
│   │   ├── _testing_rules.toml
│   │   ├── fakes_and_fixtures.toml
│   │   ├── jvm_tests.toml
│   │   ├── screenshot_tile_and_instrumented_tests.toml
│   │   └── viewmodel_and_ui_tests.toml
│   └── tile/ (2 files)
│       ├── _tile_rules.toml
│       └── tile.toml
└── folder-structures/ (31 files)
    ├── common/ (2 files)
    │   ├── dispatchers.toml
    │   └── logging.toml
    ├── composition_root/ (1 files)
    │   └── app.toml
    ├── data/ (1 files)
    │   └── snapshot.toml
    ├── designsystem/ (3 files)
    │   ├── annotations.toml
    │   ├── icons.toml
    │   └── theme.toml
    ├── preferences/ (1 files)
    │   └── preferences.toml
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
    ├── resources/ (1 files)
    │   └── strings.toml
    ├── testing/ (7 files)
    │   ├── architecture_tests.toml
    │   ├── fakes.toml
    │   ├── fixtures.toml
    │   ├── instrumented_tests.toml
    │   ├── ui_tests.toml
    │   ├── unit_tests.toml
    │   └── viewmodel_tests.toml
    ├── tile/ (1 files)
    │   └── tile.toml
    ├── build_logic.toml
    ├── dependency_owner.toml
    └── module_layout.toml
```
