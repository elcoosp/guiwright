//! P2: the added Playwright verbs — `clear`, `press_sequentially`,
//! `bounding_box`, the immediate `is_visible`/`is_enabled`/`is_checked`
//! reads, and the `to_have_fact` escape hatch.

use accesskit::Role;
use guiwright_core::test_util::Fixture;
use guiwright_driver::mock::MockAdapter;
use guiwright_kit::{App, expect};

fn fixture_app(name: &str) -> App<MockAdapter> {
    let mut app = App::launch(name, MockAdapter::with_fixture(&Fixture::buttons()));
    app.wait_for_settle();
    app
}

#[test]
fn clear_empties_the_input() {
    let mut app = fixture_app("verb_clear");
    let before = app.session().adapter().actions().len();
    app.role_locator(Role::TextInput)
        .clear()
        .expect("clear dispatches");
    assert_eq!(
        app.session().adapter().actions().len(),
        before + 1,
        "clear routes a fill action through the adapter"
    );
}

#[test]
fn bounding_box_returns_the_node_rect() {
    let mut app = fixture_app("verb_bbox");
    let rect = app
        .get_by_role(Role::Button, "Save")
        .bounding_box()
        .unwrap()
        .expect("save has bounds");
    assert!(rect.x1 > rect.x0 && rect.y1 > rect.y0, "{rect:?}");
}

#[test]
fn immediate_reads_answer_without_throwing() {
    let mut app = fixture_app("verb_reads");
    assert!(app.get_by_role(Role::Button, "Save").is_visible().unwrap());
    assert!(app.get_by_role(Role::Button, "Save").is_enabled().unwrap());
    assert!(
        !app.get_by_role(Role::Button, "Confirm")
            .is_enabled()
            .unwrap()
    );
    // A missing node is Ok(false), never a strict-mode error.
    assert!(!app.get_by_role(Role::Button, "Ghost").is_visible().unwrap());
    // An ambiguous match is also Ok(false) (non-throwing).
    assert!(!app.role_locator(Role::Button).is_visible().unwrap());
}

#[test]
fn to_have_fact_reads_the_identity_facts() {
    let mut app = fixture_app("verb_fact");
    expect(app.get_by_role(Role::Button, "Save"))
        .to_have_fact("role", "Button")
        .expect("role fact matches");
    expect(app.get_by_role(Role::Button, "Save"))
        .to_have_fact("accessible-name", "Save")
        .expect("name fact matches");
    let err = expect(app.get_by_role(Role::Button, "Save"))
        .to_have_fact("bogus", "x")
        .expect_err("unknown fact key");
    assert!(err.to_string().contains("unsupported fact key"), "{err}");
}
