# guiwright-shot

Screenshot capture codec, weighted-YIQ perceptual diffing, and the per-OS baseline/bless flow for Guiwright (`architecture §10`): first run writes the baseline, later runs report matched/mismatch and drop `.new.png` / `.diff.png` artifacts on mismatch; `GUIWRIGHT_BLESS=1` (or `guiwright bless`) promotes them.

Most users reach this through `guiwright-kit` (`app.screenshot(...)`); depend on it directly only if you are building your own harness on the driver session.

```bash
cargo add guiwright-shot
```

- Documentation: <https://docs.rs/guiwright-shot>
- Repository: <https://github.com/elcoosp/guiwright>

Licensed MIT OR Apache-2.0. MSRV 1.100.
