import type { SecretaryDraftFile, SecretaryInput } from "../api";

export function decodeDraft(file: SecretaryDraftFile) {
  const { input, tab, preview } = JSON.parse(file.draftPayload) as {
    input: SecretaryInput; tab?: unknown; preview?: unknown;
  };
  if (typeof input?.name !== "string" || typeof input.signups !== "string" ||
      (input.extraMats != null && (!Array.isArray(input.extraMats) ||
        !input.extraMats.every(n => Number.isInteger(n) && n >= 1 && n <= 50)))) {
    throw "secretary.errors.draftInvalid";
  }
  return { input, tab, preview: preview === true, path: file.draftPath };
}

// Pass the file across routes even when browser storage is full.
let pending: ReturnType<typeof decodeDraft> | null = null;
export function stageDraft(file: SecretaryDraftFile | null) {
  pending = file && decodeDraft(file);
}
export function pendingDraft() { return pending; }
