# `react-web/` — file structure

Generated from the tree on disk. **296 files**: folder-structures 36, design-rules 52, code-structures 52, comment-structures 155, compliance 1.

```text
react-web/ (296 files)
├── code-structures/ (52 files)
│   └── typescript/ (52 files)
│       ├── api-client/ (8 files)
│       │   └── _template/ (8 files)
│       │       ├── client.toml
│       │       ├── errors.toml
│       │       ├── headers.toml
│       │       ├── paths.toml
│       │       ├── retry.toml
│       │       ├── session.toml
│       │       ├── sse.toml
│       │       └── testing.toml
│       ├── app/ (7 files)
│       │   └── _template/ (7 files)
│       │       ├── environment.toml
│       │       ├── error-boundary.toml
│       │       ├── ipc.toml
│       │       ├── oidc.toml
│       │       ├── providers.toml
│       │       ├── router.toml
│       │       └── session.toml
│       ├── audio/ (1 files)
│       │   └── _template/ (1 files)
│       │       └── audio.toml
│       ├── charts/ (2 files)
│       │   └── _template/ (2 files)
│       │       ├── chart-frame.toml
│       │       └── sparkline.toml
│       ├── entities/ (4 files)
│       │   └── _template/ (4 files)
│       │       ├── components.toml
│       │       ├── model.toml
│       │       ├── parsers.toml
│       │       └── queries.toml
│       ├── features/ (5 files)
│       │   └── _template/ (5 files)
│       │       ├── components.toml
│       │       ├── constants.toml
│       │       ├── hooks.toml
│       │       ├── stream.toml
│       │       └── validation.toml
│       ├── graphics/ (1 files)
│       │   └── _template/ (1 files)
│       │       └── adapter.toml
│       ├── i18n/ (7 files)
│       │   └── _template/ (7 files)
│       │       ├── errors.toml
│       │       ├── extension.toml
│       │       ├── format.toml
│       │       ├── format_timestamp.toml
│       │       ├── locale.toml
│       │       ├── message.toml
│       │       └── provider.toml
│       ├── routes/ (2 files)
│       │   └── _template/ (2 files)
│       │       ├── root.toml
│       │       └── route.toml
│       ├── shared/ (4 files)
│       │   └── _template/ (4 files)
│       │       ├── barrel.toml
│       │       ├── checkout.toml
│       │       ├── constants.toml
│       │       └── hooks.toml
│       ├── tests/ (3 files)
│       │   └── _template/ (3 files)
│       │       ├── component.toml
│       │       ├── e2e.toml
│       │       └── unit.toml
│       ├── ui/ (4 files)
│       │   └── _template/ (4 files)
│       │       ├── component.toml
│       │       ├── qr-code.toml
│       │       ├── story.toml
│       │       └── tokens.toml
│       ├── wasm/ (3 files)
│       │   └── _template/ (3 files)
│       │       ├── loader.toml
│       │       ├── trusted-types.toml
│       │       └── version.toml
│       └── workers/ (1 files)
│           └── _template/ (1 files)
│               └── worker.toml
├── comment-structures/ (155 files)
│   ├── api-client/ (23 files)
│   │   └── _template/ (23 files)
│   │       ├── client/ (3 files)
│   │       │   ├── file.toml
│   │       │   ├── method.toml
│   │       │   └── type.toml
│   │       ├── errors/ (4 files)
│   │       │   ├── file.toml
│   │       │   ├── function.toml
│   │       │   ├── inline-constant.toml
│   │       │   └── union.toml
│   │       ├── headers/ (2 files)
│   │       │   ├── file.toml
│   │       │   └── function.toml
│   │       ├── paths/ (2 files)
│   │       │   ├── file.toml
│   │       │   └── function.toml
│   │       ├── retry/ (3 files)
│   │       │   ├── file.toml
│   │       │   ├── function.toml
│   │       │   └── inline-constant.toml
│   │       ├── session/ (4 files)
│   │       │   ├── file.toml
│   │       │   ├── method.toml
│   │       │   ├── type.toml
│   │       │   └── union.toml
│   │       ├── sse/ (3 files)
│   │       │   ├── file.toml
│   │       │   ├── function.toml
│   │       │   └── union.toml
│   │       └── testing/ (2 files)
│   │           ├── file.toml
│   │           └── function.toml
│   ├── app/ (25 files)
│   │   └── _template/ (25 files)
│   │       ├── environment/ (3 files)
│   │       │   ├── file.toml
│   │       │   ├── function.toml
│   │       │   └── type.toml
│   │       ├── error-boundary/ (3 files)
│   │       │   ├── component.toml
│   │       │   ├── file.toml
│   │       │   └── type.toml
│   │       ├── ipc/ (5 files)
│   │       │   ├── file.toml
│   │       │   ├── function.toml
│   │       │   ├── inline-constant.toml
│   │       │   ├── type.toml
│   │       │   └── union.toml
│   │       ├── oidc/ (3 files)
│   │       │   ├── file.toml
│   │       │   ├── function.toml
│   │       │   └── type.toml
│   │       ├── providers/ (2 files)
│   │       │   ├── component.toml
│   │       │   └── file.toml
│   │       ├── router/ (4 files)
│   │       │   ├── file.toml
│   │       │   ├── function.toml
│   │       │   ├── inline-constant.toml
│   │       │   └── type.toml
│   │       └── session/ (5 files)
│   │           ├── component.toml
│   │           ├── file.toml
│   │           ├── function.toml
│   │           ├── hook.toml
│   │           └── type.toml
│   ├── audio/ (4 files)
│   │   └── _template/ (4 files)
│   │       └── audio/ (4 files)
│   │           ├── file.toml
│   │           ├── function.toml
│   │           ├── method.toml
│   │           └── type.toml
│   ├── charts/ (7 files)
│   │   └── _template/ (7 files)
│   │       ├── chart-frame/ (3 files)
│   │       │   ├── component.toml
│   │       │   ├── file.toml
│   │       │   └── type.toml
│   │       └── sparkline/ (4 files)
│   │           ├── component.toml
│   │           ├── file.toml
│   │           ├── function.toml
│   │           └── type.toml
│   ├── comment-conventions/ (2 files)
│   │   ├── formatting.toml
│   │   └── none-vs-na.toml
│   ├── composition_root/ (12 files)
│   │   ├── component.toml
│   │   ├── file.toml
│   │   ├── function.toml
│   │   ├── hook.toml
│   │   ├── inline-constant.toml
│   │   ├── inline-member.toml
│   │   ├── inline-property.toml
│   │   ├── message-entry.toml
│   │   ├── method.toml
│   │   ├── route.toml
│   │   ├── type.toml
│   │   └── union.toml
│   ├── entities/ (12 files)
│   │   └── _template/ (12 files)
│   │       ├── components/ (3 files)
│   │       │   ├── component.toml
│   │       │   ├── file.toml
│   │       │   └── type.toml
│   │       ├── model/ (2 files)
│   │       │   ├── file.toml
│   │       │   └── type.toml
│   │       ├── parsers/ (3 files)
│   │       │   ├── file.toml
│   │       │   ├── function.toml
│   │       │   └── type.toml
│   │       └── queries/ (4 files)
│   │           ├── file.toml
│   │           ├── hook.toml
│   │           ├── inline-constant.toml
│   │           └── type.toml
│   ├── features/ (14 files)
│   │   └── _template/ (14 files)
│   │       ├── components/ (3 files)
│   │       │   ├── component.toml
│   │       │   ├── file.toml
│   │       │   └── type.toml
│   │       ├── constants/ (2 files)
│   │       │   ├── file.toml
│   │       │   └── union.toml
│   │       ├── hooks/ (3 files)
│   │       │   ├── file.toml
│   │       │   ├── hook.toml
│   │       │   └── type.toml
│   │       ├── stream/ (3 files)
│   │       │   ├── file.toml
│   │       │   ├── hook.toml
│   │       │   └── type.toml
│   │       └── validation/ (3 files)
│   │           ├── file.toml
│   │           ├── function.toml
│   │           └── union.toml
│   ├── graphics/ (4 files)
│   │   └── _template/ (4 files)
│   │       └── adapter/ (4 files)
│   │           ├── file.toml
│   │           ├── function.toml
│   │           ├── type.toml
│   │           └── union.toml
│   ├── i18n/ (17 files)
│   │   └── _template/ (17 files)
│   │       ├── errors/ (2 files)
│   │       │   ├── file.toml
│   │       │   └── function.toml
│   │       ├── extension/ (5 files)
│   │       │   ├── file.toml
│   │       │   ├── function.toml
│   │       │   ├── inline-constant.toml
│   │       │   ├── type.toml
│   │       │   └── union.toml
│   │       ├── format/ (2 files)
│   │       │   ├── file.toml
│   │       │   └── function.toml
│   │       ├── locale/ (4 files)
│   │       │   ├── file.toml
│   │       │   ├── function.toml
│   │       │   ├── inline-constant.toml
│   │       │   └── type.toml
│   │       ├── message/ (1 files)
│   │       │   └── message-entry.toml
│   │       └── provider/ (3 files)
│   │           ├── component.toml
│   │           ├── file.toml
│   │           └── function.toml
│   ├── routes/ (5 files)
│   │   └── _template/ (5 files)
│   │       ├── root/ (3 files)
│   │       │   ├── component.toml
│   │       │   ├── file.toml
│   │       │   └── route.toml
│   │       └── route/ (2 files)
│   │           ├── file.toml
│   │           └── route.toml
│   ├── shared/ (9 files)
│   │   └── _template/ (9 files)
│   │       ├── barrel/ (1 files)
│   │       │   └── file.toml
│   │       ├── checkout/ (4 files)
│   │       │   ├── component.toml
│   │       │   ├── file.toml
│   │       │   ├── function.toml
│   │       │   └── type.toml
│   │       ├── constants/ (2 files)
│   │       │   ├── file.toml
│   │       │   └── union.toml
│   │       └── hooks/ (2 files)
│   │           ├── file.toml
│   │           └── hook.toml
│   ├── tests/ (3 files)
│   │   └── _template/ (3 files)
│   │       ├── component/ (1 files)
│   │       │   └── file.toml
│   │       ├── e2e/ (1 files)
│   │       │   └── file.toml
│   │       └── unit/ (1 files)
│   │           └── file.toml
│   ├── ui/ (8 files)
│   │   └── _template/ (8 files)
│   │       ├── component/ (3 files)
│   │       │   ├── component.toml
│   │       │   ├── file.toml
│   │       │   └── type.toml
│   │       ├── qr-code/ (2 files)
│   │       │   ├── component.toml
│   │       │   └── file.toml
│   │       ├── story/ (1 files)
│   │       │   └── file.toml
│   │       └── tokens/ (2 files)
│   │           ├── file.toml
│   │           └── union.toml
│   ├── wasm/ (7 files)
│   │   └── _template/ (7 files)
│   │       ├── loader/ (3 files)
│   │       │   ├── file.toml
│   │       │   ├── method.toml
│   │       │   └── type.toml
│   │       ├── trusted-types/ (2 files)
│   │       │   ├── file.toml
│   │       │   └── inline-constant.toml
│   │       └── version/ (2 files)
│   │           ├── file.toml
│   │           └── inline-constant.toml
│   └── workers/ (3 files)
│       └── _template/ (3 files)
│           └── worker/ (3 files)
│               ├── file.toml
│               ├── function.toml
│               └── union.toml
├── compliance-test-prompts-for-llm-agent/ (1 files)
│   └── design-rules-compliance-prompts.md
├── design-rules/ (52 files)
│   ├── _cross_cutting/ (17 files)
│   │   ├── accessibility.toml
│   │   ├── auth.toml
│   │   ├── error-handling.toml
│   │   ├── external-dependencies.toml
│   │   ├── feature-vs-entity.toml
│   │   ├── i18n.toml
│   │   ├── layer-dependencies.toml
│   │   ├── module-files.toml
│   │   ├── motion.toml
│   │   ├── naming.toml
│   │   ├── no-inline-literals.toml
│   │   ├── observability.toml
│   │   ├── performance-budgets.toml
│   │   ├── primitive-wrapping.toml
│   │   ├── security-headers.toml
│   │   ├── security-privacy.toml
│   │   └── testing.toml
│   ├── api-client/ (6 files)
│   │   ├── envelope.toml
│   │   ├── errors.toml
│   │   ├── idempotency.toml
│   │   ├── retries.toml
│   │   ├── session.toml
│   │   └── sse.toml
│   ├── app/ (4 files)
│   │   ├── _app_layer_rules.toml
│   │   ├── errors.toml
│   │   ├── providers.toml
│   │   └── router.toml
│   ├── entities/ (5 files)
│   │   ├── _entities_layer_rules.toml
│   │   ├── components.toml
│   │   ├── model.toml
│   │   ├── parsers.toml
│   │   └── queries.toml
│   ├── features/ (5 files)
│   │   ├── _features_layer_rules.toml
│   │   ├── components.toml
│   │   ├── constants.toml
│   │   ├── hooks.toml
│   │   └── validation.toml
│   ├── packages/ (7 files)
│   │   ├── audio.toml
│   │   ├── charts.toml
│   │   ├── generated-types.toml
│   │   ├── i18n.toml
│   │   ├── ui.toml
│   │   ├── wasm-graphics.toml
│   │   └── wasm-redactor.toml
│   ├── routes/ (2 files)
│   │   ├── _routes_layer_rules.toml
│   │   └── files.toml
│   ├── shared/ (4 files)
│   │   ├── _shared_layer_rules.toml
│   │   ├── checkout.toml
│   │   ├── constants.toml
│   │   └── hooks.toml
│   └── wasm/ (2 files)
│       ├── graphics-adoption.toml
│       └── redactor.toml
└── folder-structures/ (36 files)
    ├── app/ (6 files)
    │   ├── environment.toml
    │   ├── errors.toml
    │   ├── oidc.toml
    │   ├── providers.toml
    │   ├── router.toml
    │   └── session.toml
    ├── entities/ (4 files)
    │   ├── components.toml
    │   ├── model.toml
    │   ├── parsers.toml
    │   └── queries.toml
    ├── features/ (4 files)
    │   ├── components.toml
    │   ├── constants.toml
    │   ├── hooks.toml
    │   └── validation.toml
    ├── packages/ (8 files)
    │   ├── api-client.toml
    │   ├── audio.toml
    │   ├── charts.toml
    │   ├── generated-types.toml
    │   ├── i18n.toml
    │   ├── ui.toml
    │   ├── wasm-graphics.toml
    │   └── wasm-redactor.toml
    ├── routes/ (1 files)
    │   └── routes.toml
    ├── shared/ (3 files)
    │   ├── checkout.toml
    │   ├── constants.toml
    │   └── hooks.toml
    ├── testing/ (3 files)
    │   ├── component_tests.toml
    │   ├── e2e_tests.toml
    │   └── unit_tests.toml
    ├── dependency_owner.toml
    ├── generated.toml
    ├── messages.toml
    ├── security-headers.toml
    ├── tooling.toml
    ├── wasm.toml
    └── web-workspace.toml
```
