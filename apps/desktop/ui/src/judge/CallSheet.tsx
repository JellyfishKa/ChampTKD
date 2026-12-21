import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import type ruCopy from "../locales/judge-ru.json";
import {
  fetchMatBracket,
  setAttendance,
  PressRejectedError,
  type AttendanceStatus,
  type PhoneAthleteInfo,
  type PhoneBracket,
  type PhoneBracketCell,
  type PhoneCallEntry,
  type MatBracketReply,
} from "./api";
import "./judge-callsheet.css";

type Copy = typeof ruCopy;

interface SelectedAthlete {
  athlete: PhoneAthleteInfo;
  category?: string;
  boutNumber?: number | null;
  stage?: string;
}

function formatText(template: string, vars?: Record<string, string | number>): string {
  if (!vars) return template;
  return Object.entries(vars).reduce(
    (acc, [k, v]) => acc.split(`{{${k}}}`).join(String(v)),
    template,
  );
}

function attendanceLabel(status: AttendanceStatus, copy: Copy): string {
  if (status === "called") return copy.callSheetV2.called;
  if (status === "present") return copy.callSheetV2.present;
  return copy.callSheetV2.absent;
}

interface MarkActions {
  online: boolean;
  busyKeys: Set<string>;
  mark: (key: string, value: AttendanceStatus | null) => Promise<void>;
  error: { key: string; text: string } | null;
}

function MarkButtons({ athleteKey, name, status, copy, actions }: {
  athleteKey: string;
  name: string;
  status?: AttendanceStatus;
  copy: Copy;
  actions: MarkActions;
}) {
  return (
    <div className="jg-cs-att-row" role="group" aria-label={name}>
      {(["called", "present", "absent"] as const).map(kind => (
        <button key={kind} type="button" className="jg-cs-att-btn" data-kind={kind}
          aria-pressed={status === kind} data-active={status === kind}
          disabled={!actions.online || actions.busyKeys.has(athleteKey)}
          onClick={() => void actions.mark(athleteKey, status === kind ? null : kind)}>
          {attendanceLabel(kind, copy)}
        </button>
      ))}
    </div>
  );
}

function stageLabel(stage: string, copy: Copy) {
  return stage === "Final" ? copy.final : stage === "3rd" ? copy.callSheetV2.thirdPlace : stage;
}

function SheetDialog({ label, onClose, children }: {
  label: string;
  onClose: () => void;
  children: ReactNode;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    const node = ref.current;
    if (!node) return;
    const opener = document.activeElement;
    if (node.showModal) node.showModal();
    else node.setAttribute("open", "");
    return () => {
      node.close?.();
      if (opener instanceof HTMLElement && opener.isConnected) opener.focus();
    };
  }, []);
  return (
    <dialog
      ref={ref}
      className="jg-cs-modal-backdrop"
      aria-label={label}
      onKeyDown={(event) => {
        if (event.key !== "Tab") return;
        event.stopPropagation();
        const buttons = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>("button:enabled"));
        const first = buttons[0];
        const last = buttons[buttons.length - 1];
        if (first && last && document.activeElement === (event.shiftKey ? first : last)) {
          event.preventDefault();
          (event.shiftKey ? last : first).focus();
        }
      }}
      onCancel={(event) => {
        event.preventDefault();
        event.stopPropagation();
        onClose();
      }}
      onClick={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      {children}
    </dialog>
  );
}

export function AthleteInfoModal({
  selected,
  attendance,
  actions,
  copy,
  onClose,
}: {
  selected: SelectedAthlete | null;
  attendance: Record<string, AttendanceStatus>;
  actions?: MarkActions;
  copy: Copy;
  onClose: () => void;
}) {
  if (!selected) return null;
  const { athlete, category, boutNumber, stage } = selected;
  const st = attendance[athlete.key];

  return (
    <SheetDialog label={copy.callSheetV2.athleteInfoTitle} onClose={onClose}>
      <div className="jg-cs-modal" onClick={(e) => e.stopPropagation()}>
        <div className="jg-cs-modal-head">
          <h2>{athlete.name}</h2>
          <button type="button" className="jg-small-btn" onClick={onClose}>
            {copy.callSheetV2.close}
          </button>
        </div>
        <dl className="jg-cs-dl">
          {athlete.drawNumber != null && (
            <>
              <dt>{copy.callSheetV2.drawNumber}</dt>
              <dd>{athlete.drawNumber}</dd>
            </>
          )}
          <dt>{copy.callSheetV2.club}</dt>
          <dd>{athlete.club || "—"}</dd>
          {athlete.region && (
            <>
              <dt>{copy.callSheetV2.region}</dt>
              <dd>{athlete.region}</dd>
            </>
          )}
          {athlete.coach && (
            <>
              <dt>{copy.callSheetV2.coach}</dt>
              <dd>{athlete.coach}</dd>
            </>
          )}
          {category && (
            <>
              <dt>{copy.callSheetV2.category}</dt>
              <dd>
                {category}
                {boutNumber ? ` · ${formatText(copy.boutNum, { n: boutNumber })}` : ""}
                {stage ? ` (${stageLabel(stage, copy)})` : ""}
              </dd>
            </>
          )}
          <dt>{copy.callSheetV2.status}</dt>
          <dd>
            {st ? (
              <span className="jg-cs-att-badge" data-status={st}>
                {attendanceLabel(st, copy)}
              </span>
            ) : (
              copy.callSheetV2.statusNone
            )}
          </dd>
        </dl>
        {actions && (
          <>
            <MarkButtons athleteKey={athlete.key} name={athlete.name} status={st} copy={copy} actions={actions} />
            {actions.error?.key === athlete.key && <p role="alert">{actions.error.text}</p>}
          </>
        )}
      </div>
    </SheetDialog>
  );
}

export function LiveBracketPanel({
  bracket,
  athletes,
  attendance,
  copy,
  onSelectAthlete,
}: {
  bracket: PhoneBracket | null;
  athletes: PhoneAthleteInfo[];
  attendance: Record<string, AttendanceStatus>;
  copy: Copy;
  onSelectAthlete: (sel: SelectedAthlete) => void;
}) {
  if (!bracket) {
    return <div className="jg-wait-center">{copy.callSheetV2.noBracket}</div>;
  }

  const athleteMap = new Map(athletes.map((a) => [a.key, a]));
  const openInfo = (key: string | null | undefined, name: string, cell: PhoneBracketCell) => {
    const found: PhoneAthleteInfo = (key ? athleteMap.get(key) : undefined) ?? {
      key: key ?? name,
      name,
      club: "",
    };
    onSelectAthlete({
      athlete: found,
      category: bracket.category,
      boutNumber: cell.number,
      stage: cell.stage,
    });
  };

  const renderCell = (cell: PhoneBracketCell, keyId: string, forceStage?: string) => {
    const stageText = forceStage ?? stageLabel(cell.stage, copy);
    const isRedWinner = cell.winner === "Red";
    const isBlueWinner = cell.winner === "Blue";
    return (
      <article key={keyId} className="jg-cs-bcell" data-live={cell.onBoard}>
        <div className="jg-cs-bcell-head">
          <span>
            {cell.onBoard
              ? copy.onBoardNow
              : cell.number
                ? formatText(copy.boutNum, { n: cell.number })
                : cell.state === "bye"
                  ? copy.callSheetV2.byeSlot
                  : copy.callSheetV2.waitingSlot}
          </span>
          <span>{stageText}</span>
        </div>
        {(["red", "blue"] as const).map((corner) => {
          const name = corner === "red" ? cell.redName : cell.blueName;
          const key = corner === "red" ? cell.redKey : cell.blueKey;
          const isWinner = corner === "red" ? isRedWinner : isBlueWinner;
          const status = key ? attendance[key] : undefined;
          return (
            <div
              key={corner}
              className={`jg-cs-slot jg-cs-slot-${corner}`}
              data-winner={isWinner}
            >
              {name ? (
                <button
                  type="button"
                  className="jg-cs-name-btn"
                  onClick={() => openInfo(key, name, cell)}
                >
                  {name}
                </button>
              ) : (
                <span className="jg-call-club">{copy.callSheetV2.waitingSlot}</span>
              )}
              <span style={{ display: "flex", gap: "4px", alignItems: "center" }}>
                {status && (
                  <span className="jg-cs-att-badge" data-status={status}>
                    {attendanceLabel(status, copy)}
                  </span>
                )}
                {isWinner && (
                  <span className="jg-cs-att-badge" data-status="present">
                    {copy.callSheetV2.winnerTag}
                  </span>
                )}
              </span>
            </div>
          );
        })}
      </article>
    );
  };

  return (
    <div>
      <div className="jg-cs-bracket-cat">{bracket.category}</div>
      <div className="jg-cs-rounds">
        {bracket.rounds.map((round, rIdx) => (
          <div key={rIdx} className="jg-cs-round-list">
            {round.map((cell, cIdx) => renderCell(cell, `r${rIdx}-${cell.number ?? cIdx}`))}
          </div>
        ))}
        {bracket.thirdPlace && (
          <div className="jg-cs-round-list">
            {renderCell(bracket.thirdPlace, "third", copy.callSheetV2.thirdPlace)}
          </div>
        )}
      </div>
    </div>
  );
}

export function BracketModal({
  open,
  bracket,
  athletes,
  attendance,
  copy,
  onClose,
}: {
  open: boolean;
  bracket: PhoneBracket | null;
  athletes: PhoneAthleteInfo[];
  attendance: Record<string, AttendanceStatus>;
  copy: Copy;
  onClose: () => void;
}) {
  const [selected, setSelected] = useState<SelectedAthlete | null>(null);
  const prevAthletesRef = useRef(athletes);

  useEffect(() => {
    if (prevAthletesRef.current === athletes) return;
    prevAthletesRef.current = athletes;
    setSelected((cur) =>
      cur && !athletes.some((a) => a.key === cur.athlete.key) ? null : cur,
    );
  }, [athletes]);

  if (!open) return null;

  const handleClose = () => {
    setSelected(null);
    onClose();
  };

  return (
    <SheetDialog label={copy.callSheetV2.tabBracket} onClose={handleClose}>
      <div className="jg-cs-modal" onClick={(e) => e.stopPropagation()}>
        <div className="jg-cs-modal-head">
          <h2>{copy.callSheetV2.tabBracket}</h2>
          <button type="button" className="jg-small-btn" onClick={handleClose}>
            {copy.callSheetV2.close}
          </button>
        </div>
        <LiveBracketPanel
          bracket={bracket}
          athletes={athletes}
          attendance={attendance}
          copy={copy}
          onSelectAthlete={setSelected}
        />
      </div>
      <AthleteInfoModal
        selected={selected}
        attendance={attendance}
        copy={copy}
        onClose={() => setSelected(null)}
      />
    </SheetDialog>
  );
}

/** Keep browsing separate from the operator's call list. Scores do not
 * invalidate this request. A queue refresh, transfer or result does. */
function MatBracketBrowser({
  token, revision, online, copy, attendance, onUnauthorized, requested, onRequest,
  actions, authoritative,
}: {
  token: string;
  revision: number;
  actions: MarkActions;
  authoritative: boolean;
  online: boolean;
  copy: Copy;
  attendance: Record<string, AttendanceStatus>;
  onUnauthorized?: () => void;
  requested: string | null;
  onRequest: (division: string | null) => void;
}) {
  const [reply, setReply] = useState<(MatBracketReply & {
    revision: number;
    requested: string | null;
  }) | null>(null);
  const [failed, setFailed] = useState(false);
  const [retry, setRetry] = useState(0);
  const [selected, setSelected] = useState<SelectedAthlete | null>(null);
  const unauthorized = useRef(onUnauthorized);
  useLayoutEffect(() => { unauthorized.current = onUnauthorized; }, [onUnauthorized]);

  useEffect(() => {
    if (!online) return;
    let active = true;
    const controller = new AbortController();
    const timeout = setTimeout(() => controller.abort(), 5000);
    fetchMatBracket(token, requested, controller.signal).then((next) => {
      if (!active) return;
      setFailed(false);
      setReply({ ...next, revision, requested });
      setSelected((prev) => {
        if (!prev) return null;
        const athlete = next.athletes.find((a) => a.key === prev.athlete.key);
        return athlete ? { ...prev, athlete, category: next.bracket?.category } : null;
      });
      if (requested && requested !== next.division) onRequest(null);
    }).catch((error: unknown) => {
      if (!active) return;
      if (error instanceof PressRejectedError && error.code === "unauthorized") {
        unauthorized.current?.();
        return;
      }
      setFailed(true);
    }).finally(() => clearTimeout(timeout));
    return () => {
      active = false;
      clearTimeout(timeout);
      controller.abort();
    };
  }, [online, token, revision, requested, retry, onRequest]);

  const labels = copy.callSheetV2;
  // Current servers stream all marks for this mat, including removals. Never
  // revive a cleared mark from an older bracket response.
  const marks = authoritative ? attendance : { ...reply?.attendance, ...attendance };
  const switching = !reply || reply.revision !== revision || reply.requested !== requested;
  return (
    <>
      {reply && reply.choices.length > 0 && (
        <label className="jg-cs-category">
          {labels.matCategories}
          <select
            value={requested ?? ""}
            disabled={!online}
            onChange={(event) => {
              setSelected(null);
              setFailed(false);
              onRequest(event.target.value || null);
            }}
          >
            <option value="">{labels.followMat}</option>
            {reply.choices.map(([id, name]) => <option key={id} value={id}>{name}</option>)}
          </select>
        </label>
      )}
      {failed ? (
        <div role="alert" className="jg-cs-hint">
          {labels.loadFailed}{" "}
          <button type="button" className="jg-small-btn" disabled={!online}
            onClick={() => { setFailed(false); setRetry((value) => value + 1); }}>
            {labels.retry}
          </button>
        </div>
      ) : switching ? (
        <p role="status" className="jg-cs-hint">{online ? labels.loading : copy.reconnecting}</p>
      ) : (
        <LiveBracketPanel bracket={reply.bracket} athletes={reply.athletes}
          attendance={marks} copy={copy} onSelectAthlete={setSelected} />
      )}
      <AthleteInfoModal selected={failed || switching ? null : selected} attendance={marks} copy={copy}
        actions={actions}
        onClose={() => setSelected(null)} />
    </>
  );
}

export function CallSheetView({
  readOnly = false,
  bracketRevision,
  attendanceRevisions,
  token,
  entries,
  bracket,
  athletes,
  attendance,
  online,
  copy,
  onNotice,
  onUnauthorized,
}: {
  readOnly?: boolean;
  bracketRevision?: number;
  attendanceRevisions?: Record<string, number>;
  token: string;
  entries: PhoneCallEntry[];
  bracket: PhoneBracket | null;
  athletes: PhoneAthleteInfo[];
  attendance: Record<string, AttendanceStatus>;
  online: boolean;
  copy: Copy;
  onNotice: (msg: string | null) => void;
  onUnauthorized?: () => void;
}) {
  const [tab, setTab] = useState<"call" | "bracket">("call");
  const [categoryFilter, setCategoryFilter] = useState<string>("");
  const [missingOnly, setMissingOnly] = useState(false);
  const [requested, setRequested] = useState<string | null>(null);
  const [selected, setSelected] = useState<SelectedAthlete | null>(null);
  const [busyKeys, setBusyKeys] = useState<Set<string>>(() => new Set());
  const [markError, setMarkError] = useState<MarkActions["error"]>(null);
  const prevAthletesRef = useRef(athletes);
  const activeToken = useRef<string | null>(null);

  useLayoutEffect(() => {
    activeToken.current = token;
    return () => { activeToken.current = null; };
  }, [token]);

  useEffect(() => {
    if (prevAthletesRef.current === athletes) return;
    prevAthletesRef.current = athletes;
    setSelected((cur) =>
      cur && !athletes.some((a) => a.key === cur.athlete.key) ? null : cur,
    );
  }, [athletes]);

  const athleteMap = new Map(athletes.map((a) => [a.key, a]));

  const mark = async (key: string, status: AttendanceStatus | null) => {
    if (!online || readOnly || busyKeys.has(key)) return;
    setMarkError(null);
    onNotice(null);
    setBusyKeys((cur) => {
      const next = new Set(cur);
      next.add(key);
      return next;
    });
    try {
      await setAttendance(token, key, status, attendanceRevisions ? attendanceRevisions[key] ?? 0 : undefined, bracketRevision);
    } catch (error) {
      // A late response from a previous login must not affect its replacement.
      if (activeToken.current !== token) return;
      if (error instanceof PressRejectedError && error.code === "unauthorized") {
        onUnauthorized?.();
      } else {
        const code = error instanceof PressRejectedError ? error.code : "";
        const text = code === "unknown_athlete" ? copy.rosterChanged
          : code === "attendance_changed" ? copy.attendanceChanged
          : code === "attendance_not_saved" ? copy.attendanceNotSaved
          : copy.errors.network;
        setMarkError({ key, text });
        onNotice(text);
      }
    } finally {
      setBusyKeys((cur) => {
        if (!cur.has(key)) return cur;
        const next = new Set(cur);
        next.delete(key);
        return next;
      });
    }
  };

  const actions = { online, busyKeys, mark, error: markError };
  const openCorner = (
    entry: PhoneCallEntry,
    key: string | undefined,
    name: string,
    club: string,
  ) => {
    const info: PhoneAthleteInfo = (key ? athleteMap.get(key) : undefined) ?? {
      key: key || name,
      name,
      club,
    };
    setSelected({
      athlete: info,
      category: entry.category,
      boutNumber: entry.boutNumber,
      stage: entry.stage,
    });
  };

  const categoriesSummary = Array.from(
    entries.reduce((map, entry) => {
      const cat = entry.category || "—";
      const cur = map.get(cat) ?? { total: 0, unchecked: 0 };
      cur.total += 1;
      const redOk = entry.redKey ? attendance[entry.redKey] === "present" : true;
      const blueOk = entry.blueKey ? attendance[entry.blueKey] === "present" : true;
      if (!redOk || !blueOk) cur.unchecked += 1;
      map.set(cat, cur);
      return map;
    }, new Map<string, { total: number; unchecked: number }>()),
  );
  const activeCategoryFilter = categoryFilter && categoriesSummary.some(([cat]) => cat === categoryFilter) ? categoryFilter : "";
  const filteredEntries = entries.filter((entry) => {
    if (activeCategoryFilter && (entry.category || "—") !== activeCategoryFilter) return false;
    if (!missingOnly) return true;
    const redMissing = entry.redKey ? attendance[entry.redKey] !== "present" : false;
    const blueMissing = entry.blueKey ? attendance[entry.blueKey] !== "present" : false;
    return redMissing || blueMissing;
  });
  const missingPairsCount = entries.filter((entry) => {
    const redMissing = entry.redKey ? attendance[entry.redKey] !== "present" : false;
    const blueMissing = entry.blueKey ? attendance[entry.blueKey] !== "present" : false;
    return redMissing || blueMissing;
  }).length;

  return (
    <div className="jg-cs-wrap">
      <div className="jg-cs-tabs" role="tablist" aria-label={copy.callSheet}
        onKeyDown={(event) => {
          if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
          event.preventDefault();
          const next = event.key === "Home" ? "call" : event.key === "End" ? "bracket"
            : tab === "call" ? "bracket" : "call";
          setTab(next);
          event.currentTarget.querySelector<HTMLButtonElement>("#sheet-" + next)?.focus();
        }}>
        <button
          type="button"
          role="tab"
          id="sheet-call"
          aria-controls="sheet-content"
          tabIndex={tab === "call" ? 0 : -1}
          aria-selected={tab === "call"}
          className="jg-cs-tab"
          onClick={() => setTab("call")}
        >
          {copy.callSheetV2.tabCall}
        </button>
        <button
          type="button"
          role="tab"
          id="sheet-bracket"
          aria-controls="sheet-content"
          tabIndex={tab === "bracket" ? 0 : -1}
          aria-selected={tab === "bracket"}
          className="jg-cs-tab"
          onClick={() => setTab("bracket")}
        >
          {copy.callSheetV2.tabBracket}
        </button>
      </div>

      <div className="jg-scroll" role="tabpanel" id="sheet-content" aria-labelledby={"sheet-" + tab}>
        {tab === "call" && entries.length > 0 && (
          <>
            <p className="jg-cs-hint">{readOnly ? copy.viewerHint : copy.markHint}</p>
            <div className="jg-cs-filters">
              {categoriesSummary.length > 1 && (
                <select
                  className="jg-cs-filter-select"
                  aria-label={copy.callSheetV2.matCategories}
                  value={activeCategoryFilter}
                  onChange={(e) => setCategoryFilter(e.target.value)}
                >
                  <option value="">{formatText(copy.callSheetV2.allCategories, { count: categoriesSummary.length })}</option>
                  {categoriesSummary.map(([cat, info]) => (
                    <option key={cat} value={cat}>
                      {cat} ({info.total})
                    </option>
                  ))}
                </select>
              )}
              <button
                type="button"
                className="jg-cs-filter-btn"
                aria-pressed={missingOnly}
                onClick={() => setMissingOnly((v) => !v)}
              >
                {formatText(copy.callSheetV2.missingOnly, { count: missingPairsCount })}
              </button>
            </div>
            {!activeCategoryFilter && categoriesSummary.length > 1 && (
              <div className="jg-cs-cat-strip" aria-label={copy.callSheetV2.matCategories}>
                {categoriesSummary.map(([cat, info]) => (
                  <button
                    key={cat}
                    type="button"
                    className="jg-cs-cat-pill"
                    onClick={() => setCategoryFilter(cat)}
                  >
                    <span className="jg-cs-cat-name">{cat}</span>
                    <span className="jg-cs-cat-count">
                      {info.unchecked > 0
                        ? formatText(copy.callSheetV2.catUnchecked, { total: info.total, unchecked: info.unchecked })
                        : formatText(copy.callSheetV2.catReady, { total: info.total })}
                    </span>
                  </button>
                ))}
              </div>
            )}
          </>
        )}
        {tab === "bracket" && !readOnly && bracketRevision != null ? (
          <MatBracketBrowser token={token} revision={bracketRevision} online={online}
            copy={copy} attendance={attendance} onUnauthorized={onUnauthorized}
            actions={actions} authoritative={attendanceRevisions != null}
            requested={requested} onRequest={setRequested} />
        ) : tab === "bracket" ? (
          <LiveBracketPanel
            bracket={bracket}
            athletes={athletes}
            attendance={attendance}
            copy={copy}
            onSelectAthlete={setSelected}
          />
        ) : entries.length === 0 ? (
          <div className="jg-wait-center">{copy.noBouts}</div>
        ) : filteredEntries.length === 0 ? (
          <div className="jg-wait-center">{copy.callSheetV2.allChecked}</div>
        ) : (
          <div className="jg-call-list">
            {filteredEntries.map((entry, idx) => (
              <article
                key={`${entry.boutNumber ?? idx}-${entry.redKey ?? entry.redName}`}
                className="jg-call-card"
                data-live={entry.onBoard}
              >
                <div className="jg-call-meta">
                  <span>
                    {entry.onBoard
                      ? copy.onBoardNow
                      : entry.boutNumber
                        ? formatText(copy.boutNum, { n: entry.boutNumber })
                        : ""}
                    {entry.stage ? ` · ${stageLabel(entry.stage, copy)}` : ""}
                  </span>
                  <span>{entry.category}</span>
                </div>
                <div className="jg-call-pair">
                  {(["red", "blue"] as const).map((corner) => {
                    const name = corner === "red" ? entry.redName : entry.blueName;
                    const club = corner === "red" ? entry.redClub : entry.blueClub;
                    const key = corner === "red" ? entry.redKey : entry.blueKey;
                    const st = key ? attendance[key] : undefined;
                    return (
                      <div
                        key={corner}
                        className={`jg-call-corner${corner === "blue" ? " jg-call-corner-blue" : ""}`}
                      >
                        <div className="jg-cs-corner-head">
                          <button
                            type="button"
                            className="jg-cs-name-btn"
                            onClick={() => openCorner(entry, key, name, club)}
                          >
                            {name}
                          </button>
                          {st && (
                            <span className="jg-cs-att-badge" data-status={st}>
                              {attendanceLabel(st, copy)}
                            </span>
                          )}
                        </div>
                        {club && <div className="jg-call-club">{club}</div>}
                        {!readOnly && key && (
                          <MarkButtons athleteKey={key} name={name} status={st} copy={copy} actions={actions} />
                        )}
                      </div>
                    );
                  })}
                </div>
              </article>
            ))}
          </div>
        )}
      </div>

      <AthleteInfoModal
        selected={selected}
        attendance={attendance}
        actions={!readOnly && selected && athleteMap.has(selected.athlete.key) ? actions : undefined}
        copy={copy}
        onClose={() => setSelected(null)}
      />
    </div>
  );
}
