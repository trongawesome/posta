import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { defineConfig, searchForWorkspaceRoot } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

// The relay version this Posta carries (`VERSION` in the Worker), so the
// browser preview's stand-in relay is never older or newer than the real one.
const workerSource = readFileSync(fileURLToPath(new URL("../../crates/posta-core/relay/worker.ts", import.meta.url)), "utf8");
const relayVersion = Number(/^export const VERSION = (\d+);$/m.exec(workerSource)?.[1]);
if (!Number.isInteger(relayVersion)) throw new Error("relay/worker.ts has no `export const VERSION = <n>;`");

// Tauri expects a fixed port and does not want Vite to clear its output.
export default defineConfig({
  plugins: [react(), tailwindcss()],
  define: { __POSTA_RELAY_VERSION__: JSON.stringify(relayVersion) },
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**"] },
    // The setup guides are imported from docs/guides/steps.json, outside this app.
    fs: { allow: [searchForWorkspaceRoot(process.cwd()), fileURLToPath(new URL("../../docs/guides", import.meta.url))] },
  },
  envPrefix: ["VITE_", "TAURI_ENV_"],
  build: {
    target: "es2022",
  },
});
