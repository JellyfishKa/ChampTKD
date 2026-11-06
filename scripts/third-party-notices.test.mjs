import assert from "node:assert/strict";
import { test } from "node:test";
import { licenseAllowed } from "./third-party-notices.mjs";

test("allowed licences pass", () => {
  assert.ok(licenseAllowed("MIT"));
  assert.ok(licenseAllowed("Apache-2.0 OR MIT"));
  assert.ok(licenseAllowed("(MIT AND Zlib)"));
});

test("copyleft and unknown licences fail", () => {
  assert.ok(!licenseAllowed("GPL-3.0"));
  assert.ok(!licenseAllowed("LGPL-2.1-only"));
  assert.ok(!licenseAllowed("AGPL-3.0-or-later"));
  assert.ok(!licenseAllowed("MIT AND GPL-2.0"));
  assert.ok(!licenseAllowed("SEE LICENSE IN LICENSE.txt"));
});

test("an OR with one allowed alternative passes", () => {
  assert.ok(licenseAllowed("GPL-3.0 OR MIT"));
});
