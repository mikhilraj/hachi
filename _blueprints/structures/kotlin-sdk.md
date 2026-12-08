# `kotlin-sdk/` — file structure

Generated from the tree on disk. **493 files**: folder-structures 34, design-rules 87, code-structures 81, comment-structures 290, compliance 1.

```text
kotlin-sdk/ (493 files)
├── code-structures/ (81 files)
│   └── kotlin/ (81 files)
│       ├── build/ (4 files)
│       │   ├── catalog_fragment.toml
│       │   ├── convention_plugins.toml
│       │   ├── gradle_build_file.toml
│       │   └── settings_includes.toml
│       ├── composition_root/ (9 files)
│       │   ├── bootstrap.toml
│       │   ├── concern_wiring.toml
│       │   ├── entry_object.toml
│       │   ├── graph.toml
│       │   ├── module_wiring.toml
│       │   ├── phase.toml
│       │   ├── public_constants.toml
│       │   ├── sink.toml
│       │   └── surface_gate.toml
│       ├── modules/ (32 files)
│       │   └── _template/ (32 files)
│       │       ├── api/ (5 files)
│       │       │   ├── constants.toml
│       │       │   ├── errors.toml
│       │       │   ├── models.toml
│       │       │   ├── params.toml
│       │       │   └── surface.toml
│       │       ├── application/ (9 files)
│       │       │   ├── messages/ (2 files)
│       │       │   │   ├── commands.toml
│       │       │   │   └── queries.toml
│       │       │   ├── orchestration/ (2 files)
│       │       │   │   ├── handlers.toml
│       │       │   │   └── services.toml
│       │       │   ├── transformation/ (2 files)
│       │       │   │   ├── mappers.toml
│       │       │   │   └── validators.toml
│       │       │   ├── constants.toml
│       │       │   ├── dtos.toml
│       │       │   └── errors.toml
│       │       ├── domain/ (12 files)
│       │       │   ├── interfaces/ (2 files)
│       │       │   │   ├── business_contracts.toml
│       │       │   │   └── technical_contracts.toml
│       │       │   ├── models/ (5 files)
│       │       │   │   ├── types/ (4 files)
│       │       │   │   │   ├── enums.toml
│       │       │   │   │   ├── identifiers.toml
│       │       │   │   │   ├── primitives.toml
│       │       │   │   │   └── results.toml
│       │       │   │   └── value_objects.toml
│       │       │   ├── annotations.toml
│       │       │   ├── constants.toml
│       │       │   ├── errors.toml
│       │       │   ├── events.toml
│       │       │   └── specifications.toml
│       │       └── infrastructure/ (6 files)
│       │           ├── models/ (1 files)
│       │           │   └── config.toml
│       │           ├── services/ (1 files)
│       │           │   └── factories.toml
│       │           ├── adapters.toml
│       │           ├── components.toml
│       │           ├── constants.toml
│       │           └── resources.toml
│       ├── shared/ (35 files)
│       │   └── _template/ (35 files)
│       │       ├── api/ (5 files)
│       │       │   ├── constants.toml
│       │       │   ├── errors.toml
│       │       │   ├── models.toml
│       │       │   ├── params.toml
│       │       │   └── surface.toml
│       │       ├── application/ (9 files)
│       │       │   ├── messages/ (2 files)
│       │       │   │   ├── commands.toml
│       │       │   │   └── queries.toml
│       │       │   ├── orchestration/ (2 files)
│       │       │   │   ├── handlers.toml
│       │       │   │   └── services.toml
│       │       │   ├── transformation/ (2 files)
│       │       │   │   ├── mappers.toml
│       │       │   │   └── validators.toml
│       │       │   ├── constants.toml
│       │       │   ├── dtos.toml
│       │       │   └── errors.toml
│       │       ├── dependency_owner/ (3 files)
│       │       │   ├── capability_owner.toml
│       │       │   ├── facade_owner.toml
│       │       │   └── library_owner.toml
│       │       ├── domain/ (12 files)
│       │       │   ├── interfaces/ (2 files)
│       │       │   │   ├── business_contracts.toml
│       │       │   │   └── technical_contracts.toml
│       │       │   ├── models/ (5 files)
│       │       │   │   ├── types/ (4 files)
│       │       │   │   │   ├── enums.toml
│       │       │   │   │   ├── identifiers.toml
│       │       │   │   │   ├── primitives.toml
│       │       │   │   │   └── results.toml
│       │       │   │   └── value_objects.toml
│       │       │   ├── annotations.toml
│       │       │   ├── constants.toml
│       │       │   ├── errors.toml
│       │       │   ├── events.toml
│       │       │   └── specifications.toml
│       │       └── infrastructure/ (6 files)
│       │           ├── models/ (1 files)
│       │           │   └── config.toml
│       │           ├── services/ (1 files)
│       │           │   └── factories.toml
│       │           ├── adapters.toml
│       │           ├── components.toml
│       │           ├── constants.toml
│       │           └── resources.toml
│       └── testing/ (1 files)
│           └── fakes.toml
├── comment-structures/ (290 files)
│   ├── composition_root/ (10 files)
│   │   ├── class.toml
│   │   ├── companion.toml
│   │   ├── enum.toml
│   │   ├── file.toml
│   │   ├── function.toml
│   │   ├── inline-constant.toml
│   │   ├── inline-entry.toml
│   │   ├── inline-property.toml
│   │   ├── interface.toml
│   │   └── method.toml
│   ├── modules/ (140 files)
│   │   └── _template/ (140 files)
│   │       ├── api/ (26 files)
│   │       │   ├── constants/ (3 files)
│   │       │   │   ├── class.toml
│   │       │   │   ├── file.toml
│   │       │   │   └── inline-constant.toml
│   │       │   ├── errors/ (7 files)
│   │       │   │   ├── companion.toml
│   │       │   │   ├── enum.toml
│   │       │   │   ├── file.toml
│   │       │   │   ├── function.toml
│   │       │   │   ├── inline-entry.toml
│   │       │   │   ├── inline-property.toml
│   │       │   │   └── method.toml
│   │       │   ├── models/ (6 files)
│   │       │   │   ├── class.toml
│   │       │   │   ├── companion.toml
│   │       │   │   ├── enum.toml
│   │       │   │   ├── file.toml
│   │       │   │   ├── inline-entry.toml
│   │       │   │   └── inline-property.toml
│   │       │   ├── params/ (5 files)
│   │       │   │   ├── class.toml
│   │       │   │   ├── companion.toml
│   │       │   │   ├── file.toml
│   │       │   │   ├── inline-property.toml
│   │       │   │   └── method.toml
│   │       │   └── surface/ (5 files)
│   │       │       ├── class.toml
│   │       │       ├── file.toml
│   │       │       ├── inline-property.toml
│   │       │       ├── interface.toml
│   │       │       └── method.toml
│   │       ├── application/ (37 files)
│   │       │   ├── constants/ (3 files)
│   │       │   │   ├── class.toml
│   │       │   │   ├── file.toml
│   │       │   │   └── inline-constant.toml
│   │       │   ├── dtos/ (3 files)
│   │       │   │   ├── class.toml
│   │       │   │   ├── file.toml
│   │       │   │   └── inline-property.toml
│   │       │   ├── errors/ (6 files)
│   │       │   │   ├── companion.toml
│   │       │   │   ├── enum.toml
│   │       │   │   ├── file.toml
│   │       │   │   ├── function.toml
│   │       │   │   ├── inline-entry.toml
│   │       │   │   └── method.toml
│   │       │   ├── messages/ (7 files)
│   │       │   │   ├── commands/ (4 files)
│   │       │   │   │   ├── class.toml
│   │       │   │   │   ├── file.toml
│   │       │   │   │   ├── inline-property.toml
│   │       │   │   │   └── method.toml
│   │       │   │   └── queries/ (3 files)
│   │       │   │       ├── class.toml
│   │       │   │       ├── file.toml
│   │       │   │       └── inline-property.toml
│   │       │   ├── orchestration/ (9 files)
│   │       │   │   ├── handlers/ (4 files)
│   │       │   │   │   ├── class.toml
│   │       │   │   │   ├── file.toml
│   │       │   │   │   ├── inline-property.toml
│   │       │   │   │   └── method.toml
│   │       │   │   └── services/ (5 files)
│   │       │   │       ├── class.toml
│   │       │   │       ├── companion.toml
│   │       │   │       ├── file.toml
│   │       │   │       ├── inline-property.toml
│   │       │   │       └── method.toml
│   │       │   └── transformation/ (9 files)
│   │       │       ├── mappers/ (4 files)
│   │       │       │   ├── class.toml
│   │       │       │   ├── file.toml
│   │       │       │   ├── function.toml
│   │       │       │   └── method.toml
│   │       │       └── validators/ (5 files)
│   │       │           ├── class.toml
│   │       │           ├── companion.toml
│   │       │           ├── file.toml
│   │       │           ├── inline-constant.toml
│   │       │           └── method.toml
│   │       ├── domain/ (53 files)
│   │       │   ├── annotations/ (2 files)
│   │       │   │   ├── class.toml
│   │       │   │   └── file.toml
│   │       │   ├── constants/ (3 files)
│   │       │   │   ├── class.toml
│   │       │   │   ├── file.toml
│   │       │   │   └── inline-constant.toml
│   │       │   ├── errors/ (6 files)
│   │       │   │   ├── companion.toml
│   │       │   │   ├── enum.toml
│   │       │   │   ├── file.toml
│   │       │   │   ├── function.toml
│   │       │   │   ├── inline-entry.toml
│   │       │   │   └── method.toml
│   │       │   ├── events/ (4 files)
│   │       │   │   ├── class.toml
│   │       │   │   ├── file.toml
│   │       │   │   ├── function.toml
│   │       │   │   └── inline-property.toml
│   │       │   ├── interfaces/ (6 files)
│   │       │   │   ├── business_contracts/ (3 files)
│   │       │   │   │   ├── file.toml
│   │       │   │   │   ├── interface.toml
│   │       │   │   │   └── method.toml
│   │       │   │   └── technical_contracts/ (3 files)
│   │       │   │       ├── file.toml
│   │       │   │       ├── interface.toml
│   │       │   │       └── method.toml
│   │       │   ├── models/ (28 files)
│   │       │   │   ├── types/ (22 files)
│   │       │   │   │   ├── enums/ (5 files)
│   │       │   │   │   │   ├── companion.toml
│   │       │   │   │   │   ├── enum.toml
│   │       │   │   │   │   ├── file.toml
│   │       │   │   │   │   ├── inline-entry.toml
│   │       │   │   │   │   └── method.toml
│   │       │   │   │   ├── identifiers/ (5 files)
│   │       │   │   │   │   ├── class.toml
│   │       │   │   │   │   ├── companion.toml
│   │       │   │   │   │   ├── file.toml
│   │       │   │   │   │   ├── inline-property.toml
│   │       │   │   │   │   └── method.toml
│   │       │   │   │   ├── primitives/ (6 files)
│   │       │   │   │   │   ├── class.toml
│   │       │   │   │   │   ├── companion.toml
│   │       │   │   │   │   ├── file.toml
│   │       │   │   │   │   ├── function.toml
│   │       │   │   │   │   ├── inline-property.toml
│   │       │   │   │   │   └── method.toml
│   │       │   │   │   └── results/ (6 files)
│   │       │   │   │       ├── enum.toml
│   │       │   │   │       ├── file.toml
│   │       │   │   │       ├── function.toml
│   │       │   │   │       ├── inline-entry.toml
│   │       │   │   │       ├── inline-property.toml
│   │       │   │   │       └── method.toml
│   │       │   │   └── value_objects/ (6 files)
│   │       │   │       ├── class.toml
│   │       │   │       ├── companion.toml
│   │       │   │       ├── file.toml
│   │       │   │       ├── function.toml
│   │       │   │       ├── inline-property.toml
│   │       │   │       └── method.toml
│   │       │   └── specifications/ (4 files)
│   │       │       ├── class.toml
│   │       │       ├── file.toml
│   │       │       ├── inline-property.toml
│   │       │       └── method.toml
│   │       └── infrastructure/ (24 files)
│   │           ├── adapters/ (5 files)
│   │           │   ├── class.toml
│   │           │   ├── companion.toml
│   │           │   ├── file.toml
│   │           │   ├── inline-property.toml
│   │           │   └── method.toml
│   │           ├── components/ (5 files)
│   │           │   ├── class.toml
│   │           │   ├── companion.toml
│   │           │   ├── file.toml
│   │           │   ├── inline-property.toml
│   │           │   └── method.toml
│   │           ├── constants/ (3 files)
│   │           │   ├── class.toml
│   │           │   ├── file.toml
│   │           │   └── inline-constant.toml
│   │           ├── models/ (5 files)
│   │           │   └── config/ (5 files)
│   │           │       ├── class.toml
│   │           │       ├── companion.toml
│   │           │       ├── file.toml
│   │           │       ├── inline-property.toml
│   │           │       └── method.toml
│   │           ├── resources/ (2 files)
│   │           │   ├── file.toml
│   │           │   └── string-entry.toml
│   │           └── services/ (4 files)
│   │               └── factories/ (4 files)
│   │                   ├── class.toml
│   │                   ├── file.toml
│   │                   ├── inline-property.toml
│   │                   └── method.toml
│   └── shared/ (140 files)
│       └── _template/ (140 files)
│           ├── api/ (26 files)
│           │   ├── constants/ (3 files)
│           │   │   ├── class.toml
│           │   │   ├── file.toml
│           │   │   └── inline-constant.toml
│           │   ├── errors/ (7 files)
│           │   │   ├── companion.toml
│           │   │   ├── enum.toml
│           │   │   ├── file.toml
│           │   │   ├── function.toml
│           │   │   ├── inline-entry.toml
│           │   │   ├── inline-property.toml
│           │   │   └── method.toml
│           │   ├── models/ (6 files)
│           │   │   ├── class.toml
│           │   │   ├── companion.toml
│           │   │   ├── enum.toml
│           │   │   ├── file.toml
│           │   │   ├── inline-entry.toml
│           │   │   └── inline-property.toml
│           │   ├── params/ (5 files)
│           │   │   ├── class.toml
│           │   │   ├── companion.toml
│           │   │   ├── file.toml
│           │   │   ├── inline-property.toml
│           │   │   └── method.toml
│           │   └── surface/ (5 files)
│           │       ├── class.toml
│           │       ├── file.toml
│           │       ├── inline-property.toml
│           │       ├── interface.toml
│           │       └── method.toml
│           ├── application/ (37 files)
│           │   ├── constants/ (3 files)
│           │   │   ├── class.toml
│           │   │   ├── file.toml
│           │   │   └── inline-constant.toml
│           │   ├── dtos/ (3 files)
│           │   │   ├── class.toml
│           │   │   ├── file.toml
│           │   │   └── inline-property.toml
│           │   ├── errors/ (6 files)
│           │   │   ├── companion.toml
│           │   │   ├── enum.toml
│           │   │   ├── file.toml
│           │   │   ├── function.toml
│           │   │   ├── inline-entry.toml
│           │   │   └── method.toml
│           │   ├── messages/ (7 files)
│           │   │   ├── commands/ (4 files)
│           │   │   │   ├── class.toml
│           │   │   │   ├── file.toml
│           │   │   │   ├── inline-property.toml
│           │   │   │   └── method.toml
│           │   │   └── queries/ (3 files)
│           │   │       ├── class.toml
│           │   │       ├── file.toml
│           │   │       └── inline-property.toml
│           │   ├── orchestration/ (9 files)
│           │   │   ├── handlers/ (4 files)
│           │   │   │   ├── class.toml
│           │   │   │   ├── file.toml
│           │   │   │   ├── inline-property.toml
│           │   │   │   └── method.toml
│           │   │   └── services/ (5 files)
│           │   │       ├── class.toml
│           │   │       ├── companion.toml
│           │   │       ├── file.toml
│           │   │       ├── inline-property.toml
│           │   │       └── method.toml
│           │   └── transformation/ (9 files)
│           │       ├── mappers/ (4 files)
│           │       │   ├── class.toml
│           │       │   ├── file.toml
│           │       │   ├── function.toml
│           │       │   └── method.toml
│           │       └── validators/ (5 files)
│           │           ├── class.toml
│           │           ├── companion.toml
│           │           ├── file.toml
│           │           ├── inline-constant.toml
│           │           └── method.toml
│           ├── domain/ (53 files)
│           │   ├── annotations/ (2 files)
│           │   │   ├── class.toml
│           │   │   └── file.toml
│           │   ├── constants/ (3 files)
│           │   │   ├── class.toml
│           │   │   ├── file.toml
│           │   │   └── inline-constant.toml
│           │   ├── errors/ (6 files)
│           │   │   ├── companion.toml
│           │   │   ├── enum.toml
│           │   │   ├── file.toml
│           │   │   ├── function.toml
│           │   │   ├── inline-entry.toml
│           │   │   └── method.toml
│           │   ├── events/ (4 files)
│           │   │   ├── class.toml
│           │   │   ├── file.toml
│           │   │   ├── function.toml
│           │   │   └── inline-property.toml
│           │   ├── interfaces/ (6 files)
│           │   │   ├── business_contracts/ (3 files)
│           │   │   │   ├── file.toml
│           │   │   │   ├── interface.toml
│           │   │   │   └── method.toml
│           │   │   └── technical_contracts/ (3 files)
│           │   │       ├── file.toml
│           │   │       ├── interface.toml
│           │   │       └── method.toml
│           │   ├── models/ (28 files)
│           │   │   ├── types/ (22 files)
│           │   │   │   ├── enums/ (5 files)
│           │   │   │   │   ├── companion.toml
│           │   │   │   │   ├── enum.toml
│           │   │   │   │   ├── file.toml
│           │   │   │   │   ├── inline-entry.toml
│           │   │   │   │   └── method.toml
│           │   │   │   ├── identifiers/ (5 files)
│           │   │   │   │   ├── class.toml
│           │   │   │   │   ├── companion.toml
│           │   │   │   │   ├── file.toml
│           │   │   │   │   ├── inline-property.toml
│           │   │   │   │   └── method.toml
│           │   │   │   ├── primitives/ (6 files)
│           │   │   │   │   ├── class.toml
│           │   │   │   │   ├── companion.toml
│           │   │   │   │   ├── file.toml
│           │   │   │   │   ├── function.toml
│           │   │   │   │   ├── inline-property.toml
│           │   │   │   │   └── method.toml
│           │   │   │   └── results/ (6 files)
│           │   │   │       ├── enum.toml
│           │   │   │       ├── file.toml
│           │   │   │       ├── function.toml
│           │   │   │       ├── inline-entry.toml
│           │   │   │       ├── inline-property.toml
│           │   │   │       └── method.toml
│           │   │   └── value_objects/ (6 files)
│           │   │       ├── class.toml
│           │   │       ├── companion.toml
│           │   │       ├── file.toml
│           │   │       ├── function.toml
│           │   │       ├── inline-property.toml
│           │   │       └── method.toml
│           │   └── specifications/ (4 files)
│           │       ├── class.toml
│           │       ├── file.toml
│           │       ├── inline-property.toml
│           │       └── method.toml
│           └── infrastructure/ (24 files)
│               ├── adapters/ (5 files)
│               │   ├── class.toml
│               │   ├── companion.toml
│               │   ├── file.toml
│               │   ├── inline-property.toml
│               │   └── method.toml
│               ├── components/ (5 files)
│               │   ├── class.toml
│               │   ├── companion.toml
│               │   ├── file.toml
│               │   ├── inline-property.toml
│               │   └── method.toml
│               ├── constants/ (3 files)
│               │   ├── class.toml
│               │   ├── file.toml
│               │   └── inline-constant.toml
│               ├── models/ (5 files)
│               │   └── config/ (5 files)
│               │       ├── class.toml
│               │       ├── companion.toml
│               │       ├── file.toml
│               │       ├── inline-property.toml
│               │       └── method.toml
│               ├── resources/ (2 files)
│               │   ├── file.toml
│               │   └── string-entry.toml
│               └── services/ (4 files)
│                   └── factories/ (4 files)
│                       ├── class.toml
│                       ├── file.toml
│                       ├── inline-property.toml
│                       └── method.toml
├── compliance-test-prompts-for-llm-agent/ (1 files)
│   └── design-rules-compliance-prompts.md
├── design-rules/ (87 files)
│   ├── _cross_cutting/ (52 files)
│   │   ├── android/ (6 files)
│   │   │   ├── context-and-lifecycle.toml
│   │   │   ├── min-sdk-and-api-levels.toml
│   │   │   ├── performance-budgets.toml
│   │   │   ├── permissions-and-consent.toml
│   │   │   ├── play-policy.toml
│   │   │   └── services.toml
│   │   ├── api-stability/ (3 files)
│   │   │   ├── api-evolution.toml
│   │   │   ├── binary-compatibility.toml
│   │   │   └── explicit-api.toml
│   │   ├── build/ (3 files)
│   │   │   ├── gradle-modules.toml
│   │   │   ├── publishing.toml
│   │   │   └── r8-consumer-rules.toml
│   │   ├── comment-conventions/ (5 files)
│   │   │   ├── date-format.toml
│   │   │   ├── formatting.toml
│   │   │   ├── inline-comments.toml
│   │   │   ├── none-vs-na.toml
│   │   │   └── prefixes.toml
│   │   ├── concurrency/ (3 files)
│   │   │   ├── flows.toml
│   │   │   ├── structured-concurrency.toml
│   │   │   └── threading.toml
│   │   ├── dependencies/ (3 files)
│   │   │   ├── external-dependencies.toml
│   │   │   ├── external-dependency-wrapping.toml
│   │   │   └── version-management.toml
│   │   ├── error-handling/ (3 files)
│   │   │   ├── application-errors.toml
│   │   │   ├── domain-errors.toml
│   │   │   └── error-propagation.toml
│   │   ├── ffi/ (2 files)
│   │   │   ├── native-libraries.toml
│   │   │   └── uniffi-bridge.toml
│   │   ├── naming/ (3 files)
│   │   │   ├── file-naming.toml
│   │   │   ├── function-naming.toml
│   │   │   └── type-naming.toml
│   │   ├── observability/ (1 files)
│   │   │   └── logging-and-correlation.toml
│   │   ├── organization/ (4 files)
│   │   │   ├── folder-structure-rules.toml
│   │   │   ├── module-communication.toml
│   │   │   ├── new-project-setup.toml
│   │   │   └── shared-vs-modules.toml
│   │   ├── patterns/ (1 files)
│   │   │   └── strategy-pattern.toml
│   │   ├── security/ (3 files)
│   │   │   ├── model-opacity-and-single-client-path.toml
│   │   │   ├── secrets-and-keystore.toml
│   │   │   └── text-entry-guard.toml
│   │   ├── testing/ (1 files)
│   │   │   └── testing-strategy.toml
│   │   ├── type-system/ (2 files)
│   │   │   ├── sealed-hierarchies.toml
│   │   │   └── value-classes.toml
│   │   ├── validation/ (3 files)
│   │   │   ├── business-validation.toml
│   │   │   ├── constraint-validation.toml
│   │   │   └── input-validation.toml
│   │   ├── constants-placement.toml
│   │   ├── external-libraries.toml
│   │   ├── layer-dependencies.toml
│   │   ├── no-inline-literals.toml
│   │   ├── primitive-wrapping.toml
│   │   └── separation-of-concerns.toml
│   ├── api/ (5 files)
│   │   ├── _api_layer_rules.toml
│   │   ├── constants.toml
│   │   ├── errors.toml
│   │   ├── models.toml
│   │   └── params.toml
│   ├── application/ (10 files)
│   │   ├── messages/ (2 files)
│   │   │   ├── commands.toml
│   │   │   └── queries.toml
│   │   ├── orchestration/ (2 files)
│   │   │   ├── handlers.toml
│   │   │   └── services.toml
│   │   ├── transformation/ (2 files)
│   │   │   ├── mappers.toml
│   │   │   └── validators.toml
│   │   ├── _application_layer_rules.toml
│   │   ├── constants.toml
│   │   ├── dtos.toml
│   │   └── errors.toml
│   ├── domain/ (13 files)
│   │   ├── interfaces/ (2 files)
│   │   │   ├── business_contracts.toml
│   │   │   └── technical_contracts.toml
│   │   ├── models/ (5 files)
│   │   │   ├── types/ (4 files)
│   │   │   │   ├── enums.toml
│   │   │   │   ├── identifiers.toml
│   │   │   │   ├── primitives.toml
│   │   │   │   └── results.toml
│   │   │   └── value_objects.toml
│   │   ├── _domain_layer_rules.toml
│   │   ├── annotations.toml
│   │   ├── constants.toml
│   │   ├── errors.toml
│   │   ├── events.toml
│   │   └── specifications.toml
│   └── infrastructure/ (7 files)
│       ├── models/ (1 files)
│       │   └── config.toml
│       ├── services/ (1 files)
│       │   └── factories.toml
│       ├── _infrastructure_layer_rules.toml
│       ├── adapters.toml
│       ├── components.toml
│       ├── constants.toml
│       └── resources.toml
└── folder-structures/ (34 files)
    ├── api/ (5 files)
    │   ├── constants.toml
    │   ├── errors.toml
    │   ├── models.toml
    │   ├── params.toml
    │   └── surface.toml
    ├── application/ (9 files)
    │   ├── messages/ (2 files)
    │   │   ├── commands.toml
    │   │   └── queries.toml
    │   ├── orchestration/ (2 files)
    │   │   ├── handlers.toml
    │   │   └── services.toml
    │   ├── transformation/ (2 files)
    │   │   ├── mappers.toml
    │   │   └── validators.toml
    │   ├── constants.toml
    │   ├── dtos.toml
    │   └── errors.toml
    ├── domain/ (12 files)
    │   ├── interfaces/ (2 files)
    │   │   ├── business_contracts.toml
    │   │   └── technical_contracts.toml
    │   ├── models/ (5 files)
    │   │   ├── types/ (4 files)
    │   │   │   ├── enums.toml
    │   │   │   ├── identifiers.toml
    │   │   │   ├── primitives.toml
    │   │   │   └── results.toml
    │   │   └── value_objects.toml
    │   ├── annotations.toml
    │   ├── constants.toml
    │   ├── errors.toml
    │   ├── events.toml
    │   └── specifications.toml
    ├── infrastructure/ (6 files)
    │   ├── models/ (1 files)
    │   │   └── config.toml
    │   ├── services/ (1 files)
    │   │   └── factories.toml
    │   ├── adapters.toml
    │   ├── components.toml
    │   ├── constants.toml
    │   └── resources.toml
    ├── dependency_owner.toml
    └── testing.toml
```
