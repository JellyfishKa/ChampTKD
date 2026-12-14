import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  checkHandsets,
  chooseBoardMonitor,
  finishEquipmentCheck,
  getEquipmentStatus,
  isCommandError,
  logUiError,
  setAnimations,
  setDeviceMode,
  setEquipmentPicture,
  setPortOverride,
  setWinnerDisplay,
  showBoardPreview,
  simulateHandset,
  testSound,
  type DeviceChoice,
  type WinnerDisplay,
} from "../api";
import LanguageSwitch from "../components/LanguageSwitch";
import CompactSwitch from "../components/CompactSwitch";
import ThemeSwitch from "../components/ThemeSwitch";
import { PhoneRemotesPanel } from "../operator/PhoneRemotesPanel";
import type { JudgeId } from "../lib/view";
import { EQUIPMENT_JUDGES, type EquipmentStatus, type HandsetAction, type HandsetCheck } from "./equipment";
import "./equipment.css";

interface EquipmentActions {
  onSound: () => void;
  onMonitor: (name: string | null) => void;
  onPreview: (on: boolean) => void;
  onTestPicture: (on: boolean) => void;
  onPress: (judge: JudgeId) => void;
  onCheck?: (action: HandsetAction, expected: JudgeId | null) => void;
  onPort: (port: string | null) => void;
  onWinnerDisplay?: (display: WinnerDisplay) => void;
  onDeviceMode?: (device: DeviceChoice) => void;
  onAnimations?: (animations: boolean) => void;
}

function HandsetTest({ check, disabled, onCheck }: {
  check: HandsetCheck;
  disabled: boolean;
  onCheck: NonNullable<EquipmentActions["onCheck"]>;
}) {
  const { t } = useTranslation();
  const { total, phase, confirmed, skipped, expected, actual } = check;
  const unconfirmed = EQUIPMENT_JUDGES.slice(0, total).filter((id) => !confirmed.includes(id));
  const canStart = phase === "ready" || phase === "done";
  const canRetry = phase === "timeout" || phase === "mismatch";
  const prompt = phase === "waiting" ? (total === 5 ? "pressTul" : "pressSparring") : phase;
  const act = (action: HandsetAction) => onCheck(action, expected);
  return (
    <div className="equipment-handset-test">
      <div role="status" aria-atomic="true">
        <strong>{t(`equipment.pass.${prompt}`, { judge: expected, actual, total })}</strong>
        {phase !== "ready" && (
          <p>
            {t("equipment.pass.confirmed", { received: confirmed.length, total, ids: confirmed.join(", ") || "—" })}
          </p>
        )}
        {unconfirmed.length > 0 && <p>{t("equipment.pass.unconfirmed", { ids: unconfirmed.join(", ") })}</p>}
        {skipped.length > 0 && <p>{t("equipment.pass.skipped", { ids: skipped.join(", ") })}</p>}
      </div>
      {(phase === "ready" || canRetry) && <p>{t(total === 5 ? "equipment.pass.tul" : "equipment.pass.sparring")}</p>}
      <div className="equipment-controls">
        {canStart && (
          <button type="button" disabled={disabled} onClick={() => act("start")}>
            {t(phase === "done" ? "equipment.pass.restart" : "equipment.pass.start")}
          </button>
        )}
        {phase === "matched" && (
          <button type="button" disabled={disabled} onClick={() => act("next")}>
            {t("equipment.pass.next", { judge: Number(expected) + 1 })}
          </button>
        )}
        {canRetry && (
          <>
            <button type="button" disabled={disabled} onClick={() => act("retry")}>
              {t("equipment.pass.retry", { judge: expected })}
            </button>
            <button type="button" disabled={disabled} onClick={() => act("skip")}>
              {t("equipment.pass.skip", { judge: expected })}
            </button>
          </>
        )}
        {!canStart && <button type="button" disabled={disabled} onClick={() => act("stop")}>{t("equipment.pass.stop")}</button>}
      </div>
    </div>
  );
}

export function EquipmentPanel({
  status,
  busy = false,
  onSound,
  onMonitor,
  onPreview,
  onTestPicture,
  onPress,
  onCheck,
  onPort,
  onWinnerDisplay,
  onDeviceMode,
  onAnimations,
}: EquipmentActions & { status: EquipmentStatus; busy?: boolean }) {
  const { t } = useTranslation();
  const { link } = status;
  const linkText =
    status.driverMissing || link === "DriverMissing"
      ? t("equipment.driverMissing")
      : link === "Searching"
        ? t("equipment.notConnected")
        : "Connected" in link
          ? t("equipment.connected")
          : t("equipment.silent");
  const port = typeof link === "object" ? ("Connected" in link ? link.Connected.port : link.PortOpenSilent.port) : null;
  const canSimulate = !busy && status.simulationAllowed && status.boardOn !== null;
  const absentOverride = status.portOverride && !status.ports.includes(status.portOverride);
  const absentMonitor = status.boardMonitor && !status.monitors.some((monitor) => monitor.name === status.boardMonitor);
  const primaryBoard = status.monitors.some((monitor) => monitor.primary && monitor.name === status.boardOn);
  const preview = status.previewOn || primaryBoard;
  const winner = status.winnerDisplay;
  return (
    <div className="equipment-panels">
      <section className="equipment-card">
        <h2>{t("equipment.device")}</h2>
        {onDeviceMode && (
          <label className="equipment-field">
            {t("equipment.deviceMode")}
            <select
              value={status.device ?? "Auto"}
              disabled={busy || !status.simulationAllowed}
              onChange={(event) => onDeviceMode(event.target.value as DeviceChoice)}
            >
              <option value="Auto">{t("equipment.modes.Auto")}</option>
              <option value="Hardware">{t("equipment.modes.Hardware")}</option>
              <option value="Manual">{t("equipment.modes.Manual")}</option>
            </select>
          </label>
        )}
        <p className="equipment-connection" role="status">
          <span>{linkText}</span>
          {port && ` (${port})`}
        </p>
        <p>{t("equipment.checkHandsets")}</p>
        <ul className="equipment-lamps" aria-label={t("equipment.handsets")}>
          {EQUIPMENT_JUDGES.slice(0, status.handsetCheck?.total || EQUIPMENT_JUDGES.length).map((judge) => (
            <li key={judge} data-testid="judge-lamp" data-active={status.activeJudges.includes(judge)}>
              <span className="equipment-lamp" aria-hidden="true" />
              {t("equipment.judge", { judge })}
            </li>
          ))}
        </ul>
        {onCheck && status.handsetCheck && status.simulationAllowed && (
          status.handsetCheck.total > 0
            ? <HandsetTest check={status.handsetCheck} disabled={busy} onCheck={onCheck} />
            : <p>{t("equipment.pass.noScores")}</p>
        )}
        <details>
          <summary>{t("equipment.more")}</summary>
          <label className="equipment-field">
            {t("equipment.port")}
            <select
              value={status.portOverride ?? ""}
              disabled={busy || !status.simulationAllowed}
              onChange={(event) => onPort(event.target.value || null)}
            >
              <option value="">{t("equipment.automatic")}</option>
              {absentOverride && <option value={status.portOverride!} disabled>{status.portOverride}</option>}
              {status.ports.map((name) => <option key={name}>{name}</option>)}
            </select>
          </label>
          <div className="equipment-controls">
            <button type="button" disabled={busy || !status.simulationAllowed} onClick={() => onPort(status.portOverride)}>
              {t("equipment.reconnect")}
            </button>
          </div>
        </details>
      </section>
      <section className="equipment-card">
        <h2>{t("equipment.sound")}</h2>
        <p>{t(status.sound ? "equipment.soundReady" : "equipment.soundUnavailable")}</p>
        <button type="button" disabled={busy || !status.sound} onClick={onSound}>{t("equipment.testSound")}</button>
      </section>
      <section className="equipment-card">
        <h2>{t("equipment.board")}</h2>
        <p>{status.boardOn ? t("equipment.boardOn", { monitor: status.boardOn }) : t("equipment.boardHidden")}</p>
        <label className="equipment-field">
          {t("equipment.monitor")}
          <select
            value={status.boardMonitor ?? ""}
            disabled={busy}
            onChange={(event) => onMonitor(event.target.value || null)}
          >
            <option value="">{t("equipment.automatic")}</option>
            {absentMonitor && <option value={status.boardMonitor!} disabled>{status.boardMonitor}</option>}
            {status.monitors.map(({ name, width, height }) => (
              <option key={name} value={name}>{name} · {width} × {height}</option>
            ))}
          </select>
        </label>
        {winner && onWinnerDisplay && (
          <label className="equipment-field equipment-checkbox">
            <input type="checkbox" checked={winner.showScore} disabled={busy}
              onChange={(event) => onWinnerDisplay({ ...winner, showScore: event.target.checked })} />
            <span>{t("equipment.winnerShowScore")}</span>
          </label>
        )}
        {status.animations !== undefined && onAnimations && (
          <label className="equipment-field equipment-checkbox">
            <input type="checkbox" checked={status.animations} disabled={busy}
              onChange={(event) => onAnimations(event.target.checked)} />
            <span>{t("equipment.boardAnimations")}</span>
          </label>
        )}
        <div className="equipment-controls">
          {(status.monitors.length === 1 || primaryBoard) && (
            <button type="button" disabled={busy} onClick={() => onPreview(!preview)}>
              {t(preview ? "equipment.hidePreview" : "equipment.preview")}
            </button>
          )}
          <button
            type="button"
            disabled={status.testPicture ? busy : !canSimulate}
            onClick={() => onTestPicture(!status.testPicture)}
          >
            {t(status.testPicture ? "equipment.hidePicture" : "equipment.showPicture")}
          </button>
        </div>
      </section>
      <section className="equipment-card">
        <h2>{t("equipment.simulation")}</h2>
        <p>
          {t(
            status.simulationAllowed
              ? status.boardOn ? "equipment.simulationHint" : "equipment.showBoardFirst"
              : "equipment.simulationOff",
          )}
        </p>
        <div className="equipment-controls">
          {EQUIPMENT_JUDGES.map((judge) => (
            <button
              type="button"
              key={judge}
              disabled={!canSimulate}
              aria-label={t("equipment.simulateJudge", { judge })}
              onClick={() => onPress(judge)}
            >
              {t("equipment.judge", { judge })}
            </button>
          ))}
        </div>
      </section>
      <section className="equipment-card equipment-card-wide">
        <h2>{t("phones.title")}</h2>
        <PhoneRemotesPanel />
      </section>
    </div>
  );
}

const POLL_MS = 400;
let checkGeneration = 0;
let closingCheck: Promise<unknown> = Promise.resolve();

/** Refusals told in their own words, by kind, as the operator's screen does; others in general words. */
const REFUSALS = ["BoutRunning", "PortUnavailable", "PortReconnectFailed", "SettingsNotSaved", "HandsetCheckChanged"];

export function refusalText(error: unknown): string {
  return isCommandError(error) && REFUSALS.includes(error.kind)
    ? `equipment.refused.${error.kind}`
    : "equipment.actionFailed";
}

export default function EquipmentScreen() {
  const { t } = useTranslation();
  const [status, setStatus] = useState<EquipmentStatus | null>(null);
  const [unavailable, setUnavailable] = useState(false);
  /** The words' key of the last refused command. */
  const [actionError, setActionError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const active = useRef(false);
  const inFlight = useRef<Promise<void> | null>(null);
  const revision = useRef(0);

  useEffect(() => {
    active.current = true;
    const generation = ++checkGeneration;
    let stopped = false;
    let timer: ReturnType<typeof setTimeout>;
    let pending: Promise<void>;
    const poll = async () => {
      const started = revision.current;
      try {
        if (!inFlight.current) {
          await closingCheck;
          if (stopped) return;
          const next = await getEquipmentStatus();
          if (!stopped && started === revision.current) {
            setStatus(next);
            setUnavailable(false);
          }
        }
      } catch {
        if (!stopped && started === revision.current) setUnavailable(true);
      } finally {
        if (!stopped) timer = setTimeout(() => { pending = poll(); }, POLL_MS);
      }
    };
    pending = poll();
    return () => {
      active.current = false;
      stopped = true;
      clearTimeout(timer);
      void Promise.allSettled([pending, inFlight.current])
        .then(() => {
          if (!active.current && generation === checkGeneration) {
            closingCheck = finishEquipmentCheck().catch((error) => {
              logUiError(`Closing equipment check: ${String(error)}`);
            });
            return closingCheck;
          }
        })
        .catch((error) => logUiError(`Closing equipment check: ${String(error)}`));
    };
  }, []);

  const run = (command: () => Promise<void>) => {
    if (inFlight.current) return;
    revision.current += 1;
    setBusy(true);
    setActionError(null);
    inFlight.current = Promise.resolve().then(command)
      .then(async () => {
        if (!active.current) return;
        const next = await getEquipmentStatus();
        if (active.current) {
          setStatus(next);
          setUnavailable(false);
        }
      })
      .catch((error) => {
        logUiError(`Equipment check: ${JSON.stringify(error)}`);
        if (active.current) setActionError(refusalText(error));
      })
      .finally(() => {
        inFlight.current = null;
        if (active.current) setBusy(false);
      });
  };

  return (
    <main className="equipment-screen" data-route="equipment">
      <header>
        <h1>{t("route.equipment")}</h1>
        <div className="equipment-header-actions">
          <CompactSwitch />
          <ThemeSwitch />
          <LanguageSwitch />
          <a href="#/">{t("equipment.back")}</a>
        </div>
      </header>
      {unavailable && <p role="alert">{t("equipment.statusUnavailable")}</p>}
      {actionError && <p role="alert">{t(actionError)}</p>}
      {status ? (
        <EquipmentPanel
          status={status}
          busy={busy || unavailable}
          onSound={() => run(testSound)}
          onMonitor={(name) => run(() => chooseBoardMonitor(name))}
          onPreview={(on) => run(() => showBoardPreview(on))}
          onTestPicture={(on) => run(() => setEquipmentPicture(on))}
          onPress={(judge) => run(() => simulateHandset(judge))}
          onCheck={(action, expected) => run(() => checkHandsets(action, expected))}
          onPort={(port) => run(() => setPortOverride(port))}
          onWinnerDisplay={(display) => run(() => setWinnerDisplay(display))}
          onDeviceMode={(device) => run(() => setDeviceMode(device))}
          onAnimations={(animations) => run(() => setAnimations(animations))}
        />
      ) : !unavailable && <p role="status">{t("equipment.loading")}</p>}
    </main>
  );
}
