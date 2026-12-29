// Run with: node --test scripts/
import assert from "node:assert/strict";
import { test } from "node:test";
import { plan } from "./version.mjs";

const after = (from, ...subjects) => plan(from, subjects.map((subject) => ({ subject, body: "" })))?.version;

test("features raise the middle number, fixes the last", () => {
  assert.equal(after([0, 2, 3], "fix: a crash"), "0.2.4");
  assert.equal(after([0, 2, 3], "fix: a crash", "feat(editor): a button"), "0.3.0");
  assert.equal(after([0, 2, 3], "An old message"), "0.2.4");
});

test("big changes", () => {
  assert.equal(after([1, 2, 3], "feat!: other files"), "2.0.0");
  assert.equal(after([0, 2, 3], "feat!: other files"), "0.3.0");
  assert.equal(plan([1, 0, 0], [{ subject: "fix: x", body: "BREAKING CHANGE: y" }]).version, "2.0.0");
});

test("nothing to release", () => {
  assert.equal(after([0, 2, 3], "docs: a word", "ci: a step", "test: more"), undefined);
  assert.equal(after([0, 2, 3]), undefined);
});

test("notes leave out the prefixes", () => {
  const { notes } = plan([0, 1, 0], [{ subject: "feat: draw on it", body: "" }, { subject: "fix(x): a crash", body: "" }]);
  assert.equal(notes, "## New\n\n- Draw on it\n\n## Fixed and improved\n\n- A crash\n");
});
