import { useTranslation } from "react-i18next";
import type { SecretaryDayPlan, SecretaryInput, SecretarySummary } from "../api";

export const defaultDayPlan: SecretaryDayPlan = {
  start: "10:00", end: "17:00", minutesPerBout: 5, minutesPerTul: 4, openingMinutes: 0, breakMinutes: 30,
};

function minutesOf(time: string): number {
  const [hours, minutes] = time.split(":").map(Number);
  return 60 * hours + minutes;
}

export function DayEstimate({ divisions, assignments, codes, plan, onChange, busy }: {
  divisions: SecretarySummary["divisions"];
  assignments: SecretaryInput["matByDivision"];
  codes?: SecretaryInput["categoryCodes"];
  plan: SecretaryDayPlan;
  onChange: (plan: SecretaryDayPlan) => void;
  busy: boolean;
}) {
  const { t } = useTranslation();
  const byDayMat = new Map<string, { day: number; mat: number; minutes: number }>();
  for (const division of divisions) {
    const mat = assignments?.[division.id] ?? division.mat;
    const code = codes?.[division.id] ?? division.code ?? "";
    const day = /^[1-9]\d{4}$/.test(code) ? Number(code[0]) : 1;
    const duration = division.discipline === "tul" ? plan.minutesPerTul : plan.minutesPerBout;
    const count = division.discipline === "scored" ? division.performanceCount ?? 0 : division.boutCount;
    const key = `${day}:${mat}`;
    byDayMat.set(key, { day, mat, minutes: (byDayMat.get(key)?.minutes ?? 0) + count * duration });
  }
  const mats = [...byDayMat.values()].sort((a, b) => a.day - b.day || a.mat - b.mat);
  const multipleDays = mats.some((row) => row.day !== 1);
  const busiest = mats.reduce((max, row) => row.minutes > max.minutes ? row : max, mats[0] ?? { day: 1, mat: 1, minutes: 0 });
  const available = minutesOf(plan.end) - minutesOf(plan.start) - plan.breakMinutes - plan.openingMinutes;
  const required = busiest.minutes;
  const valid = plan.minutesPerBout > 0 && plan.minutesPerTul > 0 && available >= 0;

  const numberFields = [
    ["opening", "openingMinutes", 0], ["break", "breakMinutes", 0],
    ["bout", "minutesPerBout", 1], ["tul", "minutesPerTul", 1],
  ] as const;

  return (
    <section className="secretary-day" aria-labelledby="secretary-day-heading">
      <h3 id="secretary-day-heading">{t("secretary.day.title")}</h3>
      <div className="secretary-day-fields">
        <label>{t("secretary.day.start")}<input type="time" disabled={busy} value={plan.start} onChange={(e) => onChange({ ...plan, start: e.target.value })} /></label>
        <label>{t("secretary.day.end")}<input type="time" disabled={busy} value={plan.end} onChange={(e) => onChange({ ...plan, end: e.target.value })} /></label>
        {numberFields.map(([label, key, min]) => (
          <label key={key}>{t(`secretary.day.${label}`)}
            <input type="number" min={min} step={1} disabled={busy} value={plan[key]} onChange={(e) => onChange({
              ...plan, [key]: Number(e.target.value),
            })} />
          </label>
        ))}
      </div>
      <div className="secretary-day-result" aria-live="polite">
        {valid ? (
          <>
            <p><strong>{t(required <= available ? "secretary.day.fits" : "secretary.day.over")}</strong>{" "}
              {t(multipleDays ? "secretary.day.busiestDay" : "secretary.day.busiest", { day: busiest.day, mat: busiest.mat, required, available })}
            </p>
            {multipleDays && <p>{t("secretary.day.sameHours")}</p>}
            <ul>{mats.map(({ day, mat, minutes }) => (
              <li key={`${day}:${mat}`}>{t(multipleDays ? "secretary.day.dayMatTime" : "secretary.day.matTime", { day, mat, minutes })}</li>
            ))}</ul>
          </>
        ) : <p>{t("secretary.day.invalid")}</p>}
      </div>
    </section>
  );
}
