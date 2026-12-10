import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import { routeExternalLinks, timeZone } from "./lib/api";
import { applyTheme, followSystemTheme } from "./lib/theme";
import { setZone } from "./lib/zone";
import { loadLanguage } from "./i18n";
import "./index.css";

routeExternalLinks();
applyTheme();
followSystemTheme();

// The time zone Posta plans in, before the first times are shown (the
// computer's if it can't be read).
const zoneLoaded = timeZone()
  .then((s) => setZone(s.zone ? s.effective : null))
  .catch(() => {});

// The interface language's words, so the first paint is already in it.
const languageLoaded = loadLanguage();

Promise.all([zoneLoaded, languageLoaded]).then(() =>
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <App />
    </StrictMode>,
  ),
);
