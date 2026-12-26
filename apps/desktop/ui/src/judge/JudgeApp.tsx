import { useScopedGesture } from "../lib/useScopedGesture";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { BoardSide, BoardView, Input, JudgeId, Side, TkButton, TulButton } from "../lib/view";
import ruCopy from "../locales/judge-ru.json";
import enCopy from "../locales/judge-en.json";
import {
  fetchJudgeState,
  fetchPublicInfo,
  joinMat,
  leaveMat,
  PressRejectedError,
  roleKey,
  sendHeartbeat,
  sendPressWithRetry,
  vibrate,
  type PhoneRole,
  type PhoneSnapshot,
  type PublicMatInfo,
  type StateEnvelope,
} from "./api";
import { BracketModal, CallSheetView } from "./CallSheet";
import "./judge.css";

type Lang = "ru" | "en";
type Copy = typeof ruCopy;

const STORAGE_TOKEN = "champtkd.phone.token";
const STORAGE_ROLE = "champtkd.phone.role";
const STORAGE_PIN = "champtkd.phone.pin";
const STORAGE_SEQ = "champtkd.phone.seq";
const STORAGE_LANG = "champtkd.phone.lang";
const STORAGE_WAKE_DISMISSED = "champtkd.phone.wakeDismissed";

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

function isDuelBoard(
  board: BoardView | null | undefined,
): board is Extract<BoardView, { red: BoardSide }> {
  return board != null && "red" in board;
}

function boutIdentityKey(board: BoardView | null | undefined): string {
  if (!board) return "";
  if (!isDuelBoard(board)) {
    return "header" in board ? `${board.screen}|${board.header.category}` : board.screen;
  }
  // The clock may change stage without changing the attempt (e.g. 717 Tul 0:00 → 0:01).
  return JSON.stringify([
    board.screen, board.header, board.red.name, board.blue.name,
    board.screen === "teamSparring" ? board.fight : null,
  ]);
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
  const [qrPin] = useState<string | null>(() => {
    const fromUrl = new URLSearchParams(window.location.search).get("pin");
    return fromUrl ? fromUrl.slice(0, 6) : null;
  });
  const qrPinRef = useRef<string | null>(qrPin);
  const [pin, setPin] = useState(() => {
    if (qrPin) return qrPin;
    try {
      return sessionStorage.getItem(STORAGE_PIN) ?? "";
    } catch {
      return "";
    }
  });
  useEffect(() => {
    // Pairing from the QR must not leave the officials’ code in a copied URL.
    const url = new URL(window.location.href);
    if (url.searchParams.has("pin")) {
      url.searchParams.delete("pin");
      window.history.replaceState(window.history.state, "", url);
    }
  }, []);
  const [label, setLabel] = useState("");
  const [selectedRole, setSelectedRole] = useState<PhoneRole>({ kind: "judge", judge: 1 });
  const [joining, setJoining] = useState(false);
  const manualJoinStarted = useRef(false);
  const [error, setError] = useState<string | null>(null);
  const joinError = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (error) joinError.current?.scrollIntoView?.({ block: "nearest" });
  }, [error]);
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
  const flashTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const [pressNotice, setPressNotice] = useState<string | null>(null);
  const [bracketOpen, setBracketOpen] = useState(false);
  const [streamRetry, setStreamRetry] = useState(0);
  const [streamGen, setStreamGen] = useState(0);
  const gestureGenRef = useRef(0);
  const pressQueueRef = useRef({ tail: Promise.resolve() });

  useEffect(() => {
    return () => {
      if (flashTimerRef.current) clearTimeout(flashTimerRef.current);
    };
  }, []);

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
          if (cancelled || manualJoinStarted.current) return;
          void joinMat({ pin: savedPin, role: parsedRole, existingToken: savedToken })
            .then((reply) => {
              if (cancelled || manualJoinStarted.current) return;
              // A valid PIN can open a fresh seat after a server restart.
              try {
                sessionStorage.setItem(STORAGE_TOKEN, reply.token);
              } catch {
                // Storage may be disabled.
              }
              setSession({
                token: reply.token,
                role: reply.role,
                allowTimekeeper: true,
                state: reply.state,
              });
            })
            .catch((err) => {
              if (cancelled || manualJoinStarted.current) return;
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
  const sessionAttempt = session?.state.attempt;
  const boutKey = session?.state.boutId ?? boutIdentityKey(session?.state.board);
  const [deliveryContext, setDeliveryContext] = useState({ sessionToken, boutKey });
  const [delivery, setDelivery] = useState({ pending: 0, unknown: 0 });
  const [showPending, setShowPending] = useState(false);
  const deliveryScope = useRef(0);
  // A pause changes the attempt, but replies already in flight still belong to this bout.
  if (deliveryContext.sessionToken !== sessionToken || deliveryContext.boutKey !== boutKey) {
    setDeliveryContext({ sessionToken, boutKey });
    setDelivery({ pending: 0, unknown: 0 });
    setShowPending(false);
    if (deliveryContext.sessionToken !== sessionToken) {
      setPressNotice(null);
    }
  }
  useLayoutEffect(() => {
    const scope = deliveryScope.current;
    return () => { deliveryScope.current = scope + 1; };
  }, [sessionToken, boutKey]);
  useLayoutEffect(() => {
    // Let the next attempt start immediately without replaying unsent taps from the last one.
    pressQueueRef.current = { tail: Promise.resolve() };
  }, [sessionToken, sessionAttempt, boutKey]);

  // Avoid flashing on normal Wi-Fi. Additional taps must not restart this delay.
  const waiting = delivery.pending > 0;
  if (!waiting && showPending) setShowPending(false);
  useEffect(() => {
    if (!waiting) return;
    const timer = setTimeout(() => setShowPending(true), 350);
    return () => clearTimeout(timer);
  }, [waiting]);

  const [wakeWarning, setWakeWarning] = useState(false);
  const [wakeDismissed, setWakeDismissed] = useState(() => {
    try {
      return sessionStorage.getItem(STORAGE_WAKE_DISMISSED) === "1";
    } catch {
      return false;
    }
  });
  const dismissWakeHint = () => {
    setWakeDismissed(true);
    try {
      sessionStorage.setItem(STORAGE_WAKE_DISMISSED, "1");
    } catch {
      // ignore
    }
  };
  useEffect(() => {
    if (!sessionToken) return;
    let active = true;
    let pending = false;
    let lock: WakeLockSentinel | undefined;
    const acquire = async () => {
      if (document.visibilityState !== "visible" || pending || (lock && !lock.released)) return;
      pending = true;
      try {
        if (!navigator.wakeLock) {
          setWakeWarning(true);
          return;
        }
        const next = await navigator.wakeLock.request("screen");
        if (!active) {
          await next.release();
          return;
        }
        lock = next;
        setWakeWarning(next.released);
        next.addEventListener("release", () => {
          if (active && lock === next) setWakeWarning(true);
        }, { once: true });
      } catch {
        if (active) setWakeWarning(true);
      } finally {
        pending = false;
      }
    };
    void acquire();
    document.addEventListener("visibilitychange", acquire);
    return () => {
      active = false;
      document.removeEventListener("visibilitychange", acquire);
      void lock?.release().catch(() => {});
    };
  }, [sessionToken]);

  const copyKickedRef = useRef(copy.kicked);
  useEffect(() => {
    copyKickedRef.current = copy.kicked;
  }, [copy.kicked]);

  const handleKicked = useCallback(() => {
    try {
      sessionStorage.removeItem(STORAGE_TOKEN);
    } catch {
      // ignore
    }
    setSession(null);
    setBracketOpen(false);
    setConfirmLeave(false);
    setError(copyKickedRef.current);
  }, []);

  // SSE live updates + heartbeat while connected.
  useEffect(() => {
    if (!sessionToken) return;
    let active = true;
    let streamLive = false;
    let lastEventAt = Date.now();
    let lastScopeKey: string | null = null;
    const applyEnvelope = (env: StateEnvelope, fromStream: boolean) => {
      if (!active) return;
      const wasLive = streamLive;
      if (fromStream) {
        streamLive = true;
        lastEventAt = Date.now();
      }
      const nextScopeKey = `${roleKey(env.role)}|${env.state.attempt}|${env.state.board?.screen ?? ""}|${boutIdentityKey(env.state.board)}`;
      if (!wasLive || (lastScopeKey !== null && lastScopeKey !== nextScopeKey)) {
        gestureGenRef.current += 1;
      }
      lastScopeKey = nextScopeKey;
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
    };
    const resync = () => {
      void fetchJudgeState(sessionToken)
        .then((env) => {
          if (env && active) applyEnvelope(env, false);
        })
        .catch(() => {
          // Next heartbeat retries.
        });
    };
    const es = new EventSource(`/api/events?token=${encodeURIComponent(sessionToken)}`);
    es.onmessage = (event) => {
      if (!active) return;
      try {
        applyEnvelope(JSON.parse(event.data as string) as StateEnvelope, true);
      } catch {
        // ignore malformed frame
      }
    };
    es.addEventListener("ping", () => {
      if (!active) return;
      lastEventAt = Date.now();
      if (!streamLive) {
        streamLive = true;
        setOnline(true);
        resync();
      }
    });
    es.addEventListener("kicked", () => {
      if (!active) return;
      streamLive = false;
      handleKicked();
    });
    es.onerror = () => {
      if (active) {
        streamLive = false;
        gestureGenRef.current += 1;
        setOnline(false);
        setStreamGen((n) => n + 1);
      }
    };

    const onVisibility = () => {
      if (active && document.visibilityState === "visible") {
        resync();
        if (es.readyState !== EventSource.OPEN || !streamLive || Date.now() - lastEventAt > 12_000) {
          es.close();
          setStreamRetry((n) => n + 1);
        }
      }
    };
    document.addEventListener("visibilitychange", onVisibility);

    const hb = setInterval(() => {
      void sendHeartbeat(sessionToken)
        .then((status) => {
          if (!active) return;
          if (status === "unauthorized") {
            streamLive = false;
            handleKicked();
          } else if (status === "ok") {
            if (es.readyState === EventSource.CLOSED || !streamLive || Date.now() - lastEventAt > 12_000) {
              es.close();
              resync();
              setStreamRetry((n) => n + 1);
            } else {
              setOnline(true);
            }
          } else {
            setOnline(false);
          }
        })
        .catch(() => {
          if (active) setOnline(false);
        });
    }, 4000);

    return () => {
      active = false;
      document.removeEventListener("visibilitychange", onVisibility);
      es.close();
      clearInterval(hb);
    };
  }, [sessionToken, streamRetry, handleKicked]);

  const handleJoin = async (e: React.FormEvent) => {
    e.preventDefault();
    manualJoinStarted.current = true;
    setJoining(true);
    setError(null);
    try {
      const hideName = selectedRole.kind === "callSheet" || selectedRole.kind === "viewer";
      const reply = await joinMat({
        pin: pin.trim(),
        role: selectedRole,
        label: hideName ? undefined : label.trim() || undefined,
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
    setBracketOpen(false);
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
      const attempt = session.state.attempt;
      if (attempt == null) {
        setPressNotice(copy.errors.stale_attempt);
        return;
      }
      vibrate(22);
      setFlashKey(keyId);
      if (flashTimerRef.current) clearTimeout(flashTimerRef.current);
      flashTimerRef.current = setTimeout(() => {
        flashTimerRef.current = null;
        setFlashKey((cur) => (cur === keyId ? null : cur));
      }, 140);
      const seq = ++seqRef.current;
      try {
        sessionStorage.setItem(STORAGE_SEQ, String(seq));
      } catch {
        // ignore
      }
      const token = session.token;
      const scope = deliveryScope.current;
      setDelivery(prev => ({ ...prev, pending: prev.pending + 1 }));
      const settled = (unknown: boolean) => {
        if (scope !== deliveryScope.current) return;
        setDelivery(prev => ({ pending: prev.pending - 1, unknown: prev.unknown + Number(unknown) }));
      };
      const queue = pressQueueRef.current;
      queue.tail = queue.tail
        .then(() => {
          if (scope !== deliveryScope.current) return;
          if (queue !== pressQueueRef.current) throw new PressRejectedError("stale_attempt", 409);
          return sendPressWithRetry(token, seq, input, attempt);
        })
        .then(() => settled(false))
        .catch((err) => {
          if (scope !== deliveryScope.current) return;
          settled(!(err instanceof PressRejectedError) || err.code === "press_uncertain" || err.code === "press_pending");
          const code = err instanceof Error ? err.message : "network";
          if (code === "unauthorized") {
            handleKicked();
          } else if (err instanceof PressRejectedError) {
            const msg = (copy.errors as Record<string, string>)[code] ?? copy.errors.mat_refused;
            setPressNotice(msg);
            if (code === "stale_attempt") {
              void fetchJudgeState(token)
                .then((env) => {
                  if (env && scope === deliveryScope.current) {
                    setSession((prev) =>
                      prev
                        ? { ...prev, role: env.role, allowTimekeeper: env.allowTimekeeper, state: env.state }
                        : null,
                    );
                    setStreamRetry((n) => n + 1);
                  }
                })
                .catch(() => {});
            }
          } else if (queue === pressQueueRef.current) {
            setOnline(false);
          }
        });
    },
    [session, online, copy.errors, handleKicked],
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
                {info?.timekeeperOccupied ? (
                  <span className="jg-role-meta">{copy.occupied}</span>
                ) : info && !info.allowTimekeeper ? (
                  <span className="jg-role-meta">{copy.timekeeperDisabledBadge}</span>
                ) : null}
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
              <button
                type="button"
                aria-pressed={selectedRole.kind === "viewer"}
                className="jg-role-btn jg-role-btn-wide"
                data-selected={selectedRole.kind === "viewer"}
                onClick={() => {
                  setSelectedRole({ kind: "viewer" });
                  if (qrPinRef.current && pin === qrPinRef.current) {
                    setPin("");
                    qrPinRef.current = null;
                  }
                }}
              >
                <span>{copy.viewer}</span>
              </button>
            </div>
            <label className="jg-field">
              {selectedRole.kind === "viewer" ? copy.pinLabelCoach : copy.pinLabel}
              <input
                className="jg-pin-input"
                type="text"
                inputMode="numeric"
                autoComplete="one-time-code"
                maxLength={6}
                value={pin}
                onChange={(e) => {
                  qrPinRef.current = null;
                  setPin(e.target.value);
                }}
                required
              />
            </label>
            {selectedRole.kind !== "callSheet" && selectedRole.kind !== "viewer" && (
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
            )}
            {error && (
              <div className="jg-alert" role="alert" ref={joinError}>
                {error}
              </div>
            )}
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
  const sourceMissing = role.kind === "judge" && state.deviceKind === "Hardware" &&
    state.hybridJudges[role.judge - 1] !== "Phone";
  const board = state.board;
  const duel = isDuelBoard(board) ? board : null;
  const matText = state.mat ? formatText(copy.mat, { mat: state.mat }) : copy.matUnknown;
  const roleTitle =
    role.kind === "judge"
      ? formatText(copy.judge, { n: role.judge })
      : role.kind === "timekeeper"
        ? copy.timekeeper
        : role.kind === "viewer" ? copy.viewer : copy.callSheet;

  const gestureScope = JSON.stringify([
    sessionToken ?? "",
    boutKey,
    state.attempt ?? null,
    online,
    sourceMissing,
    streamGen,
  ]);

  return (
    <div
      className="jg-app"
      onKeyDownCapture={(e) => {
        if (e.repeat && (e.key === "Enter" || e.key === " ") && e.target instanceof Element && e.target.closest("button")) {
          e.preventDefault();
        }
      }}
    >
      <header className="jg-topbar jg-connected">
        <div className="jg-title-group">
          <span className="jg-badge jg-role-badge">
            <span className={`jg-dot${online ? "" : " jg-dot-off"}`} />
            {matText} · {roleTitle}
          </span>
        </div>
        <div className="jg-topbar-actions">
          {role.kind !== "callSheet" && role.kind !== "viewer" && (
            <button type="button" className="jg-small-btn" onClick={() => setBracketOpen(true)}>
              {copy.callSheetV2.openBracket}
            </button>
          )}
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
        {(role.kind === "judge" || role.kind === "timekeeper") && (
          <div className="jg-delivery" data-warning={delivery.unknown > 0}>
            <span aria-hidden="true" data-reserve={formatText(copy.pressUnknown, { count: 99 })} />
            <span role="status">
              {delivery.unknown > 0
                ? formatText(copy.pressUnknown, { count: delivery.unknown + (showPending ? delivery.pending : 0) })
                : showPending && waiting
                  ? formatText(copy.pressPending, { count: delivery.pending })
                  : online ? copy.online : null}
            </span>
          </div>
        )}
      </header>
      {!online && (
        <div className="jg-alert" role="alert">
          {copy.reconnecting}
        </div>
      )}
      {online && sourceMissing && (
        <div className="jg-alert" role="alert">{copy.errors.source_refused}</div>
      )}
      {online && wakeWarning && !wakeDismissed && (role.kind === "judge" || role.kind === "timekeeper") && (
        <div className="jg-pad-hint jg-wake-hint" role="status">
          <span>{copy.wakeHint}</span>
          <button
            type="button"
            className="jg-hint-dismiss"
            aria-label={copy.dismissHint}
            onClick={dismissWakeHint}
          >
            ×
          </button>
        </div>
      )}
      {online && pressNotice && (
        <div className="jg-info-banner" role="status">
          {pressNotice}
        </div>
      )}

      {role.kind === "callSheet" || role.kind === "viewer" ? (
        <CallSheetView
          key={session.token}
          readOnly={role.kind === "viewer"}
          bracketRevision={state.bracketRevision}
          attendanceRevisions={state.attendanceRevisions}
          token={session.token}
          entries={state.callSheet}
          bracket={state.bracket ?? null}
          athletes={state.athletes ?? []}
          attendance={state.attendance ?? {}}
          online={online}
          copy={copy}
          onNotice={setPressNotice}
          onUnauthorized={handleKicked}
        />
      ) : role.kind === "timekeeper" ? (
        <TimekeeperView
          key={`${boutKey}:${state.attempt}`}
          board={state.attempt == null ? null : duel}
          deviceKind={state.deviceKind}
          allowTimekeeper={session.allowTimekeeper}
          online={online}
          gestureScope={gestureScope}
          gestureGenRef={gestureGenRef}
          copy={copy}
          onInput={sendInput}
        />
      ) : (
        <JudgeScoringView
          judge={role.judge}
          judgeLocked={state.attempt == null || (state.judgeLocked ?? false)}
          board={duel}
          online={online && !sourceMissing}
          gestureScope={gestureScope}
          gestureGenRef={gestureGenRef}
          copy={copy}
          flashKey={flashKey}
          onInput={sendInput}
        />
      )}
      {role.kind !== "callSheet" && role.kind !== "viewer" && (
        <BracketModal
          open={bracketOpen}
          bracket={state.bracket ?? null}
          athletes={state.athletes ?? []}
          attendance={state.attendance ?? {}}
          copy={copy}
          onClose={() => setBracketOpen(false)}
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
  judgeLocked,
  board,
  online,
  gestureScope,
  gestureGenRef,
  copy,
  flashKey,
  onInput,
}: {
  judge: JudgeId;
  judgeLocked: boolean;
  board: Extract<BoardView, { red: BoardSide }> | null;
  online: boolean;
  gestureScope: string;
  gestureGenRef: React.MutableRefObject<number>;
  copy: Copy;
  flashKey: string | null;
  onInput: (input: Input, keyId: string) => void;
}) {
  const bindGesture = useScopedGesture(gestureScope, gestureGenRef);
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
  // so use the mat's lock and retain the result-stage fallback for older snapshots.
  const tulWaiting =
    board.screen === "tul"
      ? board.stage.stage === "result"
      : board.screen === "traditional"
        ? board.stage === "ended" && board.winner !== null
        : false;
  const scoringClosed = judgeLocked || tulWaiting;
  const blocked = !online || sparringPaused || scoringClosed;

  const sides: { side: Side; data: BoardSide; cls: string; tag: string }[] = [
    { side: "Red", data: board.red, cls: "red", tag: copy.red },
    { side: "Blue", data: board.blue, cls: "blue", tag: copy.blue },
  ];
  const isIndividualTul = board.screen === "tul" && !board.team;
  type PadItem = {
    id: string;
    label: string;
    disabled: boolean;
    input: Input;
    undo?: { id: string; label: string; aria: string; input: Input };
  };
  const padFor = (side: Side): PadItem[] =>
    isTul
      ? (
          [
            { key: "B1", label: copy.deduct02, name: copy.deduct02, off: false },
            { key: "B2", label: copy.deduct05, name: copy.deduct05, off: isIndividualTul },
            { key: "B3", label: copy.gross, name: copy.resetLabel, off: false },
          ] as { key: TulButton; label: string; name: string; off: boolean }[]
        ).map(({ key, label, name, off }) => ({
          id: `tul-${side}-${key}`,
          label,
          disabled: off,
          input: { Judge: { judge, button: { Tul: { performer: side, button: key } } } },
          undo: {
            id: `tul-cancel-${side}-${key}`,
            label: `↶ ${key === "B3" ? "0" : label}`,
            aria: `${copy.undo} ${name}`,
            input: { Judge: { judge, button: { TulCancel: { performer: side, button: key } } } },
          },
        }))
      : [1, 2, 3].map((val) => ({
          id: `pt-${side}-${val}`,
          label: `+${val}`,
          disabled: false,
          input: { Judge: { judge, button: { Point: { side, value: val } } } },
        }));

  return (
    <>
      <BoutStatusBar board={board} copy={copy} />
      {online && (sparringPaused || scoringClosed) && (
        <div className="jg-info-banner" role="status">
          {sparringPaused ? copy.pauseLocked : judgeLocked ? copy.judgeLocked : copy.tulLocked}
        </div>
      )}
      {online && isTul && !scoringClosed && (
        <div className="jg-pad-hint" id="tul-pad-hint">
          {isIndividualTul && copy.individualTulHint} {copy.grossHint}
        </div>
      )}
      <div className="jg-split" data-mode={isTul ? "tul" : "sparring"}>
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
              <div className="jg-pad" data-pad={isTul ? "tul" : "sparring"}>
                {padFor(side).map((item) => (
                  <button
                    key={item.id}
                    type="button"
                    className={`jg-btn jg-btn-${cls}`}
                    disabled={blocked || item.disabled}
                    data-pad-off={item.disabled || undefined}
                    aria-label={`${item.label} · ${tag}`}
                    aria-describedby={online && isTul && !scoringClosed ? "tul-pad-hint" : undefined}
                    data-flash={flashKey === item.id}
                    {...bindGesture(item.id, () => onInput(item.input, item.id))}
                  >
                    {item.label}
                  </button>
                ))}
              </div>
              <div className="jg-undo-row">
                {isTul ? (
                  padFor(side).map((item) => (
                    <button
                      key={item.id}
                      type="button"
                      className="jg-btn-undo"
                      disabled={blocked || item.disabled}
                      data-flash={flashKey === item.undo?.id}
                      data-pad-off={item.disabled || undefined}
                      aria-label={`${item.undo?.aria} · ${tag}`}
                      {...bindGesture(item.undo?.id ?? item.id, () => item.undo && onInput(item.undo.input, item.undo.id))}
                    >
                      {item.undo?.label}
                    </button>
                  ))
                ) : (
                  <button
                    type="button"
                    className="jg-btn-undo jg-pad-undo-wide"
                    data-flash={flashKey === `cancel-${side}-1`}
                    aria-label={`${copy.removePoint} · ${tag}`}
                    disabled={blocked}
                    {...bindGesture(`cancel-${side}-1`, () =>
                      onInput(
                        { Judge: { judge, button: { Cancel: { side, value: 1 } } } },
                        `cancel-${side}-1`,
                      ),
                    )}
                  >
                    {copy.removePoint}
                  </button>
                )}
              </div>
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
  allowTimekeeper,
  online,
  gestureScope,
  gestureGenRef,
  copy,
  onInput,
}: {
  board: Extract<BoardView, { red: BoardSide }> | null;
  deviceKind: PhoneSnapshot["deviceKind"];
  allowTimekeeper: boolean;
  online: boolean;
  gestureScope: string;
  gestureGenRef: React.MutableRefObject<number>;
  copy: Copy;
  onInput: (input: Input, keyId: string) => void;
}) {
  const bind = useScopedGesture(gestureScope, gestureGenRef);
  const bindGesture = (id: string, action: () => void) => bind(id, action, true);
  const [stopScope, setStopScope] = useState<string | null>(null);
  const confirmStop = stopScope === gestureScope;
  const blocked = !allowTimekeeper || deviceKind === "Hardware" || !online;
  const canStop = !blocked && !!board;
  if (stopScope !== null && (!canStop || !confirmStop)) setStopScope(null);
  useEffect(() => {
    if (!confirmStop) return;
    const t = setTimeout(() => setStopScope(null), 3000);
    return () => clearTimeout(t);
  }, [confirmStop]);

  const pressTk = (btn: TkButton) => {
    setStopScope(null);
    onInput({ Timekeeper: btn }, `tk-${btn}`);
  };
  const pressPen = (side: Side, kind: "Remark" | "Warning", cancel: boolean) => {
    setStopScope(null);
    onInput({ Penalty: { side, kind, cancel } }, `pen-${side}-${kind}-${String(cancel)}`);
  };

  return (
    <>
      {board && <BoutStatusBar board={board} copy={copy} />}
      <div className="jg-tk-body">
        {!allowTimekeeper && (
          <div className="jg-info-banner" role="status">
            {copy.errors.timekeeper_disabled}
          </div>
        )}
        {allowTimekeeper && deviceKind === "Hardware" && (
          <div className="jg-info-banner">{copy.rachokControlsTimer}</div>
        )}
        {!board && <div className="jg-info-banner">{copy.waitingBout}</div>}
        <div className="jg-tk-main">
          <button
            type="button"
            className="jg-tk-btn jg-tk-start"
            disabled={blocked || !board}
            {...bindGesture("tk-Start", () => pressTk("Start"))}
          >
            {copy.start}
          </button>
          <button
            type="button"
            className="jg-tk-btn jg-tk-pause"
            disabled={blocked || !board}
            {...bindGesture("tk-Pause", () => pressTk("Pause"))}
          >
            {copy.pause}
          </button>
          <button
            type="button"
            className="jg-tk-btn jg-tk-stop"
            disabled={!canStop || confirmStop}
            {...bindGesture("tk-StopAsk", () => setStopScope(gestureScope))}
          >
            {copy.stop}
          </button>
        </div>
        {canStop && (
          <div className="jg-tk-confirm">
            {confirmStop ? (
              <>
                <button type="button" className="jg-tk-btn jg-tk-stop" {...bindGesture("tk-Stop", () => pressTk("Stop"))}>
                  {copy.stopConfirm}
                </button>
                <button type="button" className="jg-tk-sec" onClick={() => setStopScope(null)}>
                  {copy.cancelStop}
                </button>
              </>
            ) : <span>{copy.stopHint}</span>}
          </div>
        )}
        <div className="jg-tk-pauses">
          <button type="button" className="jg-tk-sec" disabled={blocked || !board} {...bindGesture("tk-Doctor", () => pressTk("Doctor"))}>
            {copy.doctor}
          </button>
          <button type="button" className="jg-tk-sec" disabled={blocked || !board} {...bindGesture("tk-Equipment", () => pressTk("Equipment"))}>
            {copy.equipment}
          </button>
          <button type="button" className="jg-tk-sec" disabled={blocked || !board} {...bindGesture("tk-TechPause", () => pressTk("TechPause"))}>
            {copy.techPause}
          </button>
          <button
            type="button"
            className="jg-tk-sec"
            disabled={blocked || !board}
            {...bindGesture("tk-FirstTechnical", () => pressTk("FirstTechnical"))}
          >
            {copy.firstTechnical}
          </button>
        </div>
        <div className="jg-tk-penalties">
          {(["Red", "Blue"] as const).map((side) => {
            const cls = side === "Red" ? "red" : "blue";
            const tag = side === "Red" ? copy.red : copy.blue;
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
                    aria-label={`+ ${copy.remark} · ${tag}`}
                    {...bindGesture(`pen-${side}-Remark-add`, () => pressPen(side, "Remark", false))}
                  >
                    + {copy.remark}
                  </button>
                  <button
                    type="button"
                    className="jg-btn-undo"
                    disabled={blocked || !board}
                    aria-label={`${copy.undo} ${copy.remark} · ${tag}`}
                    {...bindGesture(`pen-${side}-Remark-cancel`, () => pressPen(side, "Remark", true))}
                  >
                    −
                  </button>
                </div>
                <div className="jg-pen-row">
                  <button
                    type="button"
                    className={`jg-pen-btn jg-btn-${cls}`}
                    disabled={blocked || !board}
                    aria-label={`+ ${copy.warning} · ${tag}`}
                    {...bindGesture(`pen-${side}-Warning-add`, () => pressPen(side, "Warning", false))}
                  >
                    + {copy.warning}
                  </button>
                  <button
                    type="button"
                    className="jg-btn-undo"
                    disabled={blocked || !board}
                    aria-label={`${copy.undo} ${copy.warning} · ${tag}`}
                    {...bindGesture(`pen-${side}-Warning-cancel`, () => pressPen(side, "Warning", true))}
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
