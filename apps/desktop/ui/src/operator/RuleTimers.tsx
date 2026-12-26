import { useScopedGesture } from "../lib/useScopedGesture";
import { useTranslation } from "react-i18next";
import type { RuleTimerKind, RuleTimersView, Side } from "../lib/view";

/**
 * `RULE_EQUIPMENT_SECONDS` of champ-bout's setup.rs: the mat gives the seconds left, and the
 * equipment timer is shown counting up from its start, as the design has it.
 */
const EQUIPMENT_SECONDS = 180;

function minutes(seconds: number): string {
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}

/**
 * The doctor's and the equipment timers, per athlete, red on the left as the operator sits. They
 * are the operator's alone: the hall's board only shows a pause. The doctor has 3 minutes per athlete
 * in a bout, and goes on from what is left; one timer runs at a time.
 */
export function RuleTimers({
  timers,
  onStart,
  onPause,
  onStop,
  disabled,
}: {
  timers: RuleTimersView;
  onStart: (kind: RuleTimerKind, side: Side) => void;
  onPause: (paused: boolean) => void;
  onStop: () => void;
  disabled: boolean;
}) {
  const { t } = useTranslation();
  const bind = useScopedGesture();
  const { active, medicalLeft } = timers;
  const row = (side: Side, kind: "Medical" | "Equipment") => {
    const on = active?.kind === kind && active.side === side;
    const left = side === "Red" ? medicalLeft.red : medicalLeft.blue;
    let label: string;
    let value: string;
    if (kind === "Medical") {
      label = on ? t("operator.bout.timers.medicalOn") : t("operator.bout.timers.medical");
      value = on
        ? minutes(active.seconds)
        : left > 0
          ? t("operator.bout.timers.left", { time: minutes(left) })
          : t("operator.bout.timers.out");
    } else {
      label = on ? t("operator.bout.timers.equipmentOn") : t("operator.bout.timers.equipment");
      value = on ? minutes(Math.max(EQUIPMENT_SECONDS - active.seconds, 0)) : "";
    }
    if (on && active.paused) {
      label = t(kind === "Medical" ? "operator.bout.timers.medicalPaused" : "operator.bout.timers.equipmentPaused");
    }
    const off = disabled || (active !== null && !on) || (kind === "Medical" && left === 0);
    return (
      <button
        type="button"
        className={`op-timer${on ? " op-timer-on" : ""}`}
        disabled={off}
        aria-pressed={on}
        aria-label={[t("monitor." + side), label, value, on && t(active.paused ? "operator.bout.timers.resume" : "operator.bout.timers.pause")].filter(Boolean).join(" ")}
        {...bind(side + kind, () => on ? onPause(!active.paused) : onStart(kind, side), true)}
      >
        <span>{label}</span>
        <span className="op-timer-value">{value}</span>
        {on && <span>{t(active.paused ? "operator.bout.timers.resume" : "operator.bout.timers.pause")}</span>}
      </button>
    );
  };
  return (
    <div className="op-timers" aria-label={t("operator.bout.timers.title")}>
      {(["Red", "Blue"] as const).map((side) => (
        <div key={side} className={`op-timer-side op-timer-side-${side}`} data-testid="timer-side" data-side={side}>
          <span className="op-timer-corner">{t("monitor." + side)}</span>
          {row(side, "Medical")}
          {row(side, "Equipment")}
        </div>
      ))}
      {active && (
        <button type="button" className="op-button op-timer-stop" disabled={disabled} {...bind("stop", onStop, true)}>
          {t("operator.bout.timers.stop")}
        </button>
      )}
    </div>
  );
}
