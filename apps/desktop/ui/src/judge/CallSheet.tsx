import { useState } from "react";
import type ruCopy from "../locales/judge-ru.json";
import {
  setAttendance,
  type AttendanceStatus,
  type PhoneAthleteInfo,
  type PhoneBracket,
  type PhoneBracketCell,
  type PhoneCallEntry,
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

export function AthleteInfoModal({
  selected,
  attendance,
  copy,
  onClose,
}: {
  selected: SelectedAthlete | null;
  attendance: Record<string, AttendanceStatus>;
  copy: Copy;
  onClose: () => void;
}) {
  if (!selected) return null;
  const { athlete, category, boutNumber, stage } = selected;
  const st = attendance[athlete.key];

  return (
    <div
      className="jg-cs-modal-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label={copy.callSheetV2.athleteInfoTitle}
      onClick={onClose}
    >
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
                {stage ? ` (${stage})` : ""}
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
      </div>
    </div>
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
    const stageText = forceStage ?? cell.stage;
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
  if (!open) return null;

  return (
    <div
      className="jg-cs-modal-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label={copy.callSheetV2.tabBracket}
      onClick={onClose}
    >
      <div className="jg-cs-modal" onClick={(e) => e.stopPropagation()}>
        <div className="jg-cs-modal-head">
          <h2>{copy.callSheetV2.tabBracket}</h2>
          <button type="button" className="jg-small-btn" onClick={onClose}>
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
    </div>
  );
}

export function CallSheetView({
  token,
  entries,
  bracket,
  athletes,
  attendance,
  online,
  copy,
  onNotice,
}: {
  token: string;
  entries: PhoneCallEntry[];
  bracket: PhoneBracket | null;
  athletes: PhoneAthleteInfo[];
  attendance: Record<string, AttendanceStatus>;
  online: boolean;
  copy: Copy;
  onNotice: (msg: string) => void;
}) {
  const [tab, setTab] = useState<"call" | "bracket">("call");
  const [selected, setSelected] = useState<SelectedAthlete | null>(null);
  const [busyKey, setBusyKey] = useState<string | null>(null);

  const athleteMap = new Map(athletes.map((a) => [a.key, a]));

  const mark = async (key: string, status: AttendanceStatus | null) => {
    setBusyKey(key);
    try {
      await setAttendance(token, key, status);
    } catch {
      onNotice(copy.errors.network);
    } finally {
      setBusyKey((cur) => (cur === key ? null : cur));
    }
  };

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

  return (
    <div className="jg-cs-wrap">
      <div className="jg-cs-tabs" role="tablist">
        <button
          type="button"
          role="tab"
          aria-selected={tab === "call"}
          className="jg-cs-tab"
          onClick={() => setTab("call")}
        >
          {copy.callSheetV2.tabCall}
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={tab === "bracket"}
          className="jg-cs-tab"
          onClick={() => setTab("bracket")}
        >
          {copy.callSheetV2.tabBracket}
        </button>
      </div>

      <div className="jg-scroll">
        {tab === "bracket" ? (
          <LiveBracketPanel
            bracket={bracket}
            athletes={athletes}
            attendance={attendance}
            copy={copy}
            onSelectAthlete={setSelected}
          />
        ) : entries.length === 0 ? (
          <div className="jg-wait-center">{copy.noBouts}</div>
        ) : (
          <div className="jg-call-list">
            {entries.map((entry, idx) => (
              <article
                key={`${entry.boutNumber ?? idx}-${entry.redName}`}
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
                    {entry.stage ? ` · ${entry.stage}` : ""}
                  </span>
                  <span>{entry.category}</span>
                </div>
                <div className="jg-call-pair">
                  {(["red", "blue"] as const).map((corner) => {
                    const name = corner === "red" ? entry.redName : entry.blueName;
                    const club = corner === "red" ? entry.redClub : entry.blueClub;
                    const key = corner === "red" ? entry.redKey : entry.blueKey;
                    const st = key ? attendance[key] : undefined;
                    const disabled = !online || !key || busyKey === key;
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
                        {key && (
                          <div className="jg-cs-att-row">
                            {(["called", "present", "absent"] as const).map((kind) => (
                              <button
                                key={kind}
                                type="button"
                                className="jg-cs-att-btn"
                                data-kind={kind}
                                data-active={st === kind}
                                disabled={disabled}
                                onClick={() => void mark(key, st === kind ? null : kind)}
                              >
                                {attendanceLabel(kind, copy)}
                              </button>
                            ))}
                          </div>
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
        copy={copy}
        onClose={() => setSelected(null)}
      />
    </div>
  );
}
