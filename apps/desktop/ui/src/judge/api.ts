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
      if (res.status === 401 || res.status === 403) {
        const body = (await res.json().catch(() => ({}))) as { error?: string };
        throw new Error(body.error ?? "unauthorized");
      }
      lastErr = new Error(`http_${res.status}`);
    } catch (err) {
      lastErr = err;
      if (err instanceof Error && (err.message === "unauthorized" || err.message === "rachok_controls_timer")) {
        throw err;
      }
    }
    await new Promise((r) => setTimeout(r, 150 * (attempt + 1)));
  }
  throw lastErr ?? new Error("network");
}

let lastHeartbeatRttMs: number | undefined;

export async function sendHeartbeat(token: string): Promise<boolean> {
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
  return res.ok;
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
