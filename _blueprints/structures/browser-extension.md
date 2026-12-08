# `browser-extension/` — file structure

Generated from the tree on disk. **149 files**: folder-structures 20, design-rules 40, code-structures 31, comment-structures 57, compliance 1.

```text
browser-extension/ (149 files)
├── code-structures/ (31 files)
│   └── typescript/ (31 files)
│       ├── background/ (7 files)
│       │   └── _template/ (7 files)
│       │       ├── alarms.toml
│       │       ├── api.toml
│       │       ├── listeners.toml
│       │       ├── notifications.toml
│       │       ├── offscreen.toml
│       │       ├── router.toml
│       │       └── session.toml
│       ├── content/ (3 files)
│       │   └── _template/ (3 files)
│       │       ├── bridge.toml
│       │       ├── entry.toml
│       │       └── mount.toml
│       ├── injected/ (2 files)
│       │   └── _template/ (2 files)
│       │       ├── component.toml
│       │       └── root.toml
│       ├── manifest/ (3 files)
│       │   └── _template/ (3 files)
│       │       ├── base.toml
│       │       ├── build.toml
│       │       └── overlay.toml
│       ├── options/ (2 files)
│       │   └── _template/ (2 files)
│       │       ├── component.toml
│       │       └── hook.toml
│       ├── packaging/ (2 files)
│       │   └── _template/ (2 files)
│       │       ├── listings.toml
│       │       └── package.toml
│       ├── popup/ (3 files)
│       │   └── _template/ (3 files)
│       │       ├── component.toml
│       │       ├── entry.toml
│       │       └── hook.toml
│       ├── shared/ (7 files)
│       │   └── _template/ (7 files)
│       │       ├── browser-api.toml
│       │       ├── constants.toml
│       │       ├── errors.toml
│       │       ├── i18n.toml
│       │       ├── protocol-types.toml
│       │       ├── protocol.toml
│       │       └── storage.toml
│       └── tests/ (2 files)
│           └── _template/ (2 files)
│               ├── e2e.toml
│               └── unit.toml
├── comment-structures/ (57 files)
│   ├── background/ (8 files)
│   │   ├── file.toml
│   │   ├── function.toml
│   │   ├── inline-constant.toml
│   │   ├── inline-member.toml
│   │   ├── inline-property.toml
│   │   ├── method.toml
│   │   ├── type.toml
│   │   └── union.toml
│   ├── comment-conventions/ (2 files)
│   │   ├── formatting.toml
│   │   └── none-vs-na.toml
│   ├── composition_root/ (2 files)
│   │   ├── file.toml
│   │   └── function.toml
│   ├── content/ (7 files)
│   │   ├── file.toml
│   │   ├── function.toml
│   │   ├── inline-constant.toml
│   │   ├── inline-member.toml
│   │   ├── inline-property.toml
│   │   ├── type.toml
│   │   └── union.toml
│   ├── injected/ (7 files)
│   │   ├── component.toml
│   │   ├── file.toml
│   │   ├── function.toml
│   │   ├── inline-constant.toml
│   │   ├── inline-member.toml
│   │   ├── inline-property.toml
│   │   └── type.toml
│   ├── manifest/ (4 files)
│   │   ├── file.toml
│   │   ├── function.toml
│   │   ├── inline-constant.toml
│   │   └── type.toml
│   ├── offscreen/ (5 files)
│   │   ├── file.toml
│   │   ├── function.toml
│   │   ├── method.toml
│   │   ├── type.toml
│   │   └── union.toml
│   ├── options/ (6 files)
│   │   ├── component.toml
│   │   ├── file.toml
│   │   ├── hook.toml
│   │   ├── inline-member.toml
│   │   ├── inline-property.toml
│   │   └── type.toml
│   ├── popup/ (7 files)
│   │   ├── component.toml
│   │   ├── file.toml
│   │   ├── function.toml
│   │   ├── hook.toml
│   │   ├── inline-member.toml
│   │   ├── inline-property.toml
│   │   └── type.toml
│   └── shared/ (9 files)
│       ├── file.toml
│       ├── function.toml
│       ├── inline-constant.toml
│       ├── inline-member.toml
│       ├── inline-property.toml
│       ├── message-entry.toml
│       ├── method.toml
│       ├── type.toml
│       └── union.toml
├── compliance-test-prompts-for-llm-agent/ (1 files)
│   └── design-rules-compliance-prompts.md
├── design-rules/ (40 files)
│   ├── _cross_cutting/ (19 files)
│   │   ├── accessibility.toml
│   │   ├── auth-session.toml
│   │   ├── background-lifecycle.toml
│   │   ├── extension-contexts.toml
│   │   ├── external-dependencies.toml
│   │   ├── i18n.toml
│   │   ├── layer-dependencies.toml
│   │   ├── manifest.toml
│   │   ├── module-files.toml
│   │   ├── naming.toml
│   │   ├── no-inline-literals.toml
│   │   ├── observability.toml
│   │   ├── performance-budgets.toml
│   │   ├── permissions.toml
│   │   ├── runtime-messaging.toml
│   │   ├── security-csp.toml
│   │   ├── storage.toml
│   │   ├── testing.toml
│   │   └── trust-boundaries.toml
│   ├── background/ (7 files)
│   │   ├── alarms.toml
│   │   ├── api-transport.toml
│   │   ├── listeners.toml
│   │   ├── notifications.toml
│   │   ├── offscreen.toml
│   │   ├── router.toml
│   │   └── session.toml
│   ├── content/ (4 files)
│   │   ├── capture.toml
│   │   ├── injection.toml
│   │   ├── isolation.toml
│   │   └── page-bridge.toml
│   ├── manifest/ (2 files)
│   │   ├── overlays.toml
│   │   └── permissions.toml
│   ├── store/ (3 files)
│   │   ├── packaging.toml
│   │   ├── privacy.toml
│   │   └── review.toml
│   ├── ui/ (4 files)
│   │   ├── design-tokens.toml
│   │   ├── injected-ui.toml
│   │   ├── options.toml
│   │   └── popup.toml
│   └── wasm/ (1 files)
│       └── redactor-host.toml
└── folder-structures/ (20 files)
    ├── background.toml
    ├── built-outputs.toml
    ├── content.toml
    ├── extension-workspace.toml
    ├── generated.toml
    ├── i18n-locales.toml
    ├── injected.toml
    ├── manifest-overlays.toml
    ├── manifest.toml
    ├── offscreen.toml
    ├── options.toml
    ├── packaging.toml
    ├── permissions.toml
    ├── popup.toml
    ├── shared-browser-api.toml
    ├── shared-protocol.toml
    ├── shared-storage.toml
    ├── store-listings.toml
    ├── testing.toml
    └── wasm-host.toml
```
