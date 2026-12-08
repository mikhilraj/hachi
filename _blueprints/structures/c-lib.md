# `c-lib/` — file structure

Generated from the tree on disk. **176 files**: folder-structures 20, design-rules 61, code-structures 30, comment-structures 64, compliance 1.

```text
c-lib/ (176 files)
├── code-structures/ (30 files)
│   └── c/ (30 files)
│       ├── modules/ (12 files)
│       │   └── _template/ (12 files)
│       │       ├── abi/ (4 files)
│       │       │   ├── callbacks.toml
│       │       │   ├── functions.toml
│       │       │   ├── handles.toml
│       │       │   └── vocabulary.toml
│       │       ├── examples/ (1 files)
│       │       │   └── hosts.toml
│       │       ├── native/ (4 files)
│       │       │   ├── constants.toml
│       │       │   ├── headers.toml
│       │       │   ├── internal_headers.toml
│       │       │   └── units.toml
│       │       └── verification/ (3 files)
│       │           ├── abi_tests.toml
│       │           ├── fuzz_harnesses.toml
│       │           └── unit_tests.toml
│       └── shared/ (18 files)
│           └── _template/ (18 files)
│               ├── abi/ (4 files)
│               │   ├── buffers.toml
│               │   ├── header.toml
│               │   ├── status.toml
│               │   └── version.toml
│               ├── native/ (5 files)
│               │   └── support/ (5 files)
│               │       ├── assert.toml
│               │       ├── checked.toml
│               │       ├── compiler.toml
│               │       ├── span.toml
│               │       └── status.toml
│               ├── toolchain/ (6 files)
│               │   ├── clang_format.toml
│               │   ├── clang_tidy.toml
│               │   ├── cmakelists.toml
│               │   ├── flags_cmake.toml
│               │   ├── flags_txt.toml
│               │   └── versions.toml
│               └── verification/ (3 files)
│                   ├── abi_test_cpp.toml
│                   ├── check_exports.toml
│                   └── support.toml
├── comment-structures/ (64 files)
│   ├── _fallback/ (1 files)
│   │   └── module.toml
│   ├── modules/ (36 files)
│   │   └── _template/ (36 files)
│   │       ├── abi/ (12 files)
│   │       │   ├── callbacks/ (4 files)
│   │       │   │   ├── inline-field.toml
│   │       │   │   ├── method.toml
│   │       │   │   ├── struct.toml
│   │       │   │   └── typedef.toml
│   │       │   ├── functions/ (1 files)
│   │       │   │   └── method.toml
│   │       │   ├── handles/ (2 files)
│   │       │   │   ├── method.toml
│   │       │   │   └── typedef.toml
│   │       │   └── vocabulary/ (5 files)
│   │       │       ├── enum.toml
│   │       │       ├── inline-field.toml
│   │       │       ├── inline-variant.toml
│   │       │       ├── struct.toml
│   │       │       └── typedef.toml
│   │       ├── examples/ (3 files)
│   │       │   └── hosts/ (3 files)
│   │       │       ├── function.toml
│   │       │       ├── module.toml
│   │       │       └── struct.toml
│   │       ├── native/ (18 files)
│   │       │   ├── constants/ (4 files)
│   │       │   │   ├── enum.toml
│   │       │   │   ├── inline-constant.toml
│   │       │   │   ├── inline-variant.toml
│   │       │   │   └── module.toml
│   │       │   ├── headers/ (5 files)
│   │       │   │   ├── function.toml
│   │       │   │   ├── inline-field.toml
│   │       │   │   ├── module.toml
│   │       │   │   ├── struct.toml
│   │       │   │   └── typedef.toml
│   │       │   ├── internal_headers/ (5 files)
│   │       │   │   ├── function.toml
│   │       │   │   ├── inline-field.toml
│   │       │   │   ├── macro.toml
│   │       │   │   ├── module.toml
│   │       │   │   └── struct.toml
│   │       │   └── units/ (4 files)
│   │       │       ├── function.toml
│   │       │       ├── inline-field.toml
│   │       │       ├── module.toml
│   │       │       └── struct.toml
│   │       └── verification/ (3 files)
│   │           ├── abi_tests/ (1 files)
│   │           │   └── module.toml
│   │           ├── fuzz_harnesses/ (1 files)
│   │           │   └── module.toml
│   │           └── unit_tests/ (1 files)
│   │               └── module.toml
│   └── shared/ (27 files)
│       └── _template/ (27 files)
│           ├── abi/ (9 files)
│           │   ├── buffers/ (3 files)
│           │   │   ├── function.toml
│           │   │   ├── inline-field.toml
│           │   │   └── struct.toml
│           │   ├── header/ (1 files)
│           │   │   └── module.toml
│           │   ├── status/ (3 files)
│           │   │   ├── enum.toml
│           │   │   ├── function.toml
│           │   │   └── inline-variant.toml
│           │   └── version/ (2 files)
│           │       ├── function.toml
│           │       └── inline-constant.toml
│           ├── native/ (14 files)
│           │   └── support/ (14 files)
│           │       ├── assert/ (2 files)
│           │       │   ├── macro.toml
│           │       │   └── module.toml
│           │       ├── checked/ (2 files)
│           │       │   ├── function.toml
│           │       │   └── module.toml
│           │       ├── compiler/ (2 files)
│           │       │   ├── macro.toml
│           │       │   └── module.toml
│           │       ├── span/ (4 files)
│           │       │   ├── function.toml
│           │       │   ├── inline-field.toml
│           │       │   ├── module.toml
│           │       │   └── struct.toml
│           │       └── status/ (4 files)
│           │           ├── enum.toml
│           │           ├── inline-variant.toml
│           │           ├── module.toml
│           │           └── typedef.toml
│           └── verification/ (4 files)
│               ├── abi_test_cpp/ (1 files)
│               │   └── module.toml
│               └── support/ (3 files)
│                   ├── function.toml
│                   ├── macro.toml
│                   └── module.toml
├── compliance-test-prompts-for-llm-agent/ (1 files)
│   └── design-rules-compliance-prompts.md
├── design-rules/ (61 files)
│   ├── _cross_cutting/ (39 files)
│   │   ├── comment-conventions/ (5 files)
│   │   │   ├── date-format.toml
│   │   │   ├── formatting.toml
│   │   │   ├── inline-comments.toml
│   │   │   ├── none-vs-na.toml
│   │   │   └── prefixes.toml
│   │   ├── dependencies/ (4 files)
│   │   │   ├── external-dependencies.toml
│   │   │   ├── external-dependency-wrapping.toml
│   │   │   ├── toolchain-versions.toml
│   │   │   └── toolchain.toml
│   │   ├── error-handling/ (4 files)
│   │   │   ├── error-propagation.toml
│   │   │   ├── native-status.toml
│   │   │   ├── panic-boundary.toml
│   │   │   └── status-codes.toml
│   │   ├── naming/ (4 files)
│   │   │   ├── file-naming.toml
│   │   │   ├── function-naming.toml
│   │   │   ├── macro-naming.toml
│   │   │   └── type-naming.toml
│   │   ├── organization/ (5 files)
│   │   │   ├── folder-structure-rules.toml
│   │   │   ├── hot-path-admission.toml
│   │   │   ├── module-communication.toml
│   │   │   ├── new-project-setup.toml
│   │   │   └── shared-vs-modules.toml
│   │   ├── patterns/ (4 files)
│   │   │   ├── callback-registration.toml
│   │   │   ├── caller-allocated-state.toml
│   │   │   ├── opaque-handle.toml
│   │   │   └── out-parameter.toml
│   │   ├── type-system/ (2 files)
│   │   │   ├── fixed-width-types.toml
│   │   │   └── struct-layout.toml
│   │   ├── validation/ (3 files)
│   │   │   ├── argument-validation.toml
│   │   │   ├── bounds-checking.toml
│   │   │   └── utf8-strings.toml
│   │   ├── abi-stability.toml
│   │   ├── constants-placement.toml
│   │   ├── layer-dependencies.toml
│   │   ├── memory-ownership.toml
│   │   ├── no-inline-literals.toml
│   │   ├── primitive-wrapping.toml
│   │   ├── separation-of-concerns.toml
│   │   └── thread-safety.toml
│   ├── abi/ (9 files)
│   │   ├── _abi_layer_rules.toml
│   │   ├── buffers.toml
│   │   ├── callbacks.toml
│   │   ├── functions.toml
│   │   ├── handles.toml
│   │   ├── header.toml
│   │   ├── status.toml
│   │   ├── version.toml
│   │   └── vocabulary.toml
│   ├── examples/ (2 files)
│   │   ├── _examples_layer_rules.toml
│   │   └── hosts.toml
│   ├── native/ (6 files)
│   │   ├── _native_layer_rules.toml
│   │   ├── constants.toml
│   │   ├── headers.toml
│   │   ├── internal_headers.toml
│   │   ├── support.toml
│   │   └── units.toml
│   └── verification/ (5 files)
│       ├── _verification_layer_rules.toml
│       ├── abi_tests.toml
│       ├── fuzz_harnesses.toml
│       ├── support.toml
│       └── unit_tests.toml
└── folder-structures/ (20 files)
    ├── abi/ (8 files)
    │   ├── buffers.toml
    │   ├── callbacks.toml
    │   ├── functions.toml
    │   ├── handles.toml
    │   ├── header.toml
    │   ├── status.toml
    │   ├── version.toml
    │   └── vocabulary.toml
    ├── examples/ (1 files)
    │   └── hosts.toml
    ├── native/ (5 files)
    │   ├── constants.toml
    │   ├── headers.toml
    │   ├── internal_headers.toml
    │   ├── support.toml
    │   └── units.toml
    ├── verification/ (4 files)
    │   ├── abi_tests.toml
    │   ├── fuzz_harnesses.toml
    │   ├── support.toml
    │   └── unit_tests.toml
    ├── rust_side.toml
    └── toolchain.toml
```
