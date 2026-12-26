import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  clearPhoneAttendance,
  getCurrentWifiSsid,
  getPhoneServerStatus,
  getPhoneWifiQr,
  kickPhoneRole,
  regeneratePhonePin,
  setPhoneServerOptions,
  startPhoneServer,
  stopPhoneServer,
  type PhoneRole,
  type PhoneServerStatus,
} from "../api";
import type { DeviceKind, JudgeId, JudgeSource, JudgeSourceChange } from "../lib/view";
import "./phone-remotes.css";

const JUDGES: JudgeId[] = [1, 2, 3, 4, 5];

export function PhoneRemotesPanel({
  deviceKind,
  hybridJudges,
  sourceChanges = [],
  onConfirmSource,
  onSetJudgeSource,
  onClearHybrid,
  onSwitchToSoftware,
  switchDisabled,
}: {
  deviceKind?: DeviceKind;
  hybridJudges?: JudgeSource[];
  sourceChanges?: JudgeSourceChange[];
  onConfirmSource?: (change: JudgeSourceChange) => Promise<void> | void;
  onSetJudgeSource?: (judge: JudgeId, source: JudgeSource) => Promise<void> | void;
  onClearHybrid?: () => Promise<void> | void;
  onSwitchToSoftware?: () => Promise<void> | void;
  switchDisabled?: boolean;
}) {
  const { t } = useTranslation();
  const [status, setStatus] = useState<PhoneServerStatus | null>(null);
  const [selectedIp, setSelectedIp] = useState<string>("");
  const [wifiSsid, setWifiSsid] = useState<string>(() => {
    try { return window.localStorage.getItem("champtkd.wifiSsid") ?? ""; } catch { return ""; }
  });
  const [wifiPass, setWifiPass] = useState<string>(() => {
    try { return window.localStorage.getItem("champtkd.wifiPass") ?? ""; } catch { return ""; }
  });
  const [wifiQrSvg, setWifiQrSvg] = useState<string>("");
  const [wifiError, setWifiError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [review, setReview] = useState<JudgeSourceChange | null>(null);
  const keepScoreRef = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (review) keepScoreRef.current?.focus();
  }, [review]);
  const [confirming, setConfirming] = useState<{ action: string; pin: string; label?: string } | null>(null);
  const actionSeqRef = useRef(0);
  const inActionRef = useRef(false);

  const formatError = (err: unknown) => {
    const msg = err instanceof Error ? err.message : String(err);
    return msg === "phones.attendanceChanged" ? t("phones.attendanceChanged") : msg;
  };

  useEffect(() => {
    let active = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const poll = async () => {
      if (!inActionRef.current) {
        const seenAction = actionSeqRef.current;
        try {
          const next = await getPhoneServerStatus();
          if (active && !inActionRef.current && seenAction === actionSeqRef.current) {
            setStatus(next);
          }
        } catch {
          // Keep existing status on transient poll errors.
        }
      }
      if (active) {
        timer = setTimeout(() => void poll(), 1500);
      }
    };
    void poll();
    return () => {
      active = false;
      if (timer !== undefined) clearTimeout(timer);
    };
  }, []);

  useEffect(() => {
    if (wifiSsid.trim()) return;
    let active = true;
    void (async () => {
      try {
        const detected = await getCurrentWifiSsid();
        if (active && detected) setWifiSsid(detected);
      } catch {
        // Optional helper; manual SSID entry always works.
      }
    })();
    return () => { active = false; };
  }, []);

  async function buildWifiQr() {
    const ssid = wifiSsid.trim();
    if (!ssid) return;
    setWifiError(null);
    try {
      try {
        window.localStorage.setItem("champtkd.wifiSsid", ssid);
        window.localStorage.setItem("champtkd.wifiPass", wifiPass);
      } catch {
        // Ignore storage restrictions.
      }
      setWifiQrSvg(await getPhoneWifiQr(ssid, wifiPass));
    } catch (err) {
      setWifiError(formatError(err));
    }
  }

  const runAction = async (work: () => Promise<PhoneServerStatus | null>) => {
    const myAction = ++actionSeqRef.current;
    inActionRef.current = true;
    setBusy(true);
    setError(null);
    setConfirming(null);
    try {
      const next = await work();
      if (myAction === actionSeqRef.current) setStatus(next);
    } catch (err) {
      setError(formatError(err));
    } finally {
      if (myAction === actionSeqRef.current) inActionRef.current = false;
      setBusy(false);
    }
  };

  const runCallback = async (work: () => Promise<void> | void) => {
    setBusy(true);
    setError(null);
    setConfirming(null);
    try {
      await work();
    } catch (err) {
      setError(formatError(err));
    } finally {
      setBusy(false);
    }
  };

  const isHardware = deviceKind === "Hardware";
  const hasAnyHybrid = hybridJudges?.some((s) => s === "Phone") ?? false;
  const affected = sourceChanges.filter((change) => change.source === "Default");
  const currentReview = review && sourceChanges.some((c) =>
    c.attempt === review.attempt && c.judge === review.judge && c.source === review.source &&
    c.tul === review.tul && c.before.join() === review.before.join() && c.after.join() === review.after.join(),
  );
  const requestSource = (judge: JudgeId, source: JudgeSource) => {
    const change = sourceChanges.find((c) => c.judge === judge && c.source === source);
    if (change) {
      setConfirming(null);
      setReview(change);
      setError(null);
    } else if (onSetJudgeSource) {
      void runCallback(() => onSetJudgeSource(judge, source));
    }
  };
  const score = (values: [number, number]) =>
    values.map((value) => review?.tul ? (value / 10).toFixed(1) : String(value)).join(" / ");
  const addresses = status?.addresses ?? [];
  const primaryIp = addresses[0] ?? "";
  const activeIp = selectedIp && addresses.includes(selectedIp) ? selectedIp : primaryIp;
  const isAlternateIp = Boolean(activeIp && primaryIp && activeIp !== primaryIp);
  const displayUrl =
    status && isAlternateIp
      ? `http://${activeIp}:${status.port}/?pin=${status.pin}`
      : (status?.url ?? "");
  const showQr = Boolean(status?.qrSvg && !isAlternateIp);
  const seatFor = (role: PhoneRole) =>
    status?.seats.find((s) =>
      role.kind === "judge"
        ? s.role.kind === "judge" && s.role.judge === role.judge
        : s.role.kind === role.kind,
    );
  const activeConfirming = (() => {
    if (!confirming || !status?.running || confirming.pin !== status.pin) return null;
    const { action, label } = confirming;
    if (action === "stop" || action === "newPin") return action;
    const seat = action === "kick:timekeeper"
      ? seatFor({ kind: "timekeeper" })
      : seatFor({ kind: "judge", judge: Number(action.split(":")[2]) });
    return seat && seat.label === label ? action : null;
  })();
  if (confirming && !activeConfirming) setConfirming(null);

  return (
    <div className="ph-panel">
      <div className="ph-pin-row">
        {status?.running ? (
          activeConfirming === "stop" ? (
            <>
              <button
                type="button"
                className="ph-btn ph-btn-danger"
                disabled={busy}
                onClick={() => void runAction(async () => { await stopPhoneServer(); return null; })}
              >
                {t("phones.confirmStop")}
              </button>
              <button
                type="button"
                className="ph-btn"
                disabled={busy}
                onClick={() => setConfirming(null)}
              >
                {t("phones.cancelConfirm")}
              </button>
            </>
          ) : (
            <button
              type="button"
              className="ph-btn ph-btn-danger"
              disabled={busy}
              onClick={() => setConfirming({ action: "stop", pin: status.pin })}
            >
              {t("phones.stop")}
            </button>
          )
        ) : (
          <button
            type="button"
            className="ph-btn ph-btn-primary"
            disabled={busy}
            onClick={() => void runAction(startPhoneServer)}
          >
            {t("phones.start")}
          </button>
        )}
        {isHardware && onSwitchToSoftware && (
          <button
            type="button"
            className="ph-btn"
            disabled={busy || switchDisabled}
            onClick={() => void runCallback(onSwitchToSoftware)}
          >
            {t("operator.device.useWithoutRachok")}
          </button>
        )}
        {isHardware && hasAnyHybrid && onClearHybrid && (
          <button type="button" className="ph-btn" disabled={busy || affected.length > 0} onClick={() => void runCallback(onClearHybrid)}>
            {t("phones.clearHybrid")}
          </button>
        )}
      </div>

      {isHardware && affected.length > 0 && (
        <div className="ph-source-review">
          <span>{t("phones.scoresKept")}</span>
          <div className="ph-pin-row">
            {affected.map(({ judge }) => (
              <button type="button" className="ph-btn" key={judge} disabled={busy}
                onClick={() => requestSource(judge, "Default")}>
                {t("phones.reviewJudge", { judge })}
              </button>
            ))}
          </div>
        </div>
      )}
      {review && (
        <div className="ph-source-review">
          <div role="status">
            {currentReview ? t("phones.reviewChange", {
              judge: review.judge, before: score(review.before), after: score(review.after),
              source: t(review.source === "Phone" ? "phones.sourcePhone" : "phones.sourceRachok"),
            }) : t("operator.bout.notice.JudgeScoreChanged")}
          </div>
          <div className="ph-pin-row">
            <button type="button" ref={keepScoreRef} className="ph-btn" disabled={busy} onClick={() => setReview(null)}>
              {t("phones.keepScore")}
            </button>
            {currentReview && onConfirmSource && (
              <button type="button" className="ph-btn ph-btn-danger" disabled={busy}
                onClick={() => {
                  setReview(null);
                  void runCallback(() => onConfirmSource(review));
                }}>
                {t("phones.replaceScore")}
              </button>
            )}
          </div>
        </div>
      )}

      {error && (
        <p className="op-failed" role="alert">
          {error}
        </p>
      )}

      {!status?.running ? (
        <p className="ph-seat-meta">{t("phones.intro")}</p>
      ) : (
        <>
          <div className={`ph-hero${showQr ? "" : " ph-hero-no-qr"}`}>
            {showQr && status.qrSvg && (
              <img
                className="ph-qr"
                src={`data:image/svg+xml;utf8,${encodeURIComponent(status.qrSvg)}`}
                alt={t("phones.qrAlt")}
              />
            )}
            <div className="ph-connect-meta">
              <div className="ph-seat-title">{t(showQr ? "phones.scanHint" : "phones.manualHint")}</div>
              {addresses.length > 1 && (
                <label className="ph-ip-row">
                  <span className="ph-seat-meta">{t("phones.selectIp")}:</span>
                  <select
                    className="ph-select"
                    value={activeIp}
                    onChange={(e) => setSelectedIp(e.target.value)}
                  >
                    {addresses.map((ip) => (
                      <option key={ip} value={ip}>
                        {ip}
                      </option>
                    ))}
                  </select>
                </label>
              )}
              <div className="ph-url">{displayUrl}</div>
              {activeIp && !activeIp.startsWith("192.168.") && (
                <p className="ph-firewall-note" role="status">{t("phones.nonLanWarning", { ip: activeIp })}</p>
              )}
              <p className="ph-firewall-note">{t("phones.offlineWifiHint")}</p>
              <p className="ph-firewall-note">{t("phones.firewallHint", { port: status.port })}</p>
              <div className="ph-pin-row">
                <span className="ph-seat-meta">{t("phones.pinLabel")}:</span>
                <span className="ph-pin">{status.pin}</span>
                {activeConfirming === "newPin" ? (
                  <>
                    <button
                      type="button"
                      className="ph-btn ph-btn-danger"
                      disabled={busy}
                      onClick={() => void runAction(regeneratePhonePin)}
                    >
                      {t("phones.confirmNewPin")}
                    </button>
                    <button
                      type="button"
                      className="ph-btn"
                      disabled={busy}
                      onClick={() => setConfirming(null)}
                    >
                      {t("phones.cancelConfirm")}
                    </button>
                  </>
                ) : (
                  <button
                    type="button"
                    className="ph-btn"
                    disabled={busy}
                    onClick={() => setConfirming({ action: "newPin", pin: status.pin })}
                  >
                    {t("phones.newPin")}
                  </button>
                )}
              </div>
              <div className="ph-seat-meta">
                {t("phones.callSheetCount", { count: status.callSheetViewers })}
                {status.viewerPin && <p>{t("phones.viewerPin", {
                  url: displayUrl.split("?")[0],
                  pin: status.viewerPin,
                })}</p>}
              </div>
            </div>
          </div>

          <details className="ph-wifi-box">
            <summary>{t("phones.wifiQrTitle")}</summary>
            <div className="ph-wifi-body">
              <div className="ph-wifi-fields">
                <label>
                  {t("phones.wifiSsid")}
                  <input
                    type="text"
                    value={wifiSsid}
                    placeholder="TP-Link_..."
                    onChange={(e) => { setWifiSsid(e.target.value); setWifiQrSvg(""); }}
                  />
                </label>
                <label>
                  {t("phones.wifiPassword")}
                  <input
                    type="text"
                    value={wifiPass}
                    placeholder={t("phones.wifiPasswordPlaceholder")}
                    onChange={(e) => { setWifiPass(e.target.value); setWifiQrSvg(""); }}
                  />
                </label>
                <button
                  type="button"
                  className="ph-btn ph-btn-primary"
                  disabled={!wifiSsid.trim()}
                  onClick={() => void buildWifiQr()}
                >
                  {t("phones.wifiQrShow")}
                </button>
              </div>
              {wifiError && <p className="op-failed" role="alert">{wifiError}</p>}
              {wifiQrSvg && (
                <div className="ph-wifi-preview">
                  <img
                    className="ph-qr"
                    src={`data:image/svg+xml;utf8,${encodeURIComponent(wifiQrSvg)}`}
                    alt={t("phones.wifiQrAlt", { ssid: wifiSsid.trim() })}
                  />
                  <div className="ph-seat-meta">
                    <strong>{wifiSsid.trim()}</strong>
                    <p>{t("phones.wifiQrStepHint")}</p>
                  </div>
                </div>
              )}
            </div>
          </details>

          <div className="ph-toggles">
            <label className="ph-toggle">
              <input
                type="checkbox"
                checked={status.autoHybrid}
                disabled={busy}
                onChange={(e) =>
                  void runAction(() => setPhoneServerOptions({ autoHybrid: e.target.checked }))
                }
              />
              <span>{t("phones.autoHybrid")}</span>
            </label>
            <label className="ph-toggle">
              <input
                type="checkbox"
                checked={status.allowTimekeeper}
                disabled={busy}
                onChange={(e) =>
                  void runAction(() => setPhoneServerOptions({ allowTimekeeper: e.target.checked }))
                }
              />
              <span>{t("phones.allowTimekeeper")}</span>
            </label>
            <label className="ph-toggle">
              <input
                type="checkbox"
                checked={status.locked}
                disabled={busy}
                onChange={(e) =>
                  void runAction(() => setPhoneServerOptions({ locked: e.target.checked }))
                }
              />
              <span>{t("phones.lockNew")}</span>
            </label>
          </div>

          <div className="ph-seats">
            {JUDGES.map((judge) => {
              const role: PhoneRole = { kind: "judge", judge };
              const seat = seatFor(role);
              const source = hybridJudges?.[judge - 1] ?? "Default";
              return (
                <div key={judge} className="ph-seat">
                  <div className="ph-seat-left">
                    <span
                      className={`ph-dot${seat ? (seat.online ? " ph-dot-online" : " ph-dot-stale") : ""}`}
                    />
                    <div>
                      <div className="ph-seat-title">
                        {t("equipment.judge", { judge })}
                        {seat?.label ? ` · ${seat.label}` : ""}
                      </div>
                      <div className="ph-seat-meta">
                        {seat
                          ? t(seat.online ? "phones.seatOnline" : "phones.seatStale", {
                              rtt: seat.rttMs ?? "—",
                              battery: seat.batteryPct !== null ? `${seat.batteryPct}%` : "—",
                            })
                          : t("phones.seatEmpty")}
                        {seat && seat.acceptedPresses !== undefined && (
                          <div>{t("phones.pressTotals", { accepted: seat.acceptedPresses, refused: seat.refusedRequests ?? 0 })}</div>
                        )}
                        {!!seat?.unconfirmedPresses && (
                          <strong>{t("phones.unconfirmed", { total: seat.unconfirmedPresses })}</strong>
                        )}
                      </div>
                    </div>
                  </div>
                  <div className="ph-seat-actions">
                    {isHardware && (
                      <span className={`ph-badge${source === "Phone" ? " ph-badge-phone" : ""}`}>
                        {t(source === "Phone" ? "phones.sourcePhone" : "phones.sourceRachok")}
                      </span>
                    )}
                    {isHardware && onSetJudgeSource && (
                      <button
                        type="button"
                        className="ph-btn"
                        disabled={busy}
                        onClick={() => requestSource(judge, source === "Phone" ? "Default" : "Phone")}
                      >
                        {t(source === "Phone" ? "phones.useRachok" : "phones.usePhone")}
                      </button>
                    )}
                    {seat && (activeConfirming === `kick:judge:${judge}` ? (
                      <>
                        <button
                          type="button"
                          className="ph-btn ph-btn-danger"
                          disabled={busy}
                          onClick={() => void runAction(() => kickPhoneRole(role))}
                        >
                          {t("phones.confirmKick")}
                        </button>
                        <button
                          type="button"
                          className="ph-btn"
                          disabled={busy}
                          onClick={() => setConfirming(null)}
                        >
                          {t("phones.cancelConfirm")}
                        </button>
                      </>
                    ) : (
                      <button
                        type="button"
                        className="ph-btn ph-btn-danger"
                        disabled={busy}
                        onClick={() => setConfirming({ action: `kick:judge:${judge}`, pin: status.pin, label: seat.label })}
                      >
                        {t("phones.kick")}
                      </button>
                    ))}
                  </div>
                </div>
              );
            })}

            {(() => {
              const tk = seatFor({ kind: "timekeeper" });
              return (
                <div className="ph-seat">
                  <div className="ph-seat-left">
                    <span
                      className={`ph-dot${tk ? (tk.online ? " ph-dot-online" : " ph-dot-stale") : ""}`}
                    />
                    <div>
                      <div className="ph-seat-title">
                        {t("phones.timekeeperRole")}
                        {tk?.label ? ` · ${tk.label}` : ""}
                      </div>
                      <div className="ph-seat-meta">
                        {tk
                          ? t(tk.online ? "phones.seatOnline" : "phones.seatStale", {
                              rtt: tk.rttMs ?? "—",
                              battery: tk.batteryPct !== null ? `${tk.batteryPct}%` : "—",
                            })
                          : t("phones.seatEmpty")}
                      </div>
                    </div>
                  </div>
                  <div className="ph-seat-actions">
                    {tk && (activeConfirming === "kick:timekeeper" ? (
                      <>
                        <button
                          type="button"
                          className="ph-btn ph-btn-danger"
                          disabled={busy}
                          onClick={() => void runAction(() => kickPhoneRole({ kind: "timekeeper" }))}
                        >
                          {t("phones.confirmKick")}
                        </button>
                        <button
                          type="button"
                          className="ph-btn"
                          disabled={busy}
                          onClick={() => setConfirming(null)}
                        >
                          {t("phones.cancelConfirm")}
                        </button>
                      </>
                    ) : (
                      <button
                        type="button"
                        className="ph-btn ph-btn-danger"
                        disabled={busy}
                        onClick={() => setConfirming({ action: "kick:timekeeper", pin: status.pin, label: tk.label })}
                      >
                        {t("phones.kick")}
                      </button>
                    ))}
                  </div>
                </div>
              );
            })()}
          </div>
          <p className="ph-seat-meta">{t("phones.attendanceHint")}</p>
          {status.attendance && Object.keys(status.attendance).length > 0 && (() => {
            const vals = Object.values(status.attendance);
            const called = vals.filter((v) => v === "called").length;
            const present = vals.filter((v) => v === "present").length;
            const absent = vals.filter((v) => v === "absent").length;
            return (
              <details className="ph-attendance" data-testid="phone-attendance-summary">
                <summary>{t("phones.attendanceSummary", { called, present, absent })}</summary>
                {status.attendanceDetails?.map((row) => (
                  <div className="ph-pin-row" key={row.key}>
                    <span>{row.category} · <strong>{row.name}</strong> · {t(
                      row.status === "called" ? "phones.markedCalled" :
                      row.status === "present" ? "phones.markedPresent" : "phones.markedAbsent"
                    )} · {new Date(row.changedMs).toLocaleTimeString()}</span>
                    <button type="button" className="ph-btn" disabled={busy}
                      aria-label={t("phones.clearMark") + " · " + row.name}
                      // eslint-disable-next-line react-hooks/refs -- runAction only touches refs inside the click handler
                      onClick={() => void runAction(() => clearPhoneAttendance(row.key, row.revision))}
                    >{t("phones.clearMark")}</button>
                  </div>
                ))}
              </details>
            );
          })()}
        </>
      )}
    </div>
  );
}
