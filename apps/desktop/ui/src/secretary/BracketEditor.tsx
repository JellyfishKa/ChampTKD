import { useEffect, useRef, useState, type KeyboardEvent, type MouseEvent } from "react";
import { useTranslation } from "react-i18next";
import type { SecretaryBracketEdit, SecretaryDivision, SecretaryMatch } from "../api";
import { ContextActions, type ContextTarget } from "../operator/ContextActions";
import "./BracketEditor.css";

type Selection = { kind: "swap" | "swapPairs"; first: number; second?: number };
type MatchTarget = { number: number; side?: "Red" | "Blue" };
type EditorContext = { target: ContextTarget; number: number; athlete?: number };

function canMovePair(match: SecretaryMatch): boolean {
  return Boolean(match.canSwap && match.number > 0 && match.redId != null && match.blueId != null);
}

function selectTarget(group: SecretaryDivision, target: MatchTarget | undefined): Selection | null {
  const match = target && group.matches?.find((item) => item.number === target.number);
  if (!match?.canSwap || !target) return null;
  if (!target.side) return canMovePair(match) ? { kind: "swapPairs", first: match.number } : null;
  const id = target.side === "Red" ? match.redId : match.blueId;
  return id == null ? null : { kind: "swap", first: id };
}

export function BracketEditor({ group, busy, initialTarget, onApply }: {
  group: SecretaryDivision;
  busy: boolean;
  initialTarget?: MatchTarget;
  onApply: (edit: SecretaryBracketEdit) => void;
}) {
  const { t } = useTranslation();
  const [selection, setSelection] = useState<Selection | null>(() => selectTarget(group, initialTarget));
  const [context, setContext] = useState<EditorContext | null>(null);
  const initialRow = useRef<HTMLDivElement>(null);
  const dragging = useRef<number | null>(null);
  const [dragFrom, setDragFrom] = useState<number | null>(null);
  const [dragTo, setDragTo] = useState<number | null>(null);
  const matches = group.matches ?? [];
  const hasEditableSlots = matches.some((match) => match.canSwap);
  const pairRound = selection?.kind === "swapPairs"
    ? matches.find((match) => match.number === selection.first)?.round
    : undefined;
  const initialNumber = initialTarget?.number;
  const lastSwap = group.lastSwap;

  useEffect(() => {
    initialRow.current?.scrollIntoView?.({ block: "nearest" });
  }, [initialNumber]);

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

  function openContext(event: MouseEvent<HTMLElement> | KeyboardEvent<HTMLElement>, number: number, athlete?: number) {
    if ("key" in event && event.key !== "ContextMenu" && !(event.shiftKey && event.key === "F10")) return;
    event.preventDefault();
    event.stopPropagation();
    if (busy || dragging.current !== null) return;
    const at = event.target instanceof Element ? event.target.closest<HTMLElement>("button:not(:disabled)") : null;
    const anchor = at ?? (event.currentTarget.matches(".bracket-tree-match")
      ? event.currentTarget.querySelector<HTMLElement>("button:not(:disabled)")
      : event.currentTarget);
    if (!anchor) return;
    setContext({
      target: { anchor, x: "clientX" in event ? event.clientX : 0, y: "clientY" in event ? event.clientY : 0 },
      number,
      athlete,
    });
  }

  const contextMatch = context && matches.find((match) => match.number === context.number);
  const contextPerson = context?.athlete == null ? null
    : context.athlete === contextMatch?.redId ? contextMatch.red : contextMatch?.blue;
  const contextActions: { label: string; run: () => void }[] = [];
  if (context && contextMatch?.canSwap && !busy) {
    const { number, athlete } = context;
    if (athlete != null) {
      const first = selection?.kind === "swap" ? selection.first : null;
      if (athlete === contextMatch.redId || athlete === contextMatch.blueId) {
        contextActions.push({
          label: t(pressed("swap", athlete) ? "operator.context.clearAthlete" : "operator.context.selectAthlete"),
          run: () => pick("swap", athlete),
        });
        if (first != null && first !== athlete) {
          contextActions.push({
            label: t("secretary.draw.swapAthletes"),
            run: () => apply({ kind: "swap", group: group.id, first, second: athlete }),
          });
        }
      }
    } else if (canMovePair(contextMatch)) {
      if (pairRound === undefined || contextMatch.round === pairRound) {
        contextActions.push({
          label: t(pressed("swapPairs", number) ? "operator.context.clearPair" : "operator.context.selectPair"),
          run: () => pick("swapPairs", number),
        });
        if (selection?.kind === "swapPairs" && selection.first !== number) {
          const { first } = selection;
          contextActions.push({
            label: t("secretary.draw.swapPairs"),
            run: () => apply({ kind: "swapPairs", group: group.id, first, second: number }),
          });
        }
      }
      contextActions.push({
        label: t("secretary.draw.swapColors"),
        run: () => apply({ kind: "swapColors", group: group.id, number }),
      });
    }
  }

  const rounds: { round: number; items: SecretaryMatch[] }[] = [];
  for (const match of matches) {
    const existing = rounds.find((r) => r.round === match.round);
    if (existing) existing.items.push(match);
    else rounds.push({ round: match.round, items: [match] });
  }

  return <div className="bracket-editor" onContextMenu={(event) => event.preventDefault()}>
    <p>{t(hasEditableSlots ? "secretary.draw.editPick" : "secretary.draw.editUnavailable")}</p>
    {matches.length > 0 && <div className="bracket-editor-tree" role="region" aria-label={t("secretary.draw.title")} tabIndex={0}>
      {rounds.map(({ round, items }) => (
        <div className="bracket-tree-round" key={round}>
          <div className="bracket-tree-round-title">{round}</div>
          <div className="bracket-tree-column">
            {items.map((match, index) => {
              const { number, canSwap, redId, blueId } = match;
              const wholePair = canMovePair(match);
              const athlete = (name: string | null, id: number | null | undefined, side: "red" | "blue") => (
                canSwap && id != null && name
                  ? <button type="button" className="bracket-editor-athlete" disabled={busy}
                      data-corner={side} data-drag-from={dragFrom === id || undefined} data-drag-to={dragTo === id || undefined}
                      draggable={!busy} aria-pressed={pressed("swap", id)}
                      aria-label={t("secretary.draw.selectAthlete", { name, side: t(`secretary.draw.${side}`), number })}
                      onClick={() => pick("swap", id)}
                      onContextMenu={(event) => openContext(event, number, id)}
                      onKeyDown={(event) => openContext(event, number, id)}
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
                  : <span className="bracket-tree-slot" data-corner={side}>{name || "—"}</span>
              );
              return (
                <div
                  key={round + "-" + number + "-" + index}
                  ref={number === initialNumber ? initialRow : undefined}
                  className="bracket-tree-match"
                  data-decided={Boolean(match.winner) || undefined}
                  onContextMenu={wholePair ? (event) => openContext(event, number) : undefined}
                  onKeyDown={wholePair ? (event) => openContext(event, number) : undefined}
                >
                  <div className="bracket-tree-match-head">
                    {wholePair ? (
                      <button type="button" className="bracket-tree-bout-btn" disabled={busy || (pairRound !== undefined && pairRound !== round)} aria-pressed={pressed("swapPairs", number)}
                        aria-label={t("secretary.draw.selectPair", { number })}
                        onClick={() => pick("swapPairs", number)}>#{number}</button>
                    ) : (
                      <span className="bracket-tree-bout-num" role="rowheader">{number || "—"}</span>
                    )}
                    {wholePair ? (
                      <button type="button" className="bracket-tree-swap-btn" disabled={busy}
                        aria-label={t("secretary.draw.swapColorsFor", { number })}
                        title={t("secretary.draw.swapColors")}
                        onClick={() => apply({ kind: "swapColors", group: group.id, number })}>
                        {t("secretary.draw.swapColors")}
                      </button>
                    ) : match.winner ? (
                      <span className="bracket-tree-winner">{t("lan.winner")} · {match.winner}</span>
                    ) : null}
                  </div>
                  <div className="bracket-tree-slots">
                    {athlete(match.red, redId, "red")}
                    {athlete(match.blue, blueId, "blue")}
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      ))}
    </div>}
    {hasEditableSlots && <div className="bracket-editor-actions">
      <p role="status">{selection && t("secretary.draw.swapSelected", { count: selection.second === undefined ? 1 : 2 })}</p>
      <button type="button" disabled={busy || selection?.second === undefined} onClick={() => {
        if (selection?.second !== undefined) apply({ kind: selection.kind, group: group.id, first: selection.first, second: selection.second });
      }}>{t(selection?.kind === "swapPairs" ? "secretary.draw.swapPairs" : "secretary.draw.swapAthletes")}</button>
    </div>}
    {lastSwap && <div className="bracket-editor-actions">
      <p role="status">
        {t(`secretary.draw.lastSwap.${lastSwap.kind}`, {
          affected: lastSwap.kind === "athletes" ? lastSwap.athletes?.join(" ↔ ") : lastSwap.bouts?.join(", "),
        })}
        {!lastSwap.canUndo && <small className="bracket-editor-undo-note">{t("secretary.draw.undoLocked")}</small>}
      </p>
      <button type="button" disabled={busy || !lastSwap.canUndo}
        onClick={() => apply({ kind: "undoSwap", group: group.id, revision: lastSwap.revision })}>
        {t("secretary.draw.undoSwap")}
      </button>
    </div>}
    {context && contextMatch && contextActions.length > 0 && (
      <ContextActions target={context.target}
        label={contextPerson || t("operator.bracket.bout", { number: contextMatch.number })}
        actions={contextActions} onClose={() => setContext(null)} />
    )}
  </div>;
}
