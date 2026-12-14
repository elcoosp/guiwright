# guiwright-macros

Proc macros for Guiwright: the `#[guiwright_kit::test]` attribute (with its optional `app = …` launcher), `#[guiwright_kit::seam]`, `register_seams!`, and the fixture helpers.

You normally don't depend on this crate directly — it reaches you through `guiwright-kit`, which re-exports the macros. It is published separately because proc-macro crates have their own release cadence constraints.

```bash
cargo add guiwright-macros
```

- Documentation: <https://docs.rs/guiwright-macros>
- Repository: <https://github.com/elcoosp/guiwright>

Licensed MIT OR Apache-2.0. MSRV 1.100.
