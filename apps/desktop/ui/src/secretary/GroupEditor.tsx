import { useState } from "react";
import { useTranslation } from "react-i18next";
import type { SecretaryBracketEdit, SecretaryGroupEdit, SecretarySummary, SecretarySignupRow } from "../api";
import { LateEntrantForm } from "./LateEntrantForm";
import { Dialog } from "../operator/Dialog";

export function GroupEditor({ summary, saved, busy, onGroup, onBracket, onRegister }: {
  summary: SecretarySummary; saved: boolean; busy: boolean;
  onRegister?: (group: string, row: SecretarySignupRow) => void;
  onGroup: (edit: SecretaryGroupEdit) => void;
  onBracket: (edit: SecretaryBracketEdit, confirmed: boolean) => void;
}) {
  const { t } = useTranslation();
  const [source, setSource] = useState("");
  const [target, setTarget] = useState("");
  const [selected, setSelected] = useState<number[]>([]);
  const [add, setAdd] = useState("");
  const [pending, setPending] = useState<SecretaryBracketEdit | null>(null);
  const group = summary.divisions.find((d) => d.id === source) ?? summary.divisions[0];
  const others = summary.divisions.filter((d) => d.id !== group?.id && (group?.compatibleGroupIds !== undefined
    ? group.compatibleGroupIds.includes(d.id) : !group?.discipline || !d.discipline || group.discipline === d.discipline));
  const destination = target ? others.find((d) => d.id === target) : others[0];
  const targetMissing = Boolean(target) && !destination;
  const entrants = group?.entrants ?? [];
  const checked = selected.filter((id) => entrants.some((e) => e.id === id));
  const candidates = group?.lateEntries ?? [];
  const candidate = candidates.find((a) => String(a.id) === add) ?? candidates[0];
  const apply = (edit: SecretaryBracketEdit) => {
    if (saved) setPending(edit);
    else onBracket(edit, false);
  };
  return <section className="secretary-day" aria-label={t("secretary.groupEditor.title")}>

    {(summary.unassigned?.length ?? 0) > 0 && <div role="status">
      <h4>{t("secretary.groupEditor.unassigned")}</h4>
      <ul>{summary.unassigned?.map((u, index) => <li key={index}>{u.name}: {u.reason}{" "}
        {!saved && group && u.eligibleGroupIds?.includes(group.id) && <button className="secretary-button" type="button" disabled={busy} onClick={() => onGroup({ kind: "place", participant: u.participant, target: group.id })}>
          {t("secretary.groupEditor.place", { name: group.name })}
        </button>}
      </li>)}</ul>
    </div>}
    <details><summary>{t("secretary.groupEditor.title")}</summary>
    {group && <>
      <label>{t("secretary.category")}{" "}<select value={group.id} disabled={busy} onChange={(e) => { setSource(e.target.value); setSelected([]); }}>
        {summary.divisions.map((d) => <option key={d.id} value={d.id}>{d.name}</option>)}
      </select></label>
      <fieldset disabled={busy}><legend>{t("secretary.groupEditor.select")}</legend>
        {entrants.map((e) => <label key={e.id}><input type="checkbox" checked={checked.includes(e.id)} onChange={(event) => setSelected(event.target.checked ? [...checked, e.id] : checked.filter((id) => id !== e.id))} /> {e.name}</label>)}
      </fieldset>
      {!saved && <>
        <p>{t("secretary.groupEditor.redraw")}</p>
        {!others.length && <p role="status">{t("secretaryUx.noCompatibleGroup")}</p>}
        {others.length > 0 && <label>{t("secretary.groupEditor.target")}{" "}<select value={destination?.id ?? ""} disabled={busy} onChange={(e) => setTarget(e.target.value)}>
          {targetMissing && <option value="" disabled>{t("secretary.groupEditor.chooseTarget")}</option>}
          {others.map((d) => <option key={d.id} value={d.id}>{d.name}</option>)}
        </select></label>}
        <div className="secretary-actions">
          <button className="secretary-button" type="button" disabled={busy || !destination} onClick={() => destination && onGroup({ kind: "merge", source: group.id, target: destination.id, override: false })}>{t("secretary.groupEditor.merge")}</button>
          <button className="secretary-button" type="button" disabled={busy || !checked.length || checked.length === entrants.length} onClick={() => onGroup({ kind: "split", source: group.id, entrants: checked })}>{t("secretary.groupEditor.split")}</button>
          <button className="secretary-button" type="button" disabled={busy || !destination || checked.length !== 1} onClick={() => destination && onGroup({ kind: "move", source: group.id, target: destination.id, entrant: checked[0], override: false })}>{t("secretary.groupEditor.move")}</button>
        </div>
      </>}
      {group.discipline !== "scored" && <>
        <p>{t("secretary.groupEditor.preserve")}</p>
        <label><input type="checkbox" disabled={busy} checked={group.thirdPlaceMatch ?? false} onChange={(e) => apply({ kind: "thirdPlace", group: group.id, enabled: e.target.checked })} /> {t("secretary.groupEditor.thirdPlace")}</label>
        {saved && group.canRegister && onRegister && <LateEntrantForm busy={busy} onAdd={(row) => onRegister(group.id, row)} />}
        <div className="secretary-actions">
          <button className="secretary-button" type="button" disabled={busy || checked.length !== 2} onClick={() => apply({ kind: "swap", group: group.id, first: checked[0], second: checked[1] })}>{t("secretary.groupEditor.swap")}</button>
          <button className="secretary-button" type="button" disabled={busy || checked.length !== 1} onClick={() => apply({ kind: "remove", group: group.id, entrant: checked[0] })}>{t("secretary.groupEditor.remove")}</button>
          {candidate && <><label>{t("secretary.groupEditor.late")}{" "}<select value={candidate.id} disabled={busy} onChange={(e) => setAdd(e.target.value)}>
            {candidates.map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}
          </select></label><button className="secretary-button" type="button" disabled={busy} onClick={() => apply({ kind: "add", group: group.id, participant: candidate.participant })}>{t("secretary.groupEditor.add")}</button></>}
        </div>
      </>}
    </>}
    </details>
    {pending && <Dialog title={t("secretary.groupEditor.confirmTitle")} onClose={() => setPending(null)} actions={[
      { label: t("secretary.privateExport.cancel"), onClick: () => setPending(null) },
      { label: t("secretary.groupEditor.apply"), tone: "main", onClick: () => { onBracket(pending, true); setPending(null); } },
    ]}><p>{t("secretary.groupEditor.confirmBody")}</p></Dialog>}
  </section>;
}
