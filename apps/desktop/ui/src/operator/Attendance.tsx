import { createContext, useCallback, useContext, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { getPhoneAttendance, onPhoneAttendance, setPhoneAttendance, type MatAttendance, type MatMark } from "../api";
import type { EntrantLine } from "../lib/view";
import { Dialog } from "./Dialog";
import "./attendance.css";

const labels = {
  called: "phones.markedCalled", present: "phones.markedPresent", absent: "phones.markedAbsent",
} as const;
export const AttendanceContext = createContext<MatAttendance | null>(null);

export function AttendanceBadge({ person }: { person: EntrantLine }) {
  const view = useContext(AttendanceContext);
  const { t } = useTranslation();
  if (!view) return null;
  // Draw numbers are only used to locate the visible label. Writes always
  // carry the permanent division/entry key supplied by the mat.
  const rows = view.athletes.filter(a => a.drawNumber === person.number && a.name === person.name && a.team === person.team);
  const status = rows.length === 1 ? view.attendance[rows[0].key] : null;
  return status ? <span className="op-attendance-badge" data-status={status}>{t(labels[status])}</span> : null;
}

export function useMatAttendance(division: number | null) {
  const [view, setView] = useState<MatAttendance | null>(null);
  const [failed, setFailed] = useState(false);
  const requests = useRef({ latest: 0 });
  const refresh = useCallback(async () => {
    if (division == null) return;
    const request = ++requests.current.latest;
    try {
      const current = await getPhoneAttendance();
      if (request !== requests.current.latest) return;
      if (current?.division !== String(division)) {
        setView(null);
        return;
      }
      setFailed(false);
      setView(previous => JSON.stringify(previous) === JSON.stringify(current) ? previous : current);
    } catch {
      if (request === requests.current.latest) setFailed(true);
    }
  }, [division]);
  useEffect(() => {
    if (division == null) return;
    let active = true;
    const sequence = requests.current;
    const update = () => { if (active) void refresh(); };
    const subscribed = Promise.resolve().then(() => onPhoneAttendance(update)).catch(() => undefined);
    update();
    // Recover an event missed while subscribing, changing mats or waking the laptop.
    const timer = setInterval(update, 3000);
    return () => {
      active = false;
      ++sequence.latest;
      clearInterval(timer);
      void subscribed.then(remove => remove?.());
    };
  }, [division, refresh]);
  return { view: view?.division === String(division) ? view : null, refresh, failed };
}

export function AttendanceControl({ source, label, onClose }: {
  source: ReturnType<typeof useMatAttendance>;
  label: string;
  onClose: () => void;
}) {
  const { view, refresh, failed } = source;
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const close = () => { setOpen(false); setError(""); onClose(); };
  const update = async (key: string, mark: MatMark | null) => {
    if (!view || saving || failed) return;
    setSaving(true);
    setError("");
    try {
      await setPhoneAttendance(view.scope, key, mark, view.revisions[key] ?? 0);
    } catch (reason) {
      setError(t(reason === "phones.attendanceChanged" ? "phones.attendanceChanged" : "phones.attendanceNotSaved"));
    } finally {
      await refresh();
      setSaving(false);
    }
  };
  const entries = [...(view?.athletes ?? [])].sort((a,b) => (a.drawNumber ?? 0) - (b.drawNumber ?? 0));
  const absent = Object.values(view?.attendance ?? {}).filter(value => value === "absent").length;
  return <>
    <button type="button" className="op-button op-attendance-open" aria-haspopup="dialog"
      onClick={() => { setOpen(true); void refresh(); }}>
      {t("phones.attendanceTitle")}{absent > 0 && <span data-status="absent">{t("phones.absentCount", { count: absent })}</span>}
    </button>
    {open && <Dialog title={t("phones.attendanceTitle")} onClose={close}
      actions={[{ label: t("phones.closeAttendance"), onClick: close, hotkey: "Esc" }]}>
      <p>{label}</p>
      {(failed || error) && <p role="alert">{error || t("phones.attendanceUnavailable")}</p>}
      <p role="status">{t("phones.markedCount", { marked: Object.keys(view?.attendance ?? {}).length, total: entries.length })}</p>
      <ol className="op-attendance-list">
        {entries.map(a => <li key={a.key}>
          <label>
            <span>{a.drawNumber != null && `№${a.drawNumber} · `}{a.name}<small>{a.club}</small></span>
            <select disabled={failed || saving} value={view?.attendance[a.key] ?? ""} data-status={view?.attendance[a.key]}
              onChange={event => void update(a.key, (event.target.value || null) as MatMark | null)}>
              <option value="">{t("phones.noMark")}</option>
              {(["called","present","absent"] as const).map(mark => <option key={mark} value={mark}>{t(labels[mark])}</option>)}
            </select>
          </label>
        </li>)}
      </ol>
    </Dialog>}
  </>;
}
