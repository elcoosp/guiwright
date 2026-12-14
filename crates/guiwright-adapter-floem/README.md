# guiwright-adapter-floem

Guiwright's adapter engine for Floem (Level-2): the test-id registry and tiny-skia headless `PaintState` contributions, role metadata, the logical-tree engine, the harness-timer clock plan, and the input vocabulary. Floem 0.2.0 predates its `HeadlessHarness`, so the harness glue runs downstream — a working counter/form example lives at `examples/downstream-glue/floem` in the repository (its own workspace, by design).

```bash
cargo add guiwright-adapter-floem --dev
```

- Documentation: <https://docs.rs/guiwright-adapter-floem>
- Repository: <https://github.com/elcoosp/guiwright>

Licensed MIT OR Apache-2.0. MSRV 1.100.
