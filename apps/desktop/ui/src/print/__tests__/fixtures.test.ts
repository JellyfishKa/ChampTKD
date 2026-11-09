import { readdirSync } from "node:fs";
import { join } from "node:path";
import type { BracketView, CallSheetView, ProtocolView } from "../../lib/view";
import bracket16 from "../../fixtures/print/bracket-16.json";
import bracket32 from "../../fixtures/print/bracket-32.json";
import bracket64 from "../../fixtures/print/bracket-64.json";
import callSheetAdvanced from "../../fixtures/print/call-sheet-advanced.json";
import callSheet from "../../fixtures/print/call-sheet.json";
import protocolDamaged from "../../fixtures/print/protocol-damaged.json";
import protocolMissing from "../../fixtures/print/protocol-missing.json";
import protocol from "../../fixtures/print/protocol.json";

// A JSON import types every string as `string`, so the check is on structure: every field of the
// hand-written type is present with the right kind of value.
type Widen<T> = T extends string
  ? string
  : T extends readonly unknown[]
    ? Widen<T[number]>[]
    : T extends object
      ? { [K in keyof T]: Widen<T[K]> }
      : T;

const sheets: Record<string, Widen<CallSheetView>> = {
  "call-sheet": callSheet,
  "call-sheet-advanced": callSheetAdvanced,
};

const protocols: Record<string, Widen<ProtocolView>> = {
  protocol,
  "protocol-damaged": protocolDamaged,
  "protocol-missing": protocolMissing,
};

type Division = Widen<{ id: number; label: string; bracket: BracketView | null }>;
const brackets: Record<string, Division> = {
  "bracket-16": bracket16,
  "bracket-32": bracket32,
  "bracket-64": bracket64,
};

test("every print fixture on disk is checked against its type", () => {
  const onDisk = readdirSync(join(__dirname, "..", "..", "fixtures", "print"))
    .filter((f) => f.endsWith(".json"))
    .map((f) => f.slice(0, -5))
    .sort();
  expect([...Object.keys(sheets), ...Object.keys(protocols), ...Object.keys(brackets)].sort()).toEqual(onDisk);
});

test("the print fixtures carry the shapes the sheets read", () => {
  expect(sheets["call-sheet"].categories[0].pairs[0].red.entrant?.name).toBeTruthy();
  expect(protocols.protocol.lines.length).toBeGreaterThan(0);
  expect(protocols["protocol-damaged"].status).toEqual({ state: "damaged", records: 3 });
  expect(protocols["protocol-missing"].status).toEqual({ state: "missing" });
  expect(brackets["bracket-16"].bracket?.rounds).toHaveLength(4);
  expect(brackets["bracket-32"].bracket?.rounds).toHaveLength(5);
  expect(brackets["bracket-64"].bracket?.rounds).toHaveLength(6);
});
