//! Guiwright kit — the user-facing crate (architecture §5.2 `guiwright-kit`).
//!
//! * [`App`] — the embedded app: launch, locators, clock, mock seams,
//!   screenshots, codegen.
//! * [`remote`] — the kit-side "remote-to-self" handle (the m16
//!   record's named follow-on): the whole remote stack in-process over
//!   the duplex door, the typed `ClientConn` seam reachable from kit
//!   tests — no socket, no filesystem.
//! * [`live`] — the kit's live capture (the m18 record's named
//!   follow-on): the M18 `LiveFeed`-shaped pump riding the
//!   remote-to-self door, `render_live_html` written mid-run.
//! * [`WindowHandle`] — the multi-window surface (§16 v0.4): aim one
//!   window target, resolve inside its subtree.
//! * [`expect`] — retry-until-timeout assertions (§16).
//! * [`test`] — the `#[guiwright_kit::test]` attribute: launches the
//!   fixture app, wires per-test artifacts (§11 nextest naming), reports
//!   unit and `Result` bodies.
//! * [`seam`] — the `#[guiwright_kit::seam]` attribute: marks an app
//!   function as a state seam (§14 mock domain).
//! * [`register_seams!`] — builds the boot [`SeamRegistry`] from
//!   `#[seam]`-marked functions.
//! * [`TestContext`] — nextest environment facts (run id, attempt).
//!
//! Embedded mode (§5.1): the kit calls the adapter directly in the test's
//! process; the same trait boundary the remote host exercises.

#![forbid(unsafe_code)]

pub mod app;
pub mod context;
pub mod input;
pub mod live;
pub mod remote;
pub mod run;
pub mod wait_for;
pub mod window;

pub use app::{
    App, AppPending, ClockHandle, FilterOptions, InspectHandle, KitError, Locator, MockHandle,
    expect, expect_app,
};
pub use context::TestContext;
// Re-export the AccessKit vocabulary the kit's API speaks in (P1.2): users
// pass `accesskit::Role` into `get_by_role`/`to_have_role`, and adapters
// build trees from `accesskit` types — re-exporting it here means one
// `accesskit` version resolves for the whole test, killing the
// "expected `Role`, found `Role`" class across mismatched transitive pins.
pub use accesskit;
pub use guiwright_driver::{GestureOutcome, PointerButton, SeamRegistry};
pub use guiwright_macros::{register_seams, seam, test};
pub use guiwright_shot::baseline::{BlessMode, SnapshotOutcome};
pub use input::{KeyboardHandle, MouseHandle};
pub use live::{LiveCapture, LiveExport};
pub use remote::{RemoteToSelf, RemoteToSelfReport};
pub use run::TestOutcome;
pub use wait_for::WaitState;
pub use window::WindowHandle;
