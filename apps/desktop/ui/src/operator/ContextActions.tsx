import { useLayoutEffect, useRef, type KeyboardEvent } from "react";
import "./context-actions.css";

export interface ContextTarget {
  anchor: HTMLElement;
  x: number;
  y: number;
}

interface ContextAction {
  label: string;
  run: () => void;
}

const EDGE = 8;

function menuOrigin(point: number, size: number, viewport: number): number {
  const side = point + size <= viewport - EDGE ? point : point - size;
  return Math.max(EDGE, Math.min(side, viewport - size - EDGE));
}

export function ContextActions({ target, label, actions, emptyLabel, onClose }: {
  target: ContextTarget;
  label: string;
  actions: ContextAction[];
  emptyLabel?: string;
  onClose: () => void;
}) {
  const layer = useRef<HTMLDivElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const nativeFocus = "focusGroup" in HTMLElement.prototype;
  const nativePopover = typeof HTMLElement.prototype.showPopover === "function";
  const { anchor, x, y } = target;

  useLayoutEffect(() => {
    const box = menu.current;
    const overlay = layer.current;
    if (!box || !overlay) return;
    overlay.showPopover?.();
    anchor.setAttribute("data-context-active", "");
    const position = () => {
      const rect = anchor.getBoundingClientRect();
      const keyboard = x === 0 && y === 0;
      box.style.left = `${menuOrigin(keyboard ? rect.left : x, box.offsetWidth, window.innerWidth)}px`;
      box.style.top = `${menuOrigin(keyboard ? rect.bottom : y, box.offsetHeight, window.innerHeight)}px`;
    };
    position();
    (box.querySelector("button") ?? box).focus({ preventScroll: true });
    window.addEventListener("resize", position);
    return () => {
      window.removeEventListener("resize", position);
      anchor.removeAttribute("data-context-active");
      overlay.hidePopover?.();
    };
  }, [anchor, x, y]);

  function dismiss() {
    if (anchor.isConnected) anchor.focus({ preventScroll: true });
    onClose();
  }

  function handleKey(event: KeyboardEvent<HTMLDivElement>) {
    event.stopPropagation();
    if (event.key === "Escape" || event.key === "Tab") {
      // Restore the anchor first so ordinary Tab can continue from its place on the screen.
      if (event.key === "Escape") event.preventDefault();
      dismiss();
      return;
    }
    if (event.repeat && (event.key === "Enter" || event.key === " ")) {
      event.preventDefault();
      return;
    }
    const moves = ["Home", "End", "ArrowDown", "ArrowUp"];
    if (!moves.includes(event.key) || (nativeFocus && event.key.startsWith("Arrow"))) return;
    const items = [...event.currentTarget.querySelectorAll("button")];
    if (!items.length) return;
    event.preventDefault();
    const current = items.indexOf(document.activeElement as HTMLButtonElement);
    const next = event.key === "Home" ? 0 : event.key === "End" ? items.length - 1
      : (current + (event.key === "ArrowUp" ? -1 : 1) + items.length) % items.length;
    items[next].focus();
  }

  return (
    <div ref={layer} popover={nativePopover ? "manual" : undefined} className="context-actions-layer" data-context-actions=""
      onClick={(event) => {
        event.stopPropagation();
        if (event.target === event.currentTarget) dismiss();
      }}
      onContextMenu={(event) => {
        event.preventDefault();
        event.stopPropagation();
        if (event.target === event.currentTarget) dismiss();
      }}>
      <div ref={menu} className="context-actions-menu"
        {...{ focusgroup: "menu nomemory" }}
        role={nativeFocus ? undefined : "menu"} aria-label={label} tabIndex={-1}
        onKeyDown={handleKey}>
        <div className="context-actions-title" aria-hidden="true">{label}</div>
        {actions.length === 0 && <div className="context-actions-empty" role="status">{emptyLabel}</div>}
        {actions.map(({ label: name, run }) => (
          <button key={name} type="button" role={nativeFocus ? undefined : "menuitem"}
            tabIndex={nativeFocus ? undefined : -1}
            onPointerMove={(event) => event.currentTarget.focus({ preventScroll: true })}
            onClick={() => {
              dismiss();
              run();
            }}>
            {name}
          </button>
        ))}
      </div>
    </div>
  );
}
