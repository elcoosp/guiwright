# guiwright-adapter-egui

Guiwright's `FrameworkAdapter` for egui: embeds an `egui::Context`, pumps it windowlessly with `RawInput`, and serves the real AccessKit tree egui emits — clicks and keys ride egui's actual `AccessKitActionRequest` pipeline, with a virtual clock (RawInput time) and headless wgpu pixel readback.

For eframe apps, extract your `ui(&mut self, ctx)` method (call it from `eframe::App::update` too) and hand it to the adapter:

```bash
cargo add guiwright-adapter-egui --dev
```

```rust
#[guiwright_kit::test(app = App::launch("my_app", EguiAdapter::from_ui(MyApp::new(), MyApp::ui)))]
fn save_flow(app: &mut App<EguiAdapter>) -> Result<(), Box<dyn std::error::Error>> {
    app.get_by_role(Role::Button, "Save").click()?;
    expect(app.get_by_text("Saved")).to_be_visible()?;
    Ok(())
}
```

A complete runnable example lives in the repo at `crates/guiwright-adapter-egui/tests/todo_e2e.rs`. Per-test state reset is available via `EguiAdapter::with_state`.

- Documentation: <https://docs.rs/guiwright-adapter-egui>
- Repository: <https://github.com/elcoosp/guiwright>

Licensed MIT OR Apache-2.0. MSRV 1.100.
