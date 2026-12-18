import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import { routeExternalLinks, saveInterfaceLanguage, timeZone } from "./lib/api";
import { applyTheme, followSystemTheme } from "./lib/theme";
import { applyTextSize, textSizeKeys } from "./lib/textSize";
import { setZone } from "./lib/zone";
import { loadLanguage, shareLanguageWith } from "./i18n";
import "./index.css";

routeExternalLinks();
applyTheme();
followSystemTheme();
applyTextSize();
textSizeKeys();

// The time zone Posta plans in, before the first times are shown (the
// computer's if it can't be read).
const zoneLoaded = timeZone()
  .then((s) => setZone(s.zone ? s.effective : null))
  .catch(() => {});

// The interface language's words, so the first paint is already in it.
const languageLoaded = loadLanguage();
// The tray menu and desktop notifications are written by the app side: keep
// its copy of the choice current.
shareLanguageWith(saveInterfaceLanguage);

Promise.all([zoneLoaded, languageLoaded]).then(() =>
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <App />
    </StrictMode>,
  ),
);
