# guiwright-inspect

The inspector: an interaction → kit-code recorder built on a minimal-stable-selector cost model (recorded clicks come back as the cheapest `get_by_*` expression that re-resolves them), plus the overlay plans adapters composite for highlight/inspect sessions.

End users meet this through `guiwright codegen` and the kit's codegen surface; this crate is the shared implementation those ride on.

```bash
cargo add guiwright-inspect
```

- Documentation: <https://docs.rs/guiwright-inspect>
- Repository: <https://github.com/elcoosp/guiwright>

Licensed MIT OR Apache-2.0. MSRV 1.100.
