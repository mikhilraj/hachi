# `rust-sdk/` — file structure

Generated from the tree on disk. **614 files**: folder-structures 38, design-rules 88, code-structures 79, comment-structures 408, compliance 1.

```text
rust-sdk/ (614 files)
├── code-structures/ (79 files)
│   └── rust/ (79 files)
│       ├── modules/ (38 files)
│       │   └── _template/ (38 files)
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
│       │       ├── domain/ (14 files)
│       │       │   ├── interfaces/ (3 files)
│       │       │   │   ├── repositories.toml
│       │       │   │   ├── services.toml
│       │       │   │   └── technical_contracts.toml
│       │       │   ├── models/ (7 files)
│       │       │   │   ├── types/ (4 files)
│       │       │   │   │   ├── collections.toml
│       │       │   │   │   ├── enums.toml
│       │       │   │   │   ├── identifiers.toml
│       │       │   │   │   └── primitives.toml
│       │       │   │   ├── aggregates.toml
│       │       │   │   ├── entities.toml
│       │       │   │   └── value_objects.toml
│       │       │   ├── constants.toml
│       │       │   ├── errors.toml
│       │       │   ├── events.toml
│       │       │   └── specifications.toml
│       │       ├── infrastructure/ (7 files)
│       │       │   ├── models/ (2 files)
│       │       │   │   ├── config.toml
│       │       │   │   └── persistence.toml
│       │       │   ├── services/ (1 files)
│       │       │   │   └── clients.toml
│       │       │   ├── actors.toml
│       │       │   ├── adapters.toml
│       │       │   ├── constants.toml
│       │       │   └── repositories.toml
│       │       ├── presentation/ (7 files)
│       │       │   ├── cabi.toml
│       │       │   ├── callbacks.toml
│       │       │   ├── constants.toml
│       │       │   ├── errors.toml
│       │       │   ├── exports.toml
│       │       │   ├── records.toml
│       │       │   └── wasm.toml
│       │       └── tests/ (1 files)
│       │           └── support.toml
│       └── shared/ (41 files)
│           └── _template/ (41 files)
│               ├── application/ (9 files)
│               │   ├── messages/ (2 files)
│               │   │   ├── commands.toml
│               │   │   └── queries.toml
│               │   ├── orchestration/ (2 files)
│               │   │   ├── handlers.toml
│               │   │   └── services.toml
│               │   ├── transformation/ (2 files)
│               │   │   ├── mappers.toml
│               │   │   └── validators.toml
│               │   ├── constants.toml
│               │   ├── dtos.toml
│               │   └── errors.toml
│               ├── dependency_owner/ (3 files)
│               │   ├── tier1_facade.toml
│               │   ├── tier2_own_derive.toml
│               │   └── tier3_macro_rules.toml
│               ├── domain/ (14 files)
│               │   ├── interfaces/ (3 files)
│               │   │   ├── repositories.toml
│               │   │   ├── services.toml
│               │   │   └── technical_contracts.toml
│               │   ├── models/ (7 files)
│               │   │   ├── types/ (4 files)
│               │   │   │   ├── collections.toml
│               │   │   │   ├── enums.toml
│               │   │   │   ├── identifiers.toml
│               │   │   │   └── primitives.toml
│               │   │   ├── aggregates.toml
│               │   │   ├── entities.toml
│               │   │   └── value_objects.toml
│               │   ├── constants.toml
│               │   ├── errors.toml
│               │   ├── events.toml
│               │   └── specifications.toml
│               ├── infrastructure/ (7 files)
│               │   ├── models/ (2 files)
│               │   │   ├── config.toml
│               │   │   └── persistence.toml
│               │   ├── services/ (1 files)
│               │   │   └── clients.toml
│               │   ├── actors.toml
│               │   ├── adapters.toml
│               │   ├── constants.toml
│               │   └── repositories.toml
│               ├── presentation/ (7 files)
│               │   ├── cabi.toml
│               │   ├── callbacks.toml
│               │   ├── constants.toml
│               │   ├── errors.toml
│               │   ├── exports.toml
│               │   ├── records.toml
│               │   └── wasm.toml
│               └── tests/ (1 files)
│                   └── support.toml
├── comment-structures/ (408 files)
│   ├── composition_root/ (10 files)
│   │   ├── enum.toml
│   │   ├── function.toml
│   │   ├── impl.toml
│   │   ├── inline-constant.toml
│   │   ├── inline-field.toml
│   │   ├── inline-variant.toml
│   │   ├── method.toml
│   │   ├── module.toml
│   │   ├── struct.toml
│   │   └── trait_impl.toml
│   ├── modules/ (199 files)
│   │   └── _template/ (199 files)
│   │       ├── application/ (47 files)
│   │       │   ├── constants/ (3 files)
│   │       │   │   ├── inline-constant.toml
│   │       │   │   ├── module.toml
│   │       │   │   └── struct.toml
│   │       │   ├── dtos/ (3 files)
│   │       │   │   ├── inline-field.toml
│   │       │   │   ├── module.toml
│   │       │   │   └── struct.toml
│   │       │   ├── errors/ (6 files)
│   │       │   │   ├── enum.toml
│   │       │   │   ├── impl.toml
│   │       │   │   ├── inline-field.toml
│   │       │   │   ├── inline-variant.toml
│   │       │   │   ├── module.toml
│   │       │   │   └── struct.toml
│   │       │   ├── messages/ (11 files)
│   │       │   │   ├── commands/ (8 files)
│   │       │   │   │   ├── impl-constant.toml
│   │       │   │   │   ├── impl.toml
│   │       │   │   │   ├── inline-field.toml
│   │       │   │   │   ├── method.toml
│   │       │   │   │   ├── module.toml
│   │       │   │   │   ├── struct.toml
│   │       │   │   │   ├── trait.toml
│   │       │   │   │   └── trait_impl.toml
│   │       │   │   └── queries/ (3 files)
│   │       │   │       ├── inline-field.toml
│   │       │   │       ├── module.toml
│   │       │   │       └── struct.toml
│   │       │   ├── orchestration/ (13 files)
│   │       │   │   ├── handlers/ (5 files)
│   │       │   │   │   ├── impl.toml
│   │       │   │   │   ├── inline-field.toml
│   │       │   │   │   ├── method.toml
│   │       │   │   │   ├── module.toml
│   │       │   │   │   └── struct.toml
│   │       │   │   └── services/ (8 files)
│   │       │   │       ├── impl-constant.toml
│   │       │   │       ├── impl.toml
│   │       │   │       ├── inline-field.toml
│   │       │   │       ├── method.toml
│   │       │   │       ├── module.toml
│   │       │   │       ├── struct.toml
│   │       │   │       ├── trait.toml
│   │       │   │       └── trait_impl.toml
│   │       │   └── transformation/ (11 files)
│   │       │       ├── mappers/ (6 files)
│   │       │       │   ├── function.toml
│   │       │       │   ├── impl.toml
│   │       │       │   ├── inline-field.toml
│   │       │       │   ├── method.toml
│   │       │       │   ├── module.toml
│   │       │       │   └── struct.toml
│   │       │       └── validators/ (5 files)
│   │       │           ├── impl.toml
│   │       │           ├── inline-field.toml
│   │       │           ├── method.toml
│   │       │           ├── module.toml
│   │       │           └── struct.toml
│   │       ├── domain/ (76 files)
│   │       │   ├── constants/ (4 files)
│   │       │   │   ├── impl.toml
│   │       │   │   ├── inline-constant.toml
│   │       │   │   ├── module.toml
│   │       │   │   └── struct.toml
│   │       │   ├── errors/ (7 files)
│   │       │   │   ├── enum.toml
│   │       │   │   ├── function.toml
│   │       │   │   ├── impl.toml
│   │       │   │   ├── inline-variant.toml
│   │       │   │   ├── method.toml
│   │       │   │   ├── module.toml
│   │       │   │   └── trait_impl.toml
│   │       │   ├── events/ (6 files)
│   │       │   │   ├── function.toml
│   │       │   │   ├── impl.toml
│   │       │   │   ├── inline-field.toml
│   │       │   │   ├── method.toml
│   │       │   │   ├── module.toml
│   │       │   │   └── struct.toml
│   │       │   ├── interfaces/ (9 files)
│   │       │   │   ├── repositories/ (3 files)
│   │       │   │   │   ├── method.toml
│   │       │   │   │   ├── module.toml
│   │       │   │   │   └── trait.toml
│   │       │   │   ├── services/ (3 files)
│   │       │   │   │   ├── method.toml
│   │       │   │   │   ├── module.toml
│   │       │   │   │   └── trait.toml
│   │       │   │   └── technical_contracts/ (3 files)
│   │       │   │       ├── method.toml
│   │       │   │       ├── module.toml
│   │       │   │       └── trait.toml
│   │       │   ├── models/ (44 files)
│   │       │   │   ├── aggregates/ (6 files)
│   │       │   │   │   ├── function.toml
│   │       │   │   │   ├── impl.toml
│   │       │   │   │   ├── inline-field.toml
│   │       │   │   │   ├── method.toml
│   │       │   │   │   ├── module.toml
│   │       │   │   │   └── struct.toml
│   │       │   │   ├── entities/ (6 files)
│   │       │   │   │   ├── function.toml
│   │       │   │   │   ├── impl.toml
│   │       │   │   │   ├── inline-field.toml
│   │       │   │   │   ├── method.toml
│   │       │   │   │   ├── module.toml
│   │       │   │   │   └── struct.toml
│   │       │   │   ├── types/ (24 files)
│   │       │   │   │   ├── collections/ (6 files)
│   │       │   │   │   │   ├── function.toml
│   │       │   │   │   │   ├── impl.toml
│   │       │   │   │   │   ├── inline-field.toml
│   │       │   │   │   │   ├── method.toml
│   │       │   │   │   │   ├── module.toml
│   │       │   │   │   │   └── struct.toml
│   │       │   │   │   ├── enums/ (6 files)
│   │       │   │   │   │   ├── enum.toml
│   │       │   │   │   │   ├── function.toml
│   │       │   │   │   │   ├── impl.toml
│   │       │   │   │   │   ├── inline-variant.toml
│   │       │   │   │   │   ├── method.toml
│   │       │   │   │   │   └── module.toml
│   │       │   │   │   ├── identifiers/ (6 files)
│   │       │   │   │   │   ├── function.toml
│   │       │   │   │   │   ├── impl.toml
│   │       │   │   │   │   ├── inline-field.toml
│   │       │   │   │   │   ├── method.toml
│   │       │   │   │   │   ├── module.toml
│   │       │   │   │   │   └── struct.toml
│   │       │   │   │   └── primitives/ (6 files)
│   │       │   │   │       ├── function.toml
│   │       │   │   │       ├── impl.toml
│   │       │   │   │       ├── inline-field.toml
│   │       │   │   │       ├── method.toml
│   │       │   │   │       ├── module.toml
│   │       │   │   │       └── struct.toml
│   │       │   │   └── value_objects/ (8 files)
│   │       │   │       ├── function.toml
│   │       │   │       ├── impl-constant.toml
│   │       │   │       ├── impl.toml
│   │       │   │       ├── inline-field.toml
│   │       │   │       ├── method.toml
│   │       │   │       ├── module.toml
│   │       │   │       ├── struct.toml
│   │       │   │       └── trait_impl.toml
│   │       │   └── specifications/ (6 files)
│   │       │       ├── function.toml
│   │       │       ├── impl.toml
│   │       │       ├── inline-field.toml
│   │       │       ├── method.toml
│   │       │       ├── module.toml
│   │       │       └── struct.toml
│   │       ├── infrastructure/ (37 files)
│   │       │   ├── actors/ (5 files)
│   │       │   │   ├── impl.toml
│   │       │   │   ├── inline-field.toml
│   │       │   │   ├── method.toml
│   │       │   │   ├── module.toml
│   │       │   │   └── struct.toml
│   │       │   ├── adapters/ (6 files)
│   │       │   │   ├── impl.toml
│   │       │   │   ├── inline-field.toml
│   │       │   │   ├── method.toml
│   │       │   │   ├── module.toml
│   │       │   │   ├── struct.toml
│   │       │   │   └── trait_impl.toml
│   │       │   ├── constants/ (3 files)
│   │       │   │   ├── inline-constant.toml
│   │       │   │   ├── module.toml
│   │       │   │   └── struct.toml
│   │       │   ├── models/ (11 files)
│   │       │   │   ├── config/ (7 files)
│   │       │   │   │   ├── impl-constant.toml
│   │       │   │   │   ├── impl.toml
│   │       │   │   │   ├── inline-field.toml
│   │       │   │   │   ├── method.toml
│   │       │   │   │   ├── module.toml
│   │       │   │   │   ├── struct.toml
│   │       │   │   │   └── trait_impl.toml
│   │       │   │   └── persistence/ (4 files)
│   │       │   │       ├── impl.toml
│   │       │   │       ├── inline-field.toml
│   │       │   │       ├── module.toml
│   │       │   │       └── struct.toml
│   │       │   ├── repositories/ (5 files)
│   │       │   │   ├── impl.toml
│   │       │   │   ├── inline-field.toml
│   │       │   │   ├── method.toml
│   │       │   │   ├── module.toml
│   │       │   │   └── struct.toml
│   │       │   └── services/ (7 files)
│   │       │       └── clients/ (7 files)
│   │       │           ├── impl-constant.toml
│   │       │           ├── impl.toml
│   │       │           ├── inline-field.toml
│   │       │           ├── method.toml
│   │       │           ├── module.toml
│   │       │           ├── struct.toml
│   │       │           └── trait_impl.toml
│   │       └── presentation/ (39 files)
│   │           ├── cabi/ (8 files)
│   │           │   ├── enum.toml
│   │           │   ├── function.toml
│   │           │   ├── impl.toml
│   │           │   ├── inline-constant.toml
│   │           │   ├── inline-field.toml
│   │           │   ├── inline-variant.toml
│   │           │   ├── module.toml
│   │           │   └── struct.toml
│   │           ├── callbacks/ (7 files)
│   │           │   ├── impl.toml
│   │           │   ├── inline-field.toml
│   │           │   ├── method.toml
│   │           │   ├── module.toml
│   │           │   ├── struct.toml
│   │           │   ├── trait.toml
│   │           │   └── trait_impl.toml
│   │           ├── constants/ (3 files)
│   │           │   ├── inline-constant.toml
│   │           │   ├── module.toml
│   │           │   └── struct.toml
│   │           ├── errors/ (6 files)
│   │           │   ├── enum.toml
│   │           │   ├── impl.toml
│   │           │   ├── inline-variant.toml
│   │           │   ├── method.toml
│   │           │   ├── module.toml
│   │           │   └── trait_impl.toml
│   │           ├── exports/ (5 files)
│   │           │   ├── impl.toml
│   │           │   ├── inline-field.toml
│   │           │   ├── method.toml
│   │           │   ├── module.toml
│   │           │   └── struct.toml
│   │           ├── records/ (8 files)
│   │           │   ├── enum.toml
│   │           │   ├── impl.toml
│   │           │   ├── inline-field.toml
│   │           │   ├── inline-variant.toml
│   │           │   ├── method.toml
│   │           │   ├── module.toml
│   │           │   ├── struct.toml
│   │           │   └── trait_impl.toml
│   │           └── wasm/ (2 files)
│   │               ├── function.toml
│   │               └── module.toml
│   └── shared/ (199 files)
│       └── _template/ (199 files)
│           ├── application/ (47 files)
│           │   ├── constants/ (3 files)
│           │   │   ├── inline-constant.toml
│           │   │   ├── module.toml
│           │   │   └── struct.toml
│           │   ├── dtos/ (3 files)
│           │   │   ├── inline-field.toml
│           │   │   ├── module.toml
│           │   │   └── struct.toml
│           │   ├── errors/ (6 files)
│           │   │   ├── enum.toml
│           │   │   ├── impl.toml
│           │   │   ├── inline-field.toml
│           │   │   ├── inline-variant.toml
│           │   │   ├── module.toml
│           │   │   └── struct.toml
│           │   ├── messages/ (11 files)
│           │   │   ├── commands/ (8 files)
│           │   │   │   ├── impl-constant.toml
│           │   │   │   ├── impl.toml
│           │   │   │   ├── inline-field.toml
│           │   │   │   ├── method.toml
│           │   │   │   ├── module.toml
│           │   │   │   ├── struct.toml
│           │   │   │   ├── trait.toml
│           │   │   │   └── trait_impl.toml
│           │   │   └── queries/ (3 files)
│           │   │       ├── inline-field.toml
│           │   │       ├── module.toml
│           │   │       └── struct.toml
│           │   ├── orchestration/ (13 files)
│           │   │   ├── handlers/ (5 files)
│           │   │   │   ├── impl.toml
│           │   │   │   ├── inline-field.toml
│           │   │   │   ├── method.toml
│           │   │   │   ├── module.toml
│           │   │   │   └── struct.toml
│           │   │   └── services/ (8 files)
│           │   │       ├── impl-constant.toml
│           │   │       ├── impl.toml
│           │   │       ├── inline-field.toml
│           │   │       ├── method.toml
│           │   │       ├── module.toml
│           │   │       ├── struct.toml
│           │   │       ├── trait.toml
│           │   │       └── trait_impl.toml
│           │   └── transformation/ (11 files)
│           │       ├── mappers/ (6 files)
│           │       │   ├── function.toml
│           │       │   ├── impl.toml
│           │       │   ├── inline-field.toml
│           │       │   ├── method.toml
│           │       │   ├── module.toml
│           │       │   └── struct.toml
│           │       └── validators/ (5 files)
│           │           ├── impl.toml
│           │           ├── inline-field.toml
│           │           ├── method.toml
│           │           ├── module.toml
│           │           └── struct.toml
│           ├── domain/ (76 files)
│           │   ├── constants/ (4 files)
│           │   │   ├── impl.toml
│           │   │   ├── inline-constant.toml
│           │   │   ├── module.toml
│           │   │   └── struct.toml
│           │   ├── errors/ (7 files)
│           │   │   ├── enum.toml
│           │   │   ├── function.toml
│           │   │   ├── impl.toml
│           │   │   ├── inline-variant.toml
│           │   │   ├── method.toml
│           │   │   ├── module.toml
│           │   │   └── trait_impl.toml
│           │   ├── events/ (6 files)
│           │   │   ├── function.toml
│           │   │   ├── impl.toml
│           │   │   ├── inline-field.toml
│           │   │   ├── method.toml
│           │   │   ├── module.toml
│           │   │   └── struct.toml
│           │   ├── interfaces/ (9 files)
│           │   │   ├── repositories/ (3 files)
│           │   │   │   ├── method.toml
│           │   │   │   ├── module.toml
│           │   │   │   └── trait.toml
│           │   │   ├── services/ (3 files)
│           │   │   │   ├── method.toml
│           │   │   │   ├── module.toml
│           │   │   │   └── trait.toml
│           │   │   └── technical_contracts/ (3 files)
│           │   │       ├── method.toml
│           │   │       ├── module.toml
│           │   │       └── trait.toml
│           │   ├── models/ (44 files)
│           │   │   ├── aggregates/ (6 files)
│           │   │   │   ├── function.toml
│           │   │   │   ├── impl.toml
│           │   │   │   ├── inline-field.toml
│           │   │   │   ├── method.toml
│           │   │   │   ├── module.toml
│           │   │   │   └── struct.toml
│           │   │   ├── entities/ (6 files)
│           │   │   │   ├── function.toml
│           │   │   │   ├── impl.toml
│           │   │   │   ├── inline-field.toml
│           │   │   │   ├── method.toml
│           │   │   │   ├── module.toml
│           │   │   │   └── struct.toml
│           │   │   ├── types/ (24 files)
│           │   │   │   ├── collections/ (6 files)
│           │   │   │   │   ├── function.toml
│           │   │   │   │   ├── impl.toml
│           │   │   │   │   ├── inline-field.toml
│           │   │   │   │   ├── method.toml
│           │   │   │   │   ├── module.toml
│           │   │   │   │   └── struct.toml
│           │   │   │   ├── enums/ (6 files)
│           │   │   │   │   ├── enum.toml
│           │   │   │   │   ├── function.toml
│           │   │   │   │   ├── impl.toml
│           │   │   │   │   ├── inline-variant.toml
│           │   │   │   │   ├── method.toml
│           │   │   │   │   └── module.toml
│           │   │   │   ├── identifiers/ (6 files)
│           │   │   │   │   ├── function.toml
│           │   │   │   │   ├── impl.toml
│           │   │   │   │   ├── inline-field.toml
│           │   │   │   │   ├── method.toml
│           │   │   │   │   ├── module.toml
│           │   │   │   │   └── struct.toml
│           │   │   │   └── primitives/ (6 files)
│           │   │   │       ├── function.toml
│           │   │   │       ├── impl.toml
│           │   │   │       ├── inline-field.toml
│           │   │   │       ├── method.toml
│           │   │   │       ├── module.toml
│           │   │   │       └── struct.toml
│           │   │   └── value_objects/ (8 files)
│           │   │       ├── function.toml
│           │   │       ├── impl-constant.toml
│           │   │       ├── impl.toml
│           │   │       ├── inline-field.toml
│           │   │       ├── method.toml
│           │   │       ├── module.toml
│           │   │       ├── struct.toml
│           │   │       └── trait_impl.toml
│           │   └── specifications/ (6 files)
│           │       ├── function.toml
│           │       ├── impl.toml
│           │       ├── inline-field.toml
│           │       ├── method.toml
│           │       ├── module.toml
│           │       └── struct.toml
│           ├── infrastructure/ (37 files)
│           │   ├── actors/ (5 files)
│           │   │   ├── impl.toml
│           │   │   ├── inline-field.toml
│           │   │   ├── method.toml
│           │   │   ├── module.toml
│           │   │   └── struct.toml
│           │   ├── adapters/ (6 files)
│           │   │   ├── impl.toml
│           │   │   ├── inline-field.toml
│           │   │   ├── method.toml
│           │   │   ├── module.toml
│           │   │   ├── struct.toml
│           │   │   └── trait_impl.toml
│           │   ├── constants/ (3 files)
│           │   │   ├── inline-constant.toml
│           │   │   ├── module.toml
│           │   │   └── struct.toml
│           │   ├── models/ (11 files)
│           │   │   ├── config/ (7 files)
│           │   │   │   ├── impl-constant.toml
│           │   │   │   ├── impl.toml
│           │   │   │   ├── inline-field.toml
│           │   │   │   ├── method.toml
│           │   │   │   ├── module.toml
│           │   │   │   ├── struct.toml
│           │   │   │   └── trait_impl.toml
│           │   │   └── persistence/ (4 files)
│           │   │       ├── impl.toml
│           │   │       ├── inline-field.toml
│           │   │       ├── module.toml
│           │   │       └── struct.toml
│           │   ├── repositories/ (5 files)
│           │   │   ├── impl.toml
│           │   │   ├── inline-field.toml
│           │   │   ├── method.toml
│           │   │   ├── module.toml
│           │   │   └── struct.toml
│           │   └── services/ (7 files)
│           │       └── clients/ (7 files)
│           │           ├── impl-constant.toml
│           │           ├── impl.toml
│           │           ├── inline-field.toml
│           │           ├── method.toml
│           │           ├── module.toml
│           │           ├── struct.toml
│           │           └── trait_impl.toml
│           └── presentation/ (39 files)
│               ├── cabi/ (8 files)
│               │   ├── enum.toml
│               │   ├── function.toml
│               │   ├── impl.toml
│               │   ├── inline-constant.toml
│               │   ├── inline-field.toml
│               │   ├── inline-variant.toml
│               │   ├── module.toml
│               │   └── struct.toml
│               ├── callbacks/ (7 files)
│               │   ├── impl.toml
│               │   ├── inline-field.toml
│               │   ├── method.toml
│               │   ├── module.toml
│               │   ├── struct.toml
│               │   ├── trait.toml
│               │   └── trait_impl.toml
│               ├── constants/ (3 files)
│               │   ├── inline-constant.toml
│               │   ├── module.toml
│               │   └── struct.toml
│               ├── errors/ (6 files)
│               │   ├── enum.toml
│               │   ├── impl.toml
│               │   ├── inline-variant.toml
│               │   ├── method.toml
│               │   ├── module.toml
│               │   └── trait_impl.toml
│               ├── exports/ (5 files)
│               │   ├── impl.toml
│               │   ├── inline-field.toml
│               │   ├── method.toml
│               │   ├── module.toml
│               │   └── struct.toml
│               ├── records/ (8 files)
│               │   ├── enum.toml
│               │   ├── impl.toml
│               │   ├── inline-field.toml
│               │   ├── inline-variant.toml
│               │   ├── method.toml
│               │   ├── module.toml
│               │   ├── struct.toml
│               │   └── trait_impl.toml
│               └── wasm/ (2 files)
│                   ├── function.toml
│                   └── module.toml
├── compliance-test-prompts-for-llm-agent/ (1 files)
│   └── design-rules-compliance-prompts.md
├── design-rules/ (88 files)
│   ├── _cross_cutting/ (47 files)
│   │   ├── build/ (3 files)
│   │   │   ├── build-profiles.toml
│   │   │   ├── feature-flags.toml
│   │   │   └── platform-targets.toml
│   │   ├── comment-conventions/ (5 files)
│   │   │   ├── date-format.toml
│   │   │   ├── formatting.toml
│   │   │   ├── inline-comments.toml
│   │   │   ├── none-vs-na.toml
│   │   │   └── prefixes.toml
│   │   ├── dependencies/ (3 files)
│   │   │   ├── external-dependencies.toml
│   │   │   ├── external-dependency-wrapping.toml
│   │   │   └── version-management.toml
│   │   ├── error-handling/ (3 files)
│   │   │   ├── application-errors.toml
│   │   │   ├── domain-errors.toml
│   │   │   └── error-propagation.toml
│   │   ├── ffi/ (5 files)
│   │   │   ├── c-abi-conventions.toml
│   │   │   ├── ffi-async-runtime.toml
│   │   │   ├── ffi-error-mapping.toml
│   │   │   ├── ffi-panic-safety.toml
│   │   │   └── threading-send-sync.toml
│   │   ├── naming/ (3 files)
│   │   │   ├── file-naming.toml
│   │   │   ├── function-naming.toml
│   │   │   └── type-naming.toml
│   │   ├── organization/ (4 files)
│   │   │   ├── folder-structure-rules.toml
│   │   │   ├── module-communication.toml
│   │   │   ├── new-project-setup.toml
│   │   │   └── shared-vs-modules.toml
│   │   ├── patterns/ (4 files)
│   │   │   ├── async-patterns.toml
│   │   │   ├── builder-pattern.toml
│   │   │   ├── factory-pattern.toml
│   │   │   └── repository-pattern.toml
│   │   ├── performance/ (1 files)
│   │   │   └── performance-budgets.toml
│   │   ├── resilience/ (1 files)
│   │   │   └── offline-queue.toml
│   │   ├── security/ (4 files)
│   │   │   ├── consent-gating.toml
│   │   │   ├── log-redaction.toml
│   │   │   ├── model-opacity.toml
│   │   │   └── storage-encryption.toml
│   │   ├── testing/ (1 files)
│   │   │   └── testing-strategy.toml
│   │   ├── type-system/ (1 files)
│   │   │   └── newtype-pattern.toml
│   │   ├── validation/ (3 files)
│   │   │   ├── business-validation.toml
│   │   │   ├── constraint-validation.toml
│   │   │   └── input-validation.toml
│   │   ├── constants-placement.toml
│   │   ├── external-crates.toml
│   │   ├── layer-dependencies.toml
│   │   ├── no-inline-literals.toml
│   │   ├── primitive-wrapping.toml
│   │   └── separation-of-concerns.toml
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
│   ├── domain/ (15 files)
│   │   ├── interfaces/ (3 files)
│   │   │   ├── repositories.toml
│   │   │   ├── services.toml
│   │   │   └── technical_contracts.toml
│   │   ├── models/ (7 files)
│   │   │   ├── types/ (4 files)
│   │   │   │   ├── collections.toml
│   │   │   │   ├── enums.toml
│   │   │   │   ├── identifiers.toml
│   │   │   │   └── primitives.toml
│   │   │   ├── aggregates.toml
│   │   │   ├── entities.toml
│   │   │   └── value_objects.toml
│   │   ├── _domain_layer_rules.toml
│   │   ├── constants.toml
│   │   ├── errors.toml
│   │   ├── events.toml
│   │   └── specifications.toml
│   ├── infrastructure/ (8 files)
│   │   ├── models/ (2 files)
│   │   │   ├── config.toml
│   │   │   └── persistence.toml
│   │   ├── services/ (1 files)
│   │   │   └── clients.toml
│   │   ├── _infrastructure_layer_rules.toml
│   │   ├── actors.toml
│   │   ├── adapters.toml
│   │   ├── constants.toml
│   │   └── repositories.toml
│   └── presentation/ (8 files)
│       ├── _presentation_layer_rules.toml
│       ├── cabi.toml
│       ├── callbacks.toml
│       ├── constants.toml
│       ├── errors.toml
│       ├── exports.toml
│       ├── records.toml
│       └── wasm.toml
└── folder-structures/ (38 files)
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
    ├── domain/ (14 files)
    │   ├── interfaces/ (3 files)
    │   │   ├── repositories.toml
    │   │   ├── services.toml
    │   │   └── technical_contracts.toml
    │   ├── models/ (7 files)
    │   │   ├── types/ (4 files)
    │   │   │   ├── collections.toml
    │   │   │   ├── enums.toml
    │   │   │   ├── identifiers.toml
    │   │   │   └── primitives.toml
    │   │   ├── aggregates.toml
    │   │   ├── entities.toml
    │   │   └── value_objects.toml
    │   ├── constants.toml
    │   ├── errors.toml
    │   ├── events.toml
    │   └── specifications.toml
    ├── infrastructure/ (7 files)
    │   ├── models/ (2 files)
    │   │   ├── config.toml
    │   │   └── persistence.toml
    │   ├── services/ (1 files)
    │   │   └── clients.toml
    │   ├── actors.toml
    │   ├── adapters.toml
    │   ├── constants.toml
    │   └── repositories.toml
    ├── presentation/ (7 files)
    │   ├── cabi.toml
    │   ├── callbacks.toml
    │   ├── constants.toml
    │   ├── errors.toml
    │   ├── exports.toml
    │   ├── records.toml
    │   └── wasm.toml
    └── dependency_owner.toml
```
