# guiwright-conformance

The adapter conformance kit: a battery of dump-driven checks any `FrameworkAdapter` can run against itself to earn its tier — metadata, tree presence, resolve-by-name, describe, strict-mode refusal, semantic click, screenshot, and clock fast-forward — probed from the adapter's own tree dump, with unsupported capabilities reported as skips rather than failures.

If you are writing a third-party Guiwright adapter, this is your test suite:

```bash
cargo add guiwright-conformance --dev
```

```rust
use guiwright_conformance::check_adapter;

#[test]
fn my_adapter_conforms() {
    let report = check_adapter(|| MyAdapter::new(/* … */));
    report.assert_clean();
}
```

```no_run
// The report renders one line per check — your tier evidence:
let report = check_adapter(|| MyAdapter::new(/* … */));
println!("{}", report.render());
```

- Documentation: <https://docs.rs/guiwright-conformance>
- Repository: <https://github.com/elcoosp/guiwright>

Licensed MIT OR Apache-2.0. MSRV 1.100.
