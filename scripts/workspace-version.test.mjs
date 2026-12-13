import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const read = file => readFileSync(new URL("../" + file, import.meta.url), "utf8");
const version = read("Cargo.toml").match(/^version = "([^"]+)"/m)[1];

test("desktop, phone UI, install tag and workspace versions agree", () => {
  for (const dir of ["apps/desktop", "apps/desktop/ui"]) {
    const lock = JSON.parse(read(dir + "/package-lock.json"));
    assert.equal(JSON.parse(read(dir + "/package.json")).version, version, dir);
    assert.equal(lock.version, version, dir);
    assert.equal(lock.packages[""].version, version, dir);
  }
  if (process.env.CHAMPTKD_RELEASE_TAG) {
    assert.equal(process.env.CHAMPTKD_RELEASE_TAG, "v" + version);
  }
});

test("desktop capabilities include every public invoke command exactly once", () => {
  const commands = read("apps/desktop/src-tauri/src/commands.rs")
    .split("pub const COMMANDS:")[1].split("];")[0].match(/"[a-z0-9_]+"/g).map(value => JSON.parse(value));
  const main = JSON.parse(read("apps/desktop/src-tauri/capabilities/main.json")).permissions;
  const board = JSON.parse(read("apps/desktop/src-tauri/capabilities/board.json")).permissions;
  assert.deepEqual(board.filter(p => p.startsWith("allow-")).sort(),
    ["allow-get-board-settings", "allow-get-board-view", "allow-log-ui-error"]);
  const permissions = [...new Set([...main, ...board])];
  assert.equal(new Set(main).size, main.length);
  assert.ok(commands.length > 50);
  assert.equal(new Set(commands).size, commands.length);
  for (const command of commands) {
    assert.equal(permissions.filter(x => x === "allow-" + command.replaceAll("_", "-")).length, 1, command);
  }
});
