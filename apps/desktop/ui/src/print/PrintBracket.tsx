import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import type { BracketCell, BracketView, EntrantLine, ReportOfficials, Side } from "../lib/view";
import { keyOf, placeMark, sourcesOfPair, sourcesOfThirdPlace, stageOfRound, useStageText, type Source } from "../operator/Bracket";
import { bracketName } from "../operator/names";
import { Printout, useTimeOfDay } from "./Printout";
import { PrintSignatures, useReportPrint } from "./PrintSignatures";

function Entrant({
  side,
  person,
  winner,
  source,
  bye,
  t,
}: {
  side: Side;
  person: EntrantLine | null;
  winner: Side | null;
  source: Source;
  /** The other place of a pair that is no bout: it stays blank. */
  bye: boolean;
  t: TFunction;
}) {
  const mark = t(side === "Red" ? "print.sideRed" : "print.sideBlue");
  const text = person
    ? null
    : bye
      ? ""
      : source
        ? t(source.from === "winner" ? "print.fromWinner" : "print.fromLoser", { number: source.number })
        : t("print.noPair");
  return (
    <div
      className="pr-entrant"
      data-testid="print-entrant"
      data-side={side}
      data-won={winner === side ? "true" : undefined}
      data-source={person || bye ? undefined : "true"}
    >
      <span className="pr-mark">{mark}</span>
      <span className="pr-no">{person?.number ?? ""}</span>
      <span className="pr-who">
        {/* The name wraps and is never cut; the full name stays in the title. */}
        <span className="pr-name" title={person?.name}>
          {person ? bracketName(person.name, person.team) : text}
        </span>
        {person && <span className="pr-club">{person.club}</span>}
      </span>
    </div>
  );
}

function Pair({ cell, sources, t }: { cell: BracketCell; sources: [Source, Source]; t: TFunction }) {
  const bye = cell.state === "bye";
  const label = bye
    ? t("operator.bracket.state.bye")
    : cell.number === null
      ? t("operator.bracket.unnumbered")
      : t("print.bracket.bout", { number: cell.number });
  return (
    <div className="pr-pair" data-testid="print-pair">
      <div className="pr-pair-label">{label}</div>
      {/* Red on top of every pair, as on the screen. */}
      <Entrant side="Red" person={cell.red} winner={cell.winner} source={sources[0]} bye={bye && !cell.red} t={t} />
      <Entrant side="Blue" person={cell.blue} winner={cell.winner} source={sources[1]} bye={bye && !cell.blue} t={t} />
    </div>
  );
}

/** First-round pairs a sheet holds: a bracket of sixteen is one sheet. */
const PAGE_PAIRS = 8;

interface Column {
  /** The round, from the first. */
  r: number;
  /** Each pair with its index `p` among the round's pairs. */
  pairs: { cell: BracketCell; p: number }[];
}

interface Sheet {
  columns: Column[];
  /** The last sheet carries the third place and the places. */
  last: boolean;
}

const column = (rounds: BracketCell[][], r: number, from = 0, to = rounds[r].length): Column => ({
  r,
  pairs: rounds[r].slice(from, to).map((cell, i) => ({ cell, p: from + i })),
});

/**
 * Up to sixteen entrants, one sheet. Above that, the bracket is cut by halves (32) or quarters
 * (64): each sheet holds the first four rounds of one part, eight first-round pairs, and the last
 * sheet the rounds from the fourth to the final with the third place and the places. Every sheet
 * has its own round titles.
 */
export function sheetsOf(rounds: BracketCell[][]): Sheet[] {
  const first = rounds[0]?.length ?? 0;
  if (first <= PAGE_PAIRS) {
    return [{ columns: rounds.map((_, r) => column(rounds, r)), last: true }];
  }
  const kept = Math.log2(PAGE_PAIRS) + 1;
  const parts = Math.ceil(first / PAGE_PAIRS);
  const sheets: Sheet[] = [];
  for (let k = 0; k < parts; k++) {
    sheets.push({
      columns: Array.from({ length: kept }, (_, r) =>
        column(rounds, r, (k * PAGE_PAIRS) >> r, Math.min(((k + 1) * PAGE_PAIRS) >> r, rounds[r].length)),
      ),
      last: false,
    });
  }
  sheets.push({
    columns: rounds.slice(kept - 1).map((_, i) => column(rounds, kept - 1 + i)),
    last: true,
  });
  return sheets;
}

/**
 * The bracket as paper: a column for each round from the first to the final, red on top of every
 * pair and every name whole. A large bracket is printed in parts, one sheet each (`sheetsOf`).
 */
export function PrintedBracket({ title, bracket, printedAt, officials }: {
  title: string; bracket: BracketView; printedAt: string; officials?: ReportOfficials;
}) {
  const { t } = useTranslation();
  const stageText = useStageText();
  const { rounds, thirdPlace, places } = bracket;
  const teams = new Set(
    [...rounds.flat(), ...(thirdPlace ? [thirdPlace] : [])]
      .flatMap((c) => [c.red, c.blue])
      .filter((e) => e?.team)
      .map((e) => e!.name),
  );
  const thirdSources = sourcesOfThirdPlace(rounds);
  const sheets = sheetsOf(rounds);

  return (
    <>
      {sheets.map((sheet, index) => {
        const columns = sheet.columns.map(() => "minmax(0, 1fr)");
        if (sheet.last) columns.push("200px");
        return (
          <div key={index} className="pr-paper pr-landscape pr-leaf" data-testid="printed-bracket">
            <div className="pr-head">
              <div className="pr-title">{title}</div>
              <div className="pr-printed">
                {sheets.length > 1 && `${t("print.bracket.page", { index: index + 1, count: sheets.length })}, `}
                {t("print.printedAt", { time: printedAt })}
              </div>
            </div>
            <div
              className="pr-bracket"
              style={{
                gridTemplateColumns: columns.join(" "),
              }}
            >
              {sheet.columns.map((col, columnIndex) => (
                <div key={col.r} className="pr-round" data-testid="print-round">
                  <div className="pr-round-title">{stageText(stageOfRound(col.r, rounds.length))}</div>
                  <div className="pr-round-pairs">
                    {col.pairs.map(({ cell, p }) => (
                      <div
                        key={keyOf(cell)}
                        className="pr-slot"
                        data-half={columnIndex < sheet.columns.length - 1 ? (p % 2 === 0 ? "top" : "bottom") : undefined}
                        data-fed={columnIndex > 0 ? "true" : undefined}
                      >
                        <Pair cell={cell} sources={sourcesOfPair(rounds, col.r, p)} t={t} />
                      </div>
                    ))}
                  </div>
                </div>
              ))}
              {sheet.last && (
                <div className="pr-round pr-aside">
                  {thirdPlace && (
                    <>
                      <div className="pr-round-title">{stageText({ kind: "thirdPlace" })}</div>
                      <Pair cell={thirdPlace} sources={thirdSources} t={t} />
                    </>
                  )}
                  <div className="pr-round-title">{t("print.bracket.places")}</div>
                  <div data-testid="print-places">
                    {places.length === 0 && <div>{t("print.bracket.placesLater")}</div>}
                    {places.map((line, i) => (
                      <div key={i} className="pr-place">
                        <span className="pr-place-mark">{placeMark(line.place, t)}</span>
                        <span className="pr-who">
                          <span className="pr-name">{bracketName(line.entrant.name, teams.has(line.entrant.name))}</span>
                          <span className="pr-club">{line.entrant.club}</span>
                        </span>
                      </div>
                    ))}
                  </div>
                </div>
              )}
            </div>
            <PrintSignatures officials={officials} />
          </div>
        );
      })}
    </>
  );
}

/**
 * The one entry point for printing a bracket: a button that sends the sheet to the printer.
 * `label` is the category's title, the sheet's heading.
 */
export function PrintBracketButton({ label, bracket }: { label: string; bracket: BracketView }) {
  const { t } = useTranslation();
  const timeOfDay = useTimeOfDay();
  const { job, loading, error, prepare, done } = useReportPrint<{ label: string; bracket: BracketView }>();
  return (
    <>
      <button type="button" className="pr-button" disabled={loading || !!job} onClick={() => void prepare({ label, bracket })}>
        {t("print.bracket.button")}
      </button>
      {error && <p role="alert">{t(error)}</p>}
      {job && (
        <Printout onDone={done}>
          <PrintedBracket title={job.report.label} bracket={job.report.bracket} printedAt={timeOfDay(job.at)}
            officials={job.officials} />
        </Printout>
      )}
    </>
  );
}
