import type { TFunction } from "i18next";
import { memo, useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import type { BracketCell, BracketView, EntrantLine, Place, Side, StageView } from "../lib/view";
import { bracketName } from "./names";
import { AttendanceBadge } from "./Attendance";

/** A bout's key as a string, to compare keys and to key React's lists. */
export function keyOf(cell: BracketCell): string {
  return JSON.stringify(cell.key);
}

const ROMAN: [number, string][] = [
  [1000, "M"], [900, "CM"], [500, "D"], [400, "CD"], [100, "C"], [90, "XC"],
  [50, "L"], [40, "XL"], [10, "X"], [9, "IX"], [5, "V"], [4, "IV"], [1, "I"],
];

/** Places in Roman numerals, as the old program printed them. */
export function roman(n: number): string {
  let left = n;
  let out = "";
  for (const [value, mark] of ROMAN) {
    while (left >= value) {
      out += mark;
      left -= value;
    }
  }
  return out;
}

/** The stage of the round `index` of `count`, counted from the first round: the last is the final. */
export function stageOfRound(index: number, count: number): StageView {
  const fromEnd = count - 1 - index;
  if (fromEnd === 0) return { kind: "final" };
  if (fromEnd === 1) return { kind: "semifinal" };
  if (fromEnd === 2) return { kind: "quarterfinal" };
  return { kind: "fraction", denominator: 2 ** fromEnd };
}

export function useStageText(): (stage: StageView) => string {
  const { t } = useTranslation();
  return (stage) =>
    t(`board.stage.${stage.kind}`, stage.kind === "fraction" ? { denominator: stage.denominator } : {});
}

export function placeMark(place: Place, t: (key: string) => string): string {
  if (place === "SharedThird") return roman(3);
  if (place === "Eliminated") return t("operator.bracket.eliminated");
  if (place === "Withdrawn") return t("operator.bracket.withdrawn");
  if ("Exact" in place) return roman(place.Exact);
  return `${roman(place.Range.from)}–${roman(place.Range.to)}`;
}

/** Where an empty place of a pair is filled from: a bout's winner, or its loser for third place. */
export type Source = { from: "winner" | "loser"; number: number } | null;

const sourceOf = (kind: "winner" | "loser", cell: BracketCell | undefined): Source =>
  cell?.number == null ? null : { from: kind, number: cell.number };

/** Where the places of pair `p` of round `round` (from the first) come from: pairs `2p` and `2p + 1` of the round before. */
export function sourcesOfPair(rounds: BracketCell[][], round: number, p: number): [Source, Source] {
  const before = rounds[round - 1] ?? [];
  return [sourceOf("winner", before[2 * p]), sourceOf("winner", before[2 * p + 1])];
}

/** The bout for third place is fed by the semifinals' losers. */
export function sourcesOfThirdPlace(rounds: BracketCell[][]): [Source, Source] {
  const semifinals = rounds.length >= 2 ? rounds[rounds.length - 2] : [];
  return [sourceOf("loser", semifinals[0]), sourceOf("loser", semifinals[1])];
}

/**
 * One entrant's line: the side's stripe, the draw number, the name and the region. The winner's
 * name is bold, the loser's grey. The bracket shows surname and given name; `full` shows the
 * whole name, as the details do. A name too long for its cell takes two lines, never an ellipsis.
 */
export function EntrantCard({
  side,
  person,
  winner,
  full = false,
}: {
  side: Side | null;
  person: EntrantLine;
  winner: Side | null;
  full?: boolean;
}) {
  const { t } = useTranslation();
  const name = full ? person.name : bracketName(person.name, person.team);
  const state = winner === null || side === null ? "" : winner === side ? " op-won" : " op-lost";
  const sideClass = side ? `op-entrant-${side}` : "op-entrant-neutral";
  return (
    <span className={`op-entrant ${sideClass}${state}`} data-side={side ?? undefined}>
      <span className="op-entrant-number" data-testid="draw-number">
        {person.number ?? ""}
      </span>
      <span className="op-entrant-text">
        <span className="op-entrant-name" title={person.name}>
          {name}
        </span>
        <span className="op-entrant-club" title={person.club}>
          <AttendanceBadge person={person} />
          {person.club}
        </span>
        {full && person.coach && <span className="op-entrant-club">{t("operator.details.coach", { name: person.coach })}</span>}
        {full && person.region && person.region !== person.club && <span className="op-entrant-club">{person.region}</span>}
      </span>
    </span>
  );
}

/** A place of a pair: the entrant, or where the entrant will come from. */
function Entrant({
  side,
  person,
  winner,
  source,
  t,
}: {
  side: Side;
  person: EntrantLine | null;
  winner: Side | null;
  source: Source;
  t: TFunction;
}) {
  if (person) return <EntrantCard side={side} person={person} winner={winner} />;
  return (
    <span className={`op-entrant op-entrant-${side} op-entrant-empty`} data-side={side}>
      <span className="op-entrant-number" />
      <span className="op-entrant-text">
        <span className="op-entrant-name">
          {source === null ? t("operator.bracket.noPair") : t(`operator.bracket.${source.from}`)}
        </span>
        <span className="op-entrant-club">
          {source === null ? t("operator.bracket.noPairNote") : t("operator.bracket.ofBout", { number: source.number })}
        </span>
      </span>
    </span>
  );
}

function Pair({
  cell,
  sources,
  onSelect,
  onOpen,
  current,
  busy,
  readOnly,
  onContext,
  t,
}: {
  cell: BracketCell;
  /** Where the red and the blue place come from while they are empty. */
  sources: [Source, Source];
  onSelect: (cell: BracketCell) => void;
  onOpen: (cell: BracketCell) => void;
  current: boolean;
  /** A command is on its way: a ready bout cannot be chosen twice. */
  busy: boolean;
  readOnly: boolean;
  onContext?: BracketProps["onContext"];
  /** Passed down: a large bracket has many pairs, and one translation hook is enough. */
  t: TFunction;
}) {
  // A bout gets its number once both its entrants are known.
  const label =
    cell.state === "bye"
      ? t("operator.bracket.state.bye")
      : cell.number === null
        ? t("operator.bracket.unnumbered")
        : `${t("operator.bracket.bout", { number: cell.number })} · ${t(`operator.bracket.state.${cell.state}`)}`;
  const body = (
    <>
      <span className="op-pair-label">{label}</span>
      {/* Red on top of every pair. */}
      <Entrant side="Red" person={cell.red} winner={cell.winner} source={sources[0]} t={t} />
      <Entrant side="Blue" person={cell.blue} winner={cell.winner} source={sources[1]} t={t} />
    </>
  );
  const common = {
    className: `op-pair op-pair-${cell.state}`,
    "data-state": cell.state,
    "data-current": current ? "true" : undefined,
    "data-testid": "pair",
    onContextMenu: onContext && !readOnly ? (event: React.MouseEvent<HTMLElement>) => {
      event.preventDefault();
      if (busy) return;
      const anchor = event.currentTarget;
      const side = event.target instanceof HTMLElement ? event.target.closest<HTMLElement>("[data-side]")?.dataset.side : null;
      const athleteSide = side === "Red" && cell.red ? "Red" : side === "Blue" && cell.blue ? "Blue" : undefined;
      onContext(cell, { anchor, x: event.clientX, y: event.clientY }, athleteSide);
    } : undefined,
    onKeyDown: onContext && !readOnly ? (event: React.KeyboardEvent<HTMLElement>) => {
      if (busy || !(event.key === "ContextMenu" || (event.shiftKey && event.key === "F10"))) return;
      event.preventDefault();
      const anchor = event.currentTarget;
      const rect = anchor.getBoundingClientRect();
      onContext(cell, { anchor, x: rect.left, y: rect.bottom });
    } : undefined,
  };
  // Only a ready bout and a played one do something; the others are not buttons at all.
  if (!readOnly && (cell.state === "ready" || cell.state === "played")) {
    return (
      <button
        type="button"
        {...common}
        disabled={busy && cell.state === "ready"}
        onClick={() => (cell.state === "ready" ? onSelect(cell) : onOpen(cell))}
      >
        {body}
      </button>
    );
  }
  return (
    <div {...common} tabIndex={onContext && !readOnly ? (cell.state === "selected" || cell.state === "onBoard" ? 0 : -1) : undefined}>
      {body}
    </div>
  );
}

/**
 * Brings the bout on the board, or the selected one, to the middle of the bracket's box; with
 * `orReady`, the first ready bout when there is neither. Only the box scrolls, never the window.
 * Returns that bout's pair.
 */
export function showCurrent(box: HTMLElement, orReady = false): HTMLElement | null {
  const target =
    box.querySelector<HTMLElement>("[data-current]") ??
    (orReady ? box.querySelector<HTMLElement>('[data-state="ready"]') : null);
  if (!target || typeof box.scrollTo !== "function") return target;
  const at = target.getBoundingClientRect();
  const frame = box.getBoundingClientRect();
  // Sideways only as far as needed: the first round stays in sight whenever it can.
  const left = at.left - frame.left;
  const right = left + at.width - box.clientWidth;
  const sideways = left < 0 ? left : right > 0 ? right : 0;
  box.scrollTo({
    top: box.scrollTop + at.top - frame.top - (box.clientHeight - at.height) / 2,
    left: box.scrollLeft + sideways,
  });
  return target;
}

export interface BracketProps {
  bracket: BracketView;
  onSelect: (cell: BracketCell) => void;
  onOpen: (cell: BracketCell) => void;
  busy?: boolean;
  readOnly?: boolean;
  scrollHintId?: string;
  onContext?: (cell: BracketCell, target: { anchor: HTMLElement; x: number; y: number }, side?: Side) => void;
}

/**
 * The bracket of the selected division: a column a round from the first to the final, the
 * places at the right. Every pair shows red on top. It scrolls both ways when large.
 */
export function BracketTree({ bracket, onSelect, onOpen, busy = false, readOnly = false, scrollHintId, onContext }: BracketProps) {
  const { t } = useTranslation();
  const stageText = useStageText();
  const { rounds, thirdPlace, places } = bracket;
  const all = [...rounds.flat(), ...(thirdPlace ? [thirdPlace] : [])];
  const current =
    all.find((c) => c.state === "onBoard") ?? all.find((c) => c.state === "selected") ?? null;
  const currentKey = current ? keyOf(current) : null;
  const firstPairs = rounds[0]?.length ?? 1;
  // Places carry no team flag: it is read from the same entrant in the bracket.
  const teams = new Set(all.flatMap((c) => [c.red, c.blue]).filter((e) => e?.team).map((e) => e!.name));

  const thirdSources = sourcesOfThirdPlace(rounds);
  const pair = (cell: BracketCell, sources: [Source, Source]) => (
    <Pair
      key={keyOf(cell)}
      cell={cell}
      sources={sources}
      onSelect={onSelect}
      onOpen={onOpen}
      current={keyOf(cell) === currentKey}
      busy={busy}
      readOnly={readOnly}
      onContext={onContext}
      t={t}
    />
  );

  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    // The bout on the board, or the selected one, is brought to the middle of a large bracket.
    if (box.current) showCurrent(box.current);
  }, [currentKey]);

  return (
    <div ref={box} className="op-bracket-scroll" data-testid="bracket"
      tabIndex={readOnly || scrollHintId ? 0 : -1}
      role={scrollHintId ? "region" : undefined}
      aria-label={scrollHintId ? t("operator.bracket.scrollRegion") : undefined}
      aria-describedby={scrollHintId}
      onKeyDown={scrollHintId ? (event) => {
        // Scrolling has focus, not the timer: Enter/Space must not activate a bout shortcut.
        if (event.target === event.currentTarget && (event.key === "Enter" || event.key === " ")) {
          event.preventDefault();
        }
      } : undefined}
    >
      <div
        className="op-bracket"
        style={{
          gridTemplateColumns: `repeat(${rounds.length}, minmax(var(--op-round-min), 1fr)) var(--op-places)`,
          minHeight: `calc(${firstPairs} * var(--op-slot) + 30px)`,
        }}
      >
        {rounds.map((round, r) => {
          const nextRound = rounds[r + 1];
          const merge = nextRound
            ? round.length === nextRound.length * 2
              ? "pair"
              : "direct"
            : undefined;
          return (
            <div
              key={r}
              className="op-round"
              data-testid="round"
              data-has-prev={r > 0 ? "true" : undefined}
              data-merge={merge}
            >
              <div className="op-round-title">{stageText(stageOfRound(r, rounds.length))}</div>
              <div className="op-round-pairs">
                {round.map((cell, p) => (
                  <div key={keyOf(cell)} className="op-slot">
                    {pair(cell, sourcesOfPair(rounds, r, p))}
                  </div>
                ))}
              </div>
            </div>
          );
        })}
        <div className="op-round op-places-column">
          {thirdPlace && (
            <>
              <div className="op-round-title">{stageText({ kind: "thirdPlace" })}</div>
              <div className="op-third">{pair(thirdPlace, thirdSources)}</div>
            </>
          )}
          <div className="op-round-title">{t("operator.bracket.places")}</div>
          <div className="op-places" data-testid="places">
            {places.length === 0 && <div className="op-places-later">{t("operator.bracket.placesLater")}</div>}
            {places.map((line, i) => (
              <div key={i} className="op-place" data-testid="place">
                <span className="op-place-mark">{placeMark(line.place, t)}</span>
                <span className="op-entrant">
                  <span className="op-entrant-text">
                    <span className="op-entrant-name" title={line.entrant.name}>
                      {bracketName(line.entrant.name, teams.has(line.entrant.name))}
                    </span>
                    <span className="op-entrant-club">{line.entrant.club}</span>
                  </span>
                </span>
              </div>
            ))}
          </div>
        </div>
      </div>
    </div>
  );
}

/**
 * The same bracket: the same callbacks and the same content. Every view of the mat is a new
 * object, several a second while a bout runs, and a large bracket must not be drawn again for a
 * view that changed only the clock.
 */
export function sameBracket(a: BracketProps, b: BracketProps): boolean {
  return (
    a.onSelect === b.onSelect &&
    a.onOpen === b.onOpen &&
    a.onContext === b.onContext &&
    a.scrollHintId === b.scrollHintId &&
    (a.busy ?? false) === (b.busy ?? false) &&
    (a.readOnly ?? false) === (b.readOnly ?? false) &&
    (a.bracket === b.bracket || JSON.stringify(a.bracket) === JSON.stringify(b.bracket))
  );
}

export const Bracket = memo(BracketTree, sameBracket);
