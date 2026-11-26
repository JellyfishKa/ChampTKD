import type { TFunction } from "i18next";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { hasReportOfficials, PrintSignatures } from "./PrintSignatures";
import { getCallSheet } from "../api";
import type { BoutPositionView, CallPair, CallSheetView, CallSlot } from "../lib/view";
import { bracketName } from "../operator/names";
import { useModalFocus } from "../operator/useModalFocus";
import { Printout, useTimeOfDay } from "./Printout";
import { useLoaded } from "./useLoaded";

type Load = (limit: number | null) => Promise<CallSheetView>;

/** How many pairs a sheet holds, as the design offers: 10, 15, 20, or all of the queue. */
const COUNTS: { value: string; limit: number | null }[] = [
  { value: "10", limit: 10 },
  { value: "15", limit: 15 },
  { value: "20", limit: 20 },
  { value: "all", limit: null },
];

function Slot({ slot, t }: { slot: CallSlot; t: TFunction }) {
  const source = slot.source
    ? t(slot.source.from === "winner" ? "print.fromWinner" : "print.fromLoser", { number: slot.source.number })
    : null;
  if (!slot.entrant) {
    // The two who may come from the bout, as the design has it: "A or B".
    const [a, b] = slot.candidates;
    return (
      <>
        {a && b && (
          <span data-testid="call-candidates">
            {t("print.or", { a: bracketName(a.name, a.team), b: bracketName(b.name, b.team) })}
          </span>
        )}
        <span className="pr-source">{source ?? t("print.noPair")}</span>
      </>
    );
  }
  const who = slot.entrant;
  return (
    <>
      <span title={who.name}>{bracketName(who.name, who.team)}</span>
      <span className="pr-clubline">{who.club}</span>
      {/* The winner who advanced says which bout he won. */}
      {source && <span className="pr-source">{source}</span>}
    </>
  );
}

function roundText(position: BoutPositionView | null, stage: (s: BoutPositionView["stage"]) => string, t: TFunction) {
  if (!position) return "";
  return position.count > 1
    ? `${stage(position.stage)}, ${t("print.of", { index: position.index, count: position.count })}`
    : stage(position.stage);
}

function Row({ pair, stage, t }: { pair: CallPair; stage: (s: BoutPositionView["stage"]) => string; t: TFunction }) {
  return (
    <>
      <div className="pr-cell" data-testid="call-no">
        {pair.number ?? ""}
      </div>
      <div className="pr-cell" data-on-mat={pair.onBoard ? "true" : undefined}>
        {roundText(pair.position, stage, t)}
        {/* The pair the judges should see on the mat now. */}
        {pair.onBoard && <strong className="pr-onmat">{t("print.callSheet.onMat")}</strong>}
      </div>
      <div className="pr-cell" data-testid="call-red">
        <Slot slot={pair.red} t={t} />
      </div>
      <div className="pr-cell" data-testid="call-blue">
        <Slot slot={pair.blue} t={t} />
      </div>
      {/* Blank paper: the colour and kit, who is there, the winner and the notes are the judges'. */}
      <div className="pr-cell" />
      <div className="pr-cell" />
      <div className="pr-cell pr-cell-winner">
        <span>{t("print.sideRed")}</span>
        <span>{t("print.sideBlue")}</span>
      </div>
      <div className="pr-cell" />
    </>
  );
}

/** The call sheet as a sheet of paper: the judges at the participants' area track the winners on it. */
export function CallSheetPaper({ sheet, printedAt }: { sheet: CallSheetView; printedAt: string }) {
  const { t } = useTranslation();
  const stageText = (stage: BoutPositionView["stage"]) =>
    t(`board.stage.${stage.kind}`, stage.kind === "fraction" ? { denominator: stage.denominator } : {});
  const columns = ["bout", "round", "red", "blue", "colourKit", "present", "winner", "notes"] as const;
  const empty = sheet.categories.length === 0;
  return (
    <div className="pr-paper pr-landscape" data-testid="call-sheet-paper">
      <div className="pr-head">
        <div className="pr-title">
          {t("print.callSheet.title", { mat: sheet.mat === null ? "" : t("board.mat", { mat: sheet.mat }) })}
        </div>
        <div className="pr-printed">{t("print.printedAt", { time: printedAt })}</div>
      </div>
      <div className="pr-note">{t("print.callSheet.note")}</div>
      {!empty && (
        <div className="pr-calls">
          {columns.map((c) => (
            <div key={c} className="pr-cell pr-cell-head">
              {t(`print.callSheet.${c}`)}
            </div>
          ))}
          {sheet.categories.map((category) => [
            <div key={`band-${category.division}`} className="pr-cell pr-cell-band" data-testid="call-band">
              {category.label}
            </div>,
            ...category.pairs.map((pair) => (
              <Row key={`${category.division}-${JSON.stringify(pair.key)}`} pair={pair} stage={stageText} t={t} />
            )),
          ])}
        </div>
      )}
      <div className="pr-tail" data-testid="call-tail">
        {empty
          ? t("print.callSheet.empty")
          : sheet.more > 0
            ? t("print.callSheet.more", { count: sheet.more })
            : t("print.callSheet.last")}
      </div>
      <PrintSignatures officials={sheet.officials} />
    </div>
  );
}

function CallSheetDialog({ load, onClose }: { load: Load; onClose: () => void }) {
  const { t } = useTranslation();
  const timeOfDay = useTimeOfDay();
  const [count, setCount] = useState("10");
  const [printing, setPrinting] = useState(false);
  const limit = COUNTS.find((c) => c.value === count)?.limit ?? null;
  // The time on the paper is the time the sheet was made, not the time of each re-render.
  const { data: loaded, failed } = useLoaded(
    () => load(limit).then((made) => ({ sheet: made, at: new Date() })),
    count,
  );
  const sheet = loaded?.sheet ?? null;
  const printedAt = loaded ? timeOfDay(loaded.at) : "";

  const { box, first } = useModalFocus<HTMLDivElement, HTMLButtonElement>(onClose, !printing);

  const paper = sheet && <CallSheetPaper sheet={sheet} printedAt={printedAt} />;
  return (
    <div className="pr-overlay">
      <div ref={box} className="pr-panel" role="dialog" aria-modal="true" aria-label={t("print.callSheet.button")}>
        <div className="pr-bar">
          <div className="pr-bar-title">{t("print.callSheet.button")}</div>
          <label className="pr-field">
            {t("print.callSheet.count")}
            <select className="pr-select" value={count} onChange={(e) => setCount(e.target.value)}>
              {COUNTS.map((c) => (
                <option key={c.value} value={c.value}>
                  {c.limit === null ? t("print.callSheet.all") : c.value}
                </option>
              ))}
            </select>
          </label>
          <button type="button" className="pr-button pr-button-main" disabled={!hasReportOfficials(sheet?.officials)} onClick={() => setPrinting(true)}>
            {t("print.print")}
          </button>
          <button ref={first} type="button" className="pr-button" onClick={onClose}>
            {t("print.close")}
          </button>
        </div>
        <div className="pr-preview">
          {paper}
          {sheet && !hasReportOfficials(sheet.officials) && <p role="status">{t("secretary.errors.reportOfficialsRequired")}</p>}
          {!sheet && !failed && <div className="pr-state">{t("print.callSheet.loading")}</div>}
          {failed && (
            <div className="pr-state pr-state-failed" role="alert">
              {t("print.callSheet.failed")}
            </div>
          )}
        </div>
      </div>
      {printing && sheet && (
        <Printout onDone={() => setPrinting(false)}>
          <CallSheetPaper sheet={sheet} printedAt={printedAt} />
        </Printout>
      )}
    </div>
  );
}

/**
 * The one entry point of the call sheet: a button that opens the sheet for the mat's queue, with
 * the number of pairs to choose, and prints it. `load` asks the mat; tests give their own.
 */
export function CallSheetButton({ load = getCallSheet }: { load?: Load }) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  return (
    <>
      <button type="button" className="pr-button" onClick={() => setOpen(true)}>
        {t("print.callSheet.button")}
      </button>
      {open && <CallSheetDialog load={load} onClose={() => setOpen(false)} />}
    </>
  );
}
