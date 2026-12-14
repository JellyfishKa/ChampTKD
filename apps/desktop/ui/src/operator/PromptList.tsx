import type { TFunction } from "i18next";
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { Hint, Prompt, PromptId, PromptView, Side, SetupDifference, Votes } from "../lib/view";
import { roman } from "./Bracket";
import { clockText } from "./Banner";

export type Names = Record<Side, string>;

/** The prompts whose winner the operator enters: the chair's word, or a winner the rules held. */
export function asksForWinner(prompt: Prompt): boolean {
  return "DisqualifyNow" in prompt || "TraditionalWinnerHeld" in prompt;
}

const tenths = (n: number) => (n / 10).toFixed(1);

function votes(v: Votes, t: TFunction): string {
  return t(v.draw > 0 ? "operator.bout.prompt.votesDraw" : "operator.bout.prompt.votes", { ...v });
}

const leader = (v: { red: number; blue: number }): Side | null => (v.red > v.blue ? "Red" : v.blue > v.red ? "Blue" : null);

function promptWords(prompt: Prompt, names: Names | null, t: TFunction): { title: string; text: string } {
  const name = (side: Side) => names?.[side] ?? t(`operator.bout.timers.${side}`);
  if ("DisqualifyNow" in prompt) {
    const { side, remarks, warnings } = prompt.DisqualifyNow;
    const penalty =
      warnings >= 3 ? t("operator.bout.prompt.threeWarnings") : t("operator.bout.prompt.penalties", { warnings, remarks });
    return { title: t("operator.bout.prompt.chair", { name: name(side), penalty }), text: t("operator.bout.prompt.chairText") };
  }
  if ("ResultDiffersFromDevice" in prompt) {
    const { device, computed } = prompt.ResultDiffersFromDevice;
    const same = leader(device) === leader(computed);
    return {
      title: t("operator.bout.prompt.differs"),
      text: t("operator.bout.prompt.differsText", {
        device: votes(device, t),
        computed: votes(computed, t),
        winner: same ? t("operator.bout.prompt.sameWinner") : t("operator.bout.prompt.otherWinner"),
      }),
    };
  }
  if ("TrueScoreBelowZero" in prompt) {
    const { side, judge, true_points } = prompt.TrueScoreBelowZero;
    return {
      title: t("operator.bout.prompt.belowZero", { judge: roman(judge), name: name(side) }),
      text: t("operator.bout.prompt.belowZeroText", { points: true_points }),
    };
  }
  if ("TeamTallyDiffersFromDevice" in prompt) {
    const { device, computed } = prompt.TeamTallyDiffersFromDevice;
    return {
      title: t("operator.bout.prompt.tally"),
      text: t("operator.bout.prompt.tallyText", {
        device: t("operator.bout.prompt.tallyLine", { ...device }),
        computed: t("operator.bout.prompt.tallyLine", { ...computed }),
      }),
    };
  }
  if ("TulTotalDiffersFromDevice" in prompt) {
    // A judge's sum of a tul for one side.
    const { side, judge, device, computed } = prompt.TulTotalDiffersFromDevice;
    return {
      title: t("operator.bout.prompt.tulTotal", { judge: roman(judge), name: name(side) }),
      text: t("operator.bout.prompt.tulTotalText", { device: tenths(device), computed: tenths(computed) }),
    };
  }
  return {
    title: t("operator.bout.prompt.held"),
    text: t("operator.bout.prompt.heldText", { name: name(prompt.TraditionalWinnerHeld.winner) }),
  };
}

function differenceLine(d: SetupDifference, t: TFunction): string {
  if ("Mode" in d) {
    return t("operator.bout.hint.mode", {
      shown: t(`operator.bout.mode.${d.Mode.shown}`),
      expected: d.Mode.expected_code,
    });
  }
  if ("RoundTime" in d) {
    return t("operator.bout.hint.roundTime", {
      shown: clockText(d.RoundTime.shown),
      expected: clockText(d.RoundTime.expected),
    });
  }
  return t("operator.bout.hint.rounds", d.Rounds);
}

function Card({
  title,
  text,
  lines,
  children,
}: {
  title: string;
  text?: string;
  lines?: string[];
  children?: ReactNode;
}) {
  return (
    <div className="op-prompt" data-testid="prompt">
      <div className="op-prompt-title">{title}</div>
      {text && <div className="op-prompt-text">{text}</div>}
      {lines?.map((line) => (
        <div key={line} className="op-prompt-text">
          {line}
        </div>
      ))}
      {children}
    </div>
  );
}

/**
 * The rules layer's prompts and the mat's hints, above the main button. A prompt decides nothing:
 * it says what the program saw, and the operator decides. The chair's decision on penalties, and
 * a traditional winner the rules held back, are entered here as a choice of the winner, red first.
 */
export function PromptList({
  prompts,
  hints,
  names,
  chosen,
  onChoose,
  onDismiss,
  onSetTime,
  onRetrySetup,
  busy,
}: {
  prompts: PromptView[];
  hints: Hint[];
  names: Names | null;
  chosen: { prompt: PromptId; winner: Side } | null;
  onChoose: (prompt: PromptId, winner: Side) => void;
  onDismiss: (prompt: PromptId) => void;
  onSetTime: () => void;
  onRetrySetup: (attempt: number) => void;
  busy: boolean;
}) {
  const { t } = useTranslation();
  if (prompts.length === 0 && hints.length === 0) return null;
  return (
    <div className="op-prompts">
      {hints.map((hint, i) => {
        if (hint === "StaleBoard") {
          return <Card key={i} title={t("operator.bout.hint.staleBoard")} text={t("operator.bout.hint.staleBoardText")} />;
        }
        if ("PhoneDisconnected" in hint) {
          return (
            <div key={`phone-${hint.PhoneDisconnected.judge}`} role="alert">
              <Card title={t("phones.disconnected", { judge: hint.PhoneDisconnected.judge })} />
            </div>
          );
        }
        if ("PanelSetup" in hint) {
          const { status, retry, category } = hint.PanelSetup;
          return (
            <div key="panel-setup" role="status">
              <Card title={t(`operator.bout.hint.panel.${status}`)}
                text={category && t("operator.bout.hint.panelCategory", {
                  full: String(category.full).padStart(5, "0"),
                  local: String(category.local).padStart(2, "0"),
                })}>
                {retry !== null && (
                  <div className="op-prompt-choices">
                    <button type="button" className="op-choice" disabled={busy} onClick={() => onRetrySetup(retry)}>
                      {t("operator.bout.hint.retryPanel")}
                    </button>
                  </div>
                )}
              </Card>
            </div>
          );
        }
        if ("SetupNotSent" in hint) {
          const busyBox = hint.SetupNotSent === "BoutInProgress";
          return (
            <Card
              key={i}
              title={t("operator.bout.hint.setupNotSent")}
              text={busyBox ? t("operator.bout.hint.setupNotSentBusy") : t("operator.bout.hint.setupNotSentText")}
            />
          );
        }
        if ("SetUpTheBox" in hint) {
          return (
            <Card
              key={i}
              title={t("operator.bout.hint.setUpTheBox")}
              lines={hint.SetUpTheBox.map((d) => differenceLine(d, t))}
            />
          );
        }
        return (
          <Card
            key={i}
            title={t("operator.bout.hint.setTheTime")}
            text={t("operator.bout.hint.setTheTimeText", { from: clockText(hint.SetTheTime.from) })}
          >
            <div className="op-prompt-choices">
              <button type="button" className="op-choice" onClick={onSetTime} disabled={busy}>
                {t("operator.bout.hint.setTheTimeButton")}
              </button>
            </div>
          </Card>
        );
      })}
      {prompts.map(({ id, prompt }) => {
        const words = promptWords(prompt, names, t);
        return (
          <Card key={id} title={words.title} text={words.text}>
            <div className="op-prompt-choices">
              {asksForWinner(prompt) ? (
                names &&
                (["Red", "Blue"] as const).map((side) => {
                  const on = chosen?.prompt === id && chosen.winner === side;
                  return (
                    <button
                      key={side}
                      type="button"
                      className={`op-choice op-choice-${side}${on ? " op-choice-on" : ""}`}
                      disabled={busy}
                      aria-pressed={on}
                      onClick={() => onChoose(id, side)}
                    >
                      {names[side]}
                    </button>
                  );
                })
              ) : (
                <button type="button" className="op-choice" onClick={() => onDismiss(id)} disabled={busy}>
                  {t("operator.bout.prompt.dismiss")}
                </button>
              )}
            </div>
          </Card>
        );
      })}
    </div>
  );
}
