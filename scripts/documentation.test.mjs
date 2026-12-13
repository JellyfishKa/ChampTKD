import assert from "node:assert/strict";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import test from "node:test";

const root = resolve(import.meta.dirname, "..");
const read = file => readFileSync(join(root, file), "utf8");

test("local links and images in project documentation resolve inside the repository", () => {
  const sources = ["README.md", "CHANGELOG.md", "crates/champ-rachok/README.md",
    "legacy/tools/com-sniff-scenario.md",
    ...readdirSync(join(root, "docs"), { recursive: true })
      .filter(name => name.endsWith(".md")).map(name => join("docs", name))];
  const missing = [];
  for (const file of sources) {
    for (const [, href] of read(file).matchAll(/(?:\]\(|(?:href|src)=")([^\s)"]+)/g)) {
      if (/^(?:https?:|mailto:|#)/.test(href)) continue;
      const path = resolve(root, dirname(file), decodeURIComponent(href.split("#")[0]));
      if (relative(root, path).startsWith("..") || !existsSync(path)) missing.push([file, href]);
    }
  }
  assert.deepEqual(missing, []);
});

test("each numbered operator guide is in the index and portable handbook", () => {
  const index = read("docs/guide/README.md");
  const builder = read("scripts/build-guide.py");
  const chapters = readdirSync(join(root, "docs/guide")).filter(name => /^\d+.*\.md$/.test(name));
  assert.ok(chapters.length > 0);
  for (const chapter of chapters) {
    assert.ok(index.includes("(" + chapter + ")"), chapter);
    assert.ok(builder.includes('"' + chapter + '"'), chapter);
  }
});
