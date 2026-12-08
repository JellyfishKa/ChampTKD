const STORAGE_KEY = "champtkd.compact";

type Listener = (compact: boolean) => void;
const listeners = new Set<Listener>();

function detectSmallScreen(): boolean {
  if (typeof window === "undefined") return false;
  return (window.innerWidth > 0 && window.innerWidth <= 1366) ||
    (window.innerHeight > 0 && window.innerHeight <= 768);
}

export function getCompact(): boolean {
  try {
    const saved = localStorage.getItem(STORAGE_KEY);
    if (saved === "1" || saved === "true") return true;
    if (saved === "0" || saved === "false") return false;
  } catch {
    // ignore storage errors
  }
  return detectSmallScreen();
}

export function applyCompact(compact: boolean): void {
  if (typeof document !== "undefined") {
    document.documentElement.dataset.compact = compact ? "true" : "false";
  }
}

export function initCompact(): boolean {
  const value = getCompact();
  applyCompact(value);
  return value;
}

export function setCompact(compact: boolean): void {
  try {
    localStorage.setItem(STORAGE_KEY, compact ? "1" : "0");
  } catch {
    // ignore storage errors
  }
  applyCompact(compact);
  for (const fn of listeners) fn(compact);
}

export function subscribeCompact(fn: Listener): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}
