import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { SecretaryBracketEdit, SecretaryDivision } from "../api";
import "./BracketEditor.css";

type Selection = { kind: "swap" | "swapPairs"; first: number; second?: number };

export function BracketEditor({ group, busy, onApply }: {
  group: SecretaryDivision;
  busy: boolean;
  onApply: (edit: SecretaryBracketEdit) => void;
}) {
  const { t } = useTranslation();
  const [selection, setSelection] = useState<Selection | null>(null);
  const dragging = useRef<number | null>(null);
  const [dragFrom, setDragFrom] = useState<number | null>(null);
  const [dragTo, setDragTo] = useState<number | null>(null);
  const matches = group.matches ?? [];
  const hasEditableSlots = matches.some((match) => match.canSwap);
  const pairRound = selection?.kind === "swapPairs"
    ? matches.find((match) => match.number === selection.first)?.round
    : undefined;

  function pick(kind: Selection["kind"], id: number) {
    setSelection((selected) => {
      if (selected?.kind !== kind) return { kind, first: id };
      if (selected.first === id) return selected.second === undefined ? null : { kind, first: selected.second };
      if (selected.second === id) return { kind, first: selected.first };
      return selected.second === undefined ? { ...selected, second: id } : { kind, first: id };
    });
  }

  function pressed(kind: Selection["kind"], id: number) {
    return selection?.kind === kind && (selection.first === id || selection.second === id);
  }

  function apply(edit: SecretaryBracketEdit) {
    setSelection(null);
    onApply(edit);
  }

  function stopDrag() {
    dragging.current = null;
    setDragFrom(null);
    setDragTo(null);
  }

  return <div className="bracket-editor">
    <p>{t(hasEditableSlots ? "secretary.draw.editPick" : "secretary.draw.editUnavailable")}</p>
    {matches.length > 0 && <div className="bracket-editor-table" role="region" aria-label={t("secretary.draw.title")} tabIndex={0}>
      <table>
        <thead><tr>
          <th scope="col">{t("secretary.draw.bout")}</th>
          <th scope="col">{t("secretary.draw.round")}</th>
          <th scope="col">{t("secretary.draw.red")}</th>
          <th scope="col">{t("secretary.draw.blue")}</th>
          <th scope="col">{t("secretary.draw.colors")}</th>
        </tr></thead>
        <tbody>{matches.map((match, index) => {
          const { number, round, canSwap, redId, blueId } = match;
          const wholePair = canSwap && number > 0 && redId != null && blueId != null;
          const athlete = (name: string | null, id: number | null | undefined, side: "red" | "blue") => (
            canSwap && id != null && name
              ? <button type="button" className="bracket-editor-athlete" disabled={busy}
                  data-corner={side} data-drag-from={dragFrom === id || undefined} data-drag-to={dragTo === id || undefined}
                  draggable={!busy} aria-pressed={pressed("swap", id)}
                  aria-label={t("secretary.draw.selectAthlete", { name, side: t(`secretary.draw.${side}`), number })}
                  onClick={() => pick("swap", id)}
                  onDragStart={(event) => {
                    if (busy) {
                      event.preventDefault();
                      return;
                    }
                    event.dataTransfer.effectAllowed = "move";
                    event.dataTransfer.setData("application/x-champtkd-athlete", String(id));
                    dragging.current = id;
                    setDragFrom(id);
                  }}
                  onDragOver={(event) => {
                    if (busy || dragging.current === null || dragging.current === id) return;
                    event.preventDefault();
                    event.dataTransfer.dropEffect = "move";
                    setDragTo(id);
                  }}
                  onDragLeave={() => setDragTo((target) => target === id ? null : target)}
                  onDragEnd={stopDrag}
                  onDrop={(event) => {
                    const first = dragging.current;
                    if (busy || first === null || first === id) return;
                    event.preventDefault();
                    const source = event.dataTransfer.getData("application/x-champtkd-athlete");
                    stopDrag();
                    if (source === String(first)) apply({ kind: "swap", group: group.id, first, second: id });
                  }}>{name}</button>
              : name || "—"
          );
          return <tr key={round + "-" + number + "-" + index}>
            <th scope="row">{wholePair
              ? <button type="button" disabled={busy || (pairRound !== undefined && pairRound !== round)} aria-pressed={pressed("swapPairs", number)}
                  aria-label={t("secretary.draw.selectPair", { number })}
                  onClick={() => pick("swapPairs", number)}>{number}</button>
              : number || "—"}</th>
            <td>{round}</td>
            <td>{athlete(match.red, redId, "red")}</td>
            <td>{athlete(match.blue, blueId, "blue")}</td>
            <td>{wholePair ? <button type="button" disabled={busy}
                aria-label={t("secretary.draw.swapColorsFor", { number })}
                onClick={() => apply({ kind: "swapColors", group: group.id, number })}>
                {t("secretary.draw.swapColors")}
              </button> : match.winner ? t("lan.winner") + " · " + match.winner : "—"}</td>
          </tr>;
        })}</tbody>
      </table>
    </div>}
    {hasEditableSlots && <div className="bracket-editor-actions">
      <p role="status">{selection && t("secretary.draw.swapSelected", { count: selection.second === undefined ? 1 : 2 })}</p>
      <button type="button" disabled={busy || selection?.second === undefined} onClick={() => {
        if (selection?.second !== undefined) apply({ kind: selection.kind, group: group.id, first: selection.first, second: selection.second });
      }}>{t(selection?.kind === "swapPairs" ? "secretary.draw.swapPairs" : "secretary.draw.swapAthletes")}</button>
    </div>}
  </div>;
}
