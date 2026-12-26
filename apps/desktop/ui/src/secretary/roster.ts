import type { SecretaryInput, SecretaryLdjRow, SecretarySignupRow } from "../api";

// Mirrors Rust tidy_name: only whitespace is normalized, not spelling or case.
const rosterName = (name: string) => name.replace(/\p{White_Space}+/gu, " ").replace(/^ | $/g, "");

const sameSportData = (before: SecretarySignupRow, after: SecretarySignupRow) =>
  before.rowNo === after.rowNo && before.weightCategory === after.weightCategory &&
  rosterName(before.fullName) === rosterName(after.fullName) && before.birthDate === after.birthDate &&
  before.sex === after.sex && before.techQual === after.techQual &&
  before.tulQual === after.tulQual && before.weight === after.weight &&
  before.club === after.club && before.region === after.region && before.federation === after.federation &&
  before.department === after.department && before.district === after.district &&
  before.disciplines === after.disciplines && before.programmesSpecified === after.programmesSpecified &&
  JSON.stringify(before.legacyTeamFlags ?? []) === JSON.stringify(after.legacyTeamFlags ?? []);

const sameLdjSportData = (before: SecretaryLdjRow, after: SecretaryLdjRow) =>
  before.document === after.document && before.full_name === after.full_name &&
  before.sex === after.sex && before.birth_date === after.birth_date &&
  before.tech_qual === after.tech_qual && before.weight === after.weight &&
  before.club === after.club && before.department === after.department &&
  JSON.stringify(before.disciplines) === JSON.stringify(after.disciplines);

export function hasRosterAdjustments(input: SecretaryInput) {
  return Boolean(input.teams?.length || hasCategoryAdjustments(input) ||
    input.correctionLog?.length || Object.keys(input.entryOverrides ?? {}).length ||
    Object.keys(input.mandateByAthlete ?? {}).length);
}

export function hasCategoryAdjustments(input: SecretaryInput) {
  return Boolean(input.groupEdits?.length || input.bracketEdits?.length ||
    Object.keys(input.categoryCodes ?? {}).length || Object.keys(input.matByDivision ?? {}).length ||
    Object.keys(input.orderByDivision ?? {}).length || Object.keys(input.reportingByDivision ?? {}).length);
}

export function changedCategorySettings(input: SecretaryInput, patch: Partial<SecretaryInput>): SecretaryInput {
  return { ...input, ...patch, groupEdits: undefined, bracketEdits: undefined, matByDivision: undefined,
    orderByDivision: undefined, reportingByDivision: undefined, categoryCodes: undefined };
}

export function replaceSignupFile(rows: SecretarySignupRow[], incoming: SecretarySignupRow[], source: string, previousSource?: string) {
  const belongsToSource = (row: SecretarySignupRow) => Boolean(previousSource && row.sourceFile === previousSource);
  const original = rows.filter(belongsToSource);
  const usedNames = new Set(rows.map((row) => row.sourceFile));
  let sourceKey = previousSource ?? source;
  for (let number = 2; !previousSource && usedNames.has(sourceKey); number++) {
    sourceKey = `${source} (${number})`;
  }
  const identity = (row: SecretarySignupRow) => {
    const date = row.birthDate.trim().replace(/^(\d{2})\.(\d{2})\.(\d{4})$/, "$3-$2-$1");
    const sexRaw = row.sex.trim().toLowerCase();
    const sex = /^(\u043c|\u043c\u0443\u0436|m|male)/.test(sexRaw) ? "m"
      : /^(\u0436|\u0436\u0435\u043d|f|female)/.test(sexRaw) ? "f" : sexRaw;
    const name = row.fullName.trim().toLowerCase().replace(/\u0451/g, "\u0435").replace(/\s+/g, " ");
    return JSON.stringify([name, date, sex]);
  };
  const previous = new Map(original.map((row) => [identity(row), row]));
  const replacements = incoming.map((row) => ({
    ...row, sourceFile: sourceKey,
    weight: row.weight || previous.get(identity(row))?.weight || "",
  }));
  const duplicates = new Map(rows.filter((row) => !belongsToSource(row)).map((row) => [identity(row), row]));
  for (const row of replacements) {
    const existing = duplicates.get(identity(row));
    if (existing) return { duplicate: row, existing };
    duplicates.set(identity(row), row);
  }
  const first = rows.findIndex(belongsToSource);
  if (first < 0) return { rows: [...rows, ...replacements] };
  if (original.length === replacements.length && replacements.every((row) => previous.has(identity(row)))) {
    const byIdentity = new Map(replacements.map((row) => [identity(row), row]));
    return { rows: rows.map((row) => belongsToSource(row) ? byIdentity.get(identity(row))! : row) };
  }
  return { rows: [...rows.slice(0, first), ...replacements, ...rows.slice(first).filter((row) => !belongsToSource(row))] };
}

function normalizeSignupsText(text: string): string {
  return text
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean)
    .join("\n");
}

/** Imported rows change ordinal entry identifiers. Preserve source rows, discard
 * adjustments keyed to the old identifiers; the saved source file stays intact. */
export function changedRoster(input: SecretaryInput, patch: Partial<SecretaryInput>): SecretaryInput {
  const previous = input.signupRows;
  const previousFiles = input.ldjFiles;
  const { signupRows, ldjFiles, signups } = patch;
  if (Object.keys(patch).length === 1 && (
    (signups !== undefined && normalizeSignupsText(input.signups) === normalizeSignupsText(signups)) ||
    (signupRows && previous && previous.length === signupRows.length && previous.every((row, i) => sameSportData(row, signupRows[i]))) ||
    (ldjFiles && previousFiles && previousFiles.length === ldjFiles.length && previousFiles.every((file, i) => file.id === ldjFiles[i].id &&
      file.region === ldjFiles[i].region &&
      file.rows.length === ldjFiles[i].rows.length && file.rows.every((row, j) => sameLdjSportData(row, ldjFiles[i].rows[j]))))
  )) {
    return { ...input, ...patch };
  }
  return {
    ...input, ...patch, teams: [], groupEdits: [], bracketEdits: [],
    correctionLog: [], entryOverrides: {}, mandateByAthlete: undefined,
    matByDivision: undefined, orderByDivision: undefined, reportingByDivision: undefined,
    categoryCodes: undefined,
  };
}
