# guiwright-adapter-slint

Guiwright's adapter engine for Slint: the testing-backend introspection model, the `(component, item)` id bridge, the element-kind role registry, the `mock_elapsed_time` clock plan, and the testing build helper.

The runtime harness glue lives in the slint-only workspace at `glue/slint` in the repository (Slint's software-renderer stack links fontconfig/Skia, which must never enter the main workspace graph), where a real counter/form `.slint` app is driven end-to-end through a Guiwright session. Start from that glue workspace for Slint apps; this crate is the engine it rides on.

```bash
cargo add guiwright-adapter-slint --dev
```

- Documentation: <https://docs.rs/guiwright-adapter-slint>
- Repository: <https://github.com/elcoosp/guiwright>

Licensed MIT OR Apache-2.0. MSRV 1.100.
