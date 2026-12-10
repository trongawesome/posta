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
  document.documentElement.style.backgroundColor = dark ? "#191918" : "#ffffff";
})();
