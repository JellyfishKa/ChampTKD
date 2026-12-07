import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./tokens.css";
import { initTheme } from "./lib/theme";
import App from "./App";

initTheme();

// The desktop shell provides its own actions. Keep native editing commands for text fields.
document.addEventListener("contextmenu", (event) => {
  const target = event.target;
  if (target instanceof HTMLElement && (target.isContentEditable || target.closest("input, textarea"))) return;
  event.preventDefault();
});

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
