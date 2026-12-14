# guiwright-core

The framework-agnostic brain of Guiwright: the AccessKit tree service, the selector vocabulary (`get_by_role` / text / label / test-id probes, filters, chaining), actionability checks, and the event-driven wait engine behind `expect` — all with zero transport or UI dependencies, and `unsafe` forbidden.

Most users don't depend on this crate directly; it reaches you through `guiwright-kit` and the adapters. It exists as its own crate so the selector/actionability semantics are one shared implementation every adapter and door agrees on.

```bash
cargo add guiwright-core
```

Its only dependencies are `accesskit`, `accesskit_consumer`, `thiserror`, `tracing`, and `regex`.

- Documentation: <https://docs.rs/guiwright-core>
- Repository: <https://github.com/elcoosp/guiwright>

Licensed MIT OR Apache-2.0. MSRV 1.100.
