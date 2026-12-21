import { createContext, useContext, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { BoardHeader, BoardSide, Side } from "../lib/view";
import { fitLines } from "./fitFont";
import type { WinnerDisplay } from "../api";

export const WinnerDisplayContext = createContext<WinnerDisplay | undefined>(undefined);

// Pieces shared by the boards. Sizes are in the design's pixels at 1280×720; `--u` in
// board.css turns them into the screen's.

/**
 * One design pixel of the board `el` is on, as `--u` in board.css: the window's for the hall's
 * board, the box's for a small board inside another screen.
 */
function unit(el: HTMLElement): number {
  const root = el.closest<HTMLElement>(".board, .sb-root");
  const width = root?.clientWidth || window.innerWidth;
  const height = root?.clientHeight || window.innerHeight;
  return Math.min(width / 1280, height / 720);
}

/**
 * Who looks at the board. The hall sees blue on the left and red on the right; the operator,
 * on the judges' side of the mat, sees red on the left.
 */
export type Perspective = "hall" | "operator";

/**
 * The operator's small board keeps only what is read at a glance (names, time, scores) and never
 * goes below this size on screen; the header and the clubs are left out.
 */
export const OPERATOR_MIN_PX = 12;

/** The smallest size on screen for `perspective`, in screen pixels: none for the hall. */
export function floorOf(perspective: Perspective): number {
  return perspective === "operator" ? OPERATOR_MIN_PX : 0;
}

/** The sides from left to right as `perspective` sees them. */
export function sidesInOrder(perspective: Perspective): [Side, Side] {
  return perspective === "operator" ? ["Red", "Blue"] : ["Blue", "Red"];
}

let canvas: HTMLCanvasElement | null = null;

/** The board's font, as in board.css: the canvas measures text in it. */
const BOARD_FONT = '"Segoe UI", Arial, sans-serif';

/**
 * The width of `text` at `px` in the board's font and `weight`, for laying out before the
 * browser does. Without a canvas, an estimate of 0.6 em a character.
 */
export function textMeasure(weight: number): (text: string, px: number) => number {
  canvas ??= document.createElement("canvas");
  const ctx = canvas.getContext("2d");
  return (text, px) => {
    if (!ctx) return text.length * 0.6 * px;
    ctx.font = `${weight} ${px}px ${BOARD_FONT}`;
    return ctx.measureText(text).width;
  };
}

/** The width of `text` in the element's font at `px`, from a canvas: no layout pass. */
function measurer(el: HTMLElement): (text: string, px: number) => number {
  canvas ??= document.createElement("canvas");
  const ctx = canvas.getContext("2d");
  const style = getComputedStyle(el);
  const upper = style.textTransform === "uppercase";
  return (text, px) => {
    if (!ctx) return 0;
    ctx.font = `${style.fontWeight} ${px}px ${style.fontFamily}`;
    return ctx.measureText(upper ? text.toLocaleUpperCase() : text).width;
  };
}

/**
 * Text as large as `max` design pixels, shrunk on one line down to `min`; still too wide at
 * `min`, it takes two lines (as large as they fit), and past two lines the second ends in an
 * ellipsis. Refitted whenever its box changes size. Without a layout (tests, a hidden window)
 * it stays at `max`.
 */
export function FitText({
  text,
  max,
  min,
  floor = 0,
  className,
}: {
  text: string;
  max: number;
  min: number;
  /** Never smaller than this many screen pixels, whatever the board's size. */
  floor?: number;
  className?: string;
}) {
  const scaled = `calc(${max} * var(--u))`;
  const start = floor > 0 ? `max(${floor}px, ${scaled})` : scaled;
  const box = useRef<HTMLDivElement>(null);
  const line = useRef<HTMLSpanElement>(null);

  useLayoutEffect(() => {
    const b = box.current;
    const l = line.current;
    if (!b || !l) return;
    const fit = () => {
      const width = b.clientWidth;
      if (width === 0) {
        l.style.fontSize = start;
        l.classList.remove("board-fit-wrap");
        return;
      }
      const u = unit(b);
      const { px, lines } = fitLines(text, width, Math.max(max * u, floor), Math.max(min * u, floor), measurer(l));
      l.style.fontSize = `${px}px`;
      l.classList.toggle("board-fit-wrap", lines === 2);
    };
    fit();
    if (typeof ResizeObserver === "undefined") {
      window.addEventListener("resize", fit);
      return () => window.removeEventListener("resize", fit);
    }
    const watch = new ResizeObserver(fit);
    watch.observe(b);
    return () => watch.disconnect();
  }, [text, max, min, floor, start]);

  return (
    <div ref={box} className={`board-fit ${className ?? ""}`}>
      <span ref={line} style={{ fontSize: start }}>
        {text}
      </span>
    </div>
  );
}

/** How many times `key` has changed since the first render. */
export function useChangeCount(key: string): number {
  const [seen, setSeen] = useState(key);
  const [count, setCount] = useState(0);
  if (seen !== key) {
    setSeen(key);
    setCount(count + 1);
  }
  return count;
}

/** The class of a motion, or none when animations are off or nothing has changed yet. */
export function motion(name: string, animations: boolean, changes: number): string {
  return animations && changes > 0 ? `motion-${name}` : "";
}

/** The bout on the board: a new value means a new bout. */
export function boutKey(header: BoardHeader, red: { name: string }, blue: { name: string }): string {
  return JSON.stringify([header, red.name, blue.name]);
}

/** Seconds left on an «m:ss» face, or `null` for anything else. */
export function secondsOf(time: string): number | null {
  const m = /^(\d+):(\d\d)$/.exec(time);
  return m ? Number(m[1]) * 60 + Number(m[2]) : null;
}

const LAST_SECONDS = 10;

/** Mat, category, and the bout's place in its round: no discipline and no running number. */
export function HeaderLine({
  header,
  position = "position",
}: {
  header: BoardHeader;
  /** The locale key of the position line: a bout, or a team's match. */
  position?: "position" | "meeting";
}) {
  const { t } = useTranslation();
  const p = header.position;
  return (
    <div className="board-header" data-testid="header">
      <div className="board-header-mat">{header.mat === null ? "" : t("board.mat", { mat: header.mat })}</div>
      <FitText className="board-header-category" text={header.category} max={30} min={28} />
      <div>
        {p && (
          <>
            <div className="board-header-stage">
              {t(`board.stage.${p.stage.kind}`, p.stage.kind === "fraction" ? { denominator: p.stage.denominator } : {})}
            </div>
            {p.count > 1 && (
              <div className="board-header-position" data-testid="position">
                {t(`board.${position}`, { index: p.index, count: p.count })}
              </div>
            )}
          </>
        )}
      </div>
    </div>
  );
}

function Cell({ value, animations, compact = false }: { value: number | null; animations: boolean; compact?: boolean }) {
  const changes = useChangeCount(String(value));
  const empty = compact && value === null;
  return (
    <div role="cell" className={`board-cell${empty ? " board-cell-empty" : ""}`}>
      <span key={changes} className={motion("bump", animations, changes)}>
        {value ?? (compact ? "—" : "")}
      </span>
    </div>
  );
}

const MARKS = ["I", "II", "III", "IV", "V"];

export interface DuelProps {
  header: BoardHeader;
  position?: "position" | "meeting";
  time: string;
  /** The line over the time: the round, the pause or the break. */
  status: string;
  pause: boolean;
  /** The clock runs down: the last seconds are marked. */
  running: boolean;
  red: BoardSide;
  blue: BoardSide;
  winner: Side | null;
  /** The winner's and the loser's count under the winner's name, if they say who won. */
  score: { winner: number; loser: number } | null;
  /** The middle of a judge's row; the Roman number alone by default. */
  middle?: (judge: number, mark: string) => ReactNode;
  /** The row under the remarks: blue, middle, red. */
  totals: { testId: string; blue: ReactNode; middle: ReactNode; red: ReactNode };
  animations: boolean;
  perspective: Perspective;
}

export interface UpcomingCategory {
  category: string;
  remaining: number;
}

/**
 * Combined bottom strip for current category and upcoming category (when 3-4 bouts remain).
 * Scrolls smoothly when `animations` is enabled and content is present; static otherwise.
 */
export function BoardTicker({
  category,
  upcoming,
  animations = true,
}: {
  category?: string | null;
  upcoming?: UpcomingCategory | null;
  animations?: boolean;
}) {
  const { t } = useTranslation();
  if (!upcoming && !category) return null;
  const item = (
    <span className="board-ticker-item">
      {category && (
        <>
          <span className="board-ticker-tag board-ticker-tag-now">{t("board.nowTag")}</span>
          <span>{category}</span>
        </>
      )}
      {category && upcoming && <span> · </span>}
      {upcoming && (
        <>
          <span className="board-ticker-tag">{t("board.upcomingTag")}</span>
          <span>{t("board.upcoming", { category: upcoming.category, count: upcoming.remaining })}</span>
        </>
      )}
    </span>
  );
  const scroll = animations && Boolean(upcoming);
  return (
    <div className={`board-ticker${scroll ? " board-ticker-scroll" : ""}`} data-testid="board-ticker">
      <div className="board-ticker-track">
        {item}
        {scroll && <span aria-hidden="true">{item}</span>}
      </div>
    </div>
  );
}

/**
 * Three columns: the sides as `perspective` sees them, a row per judge, the remarks and
 * warnings, the totals below; the winner over the lower part once decided.
 */
export function DuelBoard(props: DuelProps) {
  const { t } = useTranslation();
  const { header, red, blue, winner, animations } = props;
  const winnerDisplay = useContext(WinnerDisplayContext);
  const bout = boutKey(header, red, blue);
  const next = useChangeCount(bout);
  const wins = useChangeCount(winner ?? "");

  // A row for each judge's place that holds a score: four in sparring.
  const judges = red.cells.map((_, i) => i).filter((i) => red.cells[i] !== null || blue.cells[i] !== null);
  const left = secondsOf(props.time);
  const last = props.running && left !== null && left > 0 && left <= LAST_SECONDS;
  const sides = sidesInOrder(props.perspective).map((side): [Side, BoardSide] => [side, side === "Red" ? red : blue]);
  const total = (side: Side) => (side === "Red" ? props.totals.red : props.totals.blue);

  const column = (side: Side, s: BoardSide) => (
    <div key={`${side}${bout}`} className={`board-cells board-${side}`} data-testid="cells" data-side={side}>
      {judges.map((i) => (
        <Cell key={i} value={s.cells[i]} animations={animations} compact={compact} />
      ))}
    </div>
  );
  const penalties = (side: Side, s: BoardSide, at: "left" | "right") => (
    <div className={`board-penalties board-penalties-${at}`}>
      <div className={`board-box board-${side}`}>{s.remarks}</div>
      <div className={`board-box board-${side}`}>{s.warnings}</div>
    </div>
  );
  const compact = props.perspective === "operator";
  const person = (side: Side, s: BoardSide) => (
    <div key={`${side}${next}`} className={`board-person ${motion("next", animations, next)}`}>
      <FitText className="board-name" text={s.name} max={44} min={28} floor={floorOf(props.perspective)} />
      {!compact && <FitText className="board-club" text={s.club} max={32} min={28} />}
    </div>
  );
  const champion = winner === "Red" ? red : winner === "Blue" ? blue : null;

  return (
    <div className={`board board-duel${compact ? " board-compact" : ""}`}>
      {!compact && <HeaderLine header={header} position={props.position} />}
      <div className="board-names">
        {person(...sides[0])}
        <div>
          <div className={`board-status${props.pause ? " board-status-pause" : ""}`} data-testid="status">
            {props.status}
          </div>
          <div
            className={`board-clock${last ? " board-clock-last" : ""} ${motion("last", animations, last ? 1 : 0)}`}
            data-testid="clock"
          >
            {props.time}
          </div>
        </div>
        {person(...sides[1])}
      </div>
      <div className="board-body">
        <div className="board-judges">
          {column(...sides[0])}
          <div className="board-marks">
            {judges.map((i) => (
              <div key={i} className="board-mark">
                {props.middle ? props.middle(i, MARKS[i]) : MARKS[i]}
              </div>
            ))}
          </div>
          {column(...sides[1])}
        </div>
        <div className="board-penalty-row">
          {penalties(...sides[0], "left")}
          <div className="board-penalty-labels">
            <div>{t("board.remarks")}</div>
            <div>{t("board.warnings")}</div>
          </div>
          {penalties(...sides[1], "right")}
        </div>
        <div className="board-totals" data-testid={props.totals.testId}>
          <div role="cell" className={`board-total board-${sides[0][0]}`}>
            {total(sides[0][0])}
          </div>
          <div role="cell" className="board-total-middle">
            {props.totals.middle}
          </div>
          <div role="cell" className={`board-total board-${sides[1][0]}`}>
            {total(sides[1][0])}
          </div>
        </div>
        {winner && champion && (
          <div
            className={`board-win board-${winner} ${motion("win", animations, wins)}`}
            data-testid="winner"
            data-side={winner}
          >
            <div className="board-win-text board-win-label">{t("board.won")}</div>
            <FitText
              className="board-win-text board-win-name"
              text={champion.name}
              max={104}
              min={48}
              floor={floorOf(props.perspective)}
            />
            {winnerDisplay?.showScore !== false && props.score && props.score.winner >= props.score.loser && (
              <div className="board-win-text board-win-score">
                {t("board.votes", { winner: props.score.winner, loser: props.score.loser })}
              </div>
            )}
          </div>
        )}
      </div>
    </div>
  );
}

