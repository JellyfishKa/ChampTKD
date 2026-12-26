import type { BoardView, DeviceKind, Input, JudgeId, JudgeSource, Side } from "../lib/view";

export type AttendanceStatus = "called" | "present" | "absent";

export interface PhoneAthleteInfo {
  key: string;
  name: string;
  club: string;
  region?: string;
  coach?: string;
  drawNumber?: number | null;
  team?: boolean;
}

export interface PhoneBracketCell {
  number: number | null;
  stage: string;
  state: string;
  redName?: string | null;
  redKey?: string | null;
  blueName?: string | null;
  blueKey?: string | null;
  winner?: Side | null;
  onBoard: boolean;
}

export interface PhoneBracket {
  category: string;
  rounds: PhoneBracketCell[][];
  thirdPlace?: PhoneBracketCell | null;
}

export type PhoneRole =
  | { kind: "judge"; judge: JudgeId }
  | { kind: "timekeeper" }
  | { kind: "callSheet" }
  | { kind: "viewer" };

export interface PhoneCallEntry {
  category: string;
  boutNumber: number | null;
  stage: string;
  redName: string;
  redClub: string;
  redKey?: string;
  blueName: string;
  blueClub: string;
  blueKey?: string;
  onBoard: boolean;
}

export interface PhoneSnapshot {
  bracketRevision?: number;
  boutId?: string;
  attempt?: number | null;
  judgeLocked?: boolean;
  mat: number | null;
  tournament: string;
  deviceKind: DeviceKind | null;
  hybridJudges: JudgeSource[];
  board: BoardView | null;
  boutOnBoard: boolean;
  callSheet: PhoneCallEntry[];
  bracket?: PhoneBracket | null;
  athletes?: PhoneAthleteInfo[];
  attendance?: Record<string, AttendanceStatus>;
  attendanceRevisions?: Record<string, number>;
}

export interface MatBracketReply {
  choices: [string, string][];
  division: string | null;
  bracket: PhoneBracket | null;
  athletes: PhoneAthleteInfo[];
  attendance: Record<string, AttendanceStatus>;
}

export async function fetchJudgeState(token: string): Promise<StateEnvelope | null> {
  const res = await fetch(`/api/state?token=${encodeURIComponent(token)}`, { cache: "no-store" });
  if (!res.ok) return null;
  const data = (await res.json()) as Partial<StateEnvelope> | null;
  if (!data || !data.state || !data.role) return null;
  return data as StateEnvelope;
}

export async function fetchMatBracket(
  token: string,
  division: string | null,
  signal: AbortSignal,
): Promise<MatBracketReply> {
  const res = await fetch("/api/mat-bracket", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ token, division }),
    signal,
    cache: "no-store",
  });
  if (!res.ok) {
    throw new PressRejectedError(res.status === 401 ? "unauthorized" : "network", res.status);
  }
  return res.json() as Promise<MatBracketReply>;
}

export interface PublicMatInfo {
  mat: number | null;
  tournament: string;
  locked: boolean;
  allowTimekeeper: boolean;
  deviceKind: DeviceKind | null;
  occupiedJudges: JudgeId[];
  timekeeperOccupied: boolean;
  hybridJudges: JudgeSource[];
}

export interface StateEnvelope {
  role: PhoneRole;
  allowTimekeeper: boolean;
  state: PhoneSnapshot;
}

export interface JoinReply {
  token: string;
  role: PhoneRole;
  state: PhoneSnapshot;
}

export async function fetchPublicInfo(): Promise<PublicMatInfo> {
  const res = await fetch("/api/info", { cache: "no-store" });
  if (!res.ok) throw new Error("network");
  return (await res.json()) as PublicMatInfo;
}

export async function joinMat(payload: {
  pin: string;
  role: PhoneRole;
  label?: string;
  existingToken?: string;
}): Promise<JoinReply> {
  const res = await fetch("/api/join", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(payload),
  });
  const data = (await res.json().catch(() => ({}))) as JoinReply & { error?: string };
  if (!res.ok) throw new Error(data.error ?? "network");
  return data;
}

export async function leaveMat(token: string): Promise<void> {
  await fetch("/api/leave", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ token }),
  }).catch(() => {});
}

export class PressRejectedError extends Error {
  readonly code: string;
  readonly status: number;

  constructor(code: string, status: number) {
    super(code);
    this.code = code;
    this.status = status;
  }
}

export async function sendPressWithRetry(token: string, seq: number, input: Input, boardAttempt: number): Promise<void> {
  let lastErr: unknown;
  for (let attempt = 0; attempt < 3; attempt++) {
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), 3000);
    try {
      const res = await fetch("/api/press", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ token, seq, input, attempt: boardAttempt }),
        signal: controller.signal,
      });
      if (res.ok) {
        const reply = (await res.json()) as { ok?: boolean; seq?: number };
        if (reply.ok && (reply.seq === undefined || reply.seq === seq)) return;
        throw new Error("invalid_confirmation");
      }
      // 4xx is a definitive refusal from the mat (401/403/409/400) — never retry.
      if (res.status >= 400 && res.status < 500) {
        const body = (await res.json().catch(() => ({}))) as { error?: string };
        const fallback = res.status === 401 ? "unauthorized" : `http_${res.status}`;
        throw new PressRejectedError(body.error ?? fallback, res.status);
      }
      lastErr = new Error(`http_${res.status}`);
    } catch (err) {
      if (err instanceof PressRejectedError) {
        throw err;
      }
      lastErr = err;
    } finally {
      clearTimeout(timer);
    }
    if (attempt < 2) {
      await new Promise((r) => setTimeout(r, 150 * (attempt + 1)));
    }
  }
  throw lastErr ?? new Error("network");
}

export async function setAttendance(
  token: string,
  key: string,
  status: AttendanceStatus | null,
  revision?: number,
  bracketRevision?: number,
): Promise<void> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 4000);
  try {
    const res = await fetch("/api/attendance", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ token, key, status, revision, bracketRevision }),
      signal: controller.signal,
    });
    if (res.ok) return;
    const body = (await res.json().catch(() => ({}))) as { error?: string };
    const fallback = res.status === 401 ? "unauthorized" : `http_${res.status}`;
    throw new PressRejectedError(body.error ?? fallback, res.status);
  } finally {
    clearTimeout(timer);
  }
}

let lastHeartbeatRttMs: number | undefined;

export type HeartbeatStatus = "ok" | "unauthorized" | "transient";

export async function sendHeartbeat(token: string): Promise<HeartbeatStatus> {
  let batteryPct: number | undefined;
  try {
    const nav = navigator as Navigator & { getBattery?: () => Promise<{ level: number }> };
    if (nav.getBattery) {
      const b = await nav.getBattery();
      batteryPct = Math.round(b.level * 100);
    }
  } catch {
    // Battery API is optional.
  }
  const started = performance.now();
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 3000);
  let res: Response;
  try {
    res = await fetch("/api/heartbeat", {
      method: "POST",
      signal: controller.signal,
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        token,
        rttMs: lastHeartbeatRttMs,
        batteryPct,
      }),
    });
  } finally {
    clearTimeout(timer);
  }
  lastHeartbeatRttMs = Math.max(1, Math.round(performance.now() - started));
  if (res.ok) return "ok";
  if (res.status === 401 || res.status === 403) return "unauthorized";
  return "transient";
}

export function vibrate(ms = 22): void {
  try {
    if ("vibrate" in navigator) navigator.vibrate(ms);
  } catch {
    // Haptics unsupported on iOS Safari.
  }
}

export function roleKey(role: PhoneRole): string {
  if (role.kind === "judge") return `judge-${role.judge}`;
  return role.kind;
}
