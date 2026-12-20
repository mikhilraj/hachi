# `c-sdk/` — file structure

Generated from the tree on disk. **107 files**: folder-structures 19, design-rules 22, code-structures 25, comment-structures 40, compliance 1.

```text
c-sdk/ (107 files)
├── code-structures/ (25 files)
│   └── c/ (25 files)
│       ├── composition_root/ (3 files)
│       │   ├── composition.toml
│       │   ├── composition_impl.toml
│       │   └── umbrella.toml
│       ├── kernel/ (1 files)
│       │   └── kernel_types.toml
│       ├── modules/ (10 files)
│       │   └── _template/ (10 files)
│       │       ├── api/ (3 files)
│       │       │   └── surfaces/ (3 files)
│       │       │       ├── surface.toml
│       │       │       ├── surface_impl.toml
│       │       │       └── surface_internal.toml
│       │       ├── application/ (3 files)
│       │       │   ├── errors/ (1 files)
│       │       │   │   └── error.toml
│       │       │   └── orchestration/ (2 files)
│       │       │       ├── load_resource.toml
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
│       └── shared/ (11 files)
│           └── _template/ (11 files)
│               ├── api/ (3 files)
│               │   └── surfaces/ (3 files)
│               │       ├── surface.toml
│               │       ├── surface_impl.toml
│               │       └── surface_internal.toml
│               ├── application/ (3 files)
│               │   ├── errors/ (1 files)
│               │   │   └── error.toml
│               │   └── orchestration/ (2 files)
│               │       ├── load_resource.toml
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
│   │       │   │   ├── enum.toml
│   │       │   │   └── file.toml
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
│           │   │   ├── enum.toml
│           │   │   └── file.toml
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
│   │   ├── abi-stability.toml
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
│       ├── storage.toml
│       └── transport.toml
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
    │   ├── storage.toml
    │   └── transport.toml
    ├── composition_root.toml
    ├── dependency_owner.toml
    ├── kernel.toml
    └── workspace.toml
```
