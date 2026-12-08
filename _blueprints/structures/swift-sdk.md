# `swift-sdk/` — file structure

Generated from the tree on disk. **451 files**: folder-structures 31, design-rules 84, code-structures 73, comment-structures 262, compliance 1.

```text
swift-sdk/ (451 files)
├── code-structures/ (73 files)
│   └── swift/ (73 files)
│       ├── build/ (4 files)
│       │   ├── api_baseline.toml
│       │   ├── package_manifest.toml
│       │   ├── target_product_map.toml
│       │   └── xcframework_build.toml
│       ├── composition_root/ (9 files)
│       │   ├── bootstrap.toml
│       │   ├── concern_wiring.toml
│       │   ├── entry_actor.toml
│       │   ├── graph.toml
│       │   ├── module_wiring.toml
│       │   ├── phase.toml
│       │   ├── public_constants.toml
│       │   ├── settings_opener.toml
│       │   └── surface_gate.toml
│       ├── modules/ (28 files)
│       │   └── _template/ (28 files)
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
│       │       ├── domain/ (10 files)
│       │       │   ├── interfaces/ (2 files)
│       │       │   │   ├── business_contracts.toml
│       │       │   │   └── technical_contracts.toml
│       │       │   ├── models/ (4 files)
│       │       │   │   ├── types/ (3 files)
│       │       │   │   │   ├── enums.toml
│       │       │   │   │   ├── identifiers.toml
│       │       │   │   │   └── primitives.toml
│       │       │   │   └── value_objects.toml
│       │       │   ├── constants.toml
│       │       │   ├── errors.toml
│       │       │   ├── events.toml
│       │       │   └── specifications.toml
│       │       └── infrastructure/ (4 files)
│       │           ├── models/ (1 files)
│       │           │   └── config.toml
│       │           ├── services/ (1 files)
│       │           │   └── factories.toml
│       │           ├── adapters.toml
│       │           └── constants.toml
│       ├── shared/ (31 files)
│       │   └── _template/ (31 files)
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
│       │       │   ├── binary_owner.toml
│       │       │   ├── capability_owner.toml
│       │       │   └── facade_owner.toml
│       │       ├── domain/ (10 files)
│       │       │   ├── interfaces/ (2 files)
│       │       │   │   ├── business_contracts.toml
│       │       │   │   └── technical_contracts.toml
│       │       │   ├── models/ (4 files)
│       │       │   │   ├── types/ (3 files)
│       │       │   │   │   ├── enums.toml
│       │       │   │   │   ├── identifiers.toml
│       │       │   │   │   └── primitives.toml
│       │       │   │   └── value_objects.toml
│       │       │   ├── constants.toml
│       │       │   ├── errors.toml
│       │       │   ├── events.toml
│       │       │   └── specifications.toml
│       │       └── infrastructure/ (4 files)
│       │           ├── models/ (1 files)
│       │           │   └── config.toml
│       │           ├── services/ (1 files)
│       │           │   └── factories.toml
│       │           ├── adapters.toml
│       │           └── constants.toml
│       └── testing/ (1 files)
│           └── fakes.toml
├── comment-structures/ (262 files)
│   ├── composition_root/ (12 files)
│   │   ├── actor.toml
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
│   │   └── struct.toml
│   ├── modules/ (125 files)
│   │   └── _template/ (125 files)
│   │       ├── api/ (26 files)
│   │       │   ├── constants/ (3 files)
│   │       │   │   ├── enum.toml
│   │       │   │   ├── file.toml
│   │       │   │   └── static-let.toml
│   │       │   ├── errors/ (7 files)
│   │       │   │   ├── case.toml
│   │       │   │   ├── enum.toml
│   │       │   │   ├── extension.toml
│   │       │   │   ├── file.toml
│   │       │   │   ├── function.toml
│   │       │   │   ├── method.toml
│   │       │   │   └── property.toml
│   │       │   ├── models/ (6 files)
│   │       │   │   ├── case.toml
│   │       │   │   ├── enum.toml
│   │       │   │   ├── extension.toml
│   │       │   │   ├── file.toml
│   │       │   │   ├── property.toml
│   │       │   │   └── struct.toml
│   │       │   ├── params/ (5 files)
│   │       │   │   ├── extension.toml
│   │       │   │   ├── file.toml
│   │       │   │   ├── method.toml
│   │       │   │   ├── property.toml
│   │       │   │   └── struct.toml
│   │       │   └── surface/ (5 files)
│   │       │       ├── file.toml
│   │       │       ├── method.toml
│   │       │       ├── property.toml
│   │       │       ├── protocol.toml
│   │       │       └── struct.toml
│   │       ├── application/ (37 files)
│   │       │   ├── constants/ (3 files)
│   │       │   │   ├── enum.toml
│   │       │   │   ├── file.toml
│   │       │   │   └── static-let.toml
│   │       │   ├── dtos/ (3 files)
│   │       │   │   ├── file.toml
│   │       │   │   ├── property.toml
│   │       │   │   └── struct.toml
│   │       │   ├── errors/ (6 files)
│   │       │   │   ├── case.toml
│   │       │   │   ├── enum.toml
│   │       │   │   ├── extension.toml
│   │       │   │   ├── file.toml
│   │       │   │   ├── function.toml
│   │       │   │   └── method.toml
│   │       │   ├── messages/ (7 files)
│   │       │   │   ├── commands/ (4 files)
│   │       │   │   │   ├── file.toml
│   │       │   │   │   ├── method.toml
│   │       │   │   │   ├── property.toml
│   │       │   │   │   └── struct.toml
│   │       │   │   └── queries/ (3 files)
│   │       │   │       ├── file.toml
│   │       │   │       ├── property.toml
│   │       │   │       └── struct.toml
│   │       │   ├── orchestration/ (9 files)
│   │       │   │   ├── handlers/ (4 files)
│   │       │   │   │   ├── file.toml
│   │       │   │   │   ├── method.toml
│   │       │   │   │   ├── property.toml
│   │       │   │   │   └── struct.toml
│   │       │   │   └── services/ (5 files)
│   │       │   │       ├── actor.toml
│   │       │   │       ├── extension.toml
│   │       │   │       ├── file.toml
│   │       │   │       ├── method.toml
│   │       │   │       └── property.toml
│   │       │   └── transformation/ (9 files)
│   │       │       ├── mappers/ (4 files)
│   │       │       │   ├── enum.toml
│   │       │       │   ├── file.toml
│   │       │       │   ├── function.toml
│   │       │       │   └── method.toml
│   │       │       └── validators/ (5 files)
│   │       │           ├── enum.toml
│   │       │           ├── extension.toml
│   │       │           ├── file.toml
│   │       │           ├── method.toml
│   │       │           └── static-let.toml
│   │       ├── domain/ (45 files)
│   │       │   ├── constants/ (3 files)
│   │       │   │   ├── enum.toml
│   │       │   │   ├── file.toml
│   │       │   │   └── static-let.toml
│   │       │   ├── errors/ (6 files)
│   │       │   │   ├── case.toml
│   │       │   │   ├── enum.toml
│   │       │   │   ├── extension.toml
│   │       │   │   ├── file.toml
│   │       │   │   ├── function.toml
│   │       │   │   └── method.toml
│   │       │   ├── events/ (4 files)
│   │       │   │   ├── file.toml
│   │       │   │   ├── function.toml
│   │       │   │   ├── property.toml
│   │       │   │   └── struct.toml
│   │       │   ├── interfaces/ (6 files)
│   │       │   │   ├── business_contracts/ (3 files)
│   │       │   │   │   ├── file.toml
│   │       │   │   │   ├── method.toml
│   │       │   │   │   └── protocol.toml
│   │       │   │   └── technical_contracts/ (3 files)
│   │       │   │       ├── file.toml
│   │       │   │       ├── method.toml
│   │       │   │       └── protocol.toml
│   │       │   ├── models/ (22 files)
│   │       │   │   ├── types/ (16 files)
│   │       │   │   │   ├── enums/ (5 files)
│   │       │   │   │   │   ├── case.toml
│   │       │   │   │   │   ├── enum.toml
│   │       │   │   │   │   ├── extension.toml
│   │       │   │   │   │   ├── file.toml
│   │       │   │   │   │   └── method.toml
│   │       │   │   │   ├── identifiers/ (5 files)
│   │       │   │   │   │   ├── extension.toml
│   │       │   │   │   │   ├── file.toml
│   │       │   │   │   │   ├── method.toml
│   │       │   │   │   │   ├── property.toml
│   │       │   │   │   │   └── struct.toml
│   │       │   │   │   └── primitives/ (6 files)
│   │       │   │   │       ├── extension.toml
│   │       │   │   │       ├── file.toml
│   │       │   │   │       ├── function.toml
│   │       │   │   │       ├── method.toml
│   │       │   │   │       ├── property.toml
│   │       │   │   │       └── struct.toml
│   │       │   │   └── value_objects/ (6 files)
│   │       │   │       ├── extension.toml
│   │       │   │       ├── file.toml
│   │       │   │       ├── function.toml
│   │       │   │       ├── method.toml
│   │       │   │       ├── property.toml
│   │       │   │       └── struct.toml
│   │       │   └── specifications/ (4 files)
│   │       │       ├── file.toml
│   │       │       ├── method.toml
│   │       │       ├── property.toml
│   │       │       └── struct.toml
│   │       └── infrastructure/ (17 files)
│   │           ├── adapters/ (5 files)
│   │           │   ├── class.toml
│   │           │   ├── extension.toml
│   │           │   ├── file.toml
│   │           │   ├── method.toml
│   │           │   └── property.toml
│   │           ├── constants/ (3 files)
│   │           │   ├── enum.toml
│   │           │   ├── file.toml
│   │           │   └── static-let.toml
│   │           ├── models/ (5 files)
│   │           │   └── config/ (5 files)
│   │           │       ├── class.toml
│   │           │       ├── extension.toml
│   │           │       ├── file.toml
│   │           │       ├── method.toml
│   │           │       └── property.toml
│   │           └── services/ (4 files)
│   │               └── factories/ (4 files)
│   │                   ├── enum.toml
│   │                   ├── file.toml
│   │                   ├── method.toml
│   │                   └── property.toml
│   └── shared/ (125 files)
│       └── _template/ (125 files)
│           ├── api/ (26 files)
│           │   ├── constants/ (3 files)
│           │   │   ├── enum.toml
│           │   │   ├── file.toml
│           │   │   └── static-let.toml
│           │   ├── errors/ (7 files)
│           │   │   ├── case.toml
│           │   │   ├── enum.toml
│           │   │   ├── extension.toml
│           │   │   ├── file.toml
│           │   │   ├── function.toml
│           │   │   ├── method.toml
│           │   │   └── property.toml
│           │   ├── models/ (6 files)
│           │   │   ├── case.toml
│           │   │   ├── enum.toml
│           │   │   ├── extension.toml
│           │   │   ├── file.toml
│           │   │   ├── property.toml
│           │   │   └── struct.toml
│           │   ├── params/ (5 files)
│           │   │   ├── extension.toml
│           │   │   ├── file.toml
│           │   │   ├── method.toml
│           │   │   ├── property.toml
│           │   │   └── struct.toml
│           │   └── surface/ (5 files)
│           │       ├── file.toml
│           │       ├── method.toml
│           │       ├── property.toml
│           │       ├── protocol.toml
│           │       └── struct.toml
│           ├── application/ (37 files)
│           │   ├── constants/ (3 files)
│           │   │   ├── enum.toml
│           │   │   ├── file.toml
│           │   │   └── static-let.toml
│           │   ├── dtos/ (3 files)
│           │   │   ├── file.toml
│           │   │   ├── property.toml
│           │   │   └── struct.toml
│           │   ├── errors/ (6 files)
│           │   │   ├── case.toml
│           │   │   ├── enum.toml
│           │   │   ├── extension.toml
│           │   │   ├── file.toml
│           │   │   ├── function.toml
│           │   │   └── method.toml
│           │   ├── messages/ (7 files)
│           │   │   ├── commands/ (4 files)
│           │   │   │   ├── file.toml
│           │   │   │   ├── method.toml
│           │   │   │   ├── property.toml
│           │   │   │   └── struct.toml
│           │   │   └── queries/ (3 files)
│           │   │       ├── file.toml
│           │   │       ├── property.toml
│           │   │       └── struct.toml
│           │   ├── orchestration/ (9 files)
│           │   │   ├── handlers/ (4 files)
│           │   │   │   ├── file.toml
│           │   │   │   ├── method.toml
│           │   │   │   ├── property.toml
│           │   │   │   └── struct.toml
│           │   │   └── services/ (5 files)
│           │   │       ├── actor.toml
│           │   │       ├── extension.toml
│           │   │       ├── file.toml
│           │   │       ├── method.toml
│           │   │       └── property.toml
│           │   └── transformation/ (9 files)
│           │       ├── mappers/ (4 files)
│           │       │   ├── enum.toml
│           │       │   ├── file.toml
│           │       │   ├── function.toml
│           │       │   └── method.toml
│           │       └── validators/ (5 files)
│           │           ├── enum.toml
│           │           ├── extension.toml
│           │           ├── file.toml
│           │           ├── method.toml
│           │           └── static-let.toml
│           ├── domain/ (45 files)
│           │   ├── constants/ (3 files)
│           │   │   ├── enum.toml
│           │   │   ├── file.toml
│           │   │   └── static-let.toml
│           │   ├── errors/ (6 files)
│           │   │   ├── case.toml
│           │   │   ├── enum.toml
│           │   │   ├── extension.toml
│           │   │   ├── file.toml
│           │   │   ├── function.toml
│           │   │   └── method.toml
│           │   ├── events/ (4 files)
│           │   │   ├── file.toml
│           │   │   ├── function.toml
│           │   │   ├── property.toml
│           │   │   └── struct.toml
│           │   ├── interfaces/ (6 files)
│           │   │   ├── business_contracts/ (3 files)
│           │   │   │   ├── file.toml
│           │   │   │   ├── method.toml
│           │   │   │   └── protocol.toml
│           │   │   └── technical_contracts/ (3 files)
│           │   │       ├── file.toml
│           │   │       ├── method.toml
│           │   │       └── protocol.toml
│           │   ├── models/ (22 files)
│           │   │   ├── types/ (16 files)
│           │   │   │   ├── enums/ (5 files)
│           │   │   │   │   ├── case.toml
│           │   │   │   │   ├── enum.toml
│           │   │   │   │   ├── extension.toml
│           │   │   │   │   ├── file.toml
│           │   │   │   │   └── method.toml
│           │   │   │   ├── identifiers/ (5 files)
│           │   │   │   │   ├── extension.toml
│           │   │   │   │   ├── file.toml
│           │   │   │   │   ├── method.toml
│           │   │   │   │   ├── property.toml
│           │   │   │   │   └── struct.toml
│           │   │   │   └── primitives/ (6 files)
│           │   │   │       ├── extension.toml
│           │   │   │       ├── file.toml
│           │   │   │       ├── function.toml
│           │   │   │       ├── method.toml
│           │   │   │       ├── property.toml
│           │   │   │       └── struct.toml
│           │   │   └── value_objects/ (6 files)
│           │   │       ├── extension.toml
│           │   │       ├── file.toml
│           │   │       ├── function.toml
│           │   │       ├── method.toml
│           │   │       ├── property.toml
│           │   │       └── struct.toml
│           │   └── specifications/ (4 files)
│           │       ├── file.toml
│           │       ├── method.toml
│           │       ├── property.toml
│           │       └── struct.toml
│           └── infrastructure/ (17 files)
│               ├── adapters/ (5 files)
│               │   ├── class.toml
│               │   ├── extension.toml
│               │   ├── file.toml
│               │   ├── method.toml
│               │   └── property.toml
│               ├── constants/ (3 files)
│               │   ├── enum.toml
│               │   ├── file.toml
│               │   └── static-let.toml
│               ├── models/ (5 files)
│               │   └── config/ (5 files)
│               │       ├── class.toml
│               │       ├── extension.toml
│               │       ├── file.toml
│               │       ├── method.toml
│               │       └── property.toml
│               └── services/ (4 files)
│                   └── factories/ (4 files)
│                       ├── enum.toml
│                       ├── file.toml
│                       ├── method.toml
│                       └── property.toml
├── compliance-test-prompts-for-llm-agent/ (1 files)
│   └── design-rules-compliance-prompts.md
├── design-rules/ (84 files)
│   ├── _cross_cutting/ (52 files)
│   │   ├── api-stability/ (3 files)
│   │   │   ├── api-evolution.toml
│   │   │   ├── binary-compatibility.toml
│   │   │   └── explicit-api.toml
│   │   ├── build/ (2 files)
│   │   │   ├── swiftpm-package.toml
│   │   │   └── xcframework.toml
│   │   ├── comment-conventions/ (5 files)
│   │   │   ├── date-format.toml
│   │   │   ├── formatting.toml
│   │   │   ├── inline-comments.toml
│   │   │   ├── none-vs-na.toml
│   │   │   └── prefixes.toml
│   │   ├── concurrency/ (4 files)
│   │   │   ├── async-sequences.toml
│   │   │   ├── isolation.toml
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
│   │   │   ├── static-library.toml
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
│   │   │   ├── new-target-setup.toml
│   │   │   └── shared-vs-modules.toml
│   │   ├── patterns/ (1 files)
│   │   │   └── strategy-pattern.toml
│   │   ├── platform/ (6 files)
│   │   │   ├── app-store-and-privacy.toml
│   │   │   ├── availability.toml
│   │   │   ├── capabilities-and-permissions.toml
│   │   │   ├── lifecycle-and-background.toml
│   │   │   ├── notifications.toml
│   │   │   └── performance-budgets.toml
│   │   ├── security/ (3 files)
│   │   │   ├── capability-gating.toml
│   │   │   ├── model-opacity-and-single-client-path.toml
│   │   │   └── secrets-and-keychain.toml
│   │   ├── testing/ (1 files)
│   │   │   └── testing-strategy.toml
│   │   ├── type-system/ (2 files)
│   │   │   ├── enums-and-unknowns.toml
│   │   │   └── struct-wrappers.toml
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
│   ├── api/ (6 files)
│   │   ├── _api_layer_rules.toml
│   │   ├── constants.toml
│   │   ├── errors.toml
│   │   ├── models.toml
│   │   ├── params.toml
│   │   └── surface.toml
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
│   ├── domain/ (11 files)
│   │   ├── interfaces/ (2 files)
│   │   │   ├── business_contracts.toml
│   │   │   └── technical_contracts.toml
│   │   ├── models/ (4 files)
│   │   │   ├── types/ (3 files)
│   │   │   │   ├── enums.toml
│   │   │   │   ├── identifiers.toml
│   │   │   │   └── primitives.toml
│   │   │   └── value_objects.toml
│   │   ├── _domain_layer_rules.toml
│   │   ├── constants.toml
│   │   ├── errors.toml
│   │   ├── events.toml
│   │   └── specifications.toml
│   └── infrastructure/ (5 files)
│       ├── models/ (1 files)
│       │   └── config.toml
│       ├── services/ (1 files)
│       │   └── factories.toml
│       ├── _infrastructure_layer_rules.toml
│       ├── adapters.toml
│       └── constants.toml
└── folder-structures/ (31 files)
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
    ├── domain/ (10 files)
    │   ├── interfaces/ (2 files)
    │   │   ├── business_contracts.toml
    │   │   └── technical_contracts.toml
    │   ├── models/ (4 files)
    │   │   ├── types/ (3 files)
    │   │   │   ├── enums.toml
    │   │   │   ├── identifiers.toml
    │   │   │   └── primitives.toml
    │   │   └── value_objects.toml
    │   ├── constants.toml
    │   ├── errors.toml
    │   ├── events.toml
    │   └── specifications.toml
    ├── infrastructure/ (4 files)
    │   ├── models/ (1 files)
    │   │   └── config.toml
    │   ├── services/ (1 files)
    │   │   └── factories.toml
    │   ├── adapters.toml
    │   └── constants.toml
    ├── dependency_owner.toml
    ├── package_targets.toml
    └── testing.toml
```
