/**
 * The editable-assertion evaluator pins (m28's deferred half's
 * other-language face — the m75 state pins' shape carried to the
 * effective-editable fact, the Rust `EditableTracker` mirrored
 * row-for-row): the pure `EditableTracker` over the editable rows the
 * `describeAllEditable()` read answers — the effective fact the M28
 * read folds (the flag, the role rules, the unsupported roles — never
 * the raw flag), the boolean demanded both ways, the `readonly`
 * pair-member spelling, the head pins and the empty set stays pending.
 */

import { test } from "node:test";
import assert from "node:assert/strict";

import { EditableTracker, editableWord } from "../src/expect.ts";
import type { DescribedEditableNode, NodeKey } from "../src/schema.ts";

function logical(id: number): NodeKey {
  return { kind: "logical", adapter: "test", id };
}

function editableRow(
  id: number,
  name: string,
  editable: boolean,
): DescribedEditableNode {
  return {
    node: logical(id),
    generation: 0,
    role: "TextInput",
    name,
    value: "hello",
    bounds: [16, 204, 136, 236],
    description: null,
    focused: false,
    enabled: true,
    checked: "not_checkable",
    editable,
  };
}

test("editable assertion answers the boolean both ways", () => {
  const live = editableRow(12, "Bio", true);
  const editable = new EditableTracker("editable", true);
  const answer = editable.evaluate([live]);
  assert.ok(answer.done, "the editable fact answers");
  assert.equal(answer.row.editable, true, "the fact rides the row");
  assert.equal(answer.row.name, "Bio", "the m68 row rides beside it");

  const flagged = editableRow(13, "Serial", false);
  const negative = new EditableTracker("editable", false);
  assert.ok(negative.evaluate([flagged]).done, "the inverted word answers");

  // The honest negative: a wrong state stays pending with both sides
  // named (the m75 rule at effective-state width).
  const pending = negative.evaluate([live]);
  assert.ok(pending.done === false, "the wrong state stays pending");
  assert.match(pending.reason, /editable is true, expected false/);
});

test("readonly pair member spells the same fact false", () => {
  const flagged = editableRow(13, "Serial", false);
  const readonly = new EditableTracker("readonly");
  const answer = readonly.evaluate([flagged]);
  assert.ok(answer.done, "the read-only fact answers the pair member");

  const live = editableRow(12, "Bio", true);
  const pending = readonly.evaluate([live]);
  assert.ok(pending.done === false, "an editable node stays pending");
  assert.match(pending.reason, /editable is true, expected false/);
});

test("head pins: the set's first row answers, later rows never", () => {
  const rows = [editableRow(12, "Bio", false), editableRow(13, "Serial", true)];
  const editable = new EditableTracker("editable", true);
  const answer = editable.evaluate(rows);
  assert.ok(answer.done === false, "the head answers first");
  assert.match(answer.reason, /editable is false, expected true/);

  const inverted = editable.evaluate([...rows].reverse());
  assert.ok(inverted.done, "the reversed set's head answers");
  assert.equal(inverted.row.name, "Serial", "document order, first row");
});

test("empty set stays pending on every kind", () => {
  const trackers = [
    new EditableTracker("editable", true),
    new EditableTracker("editable", false),
    new EditableTracker("readonly"),
  ];
  for (const tracker of trackers) {
    const answer = tracker.evaluate([]);
    assert.ok(answer.done === false, "no node, no fact, no satisfaction");
    assert.equal(answer.reason, "no match yet (the set is empty)");
  }
});

test("the timeout words name the to_be_* vocabulary", () => {
  assert.equal(editableWord("editable"), "be editable");
  assert.equal(editableWord("readonly"), "be read-only");
});
