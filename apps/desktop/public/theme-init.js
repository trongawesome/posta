// The colour theme before anything paints (src/lib/theme.ts keeps it up to
// date). A file rather than an inline script, so the Content-Security-Policy
// (src-tauri/tauri.conf.json) can refuse inline scripts. Loaded without
// `async` or `defer` in <head>, so it runs before the first paint.
(function () {
  var pref = null;
  try {
    pref = localStorage.getItem("posta.theme");
  } catch (e) {}
  var dark = pref === "dark" || (pref !== "light" && window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches);
  if (dark) document.documentElement.classList.add("dark");
  document.documentElement.style.colorScheme = dark ? "dark" : "light";
  // The window colour (src/lib/tint.ts keeps the computed colours for both themes).
  var paint = null;
  try {
    paint = JSON.parse(localStorage.getItem("posta.tint.paint") || "null");
  } catch (e) {}
  var vars = (paint && paint[dark ? "dark" : "light"]) || {};
  for (var k in vars) if (/^--[a-z-]+$/.test(k) && typeof vars[k] === "string") document.documentElement.style.setProperty(k, vars[k]);
  document.documentElement.style.backgroundColor = vars["--color-window"] || (dark ? "#0c0c0c" : "#f2f2f2");
})();
