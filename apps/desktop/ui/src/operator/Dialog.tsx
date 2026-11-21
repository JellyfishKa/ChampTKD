import { useId, type ReactNode } from "react";
import { useModalFocus } from "./useModalFocus";
import "./dialog.css";

export interface DialogAction {
  disabled?: boolean;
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
 * new view of the mat (several a second while a bout runs) never moves it. `Tab` stays inside;
 * on closing, the focus goes back where it was (`useModalFocus`).
 */
export function Dialog({
  title,
  children,
  actions,
  onClose,
  focusInput = false,
  wide = false,
}: {
  title: string;
  children: ReactNode;
  actions: DialogAction[];
  onClose: () => void;
  focusInput?: boolean;
  wide?: boolean;
}) {
  const titleId = useId();
  const { box, first } = useModalFocus<HTMLDivElement, HTMLButtonElement>(onClose, true, focusInput);

  return (
    <div className="op-dialog-shade">
      <div ref={box} className={wide ? "op-dialog op-dialog-wide" : "op-dialog"} role="dialog" aria-modal="true" aria-labelledby={titleId}>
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
              disabled={a.disabled}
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
