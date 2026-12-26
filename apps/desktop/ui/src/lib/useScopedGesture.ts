import { createContext, useContext, useLayoutEffect, useRef, type KeyboardEvent, type MouseEvent, type RefObject } from "react";

/** Covers the operator's clock, penalty keys, judge pads and rule timers together. */
export const OperatorAttempt = createContext("");

/** Native buttons fire on Space release. Remember the attempt at key-down just as for a pointer.
 * Keep an invalidated press until the click arrives: otherwise a late Space click (detail 0)
 * is indistinguishable from a legitimate activation by assistive technology. */
export function useScopedGesture(scope = "", stream?: RefObject<number>) {
  const attempt = useContext(OperatorAttempt);
  const press = useRef<{ id: string; generation: number; keyboard: boolean; stale: boolean } | null>(null);
  const last = useRef<{ id: string; time: number } | null>(null);
  useLayoutEffect(() => {
    if (press.current) press.current.stale = true;
    last.current = null;
  }, [scope, attempt]);

  return (id: string, action: () => void, guardDoubleTap = false) => ({
    onPointerDown: () => {
      press.current = { id, generation: stream?.current ?? 0, keyboard: false, stale: false };
    },
    onPointerCancel: () => {
      press.current = null;
    },
    onKeyDown: (event: KeyboardEvent<HTMLButtonElement>) => {
      if (event.key !== " " && event.key !== "Enter") return;
      if (event.repeat) {
        event.preventDefault();
        return;
      }
      press.current = { id, generation: stream?.current ?? 0, keyboard: true, stale: false };
    },
    onClick: (event: MouseEvent<HTMLButtonElement>) => {
      const current = press.current;
      press.current = null;
      const pointer = event.detail > 0;
      if (pointer || current?.keyboard) {
        if (!current || current.keyboard === pointer || current.id !== id || current.stale ||
            current.generation !== (stream?.current ?? 0)) return;
      }
      // Two real scoring presses may legitimately be close together. Only debounce
      // identical administrative commands, never a correction or the opposite corner.
      if (guardDoubleTap && pointer && last.current?.id === id &&
          event.timeStamp - last.current.time < 280) return;
      last.current = pointer ? { id, time: event.timeStamp } : null;
      action();
    },
  });
}
