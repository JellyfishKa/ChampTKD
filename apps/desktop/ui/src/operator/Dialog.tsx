import { useEffect, useId, useRef, type ReactNode } from "react";

export interface DialogAction {
  label: string;
  onClick: () => void;
  /** The main choice: blue; a choice that loses something: red. */
  tone?: "main" | "danger";
}

/**
 * A question over the screen: a title, plain words, and big buttons. `Esc` and the first
 * button close it; the first button has the focus, so a stray `Enter` changes nothing.
 */
export function Dialog({
  title,
  children,
  actions,
  onClose,
}: {
  title: string;
  children: ReactNode;
  actions: DialogAction[];
  onClose: () => void;
}) {
  const titleId = useId();
  const first = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    first.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  return (
    <div className="op-dialog-shade">
      <div className="op-dialog" role="dialog" aria-modal="true" aria-labelledby={titleId}>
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
            </button>
          ))}
        </div>
      </div>
    </div>
  );
}
