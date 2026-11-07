import { useEffect, useRef, useState } from "react";
import { logUiError } from "../api";

interface Result<T> {
  key: string;
  data: T | null;
  failed: boolean;
}

/**
 * Runs `load` for each new `key` and gives its answer: `data` is `null` while the answer for the
 * current `key` is on its way, and `failed` says that it did not come. An answer for an earlier
 * key is dropped.
 */
export function useLoaded<T>(load: () => Promise<T>, key: string): { data: T | null; failed: boolean } {
  const [result, setResult] = useState<Result<T> | null>(null);
  const latest = useRef(load);
  useEffect(() => {
    latest.current = load;
  }, [load]);

  useEffect(() => {
    let active = true;
    latest.current().then(
      (data) => {
        if (active) setResult({ key, data, failed: false });
      },
      (e) => {
        console.error("A print view could not be loaded", e);
        logUiError(`A print view could not be loaded: ${String(e)}`);
        if (active) setResult({ key, data: null, failed: true });
      },
    );
    return () => {
      active = false;
    };
  }, [key]);

  return result && result.key === key ? result : { data: null, failed: false };
}
