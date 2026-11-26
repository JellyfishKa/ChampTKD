import { useId, useRef, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { loadSecretaryPrintBrackets, type SecretaryDivision, type SecretaryPrintBracket } from "../api";
import { Dialog } from "../operator/Dialog";
import { PrintedBracket } from "../print/PrintBracket";
import { Printout, useTimeOfDay } from "../print/Printout";

const MAX_COPIES = 99;

export function BracketPrintDialog({ divisions, onClose }: { divisions: SecretaryDivision[]; onClose: () => void }) {
  const { t } = useTranslation();
  const copiesHint = useId();
  const timeOfDay = useTimeOfDay();
  const [mat, setMat] = useState("");
  const [discipline, setDiscipline] = useState("");
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [copies, setCopies] = useState("1");
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [job, setJob] = useState<{ brackets: SecretaryPrintBracket[]; copies: number; printedAt: string } | null>(null);
  const inProgress = useRef(false);
  const brackets = divisions.filter(({ hasBracket }) => hasBracket);
  const mats = [...new Set(brackets.map((division) => division.mat))].sort((a, b) => a - b);
  const visible = brackets.filter((division) =>
    (!mat || String(division.mat) === mat) && (!discipline || division.discipline === discipline));
  const count = brackets.filter(({ id }) => selected.has(id)).length;
  const busy = loading || job !== null;
  const close = () => { if (!inProgress.current) onClose(); };

  const print = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const number = Number(copies);
    if (inProgress.current || !count || !Number.isInteger(number) || number < 1 || number > MAX_COPIES) return;
    if (selected.size !== count) {
      setError("print.batch.selectionChanged");
      return;
    }
    inProgress.current = true;
    setLoading(true);
    setError(null);
    try {
      const ids = brackets.filter(({ id }) => selected.has(id)).map(({ id }) => id);
      const loaded = await loadSecretaryPrintBrackets(ids);
      if (loaded.length !== ids.length || loaded.some(({ id }, index) => id !== ids[index])) {
        throw new Error("print.bracket.selectionChanged");
      }
      setJob({ brackets: loaded, copies: number, printedAt: timeOfDay(new Date()) });
    } catch (error) {
      inProgress.current = false;
      const message = error instanceof Error ? error.message : error;
      setError(message === "secretary.errors.reportOfficialsRequired" ? message
        : message === "print.bracket.selectionChanged" ? "print.batch.selectionChanged" : "print.batch.failed");
    } finally {
      setLoading(false);
    }
  };

  return (
    <Dialog title={t("print.batch.title")} wide onClose={close}
      actions={[{ label: t("operator.details.close"), disabled: busy, onClick: close }]}>
      <form className="secretary-form" onSubmit={(event) => void print(event)}>
        {brackets.length > 0 ? <>
          <div className="secretary-form-row">
            <label>{t("secretary.mat")}
              <select name="mat" value={mat} disabled={busy} onChange={(event) => setMat(event.target.value)}>
                <option value="">{t("secretary.boutFormats.allMats")}</option>
                {mats.map((number) => <option key={number} value={number}>{number}</option>)}
              </select>
            </label>
            <label>{t("secretary.boutFormats.discipline")}
              <select name="discipline" value={discipline} disabled={busy} onChange={(event) => setDiscipline(event.target.value)}>
                <option value="">{t("print.batch.allDisciplines")}</option>
                <option value="tul">{t("secretary.boutFormats.tul")}</option>
                <option value="sparring">{t("secretary.boutFormats.sparring")}</option>
              </select>
            </label>
          </div>
          <fieldset className="secretary-bout-categories" disabled={busy}>
            <legend>{t("secretary.boutFormats.categories")}</legend>
            <div className="secretary-actions">
              <button type="button" className="secretary-button" disabled={visible.every(({ id }) => selected.has(id))}
                onClick={() => setSelected(new Set([...selected, ...visible.map(({ id }) => id)]))}>
                {t("secretary.boutFormats.selectAll")}
              </button>
              <button type="button" className="secretary-button" disabled={!count} onClick={() => setSelected(new Set())}>
                {t("secretary.boutFormats.clearSelection")}
              </button>
              <p role="status" className="secretary-muted">
                {t("secretary.boutFormats.selected", { selected: count, total: brackets.length })}
              </p>
            </div>
            <div className="secretary-bout-category-list">
              {visible.map(({ id, code, name, mat }) => <label key={id}>
                <input type="checkbox" name="categories" value={id} checked={selected.has(id)} onChange={(event) => {
                  const checked = event.currentTarget.checked;
                  setSelected((previous) => {
                    const next = new Set(previous);
                    if (checked) next.add(id);
                    else next.delete(id);
                    return next;
                  });
                }} />
                <span>{code ? `${code} · ${name}` : name} · {t("print.batch.mat", { mat })}</span>
              </label>)}
              {!visible.length && <p className="secretary-muted">{t("print.batch.noMatches")}</p>}
            </div>
          </fieldset>
          <label>{t("print.batch.copies")}
            <input type="number" name="copies" value={copies} min={1} max={MAX_COPIES} step={1} required
              disabled={busy} aria-describedby={copiesHint} onChange={(event) => setCopies(event.target.value)} />
          </label>
          <p className="secretary-muted" id={copiesHint}>{t("print.batch.copiesHint")}</p>
          {error && <p className="secretary-error" role="alert">{t(error)}</p>}
          <div className="secretary-actions">
            <button type="submit" className="secretary-button secretary-primary" disabled={busy || !count}>
              {t(loading ? "print.batch.preparing" : "print.batch.submit")}
            </button>
          </div>
        </> : <p>{t("print.batch.empty")}</p>}
      </form>
      {job && (
        <Printout onDone={() => { inProgress.current = false; setJob(null); }}>
          {Array.from({ length: job.copies }, (_, copy) => job.brackets.map(({ id, title, bracket, officials }) => (
            <PrintedBracket key={`${copy}:${id}`} title={title} bracket={bracket} printedAt={job.printedAt} officials={officials} />
          )))}
        </Printout>
      )}
    </Dialog>
  );
}
