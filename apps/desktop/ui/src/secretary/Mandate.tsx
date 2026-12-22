import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import type { SecretaryAthlete, SecretaryCorrection } from "../api";
import { Printout } from "../print/Printout";

type Correction = {
  weight: string;
  admitted: boolean;
  qualification: string;
  note: string;
  source: string;
  paid: boolean;
};

export function Mandate({ athletes, corrections = [], busy, onApply, onExport, onDirtyChange }: {
  athletes: SecretaryAthlete[];
  corrections?: SecretaryCorrection[];
  busy: boolean;
  onApply: (rows: string) => Promise<boolean>;
  onExport: (athletes: SecretaryAthlete[]) => void;
  onDirtyChange?: (dirty: boolean) => void;
}) {
  const { t } = useTranslation();
  const [source, setSource] = useState("mandate");
  const [paid, setPaid] = useState(true);
  const [edits, setEdits] = useState<Record<number, Correction>>({});
  const [filter, setFilter] = useState<"club" | "region" | "coach" | "applicant">("club");
  const [value, setValue] = useState("");
  const [query, setQuery] = useState("");
  const [printing, setPrinting] = useState(false);
  const dirtyCount = Object.keys(edits).length;
  const dirty = dirtyCount > 0;
  useEffect(() => { onDirtyChange?.(dirty); }, [dirty, onDirtyChange]);
  const submitEdits = () => {
    if (!dirtyCount) return;
    const rows = Object.entries(edits).map(([id, edit]) => [id, edit.weight, edit.admitted ? "yes" : "no", edit.qualification,
      edit.note.replace(/[\t\r\n]/g, " "), edit.source, edit.paid ? "yes" : "no",
    ].join("\t")).join("\n");
    void onApply(rows).then((applied) => { if (applied) setEdits({}); });
  };
  const values = [...new Set(athletes.map((athlete) => athlete[filter] ?? "").filter(Boolean))].sort();
  const normalizedQuery = query.trim().toLowerCase();
  const visible = athletes.filter((athlete) => {
    if (value && athlete[filter] !== value) return false;
    if (!normalizedQuery) return true;
    return (
      athlete.name.toLowerCase().includes(normalizedQuery) ||
      athlete.club.toLowerCase().includes(normalizedQuery)
    );
  });

  return (
    <section className="secretary-panel" aria-labelledby="mandate-title">
      <div className="secretary-panel-header">
        <h2 id="mandate-title">{t("secretary.mandate.title")}</h2>
        <label>{t("secretary.mandate.filter")}{" "}<select value={filter} disabled={busy} onChange={(e) => {
          setFilter(e.target.value as typeof filter);
          setValue("");
        }}>
          {(["club", "region", "coach", "applicant"] as const).map((field) => (
            <option key={field} value={field}>{t(`secretary.mandate.${field}`)}</option>
          ))}
        </select></label>
        <label>{t(`secretary.mandate.${filter}`)}{" "}<select value={value} disabled={busy} onChange={(e) => setValue(e.target.value)}>
          <option value="">{t("secretary.mandate.all")}</option>
          {values.map((name) => <option key={name}>{name}</option>)}
        </select></label>
        <label>{t("secretary.mandate.search")}{" "}<input type="search" value={query} disabled={busy} placeholder={t("secretary.mandate.searchPlaceholder")} onChange={(e) => setQuery(e.target.value)} /></label>
        {dirty && (
          <button className="secretary-button secretary-primary" type="button" disabled={busy} onClick={submitEdits}>
            {t("secretary.mandate.applyCount", { count: dirtyCount })}
          </button>
        )}
        <button className="secretary-button" type="button" onClick={() => onExport(visible)} disabled={!visible.length || busy || dirty}>
          {t("secretary.mandate.export")}
        </button>
        <button className="secretary-button" type="button" onClick={() => setPrinting(true)} disabled={!visible.length || busy || dirty}>
          {t("secretary.mandate.print")}
        </button>
      </div>
      {dirty && <p role="status">{t("secretaryUx.applyBeforeExport")}</p>}
      {athletes.filter((athlete) => !athlete.admitted && corrections.some((record) => record.athleteId === athlete.id && record.checkCategory)).map((athlete) =>
        <p role="alert" key={athlete.id}>{t("secretary.mandate.removeFromDraw", { name: athlete.name })}</p>)}
      {athletes.length > 0 ? (
        <form className="secretary-form" onSubmit={(event) => {
          event.preventDefault();
          submitEdits();
        }}>
          <label>{t("secretary.mandate.source")} <select value={source} disabled={busy} onChange={(e) => { setSource(e.target.value); setPaid(e.target.value === "mandate"); }}>
            <option value="mandate">{t("secretary.mandate.sourceMandate")}</option><option value="email">{t("secretary.mandate.sourceEmail")}</option>
          </select></label>
          <label><input type="checkbox" checked={paid} disabled={busy} onChange={(e) => setPaid(e.target.checked)} /> {t("secretary.mandate.paid")}</label>
          <div className="secretary-table-wrap"><table className="secretary-table">
            <thead><tr>
              <th>{t("secretary.mandate.athlete")}</th>
              <th>{t("secretary.mandate.club")}</th>
              <th>{t("secretary.mandate.weight")}</th>
              <th>{t("secretary.mandate.admitted")}</th>
              <th>{t("secretary.mandate.qualification")}</th>
              <th>{t("secretary.mandate.note")}</th>
            </tr></thead>
            <tbody>{visible.map((athlete) => {
              const baseWeight = athlete.weightGrams == null ? "" : String(athlete.weightGrams / 1000);
              const baseQual = athlete.qualification ?? "";
              const baseNote = athlete.documentNote ?? "";
              const edit = edits[athlete.id] ?? {
                weight: baseWeight,
                admitted: athlete.admitted,
                qualification: baseQual,
                note: baseNote,
                source,
                paid,
              };
              const change = (next: Correction) => setEdits((current) => {
                const sameAsBase =
                  next.weight.trim() === baseWeight.trim() &&
                  next.admitted === athlete.admitted &&
                  next.qualification.trim() === baseQual.trim() &&
                  next.note.trim() === baseNote.trim();
                if (sameAsBase) {
                  if (!(athlete.id in current)) return current;
                  const rest = { ...current };
                  delete rest[athlete.id];
                  return rest;
                }
                return { ...current, [athlete.id]: next };
              });
              return <tr key={athlete.id}>
                <th scope="row">{athlete.name}</th>
                <td>{athlete.club}</td>
                <td><input type="number" min="1" step="0.001" disabled={busy} aria-label={t("secretary.mandate.weightFor", { name: athlete.name })}
                  value={edit.weight} onChange={(e) => change({ ...edit, weight: e.target.value })} /></td>
                <td><input type="checkbox" disabled={busy} aria-label={t("secretary.mandate.admissionFor", { name: athlete.name })}
                  checked={edit.admitted} onChange={(e) => change({ ...edit, admitted: e.target.checked })} /></td>
                <td><input className="secretary-mandate-text" disabled={busy} aria-label={t("secretary.mandate.qualificationFor", { name: athlete.name })}
                  value={edit.qualification} onChange={(e) => change({ ...edit, qualification: e.target.value })} /></td>
                <td><input className="secretary-mandate-text" disabled={busy} aria-label={t("secretary.mandate.noteFor", { name: athlete.name })}
                  value={edit.note} onChange={(e) => change({ ...edit, note: e.target.value })} /></td>
              </tr>;
            })}</tbody>
          </table></div>
          <button className="secretary-button secretary-primary" disabled={busy || !Object.keys(edits).length}>
            {t("secretary.mandate.apply")}
          </button>
        </form>
      ) : <p className="secretary-muted">{t("secretary.mandate.empty")}</p>}
      <CorrectionHistory corrections={corrections} />
      {printing && <Printout onDone={() => setPrinting(false)}>
        <section className="pr-paper" aria-label={t("secretary.mandate.title")}>
          <h1>{t("secretary.mandate.title")}</h1>
          <table className="secretary-table">
            <thead><tr>{["athlete", "club", "weight", "admitted", "qualification"].map((field) => <th key={field}>{t(`secretary.mandate.${field}`)}</th>)}</tr></thead>
            <tbody>{visible.map((athlete) => <tr key={athlete.id}>
              <th scope="row">{athlete.name}</th><td>{athlete.club}</td>
              <td>{athlete.weightGrams == null ? "—" : athlete.weightGrams / 1000}</td>
              <td>{t(athlete.admitted ? "secretary.mandate.yes" : "secretary.mandate.no")}</td>
              <td>{athlete.qualification || "—"}</td>
            </tr>)}</tbody>
          </table>
          <CorrectionHistory corrections={corrections.filter((record) => visible.some((athlete) => athlete.id === record.athleteId))} />
        </section>
      </Printout>}
    </section>
  );
}

function CorrectionHistory({ corrections }: { corrections: SecretaryCorrection[] }) {
  const { t, i18n } = useTranslation();
  const locale = i18n.language === "en" ? "en-GB" : "ru-RU";
  return corrections.length > 0 && <section>
        <h3>{t("secretary.mandate.journal")}</h3>
        <div className="secretary-table-wrap"><table className="secretary-table"><thead><tr>{["athlete", "changedAt", "source", "paid", "before", "after"].map((field) => <th key={field}>{t(`secretary.mandate.${field}`)}</th>)}</tr></thead>
          <tbody>{corrections.map((record, index) => <tr key={index}>
            <th scope="row">{record.name}{record.checkCategory && <p>{t("secretary.mandate.checkCategory")}</p>}</th>
            <td>{new Date(record.at * 1000).toLocaleString(locale)}</td>
            <td>{t(record.source === "email" ? "secretary.mandate.sourceEmail" : "secretary.mandate.sourceMandate")}</td>
            <td>{t(record.paid ? "secretary.mandate.yes" : "secretary.mandate.no")}</td>
            {[record.before, record.after].map((values, i) => <td key={i}>{values.map((value, index) => <div key={index}>{t(record.fields?.length ? `secretary.correctionFields.${record.fields[index]}` : `secretary.mandate.${["weight", "admitted", "qualification", "note"][index]}`)}: {!record.fields?.length && index === 1 ? t(value === "yes" ? "secretary.mandate.yes" : "secretary.mandate.no") : value || "—"}</div>)}</td>)}
          </tr>)}</tbody>
        </table></div>
      </section>;
}
