import { useTranslation } from "react-i18next";
import type { Banner as BannerData, ClockTime, DeviceLine as DeviceData, OperatorView } from "../lib/view";

export function clockText(time: ClockTime): string {
  return `${time.minutes}:${String(time.seconds).padStart(2, "0")}`;
}

/**
 * What went wrong with the device or the journal, across the whole screen, in plain words. None of
 * it obscures the bracket. A panel reset requires an explicit recovery choice.
 */
export function Banner({
  banner,
  resultsBehind,
  onTakeOver,
  panelResume,
  onResumePanel,
  busy,
}: {
  banner: BannerData;
  resultsBehind: number;
  onTakeOver: () => void;
  panelResume?: OperatorView["panelResume"];
  onResumePanel?: (attempt: number) => void;
  busy: boolean;
}) {
  const { t } = useTranslation();
  let tone: "alert" | "warn" | "calm" = "alert";
  let title: string;
  let text: string;
  let note: string | null = null;
  let action: string | null = null;

  if (banner === "LinkLost") {
    title = t("operator.banner.LinkLost.title");
    text = t("operator.banner.LinkLost.text");
  } else if (banner === "JournalFailed") {
    title = t("operator.banner.JournalFailed.title");
    // A saved result whose journal is behind is no refusal: the next bout can be confirmed.
    text = resultsBehind > 0 ? t("operator.banner.JournalFailed.behind") : t("operator.banner.JournalFailed.text");
  } else if ("DeviceRestarted" in banner) {
    const last = banner.DeviceRestarted.last;
    const countdown = last.mode === "Sparring" || last.mode === "TeamSparring";
    title = t("operator.banner.DeviceRestarted.title");
    text = countdown
      ? t("operator.banner.DeviceRestarted.textTime", { time: clockText(last.timer) })
      : t("operator.banner.DeviceRestarted.text");
    note = panelResume
      ? t(countdown ? "operator.banner.DeviceRestarted.checkClock" : "operator.banner.DeviceRestarted.checkTul",
        { time: clockText(panelResume.timer), round: panelResume.round })
      : t((last.mode === "Tul" || last.mode === "TeamTul") && last.timer.seconds === 2
        ? "operator.banner.DeviceRestarted.secondTul"
        : "operator.banner.DeviceRestarted.keep");
    action = t("operator.banner.DeviceRestarted.takeOver");
  } else if ("Resumed" in banner) {
    tone = "calm";
    title = t("operator.banner.Resumed.title");
    const damaged = banner.Resumed.damaged;
    // A journal not found at all (`lost_from` 0) was not kept apart: there was nothing to keep.
    text = !damaged
      ? t("operator.banner.Resumed.text")
      : damaged.lost_from === 0
        ? t("operator.banner.Resumed.missing")
        : t("operator.banner.Resumed.damaged", { kept: damaged.kept });
  } else {
    tone = "warn";
    title = t("operator.banner.JournalDamaged.title");
    text = t("operator.banner.JournalDamaged.text", { kept: banner.JournalDamaged.kept });
  }

  return (
    <div className={`op-banner op-banner-${tone}`} role="alert" data-testid="banner">
      <div className="op-banner-words">
        <div className="op-banner-title">{title}</div>
        <div className="op-banner-text">{text}</div>
        {note && <div className="op-banner-text">{note}</div>}
      </div>
      {action && <div className="op-recovery-actions">
        {panelResume && onResumePanel && <button type="button" className="op-button op-banner-button"
          onClick={() => onResumePanel(panelResume.attempt)} disabled={busy}>
          {t("operator.banner.DeviceRestarted.resumePanel")}
        </button>}
        <button type="button" className="op-button op-banner-button" onClick={onTakeOver} disabled={busy}>
          {action}
        </button>
      </div>}
    </div>
  );
}

/** The device's line above the small board: found, silent, no driver, not connected, or by hand. */
export function DeviceLine({
  device,
  onSwitchDevice,
  switchDisabled = false,
}: {
  device: DeviceData;
  onSwitchDevice?: (device: "Hardware" | "Manual") => void;
  switchDisabled?: boolean;
}) {
  const { t } = useTranslation();
  let key: string;
  let tone: "ok" | "warn" | "alert";
  if (device.kind === "Manual") {
    key = "Manual";
    tone = "warn";
  } else if (device.kind === "Emulator") {
    key = "Emulator";
    tone = "warn";
  } else if (device.link === null || device.link === "Searching") {
    key = "Searching";
    tone = "alert";
  } else if (device.link === "DriverMissing") {
    key = "DriverMissing";
    tone = "alert";
  } else if ("PortOpenSilent" in device.link) {
    key = "PortOpenSilent";
    tone = "warn";
  } else {
    key = "Connected";
    tone = "ok";
  }
  const offerWithoutRachok = onSwitchDevice && device.kind === "Hardware";
  const offerRachok = onSwitchDevice && device.kind === "Manual";
  return (
    <div className={`op-device op-device-${tone}`} data-testid="device-line">
      <span className="op-device-dot" aria-hidden="true" />
      <span className="op-device-label" role={device.kind === "Hardware" ? undefined : "status"}>{t(`operator.device.${key}`)}</span>
      {offerWithoutRachok && (
        <button
          type="button"
          className="op-device-switch"
          disabled={switchDisabled}
          onClick={() => onSwitchDevice("Manual")}
        >
          {t("operator.device.useWithoutRachok")}
        </button>
      )}
      {offerRachok && (
        <button
          type="button"
          className="op-device-switch"
          disabled={switchDisabled}
          onClick={() => onSwitchDevice("Hardware")}
        >
          {t("operator.device.useRachok")}
        </button>
      )}
    </div>
  );
}
