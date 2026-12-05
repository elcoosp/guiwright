//! P1.6: the `[timeouts]` config reaches the kit — the action timeout rides
//! the session, and the assert timeout is the `expect()` default (previously
//! the 5 s `DEFAULT_TIMEOUT` was unreachable except per-call `with_timeout`).

use std::time::Duration;

use guiwright_core::CoreError;
use guiwright_core::test_util::Fixture;
use guiwright_driver::mock::MockAdapter;
use guiwright_kit::{App, expect};
use guiwright_shot::config::{GuiwrightConfig, TimeoutsConfig};

fn config_with_timeouts(action_ms: u64, assert_ms: u64) -> GuiwrightConfig {
    GuiwrightConfig {
        timeouts: TimeoutsConfig {
            action: Some(action_ms),
            assert: Some(assert_ms),
        },
        ..Default::default()
    }
}

#[test]
fn action_timeout_reaches_the_session() {
    let mut app = App::launch("cfg_action", MockAdapter::with_fixture(&Fixture::buttons()))
        .with_config(config_with_timeouts(1234, 5000));
    assert_eq!(app.session().action_timeout().as_millis(), 1234);
}

#[test]
fn assert_timeout_is_the_expect_default() {
    let mut app = App::launch("cfg_assert", MockAdapter::with_fixture(&Fixture::buttons()))
        .with_config(config_with_timeouts(5000, 10));
    app.wait_for_settle();

    // A missing node never satisfies to_be_visible: the timeout error must
    // carry the configured 10 ms assert timeout, not the 5 s default.
    let err = expect(app.get_by_role(accesskit::Role::Button, "Ghost"))
        .to_be_visible()
        .expect_err("no such button");
    let msg = err.to_string();
    assert!(msg.contains("10ms"), "{msg}");
    let CoreError::Timeout { timeout, .. } = err else {
        panic!("expected a timeout error, got {err:?}");
    };
    assert_eq!(timeout, Duration::from_millis(10));
}
