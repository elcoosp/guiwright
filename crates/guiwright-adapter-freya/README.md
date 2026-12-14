# guiwright-adapter-freya

Guiwright's adapter for Freya (Level-1): bridges Freya's real `AccessibilityTree` (via `freya_testing::TestingRunner`, a complete sync windowless harness) onto the one `FrameworkAdapter` contract, with key sequences, modifiers, and frame-quantized event ordering. The harness glue is behind the `freya` feature.

```bash
cargo add guiwright-adapter-freya --dev --features freya
```

```rust
let harness = FreyaTestingHarness::boot(my_app, (480.0, 320.0), |runner| { … });
let mut app = App::launch("my_app", FreyaAdapter::new(harness));
app.get_by_role(Role::Button, "Increment").click()?;
```

The repo's `crates/guiwright-adapter-freya/tests/freya_embedded.rs` is a complete runnable walkthrough.

- Documentation: <https://docs.rs/guiwright-adapter-freya>
- Repository: <https://github.com/elcoosp/guiwright>

Licensed MIT OR Apache-2.0. MSRV 1.100.
