import { useCallback, useEffect, useRef, useState } from "react";
import type { BoardSide, BoardView, Input, JudgeId, Side, TkButton, TulButton } from "../lib/view";
import ruCopy from "../locales/judge-ru.json";
import enCopy from "../locales/judge-en.json";
import {
  fetchPublicInfo,
  joinMat,
  leaveMat,
  roleKey,
  sendHeartbeat,
  sendPressWithRetry,
  vibrate,
  type PhoneRole,
  type PhoneSnapshot,
  type PublicMatInfo,
  type StateEnvelope,
} from "./api";
import "./judge.css";

type Lang = "ru" | "en";
type Copy = typeof ruCopy;

const STORAGE_TOKEN = "champtkd.phone.token";
const STORAGE_ROLE = "champtkd.phone.role";
const STORAGE_PIN = "champtkd.phone.pin";
const STORAGE_SEQ = "champtkd.phone.seq";
const STORAGE_LANG = "champtkd.phone.lang";

const ALL_JUDGES: JudgeId[] = [1, 2, 3, 4, 5];

function formatText(template: string, vars?: Record<string, string | number>): string {
  if (!vars) return template;
  return Object.entries(vars).reduce(
    (acc, [k, v]) => acc.split(`{{${k}}}`).join(String(v)),
    template,
  );
}

function formatTenths(value: number | null | undefined): string {
  if (value === null || value === undefined) return "—";
  return (value / 10).toFixed(1);
}

function isDuelBoard(board: BoardView | null): board is Extract<BoardView, { red: BoardSide }> {
  return board !== null && "red" in board;
}

export default function JudgeApp() {
  const [lang, setLang] = useState<Lang>(() => {
    try {
      const saved = localStorage.getItem(STORAGE_LANG);
      return saved === "en" ? "en" : "ru";
    } catch {
      return "ru";
    }
  });
  const copy: Copy = lang === "en" ? enCopy : ruCopy;

  const [info, setInfo] = useState<PublicMatInfo | null>(null);
  const [pin, setPin] = useState(() => {
    const fromUrl = new URLSearchParams(window.location.search).get("pin");
    if (fromUrl) return fromUrl.slice(0, 6);
    try {
      return sessionStorage.getItem(STORAGE_PIN) ?? "";
    } catch {
      return "";
    }
  });
  const [label, setLabel] = useState("");
  const [selectedRole, setSelectedRole] = useState<PhoneRole>({ kind: "judge", judge: 1 });
  const [joining, setJoining] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [pollError, setPollError] = useState(false);
  const [confirmLeave, setConfirmLeave] = useState(false);

  const [session, setSession] = useState<{
    token: string;
    role: PhoneRole;
    allowTimekeeper: boolean;
    state: PhoneSnapshot;
  } | null>(null);
  const [online, setOnline] = useState(true);
  const [flashKey, setFlashKey] = useState<string | null>(null);
  const [pressNotice, setPressNotice] = useState<string | null>(null);
  const sseLiveRef = useRef(false);

  const seqRef = useRef<number>((() => {
    try {
      return Number(sessionStorage.getItem(STORAGE_SEQ) ?? "0") || 0;
    } catch {
      return 0;
    }
  })());

  const toggleLang = () => {
    const next: Lang = lang === "ru" ? "en" : "ru";
    setLang(next);
    try {
      localStorage.setItem(STORAGE_LANG, next);
    } catch {
      // ignore storage errors
    }
  };

  // Poll public info while on the join screen.
  useEffect(() => {
    if (session) return;
    let active = true;
    const load = () => {
      void fetchPublicInfo()
        .then((data) => {
          if (!active) return;
          setInfo(data);
          setPollError(false);
          setSelectedRole((cur) => {
            const occupied =
              (cur.kind === "judge" && data.occupiedJudges.includes(cur.judge)) ||
              (cur.kind === "timekeeper" && (!data.allowTimekeeper || data.timekeeperOccupied));
            if (!occupied) return cur;
            const freeJudge = ALL_JUDGES.find((j) => !data.occupiedJudges.includes(j));
            if (freeJudge !== undefined) return { kind: "judge", judge: freeJudge };
            if (data.allowTimekeeper && !data.timekeeperOccupied) return { kind: "timekeeper" };
            return { kind: "callSheet" };
          });
        })
        .catch(() => {
          if (active) setPollError(true);
        });
    };
    load();
    const timer = setInterval(load, 2500);
    return () => {
      active = false;
      clearInterval(timer);
    };
  }, [session]);

  // Auto-rejoin on page reload if sessionStorage has a live token + PIN.
  // Retries on transient network failures so a brief Wi-Fi hiccup does not drop the token.
  useEffect(() => {
    let cancelled = false;
    let timer: ReturnType<typeof setTimeout> | null = null;
    try {
      const savedToken = sessionStorage.getItem(STORAGE_TOKEN);
      const savedRoleRaw = sessionStorage.getItem(STORAGE_ROLE);
      const savedPin = sessionStorage.getItem(STORAGE_PIN);
      if (savedToken && savedRoleRaw && savedPin) {
        const parsedRole = JSON.parse(savedRoleRaw) as PhoneRole;
        const definitiveErrors = new Set([
          "bad_pin",
          "locked",
          "seat_occupied",
          "timekeeper_disabled",
          "unauthorized",
        ]);
        const tryRestore = (attempt: number) => {
          if (cancelled) return;
          void joinMat({ pin: savedPin, role: parsedRole, existingToken: savedToken })
            .then((reply) => {
              if (cancelled) return;
              setSession({
                token: reply.token,
                role: reply.role,
                allowTimekeeper: true,
                state: reply.state,
              });
            })
            .catch((err) => {
              if (cancelled) return;
              const code = err instanceof Error ? err.message : "network";
              if (definitiveErrors.has(code)) {
                try {
                  sessionStorage.removeItem(STORAGE_TOKEN);
                } catch {
                  // ignore
                }
              } else if (attempt < 5) {
                timer = setTimeout(() => tryRestore(attempt + 1), 1000 * (attempt + 1));
              }
            });
        };
        tryRestore(0);
      }
    } catch {
      // ignore
    }
    return () => {
      cancelled = true;
      if (timer) clearTimeout(timer);
    };
  }, []);

  const sessionToken = session?.token ?? null;

  // Screen Wake Lock while connected so the judge's phone never sleeps mid-bout.
  useEffect(() => {
    if (!sessionToken) return;
    let lock: { release: () => Promise<void> } | null = null;
    const acquire = async () => {
      try {
        const nav = navigator as Navigator & {
          wakeLock?: { request: (kind: "screen") => Promise<{ release: () => Promise<void> }> };
        };
        if (nav.wakeLock && document.visibilityState === "visible") {
          lock = await nav.wakeLock.request("screen");
        }
      } catch {
        // Wake Lock not supported or denied.
      }
    };
    void acquire();
    const onVis = () => {
      if (document.visibilityState === "visible") void acquire();
    };
    document.addEventListener("visibilitychange", onVis);
    return () => {
      document.removeEventListener("visibilitychange", onVis);
      void lock?.release().catch(() => {});
    };
  }, [sessionToken]);

  const copyKickedRef = useRef(copy.kicked);
  useEffect(() => {
    copyKickedRef.current = copy.kicked;
  }, [copy.kicked]);

  // SSE live updates + heartbeat while connected.
  useEffect(() => {
    if (!sessionToken) return;
    let active = true;
    sseLiveRef.current = false;
    const es = new EventSource(`/api/events?token=${encodeURIComponent(sessionToken)}`);
    es.onmessage = (event) => {
      if (!active) return;
      try {
        const env = JSON.parse(event.data as string) as StateEnvelope;
        sseLiveRef.current = true;
        setOnline(true);
        setSession((prev) =>
          prev
            ? {
                ...prev,
                role: env.role,
                allowTimekeeper: env.allowTimekeeper,
                state: env.state,
              }
            : null,
        );
      } catch {
        // ignore malformed frame
      }
    };
    es.addEventListener("kicked", () => {
      if (!active) return;
      sseLiveRef.current = false;
      try {
        sessionStorage.removeItem(STORAGE_TOKEN);
      } catch {
        // ignore
      }
      setSession(null);
      setError(copyKickedRef.current);
    });
    es.onerror = () => {
      if (active) {
        sseLiveRef.current = false;
        setOnline(false);
      }
    };

    const hb = setInterval(() => {
      void sendHeartbeat(sessionToken)
        .then((status) => {
          if (!active) return;
          if (status === "unauthorized") {
            sseLiveRef.current = false;
            try {
              sessionStorage.removeItem(STORAGE_TOKEN);
            } catch {
              // ignore
            }
            setSession(null);
            setError(copyKickedRef.current);
          } else if (status === "ok" && sseLiveRef.current) {
            setOnline(true);
          }
          // Transient errors (e.g. 503) never kick the judge or unlock buttons while SSE is down.
        })
        .catch(() => {
          if (active) setOnline(false);
        });
    }, 4000);

    return () => {
      active = false;
      sseLiveRef.current = false;
      es.close();
      clearInterval(hb);
    };
  }, [sessionToken]);

  const handleJoin = async (e: React.FormEvent) => {
    e.preventDefault();
    setJoining(true);
    setError(null);
    try {
      const reply = await joinMat({
        pin: pin.trim(),
        role: selectedRole,
        label: label.trim() || undefined,
      });
      try {
        sessionStorage.setItem(STORAGE_TOKEN, reply.token);
        sessionStorage.setItem(STORAGE_ROLE, JSON.stringify(reply.role));
        sessionStorage.setItem(STORAGE_PIN, pin.trim());
      } catch {
        // ignore
      }
      setSession({
        token: reply.token,
        role: reply.role,
        allowTimekeeper: info?.allowTimekeeper ?? true,
        state: reply.state,
      });
    } catch (err) {
      const code = err instanceof Error ? err.message : "network";
      const mapped = (copy.errors as Record<string, string>)[code] ?? copy.errors.network;
      setError(mapped);
    } finally {
      setJoining(false);
    }
  };

  useEffect(() => {
    if (!confirmLeave) return;
    const t = setTimeout(() => setConfirmLeave(false), 3000);
    return () => clearTimeout(t);
  }, [confirmLeave]);

  const handleLeave = async () => {
    if (!confirmLeave) {
      setConfirmLeave(true);
      return;
    }
    setConfirmLeave(false);
    const token = session?.token;
    setSession(null);
    try {
      sessionStorage.removeItem(STORAGE_TOKEN);
    } catch {
      // ignore
    }
    if (token) await leaveMat(token);
  };

  useEffect(() => {
    if (!pressNotice) return;
    const t = setTimeout(() => setPressNotice(null), 2800);
    return () => clearTimeout(t);
  }, [pressNotice]);

  const sendInput = useCallback(
    (input: Input, keyId: string) => {
      if (!session || !online) return;
      vibrate(22);
      setFlashKey(keyId);
      setTimeout(() => setFlashKey((cur) => (cur === keyId ? null : cur)), 140);
      const seq = ++seqRef.current;
      try {
        sessionStorage.setItem(STORAGE_SEQ, String(seq));
      } catch {
        // ignore
      }
      void sendPressWithRetry(session.token, seq, input).catch((err) => {
        const code = err instanceof Error ? err.message : "network";
        if (code === "unauthorized") {
          try {
            sessionStorage.removeItem(STORAGE_TOKEN);
          } catch {
            // ignore
          }
          setSession(null);
          setError(copyKickedRef.current);
        } else if (
          code === "timekeeper_disabled" ||
          code === "rachok_controls_timer" ||
          code === "judge_seat_mismatch" ||
          code === "read_only_role" ||
          code === "mat_refused"
        ) {
          const msg = (copy.errors as Record<string, string>)[code] ?? copy.errors.mat_refused;
          setPressNotice(msg);
        } else {
          setOnline(false);
        }
      });
    },
    [session, online, copy.errors],
  );

  // ---- Join Screen ----
  if (!session) {
    const matLabel = info?.mat ? formatText(copy.mat, { mat: info.mat }) : copy.matUnknown;
    const selectedOccupied = info
      ? (selectedRole.kind === "judge" && info.occupiedJudges.includes(selectedRole.judge)) ||
        (selectedRole.kind === "timekeeper" && (!info.allowTimekeeper || info.timekeeperOccupied))
      : false;
    return (
      <div className="jg-app">
        <header className="jg-topbar">
          <div className="jg-title-group">
            <strong>{copy.title}</strong>
            <span className="jg-badge">{matLabel}</span>
          </div>
          <button type="button" className="jg-small-btn" onClick={toggleLang}>
            {lang === "ru" ? "EN" : "RU"}
          </button>
        </header>
        <div className="jg-scroll">
          <form className="jg-join-card" onSubmit={(e) => void handleJoin(e)}>
            <div>
              <h1>{copy.chooseRole}</h1>
              {info?.tournament && <p className="jg-join-sub">{info.tournament}</p>}
            </div>
            {info?.locked && <div className="jg-info-banner">{copy.locked}</div>}
            {!info && pollError && !error && (
              <div className="jg-alert" role="alert">
                {copy.errors.network}
              </div>
            )}
            {error && (
              <div className="jg-alert" role="alert">
                {error}
              </div>
            )}
            <div className="jg-role-grid" role="group" aria-label={copy.chooseRole}>
              {ALL_JUDGES.map((judge) => {
                const role: PhoneRole = { kind: "judge", judge };
                const occupied = info?.occupiedJudges.includes(judge) ?? false;
                const hybrid = info?.hybridJudges?.[judge - 1] === "Phone";
                const isSelected = roleKey(selectedRole) === roleKey(role);
                return (
                  <button
                    key={judge}
                    type="button"
                    aria-pressed={isSelected}
                    className="jg-role-btn"
                    data-selected={isSelected}
                    disabled={occupied}
                    onClick={() => setSelectedRole(role)}
                  >
                    <span>{formatText(copy.judge, { n: judge })}</span>
                    {occupied && <span className="jg-role-meta">{copy.occupied}</span>}
                    {!occupied && hybrid && <span className="jg-role-meta">{copy.hybridSlot}</span>}
                  </button>
                );
              })}
              <button
                type="button"
                aria-pressed={selectedRole.kind === "timekeeper"}
                className="jg-role-btn jg-role-btn-wide"
                data-selected={selectedRole.kind === "timekeeper"}
                disabled={info ? !info.allowTimekeeper || info.timekeeperOccupied : false}
                onClick={() => setSelectedRole({ kind: "timekeeper" })}
              >
                <span>{copy.timekeeper}</span>
                {info?.timekeeperOccupied && <span className="jg-role-meta">{copy.occupied}</span>}
              </button>
              <button
                type="button"
                aria-pressed={selectedRole.kind === "callSheet"}
                className="jg-role-btn jg-role-btn-wide"
                data-selected={selectedRole.kind === "callSheet"}
                onClick={() => setSelectedRole({ kind: "callSheet" })}
              >
                <span>{copy.callSheet}</span>
              </button>
            </div>
            <label className="jg-field">
              {copy.pinLabel}
              <input
                className="jg-pin-input"
                type="text"
                inputMode="numeric"
                autoComplete="one-time-code"
                maxLength={6}
                value={pin}
                onChange={(e) => setPin(e.target.value)}
                required
              />
            </label>
            <label className="jg-field">
              {copy.nameLabel}
              <input
                type="text"
                maxLength={32}
                placeholder={copy.namePlaceholder}
                value={label}
                onChange={(e) => setLabel(e.target.value)}
              />
            </label>
            <button
              type="submit"
              className="jg-primary-btn"
              disabled={joining || !pin.trim() || selectedOccupied || Boolean(info?.locked)}
            >
              {joining ? copy.connecting : copy.connect}
            </button>
          </form>
        </div>
      </div>
    );
  }

  // ---- Connected Header ----
  const { role, state } = session;
  const board = state.board;
  const duel = isDuelBoard(board) ? board : null;
  const matText = state.mat ? formatText(copy.mat, { mat: state.mat }) : copy.matUnknown;
  const roleTitle =
    role.kind === "judge"
      ? formatText(copy.judge, { n: role.judge })
      : role.kind === "timekeeper"
        ? copy.timekeeper
        : copy.callSheet;

  return (
    <div className="jg-app">
      <header className="jg-topbar">
        <div className="jg-title-group">
          <span className="jg-badge">
            <span className={`jg-dot${online ? "" : " jg-dot-off"}`} />
            {matText} · {roleTitle}
          </span>
        </div>
        <div className="jg-topbar-actions">
          <button type="button" className="jg-small-btn" onClick={toggleLang}>
            {lang === "ru" ? "EN" : "RU"}
          </button>
          <button
            type="button"
            className={`jg-small-btn${confirmLeave ? " jg-small-btn-danger" : ""}`}
            onClick={() => void handleLeave()}
          >
            {confirmLeave ? copy.leaveConfirm : copy.leave}
          </button>
        </div>
      </header>

      {!online && (
        <div className="jg-alert" role="alert">
          {copy.reconnecting}
        </div>
      )}
      {online && pressNotice && (
        <div className="jg-info-banner" role="status">
          {pressNotice}
        </div>
      )}

      {role.kind === "callSheet" ? (
        <CallSheetView entries={state.callSheet} copy={copy} />
      ) : role.kind === "timekeeper" ? (
        <TimekeeperView
          board={duel}
          deviceKind={state.deviceKind}
          online={online}
          copy={copy}
          onInput={sendInput}
        />
      ) : (
        <JudgeScoringView
          judge={role.judge}
          board={duel}
          online={online}
          copy={copy}
          flashKey={flashKey}
          onInput={sendInput}
        />
      )}
    </div>
  );
}

function BoutStatusBar({ board, copy }: { board: Extract<BoardView, { red: BoardSide }>; copy: Copy }) {
  const timeText = "time" in board ? board.time : board.screen === "tul" ? board.tulName ?? "" : "";
  let stageText = "";
  let paused = false;
  if (board.screen === "sparring") {
    if (board.paused) {
      stageText = copy.paused;
      paused = true;
    } else if (board.inBreak) {
      stageText = copy.break;
      paused = true;
    } else if (board.round.kind === "Extra") {
      stageText = copy.extraRound;
    } else if (board.round.kind === "FirstTechnical") {
      stageText = copy.firstTechnical;
    } else if (board.round.index !== null) {
      stageText = formatText(copy.round, { n: board.round.index });
    }
  } else if (board.screen === "teamSparring") {
    if (board.paused) {
      stageText = copy.paused;
      paused = true;
    } else if (board.inBreak) {
      stageText = copy.break;
      paused = true;
    } else {
      stageText = formatText(copy.boutNum, { n: board.fight });
    }
  } else if (board.screen === "tul") {
    stageText = copy.tulStage[board.stage.stage] ?? board.stage.stage;
  } else if (board.screen === "traditional") {
    stageText = copy.tulStage[board.stage] ?? board.stage;
    paused = board.stage !== "running";
  }

  return (
    <div className="jg-bout-bar">
      <span className={`jg-stage${paused ? " jg-stage-pause" : ""}`}>{stageText}</span>
      <span className="jg-clock">{timeText}</span>
    </div>
  );
}

function JudgeScoringView({
  judge,
  board,
  online,
  copy,
  flashKey,
  onInput,
}: {
  judge: JudgeId;
  board: Extract<BoardView, { red: BoardSide }> | null;
  online: boolean;
  copy: Copy;
  flashKey: string | null;
  onInput: (input: Input, keyId: string) => void;
}) {
  if (!board) {
    return <div className="jg-wait-center">{copy.waitingBout}</div>;
  }

  const isTul = board.screen === "tul" || board.screen === "traditional";
  const isSparring = !isTul;

  if (isSparring && judge === 5) {
    return (
      <>
        <BoutStatusBar board={board} copy={copy} />
        <div className="jg-wait-center">{copy.judge5Sparring}</div>
      </>
    );
  }

  const sparringPaused =
    isSparring && "paused" in board && (board.paused || board.inBreak);
  // In 717 Tul mode Rachok may stay on 0:00 ("ready") or 0:01 while live scoring happens,
  // so only lock phone buttons once the Tul result stage (0:03) or traditional ended screen is reached.
  const tulWaiting =
    board.screen === "tul"
      ? board.stage.stage === "result"
      : board.screen === "traditional"
        ? board.stage === "ended" && board.winner !== null
        : false;
  const blocked = !online || sparringPaused || tulWaiting;

  const sides: { side: Side; data: BoardSide; cls: string; tag: string }[] = [
    { side: "Red", data: board.red, cls: "red", tag: copy.red },
    { side: "Blue", data: board.blue, cls: "blue", tag: copy.blue },
  ];
  const isIndividualTul = board.screen === "tul" && !board.team;
  const tulKeys: { key: TulButton; label: string; undoShort: string }[] = [
    { key: "B1", label: copy.deduct02, undoShort: "0.2" },
    {
      key: "B2",
      label: isIndividualTul ? copy.tulMark : copy.deduct05,
      undoShort: isIndividualTul ? copy.tulMarkShort : "0.5",
    },
    { key: "B3", label: copy.gross, undoShort: "0" },
  ];

  return (
    <>
      <BoutStatusBar board={board} copy={copy} />
      {online && sparringPaused && <div className="jg-info-banner">{copy.pauseLocked}</div>}
      {online && tulWaiting && <div className="jg-info-banner">{copy.tulLocked}</div>}
      <div className="jg-split">
        {sides.map(({ side, data, cls, tag }) => {
          const score = data.cells[judge - 1];
          const scoreDisplay = isTul ? formatTenths(score) : score ?? 0;
          return (
            <section key={side} className={`jg-side jg-side-${cls}`}>
              <div className="jg-side-head">
                <div className="jg-side-tag">{tag}</div>
                <div className="jg-athlete">{data.name}</div>
              </div>
              <div className="jg-score-box">{scoreDisplay}</div>
              {isTul ? (
                <>
                  <div className="jg-pad">
                    {tulKeys.map(({ key, label }) => {
                      const id = `tul-${side}-${key}`;
                      return (
                        <button
                          key={key}
                          type="button"
                          className={`jg-btn jg-btn-${cls} jg-btn-tul`}
                          disabled={blocked}
                          data-flash={flashKey === id}
                          onClick={() =>
                            onInput(
                              { Judge: { judge, button: { Tul: { performer: side, button: key } } } },
                              id,
                            )
                          }
                        >
                          {label}
                        </button>
                      );
                    })}
                  </div>
                  <div className="jg-undo-row">
                    {tulKeys.map(({ key, label, undoShort }) => (
                      <button
                        key={key}
                        type="button"
                        className="jg-btn-undo"
                        disabled={blocked}
                        aria-label={`${copy.undo} ${label}`}
                        onClick={() =>
                          onInput(
                            { Judge: { judge, button: { TulCancel: { performer: side, button: key } } } },
                            `tul-cancel-${side}-${key}`,
                          )
                        }
                      >
                        ↶ {undoShort}
                      </button>
                    ))}
                  </div>
                </>
              ) : (
                <>
                  <div className="jg-pad">
                    {[1, 2, 3].map((val) => {
                      const id = `pt-${side}-${val}`;
                      return (
                        <button
                          key={val}
                          type="button"
                          className={`jg-btn jg-btn-${cls}`}
                          disabled={blocked}
                          data-flash={flashKey === id}
                          onClick={() =>
                            onInput(
                              { Judge: { judge, button: { Point: { side, value: val } } } },
                              id,
                            )
                          }
                        >
                          +{val}
                        </button>
                      );
                    })}
                  </div>
                  <button
                    type="button"
                    className="jg-btn-undo"
                    disabled={blocked}
                    onClick={() =>
                      onInput(
                        { Judge: { judge, button: { Cancel: { side, value: 1 } } } },
                        `cancel-${side}-1`,
                      )
                    }
                  >
                    −1 {copy.undo}
                  </button>
                </>
              )}
            </section>
          );
        })}
      </div>
    </>
  );
}

function TimekeeperView({
  board,
  deviceKind,
  online,
  copy,
  onInput,
}: {
  board: Extract<BoardView, { red: BoardSide }> | null;
  deviceKind: PhoneSnapshot["deviceKind"];
  online: boolean;
  copy: Copy;
  onInput: (input: Input, keyId: string) => void;
}) {
  const [confirmStop, setConfirmStop] = useState(false);
  useEffect(() => {
    if (!confirmStop) return;
    const t = setTimeout(() => setConfirmStop(false), 3000);
    return () => clearTimeout(t);
  }, [confirmStop]);

  const blocked = deviceKind === "Hardware" || !online;
  const pressTk = (btn: TkButton) => onInput({ Timekeeper: btn }, `tk-${btn}`);
  const handleStop = () => {
    if (!confirmStop) {
      setConfirmStop(true);
      return;
    }
    setConfirmStop(false);
    pressTk("Stop");
  };
  const pressPen = (side: Side, kind: "Remark" | "Warning", cancel: boolean) =>
    onInput({ Penalty: { side, kind, cancel } }, `pen-${side}-${kind}-${String(cancel)}`);

  return (
    <>
      {board && <BoutStatusBar board={board} copy={copy} />}
      <div className="jg-tk-body">
        {deviceKind === "Hardware" && <div className="jg-info-banner">{copy.rachokControlsTimer}</div>}
        {!board && <div className="jg-info-banner">{copy.waitingBout}</div>}
        <div className="jg-tk-main">
          <button
            type="button"
            className="jg-tk-btn jg-tk-start"
            disabled={blocked || !board}
            onClick={() => {
              setConfirmStop(false);
              pressTk("Start");
            }}
          >
            {copy.start}
          </button>
          <button
            type="button"
            className="jg-tk-btn jg-tk-pause"
            disabled={blocked || !board}
            onClick={() => {
              setConfirmStop(false);
              pressTk("Pause");
            }}
          >
            {copy.pause}
          </button>
          <button
            type="button"
            className="jg-tk-btn jg-tk-stop"
            disabled={blocked || !board}
            onClick={handleStop}
          >
            {confirmStop ? copy.stopConfirm : copy.stop}
          </button>
        </div>
        <div className="jg-tk-pauses">
          <button type="button" className="jg-tk-sec" disabled={blocked || !board} onClick={() => pressTk("Doctor")}>
            {copy.doctor}
          </button>
          <button type="button" className="jg-tk-sec" disabled={blocked || !board} onClick={() => pressTk("Equipment")}>
            {copy.equipment}
          </button>
          <button type="button" className="jg-tk-sec" disabled={blocked || !board} onClick={() => pressTk("TechPause")}>
            {copy.techPause}
          </button>
          <button
            type="button"
            className="jg-tk-sec"
            disabled={blocked || !board}
            onClick={() => pressTk("FirstTechnical")}
          >
            {copy.firstTechnical}
          </button>
        </div>
        <div className="jg-tk-penalties">
          {(["Red", "Blue"] as const).map((side) => {
            const cls = side === "Red" ? "red" : "blue";
            const sideData = board ? (side === "Red" ? board.red : board.blue) : null;
            return (
              <div key={side} className={`jg-pen-card jg-side-${cls}`}>
                <div className="jg-side-tag">
                  {side === "Red" ? copy.red : copy.blue}
                  {sideData ? ` · ${sideData.remarks}/${sideData.warnings}` : ""}
                </div>
                <div className="jg-pen-row">
                  <button
                    type="button"
                    className={`jg-pen-btn jg-btn-${cls}`}
                    disabled={blocked || !board}
                    onClick={() => pressPen(side, "Remark", false)}
                  >
                    + {copy.remark}
                  </button>
                  <button
                    type="button"
                    className="jg-btn-undo"
                    disabled={blocked || !board}
                    onClick={() => pressPen(side, "Remark", true)}
                  >
                    −
                  </button>
                </div>
                <div className="jg-pen-row">
                  <button
                    type="button"
                    className={`jg-pen-btn jg-btn-${cls}`}
                    disabled={blocked || !board}
                    onClick={() => pressPen(side, "Warning", false)}
                  >
                    + {copy.warning}
                  </button>
                  <button
                    type="button"
                    className="jg-btn-undo"
                    disabled={blocked || !board}
                    onClick={() => pressPen(side, "Warning", true)}
                  >
                    −
                  </button>
                </div>
              </div>
            );
          })}
        </div>
      </div>
    </>
  );
}

function CallSheetView({ entries, copy }: { entries: PhoneSnapshot["callSheet"]; copy: Copy }) {
  return (
    <div className="jg-scroll">
      {entries.length === 0 ? (
        <div className="jg-wait-center">{copy.noBouts}</div>
      ) : (
        <div className="jg-call-list">
          {entries.map((entry, idx) => (
            <article key={`${entry.boutNumber ?? idx}-${entry.redName}`} className="jg-call-card" data-live={entry.onBoard}>
              <div className="jg-call-meta">
                <span>
                  {entry.onBoard ? copy.onBoardNow : entry.boutNumber ? formatText(copy.boutNum, { n: entry.boutNumber }) : ""}
                  {entry.stage ? ` · ${entry.stage}` : ""}
                </span>
                <span>{entry.category}</span>
              </div>
              <div className="jg-call-pair">
                <div className="jg-call-corner">
                  <div className="jg-call-name">{entry.redName}</div>
                  {entry.redClub && <div className="jg-call-club">{entry.redClub}</div>}
                </div>
                <div className="jg-call-corner jg-call-corner-blue">
                  <div className="jg-call-name">{entry.blueName}</div>
                  {entry.blueClub && <div className="jg-call-club">{entry.blueClub}</div>}
                </div>
              </div>
            </article>
          ))}
        </div>
      )}
    </div>
  );
}
