# guiwright-kit

The user-facing Guiwright crate: Playwright-style GUI testing for Rust apps, resolved against each framework's real AccessKit tree — `App`, locators, `#[guiwright_kit::test]`, retry-until-timeout `expect`, perceptual screenshot baselines, and `gwtrace` traces. Headless in `cargo test`, no display server, no sleeps.

Most users start here. Add it as a dev-dependency:

```bash
cargo add guiwright-kit --dev
```

```rust
use guiwright_kit::accesskit::Role;
use guiwright_kit::{App, expect};

#[guiwright_kit::test]
fn login_flow(app: &mut App) -> Result<(), Box<dyn std::error::Error>> {
    app.get_by_role(Role::Button, "Save").click()?;
    expect(app.get_by_text("Welcome, Ada")).to_be_visible()?;
    Ok(())
}
```

`accesskit` is re-exported (`guiwright_kit::accesskit`), so there is one `Role` type throughout. For a real app, hand the macro a launcher — `#[guiwright_kit::test(app = App::launch("my_app", adapter))]` — with the framework adapter of your choice (egui, iced, Masonry, Freya, Slint, Floem, GPUI).

- Documentation: <https://docs.rs/guiwright-kit>
- Repository & full guide: <https://github.com/elcoosp/guiwright>

Licensed MIT OR Apache-2.0. MSRV 1.100.
