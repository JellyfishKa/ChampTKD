import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { registeredSecretaryWorkbooks, type SecretaryEntryCorrection, type SecretarySignupRow, type SecretarySummary } from "../api";
import { Dialog } from "../operator/Dialog";
import presets from "./roster-presets.json";

const fields: (keyof SecretarySignupRow)[] = ["fullName", "birthDate", "sex", "sportQual", "techQual", "tulQual", "weight", "disciplines", "city", "region", "district", "department", "federation", "club", "coach"];
const KNOWN_DISCIPLINES = presets.disciplines.map((d) => ({
  key: d.key,
  label: d.label,
  match: new RegExp(d.pattern, "i"),
}));
const RE_YO = new RegExp(presets.yo, "g");

function normalizeSearch(value: string): string {
  return value.trim().replace(/\s+/g, " ").toLowerCase().replace(RE_YO, presets.ye);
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

export function SavedEntryEditor({
  busy,
  summary,
  initialAthleteName,
  onSave,
  onDirtyChange,
}: {
  busy: boolean;
  summary?: SecretarySummary | null;
  initialAthleteName?: string | null;
  onSave: (payload: SecretaryEntryCorrection) => Promise<boolean>;
  onDirtyChange?: (dirty: boolean) => void;
}) {
  const { t } = useTranslation();
  const [rows, setRows] = useState<SecretarySignupRow[]>([]);
  const [documents, setDocuments] = useState<Record<number, string>>({});
  const [selected, setSelected] = useState<number | null>(null);
  const [row, setRow] = useState<SecretarySignupRow | null>(null);
  const [document, setDocument] = useState("");
  const [source, setSource] = useState<"mandate" | "email">("email");
  const [paid, setPaid] = useState(false);
  const [failed, setFailed] = useState(false);
  const [pendingSelection, setPendingSelection] = useState<number | null>(null);
  const [query, setQuery] = useState("");
  const [clubFilter, setClubFilter] = useState("all");
  const [discFilter, setDiscFilter] = useState("all");
  const dirty = Boolean(row && (JSON.stringify(row) !== JSON.stringify(rows.find((item) => item.rowNo === selected))
    || document !== (documents[selected ?? 0] ?? "") || source !== "email" || paid));
  useEffect(() => { onDirtyChange?.(dirty); }, [dirty, onDirtyChange]);
  function selectEntry(id: number, list = rows, docs = documents) {
    setSelected(id);
    setRow(list.find((item) => item.rowNo === id) ?? null);
    setDocument(docs[id] ?? "");
    setSource("email");
    setPaid(false);
  }
  useEffect(() => {
    let cancelled = false;
    void Promise.all([registeredSecretaryWorkbooks("signup"), registeredSecretaryWorkbooks("ldj")]).then(([signup, ldj]) => {
      if (cancelled) return;
      const list = signup.flatMap((form) => form.kind === "signup" ? form.data : []);
      const ldjRows = ldj.flatMap((form) => form.kind === "ldj" ? form.data.rows : []);
      setRows(list);
      const docs = Object.fromEntries(list.map((item) => [item.rowNo, ldjRows.find((l) => l.full_name === item.fullName && l.birth_date === item.birthDate && l.sex === item.sex)?.document ?? ""]));
      setDocuments(docs);
      const target = initialAthleteName
        ? list.find((item) => normalizeSearch(item.fullName) === normalizeSearch(initialAthleteName))
        : undefined;
      const picked = target ?? list[0];
      setSelected(picked?.rowNo ?? null);
      setRow(picked ?? null);
      setDocument(picked ? docs[picked.rowNo] ?? "" : "");
    }).catch(() => { if (!cancelled) setFailed(true); });
    return () => { cancelled = true; };
  }, [initialAthleteName]);

  const clubs = useMemo(() => [...new Set(rows.map((r) => r.club).filter(Boolean))].sort(), [rows]);
  const divisionsByName = useMemo(() => {
    const map = new Map<string, { id: string; name: string; athleteCount: number }[]>();
    for (const d of summary?.divisions ?? []) {
      for (const e of d.entrants ?? []) {
        const key = normalizeSearch(e.name);
        const list = map.get(key) ?? [];
        list.push({ id: d.id, name: d.name, athleteCount: d.athleteCount });
        map.set(key, list);
      }
    }
    return map;
  }, [summary]);

  const filtered = useMemo(() => {
    const words = normalizeSearch(query).split(/\s+/).filter(Boolean);
    return rows.filter((item) => {
      if (clubFilter !== "all" && item.club !== clubFilter) return false;
      if (discFilter !== "all") {
        const spec = KNOWN_DISCIPLINES.find((d) => d.key === discFilter);
        if (spec && !hasDiscipline(item.disciplines, spec.match)) return false;
      }
      if (!words.length) return true;
      const cats = (divisionsByName.get(normalizeSearch(item.fullName)) ?? []).map((d) => d.name).join(" ");
      const haystack = normalizeSearch(
        [item.fullName, item.club, item.coach, item.region, item.techQual, item.birthDate, item.weight, item.disciplines, cats]
          .filter(Boolean)
          .join(" "),
      );
      return words.every((w) => haystack.includes(w));
    });
  }, [rows, query, clubFilter, discFilter, divisionsByName]);

  const currentDivisions = row ? divisionsByName.get(normalizeSearch(row.fullName)) ?? [] : [];

  function handleSearchOrFilter(nextQuery: string, nextClub: string, nextDisc: string) {
    setQuery(nextQuery);
    setClubFilter(nextClub);
    setDiscFilter(nextDisc);
    if (dirty) return;
    const words = normalizeSearch(nextQuery).split(/\s+/).filter(Boolean);
    const first = rows.find((item) => {
      if (nextClub !== "all" && item.club !== nextClub) return false;
      if (nextDisc !== "all") {
        const spec = KNOWN_DISCIPLINES.find((d) => d.key === nextDisc);
        if (spec && !hasDiscipline(item.disciplines, spec.match)) return false;
      }
      if (!words.length) return true;
      const cats = (divisionsByName.get(normalizeSearch(item.fullName)) ?? []).map((d) => d.name).join(" ");
      const haystack = normalizeSearch(
        [item.fullName, item.club, item.coach, item.region, item.techQual, item.birthDate, item.weight, item.disciplines, cats]
          .filter(Boolean)
          .join(" "),
      );
      return words.every((w) => haystack.includes(w));
    });
    if (first && first.rowNo !== selected) {
      selectEntry(first.rowNo);
    }
  }

  return <section className="secretary-panel">
    <h3>{t("secretary.applicant.savedTitle")}</h3>
    <p>{t("secretary.applicant.savedHint")}</p>
    {failed && <p role="alert">{t("secretary.errors.failed")}</p>}
    {rows.length > 0 && (
      <div className="secretary-actions">
        <input
          type="search"
          disabled={busy}
          value={query}
          placeholder={t("secretary.rosterManager.search")}
          aria-label={t("secretary.rosterManager.search")}
          onChange={(e) => handleSearchOrFilter(e.target.value, clubFilter, discFilter)}
        />
        {clubs.length > 1 && (
          <select disabled={busy} aria-label={t("secretary.rosterManager.filterClub")} value={clubFilter} onChange={(e) => handleSearchOrFilter(query, e.target.value, discFilter)}>
            <option value="all">{t("secretary.rosterManager.allClubs")}</option>
            {clubs.map((c) => <option key={c} value={c}>{c}</option>)}
          </select>
        )}
        <select disabled={busy} aria-label={t("secretary.rosterManager.filterDisc")} value={discFilter} onChange={(e) => handleSearchOrFilter(query, clubFilter, e.target.value)}>
          <option value="all">{t("secretary.rosterManager.allDisciplines")}</option>
          {KNOWN_DISCIPLINES.map((d) => <option key={d.key} value={d.key}>{d.label}</option>)}
        </select>
        <span className="secretary-muted">{filtered.length}/{rows.length}</span>
      </div>
    )}
    {row && <form className="secretary-form" onSubmit={(event) => { event.preventDefault(); if (selected != null) void onSave({ entryId: selected, row, document, source, paid }); }}>
      <label>{t("secretary.mandate.athlete")} <select disabled={busy} value={selected ?? ""} onChange={(e) => {
        const id = Number(e.target.value);
        if (dirty) setPendingSelection(id); else selectEntry(id);
      }}>{(filtered.some((item) => item.rowNo === selected) ? filtered : [row, ...filtered]).map((item) => (
        <option value={item.rowNo} key={item.rowNo}>
          {item.fullName} · {item.birthDate}{item.club ? ` · ${item.club}` : ""}{item.disciplines ? ` · ${item.disciplines}` : ""}
        </option>
      ))}</select></label>
      <div className="secretary-form-row">{fields.map((field) => <label key={field}>{t(`secretary.applicant.${field}`)}
        <input disabled={busy} value={String(row[field] ?? "")} onChange={(e) => setRow({ ...row, [field]: e.target.value })} />
      </label>)}<label>{t("secretary.applicant.document")}<input disabled={busy} value={document} onChange={(e) => setDocument(e.target.value)} /></label></div>
      <fieldset className="rm-disc-box" disabled={busy}>
        <legend>{t("secretary.rosterManager.quickDisciplines")}</legend>
        {KNOWN_DISCIPLINES.map((d) => {
          const active = hasDiscipline(row.disciplines, d.match);
          return (
            <label key={d.key}>
              <input
                type="checkbox"
                checked={active}
                onChange={(e) => setRow({ ...row, disciplines: toggleDisciplineText(row.disciplines, d.label, d.match, e.target.checked) })}
              />
              {d.label}
            </label>
          );
        })}
      </fieldset>
      {summary && (
        <div className="rm-modal-cats">
          <strong>{t("secretary.rosterManager.currentCategories")}</strong>
          {currentDivisions.length === 0 ? (
            <span className="secretary-muted">{t("secretary.rosterManager.noCategories")}</span>
          ) : (
            <div className="rm-cats">
              {currentDivisions.map((d) => (
                <span key={d.id} className="rm-cat-tag" data-solo={d.athleteCount < 2}>
                  {d.name} ({d.athleteCount})
                </span>
              ))}
            </div>
          )}
        </div>
      )}
      <label>{t("secretary.mandate.source")} <select disabled={busy} value={source} onChange={(e) => { setSource(e.target.value as "email" | "mandate"); setPaid(e.target.value === "mandate"); }}>
        <option value="email">{t("secretary.mandate.sourceEmail")}</option><option value="mandate">{t("secretary.mandate.sourceMandate")}</option>
      </select></label>
      <label><input disabled={busy} type="checkbox" checked={paid} onChange={(e) => setPaid(e.target.checked)} />{t("secretary.mandate.paid")}</label>
      <button className="secretary-button secretary-primary" disabled={busy}>{t("secretary.mandate.apply")}</button>
    </form>}
    {pendingSelection !== null && <Dialog title={t("secretary.unsaved.title")} onClose={() => setPendingSelection(null)} actions={[
      { label: t("secretary.unsaved.stay"), onClick: () => setPendingSelection(null) },
      { label: t("secretary.unsaved.discard"), tone: "danger", onClick: () => { selectEntry(pendingSelection); setPendingSelection(null); } },
    ]}><p>{t("secretary.unsaved.body")}</p></Dialog>}
  </section>;
}
