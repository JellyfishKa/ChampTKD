import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Dialog } from "../operator/Dialog";
import type { PlanDivision } from "./autoMatPlan";
import presets from "./roster-presets.json";
import "./power-stand-planner.css";

const RE_AGE_RANGE = new RegExp(presets.categoryPatterns.ageRange, "i");
const RE_AGE_PLUS = new RegExp(presets.categoryPatterns.agePlus, "i");
const RE_AGE_SINGLE = new RegExp(presets.categoryPatterns.ageSingle, "i");
const STORAGE_KEY = "champtkd.powerStandPlan.v1";

interface SavedStandState {
  standCount: number;
  ageStand: Record<string, number>;
  divStand: Record<string, number>;
  mode: "load" | "age";
}

function loadSaved(): SavedStandState {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (raw) {
      const parsed = JSON.parse(raw) as Partial<SavedStandState>;
      return {
        standCount: Math.min(6, Math.max(1, Number(parsed.standCount) || 2)),
        ageStand: parsed.ageStand && typeof parsed.ageStand === "object" ? parsed.ageStand : {},
        divStand: parsed.divStand && typeof parsed.divStand === "object" ? parsed.divStand : {},
        mode: parsed.mode === "age" ? "age" : "load",
      };
    }
  } catch {
    // Ignore storage errors.
  }
  return { standCount: 2, ageStand: {}, divStand: {}, mode: "load" };
}

function persistState(state: SavedStandState) {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(state));
  } catch {
    // Ignore storage errors.
  }
}

function extractAgeGroup(name: string): { label: string; sortKey: number } {
  const mRange = name.match(RE_AGE_RANGE);
  if (mRange) {
    return { label: mRange[0].trim(), sortKey: Number(mRange[1]) * 100 + Number(mRange[2]) };
  }
  const mPlus = name.match(RE_AGE_PLUS);
  if (mPlus) {
    const min = Number(mPlus[1] ?? mPlus[2]);
    return { label: mPlus[0].trim(), sortKey: min * 100 + 99 };
  }
  const mSingle = name.match(RE_AGE_SINGLE);
  if (mSingle) {
    const age = Number(mSingle[1]);
    return { label: mSingle[0].trim(), sortKey: age * 100 + age };
  }
  return { label: "—", sortKey: 9999 };
}

function escapeHtml(value: string): string {
  return value
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

export function PowerStandPlanner({
  divisions,
  tournamentName,
  tournamentDate,
  onClose,
}: {
  divisions: PlanDivision[];
  tournamentName: string;
  tournamentDate?: string;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const [state, setState] = useState<SavedStandState>(() => loadSaved());
  const updateState = (next: SavedStandState) => {
    setState(next);
    persistState(next);
  };

  const scored = useMemo(
    () => divisions.filter((d) => d.discipline === "scored"),
    [divisions],
  );

  const items = useMemo(
    () =>
      scored.map((d) => {
        const age = extractAgeGroup(d.name);
        const attempts = d.performanceCount ?? d.athleteCount;
        return { division: d, ageLabel: age.label, ageSort: age.sortKey, attempts };
      }),
    [scored],
  );

  const ageGroups = useMemo(() => {
    const map = new Map<string, { label: string; sortKey: number; count: number; attempts: number }>();
    for (const item of items) {
      const prev = map.get(item.ageLabel);
      if (prev) {
        prev.count += 1;
        prev.attempts += item.attempts;
      } else {
        map.set(item.ageLabel, {
          label: item.ageLabel,
          sortKey: item.ageSort,
          count: 1,
          attempts: item.attempts,
        });
      }
    }
    return [...map.values()].sort((a, b) => a.sortKey - b.sortKey || a.label.localeCompare(b.label));
  }, [items]);

  const stands = useMemo(() => {
    const count = state.standCount;
    const loads = Array.from({ length: count }, (_, i) => ({
      stand: i + 1,
      attempts: 0,
      items: [] as typeof items,
    }));

    const clamp = (s: number | undefined) => (s && s >= 1 && s <= count ? s : 0);

    // 1. Place explicitly pinned divisions and age-pinned divisions first
    const unpinned: typeof items = [];
    for (const item of items) {
      const pinned = clamp(state.divStand[item.division.id]) || clamp(state.ageStand[item.ageLabel]);
      if (pinned) {
        loads[pinned - 1].items.push(item);
        loads[pinned - 1].attempts += item.attempts;
      } else {
        unpinned.push(item);
      }
    }

    // 2. Auto-distribute remaining items
    if (state.mode === "age") {
      // Group unpinned by age ascending and fill stands sequentially to balanced attempt target
      const sorted = [...unpinned].sort((a, b) => a.ageSort - b.ageSort || a.division.name.localeCompare(b.division.name));
      const totalAttempts = loads.reduce((sum, s) => sum + s.attempts, 0) + sorted.reduce((sum, i) => sum + i.attempts, 0);
      const target = totalAttempts / count;
      let cursor = 0;
      for (const item of sorted) {
        while (cursor < count - 1 && loads[cursor].attempts >= target && loads[cursor].items.length > 0) {
          cursor += 1;
        }
        loads[cursor].items.push(item);
        loads[cursor].attempts += item.attempts;
      }
    } else {
      // LPT greedy by attempts (same approach as autoMatPlan)
      const sorted = [...unpinned].sort((a, b) => b.attempts - a.attempts || a.ageSort - b.ageSort);
      for (const item of sorted) {
        const lightest = [...loads].sort((a, b) => a.attempts - b.attempts || a.items.length - b.items.length || a.stand - b.stand)[0];
        lightest.items.push(item);
        lightest.attempts += item.attempts;
      }
    }

    // Keep clean age-ascending display order inside each stand
    for (const stand of loads) {
      stand.items.sort((a, b) => a.ageSort - b.ageSort || (a.division.code ?? "").localeCompare(b.division.code ?? "") || a.division.name.localeCompare(b.division.name));
    }
    return loads;
  }, [items, state]);

  function printSheets() {
    const mats = [...new Set(scored.map((d) => d.mat).filter((m) => m > 0))].sort((a, b) => a - b);
    const matLabel = mats.length ? t("secretary.powerStands.sheetMat", { mats: mats.join(", ") }) : "";
    const pages = stands
      .filter((s) => s.items.length > 0)
      .map((s) => {
        const totalAthletes = s.items.reduce((sum, i) => sum + i.division.athleteCount, 0);
        const rows = s.items
          .map(
            (item, idx) =>
              `<tr>
                <td class="num">${idx + 1}</td>
                <td class="code">${escapeHtml(item.division.code ?? "")}</td>
                <td class="name">${escapeHtml(item.division.name)}</td>
                <td class="cnt">${item.division.athleteCount}</td>
              </tr>`,
          )
          .join("");
        return `<section class="sheet">
          <header class="sheet-head">
            <div class="meta">${escapeHtml(tournamentName)}${tournamentDate ? ` · ${escapeHtml(tournamentDate)}` : ""}${matLabel ? ` · ${escapeHtml(matLabel)}` : ""}</div>
            <h1>${escapeHtml(t("secretary.powerStands.sheetTitle", { stand: s.stand }))}</h1>
            <div class="summary">${escapeHtml(t("secretary.powerStands.sheetSummary", { categories: s.items.length, athletes: totalAthletes }))}</div>
          </header>
          <table>
            <thead>
              <tr>
                <th>#</th>
                <th>${escapeHtml(t("categoryCodes.code"))}</th>
                <th>${escapeHtml(t("secretary.category"))}</th>
                <th>${escapeHtml(t("secretary.athletes"))}</th>
              </tr>
            </thead>
            <tbody>${rows}</tbody>
          </table>
        </section>`;
      })
      .join("");

    const html = `<!doctype html>
<html lang="ru">
<head>
<meta charset="utf-8" />
<title>${escapeHtml(t("secretary.powerStands.title"))}</title>
<style>
  @page { size: A4 portrait; margin: 12mm; }
  body { font-family: "Segoe UI", Arial, sans-serif; color: #000; margin: 0; }
  .sheet { page-break-after: always; break-after: page; }
  .sheet:last-child { page-break-after: auto; break-after: auto; }
  .sheet-head { border: 4px solid #000; border-radius: 8px; padding: 14px 18px; margin-bottom: 18px; text-align: center; }
  .meta { font-size: 14pt; font-weight: 600; color: #222; margin-bottom: 6px; }
  h1 { font-size: 44pt; font-weight: 900; margin: 0 0 6px; letter-spacing: 0.04em; line-height: 1.05; }
  .summary { font-size: 15pt; font-weight: 700; color: #111; }
  table { width: 100%; border-collapse: collapse; font-size: 17pt; line-height: 1.3; }
  th, td { border-bottom: 2px solid #999; padding: 11px 8px; text-align: left; }
  th { border-bottom: 3px solid #000; font-size: 13pt; text-transform: uppercase; }
  tbody tr:nth-child(even) { background: #f2f4f7; }
  td.num { width: 38px; font-weight: 800; font-size: 18pt; }
  td.code { width: 92px; font-family: Consolas, monospace; font-weight: 800; font-size: 17pt; }
  td.name { font-weight: 700; font-size: 17pt; }
  td.cnt { width: 72px; text-align: right; font-weight: 800; font-size: 18pt; }
</style>
</head>
<body>${pages}</body>
</html>`;

    const frame = document.createElement("iframe");
    frame.style.position = "fixed";
    frame.style.right = "0";
    frame.style.bottom = "0";
    frame.style.width = "0";
    frame.style.height = "0";
    frame.style.border = "0";
    document.body.appendChild(frame);
    const doc = frame.contentWindow?.document;
    if (!doc || !frame.contentWindow) {
      frame.remove();
      return;
    }
    doc.open();
    doc.write(html);
    doc.close();
    const cleanup = () => {
      setTimeout(() => frame.remove(), 500);
    };
    frame.contentWindow.onafterprint = cleanup;
    setTimeout(() => {
      frame.contentWindow?.focus();
      frame.contentWindow?.print();
    }, 150);
  }

  const standNumbers = Array.from({ length: state.standCount }, (_, i) => i + 1);

  return (
    <Dialog
      title={t("secretary.powerStands.title")}
      wide
      onClose={onClose}
      actions={[
        { label: t("operator.events.close"), onClick: onClose },
        {
          label: t("secretary.powerStands.print"),
          tone: "main",
          disabled: !scored.length,
          onClick: printSheets,
        },
      ]}
    >
      <div className="psp-root">
        <p className="secretary-muted">{t("secretary.powerStands.hint")}</p>

        <div className="psp-controls">
          <label>
            {t("secretary.powerStands.standCount")}{" "}
            <select
              value={state.standCount}
              onChange={(e) =>
                updateState({ ...state, standCount: Number(e.target.value), divStand: {} })
              }
            >
              {[1, 2, 3, 4, 5, 6].map((n) => (
                <option key={n} value={n}>{n}</option>
              ))}
            </select>
          </label>
          <label>
            {t("secretary.powerStands.mode")}{" "}
            <select
              value={state.mode}
              onChange={(e) =>
                updateState({ ...state, mode: e.target.value === "age" ? "age" : "load", divStand: {} })
              }
            >
              <option value="load">{t("secretary.powerStands.modeLoad")}</option>
              <option value="age">{t("secretary.powerStands.modeAge")}</option>
            </select>
          </label>
          <button
            type="button"
            className="secretary-button"
            onClick={() => updateState({ ...state, ageStand: {}, divStand: {} })}
          >
            {t("secretary.powerStands.resetAuto")}
          </button>
        </div>

        {ageGroups.length > 0 && (
          <fieldset className="psp-ages">
            <legend>{t("secretary.powerStands.ageRules")}</legend>
            <div className="psp-age-grid">
              {ageGroups.map((ag) => (
                <label key={ag.label} className="psp-age-row">
                  <span>
                    <strong>{ag.label}</strong>{" "}
                    <small>({ag.count} · {ag.attempts})</small>
                  </span>
                  <select
                    value={state.ageStand[ag.label] ?? 0}
                    onChange={(e) => {
                      const val = Number(e.target.value);
                      const nextAge = { ...state.ageStand };
                      if (val === 0) delete nextAge[ag.label];
                      else nextAge[ag.label] = val;
                      // Clear per-division overrides for this age so age rule takes effect immediately
                      const nextDiv = { ...state.divStand };
                      for (const item of items) {
                        if (item.ageLabel === ag.label) delete nextDiv[item.division.id];
                      }
                      updateState({ ...state, ageStand: nextAge, divStand: nextDiv });
                    }}
                  >
                    <option value={0}>{t("secretary.powerStands.autoChoice")}</option>
                    {standNumbers.map((n) => (
                      <option key={n} value={n}>
                        {t("secretary.powerStands.standShort", { stand: n })}
                      </option>
                    ))}
                  </select>
                </label>
              ))}
            </div>
          </fieldset>
        )}

        <div className="psp-stands">
          {stands.map((s) => (
            <section key={s.stand} className="psp-stand-card">
              <header className="psp-stand-head">
                <strong>{t("secretary.powerStands.sheetTitle", { stand: s.stand })}</strong>
                <span>{t("secretary.powerStands.sheetSummary", { categories: s.items.length, athletes: s.items.reduce((acc, i) => acc + i.division.athleteCount, 0) })}</span>
              </header>
              {s.items.length === 0 ? (
                <p className="secretary-muted">{t("secretary.powerStands.emptyStand")}</p>
              ) : (
                <ol className="psp-stand-list">
                  {s.items.map((item) => (
                    <li key={item.division.id}>
                      <span className="psp-cat-name">
                        {item.division.code && <code>{item.division.code}</code>}{" "}
                        {item.division.name} ({item.division.athleteCount})
                      </span>
                      <span className="psp-cat-btns">
                        {standNumbers.map((n) => (
                          <button
                            key={n}
                            type="button"
                            className="secretary-button"
                            aria-pressed={n === s.stand}
                            onClick={() =>
                              updateState({
                                ...state,
                                divStand: { ...state.divStand, [item.division.id]: n },
                              })
                            }
                          >
                            {n}
                          </button>
                        ))}
                      </span>
                    </li>
                  ))}
                </ol>
              )}
            </section>
          ))}
        </div>
      </div>
    </Dialog>
  );
}
