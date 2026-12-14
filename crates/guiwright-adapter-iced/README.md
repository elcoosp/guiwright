# guiwright-adapter-iced

Guiwright's adapter for iced (Level-2): iced emits no AccessKit tree, so this adapter builds the semantic tree from widget reports plus a role registry. `RoleRegistry::new()` starts from stock-widget defaults (button, text_input, checkbox, …) — `get_by_role` works out of the box, and app-contributed kinds become overrides. Harness glue (the real `iced_test::Emulator` runtime) is behind the `iced` feature so the default build stays framework-free.

```bash
cargo add guiwright-adapter-iced --dev --features iced
```

```rust
let harness = EmulatorHarness::new(MyApp, (480.0, 320.0)).expect("harness boots");
let adapter = embedded_adapter(harness, RoleRegistry::new());
let mut app = App::launch("my_app", adapter);
app.get_by_role(accesskit::Role::Button, "Increment").click()?;
```

A full runnable walkthrough lives in the repo at `crates/guiwright-adapter-iced/examples/counter_form.rs` (`cargo run -p guiwright-adapter-iced --features iced --example counter_form`).

- Documentation: <https://docs.rs/guiwright-adapter-iced>
- Repository: <https://github.com/elcoosp/guiwright>

Licensed MIT OR Apache-2.0. MSRV 1.100.
