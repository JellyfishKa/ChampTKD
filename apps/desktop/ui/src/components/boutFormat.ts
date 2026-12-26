import type { BoutStage, SecretaryBoutFormat as Format } from "../api";

export const presets = ["final", "semi", "quarter", "eighth"];
export type Fields = { tuls: 1 | 2; rounds: string; seconds: string };
export type Stage = { id: number; stage: string; count: string; fields: Fields };
export type Draft = { strikes?: number; first: Fields; later: Stage[]; enabled: boolean };

function list<T>(value?: T | T[]): T[] {
  return value == null ? [] : Array.isArray(value) ? value : [value];
}

export function initially(format: Format): Draft {
  if (format.kind === "powerMeter") {
    return { strikes: format.strikes, first: { tuls: 1, rounds: "", seconds: "" }, later: [], enabled: false };
  }
  const first: Fields = format.kind === "tul"
    ? { tuls: format.tuls, rounds: "", seconds: "" }
    : { tuls: 1, rounds: String(format.rounds), seconds: String(format.roundSeconds) };
  function rule({ count, from }: BoutStage, id: number, fields: Fields): Stage {
    const stage = from === "afterRounds" ? "after" : presets[count - 1] ?? "last";
    return { id, stage, count: String(count), fields };
  }
  const later = format.kind === "tul"
    ? list(format.later).map((next, id) => rule(next, id, { ...first, tuls: next.tuls }))
    : list(format.later).map((next, id) => rule(next, id, {
      ...first, rounds: format.fixedRounds ? first.rounds : String(next.rounds), seconds: String(next.roundSeconds),
    }));
  return { first, later, enabled: later.length > 0 };
}

function boundary({ stage, count }: Stage): BoutStage {
  return { from: stage === "after" ? "afterRounds" : "lastRounds", count: Number(count) };
}

export function duplicateIds(rules: Stage[]): Set<number> {
  const first = new Map<string, number>();
  const duplicates = new Set<number>();
  for (const rule of rules) {
    const { from, count } = boundary(rule);
    const key = from + count;
    const previous = first.get(key);
    if (previous !== undefined) {
      duplicates.add(previous);
      duplicates.add(rule.id);
    } else first.set(key, rule.id);
  }
  return duplicates;
}

export function validCount(rule: Stage) {
  const count = Number(rule.count);
  return Number.isInteger(count) && count >= 1 && count <= 31;
}

export function appendStage(draft: Draft): Draft {
  const { first, later } = draft;
  const previous = later[later.length - 1];
  const fields = previous?.fields ?? first;
  // Offer the closest available named phase, then unused bracket rounds.
  for (const after of [false, true]) {
    const used = new Set(later.filter(r => (r.stage === "after") === after).map(r => Number(r.count)));
    for (let count = 1; count <= 31; count++) {
      if (used.has(count)) continue;
      const stage = after ? "after" : presets[count - 1] ?? "last";
      const next = { id: (previous?.id ?? -1) + 1, stage, count: String(count), fields };
      return { ...draft, enabled: true, later: [...later, next] };
    }
  }
  return draft;
}

// Draw sizes may differ. Never infer the actual crossover of the two kinds
// of boundary from athlete count or from the order the user entered them in.
export function ordered(rules: Stage[]): Stage[] {
  return [...rules].sort((a, b) => {
    const after = a.stage === "after";
    if (after !== (b.stage === "after")) return after ? -1 : 1;
    return (after ? 1 : -1) * (Number(a.count) - Number(b.count));
  });
}

function packed<T>(rules: T[]) {
  if (!rules.length) return {};
  return { later: rules.length === 1 ? rules[0] : rules };
}

export function applied(format: Format, draft: Draft): Format {
  if (format.kind === "powerMeter") return { kind: "powerMeter", strikes: draft.strikes ?? format.strikes };
  const rules = draft.enabled ? draft.later : [];
  if (format.kind === "tul") {
    return { kind: "tul", tuls: draft.first.tuls,
      ...packed(rules.map(rule => ({ ...boundary(rule), tuls: rule.fields.tuls }))) };
  }
  const timing = (fields: Fields) => ({
    rounds: format.fixedRounds ? format.rounds : Number(fields.rounds),
    roundSeconds: Number(fields.seconds),
  });
  return { kind: "sparring", ...timing(draft.first),
    ...packed(rules.map(rule => ({ ...boundary(rule), ...timing(rule.fields) }))) };
}

export function mixedFormats(formats: Format[], suggested: Draft): boolean {
  if (formats.length < 2) return false;
  const common = { ...suggested, later: ordered(suggested.later) };
  return formats.some(format => {
    const current = initially(format);
    current.later = ordered(current.later);
    return JSON.stringify(applied(format, common)) !== JSON.stringify(applied(format, current));
  });
}
