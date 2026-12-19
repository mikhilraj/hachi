# `typescript-sdk/` — file structure

Generated from the tree on disk. **99 files**: folder-structures 19, design-rules 22, code-structures 17, comment-structures 40, compliance 1.

```text
typescript-sdk/ (99 files)
├── code-structures/ (17 files)
│   └── typescript/ (17 files)
│       ├── composition_root/ (1 files)
│       │   └── composition.toml
│       ├── kernel/ (1 files)
│       │   └── kernel_types.toml
│       ├── modules/ (7 files)
│       │   └── _template/ (7 files)
│       │       ├── api/ (1 files)
│       │       │   └── surfaces/ (1 files)
│       │       │       └── surface.toml
│       │       ├── application/ (2 files)
│       │       │   ├── errors/ (1 files)
│       │       │   │   └── error.toml
│       │       │   └── orchestration/ (1 files)
│       │       │       └── use_case.toml
│       │       ├── domain/ (3 files)
│       │       │   ├── errors/ (1 files)
│       │       │   │   └── error.toml
│       │       │   ├── interfaces/ (1 files)
│       │       │   │   └── port.toml
│       │       │   └── models/ (1 files)
│       │       │       └── entity.toml
│       │       └── infrastructure/ (1 files)
│       │           └── adapters/ (1 files)
│       │               └── adapter.toml
│       └── shared/ (8 files)
│           └── _template/ (8 files)
│               ├── api/ (1 files)
│               │   └── surfaces/ (1 files)
│               │       └── surface.toml
│               ├── application/ (2 files)
│               │   ├── errors/ (1 files)
│               │   │   └── error.toml
│               │   └── orchestration/ (1 files)
│               │       └── use_case.toml
│               ├── dependency_owner/ (1 files)
│               │   └── owner_module.toml
│               ├── domain/ (3 files)
│               │   ├── errors/ (1 files)
│               │   │   └── error.toml
│               │   ├── interfaces/ (1 files)
│               │   │   └── port.toml
│               │   └── models/ (1 files)
│               │       └── entity.toml
│               └── infrastructure/ (1 files)
│                   └── adapters/ (1 files)
│                       └── adapter.toml
├── comment-structures/ (40 files)
│   ├── comment-conventions/ (2 files)
│   │   ├── formatting.toml
│   │   └── none-vs-na.toml
│   ├── composition_root/ (2 files)
│   │   ├── file.toml
│   │   └── function.toml
│   ├── kernel/ (2 files)
│   │   ├── file.toml
│   │   └── type.toml
│   ├── modules/ (17 files)
│   │   └── _template/ (17 files)
│   │       ├── api/ (3 files)
│   │       │   └── surfaces/ (3 files)
│   │       │       ├── file.toml
│   │       │       ├── method.toml
│   │       │       └── type.toml
│   │       ├── application/ (5 files)
│   │       │   ├── errors/ (2 files)
│   │       │   │   ├── file.toml
│   │       │   │   └── type.toml
│   │       │   └── orchestration/ (3 files)
│   │       │       ├── file.toml
│   │       │       ├── method.toml
│   │       │       └── type.toml
│   │       ├── domain/ (6 files)
│   │       │   ├── errors/ (2 files)
│   │       │   │   ├── file.toml
│   │       │   │   └── union.toml
│   │       │   ├── interfaces/ (2 files)
│   │       │   │   ├── file.toml
│   │       │   │   └── type.toml
│   │       │   └── models/ (2 files)
│   │       │       ├── file.toml
│   │       │       └── type.toml
│   │       └── infrastructure/ (3 files)
│   │           └── adapters/ (3 files)
│   │               ├── file.toml
│   │               ├── method.toml
│   │               └── type.toml
│   └── shared/ (17 files)
│       └── _template/ (17 files)
│           ├── api/ (3 files)
│           │   └── surfaces/ (3 files)
│           │       ├── file.toml
│           │       ├── method.toml
│           │       └── type.toml
│           ├── application/ (5 files)
│           │   ├── errors/ (2 files)
│           │   │   ├── file.toml
│           │   │   └── type.toml
│           │   └── orchestration/ (3 files)
│           │       ├── file.toml
│           │       ├── method.toml
│           │       └── type.toml
│           ├── domain/ (6 files)
│           │   ├── errors/ (2 files)
│           │   │   ├── file.toml
│           │   │   └── union.toml
│           │   ├── interfaces/ (2 files)
│           │   │   ├── file.toml
│           │   │   └── type.toml
│           │   └── models/ (2 files)
│           │       ├── file.toml
│           │       └── type.toml
│           └── infrastructure/ (3 files)
│               └── adapters/ (3 files)
│                   ├── file.toml
│                   ├── method.toml
│                   └── type.toml
├── compliance-test-prompts-for-llm-agent/ (1 files)
│   └── design-rules-compliance-prompts.md
├── design-rules/ (22 files)
│   ├── _cross_cutting/ (9 files)
│   │   ├── ambient-globals.toml
│   │   ├── comment-conventions.toml
│   │   ├── error-handling.toml
│   │   ├── external-dependencies.toml
│   │   ├── file-naming.toml
│   │   ├── layer-dependencies.toml
│   │   ├── public-api-baseline.toml
│   │   ├── separation-of-concerns.toml
│   │   └── testing-strategy.toml
│   ├── api/ (3 files)
│   │   ├── _api_layer_rules.toml
│   │   ├── errors.toml
│   │   └── surfaces.toml
│   ├── application/ (3 files)
│   │   ├── _application_layer_rules.toml
│   │   ├── errors.toml
│   │   └── orchestration.toml
│   ├── domain/ (4 files)
│   │   ├── _domain_layer_rules.toml
│   │   ├── errors.toml
│   │   ├── interfaces.toml
│   │   └── models.toml
│   └── infrastructure/ (3 files)
│       ├── _infrastructure_layer_rules.toml
│       ├── transport.toml
│       └── wasm-bridge.toml
└── folder-structures/ (19 files)
    ├── api/ (3 files)
    │   ├── constants.toml
    │   ├── errors.toml
    │   └── surfaces.toml
    ├── application/ (4 files)
    │   ├── constants.toml
    │   ├── dtos.toml
    │   ├── errors.toml
    │   └── orchestration.toml
    ├── domain/ (4 files)
    │   ├── constants.toml
    │   ├── errors.toml
    │   ├── interfaces.toml
    │   └── models.toml
    ├── infrastructure/ (4 files)
    │   ├── adapters.toml
    │   ├── constants.toml
    │   ├── transport.toml
    │   └── wasm-bridge.toml
    ├── composition_root.toml
    ├── dependency_owner.toml
    ├── kernel.toml
    └── workspace.toml
```
