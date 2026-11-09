import { useEffect, useRef, type RefObject } from "react";

const STOPS = "button:not([disabled]), select:not([disabled]), input:not([disabled])";

/**
 * The focus of a modal box: the `first` control gets it once, when the box opens, so a stray Enter
 * changes nothing and a new view of the mat (several a second while a bout runs) never moves it;
 * Tab stays inside `box`; Esc calls `onClose` unless `escape` is false (a print dialog is open);
 * on closing, the focus goes back where it was. Attach both refs.
 */
export function useModalFocus<B extends HTMLElement, F extends HTMLElement>(
  onClose: () => void,
  escape = true,
  focusInput = false,
): { box: RefObject<B | null>; first: RefObject<F | null> } {
  const box = useRef<B>(null);
  const first = useRef<F>(null);
  const close = useRef(onClose);
  const escapes = useRef(escape);

  useEffect(() => {
    close.current = onClose;
    escapes.current = escape;
  }, [onClose, escape]);

  useEffect(() => {
    const before = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const input = focusInput ? box.current?.querySelector<HTMLInputElement>("input:not([disabled])") : null;
    (input ?? first.current)?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (escapes.current) close.current();
        return;
      }
      if (e.key !== "Tab" || !box.current) return;
      const stops = [...box.current.querySelectorAll<HTMLElement>(STOPS)];
      if (stops.length === 0) return;
      const at = stops.indexOf(document.activeElement as HTMLElement);
      const next = e.shiftKey ? (at <= 0 ? stops.length - 1 : at - 1) : at === stops.length - 1 ? 0 : at + 1;
      e.preventDefault();
      stops[next].focus();
    };
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("keydown", onKey);
      before?.focus();
    };
  }, [focusInput]);

  return { box, first };
}
