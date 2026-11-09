import { useEffect, useId, useRef, type ReactNode } from "react";

export interface DialogAction {
  label: string;
  onClick: () => void;
  /** The main choice: blue; a choice that loses something: red. */
  tone?: "main" | "danger";
  /** The key that does the same, shown on the button: `Esc` on the one that closes. */
  hotkey?: string;
}

/**
 * A question over the screen: a title, plain words, and big buttons. `Esc` closes it. The first
 * button gets the focus once, when the dialog opens, so a stray `Enter` changes nothing and a
 * new view of the mat (several a second while a bout runs) never moves it. With `focusFirst`
 * false, a field of the dialog takes the focus instead (its `autoFocus`). `Tab` stays inside;
 * on closing, the focus goes back where it was.
 */
export function Dialog({
  title,
  children,
  actions,
  onClose,
  focusFirst = true,
}: {
  title: string;
  children: ReactNode;
  actions: DialogAction[];
  onClose: () => void;
  focusFirst?: boolean;
}) {
  const titleId = useId();
  const box = useRef<HTMLDivElement>(null);
  const first = useRef<HTMLButtonElement>(null);
  const close = useRef(onClose);
  const focusButton = useRef(focusFirst);

  useEffect(() => {
    close.current = onClose;
  }, [onClose]);

  useEffect(() => {
    const before = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    if (focusButton.current) first.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        close.current();
        return;
      }
      if (e.key !== "Tab" || !box.current) return;
      const stops = [...box.current.querySelectorAll<HTMLElement>("input:not([disabled]), button:not([disabled])")];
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
  }, []);

  return (
    <div className="op-dialog-shade">
      <div ref={box} className="op-dialog" role="dialog" aria-modal="true" aria-labelledby={titleId}>
        <div className="op-dialog-title" id={titleId}>
          {title}
        </div>
        <div className="op-dialog-body">{children}</div>
        <div className="op-dialog-actions">
          {actions.map((a, i) => (
            <button
              key={a.label}
              ref={i === 0 ? first : undefined}
              type="button"
              className={`op-button${a.tone ? ` op-button-${a.tone}` : ""}`}
              onClick={a.onClick}
            >
              {a.label}
              {a.hotkey && <span className="op-key">{a.hotkey}</span>}
            </button>
          ))}
        </div>
      </div>
    </div>
  );
}
