import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import type { SecretaryBracketEdit, SecretaryDivision, SecretaryGroupEdit, SecretaryParticipant, SecretarySummary, SecretarySignupRow } from "../api";
import { LateEntrantForm } from "./LateEntrantForm";
import { Dialog } from "../operator/Dialog";
import { suggestCategoryName } from "./categoryAutoName";
import presets from "./roster-presets.json";
import "./group-editor.css";

const RE_FEMALE = new RegExp(presets.categoryPatterns.female, "i");
const RE_MALE = new RegExp(presets.categoryPatterns.male, "i");
const RE_AGE_RANGE = new RegExp(presets.categoryPatterns.ageRange);
const RE_AGE_PLUS = new RegExp(presets.categoryPatterns.agePlus);
const RE_AGE_SINGLE = new RegExp(presets.categoryPatterns.ageSingle);
const RE_GUP = new RegExp(presets.categoryPatterns.gup);
const RE_DAN = new RegExp(presets.categoryPatterns.dan);
const RE_WEIGHT_RANGE = new RegExp(presets.categoryPatterns.weightRange);
const RE_WEIGHT_SINGLE = new RegExp(presets.categoryPatterns.weightSingle);
const RE_YO = new RegExp(presets.yo, "g");

interface ParsedCategory {
  sex: "m" | "f" | null;
  ageMin: number | null;
  ageMax: number | null;
  grade: number | null; // 10..1 gup => 1..10, 1..6 dan => 11..16
  weight: number | null;
}

function parseCategory(name: string): ParsedCategory {
  const low = name.toLowerCase();
  const sex: "m" | "f" | null = RE_FEMALE.test(low) ? "f" : RE_MALE.test(low) ? "m" : null;

  let ageMin: number | null = null;
  let ageMax: number | null = null;
  const ageRange = low.match(RE_AGE_RANGE);
  const agePlus = low.match(RE_AGE_PLUS);
  const ageSingle = low.match(RE_AGE_SINGLE);
  if (ageRange) {
    ageMin = Number(ageRange[1]);
    ageMax = Number(ageRange[2]);
  } else if (agePlus) {
    ageMin = Number(agePlus[1] ?? agePlus[2]);
    ageMax = ageMin + 10;
  } else if (ageSingle) {
    ageMin = Number(ageSingle[1]);
    ageMax = ageMin;
  }

  let grade: number | null = null;
  const gup = low.match(RE_GUP);
  const dan = low.match(RE_DAN);
  if (gup) grade = 11 - Number(gup[1]);
  else if (dan) grade = 10 + Number(dan[1]);

  let weight: number | null = null;
  const wRange = low.match(RE_WEIGHT_RANGE);
  const wSingle = low.match(RE_WEIGHT_SINGLE);
  if (wRange) weight = (Number(wRange[1]) + Number(wRange[2])) / 2;
  else if (wSingle) weight = Number(wSingle[1]);

  return { sex, ageMin, ageMax, grade, weight };
}

interface SuggestedGroup {
  division: SecretaryDivision;
  score: number;
  reasons: string[];
}

function rankSuggestions(
  source: SecretaryDivision,
  candidates: SecretaryDivision[],
  labels: { sameSex: string; sameAge: string; nearAge: string; nearGrade: string; nearWeight: string; soloPair: string },
): SuggestedGroup[] {
  const s = parseCategory(source.name);
  return candidates
    .map((division) => {
      const c = parseCategory(division.name);
      let score = 0;
      const reasons: string[] = [];

      if (s.sex && c.sex) {
        if (s.sex === c.sex) {
          score += 40;
          reasons.push(labels.sameSex);
        } else {
          score -= 30;
        }
      }

      if (s.ageMin !== null && c.ageMin !== null && s.ageMax !== null && c.ageMax !== null) {
        const sMid = (s.ageMin + s.ageMax) / 2;
        const cMid = (c.ageMin + c.ageMax) / 2;
        const diff = Math.abs(sMid - cMid);
        if (diff <= 0.5) {
          score += 35;
          reasons.push(labels.sameAge);
        } else if (diff <= 2.5) {
          score += 18;
          reasons.push(labels.nearAge);
        } else {
          score -= Math.min(25, diff * 3);
        }
      }

      if (s.grade !== null && c.grade !== null) {
        const diff = Math.abs(s.grade - c.grade);
        if (diff === 0) {
          score += 24;
          reasons.push(labels.nearGrade);
        } else if (diff <= 2) {
          score += 20 - diff * 5;
          reasons.push(labels.nearGrade);
        } else {
          score -= Math.min(18, diff * 2);
        }
      }

      if (s.weight !== null && c.weight !== null) {
        const diff = Math.abs(s.weight - c.weight);
        if (diff <= 6) {
          score += 22;
          reasons.push(labels.nearWeight);
        } else if (diff <= 12) {
          score += 10;
          reasons.push(labels.nearWeight);
        } else {
          score -= Math.min(20, diff);
        }
      }

      if (source.athleteCount <= 1 && division.athleteCount <= 1) {
        score += 14;
        reasons.push(labels.soloPair);
      } else if (source.athleteCount <= 1 && division.athleteCount <= 3) {
        score += 6;
      }

      return { division, score, reasons };
    })
    .sort((a, b) => b.score - a.score || a.division.athleteCount - b.division.athleteCount || a.division.name.localeCompare(b.division.name));
}

function normalizeSearch(value: string): string {
  return value.toLowerCase().replace(RE_YO, presets.ye);
}

function matchesQuery(division: SecretaryDivision, query: string): boolean {
  const words = normalizeSearch(query).trim().split(/\s+/).filter(Boolean);
  if (!words.length) return true;
  const haystack = normalizeSearch(
    [division.name, division.code ?? "", ...(division.entrants ?? []).map((e) => e.name)].join(" "),
  );
  return words.every((w) => haystack.includes(w));
}

export function GroupEditor({ summary, saved, busy, onGroup, onBracket, onRegister, onInspectAthlete, onOpenBracket }: {
  summary: SecretarySummary; saved: boolean; busy: boolean;
  onRegister?: (group: string, row: SecretarySignupRow) => void;
  onGroup: (edit: SecretaryGroupEdit) => void;
  onBracket: (edit: SecretaryBracketEdit, confirmed: boolean) => void;
  onInspectAthlete?: (name: string) => void;
  onOpenBracket?: (divisionId: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const details = useMemo(() => {
    const kg = new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 3 });
    return new Map(summary.athletes?.map(({ id, age, qualification, weightGrams }) => {
      const rank = qualification?.match(/^(\d+) (\u0433\u0443\u043f|\u0434\u0430\u043d)$/i);
      const parts = [
        age != null && t("secretary.groupEditor.age", { count: age }),
        rank ? t(rank[2].toLowerCase() === "\u0433\u0443\u043f" ? "statistics.gup" : "statistics.dan", { number: rank[1] }) : qualification,
        weightGrams != null && weightGrams > 0 && t("secretary.groupEditor.weight", { value: kg.format(weightGrams / 1000) }),
      ].filter(Boolean);
      return [id, parts.join(" · ")] as const;
    }));
  }, [summary.athletes, i18n.language, t]);
  function participantText({ name, participant }: { name: string; participant: SecretaryParticipant }) {
    const info = "Athlete" in participant && details.get(participant.Athlete);
    return info ? `${name} · ${info}` : name;
  }
  const [source, setSource] = useState("");
  const [target, setTarget] = useState("");
  const [selected, setSelected] = useState<number[]>([]);
  const [targetSelected, setTargetSelected] = useState<number | null>(null);
  const [sourceQuery, setSourceQuery] = useState("");
  const [targetQuery, setTargetQuery] = useState("");
  const [soloOnly, setSoloOnly] = useState(false);
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameText, setRenameText] = useState("");
  const [manualRenamedIds, setManualRenamedIds] = useState<string[]>([]);
  const [autoRenameWatch, setAutoRenameWatch] = useState<{ divisionId: string; prevSignature: string } | null>(null);
  const [add, setAdd] = useState("");
  const [pending, setPending] = useState<SecretaryBracketEdit | null>(null);

  const soloCount = useMemo(
    () => summary.divisions.filter((d) => d.athleteCount < 2).length,
    [summary.divisions],
  );

  const activeSoloOnly = soloOnly && soloCount > 0;
  const filteredSources = useMemo(
    () => summary.divisions.filter((d) => (!activeSoloOnly || d.athleteCount < 2) && matchesQuery(d, sourceQuery)),
    [summary.divisions, activeSoloOnly, sourceQuery],
  );

  const sourceFiltering = Boolean(sourceQuery.trim() || activeSoloOnly);
  const group = sourceFiltering
    ? (filteredSources.find((d) => d.id === source) ?? filteredSources[0])
    : (summary.divisions.find((d) => d.id === source) ?? summary.divisions[0]);

  const others = useMemo(
    () => summary.divisions.filter((d) => d.id !== group?.id && (group?.compatibleGroupIds !== undefined
      ? group.compatibleGroupIds.includes(d.id) : !group?.discipline || !d.discipline || group.discipline === d.discipline)),
    [summary.divisions, group],
  );

  const filteredOthers = useMemo(
    () => others.filter((d) => matchesQuery(d, targetQuery)),
    [others, targetQuery],
  );

  const targetFiltering = Boolean(targetQuery.trim());
  const destination = targetFiltering
    ? (filteredOthers.find((d) => d.id === target) ?? filteredOthers[0])
    : (target ? others.find((d) => d.id === target) : others[0]);
  const targetMissing = !targetFiltering && Boolean(target) && !destination;

  const suggestions = useMemo(() => {
    if (!group || !others.length) return [];
    return rankSuggestions(group, others, {
      sameSex: t("secretary.groupEditor.reasonSex"),
      sameAge: t("secretary.groupEditor.reasonSameAge"),
      nearAge: t("secretary.groupEditor.reasonNearAge"),
      nearGrade: t("secretary.groupEditor.reasonGrade"),
      nearWeight: t("secretary.groupEditor.reasonWeight"),
      soloPair: t("secretary.groupEditor.reasonSolo"),
    }).slice(0, 5);
  }, [group, others, t]);

  const entrants = group?.entrants ?? [];
  const checked = selected.filter((id) => entrants.some((e) => e.id === id));
  const canMakeSubgroup = group?.discipline === "tul" && !group.blackBelt
    && entrants.length >= 6 && entrants.every((e) => "Athlete" in e.participant);
  const validSubgroup = (checked.length === 3 || checked.length === 4) && entrants.length - checked.length >= 3;
  const targetEntrants = destination?.entrants ?? [];
  const activeTargetEntrant = targetSelected !== null && targetEntrants.some((e) => e.id === targetSelected)
    ? targetSelected
    : null;
  const candidates = group?.lateEntries ?? [];
  const candidate = candidates.find((a) => String(a.id) === add) ?? candidates[0];

  const apply = (edit: SecretaryBracketEdit) => {
    if (saved) setPending(edit);
    else onBracket(edit, false);
  };

  function beginRename(div: SecretaryDivision) {
    setRenamingId(div.id);
    setRenameText(div.name);
  }

  function submitRename(div: SecretaryDivision) {
    const trimmed = renameText.trim();
    if (!trimmed || trimmed === div.name) {
      setRenamingId(null);
      return;
    }
    setManualRenamedIds((prev) => (prev.includes(div.id) ? prev : [...prev, div.id]));
    onGroup({ kind: "rename", source: div.id, name: trimmed });
    setRenamingId(null);
  }

  function signatureOf(div: SecretaryDivision | undefined): string {
    return (div?.entrants ?? []).map((e) => e.id).sort((a, b) => a - b).join(",");
  }

  function dispatchGroupEdit(edit: SecretaryGroupEdit) {
    if (edit.kind === "move" || edit.kind === "merge" || edit.kind === "swapBetween") {
      const targetDiv = summary.divisions.find((d) => d.id === edit.target);
      if (targetDiv) {
        setAutoRenameWatch({ divisionId: targetDiv.id, prevSignature: signatureOf(targetDiv) });
      }
    }
    onGroup(edit);
  }

  const autoRenamePrompt = useMemo(() => {
    if (!autoRenameWatch) return null;
    const div = summary.divisions.find((d) => d.id === autoRenameWatch.divisionId);
    if (!div || signatureOf(div) === autoRenameWatch.prevSignature) return null;
    const suggested = suggestCategoryName(div, summary.athletes, {
      ageRange: (min, max) => t("secretary.groupEditor.autoAgeRange", { min, max }),
      ageSingle: (age) => t("secretary.groupEditor.age", { count: age }),
      gup: (number) => t("statistics.gup", { number }),
      dan: (number) => t("statistics.dan", { number }),
      weightRange: (min, max) => t("secretary.groupEditor.autoWeightRange", { min, max }),
      weightUpTo: (max) => t("secretary.groupEditor.autoWeightUpTo", { max }),
    });
    if (!suggested) return null;
    return {
      divisionId: div.id,
      current: div.name,
      suggested,
      wasManual: manualRenamedIds.includes(div.id),
    };
  }, [autoRenameWatch, manualRenamedIds, summary.athletes, summary.divisions, t]);

  return <section className="secretary-day ge-root" aria-label={t("secretary.groupEditor.title")}>
    {(summary.unassigned?.length ?? 0) > 0 && <div role="status">
      <h4>{t("secretary.groupEditor.unassigned")}</h4>
      <ul>{summary.unassigned?.map((u, index) => <li key={index}>{participantText(u)}: {u.reason}{" "}
        {!saved && group && u.eligibleGroupIds?.includes(group.id) && <button className="secretary-button" type="button" disabled={busy} onClick={() => onGroup({ kind: "place", participant: u.participant, target: group.id })}>
          {t("secretary.groupEditor.place", { name: group.name })}
        </button>}
      </li>)}</ul>
    </div>}

    <details className="ge-details">
      <summary>{t("secretary.groupEditor.title")}</summary>
      {summary.divisions.length > 0 && <>
        <div className="ge-board">
          <div className="ge-pane">
            <div className="ge-pane-head">
              <span className="ge-pane-title">{t("secretary.groupEditor.sourcePane")}</span>
              {group && <span className={`ge-badge${group.athleteCount < 2 ? " ge-badge-solo" : group.athleteCount === 2 && group.discipline !== "scored" ? " ge-badge-pair" : ""}`}>
                {group.athleteCount === 2 && group.discipline !== "scored"
                  ? t("secretary.groupEditor.finalPairBadge")
                  : t("secretary.groupEditor.count", { count: group.athleteCount })}
              </span>}
            </div>
            {group && group.athleteCount < 2 && suggestions.length > 0 && (
              <div className="ge-toolbar">
                <button
                  type="button"
                  className="secretary-button secretary-primary"
                  disabled={busy}
                  onClick={() => dispatchGroupEdit({ kind: "merge", source: group.id, target: suggestions[0].division.id, override: false })}
                >
                  {t("secretary.groupEditor.mergeBest", { name: suggestions[0].division.name })}
                </button>
              </div>
            )}
            <div className="ge-toolbar">
              <input
                type="search"
                className="ge-search"
                value={sourceQuery}
                disabled={busy}
                placeholder={t("secretary.groupEditor.searchSource")}
                aria-label={t("secretary.groupEditor.searchSource")}
                onChange={(e) => { setSourceQuery(e.target.value); setSelected([]); }}
              />
              {soloCount > 0 && (
                <label>
                  <input type="checkbox" checked={soloOnly} disabled={busy} onChange={(e) => { setSoloOnly(e.target.checked); setSelected([]); }} />{" "}
                  {t("secretary.groupEditor.soloOnly", { count: soloCount })}
                </label>
              )}
            </div>
            {!group ? (
              <p role="status" className="secretary-muted">{t("secretary.rosterManager.empty")}</p>
            ) : (
            <>
            <label className="ge-select-label">
              {t("secretary.category")} ({filteredSources.length})
              <select
                value={group.id}
                disabled={busy}
                onChange={(e) => { setSource(e.target.value); setSelected([]); setRenamingId(null); }}
              >
                {filteredSources.map((d) => (
                  <option key={d.id} value={d.id}>{d.name} ({d.athleteCount})</option>
                ))}
              </select>
            </label>

            {renamingId === group.id ? (
                <div className="ge-rename-row">
                  <input
                    type="text"
                    value={renameText}
                    disabled={busy}
                    maxLength={200}
                    aria-label={t("secretary.groupEditor.renameInput")}
                    onChange={(e) => setRenameText(e.target.value)}
                    onKeyDown={(e) => { if (e.key === "Enter") submitRename(group); if (e.key === "Escape") setRenamingId(null); }}
                  />
                  <button className="secretary-button secretary-primary" type="button" disabled={busy || !renameText.trim()} onClick={() => submitRename(group)}>
                    {t("secretary.groupEditor.renameSave")}
                  </button>
                  <button className="secretary-button" type="button" disabled={busy} onClick={() => setRenamingId(null)}>
                    {t("secretary.privateExport.cancel")}
                  </button>
                </div>
              ) : (
                <div className="ge-toolbar">
                  <button className="secretary-button" type="button" disabled={busy} onClick={() => beginRename(group)}>
                    {t("secretary.groupEditor.rename")}
                  </button>
                  {onOpenBracket && Boolean(group.matches?.length) && (
                    <button
                      className="secretary-button"
                      type="button"
                      disabled={busy}
                      title={t("secretary.draw.openEditorFor", { name: group.name })}
                      onClick={() => onOpenBracket(group.id)}
                    >
                      {t("secretary.draw.openEditor")}
                    </button>
                  )}
                </div>
              )}

            <fieldset className="ge-entrants" disabled={busy}>
              <legend>{t("secretary.groupEditor.select")}</legend>
              {entrants.map((e) => (
                <div className="ge-entrant-row" key={e.id}>
                  <label>
                    <input
                      type="checkbox"
                      checked={checked.includes(e.id)}
                      onChange={(event) => setSelected(event.target.checked ? [...checked, e.id] : checked.filter((id) => id !== e.id))}
                    />
                    <span>{participantText(e)}</span>
                  </label>
                  <div className="ge-toolbar">
                    {onInspectAthlete && (
                      <button
                        type="button"
                        className="secretary-button ge-quick-move"
                        disabled={busy}
                        title={t("secretary.rosterManager.openCard")}
                        onClick={() => onInspectAthlete(e.name)}
                      >
                        ✎
                      </button>
                    )}
                    {destination && (
                      <button
                        type="button"
                        className="secretary-button ge-quick-move"
                        disabled={busy}
                        title={t("secretary.groupEditor.quickMoveTitle", { name: e.name, target: destination.name })}
                        onClick={() => dispatchGroupEdit({ kind: "move", source: group.id, target: destination.id, entrant: e.id, override: false })}
                      >
                        →
                      </button>
                    )}
                  </div>
                </div>
              ))}
            </fieldset>
            </>
            )}
          </div>

          {group && <div className="ge-pane">
              <div className="ge-pane-head">
                <span className="ge-pane-title">{t("secretary.groupEditor.targetPane")}</span>
                {destination && (
                  <span className={`ge-badge${destination.athleteCount < 2 ? " ge-badge-solo" : ""}`}>
                    {t("secretary.groupEditor.count", { count: destination.athleteCount })}
                  </span>
                )}
              </div>

              {suggestions.length > 0 && (
                <div className="ge-suggestions">
                  <span className="ge-suggestions-title">{t("secretary.groupEditor.suggestions")}</span>
                  <div className="ge-chips">
                    {suggestions.map(({ division, reasons }) => (
                      <button
                        key={division.id}
                        type="button"
                        className="ge-chip"
                        data-active={destination?.id === division.id}
                        disabled={busy}
                        onClick={() => { setTarget(division.id); setTargetSelected(null); setTargetQuery(""); }}
                      >
                        <span>{division.name}</span>
                        <span className="ge-chip-meta">
                          {t("secretary.groupEditor.count", { count: division.athleteCount })}
                          {reasons.length > 0 ? ` · ${reasons.slice(0, 2).join(", ")}` : ""}
                        </span>
                      </button>
                    ))}
                  </div>
                </div>
              )}

              {!others.length ? (
                <p role="status">{t("secretaryUx.noCompatibleGroup")}</p>
              ) : (
                <>
                  <div className="ge-toolbar">
                    <input
                      type="search"
                      className="ge-search"
                      value={targetQuery}
                      disabled={busy}
                      placeholder={t("secretary.groupEditor.searchTarget")}
                      aria-label={t("secretary.groupEditor.searchTarget")}
                      onChange={(e) => { setTargetQuery(e.target.value); setTargetSelected(null); }}
                    />
                  </div>
                  <label className="ge-select-label">
                    {t("secretary.groupEditor.target")}
                    <select
                      value={destination?.id ?? ""}
                      disabled={busy}
                      onChange={(e) => { setTarget(e.target.value); setTargetSelected(null); setRenamingId(null); }}
                    >
                      {(targetMissing || (targetFiltering && !filteredOthers.length)) && (
                        <option value="" disabled>{t("secretary.groupEditor.chooseTarget")}</option>
                      )}
                      {filteredOthers.map((d) => (
                        <option key={d.id} value={d.id}>{d.name} ({d.athleteCount})</option>
                      ))}
                    </select>
                  </label>

                  {destination && (
                    renamingId === destination.id ? (
                      <div className="ge-rename-row">
                        <input
                          type="text"
                          value={renameText}
                          disabled={busy}
                          maxLength={200}
                          aria-label={t("secretary.groupEditor.renameInput")}
                          onChange={(e) => setRenameText(e.target.value)}
                          onKeyDown={(e) => { if (e.key === "Enter") submitRename(destination); if (e.key === "Escape") setRenamingId(null); }}
                        />
                        <button className="secretary-button secretary-primary" type="button" disabled={busy || !renameText.trim()} onClick={() => submitRename(destination)}>
                          {t("secretary.groupEditor.renameSave")}
                        </button>
                        <button className="secretary-button" type="button" disabled={busy} onClick={() => setRenamingId(null)}>
                          {t("secretary.privateExport.cancel")}
                        </button>
                      </div>
                    ) : (
                      <div className="ge-toolbar">
                        <button className="secretary-button" type="button" disabled={busy} onClick={() => beginRename(destination)}>
                          {t("secretary.groupEditor.renameTarget")}
                        </button>
                        {onOpenBracket && Boolean(destination.matches?.length) && (
                          <button
                            className="secretary-button"
                            type="button"
                            disabled={busy}
                            title={t("secretary.draw.openEditorFor", { name: destination.name })}
                            onClick={() => onOpenBracket(destination.id)}
                          >
                            {t("secretary.draw.openEditor")}
                          </button>
                        )}
                      </div>
                    )
                  )}

                  {destination && (
                    <fieldset className="ge-entrants" disabled={busy}>
                      <legend>{t("secretary.groupEditor.selectTargetEntrant")}</legend>
                      {targetEntrants.map((e) => (
                        <div className="ge-entrant-row" key={e.id}>
                          <label>
                            <input
                              type="checkbox"
                              checked={activeTargetEntrant === e.id}
                              onChange={(event) => setTargetSelected(event.target.checked ? e.id : null)}
                            />
                            <span>{participantText(e)}</span>
                          </label>
                          {onInspectAthlete && (
                            <button
                              type="button"
                              className="secretary-button ge-quick-move"
                              disabled={busy}
                              title={t("secretary.rosterManager.openCard")}
                              onClick={() => onInspectAthlete(e.name)}
                            >
                              ✎
                            </button>
                          )}
                        </div>
                      ))}
                    </fieldset>
                  )}
                </>
              )}
            </div>}
        </div>

        {group && <div className="ge-actions-bar">
          <button
            className="secretary-button secretary-primary"
            type="button"
            disabled={busy || !destination || checked.length !== 1}
            onClick={() => destination && dispatchGroupEdit({ kind: "move", source: group.id, target: destination.id, entrant: checked[0], override: false })}
          >
            {t("secretary.groupEditor.move")}
          </button>
          <button
            className="secretary-button"
            type="button"
            disabled={busy || !destination || checked.length !== 1 || activeTargetEntrant === null}
            onClick={() => destination && activeTargetEntrant !== null && dispatchGroupEdit({
              kind: "swapBetween",
              source: group.id,
              target: destination.id,
              sourceEntrant: checked[0],
              targetEntrant: activeTargetEntrant,
              override: false,
            })}
          >
            {t("secretary.groupEditor.swapBetween")}
          </button>
          <button
            className="secretary-button"
            type="button"
            disabled={busy || !destination}
            onClick={() => destination && dispatchGroupEdit({ kind: "merge", source: group.id, target: destination.id, override: false })}
          >
            {t("secretary.groupEditor.merge")}
          </button>
          <button
            className="secretary-button"
            type="button"
            disabled={busy || !checked.length || checked.length === entrants.length}
            onClick={() => onGroup({ kind: "split", source: group.id, entrants: checked })}
          >
            {t("secretary.groupEditor.split")}
          </button>
          {canMakeSubgroup && <button
            className="secretary-button"
            type="button"
            aria-describedby="ge-subgroup-hint"
            disabled={busy || Boolean(group.formatLock) || !validSubgroup}
            onClick={() => onGroup({ kind: "split", source: group.id, entrants: checked })}
          >
            {t("secretary.groupEditor.createSubgroup")}
          </button>}
          <span className="secretary-muted">{t(saved ? "secretary.groupEditor.savedRedraw" : "secretary.groupEditor.redraw")}</span>
          {canMakeSubgroup && <span className="secretary-muted" id="ge-subgroup-hint">{t("secretary.groupEditor.createSubgroupHint")}</span>}
        </div>}

        {group && group.discipline !== "scored" && <>
          <p>{t("secretary.groupEditor.preserve")}</p>
          <label><input type="checkbox" disabled={busy} checked={group.thirdPlaceMatch ?? false} onChange={(e) => apply({ kind: "thirdPlace", group: group.id, enabled: e.target.checked })} /> {t("secretary.groupEditor.thirdPlace")}</label>
          {saved && group.canRegister && onRegister && <LateEntrantForm busy={busy} onAdd={(row) => onRegister(group.id, row)} />}
          <div className="secretary-actions">
            <button className="secretary-button" type="button" disabled={busy || checked.length !== 2} onClick={() => apply({ kind: "swap", group: group.id, first: checked[0], second: checked[1] })}>{t("secretary.groupEditor.swap")}</button>
            <button className="secretary-button" type="button" disabled={busy || checked.length !== 1} onClick={() => apply({ kind: "remove", group: group.id, entrant: checked[0] })}>{t("secretary.groupEditor.remove")}</button>
            {candidate && <><label>{t("secretary.groupEditor.late")}{" "}<select value={candidate.id} disabled={busy} onChange={(e) => setAdd(e.target.value)}>
              {candidates.map((a) => <option key={a.id} value={a.id}>{participantText(a)}</option>)}
            </select></label><button className="secretary-button" type="button" disabled={busy} onClick={() => apply({ kind: "add", group: group.id, participant: candidate.participant })}>{t("secretary.groupEditor.add")}</button></>}
          </div>
        </>}
      </>}
    </details>
    {pending && <Dialog title={t("secretary.groupEditor.confirmTitle")} onClose={() => setPending(null)} actions={[
      { label: t("secretary.privateExport.cancel"), onClick: () => setPending(null) },
      { label: t("secretary.groupEditor.apply"), tone: "main", onClick: () => { onBracket(pending, true); setPending(null); } },
    ]}><p>{t("secretary.groupEditor.confirmBody")}</p></Dialog>}
    {autoRenamePrompt && <Dialog title={t("secretary.groupEditor.autoRenameTitle")} onClose={() => setAutoRenameWatch(null)} actions={[
      { label: t("secretary.groupEditor.autoRenameKeep"), onClick: () => setAutoRenameWatch(null) },
      {
        label: t("secretary.groupEditor.autoRenameApply"),
        tone: "main",
        onClick: () => {
          onGroup({ kind: "rename", source: autoRenamePrompt.divisionId, name: autoRenamePrompt.suggested });
          setAutoRenameWatch(null);
        },
      },
    ]}><p style={{ whiteSpace: "pre-line" }}>{t(autoRenamePrompt.wasManual ? "secretary.groupEditor.autoRenameManualBody" : "secretary.groupEditor.autoRenameBody", { current: autoRenamePrompt.current, suggested: autoRenamePrompt.suggested })}</p></Dialog>}
  </section>;
}
