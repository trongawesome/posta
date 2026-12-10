// The interface language's `lang` and `dir` before anything paints, so a
// right-to-left window (Arabic, Hebrew) never starts mirrored the wrong way.
// src/i18n/index.ts loads the words and keeps these up to date; the lists
// below repeat src/i18n/languages.ts (a test keeps them the same). A file
// rather than an inline script, for the Content-Security-Policy.
(function () {
  var codes = ["en", "ar", "bn", "de", "es", "fr", "he", "it", "ja", "ko", "pt", "ru", "tr", "vi", "zh"];
  var rtl = ["ar", "he"];
  var lang = null;
  try {
    lang = localStorage.getItem("posta.language");
  } catch (e) {}
  if (codes.indexOf(lang) < 0) {
    lang = "en";
    var wanted = (navigator.languages && navigator.languages.length ? navigator.languages : [navigator.language || "en"]) || [];
    for (var i = 0; i < wanted.length; i++) {
      var base = String(wanted[i]).toLowerCase().split(/[-_]/)[0];
      if (base === "iw") base = "he";
      if (codes.indexOf(base) >= 0) {
        lang = base;
        break;
      }
    }
  }
  document.documentElement.lang = lang;
  document.documentElement.dir = rtl.indexOf(lang) >= 0 ? "rtl" : "ltr";
})();
