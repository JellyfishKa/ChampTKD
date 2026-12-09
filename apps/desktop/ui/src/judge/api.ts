import type { BoardView, DeviceKind, Input, JudgeId, JudgeSource } from "../lib/view";

export type PhoneRole =
  | { kind: "judge"; judge: JudgeId }
  | { kind: "timekeeper" }
  | { kind: "callSheet" };

export interface PhoneCallEntry {
  category: string;
  boutNumber: number | null;
  stage: string;
  redName: string;
  redClub: string;
  blueName: string;
  blueClub: string;
  onBoard: boolean;
}

export interface PhoneSnapshot {
  mat: number | null;
  tournament: string;
  deviceKind: DeviceKind | null;
  hybridJudges: JudgeSource[];
  board: BoardView | null;
  boutOnBoard: boolean;
  callSheet: PhoneCallEntry[];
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

export async function sendPressWithRetry(token: string, seq: number, input: Input): Promise<void> {
  let lastErr: unknown;
  for (let attempt = 0; attempt < 3; attempt++) {
    try {
      const res = await fetch("/api/press", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ token, seq, input }),
      });
      if (res.ok) return;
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
    }
    await new Promise((r) => setTimeout(r, 150 * (attempt + 1)));
  }
  throw lastErr ?? new Error("network");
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
  const res = await fetch("/api/heartbeat", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      token,
      rttMs: lastHeartbeatRttMs,
      batteryPct,
    }),
  });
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
