import { useLayoutEffect, useRef, type MouseEvent } from "react";
import { useTranslation } from "react-i18next";
import { SIDES, type BoardSide, type BoardView, type Input, type JudgeButton, type Side, type TkButton, type TulButton } from "../lib/view";
import type { Commands } from "./BoutPanel";
import "./handsets.css";

export type HandsetBoard = Extract<BoardView, { red: BoardSide }>;
export type HandsetCommands = Pick<Commands, "run" | "ready" | "busy">;

const PRIMARY_TIMEKEEPER: TkButton[] = ["Start", "Pause", "Stop"];
const PAUSE_TIMEKEEPER: TkButton[] = ["Doctor", "Equipment", "TechPause", "FirstTechnical"];
const SERVICE_TIMEKEEPER: TkButton[] = ["RoundAbort", "F1", "F2", "F3", "F4"];
const JUDGE_KEYS: TulButton[] = ["B1", "B2", "B3"];
const PENALTIES = ["Remark", "Warning"] as const;

export function judgesFor(board: HandsetBoard): number[] {
  return board.screen === "sparring" || board.screen === "teamSparring" ? [1, 2, 3, 4] : [1, 2, 3, 4, 5];
}

function judgeButton(side: Side, value: number, key: TulButton, tul: boolean, cancel: boolean): JudgeButton {
  if (tul) {
    const input = { performer: side, button: key };
    return cancel ? { TulCancel: input } : { Tul: input };
  }
  const input = { side, value };
  return cancel ? { Cancel: input } : { Point: input };
}

function press(commands: HandsetCommands, input: Input) {
  if (commands.ready()) void commands.run({ Press: input });
}

export function ClockControls({ commands }: { commands: HandsetCommands }) {
  const { t } = useTranslation();

  return (
    <fieldset className="op-handset op-clock-controls" disabled={commands.busy}>
      <legend className="op-sr-only">{t("operator.handsets.timekeeper")}</legend>
      <div className="op-handset-keys op-handset-primary">
        {PRIMARY_TIMEKEEPER.map((key) => (
          <button
            key={key}
            type="button"
            className={`op-tk-${key.toLowerCase()}`}
            aria-keyshortcuts={key === "Start" || key === "Pause" ? "Space" : undefined}
            onClick={() => press(commands, { Timekeeper: key })}
          >
            {t(`operator.handsets.keys.${key}`)}
          </button>
        ))}
      </div>
    </fieldset>
  );
}

function boardGestureScope(board: HandsetBoard | null): string {
  if (!board) return "";
  return JSON.stringify([board.screen, board.header.category, board.header.position, board.red.name, board.blue.name]);
}

/** The same handset and console keys drive the emulator and the manual device. */
export function EmulatorPanel({ board, commands }: { board: HandsetBoard | null; commands: HandsetCommands }) {
  const { t } = useTranslation();
  const gestureRef = useRef<{ scope: string; id: string } | null>(null);
  const scope = boardGestureScope(board);
  useLayoutEffect(() => {
    gestureRef.current = null;
  }, [scope]);
  if (!board) return <div className="op-handset-help">{t("operator.handsets.showBout")}</div>;

  const tul = board.screen === "tul" || board.screen === "traditional";
  const bindPress = (id: string, input: Input) => ({
    onPointerDown: () => {
      gestureRef.current = { scope, id };
    },
    onPointerCancel: () => {
      gestureRef.current = null;
    },
    onPointerLeave: () => {
      gestureRef.current = null;
    },
    onClick: (e: MouseEvent<HTMLButtonElement>) => {
      if (e.detail > 0) {
        const g = gestureRef.current;
        gestureRef.current = null;
        if (!g || g.scope !== scope || g.id !== id) return;
      }
      press(commands, input);
    },
  });

  return (
    <details className="op-handset-more op-all-keys">
      <summary>{t("operator.handsets.openPanel")}</summary>
      <section className="op-handsets" aria-label={t("operator.handsets.title")}>
        <fieldset className="op-handset op-other-keys" disabled={commands.busy}>
          <div className="op-handset-keys op-handset-pauses">
            {PAUSE_TIMEKEEPER.map((key) => (
              <button key={key} type="button" {...bindPress(`tk-${key}`, { Timekeeper: key })}>
                {t(`operator.handsets.keys.${key}`)}
              </button>
            ))}
          </div>
          <details className="op-handset-more">
            <summary>{t("operator.handsets.moreKeys")}</summary>
            <div className="op-handset-keys">
              {SERVICE_TIMEKEEPER.map((key) => (
                <button key={key} type="button" {...bindPress(`tk-${key}`, { Timekeeper: key })}>
                  {t(`operator.handsets.keys.${key}`)}
                </button>
              ))}
            </div>
          </details>
        </fieldset>
        <fieldset className="op-handset" disabled={commands.busy}>
          <legend>{t("operator.handsets.penalties")}</legend>
          <div className="op-handset-sides">
            {SIDES.map((side) => (
              <div className="op-handset-side" data-side={side} key={side}>
                <div className="op-handset-side-label">{t(`operator.handsets.side.${side}`)}</div>
                <div className="op-handset-keys">
                  {PENALTIES.flatMap((kind) =>
                    [false, true].map((cancel) => (
                      <button
                        key={`${kind}-${cancel}`}
                        type="button"
                        className={cancel ? "op-key-cancel" : `op-key-${side.toLowerCase()}`}
                        aria-label={t(`operator.handsets.penalty.${kind}.${cancel ? "cancelLabel" : "addLabel"}`, {
                          side: t(`operator.handsets.side.${side}`),
                        })}
                        {...bindPress(`pen-${side}-${kind}-${cancel}`, { Penalty: { side, kind, cancel } })}
                      >
                        {cancel ? "−" : "+"} {t(`operator.handsets.penalty.${kind}.short`)}
                      </button>
                    )),
                  )}
                </div>
              </div>
            ))}
          </div>
        </fieldset>
        {judgesFor(board).map((judge) => (
          <fieldset key={judge} className="op-handset" disabled={commands.busy}>
            <legend>{t("operator.handsets.judge", { judge })}</legend>
            <div className="op-handset-sides">
              {SIDES.map((side) => (
                <div className="op-handset-side" data-side={side} key={side}>
                  <div className="op-handset-side-label">{t(`operator.handsets.side.${side}`)}</div>
                  <div className="op-handset-keys">
                    {[false, true].flatMap((cancel) =>
                      JUDGE_KEYS.map((key, index) => {
                        const value = index + 1;
                        const label = tul ? (cancel ? "tulCancel" : "tul") : cancel ? "pointsCancel" : "points";
                        const sign = tul ? (cancel ? "↶" : "") : cancel ? "−" : "+";
                        return (
                          <button
                            key={`${key}-${cancel}`}
                            type="button"
                            className={cancel ? "op-key-cancel" : `op-key-${side.toLowerCase()}`}
                            aria-label={t(`operator.handsets.${label}`, {
                              side: t(`operator.handsets.side.${side}`),
                              value,
                            })}
                            {...bindPress(`j-${judge}-${side}-${key}-${cancel}`, { Judge: { judge, button: judgeButton(side, value, key, tul, cancel) } })}
                          >
                            {sign}{value}
                          </button>
                        );
                      }),
                    )}
                  </div>
                </div>
              ))}
            </div>
          </fieldset>
        ))}
      </section>
    </details>
  );
}
