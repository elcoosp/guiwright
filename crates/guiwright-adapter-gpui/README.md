# guiwright-adapter-gpui

Guiwright's adapter engine for GPUI (Level-1/hybrid): the a11y-hybrid activation model, `PlatformInput` mapping with the `VisualTestContext` keystroke vocabulary, the test-support clock plan, the `run_in` runner-context contract, and strided frame digests. GPUI's platform stack needs system libraries (and its test-support feature is git-only), so the app glue runs downstream — a working counter/form example lives at `examples/downstream-glue/gpui` in the repository (its own workspace, by design).

```bash
cargo add guiwright-adapter-gpui --dev
```

- Documentation: <https://docs.rs/guiwright-adapter-gpui>
- Repository: <https://github.com/elcoosp/guiwright>

Licensed MIT OR Apache-2.0. MSRV 1.100.
