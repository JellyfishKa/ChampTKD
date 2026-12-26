import { getTournamentBanner } from "../api";

export function validBanner(url: string) {
  return url.length <= 2_000_025 && /^data:image\/(png|jpeg|webp|gif);base64,[A-Za-z0-9+/]+=*$/.test(url);
}

// Keep board permissions read-only. The main window receives the image only on revision changes.
export function followMatBanner() {
  let active = true;
  let revision: string | null = null;
  let timer: ReturnType<typeof setTimeout>;
  async function poll() {
    try {
      const current = await getTournamentBanner(false, revision);
      if (!active || !current) return;
      const { dataUrl, date } = current;
      if (date) localStorage.setItem("champtkd.tournamentDate", date);
      else localStorage.removeItem("champtkd.tournamentDate");
      if (dataUrl && validBanner(dataUrl)) {
        try {
          localStorage.setItem("champtkd.tournamentBanner", dataUrl);
        } catch {
          localStorage.removeItem("champtkd.tournamentBanner");
          localStorage.setItem("champtkd.tournamentBanner", dataUrl);
        }
      } else localStorage.removeItem("champtkd.tournamentBanner");
      revision = current.revision;
    } catch {
      // Offline mats keep their last picture. Retry the same revision when the connection returns.
    } finally {
      if (active) timer = setTimeout(poll, 2500);
    }
  }
  void poll();
  return () => { active = false; clearTimeout(timer); };
}
