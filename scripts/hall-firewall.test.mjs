import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const read = (file) => readFileSync(new URL(file, import.meta.url), "utf8");

test("hall helpers allow only the two local ChampTKD ports without weakening Windows defaults", () => {
  const canon = read("./allow-firewall.bat");
  const setup = read("./setup-hall-network.bat");
  assert.doesNotMatch(canon + setup, /DefaultOutboundAction|profile\s*=\s*any|Remove-NetFirewallRule/i);
  const allow = canon.split(/\r?\n/).filter((line) => /firewall add rule/i.test(line));
  assert.equal(allow.length, 2);
  for (const [i, port] of [47831, 47832].entries()) {
    assert.match(allow[i], new RegExp(`dir=in action=allow protocol=TCP localport=${port} profile=private,domain remoteip=localsubnet`, "i"));
  }
  assert.match(setup, /call "%~dp0allow-firewall\.bat"/i);
  assert.doesNotMatch(setup, /firewall add rule/i);
});
