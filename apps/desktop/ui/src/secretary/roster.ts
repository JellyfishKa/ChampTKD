import type { SecretaryInput } from "../api";

/** Imported rows change ordinal entry identifiers. Preserve source rows, discard
 * adjustments keyed to the old identifiers; the saved source file stays intact. */
export function changedRoster(input: SecretaryInput, patch: Partial<SecretaryInput>): SecretaryInput {
  return {
    ...input, ...patch, teams: [], groupEdits: [], bracketEdits: [],
    correctionLog: [], entryOverrides: {}, mandateByAthlete: undefined,
    matByDivision: undefined, orderByDivision: undefined, reportingByDivision: undefined,
    categoryCodes: undefined,
  };
}
