# guiwright-adapter-masonry

Guiwright's `FrameworkAdapter` for Masonry/Xilem: embedded and windowless, driven by the framework's real AccessKit tree (`masonry_testing`), with headless rendering for the pixel path.

```bash
cargo add guiwright-adapter-masonry --dev
```

Pair it with `guiwright-kit`:

```rust
let adapter = MasonryAdapter::new_with_size(my_root_widget(), 480.0, 320.0);
let mut app = App::launch("my_app", adapter);
app.get_by_role(Role::Button, "Save").click()?;
expect(app.get_by_text("Saved")).to_be_visible()?;
```

The repo's `crates/guiwright-adapter-masonry/tests/masonry_embedded.rs` is a complete runnable walkthrough.

- Documentation: <https://docs.rs/guiwright-adapter-masonry>
- Repository: <https://github.com/elcoosp/guiwright>

Licensed MIT OR Apache-2.0. MSRV 1.100.
