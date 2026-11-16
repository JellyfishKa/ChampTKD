import { useEffect, useState } from "react";
import { getBoardView, getOperatorView, logUiError, onBoardView, onOperatorView } from "../api";
import type { BoardPresentation } from "../equipment/equipment";
import type { OperatorView } from "./view";

/** The first fetch is tried once more, twice, after this long each. */
export const FETCH_RETRY_DELAY_MS = 500;
const RETRIES = 2;

export interface ViewState<T> {
  /** `null` until the first view arrives. */
  view: T | null;
  /** The first fetch failed every try and no event came: the screen shows this, not a blank. */
  error: boolean;
}

/**
 * Subscribes first, then fetches the current view. A fetch that comes back after an event is
 * dropped: the event is newer than the fetch's answer. A failed fetch is retried; an event
 * ends the retries and clears the error.
 */
function useView<T>(
  subscribe: (handler: (view: T | null) => void) => Promise<() => void>,
  fetchCurrent: () => Promise<T>,
  name: string,
): ViewState<T> {
  const [state, setState] = useState<ViewState<T>>({ view: null, error: false });

  useEffect(() => {
    let active = true;
    let eventSeen = false;
    let unlisten: (() => void) | undefined;
    let timer: ReturnType<typeof setTimeout> | undefined;

    const fail = (what: string, e: unknown) => {
      console.error(`${what} the ${name} view`, e);
      logUiError(`${what} the ${name} view: ${String(e)}`);
    };

    const load = (retriesLeft: number) => {
      fetchCurrent().then(
        (current) => {
          if (active && !eventSeen) setState({ view: current, error: false });
        },
        (e) => {
          if (!active || eventSeen) return;
          if (retriesLeft > 0) {
            timer = setTimeout(() => load(retriesLeft - 1), FETCH_RETRY_DELAY_MS);
          } else {
            fail("Failed to load", e);
            setState((s) => ({ ...s, error: true }));
          }
        },
      );
    };

    const connect = () => { subscribe((next) => {
      if (!active) return;
      eventSeen = true;
      clearTimeout(timer);
      setState({ view: next, error: false });
    })
      .then((stop) => {
        if (!active) {
          stop();
          return;
        }
        unlisten = stop;
        load(RETRIES);
      })
      .catch((e) => {
        fail("Failed to subscribe to", e);
        if (active) {
          setState((s) => ({ ...s, error: true }));
          timer = setTimeout(connect, FETCH_RETRY_DELAY_MS);
        }
      }); };
    connect();

    return () => {
      active = false;
      clearTimeout(timer);
      unlisten?.();
    };
  }, [subscribe, fetchCurrent, name]);

  return state;
}

export function useOperatorView(): ViewState<OperatorView> {
  return useView(onOperatorView, getOperatorView, "operator");
}

export function useBoardView(): ViewState<BoardPresentation> {
  return useView(onBoardView, getBoardView, "board");
}
