# `graphics/` — file structure

Generated from the tree on disk. **144 files**: folder-structures 16, design-rules 37, code-structures 26, comment-structures 64, compliance 1.

```text
graphics/ (144 files)
├── code-structures/ (26 files)
│   ├── kotlin/ (4 files)
│   │   └── graphics/ (4 files)
│   │       └── _template/ (4 files)
│   │           ├── DefaultGraphicsSession.toml
│   │           ├── GraphicsRuntime.toml
│   │           ├── GraphicsSurface.toml
│   │           └── NativeGraphics.toml
│   ├── rust/ (20 files)
│   │   ├── android/ (2 files)
│   │   │   └── _template/ (2 files)
│   │   │       ├── jni_onload.toml
│   │   │       └── native_fn.toml
│   │   ├── codec/ (2 files)
│   │   │   └── _template/ (2 files)
│   │   │       ├── codec.toml
│   │   │       └── errors.toml
│   │   ├── compute/ (1 files)
│   │   │   └── _template/ (1 files)
│   │   │       └── compute_reference.toml
│   │   ├── frame/ (2 files)
│   │   │   └── _template/ (2 files)
│   │   │       ├── frame.toml
│   │   │       └── timeline.toml
│   │   ├── layout/ (1 files)
│   │   │   └── _template/ (1 files)
│   │   │       └── layout.toml
│   │   ├── render/ (1 files)
│   │   │   └── _template/ (1 files)
│   │   │       └── render_contract.toml
│   │   ├── scene/ (2 files)
│   │   │   └── _template/ (2 files)
│   │   │       ├── geometry.toml
│   │   │       └── scene.toml
│   │   ├── testing/ (1 files)
│   │   │   └── _template/ (1 files)
│   │   │       └── compare_image.toml
│   │   ├── vulkan/ (3 files)
│   │   │   └── _template/ (3 files)
│   │   │       ├── compute_dispatch.toml
│   │   │       ├── renderer_vulkan.toml
│   │   │       └── vk_owner.toml
│   │   ├── webgpu/ (2 files)
│   │   │   └── _template/ (2 files)
│   │   │       ├── wasm_export.toml
│   │   │       └── webgpu_renderer.toml
│   │   ├── work/ (1 files)
│   │   │   └── _template/ (1 files)
│   │   │       └── work_description.toml
│   │   └── xtask/ (2 files)
│   │       └── _template/ (2 files)
│   │           ├── shader_build.toml
│   │           └── size_gate.toml
│   └── wgsl/ (2 files)
│       ├── compute/ (1 files)
│       │   └── _template/ (1 files)
│       │       └── compute_module.toml
│       └── render/ (1 files)
│           └── _template/ (1 files)
│               └── render_module.toml
├── comment-structures/ (64 files)
│   ├── binding/ (8 files)
│   │   └── _template/ (8 files)
│   │       ├── android/ (5 files)
│   │       │   ├── enum.toml
│   │       │   ├── function.toml
│   │       │   ├── impl.toml
│   │       │   ├── module.toml
│   │       │   └── struct.toml
│   │       └── webgpu/ (3 files)
│   │           ├── function.toml
│   │           ├── module.toml
│   │           └── struct.toml
│   ├── composition_root/ (10 files)
│   │   ├── enum.toml
│   │   ├── function.toml
│   │   ├── impl.toml
│   │   ├── inline-constant.toml
│   │   ├── inline-field.toml
│   │   ├── method.toml
│   │   ├── module.toml
│   │   ├── struct.toml
│   │   ├── trait.toml
│   │   └── trait_impl.toml
│   ├── core/ (25 files)
│   │   └── _template/ (25 files)
│   │       ├── codec/ (3 files)
│   │       │   ├── enum.toml
│   │       │   ├── function.toml
│   │       │   └── module.toml
│   │       ├── compute/ (4 files)
│   │       │   ├── function.toml
│   │       │   ├── inline-constant.toml
│   │       │   ├── module.toml
│   │       │   └── struct.toml
│   │       ├── frame/ (4 files)
│   │       │   ├── impl.toml
│   │       │   ├── method.toml
│   │       │   ├── module.toml
│   │       │   └── struct.toml
│   │       ├── render/ (4 files)
│   │       │   ├── method.toml
│   │       │   ├── module.toml
│   │       │   ├── struct.toml
│   │       │   └── trait.toml
│   │       ├── scene/ (7 files)
│   │       │   ├── enum.toml
│   │       │   ├── function.toml
│   │       │   ├── impl.toml
│   │       │   ├── inline-field.toml
│   │       │   ├── inline-variant.toml
│   │       │   ├── module.toml
│   │       │   └── struct.toml
│   │       └── work/ (3 files)
│   │           ├── enum.toml
│   │           ├── module.toml
│   │           └── struct.toml
│   ├── kotlin/ (11 files)
│   │   └── _template/ (11 files)
│   │       ├── runtime/ (6 files)
│   │       │   ├── class.toml
│   │       │   ├── composable.toml
│   │       │   ├── enum.toml
│   │       │   ├── file.toml
│   │       │   ├── interface.toml
│   │       │   └── method.toml
│   │       └── session/ (5 files)
│   │           ├── class.toml
│   │           ├── enum.toml
│   │           ├── file.toml
│   │           ├── interface.toml
│   │           └── method.toml
│   ├── renderer/ (9 files)
│   │   └── _template/ (9 files)
│   │       ├── vulkan/ (6 files)
│   │       │   ├── function.toml
│   │       │   ├── impl.toml
│   │       │   ├── inline-constant.toml
│   │       │   ├── method.toml
│   │       │   ├── module.toml
│   │       │   └── struct.toml
│   │       └── webgpu/ (3 files)
│   │           ├── impl.toml
│   │           ├── module.toml
│   │           └── struct.toml
│   └── shaders/ (1 files)
│       └── wgsl-module.toml
├── compliance-test-prompts-for-llm-agent/ (1 files)
│   └── design-rules-compliance-prompts.md
├── design-rules/ (37 files)
│   ├── _cross_cutting/ (6 files)
│   │   ├── adoption-rule.toml
│   │   ├── external-crates.toml
│   │   ├── file-naming.toml
│   │   ├── no-inline-literals.toml
│   │   ├── performance-budgets.toml
│   │   └── unsafe-policy.toml
│   ├── android/ (4 files)
│   │   ├── jni-boundary.toml
│   │   ├── native-library.toml
│   │   ├── session-table.toml
│   │   └── surface-lifecycle.toml
│   ├── core/ (9 files)
│   │   ├── codec.toml
│   │   ├── cpu-reference.toml
│   │   ├── frame.toml
│   │   ├── geometry.toml
│   │   ├── layout.toml
│   │   ├── render-contract.toml
│   │   ├── scene.toml
│   │   ├── timeline.toml
│   │   └── work-description.toml
│   ├── shaders/ (2 files)
│   │   ├── naga-translation.toml
│   │   └── wgsl-source.toml
│   ├── testing/ (3 files)
│   │   ├── benchmarks.toml
│   │   ├── compute-reference.toml
│   │   └── golden-images.toml
│   ├── vulkan/ (8 files)
│   │   ├── compute.toml
│   │   ├── device-loss.toml
│   │   ├── instance-device.toml
│   │   ├── memory.toml
│   │   ├── pipelines.toml
│   │   ├── swapchain.toml
│   │   ├── synchronisation.toml
│   │   └── validation.toml
│   ├── web/ (4 files)
│   │   ├── wasm-build.toml
│   │   ├── webgpu-compute.toml
│   │   ├── webgpu-renderer.toml
│   │   └── worker-exports.toml
│   └── layer-dependencies.toml
└── folder-structures/ (16 files)
    ├── android_plugin.toml
    ├── android_project.toml
    ├── crate_android.toml
    ├── crate_application.toml
    ├── crate_core.toml
    ├── crate_render_metal.toml
    ├── crate_render_vulkan.toml
    ├── crate_render_webgpu.toml
    ├── crate_testing.toml
    ├── crate_xtask.toml
    ├── dependency_owner.toml
    ├── generated.toml
    ├── shader_outputs.toml
    ├── shaders.toml
    ├── web_consumer.toml
    └── workspace.toml
```
