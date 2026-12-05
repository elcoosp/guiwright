//! The `#[guiwright_kit::test(app = <expr>)]` launcher form (P1.1): the
//! attribute expression builds the `App`, and the body still gets the
//! macro's artifact wiring, trace-on-failure deep link and outcome
//! reporting — the difference from the bare `#[guiwright_kit::test]` is
//! only where the `App` comes from.

use guiwright_kit::{App, expect};

/// A launcher expression returning `App` (the fixture here; a real app
/// would be `App::launch("name", EguiAdapter::new(...))`). The body takes
/// `&mut App` and drives the same locator/expect surface.
#[guiwright_kit::test(app = App::launch_fixture("custom_launcher"))]
fn launcher_form_drives_the_fixture(app: &mut App) -> Result<(), Box<dyn std::error::Error>> {
    app.get_by_role(accesskit::Role::Button, "Save").click()?;
    expect(app.get_by_text("Welcome, Ada")).to_be_visible()?;
    Ok(())
}

/// The bare form still launches the fixture (unchanged behavior).
#[guiwright_kit::test]
fn bare_form_still_works(app: &mut App) {
    let _ = app.get_by_role(accesskit::Role::Button, "Save").click();
}
