# guiwright-viewer

Reads `gwtrace/v1` zip archives, resolves the UI tree at any frame from snapshots + diffs, and emits a self-contained `trace.html` scrubber — timeline, tree inspector, event/log views, ghost input replay — plus the live-mode feed for attached sessions.

End users mostly meet this through the CLI (`guiwright show-trace <archive>`); depend on it directly if you embed trace rendering in your own tooling.

```bash
cargo add guiwright-viewer
```

- Documentation: <https://docs.rs/guiwright-viewer>
- Repository: <https://github.com/elcoosp/guiwright>

Licensed MIT OR Apache-2.0. MSRV 1.100.
