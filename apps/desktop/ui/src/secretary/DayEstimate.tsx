import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { pushSecretaryEtaWebhook, type SecretaryDayPlan, type SecretaryInput, type SecretarySummary } from "../api";
import { buildVkEtaPayload, computeLiveMatSchedule, formatClockMinutes, tournamentDay } from "./liveEta";
import { defaultTulOverheadSeconds, estimateDivisionTime, tulTimings, tulTimeVariation, type TimeEstimate } from "./tulTiming";

const VK_WEBHOOK_STORAGE = "champtkd.vkEtaWebhookUrl";
const VK_AUTO_PUSH_STORAGE = "champtkd.vkEtaAutoPush";

export const defaultDayPlan: SecretaryDayPlan = {
  start: "10:00", end: "17:00", minutesPerBout: 5, minutesPerTul: 4, openingMinutes: 0, breakMinutes: 30,
  tulOverheadSeconds: defaultTulOverheadSeconds,
};

type NumericKey = "openingMinutes" | "breakMinutes" | "minutesPerBout" | "minutesPerTul" | "tulOverheadSeconds";

function minutesOf(time: string): number {
  const [hours, minutes] = time.split(":").map(Number);
  return 60 * hours + minutes;
}

export function DayEstimate({ tournamentName = "", divisions, assignments, codes, plan, onChange, busy, live, stale, planDirty, date, explicitOrder }: {
  explicitOrder?: boolean;
  live?: boolean;
  stale?: boolean;
  planDirty?: boolean;
  date?: SecretaryInput["date"];
  tournamentName?: string;
  divisions: SecretarySummary["divisions"];
  assignments: SecretaryInput["matByDivision"];
  codes?: SecretaryInput["categoryCodes"];
  plan: SecretaryDayPlan;
  onChange: (plan: SecretaryDayPlan) => void;
  busy: boolean;
}) {
  const { t } = useTranslation();
  const [webhookUrl, setWebhookUrl] = useState(() => {
    try {
      return localStorage.getItem(VK_WEBHOOK_STORAGE) ?? "";
    } catch {
      return "";
    }
  });
  const [autoPush, setAutoPush] = useState(() => {
    try {
      return localStorage.getItem(VK_AUTO_PUSH_STORAGE) === "1";
    } catch {
      return false;
    }
  });
  const [vkStatus, setVkStatus] = useState<string | null>(null);
  const [vkSending, setVkSending] = useState(false);
  const pushRef = useRef<() => Promise<void>>(() => Promise.resolve());
  const [draftNumbers, setDraftNumbers] = useState<Partial<Record<NumericKey, string>>>({});
  const needsSave = !live || planDirty;
  const exportBlocked = busy || needsSave || stale || Object.keys(draftNumbers).length > 0;

  const clearDraft = (key: NumericKey) => {
    setDraftNumbers((prev) => {
      if (!(key in prev)) return prev;
      const next = { ...prev };
      delete next[key];
      return next;
    });
  };
  const updateNumberField = (key: NumericKey, raw: string) => {
    const parsed = Number(raw);
    if (raw === "" || !Number.isInteger(parsed) || parsed < 0 || parsed > 65535) {
      setDraftNumbers((prev) => ({ ...prev, [key]: raw }));
      return;
    }
    clearDraft(key);
    onChange({ ...plan, [key]: parsed });
  };

  const byDayMat = new Map<string, { day: number; mat: number } & TimeEstimate>();
  for (const division of divisions) {
    const mat = assignments?.[division.id] ?? division.mat;
    if (mat === 0) continue;
    const code = codes?.[division.id] ?? division.code ?? "";
    const day = /^[1-9]\d{4}$/.test(code) ? Number(code[0]) : 1;
    const estimate = estimateDivisionTime(division, plan);
    const key = `${day}:${mat}`;
    const previous = byDayMat.get(key);
    byDayMat.set(key, { day, mat, seconds: (previous?.seconds ?? 0) + estimate.seconds,
      variation: (previous?.variation ?? 0) + estimate.variation });
  }
  const mats = [...byDayMat.values()].sort((a, b) => a.day - b.day || a.mat - b.mat);
  const multipleDays = mats.some((row) => row.day !== 1);
  const busiest = mats.reduce((max, row) => row.seconds > max.seconds ? row : max,
    mats[0] ?? { day: 1, mat: 1, seconds: 0, variation: 0 });
  const workStart = minutesOf(plan.start) + plan.breakMinutes + plan.openingMinutes;
  const available = minutesOf(plan.end) - workStart;
  const required = Math.ceil(busiest.seconds / 60);
  const risk = mats.some(({ seconds, variation }) => seconds + variation > available * 60);
  const overhead = plan.tulOverheadSeconds ?? defaultTulOverheadSeconds;
  const validBreak = !plan.breakStart || !plan.breakMinutes || (
    minutesOf(plan.breakStart) >= minutesOf(plan.start) + plan.openingMinutes
    && minutesOf(plan.breakStart) + plan.breakMinutes <= minutesOf(plan.end));
  const valid = validBreak && minutesOf(plan.start) < minutesOf(plan.end)
    && Number.isInteger(plan.breakMinutes) && plan.breakMinutes >= 0
    && Number.isInteger(plan.openingMinutes) && plan.openingMinutes >= 0
    && Number.isInteger(plan.minutesPerBout) && Number.isInteger(plan.minutesPerTul)
    && plan.minutesPerBout > 0 && plan.minutesPerTul > 0 && Number.isInteger(overhead)
    && overhead >= 0 && overhead <= 3600 && available >= 0;

  const today = tournamentDay(date);
  const liveSchedule = valid ? computeLiveMatSchedule(divisions, assignments, codes, plan, undefined, today, explicitOrder) : [];
  const clockAt = (minutes: number): string => {
    const formatted = formatClockMinutes(minutes);
    const extraDays = Math.floor(minutes / 1440);
    return extraDays > 0 ? `${formatted} ${t("secretary.day.nextDay", { count: extraDays })}` : formatted;
  };
  const plannedFinish = (work: number) => {
    const beforeBreak = minutesOf(plan.start) + plan.openingMinutes + work;
    return clockAt(plan.breakStart && beforeBreak <= minutesOf(plan.breakStart) ? beforeBreak : workStart + work);
  };

  const copyVkJson = async () => {
    if (exportBlocked) return;
    const payload = buildVkEtaPayload(tournamentName, liveSchedule);
    try {
      await navigator.clipboard.writeText(JSON.stringify(payload, null, 2));
      setVkStatus(t("secretary.eta.copied"));
    } catch {
      setVkStatus(t("secretary.eta.sendFailed"));
    }
  };

  const downloadVkJson = () => {
    if (exportBlocked) return;
    const payload = buildVkEtaPayload(tournamentName, liveSchedule);
    const blob = new Blob([JSON.stringify(payload, null, 2)], { type: "application/json" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = "champtkd-eta.json";
    a.click();
    URL.revokeObjectURL(url);
  };

  const pushVkWebhook = async () => {
    const target = webhookUrl.trim();
    if (!target || exportBlocked || vkSending) return;
    setVkSending(true);
    setVkStatus(null);
    try {
      localStorage.setItem(VK_WEBHOOK_STORAGE, target);
    } catch {
      // ignore storage errors
    }
    try {
      const payload = buildVkEtaPayload(tournamentName, liveSchedule);
      await pushSecretaryEtaWebhook(target, JSON.stringify(payload));
      const now = new Date();
      const time = `${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`;
      setVkStatus(t("secretary.eta.sentOk", { time }));
    } catch {
      setVkStatus(t("secretary.eta.sendFailed"));
    } finally {
      setVkSending(false);
    }
  };
  useEffect(() => {
    pushRef.current = pushVkWebhook;
  });
  useEffect(() => {
    if (!live || !autoPush || exportBlocked || !webhookUrl.trim()) return;
    const timer = setInterval(() => {
      void pushRef.current();
    }, 60_000);
    return () => clearInterval(timer);
  }, [live, autoPush, exportBlocked, webhookUrl]);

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
            <input type="number" min={min} max={65535} step={1} disabled={busy}
              value={draftNumbers[key] ?? plan[key]}
              onChange={(e) => updateNumberField(key, e.target.value)}
              onBlur={() => clearDraft(key)} />
          </label>
        ))}
        <label>{t("secretary.day.tulOverhead")}
          <input type="number" min={0} max={3600} step={1} disabled={busy}
            value={draftNumbers.tulOverheadSeconds ?? overhead}
            onChange={(e) => updateNumberField("tulOverheadSeconds", e.target.value)}
            onBlur={() => clearDraft("tulOverheadSeconds")} />
        </label>
        <label>{t("secretary.eta.breakStart")}
          <input type="time" disabled={busy || !plan.breakMinutes} value={plan.breakStart ?? ""}
            onChange={(e) => onChange({ ...plan, breakStart: e.target.value || undefined })} />
        </label>
      </div>
      {plan.breakMinutes > 0 && !plan.breakStart && <p className="secretary-muted">{t("secretary.eta.noBreakStart")}</p>}
      {!validBreak && <p role="alert">{t("secretary.eta.invalidBreak")}</p>}
      {divisions.some(d => d.sparringSeconds?.length) &&
        <p className="secretary-muted">{t("secretary.day.stagedSparring")}</p>}
      <div className="secretary-day-result" aria-live="polite">
        {divisions.some((division) => (assignments?.[division.id] ?? division.mat) === 0) && <p role="alert">{t("operator.assignment.unassignedPlan")}</p>}
        {valid ? (
          <>
            <p><strong>{t(required > available ? "secretary.day.over" : risk ? "secretary.day.risk" : "secretary.day.fits")}</strong>{" "}
              {t(multipleDays ? "secretary.day.busiestDay" : "secretary.day.busiest", { day: busiest.day, mat: busiest.mat, required, available })}
            </p>
            {multipleDays && <p>{t("secretary.day.sameHours")}</p>}
            <ul>{mats.map(({ day, mat, seconds, variation }) => (
              <li key={`${day}:${mat}`}>
                {t(multipleDays ? "secretary.day.dayMatTime" : "secretary.day.matTime", { day, mat, minutes: Math.ceil(seconds / 60) })}
                {variation > 0 && (seconds < 300
                  ? ` ${t("secretary.day.rangeSeconds", { min: Math.floor(seconds - variation), max: Math.ceil(seconds + variation) })}`
                  : ` ${t("secretary.day.range", {
                    min: Math.floor((seconds - variation) / 60), max: Math.ceil((seconds + variation) / 60),
                  })}`)}
                {variation > 0 && ` · ${t("secretary.day.finish", {
                  from: plannedFinish(Math.floor((seconds - variation) / 60)),
                  to: plannedFinish(Math.ceil((seconds + variation) / 60)),
                })}`}
              </li>
            ))}</ul>
          </>
        ) : <p>{t("secretary.day.invalid")}</p>}
      </div>

      {valid && liveSchedule.length > 0 && (
        <details open>
          <summary>{t("secretary.eta.title")}</summary>
          <label className="secretary-pace-switch">
            <input type="checkbox" disabled={busy} checked={plan.adjustPace !== false}
              onChange={(e) => onChange({ ...plan, adjustPace: e.target.checked })} />
            {t("secretary.eta.adjust")}
          </label>
          {live && (stale ? <p role="alert">{t("secretary.eta.stale")}</p> : <p>{t("secretary.eta.poll")}</p>)}
          <p className="secretary-muted">{t("secretary.eta.hint")}</p>
          <details>
          <summary>{t("secretary.eta.export")}</summary>
          {needsSave && <p role="status">{t("secretary.eta.saveFirst")}</p>}
          <div className="secretary-actions">
            <button type="button" className="secretary-button" disabled={exportBlocked} onClick={() => void copyVkJson()}>
              {t("secretary.eta.copyJson")}
            </button>
            <button type="button" className="secretary-button" disabled={exportBlocked} onClick={downloadVkJson}>
              {t("secretary.eta.downloadJson")}
            </button>
          </div>
          <div className="secretary-actions">
            <label>
              {t("secretary.eta.webhookLabel")}{" "}
              <input
                type="url"
                value={webhookUrl}
                disabled={busy || vkSending}
                placeholder={t("secretary.eta.webhookPlaceholder")}
                onChange={(e) => setWebhookUrl(e.target.value)}
              />
            </label>
            <button
              type="button"
              className="secretary-button secretary-primary"
              disabled={exportBlocked || vkSending || !webhookUrl.trim()}
              onClick={() => void pushVkWebhook()}
            >
              {t(vkSending ? "secretary.eta.sending" : "secretary.eta.sendWebhook")}
            </button>
          </div>
          {live && (
            <label className="secretary-pace-switch">
              <input
                type="checkbox"
                checked={autoPush}
                disabled={busy || !webhookUrl.trim()}
                onChange={(e) => {
                  const next = e.target.checked;
                  setAutoPush(next);
                  try {
                    localStorage.setItem(VK_AUTO_PUSH_STORAGE, next ? "1" : "0");
                  } catch {
                    // ignore storage errors
                  }
                }}
              />
              {t("secretary.eta.autoPush")}
            </label>
          )}
          {!exportBlocked && vkStatus && <p role="status">{vkStatus}</p>}
          </details>
          {liveSchedule.map((matSummary) => {
            const showPace = matSummary.day === today && plan.adjustPace !== false;
            const showIdle = matSummary.idleMinutes >= 10;
            const showOverrun = matSummary.overrunMinutes > 0;
            const headerKey = matSummary.finished
              ? (multipleDays ? "secretary.eta.done" : "secretary.eta.doneMat")
              : (multipleDays ? "secretary.eta.matDayHeader" : "secretary.eta.matHeader");
            return (
            <div key={`${matSummary.day}:${matSummary.mat}`}>
              <p>
                <strong id={`pace-${matSummary.day}-${matSummary.mat}`}>
                  {t(headerKey, {
                    day: matSummary.day,
                    mat: matSummary.mat,
                    minutes: matSummary.remainingMinutes,
                    finish: matSummary.etaFinish,
                  })}
                </strong>{" "}
                {!matSummary.finished && liveSchedule.some((m) => m.day === matSummary.day && m.mat !== matSummary.mat) && (
                  <span className="secretary-muted">
                    ({matSummary.deltaFromFastestMin > 0
                      ? t("secretary.eta.behind", { minutes: matSummary.deltaFromFastestMin })
                      : t("secretary.eta.fastest")})
                  </span>
                )}
              </p>
              {!matSummary.finished && (showPace || showIdle || showOverrun) && <p className="secretary-pace">
                {showPace && (
                  matSummary.paceSamples < 3 ? t("secretary.eta.waitingPace", { samples: matSummary.paceSamples })
                    : t(matSummary.paceFactor > 1 ? "secretary.eta.slower" : matSummary.paceFactor < 1 ? "secretary.eta.faster" : "secretary.eta.onPace", {
                      percent: Math.round(Math.abs(matSummary.paceFactor - 1) * 100), samples: matSummary.paceSamples,
                    }))}
                {showIdle && <span>{t("secretary.eta.idle", { minutes: matSummary.idleMinutes })}</span>}
                {showOverrun && <strong>{t("secretary.eta.overrun", { minutes: matSummary.overrunMinutes })}</strong>}
              </p>}
              <div className="secretary-table-wrap secretary-pace-table" role="region" tabIndex={0}
                aria-labelledby={`pace-${matSummary.day}-${matSummary.mat}`}>
                <table className="secretary-table">
                  <thead>
                    <tr>
                      <th scope="col">{t("secretary.eta.category")}</th>
                      <th scope="col">{t("secretary.eta.progress")}</th>
                      <th scope="col">{t("secretary.eta.status")}</th>
                      <th scope="col">{t("secretary.eta.start")}</th>
                      <th scope="col">{t("secretary.eta.duration")}</th>
                    </tr>
                  </thead>
                  <tbody>
                    {matSummary.categories.map((cat) => (
                      <tr key={cat.id}>
                        <th scope="row">{cat.code ? `${cat.code} · ${cat.name}` : cat.name}</th>
                        <td>{cat.playedBouts}/{cat.totalBouts}</td>
                        <td>
                          {cat.status === "finished"
                            ? t("secretary.eta.statusFinished")
                            : cat.status === "running"
                              ? t("secretary.eta.statusRunning")
                              : cat.day !== today ? t("secretary.eta.planned") : t("secretary.eta.statusUpcoming", { minutes: cat.etaMinutesFromNow })}
                        </td>
                        <td>{cat.status === "finished" ? "—" : cat.etaStart}</td>
                        <td>
                          {cat.status === "finished"
                            ? "—"
                            : t("secretary.eta.minutesShort", { minutes: cat.remainingMinutes })}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            </div>
            );
          })}
        </details>
      )}

      <details>
        <summary>{t("secretary.day.tulTiming")}</summary>
        <p>{t("secretary.day.tulTimingHelp", { percent: tulTimeVariation * 100 })}</p>
        <table className="secretary-table">
          <thead><tr>
            <th scope="col">{t("secretary.boutFormats.tul")}</th>
            <th scope="col">{t("secretary.day.executionSeconds")}</th>
            <th scope="col">{t("secretary.day.executionRange")}</th>
          </tr></thead>
          <tbody>{tulTimings.map(({ name, seconds }) => (
            <tr key={name}>
              <th scope="row">{name}</th><td>{seconds}</td>
              <td>{Math.floor(seconds - seconds * tulTimeVariation)}–{Math.ceil(seconds + seconds * tulTimeVariation)}</td>
            </tr>
          ))}</tbody>
        </table>
      </details>
    </section>
  );
}
