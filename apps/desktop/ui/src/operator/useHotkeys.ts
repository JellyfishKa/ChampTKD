import { useEffect, useRef } from "react";

/** The operator's keys, as the old program had them; each is shown on its button. */
export type Hotkey = "Enter" | "Ctrl+Z" | "F4" | "Space";

/** A field takes its own keys: Enter and Ctrl+Z there are the field's. */
function inField(target: Element | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  return target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName);
}

/** A dialog over the screen has the keys: its buttons answer Enter, and it closes on Esc. */
export function dialogOpen(): boolean {
  return document.querySelector('[aria-modal="true"]') !== null;
}

function hotkeyOf(e: KeyboardEvent): Hotkey | null {
  if (e.key === "Enter" && !e.ctrlKey && !e.altKey && !e.metaKey && !e.shiftKey) return "Enter";
  if ((e.key === " " || e.code === "Space") && !e.ctrlKey && !e.altKey && !e.metaKey && !e.shiftKey) return "Space";
  if (e.key === "F4" && !e.ctrlKey && !e.altKey) return "F4";
  const key = e.key.toLowerCase();
  if ((key === "z" || key === "\u044f") && e.ctrlKey && !e.altKey && !e.shiftKey) {
    return "Ctrl+Z";
  }
  return null;
}

/**
 * Listens for the operator's keys on the window. A held key repeats nothing (`event.repeat` is
 * ignored), and none of them acts while a dialog is open or a field has the focus. Enter is the
 * main action when the page background has focus. Native buttons and links retain their own
 * Enter/Space activation, so navigation never confirms a bout.
 */
export function useHotkeys(handlers: Partial<Record<Hotkey, () => void>>) {
  const current = useRef(handlers);
  useEffect(() => {
    current.current = handlers;
  });

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const key = hotkeyOf(e);
      if (!key) return;
      const handler = current.current[key];
      if (!handler) return;
      if (e.defaultPrevented || dialogOpen() || document.querySelector("[data-context-actions]") ||
          inField(document.activeElement) || inField(e.target as Element | null)) return;
      if ((key === "Enter" || key === "Space") && e.target instanceof Element && e.target.closest("a[href], button, summary")) return;
      e.preventDefault();
      if (e.repeat) return;
      handler();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}
