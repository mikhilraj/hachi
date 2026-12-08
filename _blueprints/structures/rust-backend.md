# `rust-backend/` — file structure

Generated from the tree on disk. **782 files**: folder-structures 54, design-rules 93, code-structures 114, comment-structures 520, compliance 1.

```text
rust-backend/ (782 files)
├── code-structures/ (114 files)
│   └── rust/ (114 files)
│       ├── composition_root/ (9 files)
│       │   ├── bootstrap/ (8 files)
│       │   │   ├── bootstrap_error.toml
│       │   │   ├── config.toml
│       │   │   ├── migrate.toml
│       │   │   ├── mod.toml
│       │   │   ├── observability.toml
│       │   │   ├── router.toml
│       │   │   ├── serve.toml
│       │   │   └── state.toml
│       │   └── main.toml
│       ├── modules/ (51 files)
│       │   └── _template/ (51 files)
│       │       ├── application/ (11 files)
│       │       │   ├── messages/ (2 files)
│       │       │   │   ├── commands.toml
│       │       │   │   └── queries.toml
│       │       │   ├── orchestration/ (2 files)
│       │       │   │   ├── handlers.toml
│       │       │   │   └── services.toml
│       │       │   ├── transformation/ (3 files)
│       │       │   │   ├── factories.toml
│       │       │   │   ├── mappers.toml
│       │       │   │   └── validators.toml
│       │       │   ├── constants.toml
│       │       │   ├── dtos.toml
│       │       │   ├── errors.toml
│       │       │   └── ports.toml
│       │       ├── domain/ (17 files)
│       │       │   ├── interfaces/ (6 files)
│       │       │   │   ├── business_contracts.toml
│       │       │   │   ├── business_factories.toml
│       │       │   │   ├── repositories.toml
│       │       │   │   ├── services.toml
│       │       │   │   ├── technical_contracts.toml
│       │       │   │   └── technical_factories.toml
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
│       │       ├── infrastructure/ (9 files)
│       │       │   ├── models/ (2 files)
│       │       │   │   ├── config.toml
│       │       │   │   └── persistence.toml
│       │       │   ├── services/ (2 files)
│       │       │   │   ├── clients.toml
│       │       │   │   └── factories.toml
│       │       │   ├── actors.toml
│       │       │   ├── adapters.toml
│       │       │   ├── constants.toml
│       │       │   ├── fakes.toml
│       │       │   └── repositories.toml
│       │       └── presentation/ (14 files)
│       │           ├── commands/ (5 files)
│       │           │   ├── args.toml
│       │           │   ├── errors.toml
│       │           │   ├── handlers.toml
│       │           │   ├── printers.toml
│       │           │   └── readers.toml
│       │           ├── endpoints/ (2 files)
│       │           │   ├── controllers.toml
│       │           │   └── handlers.toml
│       │           ├── responses/ (2 files)
│       │           │   ├── errors.toml
│       │           │   └── responses.toml
│       │           ├── constants.toml
│       │           ├── extractors.toml
│       │           ├── middleware.toml
│       │           ├── requests.toml
│       │           └── websocket.toml
│       └── shared/ (54 files)
│           └── _template/ (54 files)
│               ├── application/ (11 files)
│               │   ├── messages/ (2 files)
│               │   │   ├── commands.toml
│               │   │   └── queries.toml
│               │   ├── orchestration/ (2 files)
│               │   │   ├── handlers.toml
│               │   │   └── services.toml
│               │   ├── transformation/ (3 files)
│               │   │   ├── factories.toml
│               │   │   ├── mappers.toml
│               │   │   └── validators.toml
│               │   ├── constants.toml
│               │   ├── dtos.toml
│               │   ├── errors.toml
│               │   └── ports.toml
│               ├── dependency_owner/ (3 files)
│               │   ├── tier1_facade.toml
│               │   ├── tier2_own_derive.toml
│               │   └── tier3_macro_rules.toml
│               ├── domain/ (17 files)
│               │   ├── interfaces/ (6 files)
│               │   │   ├── business_contracts.toml
│               │   │   ├── business_factories.toml
│               │   │   ├── repositories.toml
│               │   │   ├── services.toml
│               │   │   ├── technical_contracts.toml
│               │   │   └── technical_factories.toml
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
│               ├── infrastructure/ (9 files)
│               │   ├── models/ (2 files)
│               │   │   ├── config.toml
│               │   │   └── persistence.toml
│               │   ├── services/ (2 files)
│               │   │   ├── clients.toml
│               │   │   └── factories.toml
│               │   ├── actors.toml
│               │   ├── adapters.toml
│               │   ├── constants.toml
│               │   ├── fakes.toml
│               │   └── repositories.toml
│               └── presentation/ (14 files)
│                   ├── commands/ (5 files)
│                   │   ├── args.toml
│                   │   ├── errors.toml
│                   │   ├── handlers.toml
│                   │   ├── printers.toml
│                   │   └── readers.toml
│                   ├── endpoints/ (2 files)
│                   │   ├── controllers.toml
│                   │   └── handlers.toml
│                   ├── responses/ (2 files)
│                   │   ├── errors.toml
│                   │   └── responses.toml
│                   ├── constants.toml
│                   ├── extractors.toml
│                   ├── middleware.toml
│                   ├── requests.toml
│                   └── websocket.toml
├── comment-structures/ (520 files)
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
│   ├── modules/ (255 files)
│   │   └── _template/ (255 files)
│   │       ├── application/ (55 files)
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
│   │       │   ├── orchestration/ (12 files)
│   │       │   │   ├── handlers/ (5 files)
│   │       │   │   │   ├── impl.toml
│   │       │   │   │   ├── inline-field.toml
│   │       │   │   │   ├── method.toml
│   │       │   │   │   ├── module.toml
│   │       │   │   │   └── struct.toml
│   │       │   │   └── services/ (7 files)
│   │       │   │       ├── impl-constant.toml
│   │       │   │       ├── impl.toml
│   │       │   │       ├── inline-field.toml
│   │       │   │       ├── method.toml
│   │       │   │       ├── module.toml
│   │       │   │       ├── struct.toml
│   │       │   │       └── trait_impl.toml
│   │       │   ├── ports/ (4 files)
│   │       │   │   ├── enum.toml
│   │       │   │   ├── method.toml
│   │       │   │   ├── module.toml
│   │       │   │   └── trait.toml
│   │       │   └── transformation/ (16 files)
│   │       │       ├── factories/ (5 files)
│   │       │       │   ├── impl.toml
│   │       │       │   ├── inline-field.toml
│   │       │       │   ├── method.toml
│   │       │       │   ├── module.toml
│   │       │       │   └── struct.toml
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
│   │       ├── domain/ (85 files)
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
│   │       │   ├── interfaces/ (18 files)
│   │       │   │   ├── business_contracts/ (3 files)
│   │       │   │   │   ├── method.toml
│   │       │   │   │   ├── module.toml
│   │       │   │   │   └── trait.toml
│   │       │   │   ├── business_factories/ (3 files)
│   │       │   │   │   ├── method.toml
│   │       │   │   │   ├── module.toml
│   │       │   │   │   └── trait.toml
│   │       │   │   ├── repositories/ (3 files)
│   │       │   │   │   ├── method.toml
│   │       │   │   │   ├── module.toml
│   │       │   │   │   └── trait.toml
│   │       │   │   ├── services/ (3 files)
│   │       │   │   │   ├── method.toml
│   │       │   │   │   ├── module.toml
│   │       │   │   │   └── trait.toml
│   │       │   │   ├── technical_contracts/ (3 files)
│   │       │   │   │   ├── method.toml
│   │       │   │   │   ├── module.toml
│   │       │   │   │   └── trait.toml
│   │       │   │   └── technical_factories/ (3 files)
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
│   │       ├── infrastructure/ (47 files)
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
│   │       │   ├── fakes/ (5 files)
│   │       │   │   ├── impl.toml
│   │       │   │   ├── method.toml
│   │       │   │   ├── module.toml
│   │       │   │   ├── struct.toml
│   │       │   │   └── trait_impl.toml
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
│   │       │   └── services/ (12 files)
│   │       │       ├── clients/ (7 files)
│   │       │       │   ├── impl-constant.toml
│   │       │       │   ├── impl.toml
│   │       │       │   ├── inline-field.toml
│   │       │       │   ├── method.toml
│   │       │       │   ├── module.toml
│   │       │       │   ├── struct.toml
│   │       │       │   └── trait_impl.toml
│   │       │       └── factories/ (5 files)
│   │       │           ├── impl.toml
│   │       │           ├── inline-field.toml
│   │       │           ├── method.toml
│   │       │           ├── module.toml
│   │       │           └── struct.toml
│   │       └── presentation/ (68 files)
│   │           ├── commands/ (30 files)
│   │           │   ├── args/ (6 files)
│   │           │   │   ├── function.toml
│   │           │   │   ├── impl.toml
│   │           │   │   ├── inline-field.toml
│   │           │   │   ├── method.toml
│   │           │   │   ├── module.toml
│   │           │   │   └── struct.toml
│   │           │   ├── errors/ (4 files)
│   │           │   │   ├── enum.toml
│   │           │   │   ├── impl.toml
│   │           │   │   ├── inline-variant.toml
│   │           │   │   └── module.toml
│   │           │   ├── handlers/ (5 files)
│   │           │   │   ├── impl.toml
│   │           │   │   ├── inline-field.toml
│   │           │   │   ├── method.toml
│   │           │   │   ├── module.toml
│   │           │   │   └── struct.toml
│   │           │   ├── printers/ (8 files)
│   │           │   │   ├── enum.toml
│   │           │   │   ├── impl.toml
│   │           │   │   ├── inline-field.toml
│   │           │   │   ├── inline-variant.toml
│   │           │   │   ├── method.toml
│   │           │   │   ├── module.toml
│   │           │   │   ├── struct.toml
│   │           │   │   └── trait_impl.toml
│   │           │   └── readers/ (7 files)
│   │           │       ├── enum.toml
│   │           │       ├── impl.toml
│   │           │       ├── inline-field.toml
│   │           │       ├── inline-variant.toml
│   │           │       ├── method.toml
│   │           │       ├── module.toml
│   │           │       └── struct.toml
│   │           ├── constants/ (3 files)
│   │           │   ├── inline-constant.toml
│   │           │   ├── module.toml
│   │           │   └── struct.toml
│   │           ├── endpoints/ (10 files)
│   │           │   ├── controllers/ (5 files)
│   │           │   │   ├── impl.toml
│   │           │   │   ├── inline-field.toml
│   │           │   │   ├── method.toml
│   │           │   │   ├── module.toml
│   │           │   │   └── struct.toml
│   │           │   └── handlers/ (5 files)
│   │           │       ├── impl.toml
│   │           │       ├── inline-field.toml
│   │           │       ├── method.toml
│   │           │       ├── module.toml
│   │           │       └── struct.toml
│   │           ├── extractors/ (4 files)
│   │           │   ├── impl.toml
│   │           │   ├── inline-field.toml
│   │           │   ├── module.toml
│   │           │   └── struct.toml
│   │           ├── middleware/ (5 files)
│   │           │   ├── impl.toml
│   │           │   ├── inline-field.toml
│   │           │   ├── method.toml
│   │           │   ├── module.toml
│   │           │   └── struct.toml
│   │           ├── requests/ (4 files)
│   │           │   ├── impl.toml
│   │           │   ├── inline-field.toml
│   │           │   ├── module.toml
│   │           │   └── struct.toml
│   │           ├── responses/ (7 files)
│   │           │   ├── errors/ (4 files)
│   │           │   │   ├── impl.toml
│   │           │   │   ├── inline-field.toml
│   │           │   │   ├── module.toml
│   │           │   │   └── struct.toml
│   │           │   └── responses/ (3 files)
│   │           │       ├── inline-field.toml
│   │           │       ├── module.toml
│   │           │       └── struct.toml
│   │           └── websocket/ (5 files)
│   │               ├── function.toml
│   │               ├── impl.toml
│   │               ├── method.toml
│   │               ├── module.toml
│   │               └── struct.toml
│   └── shared/ (255 files)
│       └── _template/ (255 files)
│           ├── application/ (55 files)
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
│           │   ├── orchestration/ (12 files)
│           │   │   ├── handlers/ (5 files)
│           │   │   │   ├── impl.toml
│           │   │   │   ├── inline-field.toml
│           │   │   │   ├── method.toml
│           │   │   │   ├── module.toml
│           │   │   │   └── struct.toml
│           │   │   └── services/ (7 files)
│           │   │       ├── impl-constant.toml
│           │   │       ├── impl.toml
│           │   │       ├── inline-field.toml
│           │   │       ├── method.toml
│           │   │       ├── module.toml
│           │   │       ├── struct.toml
│           │   │       └── trait_impl.toml
│           │   ├── ports/ (4 files)
│           │   │   ├── enum.toml
│           │   │   ├── method.toml
│           │   │   ├── module.toml
│           │   │   └── trait.toml
│           │   └── transformation/ (16 files)
│           │       ├── factories/ (5 files)
│           │       │   ├── impl.toml
│           │       │   ├── inline-field.toml
│           │       │   ├── method.toml
│           │       │   ├── module.toml
│           │       │   └── struct.toml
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
│           ├── domain/ (85 files)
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
│           │   ├── interfaces/ (18 files)
│           │   │   ├── business_contracts/ (3 files)
│           │   │   │   ├── method.toml
│           │   │   │   ├── module.toml
│           │   │   │   └── trait.toml
│           │   │   ├── business_factories/ (3 files)
│           │   │   │   ├── method.toml
│           │   │   │   ├── module.toml
│           │   │   │   └── trait.toml
│           │   │   ├── repositories/ (3 files)
│           │   │   │   ├── method.toml
│           │   │   │   ├── module.toml
│           │   │   │   └── trait.toml
│           │   │   ├── services/ (3 files)
│           │   │   │   ├── method.toml
│           │   │   │   ├── module.toml
│           │   │   │   └── trait.toml
│           │   │   ├── technical_contracts/ (3 files)
│           │   │   │   ├── method.toml
│           │   │   │   ├── module.toml
│           │   │   │   └── trait.toml
│           │   │   └── technical_factories/ (3 files)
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
│           ├── infrastructure/ (47 files)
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
│           │   ├── fakes/ (5 files)
│           │   │   ├── impl.toml
│           │   │   ├── method.toml
│           │   │   ├── module.toml
│           │   │   ├── struct.toml
│           │   │   └── trait_impl.toml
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
│           │   └── services/ (12 files)
│           │       ├── clients/ (7 files)
│           │       │   ├── impl-constant.toml
│           │       │   ├── impl.toml
│           │       │   ├── inline-field.toml
│           │       │   ├── method.toml
│           │       │   ├── module.toml
│           │       │   ├── struct.toml
│           │       │   └── trait_impl.toml
│           │       └── factories/ (5 files)
│           │           ├── impl.toml
│           │           ├── inline-field.toml
│           │           ├── method.toml
│           │           ├── module.toml
│           │           └── struct.toml
│           └── presentation/ (68 files)
│               ├── commands/ (30 files)
│               │   ├── args/ (6 files)
│               │   │   ├── function.toml
│               │   │   ├── impl.toml
│               │   │   ├── inline-field.toml
│               │   │   ├── method.toml
│               │   │   ├── module.toml
│               │   │   └── struct.toml
│               │   ├── errors/ (4 files)
│               │   │   ├── enum.toml
│               │   │   ├── impl.toml
│               │   │   ├── inline-variant.toml
│               │   │   └── module.toml
│               │   ├── handlers/ (5 files)
│               │   │   ├── impl.toml
│               │   │   ├── inline-field.toml
│               │   │   ├── method.toml
│               │   │   ├── module.toml
│               │   │   └── struct.toml
│               │   ├── printers/ (8 files)
│               │   │   ├── enum.toml
│               │   │   ├── impl.toml
│               │   │   ├── inline-field.toml
│               │   │   ├── inline-variant.toml
│               │   │   ├── method.toml
│               │   │   ├── module.toml
│               │   │   ├── struct.toml
│               │   │   └── trait_impl.toml
│               │   └── readers/ (7 files)
│               │       ├── enum.toml
│               │       ├── impl.toml
│               │       ├── inline-field.toml
│               │       ├── inline-variant.toml
│               │       ├── method.toml
│               │       ├── module.toml
│               │       └── struct.toml
│               ├── constants/ (3 files)
│               │   ├── inline-constant.toml
│               │   ├── module.toml
│               │   └── struct.toml
│               ├── endpoints/ (10 files)
│               │   ├── controllers/ (5 files)
│               │   │   ├── impl.toml
│               │   │   ├── inline-field.toml
│               │   │   ├── method.toml
│               │   │   ├── module.toml
│               │   │   └── struct.toml
│               │   └── handlers/ (5 files)
│               │       ├── impl.toml
│               │       ├── inline-field.toml
│               │       ├── method.toml
│               │       ├── module.toml
│               │       └── struct.toml
│               ├── extractors/ (4 files)
│               │   ├── impl.toml
│               │   ├── inline-field.toml
│               │   ├── module.toml
│               │   └── struct.toml
│               ├── middleware/ (5 files)
│               │   ├── impl.toml
│               │   ├── inline-field.toml
│               │   ├── method.toml
│               │   ├── module.toml
│               │   └── struct.toml
│               ├── requests/ (4 files)
│               │   ├── impl.toml
│               │   ├── inline-field.toml
│               │   ├── module.toml
│               │   └── struct.toml
│               ├── responses/ (7 files)
│               │   ├── errors/ (4 files)
│               │   │   ├── impl.toml
│               │   │   ├── inline-field.toml
│               │   │   ├── module.toml
│               │   │   └── struct.toml
│               │   └── responses/ (3 files)
│               │       ├── inline-field.toml
│               │       ├── module.toml
│               │       └── struct.toml
│               └── websocket/ (5 files)
│                   ├── function.toml
│                   ├── impl.toml
│                   ├── method.toml
│                   ├── module.toml
│                   └── struct.toml
├── compliance-test-prompts-for-llm-agent/ (1 files)
│   └── design-rules-compliance-prompts.md
├── design-rules/ (93 files)
│   ├── _cross_cutting/ (38 files)
│   │   ├── boundaries/ (4 files)
│   │   │   ├── model-opacity.toml
│   │   │   ├── server-tools.toml
│   │   │   ├── wire-contract.toml
│   │   │   └── worker-boundary.toml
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
│   │   ├── naming/ (3 files)
│   │   │   ├── file-naming.toml
│   │   │   ├── function-naming.toml
│   │   │   └── type-naming.toml
│   │   ├── organization/ (4 files)
│   │   │   ├── folder-structure-rules.toml
│   │   │   ├── module-communication.toml
│   │   │   ├── new-project-setup.toml
│   │   │   └── shared-vs-modules.toml
│   │   ├── patterns/ (5 files)
│   │   │   ├── async-patterns.toml
│   │   │   ├── builder-pattern.toml
│   │   │   ├── factory-pattern.toml
│   │   │   ├── repository-pattern.toml
│   │   │   └── strategy-pattern.toml
│   │   ├── type-system/ (2 files)
│   │   │   ├── newtype-pattern.toml
│   │   │   └── phantom-types.toml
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
│   ├── application/ (12 files)
│   │   ├── messages/ (2 files)
│   │   │   ├── commands.toml
│   │   │   └── queries.toml
│   │   ├── orchestration/ (2 files)
│   │   │   ├── handlers.toml
│   │   │   └── services.toml
│   │   ├── transformation/ (3 files)
│   │   │   ├── factories.toml
│   │   │   ├── mappers.toml
│   │   │   └── validators.toml
│   │   ├── _application_layer_rules.toml
│   │   ├── constants.toml
│   │   ├── dtos.toml
│   │   ├── errors.toml
│   │   └── ports.toml
│   ├── domain/ (18 files)
│   │   ├── interfaces/ (6 files)
│   │   │   ├── business_contracts.toml
│   │   │   ├── business_factories.toml
│   │   │   ├── repositories.toml
│   │   │   ├── services.toml
│   │   │   ├── technical_contracts.toml
│   │   │   └── technical_factories.toml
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
│   ├── infrastructure/ (10 files)
│   │   ├── models/ (2 files)
│   │   │   ├── config.toml
│   │   │   └── persistence.toml
│   │   ├── services/ (2 files)
│   │   │   ├── clients.toml
│   │   │   └── factories.toml
│   │   ├── _infrastructure_layer_rules.toml
│   │   ├── actors.toml
│   │   ├── adapters.toml
│   │   ├── constants.toml
│   │   ├── fakes.toml
│   │   └── repositories.toml
│   └── presentation/ (15 files)
│       ├── commands/ (5 files)
│       │   ├── args.toml
│       │   ├── errors.toml
│       │   ├── handlers.toml
│       │   ├── printers.toml
│       │   └── readers.toml
│       ├── endpoints/ (2 files)
│       │   ├── controllers.toml
│       │   └── handlers.toml
│       ├── responses/ (2 files)
│       │   ├── errors.toml
│       │   └── responses.toml
│       ├── _presentation_layer_rules.toml
│       ├── constants.toml
│       ├── extractors.toml
│       ├── middleware.toml
│       ├── requests.toml
│       └── websocket.toml
└── folder-structures/ (54 files)
    ├── application/ (11 files)
    │   ├── messages/ (2 files)
    │   │   ├── commands.toml
    │   │   └── queries.toml
    │   ├── orchestration/ (2 files)
    │   │   ├── handlers.toml
    │   │   └── services.toml
    │   ├── transformation/ (3 files)
    │   │   ├── factories.toml
    │   │   ├── mappers.toml
    │   │   └── validators.toml
    │   ├── constants.toml
    │   ├── dtos.toml
    │   ├── errors.toml
    │   └── ports.toml
    ├── domain/ (17 files)
    │   ├── interfaces/ (6 files)
    │   │   ├── business_contracts.toml
    │   │   ├── business_factories.toml
    │   │   ├── repositories.toml
    │   │   ├── services.toml
    │   │   ├── technical_contracts.toml
    │   │   └── technical_factories.toml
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
    ├── infrastructure/ (9 files)
    │   ├── models/ (2 files)
    │   │   ├── config.toml
    │   │   └── persistence.toml
    │   ├── services/ (2 files)
    │   │   ├── clients.toml
    │   │   └── factories.toml
    │   ├── actors.toml
    │   ├── adapters.toml
    │   ├── constants.toml
    │   ├── fakes.toml
    │   └── repositories.toml
    ├── presentation/ (14 files)
    │   ├── commands/ (5 files)
    │   │   ├── args.toml
    │   │   ├── errors.toml
    │   │   ├── handlers.toml
    │   │   ├── printers.toml
    │   │   └── readers.toml
    │   ├── endpoints/ (2 files)
    │   │   ├── controllers.toml
    │   │   └── handlers.toml
    │   ├── responses/ (2 files)
    │   │   ├── errors.toml
    │   │   └── responses.toml
    │   ├── constants.toml
    │   ├── extractors.toml
    │   ├── middleware.toml
    │   ├── requests.toml
    │   └── websocket.toml
    ├── composition_root.toml
    ├── dependency_owner.toml
    └── xtask.toml
```
