import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import { routeExternalLinks } from "./lib/api";
import "./index.css";

routeExternalLinks();

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
