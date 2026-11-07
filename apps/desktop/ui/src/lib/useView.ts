import { useEffect, useState } from "react";
import { getBoardView, getOperatorView, logUiError, onBoardView, onOperatorView } from "../api";
import type { BoardView, OperatorView } from "./view";

/**
 * Subscribes first, then fetches the current view. A fetch that comes back after an event is
 * dropped: the event is newer than the fetch's answer. `null` until the first view arrives.
 */
function useView<T>(
  subscribe: (handler: (view: T) => void) => Promise<() => void>,
  fetchCurrent: () => Promise<T>,
  name: string,
): T | null {
  const [view, setView] = useState<T | null>(null);

  useEffect(() => {
    let active = true;
    let eventSeen = false;
    let unlisten: (() => void) | undefined;

    subscribe((next) => {
      if (!active) return;
      eventSeen = true;
      setView(next);
    })
      .then((stop) => {
        if (!active) {
          stop();
          return;
        }
        unlisten = stop;
        return fetchCurrent().then((current) => {
          if (active && !eventSeen) setView(current);
        });
      })
      .catch((e) => {
        console.error(`Failed to load the ${name} view`, e);
        logUiError(`Failed to load the ${name} view: ${String(e)}`);
      });

    return () => {
      active = false;
      unlisten?.();
    };
  }, [subscribe, fetchCurrent, name]);

  return view;
}

export function useOperatorView(): OperatorView | null {
  return useView(onOperatorView, getOperatorView, "operator");
}

export function useBoardView(): BoardView | null {
  return useView(onBoardView, getBoardView, "board");
}
