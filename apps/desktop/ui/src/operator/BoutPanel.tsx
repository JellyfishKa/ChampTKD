import type { TFunction } from "i18next";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import type {
  BoardView,
  BoutMode,
  BoutPanel as BoutData,
  BoutPhase,
  BoutTarget,
  ClockTime,
  MatCommand,
  OperatorView,
  Prompt,
  PromptId,
  PrimaryAction,
  Side,
  UndoScope,
  Votes,
  WinBy,
} from "../lib/view";
import { clockText } from "./Banner";
import { Dialog } from "./Dialog";
import { asksForWinner, PromptList, type Names } from "./PromptList";
import { RuleTimers } from "./RuleTimers";
import { useHotkeys } from "./useHotkeys";

/** The operator screen's way to the mat: one command at a time, and the pause after a dialog. */
export interface Commands {
  /** Sends `cmd`; when the mat asks for a confirmation, it asks in plain words and sends `confirmed`. */
  run: (cmd: MatCommand, confirmed?: MatCommand) => Promise<boolean | void>;
  /** A command is on its way. */
  busy: boolean;
  /** False while a command is on its way or just after a dialog closed. */
  ready: () => boolean;
  /** Called when a dialog closes, so the second click of a double click lands nowhere. */
  dialogClosed: () => void;
}

/** What the mat said about the last command of the bout's panel. */
export interface Notice {
  tone: "warning" | "error";
  text: string;
}

/** Phases of a bout on the board before anything was played: it can be left without a word. */
const NOT_STARTED: BoutPhase[] = ["selected", "staleBoard", "ready"];

export function boutInProgress(bout: BoutData | null): boolean {
  return !!bout && bout.onBoard && !NOT_STARTED.includes(bout.phase);
}

/** The service board's mode code, as `Mode::indicator` in champ-bout's types.rs. */
const MODE_CODE: Record<BoutMode, string> = {
  Sparring: "000",
  Tul: "717",
  TeamTul: "818",
  TraditionalSparring: "919",
  TeamSparring: "9 60",
};

const other = (side: Side): Side => (side === "Red" ? "Blue" : "Red");

function liveTulVotes(board: Extract<BoardView, { screen: "tul" }>): Votes {
  if (board.votes) return board.votes;
  let red = 0;
  let blue = 0;
  let draw = 0;
  const count = Math.min(board.red.cells.length, board.blue.cells.length);
  for (let i = 0; i < count; i += 1) {
    const r = board.red.cells[i];
    const b = board.blue.cells[i];
    if (r === null || b === null) continue;
    if (r > b) red += 1;
    else if (b > r) blue += 1;
    else draw += 1;
  }
  return { red, draw, blue };
}

/** The two names of the board, by side; none on the waiting screen with no pair, or the leaders. */
export function namesOf(board: BoardView): Names | null {
  if (board.screen === "leaders") return null;
  if (board.screen === "waiting") return board.next ? { Red: board.next.red.name, Blue: board.next.blue.name } : null;
  return { Red: board.red.name, Blue: board.blue.name };
}

/** The ground of a winner the operator entered from a prompt. */
function groundOf(prompt: Prompt, winner: Side, action: PrimaryAction): WinBy {
  if ("DisqualifyNow" in prompt) {
    const { side, warnings } = prompt.DisqualifyNow;
    if (winner !== other(side)) return "Operator";
    if (action.action === "confirmWinner" && action.winner === winner) return action.by;
    return warnings >= 3 ? "Warnings" : "PenaltySum";
  }
  if ("TraditionalWinnerHeld" in prompt) return winner === prompt.TraditionalWinnerHeld.winner ? "Votes" : "Operator";
  return "Operator";
}

/** The ground, with the votes when the board has them. */
function methodOf(by: WinBy, winner: Side, board: BoardView | null, t: TFunction): string {
  const method = t(`operator.bout.method.${by}`);
  const votes = board && "votes" in board ? board.votes : null;
  if ((by === "Votes" || by === "ExtraRound") && votes) {
    const [mine, theirs] = winner === "Red" ? [votes.red, votes.blue] : [votes.blue, votes.red];
    return t("operator.bout.method.withScore", { method, winner: mine, loser: theirs });
  }
  return method;
}

function parseClock(text: string): ClockTime | null {
  const m = /^\s*(\d{1,2}):([0-5]\d)\s*$/.exec(text);
  return m ? { minutes: Number(m[1]), seconds: Number(m[2]) } : null;
}

interface Main {
  label: string;
  sub: string;
  command: MatCommand | null;
  confirmed?: MatCommand;
  passive?: true;
}

function mainOf(
  view: OperatorView,
  names: Names | null,
  choice: { prompt: Prompt; winner: Side } | null,
  choosing: Prompt | null,
  clockOnScreen: boolean,
  t: TFunction,
): Main {
  const bout = view.bout;
  const action = view.primaryAction;
  const board = bout?.board ?? null;
  const name = (side: Side) => names?.[side] ?? t(`operator.bout.timers.${side}`);
  if (choice) {
    const by = groundOf(choice.prompt, choice.winner, action);
    const how = "DisqualifyNow" in choice.prompt ? t("operator.bout.primary.byChair") : t("operator.bout.primary.byHand");
    return {
      label: t("operator.bout.primary.confirm"),
      sub: t("operator.bout.primary.confirmSub", { name: name(choice.winner), method: how }),
      command: {
        ConfirmResult: {
          winner: choice.winner,
          by,
          ...(bout ? { target: { division: bout.division, key: bout.key, revision: view.resultRevision } } : {}),
        },
      },
    };
  }
  switch (action.action) {
    case "confirmWinner":
      return {
        label: t("operator.bout.primary.confirm"),
        sub: t("operator.bout.primary.confirmSub", {
          name: action.name,
          method: methodOf(action.by, action.winner, board, t),
        }),
        command: {
          ConfirmResult: {
            winner: action.winner,
            by: action.by,
            ...(bout ? { target: { division: bout.division, key: bout.key, revision: view.resultRevision } } : {}),
          },
        },
      };
    case "showOnBoard":
      return {
        label: t("operator.bout.primary.showOnBoard"),
        sub: names
          ? t("operator.bout.primary.showOnBoardSub", { number: bout?.number ?? "", red: names.Red, blue: names.Blue })
          : t("operator.bout.primary.showOnBoardNumber", { number: bout?.number ?? "" }),
        command: "ShowOnBoard",
      };
    case "nextBout": {
      const division = view.divisions.find((d) => d.id === action.division)?.label ?? "";
      return {
        label: t("operator.bout.primary.nextBout"),
        sub: t("operator.bout.primary.nextBoutSub", { division }),
        command: { SelectBout: { division: action.division, key: action.key, confirmed: false } },
        confirmed: { SelectBout: { division: action.division, key: action.key, confirmed: true } },
      };
    }
    case "setUpBox": {
      const parts = [t(`operator.bout.mode.${action.mode}`), MODE_CODE[action.mode]];
      if (action.time) parts.push(t("operator.bout.primary.roundTime", { time: action.time }));
      return {
        label: t("operator.bout.primary.setUpBox", { what: parts.join(", ") }),
        sub: t("operator.bout.primary.setUpBoxSub"),
        command: null,
      };
    }
    case "none":
      break;
  }
  if (choosing) {
    return {
      label: t("operator.bout.primary.confirm"),
      sub: "DisqualifyNow" in choosing ? t("operator.bout.primary.chairSub") : t("operator.bout.primary.pickSub"),
      command: null,
    };
  }
  if (view.banner === "LinkLost") {
    return { label: t("operator.bout.primary.waitLink"), sub: t("operator.bout.primary.waitLinkSub"), command: null, passive: true };
  }
  if (!bout) return { label: t("operator.bout.primary.noBout"), sub: t("operator.bout.primary.noBoutSub"), command: null, passive: true };
  const phase = bout.phase;
  const sub = phase === "ready" && clockOnScreen
    ? t("operator.bout.phase.readyOnScreenSub")
    : ["selected", "staleBoard", "ready", "ended"].includes(phase)
      ? t(`operator.bout.phase.${phase}Sub`)
      : t("operator.bout.phase.later");
  return { label: t(`operator.bout.phase.${phase}`), sub, command: null, passive: true };
}

/** The time the referee calls, initialized from the last journal entry. */
function TimeDialog({ from, onSet, onClose }: { from: ClockTime; onSet: (time: ClockTime) => void; onClose: () => void }) {
  const { t } = useTranslation();
  const [text, setText] = useState(clockText(from));
  const [bad, setBad] = useState(false);
  const submit = () => {
    const time = parseClock(text);
    if (!time) {
      setBad(true);
      return;
    }
    onSet(time);
  };
  return (
    <Dialog
      title={t("operator.bout.time.title")}
      onClose={onClose}
      focusInput
      actions={[
        { label: t("operator.bout.time.cancel"), onClick: onClose, hotkey: "Esc" },
        { label: t("operator.bout.time.ok"), onClick: submit, tone: "main", hotkey: "Enter" },
      ]}
    >
      <form
        className="op-time"
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        <div>{t("operator.bout.time.text", { from: clockText(from) })}</div>
        <div className="op-time-row">
          <label className="op-time-label">
            {t("operator.bout.time.field")}
            <input
              className="op-time-field"
              type="text"
              inputMode="numeric"
              value={text}
              onChange={(e) => {
                setText(e.target.value);
                setBad(false);
              }}
            />
          </label>
          <div className="op-time-help">{t("operator.bout.time.help")}</div>
        </div>
        {bad && (
          <div className="op-time-bad" role="alert">
            {t("operator.bout.time.bad")}
          </div>
        )}
      </form>
    </Dialog>
  );
}

/**
 * The right column under the small board: the officials' timers, the prompts and hints, the one
 * large main button (Enter), and the undo (Ctrl+Z, always asked first). A prompt never hides the
 * main button: it sits above it, and the operator decides.
 */
export function BoutPanel({ view, commands, notice, printTools, clockOnScreen }: {
  view: OperatorView; commands: Commands; notice: Notice | null; printTools?: React.ReactNode; clockOnScreen: boolean;
}) {
  const { t } = useTranslation();
  const { run, busy, ready, dialogClosed } = commands;
  const [chosen, setChosen] = useState<{ prompt: PromptId; winner: Side; boutIdentity: string } | null>(null);
  const [askUndo, setAskUndo] = useState<{
    scope: UndoScope;
    target?: BoutTarget;
    boutIdentity: string;
    number: number | string;
    words: "undoBoard" | "undoUnplayed" | "undoLast";
  } | null>(null);
  const [award, setAward] = useState<{ boutIdentity: string; by: WinBy } | null>(null);
  const [confirmTulScore, setConfirmTulScore] = useState<string | null>(null);
  /** The time hint whose dialog the operator closed; the hint's button opens it again. */
  const [timeClosedFor, setTimeClosedFor] = useState<string | null>(null);

  const bout = view.bout;
  const boutIdentity = JSON.stringify([bout?.division, bout?.key, bout?.onBoard, view.resultRevision, view.lastResultTarget]);
  const names = bout ? namesOf(bout.board) : null;
  const choosing = view.prompts.find((p) => asksForWinner(p.prompt)) ?? null;
  // A choice holds while its prompt is shown.
  const chosenPrompt = chosen?.boutIdentity === boutIdentity ? view.prompts.find((p) => p.id === chosen.prompt) : undefined;
  const choice = chosen && chosenPrompt ? { prompt: chosenPrompt.prompt, winner: chosen.winner } : null;
  const main = mainOf(view, names, choice, choosing?.prompt ?? null, clockOnScreen, t);
  const action = view.primaryAction;
  const recovery = view.finalRecovery;
  const extra = view.extraPair;
  const until = extra?.untilMs ?? recovery?.untilMs;
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (!until) return;
    const timer = window.setInterval(() => {
      const current = Date.now();
      setNow(current);
      if (current >= until) window.clearInterval(timer);
    }, 250);
    return () => window.clearInterval(timer);
  }, [until]);
  const remaining = until ? Math.max(0, Math.min(120, Math.ceil((until - now) / 1000))) : 0;
  const waiting = remaining > 0 && recovery?.division === bout?.division && main.command === "ShowOnBoard";
  const interlude = remaining > 0 && recovery && recovery.interlude === bout?.division
    ? view.divisions.find(d => d.id === recovery.division) : undefined;
  const storedAs = !choice && action.action === "confirmWinner" ? action.storedAs : null;

  const timeHint = view.hints.find((h) => typeof h === "object" && "SetTheTime" in h);
  const timeFrom = timeHint && typeof timeHint === "object" && "SetTheTime" in timeHint ? timeHint.SetTheTime.from : null;
  const timeKey = timeFrom ? JSON.stringify([bout?.division, bout?.key, timeFrom]) : null;
  if (timeClosedFor !== null && timeClosedFor !== timeKey) setTimeClosedFor(null);
  const timeOpen = timeKey !== null && timeClosedFor !== timeKey;
  const inProgress = boutInProgress(bout);
  const tulLead = (() => {
    if (!bout?.onBoard || bout.board.screen !== "tul" || bout.board.team) return null;
    if (action.action === "confirmWinner") return null;
    if (bout.board.stage.stage === "ready") return null;
    if (bout.board.stage.tuls > 1 && bout.board.stage.stage !== "result") return null;
    const votes = liveTulVotes(bout.board);
    if (votes.red === votes.blue) return null;
    const winner: Side = votes.red > votes.blue ? "Red" : "Blue";
    const winVotes = Math.max(votes.red, votes.blue);
    const loseVotes = Math.min(votes.red, votes.blue);
    const name = winner === "Red" ? bout.board.red.name : bout.board.blue.name;
    const key = JSON.stringify([view.resultRevision, bout.division, bout.key, bout.board.stage, bout.board.tulName,
      bout.board.red.name, bout.board.blue.name, votes.red, votes.draw, votes.blue]);
    return { key, winner, name, score: `${winVotes}–${loseVotes}` };
  })();
  const canAward = bout && names && (bout.board.screen === "sparring" ||
    bout.board.screen === "traditional" ||
    (bout.board.screen === "tul" && !bout.board.team));
  // Permanently clear stale dialogs whenever the active bout changes (MAT-01, MAT-05).
  if (award !== null && award.boutIdentity !== boutIdentity) setAward(null);
  if (askUndo !== null && (askUndo.boutIdentity !== boutIdentity || !view.canUndo)) setAskUndo(null);
  const awardOpen = canAward && award !== null && award.boutIdentity === boutIdentity;
  const closeAward = () => {
    dialogClosed();
    setAward(null);
  };
  // A correction may restore the old score later. Require a new confirmation then too.
  if (confirmTulScore !== null && confirmTulScore !== tulLead?.key) setConfirmTulScore(null);
  const closeTulScore = () => {
    dialogClosed();
    setConfirmTulScore(null);
  };

  const act = () => {
    if (!waiting && main.command && ready()) void run(main.command, main.confirmed);
  };
  const undoWords = inProgress ? "undoBoard" : bout?.onBoard ? "undoUnplayed" : "undoLast";
  const askToUndo = () => {
    if (view.canUndo && ready()) {
      const scope: UndoScope = bout?.onBoard ? "Board" : "LastConfirmed";
      const target = bout?.onBoard ? { division: bout.division, key: bout.key, revision: view.resultRevision } : view.lastResultTarget ?? undefined;
      setAskUndo({ scope, target, boutIdentity, number: bout?.number ?? "", words: undoWords });
    }
  };
  // Enter on the page triggers the primary action; focused controls keep native activation.
  useHotkeys({ Enter: act, "Ctrl+Z": askToUndo });

  const closeUndo = () => {
    dialogClosed();
    setAskUndo(null);
  };
  const closeTime = () => {
    dialogClosed();
    setTimeClosedFor(timeKey);
  };

  return (
    <div className="op-actions" data-testid="bout-actions">
      {bout?.onBoard && (
        <RuleTimers
          timers={view.ruleTimers}
          disabled={busy}
          onStart={(kind, side) => {
            if (ready()) void run({ RuleTimer: { kind, side } });
          }}
          onPause={(paused) => {
            if (ready()) void run({ SetRuleTimerPaused: { paused } });
          }}
          onStop={() => {
            if (ready()) void run("StopRuleTimer");
          }}
        />
      )}

      <div className="op-actions-fill">
        <PromptList
          prompts={view.prompts}
          hints={view.hints}
          names={names}
          chosen={choice ? chosen : null}
          busy={busy}
          onChoose={(prompt, winner) => setChosen({ prompt, winner, boutIdentity })}
          onDismiss={(id) => {
            if (ready()) void run({ DismissPrompt: id });
          }}
          onSetTime={() => setTimeClosedFor(null)}
          onRetrySetup={(attempt) => {
            if (ready()) void run({ RetryPanelSetup: { attempt } });
          }}
        />
      </div>

      {notice && (
        <div className={`op-notice op-notice-${notice.tone}`} role="alert" data-tone={notice.tone} data-testid="bout-notice">
          {notice.text}
        </div>
      )}

      {view.panelCarryActive && <div className="op-notice" role="status">
        {t("operator.banner.DeviceRestarted.active")}
      </div>}
      {interlude && <div className="op-notice" role="status">
        {t("operator.bout.primary.beforeFinal", { category: interlude.label })}
      </div>}
      {extra && remaining > 0 && main.command === "ShowOnBoard" && (
        <button type="button" className="op-button" disabled={busy}
          onClick={() => {
            if (ready() && Date.now() < extra.untilMs) void run({
              SelectBout: { division: extra.division, key: extra.key, confirmed: false },
            });
          }}>
          {t("operator.bout.primary.extraPair", {
            category: view.divisions.find(d => d.id === extra.division)?.label ?? extra.division,
          })}
        </button>
      )}
      {main.passive && !waiting ? (
        <div className="op-bout-status" role="status" data-testid="primary-action">
          <div className="op-main-words">
            <span className="op-main-label">{main.label}</span>
            <span className="op-main-sub">{main.sub}</span>
          </div>
        </div>
      ) : <button
        type="button"
        className="op-main"
        data-testid="primary-action"
        disabled={busy || !main.command || waiting}
        onClick={act}
      >
        <span className="op-main-words">
          <span className="op-main-label">{waiting
            ? t("operator.bout.primary.finalBreak", { time: `${Math.floor(remaining / 60)}:${String(remaining % 60).padStart(2, "0")}` })
            : main.label}</span>
          <span className="op-main-sub">{main.sub}</span>
        </span>
        {main.command && !waiting && <span className="op-key op-key-on">Enter</span>}
      </button>}
      {storedAs && (
        <div className="op-stored-as" data-testid="stored-as">
          {t("operator.bout.primary.storedAs", { method: t(`operator.bout.method.${storedAs}`) })}
        </div>
      )}

      {tulLead && (
        <button
          type="button"
          className="op-button op-award-score"
          data-testid="award-by-score"
          disabled={busy}
          onClick={() => {
            if (ready()) setConfirmTulScore(tulLead.key);
          }}
        >
          {t("operator.award.byScore", { name: tulLead.name, score: tulLead.score })}
        </button>
      )}

      {view.canUndo && (
        <button type="button" className="op-button op-undo" disabled={busy} onClick={askToUndo}>
          {t("operator.bout.undo")}
          <span className="op-key">Ctrl+Z</span>
        </button>
      )}

      {(canAward || !view.canUndo || printTools) && (
        <details
          className="op-bout-tools"
          key={JSON.stringify([bout?.division, bout?.key])}
          onToggle={({ currentTarget }) => {
            if (currentTarget.open) currentTarget.scrollIntoView?.({ block: "nearest" });
          }}
        >
          <summary>{t("operator.bout.moreActions")}</summary>
          <div className="op-actions-row">
            {canAward && <button type="button" className="op-button" disabled={busy} onClick={() => {
              if (ready()) setAward({ boutIdentity, by: "Operator" });
            }}>{t("operator.award.open")}</button>}
            {!view.canUndo && (
              <button type="button" className="op-button op-undo" disabled={true} onClick={askToUndo}>
                {t("operator.bout.undo")}
                <span className="op-key">Ctrl+Z</span>
              </button>
            )}
          </div>
          {printTools}
        </details>
      )}

      {tulLead && confirmTulScore === tulLead.key && (
        <Dialog
          title={t("operator.award.byScoreTitle")}
          onClose={closeTulScore}
          actions={[
            { label: t("operator.events.close"), onClick: closeTulScore, hotkey: "Esc" },
            {
              label: t("operator.award.confirm", { name: tulLead.name }),
              disabled: busy,
              tone: "main",
              onClick: () => {
                closeTulScore();
                void run({
                  ConfirmResult: {
                    winner: tulLead.winner,
                    by: "Operator",
                    ...(bout ? { target: { division: bout.division, key: bout.key, revision: view.resultRevision } } : {}),
                  },
                });
              },
            },
          ]}
        >
          <p>{t("operator.award.byScoreConfirm", { name: tulLead.name, score: tulLead.score })}</p>
        </Dialog>
      )}

      {awardOpen && (
        <Dialog title={t("operator.award.open")} onClose={closeAward} actions={[
          { label: t("operator.events.close"), onClick: closeAward, hotkey: "Esc" },
          ...(["Red", "Blue"] as const).map((winner) => ({
            label: t("operator.award.confirm", { name: names[winner] }),
            onClick: () => {
              closeAward();
              void run({
                AwardVictory: {
                  winner,
                  by: award.by,
                  ...(bout ? { target: { division: bout.division, key: bout.key, revision: view.resultRevision } } : {}),
                },
              });
            },
          })),
        ]}>
          <p>{t("operator.award.hint")}</p>
          <label>
            {t("operator.award.reason")}
            <select value={award.by} onChange={(event) => setAward({ ...award, by: event.target.value as WinBy })}>
              {(["Operator", "NoShow", "Disqualification", "MedicalTimeExceeded", "CannotContinueOwnFault", "CannotContinueOpponentAtFault"] as const).map((by) => (
                <option value={by} key={by}>{t(`operator.bout.method.${by}`)}</option>
              ))}
            </select>
          </label>
        </Dialog>
      )}

      {askUndo && (
        <Dialog
          title={t(`operator.bout.${askUndo.words}.title`, { number: askUndo.number })}
          onClose={closeUndo}
          actions={[
            { label: t(`operator.bout.${askUndo.words}.keep`), onClick: closeUndo, tone: "main", hotkey: "Esc" },
            {
              label: t(`operator.bout.${askUndo.words}.undo`),
              tone: "danger",
              onClick: () => {
                const pending = askUndo;
                closeUndo();
                void run({
                  UndoResult: {
                    confirmed: true,
                    scope: pending.scope,
                    ...(pending.target ? { target: pending.target } : {}),
                  },
                });
              },
            },
          ]}
        >
          {t(`operator.bout.${askUndo.words}.text`, { number: askUndo.number })}
        </Dialog>
      )}

      {timeOpen && timeFrom && (
        <TimeDialog
          key={timeKey}
          from={timeFrom}
          onClose={closeTime}
          onSet={(time) => {
            closeTime();
            void run({ SetTime: time });
          }}
        />
      )}
    </div>
  );
}
