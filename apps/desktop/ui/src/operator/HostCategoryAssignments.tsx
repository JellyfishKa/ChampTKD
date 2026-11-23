import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { assignHostCategory, cancelHostCategoryAssignment, getHostCategoryOverview, type HostCategoryOverview } from "../api";
import type { DivisionRow } from "../lib/view";
import { Dialog } from "./Dialog";

type Selection = { id: number; label: string; anchor: HTMLElement };
type Manage = (row: DivisionRow, anchor: HTMLElement) => void;
const nativeGroup = () => "focusGroup" in HTMLElement.prototype;

export function HostCategoryAssignments({ children }: { children: (manage: Manage | undefined, overview: ((anchor: HTMLElement) => void) | undefined) => ReactNode }) {
  const { t } = useTranslation();
  const [overview, setOverview] = useState<HostCategoryOverview | null>(null);
  const [menu, setMenu] = useState<Selection | null>(null);
  const [selection, setSelection] = useState<Selection | null>(null);
  const [target, setTarget] = useState("");
  const [confirmed, setConfirmed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [pending, setPending] = useState(false);
  const panel = useRef<HTMLDivElement>(null);
  const anchorName = `--category-${useId().replace(/[^a-z0-9]/gi, "")}`;
  useEffect(() => {
    let active = true;
    void Promise.resolve(getHostCategoryOverview()).then((value) => { if (active) setOverview(value ?? null); }).catch(() => {});
    return () => { active = false; };
  }, []);
  useLayoutEffect(() => {
    if (!menu || !panel.current) return;
    const box = panel.current;
    menu.anchor.style.setProperty("anchor-name", anchorName);
    box.style.setProperty("position-anchor", anchorName);
    if ("popover" in HTMLElement.prototype) box.showPopover();
    if (!globalThis.CSS?.supports?.("position-area: block-end")) {
      const rect = menu.anchor.getBoundingClientRect();
      const size = box.getBoundingClientRect();
      box.style.left = `${Math.max(8, Math.min(rect.left, window.innerWidth - size.width - 8))}px`;
      box.style.top = `${Math.max(8, Math.min(rect.bottom, window.innerHeight - size.height - 8))}px`;
    }
    box.querySelector<HTMLButtonElement>("button")?.focus();
    const outside = (event: PointerEvent) => { if (!box.contains(event.target as Node) && !menu.anchor.contains(event.target as Node)) setMenu(null); };
    document.addEventListener("pointerdown", outside);
    return () => { document.removeEventListener("pointerdown", outside); menu.anchor.style.removeProperty("anchor-name"); };
  }, [menu, anchorName]);
  function closeMenu() { menu?.anchor.focus(); setMenu(null); }
  function openPanel(remove = false) {
    if (!menu) return;
    setSelection(menu); setTarget(remove ? "0" : String(overview?.divisions.find((row) => row.id === menu.id)?.mat ?? 1));
    setConfirmed(false); setError(""); closeMenu();
    void getHostCategoryOverview().then(setOverview).catch(() => setError(t("operator.assignment.failed")));
  }
  async function closePanel() {
    if (busy || !selection) return;
    setBusy(true);
    try {
      if (pending) await cancelHostCategoryAssignment(selection.id);
      setPending(false); selection.anchor.focus(); setSelection(null); setError("");
    } catch { setError(t("operator.assignment.cancelFailed")); }
    finally { setBusy(false); }
  }
  const category = overview?.divisions.find((row) => row.id === selection?.id);
  const valid = /^\d+$/.test(target) && Number(target) <= 50;
  async function apply() {
    if (!selection || busy || !valid || !overview) return;
    setBusy(true); setError(""); setPending(true);
    try {
      const value = await assignHostCategory(selection.id, Number(target) === 0 ? null : Number(target), confirmed);
      setPending(false); setOverview(value); selection.anchor.focus(); setSelection(null);
    } catch (reason) {
      const message = typeof reason === "string" ? reason : "operator.assignment.failed";
      setError(message.startsWith("operator.assignment.") || message.startsWith("secretary.errors.") ? t(message) : message);
    } finally { setBusy(false); }
  }
  const manage: Manage = (row, anchor) => { setMenu({ id: row.id, label: row.label, anchor }); };
  return <>
    {children(overview ? manage : undefined, overview ? (anchor) => { const first = overview.divisions[0]; setSelection({ id: first?.id ?? 0, label: first?.label ?? "", anchor }); setTarget(String(first?.mat ?? 0)); setConfirmed(false); setError(""); void getHostCategoryOverview().then(setOverview).catch(() => setError(t("operator.assignment.failed"))); } : undefined)}
    {menu && <div ref={panel} {...("popover" in HTMLElement.prototype ? { popover: "auto" as const } : {})} className="op-category-menu" onToggle={(event) => { if (event.newState === "closed") setMenu(null); }}>
      <div {...{ focusgroup: "menu nomemory" }} role={nativeGroup() ? undefined : "menu"} aria-label={menu.label} onKeyDown={(event) => {
        if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); closeMenu(); return; }
        if (event.key === "Tab") { setMenu(null); return; }
        if (!nativeGroup() && ["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) {
          const items = [...event.currentTarget.querySelectorAll<HTMLButtonElement>("button")];
          const current = items.indexOf(document.activeElement as HTMLButtonElement);
          const index = event.key === "Home" ? 0 : event.key === "End" ? items.length - 1 : (current + (event.key === "ArrowUp" ? -1 : 1) + items.length) % items.length;
          event.preventDefault(); items[index]?.focus();
        }
      }}>
        <button type="button" role={nativeGroup() ? undefined : "menuitem"} onClick={() => openPanel()}>{t("operator.assignment.overview")}</button>
        <button type="button" role={nativeGroup() ? undefined : "menuitem"} onClick={() => openPanel()}>{t("operator.assignment.move")}</button>
        <button type="button" role={nativeGroup() ? undefined : "menuitem"} onClick={() => openPanel(true)}>{t("operator.assignment.remove")}</button>
      </div>
    </div>}
    {selection && <Dialog title={t("operator.assignment.title")} onClose={() => { void closePanel(); }} actions={[
      { label: t("operator.assignment.cancel"), disabled: busy, onClick: () => { void closePanel(); } },
      { label: t("operator.assignment.apply"), disabled: busy || !overview || !category || !valid || category?.onBoard || (category?.started && !confirmed), onClick: () => { void apply(); } },
    ]}>
      <div className="op-assignment-content">
        <strong>{selection.label}</strong>
        {category && <p>{category.mat === null ? t("operator.assignment.unassigned") : t("operator.assignment.matNumber", { mat: category.mat })}</p>}
        {error && <p role="alert">{error}</p>}
        {category?.onBoard && <p role="alert">{t("operator.assignment.onBoard")}</p>}
        {!overview && <p role="alert">{t("operator.assignment.hostOnly")}</p>}
        <table><caption>{t("operator.assignment.overview")}</caption><thead><tr><th>{t("operator.assignment.mat")}</th><th>{t("operator.assignment.categories")}</th><th>{t("operator.assignment.participants")}</th></tr></thead><tbody>
          {overview?.mats.map((mat) => <tr key={mat.mat}><th>{mat.mat}</th><td>{mat.categories}</td><td>{mat.participants}</td></tr>)}
          <tr><th>{t("operator.assignment.unassigned")}</th><td>{overview?.divisions.filter((row) => row.mat === null).length ?? 0}</td><td>{overview?.divisions.filter((row) => row.mat === null).reduce((n,row) => n + row.participants,0) ?? 0}</td></tr>
        </tbody></table>
        <label>{t("operator.assignment.destination")}<select value={target} disabled={busy || pending} onChange={(event) => setTarget(event.target.value)}><option value="0">{t("operator.assignment.unassigned")}</option>{overview?.mats.map((mat) => <option key={mat.mat} value={mat.mat}>{t("operator.assignment.matNumber", { mat: mat.mat })}</option>)}</select></label>
        <p>{t("operator.assignment.zeroHint")}</p>
        {category?.started && <label><input type="checkbox" checked={confirmed} disabled={busy} onChange={(event) => setConfirmed(event.target.checked)} />{t("operator.assignment.confirmStarted")}</label>}
        <details><summary>{t("operator.assignment.allCategories")}</summary><ul>{overview?.divisions.map((row) => <li key={row.id}><button type="button" disabled={busy || pending} aria-pressed={row.id === selection.id} onClick={() => { setSelection({ ...selection, id: row.id, label: row.label }); setTarget(String(row.mat ?? 0)); setConfirmed(false); setError(""); }}>{row.label} · {row.mat === null ? t("operator.assignment.unassigned") : t("operator.assignment.matNumber", { mat: row.mat })} · {row.participants}</button></li>)}</ul></details>
      </div>
    </Dialog>}
  </>;
}
