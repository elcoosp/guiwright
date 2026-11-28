//! The client-side content assertions (m54 — the kit's `expect` vocabulary's
//! content half over any door): the pure [`ExpectTracker`] pinned without a
//! wire, the same cases `crates/guiwright-proto/tests/wait_tracker.rs` pins
//! row-for-row for the m42 wait — satisfied-on-entry, pending-on-empty, the
//! m29/m31 source orders (label first vs value first, a value never
//! satisfying the other read silently), the Playwright text-match semantics
//! (substring + case-insensitive + whitespace-normalized unless `exact`),
//! and the mismatch reason naming what the last evaluation found.

use guiwright_proto::expect::{ExpectEval, ExpectKind, ExpectTracker};
use guiwright_proto::schema::{DescribedV1, NodeKeyV1, TextMatchV1};

fn row(id: u64, name: Option<&str>, value: Option<&str>) -> DescribedV1 {
    DescribedV1 {
        node: NodeKeyV1::Logical {
            adapter: "test".into(),
            id,
        },
        generation: 0,
        role: "TextInput".into(),
        name: name.map(Into::into),
        value: value.map(Into::into),
        bounds: Some([16.0, 128.0, 256.0, 156.0]),
    }
}

/// The fixture's Email input row shape: name "Email", value
/// "ada@example.dev" — the pair the m29/m31 orders were pinned against.
fn email() -> DescribedV1 {
    row(5, Some("Email"), Some("ada@example.dev"))
}

fn fuzzy(pattern: &str) -> TextMatchV1 {
    TextMatchV1 {
        text: pattern.into(),
        exact: false,
        ignore_case: true,
    }
}

fn exact(pattern: &str) -> TextMatchV1 {
    TextMatchV1 {
        text: pattern.into(),
        exact: true,
        ignore_case: false,
    }
}

/// The text assertion reads the m29 source order: the accessible name
/// first — a satisfied answer hands back the row itself (a directly
/// usable `RequestV1::Action` handle, the dump-row rule).
#[test]
fn text_assertion_reads_the_label_first() {
    let tracker = ExpectTracker::new(ExpectKind::Text(fuzzy("Email")));
    match tracker.evaluate(&[email()]) {
        ExpectEval::Satisfied(satisfied) => {
            assert_eq!(satisfied.name.as_deref(), Some("Email"));
            assert_eq!(satisfied.value.as_deref(), Some("ada@example.dev"));
        }
        ExpectEval::Pending { reason } => panic!("label satisfies the text read: {reason:?}"),
    }
}

/// A value never satisfies the name-first text read while the label is
/// present — the same wrong-datum rule the m46 derivation pinned.
#[test]
fn text_assertion_never_takes_the_value_while_the_label_rides() {
    let tracker = ExpectTracker::new(ExpectKind::Text(fuzzy("ada@example.dev")));
    assert!(
        matches!(tracker.evaluate(&[email()]), ExpectEval::Pending { .. }),
        "the value must not satisfy the text read"
    );
}

/// The value assertion reads the m31 source order: value first — the
/// form-dump flip, the two reads can never silently agree on the wrong
/// datum.
#[test]
fn value_assertion_reads_the_value_first() {
    let tracker = ExpectTracker::new(ExpectKind::Value(fuzzy("ada@example.dev")));
    match tracker.evaluate(&[email()]) {
        ExpectEval::Satisfied(satisfied) => {
            assert_eq!(satisfied.value.as_deref(), Some("ada@example.dev"));
        }
        ExpectEval::Pending { reason } => panic!("value satisfies the value read: {reason:?}"),
    }
}

/// The name never satisfies the value-first read while the value rides.
#[test]
fn value_assertion_never_takes_the_label_while_the_value_rides() {
    let tracker = ExpectTracker::new(ExpectKind::Value(fuzzy("Email")));
    assert!(
        matches!(tracker.evaluate(&[email()]), ExpectEval::Pending { .. }),
        "the label must not satisfy the value read"
    );
}

/// The fallbacks hold at the row edges: a nameless row's value answers
/// the text read; a valueless row's name answers the value read (the
/// `unwrap_or_default` shape the m31 rule established — except a missing
/// datum stays honest instead of answering the empty string here).
#[test]
fn the_fallback_order_holds_at_the_row_edges() {
    let nameless = row(6, None, Some("ada@example.dev"));
    let text = ExpectTracker::new(ExpectKind::Text(fuzzy("ada@example.dev")));
    assert!(matches!(
        text.evaluate(std::slice::from_ref(&nameless)),
        ExpectEval::Satisfied(_)
    ));

    let valueless = row(4, Some("Welcome, Ada"), None);
    let value = ExpectTracker::new(ExpectKind::Value(fuzzy("Welcome, Ada")));
    assert!(matches!(
        value.evaluate(&[valueless]),
        ExpectEval::Satisfied(_)
    ));

    // Neither fact riding the row: both reads stay pending — the empty
    // content can never satisfy a non-empty expectation.
    let bare = row(7, None, None);
    assert!(matches!(
        text.evaluate(std::slice::from_ref(&bare)),
        ExpectEval::Pending { .. }
    ));
    assert!(matches!(
        value.evaluate(&[bare]),
        ExpectEval::Pending { .. }
    ));
}

/// Playwright text semantics: substring, case-insensitive,
/// whitespace-normalized unless `exact` (the m29 match rule the kit's
/// text locators speak). `exact` is exact-after-normalization and
/// case-sensitive — the core `TextMatch` rule the row sets inherit.
#[test]
fn the_match_is_playwright_fuzzy_until_exact() {
    let tracker = ExpectTracker::new(ExpectKind::Text(fuzzy("welcome, ada")));
    let label = row(4, Some("Welcome,  Ada"), None);
    assert!(matches!(
        tracker.evaluate(&[label]),
        ExpectEval::Satisfied(_)
    ));

    let exact_tracker = ExpectTracker::new(ExpectKind::Text(exact("Welcome, Ada")));
    // Same text up to case: the exact flag is case-sensitive.
    let different_case = row(4, Some("welcome, ada"), None);
    assert!(matches!(
        exact_tracker.evaluate(&[different_case]),
        ExpectEval::Pending { .. }
    ));
    // Exact is full-string (not substring), after normalization.
    let substring = row(4, Some("Welcome, Ada and friends"), None);
    assert!(matches!(
        exact_tracker.evaluate(&[substring]),
        ExpectEval::Pending { .. }
    ));
    // Whitespace runs normalize on both sides before the comparison.
    let spaced = row(4, Some("Welcome,   Ada"), None);
    assert!(matches!(
        exact_tracker.evaluate(&[spaced]),
        ExpectEval::Satisfied(_)
    ));
}

/// The assertion pins the set's first row (document order — the same pin
/// the m42 wait and the m47 resolve speak); later rows never answer.
#[test]
fn the_set_head_pins_the_assertion() {
    let tracker = ExpectTracker::new(ExpectKind::Text(fuzzy("Cancel")));
    let rows = [row(2, Some("Save"), None), row(3, Some("Cancel"), None)];
    match tracker.evaluate(&rows) {
        ExpectEval::Pending { reason } => assert!(
            reason.contains("Save"),
            "the head's content names: {reason:?}"
        ),
        ExpectEval::Satisfied(_) => panic!("the second row must not answer"),
    }
}

/// An empty set stays pending — waitable (nodes stream in), never an
/// instant rejection (Playwright parity: the element has not arrived).
#[test]
fn an_empty_set_stays_pending() {
    let tracker = ExpectTracker::new(ExpectKind::Text(fuzzy("Save")));
    match tracker.evaluate(&[]) {
        ExpectEval::Pending { reason } => assert!(reason.contains("no match"), "{reason:?}"),
        ExpectEval::Satisfied(_) => panic!("an empty set cannot satisfy"),
    }
}

/// The mismatch reason names what the last evaluation found and what was
/// expected — the kit's "failures name names" discipline (§8.3), the
/// core `has text …` wording.
#[test]
fn the_mismatch_reason_names_expected_and_found() {
    let tracker = ExpectTracker::new(ExpectKind::Text(exact("Done")));
    let save = row(2, Some("Save"), None);
    match tracker.evaluate(&[save]) {
        ExpectEval::Pending { reason } => {
            assert!(reason.contains("Save"), "found content: {reason:?}");
            assert!(reason.contains("expected"), "expected side: {reason:?}");
        }
        ExpectEval::Satisfied(_) => panic!("mismatch must stay pending"),
    }
}

// --- the m64 description kind over the identity rows -----------------------

use guiwright_proto::expect::ExpectIdentityEval;
use guiwright_proto::schema::DescribedIdentityV1;

/// The Install row of the described fixture (the m38 extension band):
/// the identity four plus the description fact the M39 rows left out —
/// the row shape the m64 identity read answers.
fn identity_row(id: u64, name: Option<&str>, description: Option<&str>) -> DescribedIdentityV1 {
    DescribedIdentityV1 {
        node: NodeKeyV1::Logical {
            adapter: "test".into(),
            id,
        },
        generation: 0,
        role: "Button".into(),
        name: name.map(Into::into),
        value: None,
        bounds: Some([16.0, 204.0, 136.0, 236.0]),
        description: description.map(Into::into),
    }
}

/// The description assertion reads the description fact only — the m38
/// read (the name and the value never answer), the satisfying answer
/// handing back the full identity row (the dump-row rule: node, role
/// and name ride beside the fact).
#[test]
fn description_assertion_reads_the_description_fact() {
    let tracker = ExpectTracker::new(ExpectKind::Description(fuzzy("Installs")));
    let install = identity_row(9, Some("Install"), Some("Installs the latest build"));
    match tracker.evaluate_identity(std::slice::from_ref(&install)) {
        ExpectIdentityEval::Satisfied(satisfied) => {
            assert_eq!(
                satisfied.description.as_deref(),
                Some("Installs the latest build"),
                "the fact the assertion speaks"
            );
            assert_eq!(satisfied.name.as_deref(), Some("Install"));
            assert_eq!(satisfied.role, "Button");
        }
        ExpectIdentityEval::Pending { reason } => {
            panic!("the description satisfies the description read: {reason:?}")
        }
    }
}

/// A node whose description lives in its name or value cannot satisfy
/// the description read — the fact the name and value rows cannot pin,
/// the m38 narrower-read rule at the identity row's width.
#[test]
fn description_assertion_never_takes_the_name_or_value() {
    let tracker = ExpectTracker::new(ExpectKind::Description(fuzzy("Save")));
    let save = identity_row(2, Some("Save"), None);
    match tracker.evaluate_identity(std::slice::from_ref(&save)) {
        ExpectIdentityEval::Pending { reason } => assert!(
            reason.contains("no accessible description"),
            "the missing fact is named: {reason:?}"
        ),
        ExpectIdentityEval::Satisfied(_) => {
            panic!("the name must not satisfy the description read")
        }
    }
}

/// The mismatch names the found description and the wanted matcher —
/// the failures-name-names discipline on the third identity fact.
#[test]
fn the_description_mismatch_names_expected_and_found() {
    let tracker = ExpectTracker::new(ExpectKind::Description(exact("Ghost")));
    let install = identity_row(9, Some("Install"), Some("Installs the latest build"));
    match tracker.evaluate_identity(std::slice::from_ref(&install)) {
        ExpectIdentityEval::Pending { reason } => {
            assert!(
                reason.contains("Installs the latest build"),
                "found description: {reason:?}"
            );
            assert!(reason.contains("expected"), "wanted side: {reason:?}");
        }
        ExpectIdentityEval::Satisfied(_) => panic!("mismatch must stay pending"),
    }
}

/// The set's head pins the identity assertion too (document order — the
/// m54 pin carried over); an empty set stays pending.
#[test]
fn the_identity_rows_pin_the_set_head() {
    let tracker = ExpectTracker::new(ExpectKind::Description(fuzzy("Installs")));
    let rows = [
        identity_row(2, Some("Save"), None),
        identity_row(9, Some("Install"), Some("Installs the latest build")),
    ];
    match tracker.evaluate_identity(&rows) {
        ExpectIdentityEval::Pending { reason } => assert!(
            reason.contains("no accessible description"),
            "the head is the pin: {reason:?}"
        ),
        ExpectIdentityEval::Satisfied(_) => panic!("the second row must not answer"),
    }
    match tracker.evaluate_identity(&[]) {
        ExpectIdentityEval::Pending { reason } => {
            assert!(reason.contains("no match"), "{reason:?}");
        }
        ExpectIdentityEval::Satisfied(_) => panic!("an empty set cannot satisfy"),
    }
}

/// The content and identity kinds project over the wider rows (the
/// identity four ride the m64 row beside the description fact): the
/// same evaluator answers them without a second copy of the per-kind
/// verdicts.
#[test]
fn the_content_kinds_project_over_identity_rows() {
    let named = identity_row(2, Some("Save"), None);
    let role = ExpectTracker::new(ExpectKind::Role("Button".into()));
    assert!(matches!(
        role.evaluate_identity(std::slice::from_ref(&named)),
        ExpectIdentityEval::Satisfied(_)
    ));
    let name = ExpectTracker::new(ExpectKind::Name(fuzzy("Sav")));
    assert!(matches!(
        name.evaluate_identity(std::slice::from_ref(&named)),
        ExpectIdentityEval::Satisfied(_)
    ));
    let text = ExpectTracker::new(ExpectKind::Text(fuzzy("Sav")));
    assert!(matches!(
        text.evaluate_identity(std::slice::from_ref(&named)),
        ExpectIdentityEval::Satisfied(_)
    ));
}

// --- The state assertions (m73 — the kit's `to_be_checked` /
// `to_be_enabled` / `to_be_focused` vocabulary over any door): the pure
// [`StateTracker`] pinned without a wire, the same cases the content and
// identity trackers pin — satisfied-on-entry, pending-on-empty, the
// m68 tri-state word (a mixed checkbox is not an unchecked one), and the
// mismatch reason naming what the last evaluation found.

use guiwright_proto::expect::{StateEval, StateKind, StateTracker};
use guiwright_proto::schema::CheckedStateV1;

/// One m68 identity-state row: the identity four beside the state three
/// (focused / enabled / the checked word).
fn state_row(
    name: &str,
    focused: bool,
    enabled: bool,
    checked: CheckedStateV1,
) -> guiwright_proto::schema::DescribedIdentityStateV1 {
    guiwright_proto::schema::DescribedIdentityStateV1 {
        node: NodeKeyV1::Logical {
            adapter: "test".into(),
            id: 9,
        },
        generation: 0,
        role: "CheckBox".into(),
        name: Some(name.into()),
        value: None,
        bounds: Some([16.0, 204.0, 136.0, 236.0]),
        description: None,
        focused,
        enabled,
        checked,
    }
}

#[test]
fn the_checked_word_answers_exactly() {
    let checked = StateTracker::new(StateKind::Checked(CheckedStateV1::Checked));
    assert!(matches!(
        checked.evaluate(&[state_row(
            "Notifications",
            false,
            true,
            CheckedStateV1::Checked
        )]),
        StateEval::Satisfied(_)
    ));
    // The tri-state is exact: Unchecked and Mixed never satisfy a
    // Checked demand (a mixed checkbox is not an unchecked one — the
    // m68 rule at waitable width).
    for word in [CheckedStateV1::Unchecked, CheckedStateV1::Mixed] {
        assert!(matches!(
            checked.evaluate(&[state_row("Dark mode", false, true, word)]),
            StateEval::Pending { .. }
        ));
    }
    // NotCheckable is the total fact, never an error — a button row
    // stays pending on a checked demand.
    assert!(matches!(
        checked.evaluate(&[state_row("Save", false, true, CheckedStateV1::NotCheckable)]),
        StateEval::Pending { .. }
    ));
}

#[test]
fn the_enabled_fact_answers_the_boolean() {
    let enabled = StateTracker::new(StateKind::Enabled(true));
    assert!(matches!(
        enabled.evaluate(&[state_row(
            "Notifications",
            false,
            true,
            CheckedStateV1::Checked
        )]),
        StateEval::Satisfied(_)
    ));
    assert!(matches!(
        enabled.evaluate(&[state_row(
            "Dark mode",
            false,
            false,
            CheckedStateV1::Unchecked
        )]),
        StateEval::Pending { .. }
    ));
    let disabled = StateTracker::new(StateKind::Enabled(false));
    assert!(matches!(
        disabled.evaluate(&[state_row(
            "Dark mode",
            false,
            false,
            CheckedStateV1::Unchecked
        )]),
        StateEval::Satisfied(_)
    ));
}

#[test]
fn the_focused_fact_waits_for_the_focus() {
    let focused = StateTracker::new(StateKind::Focused);
    assert!(matches!(
        focused.evaluate(&[state_row(
            "Notifications",
            true,
            true,
            CheckedStateV1::Checked
        )]),
        StateEval::Satisfied(_)
    ));
    assert!(matches!(
        focused.evaluate(&[state_row(
            "Notifications",
            false,
            true,
            CheckedStateV1::Checked
        )]),
        StateEval::Pending { .. }
    ));
}

#[test]
fn an_empty_set_stays_pending_on_every_state_kind() {
    let kinds = [
        StateKind::Checked(CheckedStateV1::Checked),
        StateKind::Enabled(true),
        StateKind::Focused,
    ];
    for kind in kinds {
        let tracker = StateTracker::new(kind);
        assert!(matches!(tracker.evaluate(&[]), StateEval::Pending { .. }));
    }
}

#[test]
fn the_pending_reason_names_expected_and_found() {
    let checked = StateTracker::new(StateKind::Checked(CheckedStateV1::Checked));
    let StateEval::Pending { reason } = checked.evaluate(&[state_row(
        "Dark mode",
        false,
        true,
        CheckedStateV1::Unchecked,
    )]) else {
        panic!("unchecked cannot satisfy a checked demand");
    };
    assert!(reason.contains("checked"), "{reason}");
    assert!(reason.contains("Unchecked"), "{reason}");
    assert!(reason.contains("Checked"), "{reason}");
}

// [`EditableTracker`] pinned without a wire (m28's deferred half — the
// m54-family pattern's last uncovered assertion family), the same cases
// the state tracker pins — satisfied-on-entry, pending-on-empty, the
// M28 effective fact (a flagged input and a role-default button both
// read read-only), and the mismatch reason naming what the last
// evaluation found.

use guiwright_proto::expect::{EditableEval, EditableKind, EditableTracker};
use guiwright_proto::schema::DescribedEditableV1;

/// One editable row: the M68 identity-state row beside the effective
/// editable fact (the appended walk's row shape).
fn editable_row(name: &str, editable: bool) -> DescribedEditableV1 {
    DescribedEditableV1 {
        node: NodeKeyV1::Logical {
            adapter: "test".into(),
            id: 12,
        },
        generation: 0,
        role: "TextInput".into(),
        name: Some(name.into()),
        value: None,
        bounds: Some([16.0, 236.0, 136.0, 268.0]),
        description: None,
        focused: false,
        enabled: true,
        checked: CheckedStateV1::NotCheckable,
        editable,
    }
}

#[test]
fn the_effective_fact_answers_the_boolean() {
    let editable = EditableTracker::new(EditableKind::Editable(true));
    assert!(matches!(
        editable.evaluate(&[editable_row("Bio", true)]),
        EditableEval::Satisfied(_)
    ));

    let readonly = EditableTracker::new(EditableKind::ReadOnly);
    assert!(matches!(
        readonly.evaluate(&[editable_row("Serial", false)]),
        EditableEval::Satisfied(_)
    ));
}

#[test]
fn an_empty_set_stays_pending_on_both_words() {
    for kind in [EditableKind::Editable(true), EditableKind::ReadOnly] {
        let tracker = EditableTracker::new(kind);
        assert!(matches!(
            tracker.evaluate(&[]),
            EditableEval::Pending { .. }
        ));
    }
}

#[test]
fn the_pending_reason_names_the_fact_and_the_demand() {
    let readonly = EditableTracker::new(EditableKind::ReadOnly);
    let EditableEval::Pending { reason } = readonly.evaluate(&[editable_row("Bio", true)]) else {
        panic!("an editable row cannot satisfy a read-only demand");
    };
    assert!(reason.contains("editable is true"), "{reason}");
    assert!(reason.contains("expected false"), "{reason}");

    let editable = EditableTracker::new(EditableKind::Editable(true));
    let EditableEval::Pending { reason } = editable.evaluate(&[editable_row("Serial", false)])
    else {
        panic!("a read-only row cannot satisfy an editable demand");
    };
    assert!(reason.contains("editable is false"), "{reason}");
    assert!(reason.contains("expected true"), "{reason}");
}

#[test]
fn the_words_name_the_kit_vocabulary() {
    assert_eq!(EditableKind::Editable(true).state(), "be editable");
    assert_eq!(EditableKind::ReadOnly.state(), "be read-only");
}
