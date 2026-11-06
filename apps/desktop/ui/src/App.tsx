import { useEffect, useState } from "react";
import { appVersion } from "./api";

// Product name and version only: all other text belongs in src/locales/.
export default function App() {
  const [version, setVersion] = useState("");
  useEffect(() => {
    appVersion().then(setVersion).catch(() => setVersion(""));
  }, []);
  return (
    <main>
      <h1>ChampTKD</h1>
      <p>{version}</p>
    </main>
  );
}
