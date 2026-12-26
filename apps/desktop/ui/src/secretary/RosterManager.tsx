import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import type { SecretaryDivision, SecretarySignupRow, SecretarySummary } from "../api";
import { Dialog } from "../operator/Dialog";
import presets from "./roster-presets.json";
import "./roster-manager.css";

const KNOWN_DISCIPLINES = presets.disciplines.map((d) => ({
  key: d.key,
  label: d.label,
  match: new RegExp(d.pattern, "i"),
}));
const GRADES = presets.grades;
const RE_YO = new RegExp(presets.yo, "g");

function emptySignupRow(template?: SecretarySignupRow): SecretarySignupRow {
  return {
    sourceFile: presets.defaultSourceFile,
    rowNo: 0,
    fullName: "",
    birthDate: "",
    sex: presets.defaultSexMale,
    sportQual: "",
    techQual: presets.defaultTechQual,
    tulQual: "",
    weight: "",
    weightCategory: "",
    disciplines: presets.defaultDisciplines,
    city: template?.city ?? "",
    region: template?.region ?? "",
    district: template?.district ?? "",
    department: template?.department ?? "",
    federation: template?.federation ?? "",
    club: template?.club ?? "",
    coach: template?.coach ?? "",
    medical: "",
    programmesSpecified: true,
    legacyTeamFlags: [],
  };
}

function hasDiscipline(current: string, pattern: RegExp): boolean {
  return current
    .split(/[,;]+/)
    .map((s) => s.trim())
    .filter(Boolean)
    .some((part) => pattern.test(part));
}

function toggleDisciplineText(current: string, label: string, pattern: RegExp, enabled: boolean): string {
  const parts = current
    .split(/[,;]+/)
    .map((s) => s.trim())
    .filter(Boolean);
  const filtered = parts.filter((p) => !pattern.test(p));
  if (enabled) filtered.push(label);
  return filtered.join(", ");
}

function normalizeSearch(value: string): string {
  return value.toLowerCase().replace(RE_YO, presets.ye);
}

function divisionsForRow(summary: SecretarySummary | null, fullName: string): SecretaryDivision[] {
  const target = normalizeSearch(fullName.trim());
  if (!summary || !target) return [];
  return summary.divisions.filter((d) =>
    (d.entrants ?? []).some((e) => normalizeSearch(e.name.trim()) === target),
  );
}

export function AthleteModal({
  initial,
  isNew,
  busy,
  error,
  divisions,
  suggestions,
  onSave,
  onDelete,
  onClose,
}: {
  initial: SecretarySignupRow;
  isNew: boolean;
  busy: boolean;
  error?: string | null;
  divisions: SecretaryDivision[];
  suggestions: { clubs: string[]; coaches: string[]; regions: string[]; districts: string[]; departments: string[] };
  onSave: (row: SecretarySignupRow) => Promise<boolean> | boolean | void;
  onDelete?: () => Promise<boolean> | boolean | void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const [form, setForm] = useState<SecretarySignupRow>(() => ({ ...initial }));
  const [confirmDelete, setConfirmDelete] = useState(false);

  const canSave = Boolean(form.fullName.trim() && form.birthDate.trim());
  const set = <K extends keyof SecretarySignupRow>(key: K, value: SecretarySignupRow[K]) =>
    setForm((prev) => ({ ...prev, [key]: value }));

  const actions = [
    ...(!isNew && onDelete
      ? [{
          label: confirmDelete ? t("secretary.rosterManager.confirmDelete") : t("secretary.rosterManager.delete"),
          tone: "danger" as const,
          disabled: busy,
          onClick: () => {
            if (!confirmDelete) setConfirmDelete(true);
            else void onDelete();
          },
        }]
      : []),
    { label: t("secretary.privateExport.cancel"), disabled: busy, onClick: onClose },
    {
      label: t("secretary.rosterManager.saveAndGroup"),
      tone: "main" as const,
      disabled: !canSave || busy,
      onClick: () => {
        if (!canSave || busy) return;
        void onSave({
          ...form,
          fullName: form.fullName === initial.fullName ? initial.fullName : form.fullName.trim(),
          birthDate: form.birthDate === initial.birthDate ? initial.birthDate : form.birthDate.trim(),
        });
      },
    },
  ];

  return (
    <Dialog
      title={isNew ? t("secretary.rosterManager.addTitle") : t("secretary.rosterManager.editTitle", { name: initial.fullName })}
      onClose={onClose}
      actions={actions}
      wide
      focusInput
    >
      <div className="rm-modal-scroll">
      {error && <p className="rm-modal-error" role="alert">{error}</p>}
      <div className="rm-modal-grid">
        <label>
          {t("secretary.applicant.fullName")} *
          <input value={form.fullName} disabled={busy} onChange={(e) => set("fullName", e.target.value)} />
        </label>
        <label>
          {t("secretary.applicant.birthDate")} *
          <input
            value={form.birthDate}
            disabled={busy}
            placeholder={t("secretary.rosterManager.birthPlaceholder")}
            onChange={(e) => set("birthDate", e.target.value)}
          />
        </label>
        <label>
          {t("secretary.applicant.sex")}
          <select value={form.sex.toLowerCase().startsWith(presets.defaultSexFemale) || form.sex.toLowerCase().startsWith("f") ? presets.defaultSexFemale : presets.defaultSexMale} disabled={busy} onChange={(e) => set("sex", e.target.value)}>
            <option value={presets.defaultSexMale}>{t("secretary.groupEditor.male")}</option>
            <option value={presets.defaultSexFemale}>{t("secretary.groupEditor.female")}</option>
          </select>
        </label>
        <label>
          {t("secretary.applicant.techQual")}
          <input value={form.techQual} disabled={busy} list="rm-grades" onChange={(e) => set("techQual", e.target.value)} />
        </label>
        <label>
          {t("secretary.applicant.sportQual")}
          <input value={form.sportQual} disabled={busy} onChange={(e) => set("sportQual", e.target.value)} />
        </label>
        <label>
          {t("secretary.applicant.weight")}
          <input value={form.weight} disabled={busy} placeholder={t("secretary.rosterManager.weightPlaceholder")} onChange={(e) => set("weight", e.target.value)} />
        </label>
        <label>
          {t("secretary.applicant.club")}
          <input value={form.club} disabled={busy} list="rm-clubs" onChange={(e) => set("club", e.target.value)} />
        </label>
        <label>
          {t("secretary.applicant.coach")}
          <input value={form.coach} disabled={busy} list="rm-coaches" onChange={(e) => set("coach", e.target.value)} />
        </label>
        <label>
          {t("secretary.applicant.region")}
          <input value={form.region} disabled={busy} list="rm-regions" onChange={(e) => set("region", e.target.value)} />
        </label>
        <label>
          {t("secretary.applicant.district")}
          <input value={form.district} disabled={busy} list="rm-districts" onChange={(e) => set("district", e.target.value)} />
        </label>
        <label>
          {t("secretary.applicant.department")}
          <input value={form.department} disabled={busy} list="rm-departments" onChange={(e) => set("department", e.target.value)} />
        </label>
        <label>
          {t("secretary.applicant.disciplines")}
          <input value={form.disciplines} disabled={busy} onChange={(e) => set("disciplines", e.target.value)} />
        </label>
      </div>

      <fieldset className="rm-disc-box" disabled={busy}>
        <legend>{t("secretary.rosterManager.quickDisciplines")}</legend>
        {KNOWN_DISCIPLINES.map((d) => {
          const active = hasDiscipline(form.disciplines, d.match);
          return (
            <label key={d.key}>
              <input
                type="checkbox"
                checked={active}
                onChange={(e) => set("disciplines", toggleDisciplineText(form.disciplines, d.label, d.match, e.target.checked))}
              />
              {d.label}
            </label>
          );
        })}
      </fieldset>

      {!isNew && (
        <div className="rm-modal-cats">
          <strong>{t("secretary.rosterManager.currentCategories")}</strong>
          {divisions.length === 0 ? (
            <span className="rm-sub">{t("secretary.rosterManager.noCategories")}</span>
          ) : (
            <div className="rm-cats">
              {divisions.map((d) => (
                <span key={d.id} className="rm-cat-tag" data-solo={d.athleteCount < 2}>
                  {d.name} ({d.athleteCount})
                </span>
              ))}
            </div>
          )}
        </div>
      )}

      <datalist id="rm-grades">{GRADES.map((v) => <option key={v} value={v} />)}</datalist>
      <datalist id="rm-clubs">{suggestions.clubs.map((v) => <option key={v} value={v} />)}</datalist>
      <datalist id="rm-coaches">{suggestions.coaches.map((v) => <option key={v} value={v} />)}</datalist>
      <datalist id="rm-regions">{suggestions.regions.map((v) => <option key={v} value={v} />)}</datalist>
      <datalist id="rm-districts">{suggestions.districts.map((v) => <option key={v} value={v} />)}</datalist>
      <datalist id="rm-departments">{suggestions.departments.map((v) => <option key={v} value={v} />)}</datalist>
      </div>
    </Dialog>
  );
}

export function RosterManager({
  rows,
  summary,
  busy,
  error,
  onReplaceRows,
}: {
  rows: SecretarySignupRow[];
  summary: SecretarySummary | null;
  busy: boolean;
  error?: string | null;
  onReplaceRows: (nextRows: SecretarySignupRow[]) => Promise<boolean> | boolean | void;
}) {
  const { t } = useTranslation();
  const [query, setQuery] = useState("");
  const [sourceFilter, setSourceFilter] = useState("all");
  const [coachFilter, setCoachFilter] = useState("all");
  const [clubFilter, setClubFilter] = useState("all");
  const [discFilter, setDiscFilter] = useState("all");
  const [editingIndex, setEditingIndex] = useState<number | "new" | null>(null);
  const [confirmRowDelete, setConfirmRowDelete] = useState<number | null>(null);

  const sources = useMemo(() => [...new Set(rows.map((r) => r.sourceFile).filter(Boolean))].sort(), [rows]);
  const coaches = useMemo(() => [...new Set(rows.map((r) => r.coach).filter(Boolean))].sort(), [rows]);
  const clubs = useMemo(() => [...new Set(rows.map((r) => r.club).filter(Boolean))].sort(), [rows]);
  const suggestions = useMemo(() => ({
    clubs,
    coaches,
    regions: [...new Set(rows.map((r) => r.region).filter(Boolean))].sort(),
    districts: [...new Set(rows.map((r) => r.district).filter(Boolean))].sort(),
    departments: [...new Set(rows.map((r) => r.department).filter(Boolean))].sort(),
  }), [rows, clubs, coaches]);

  const indexed = useMemo(() => rows.map((row, index) => ({ row, index })), [rows]);
  const filtered = useMemo(() => {
    const words = normalizeSearch(query).trim().split(/\s+/).filter(Boolean);
    return indexed.filter(({ row }) => {
      if (sourceFilter !== "all" && row.sourceFile !== sourceFilter) return false;
      if (coachFilter !== "all" && row.coach !== coachFilter) return false;
      if (clubFilter !== "all" && row.club !== clubFilter) return false;
      if (discFilter !== "all") {
        const spec = KNOWN_DISCIPLINES.find((d) => d.key === discFilter);
        if (spec && !hasDiscipline(row.disciplines, spec.match)) return false;
      }
      if (!words.length) return true;
      const cats = divisionsForRow(summary, row.fullName).map((d) => d.name).join(" ");
      const haystack = normalizeSearch(
        [row.fullName, row.club, row.coach, row.region, row.techQual, row.birthDate, row.weight, row.disciplines, row.sourceFile, cats]
          .filter(Boolean)
          .join(" "),
      );
      return words.every((w) => haystack.includes(w));
    });
  }, [indexed, query, sourceFilter, coachFilter, clubFilter, discFilter, summary]);

  const modalRow = editingIndex === "new"
    ? emptySignupRow(rows[rows.length - 1])
    : editingIndex !== null ? rows[editingIndex] ?? null : null;

  async function saveModal(updated: SecretarySignupRow): Promise<boolean> {
    let nextRows: SecretarySignupRow[];
    if (editingIndex === "new") {
      const maxRowNo = rows.reduce((max, r) => Math.max(max, r.rowNo ?? 0), 0);
      nextRows = [...rows, { ...updated, rowNo: maxRowNo + 1 }];
    } else if (typeof editingIndex === "number") {
      nextRows = rows.map((r, i) => (i === editingIndex ? updated : r));
    } else {
      return false;
    }
    const ok = await onReplaceRows(nextRows);
    if (ok !== false) setEditingIndex(null);
    return ok !== false;
  }

  async function deleteRow(index: number): Promise<boolean> {
    const ok = await onReplaceRows(rows.filter((_, i) => i !== index));
    if (ok !== false) {
      setEditingIndex(null);
      setConfirmRowDelete(null);
    }
    return ok !== false;
  }

  return (
    <section className="secretary-panel rm-panel" aria-label={t("secretary.rosterManager.title")}>
      <div className="rm-head">
        <h3>{t("secretary.rosterManager.title", { shown: filtered.length, total: rows.length })}</h3>
        <button
          type="button"
          className="secretary-button secretary-primary"
          disabled={busy}
          onClick={() => setEditingIndex("new")}
        >
          {t("secretary.rosterManager.addButton")}
        </button>
      </div>

      <div className="rm-filters">
        <input
          type="search"
          value={query}
          disabled={busy}
          placeholder={t("secretary.rosterManager.search")}
          aria-label={t("secretary.rosterManager.search")}
          onChange={(e) => setQuery(e.target.value)}
        />
        {sources.length > 1 && (
          <select value={sourceFilter} disabled={busy} aria-label={t("secretary.rosterManager.filterSource")} onChange={(e) => setSourceFilter(e.target.value)}>
            <option value="all">{t("secretary.rosterManager.allSources")}</option>
            {sources.map((s) => <option key={s} value={s}>{s}</option>)}
          </select>
        )}
        {coaches.length > 1 && (
          <select value={coachFilter} disabled={busy} aria-label={t("secretary.rosterManager.filterCoach")} onChange={(e) => setCoachFilter(e.target.value)}>
            <option value="all">{t("secretary.rosterManager.allCoaches")}</option>
            {coaches.map((c) => <option key={c} value={c}>{c}</option>)}
          </select>
        )}
        {clubs.length > 1 && (
          <select value={clubFilter} disabled={busy} aria-label={t("secretary.rosterManager.filterClub")} onChange={(e) => setClubFilter(e.target.value)}>
            <option value="all">{t("secretary.rosterManager.allClubs")}</option>
            {clubs.map((c) => <option key={c} value={c}>{c}</option>)}
          </select>
        )}
        <select value={discFilter} disabled={busy} aria-label={t("secretary.rosterManager.filterDisc")} onChange={(e) => setDiscFilter(e.target.value)}>
          <option value="all">{t("secretary.rosterManager.allDisciplines")}</option>
          {KNOWN_DISCIPLINES.map((d) => <option key={d.key} value={d.key}>{d.label}</option>)}
        </select>
      </div>

      <div className="rm-table-wrap">
        <table className="rm-table">
          <thead>
            <tr>
              <th>#</th>
              <th>{t("secretary.applicant.fullName")}</th>
              <th>{t("secretary.applicant.birthDate")}</th>
              <th>{t("secretary.applicant.techQual")}</th>
              <th>{t("secretary.applicant.weight")}</th>
              <th>{t("secretary.applicant.disciplines")}</th>
              <th>{t("secretary.rosterManager.clubCoach")}</th>
              <th>{t("secretary.rosterManager.categoriesCol")}</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {filtered.map(({ row, index }) => {
              const cats = divisionsForRow(summary, row.fullName);
              return (
                <tr key={`${index}-${row.fullName}`}>
                  <td>{index + 1}</td>
                  <td>
                    <button type="button" className="rm-name-btn" disabled={busy} onClick={() => setEditingIndex(index)}>
                      {row.fullName}
                    </button>
                    {row.sourceFile && <div className="rm-sub">{row.sourceFile}</div>}
                  </td>
                  <td>
                    <div>{row.birthDate}</div>
                    <div className="rm-sub">{row.sex}</div>
                  </td>
                  <td>{row.techQual || "—"}</td>
                  <td>{row.weight || "—"}</td>
                  <td>{row.disciplines || "—"}</td>
                  <td>
                    <div>{row.club || "—"}</div>
                    <div className="rm-sub">{row.coach}</div>
                  </td>
                  <td>
                    <div className="rm-cats">
                      {cats.map((d) => (
                        <span key={d.id} className="rm-cat-tag" data-solo={d.athleteCount < 2}>
                          {d.name} ({d.athleteCount})
                        </span>
                      ))}
                    </div>
                  </td>
                  <td>
                    <div className="rm-row-actions">
                      <button type="button" className="secretary-button" disabled={busy} onClick={() => setEditingIndex(index)}>
                        {t("secretary.rosterManager.openCard")}
                      </button>
                      {confirmRowDelete === index ? (
                        <button type="button" className="secretary-button" disabled={busy} onClick={() => void deleteRow(index)}>
                          {t("secretary.rosterManager.confirmDelete")}
                        </button>
                      ) : (
                        <button type="button" className="secretary-button" disabled={busy} onClick={() => setConfirmRowDelete(index)}>
                          {t("secretary.rosterManager.delete")}
                        </button>
                      )}
                    </div>
                  </td>
                </tr>
              );
            })}
            {filtered.length === 0 && (
              <tr>
                <td colSpan={9} className="rm-sub">{t("secretary.rosterManager.empty")}</td>
              </tr>
            )}
          </tbody>
        </table>
      </div>

      {modalRow && (
        <AthleteModal
          initial={modalRow}
          isNew={editingIndex === "new"}
          busy={busy}
          error={error}
          divisions={editingIndex === "new" ? [] : divisionsForRow(summary, modalRow.fullName)}
          suggestions={suggestions}
          onSave={saveModal}
          onDelete={typeof editingIndex === "number" ? () => deleteRow(editingIndex) : undefined}
          onClose={() => setEditingIndex(null)}
        />
      )}
    </section>
  );
}
