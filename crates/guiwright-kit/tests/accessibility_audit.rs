//! P3: the accessibility audit assertion family — `expect_app(app)
//! .to_be_accessible()` and `app.audit()` over the real AccessKit tree.

use guiwright_core::test_util::Fixture;
use guiwright_driver::mock::MockAdapter;
use guiwright_kit::{App, expect_app};

fn fixture_app(name: &str) -> App<MockAdapter> {
    let mut app = App::launch(name, MockAdapter::with_fixture(&Fixture::buttons()));
    app.wait_for_settle();
    app
}

#[test]
fn the_fixture_app_is_accessible() {
    let mut app = fixture_app("audit_clean");
    // The fixture's interactive nodes are named and large enough.
    expect_app(&mut app)
        .to_be_accessible()
        .expect("the fixture passes the audit rules");
    assert!(app.audit().is_clean(), "{}", app.audit().summary());
}

#[test]
fn the_audit_report_is_a_valid_clean_answer() {
    let mut app = fixture_app("audit_report");
    let report = app.audit();
    assert_eq!(report.node_count, app.session().tree().node_count());
    assert!(report.summary().contains("clean"), "{}", report.summary());
}
