import { useEffect, useState } from "react";
import { getBoardView, getOperatorView, logUiError, onBoardView, onOperatorView } from "../api";
import type { BoardPresentation } from "../equipment/equipment";
import type { OperatorView } from "./view";

/** The first fetch is tried once more, twice, after this long each. */
export const FETCH_RETRY_DELAY_MS = 500;
const RETRIES = 2;
export const BOARD_RESYNC_MS = 2000;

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
  resyncAfterSilence?: number,
): ViewState<T> {
  const [state, setState] = useState<ViewState<T>>({ view: null, error: false });

  useEffect(() => {
    let active = true;
    let eventCount = 0;
    let lastEventAt = Date.now();
    let fetching = false;
    let unlisten: (() => void) | undefined;
    let timer: ReturnType<typeof setTimeout> | undefined;

    const fail = (what: string, e: unknown) => {
      console.error(`${what} the ${name} view`, e);
      logUiError(`${what} the ${name} view: ${String(e)}`);
    };

    const load = (retriesLeft?: number) => {
      const before = eventCount;
      fetching = true;
      fetchCurrent().then(
        (current) => {
          if (!active || before !== eventCount) return;
          setState((previous) => resyncAfterSilence && !previous.error &&
              JSON.stringify(previous.view) === JSON.stringify(current)
            ? previous : { view: current, error: false });
        },
        (e) => {
          if (!active || before !== eventCount) return;
          if (retriesLeft !== undefined && retriesLeft > 0) {
            timer = setTimeout(() => load(retriesLeft - 1), FETCH_RETRY_DELAY_MS);
          } else if (retriesLeft === 0) {
            fail("Failed to load", e);
            setState((s) => ({ ...s, error: true }));
          }
        },
      ).finally(() => { fetching = false; });
    };

    const resync = resyncAfterSilence === undefined ? undefined : setInterval(() => {
      if (unlisten && !fetching && Date.now() - lastEventAt >= resyncAfterSilence) load();
    }, resyncAfterSilence);

    const connect = () => { subscribe((next) => {
      if (!active) return;
      eventCount += 1;
      lastEventAt = Date.now();
      clearTimeout(timer);
      setState({ view: next, error: false });
    })
      .then((stop) => {
        if (!active) {
          stop();
          return;
        }
        unlisten = stop;
        if (eventCount === 0) load(RETRIES);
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
      clearInterval(resync);
      unlisten?.();
    };
  }, [subscribe, fetchCurrent, name, resyncAfterSilence]);

  return state;
}

export function useOperatorView(): ViewState<OperatorView> {
  return useView(onOperatorView, getOperatorView, "operator");
}

export function useBoardView(): ViewState<BoardPresentation> {
  return useView(onBoardView, getBoardView, "board", BOARD_RESYNC_MS);
}
