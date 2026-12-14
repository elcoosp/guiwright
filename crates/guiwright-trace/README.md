# guiwright-trace

The `gwtrace/v1` recorder: a bounded channel into a writer thread producing zip archives of postcard+LZ4 frames, tree diffs, events (with structured pointer/key facts for input replay), and hash-deduped frame payloads. Render any archive with `guiwright show-trace` into the self-contained scrubber HTML from `guiwright-viewer`.

Most users enable traces through `guiwright-kit` (`GW_TRACE=1`) or the CLI runner's `--trace`; this crate is for building on the archive format itself. The schema is versioned and forward-compatible: pre-facts archives still parse.

```bash
cargo add guiwright-trace
```

- Documentation: <https://docs.rs/guiwright-trace>
- Repository: <https://github.com/elcoosp/guiwright>

Licensed MIT OR Apache-2.0. MSRV 1.100.
