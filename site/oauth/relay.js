// Forwards the platform's redirect to Posta's loopback listener.
// Posta puts its local port at the end of `state` (`<random>.<port>`), see
// crates/posta-core/src/connect.rs. The query string is passed on unchanged.
// A separate file (not inline) so the page's Content-Security-Policy can
// allow scripts from this site only (script-src 'self').
(function () {
  var PATH = "/callback";          // oauth::SIGN_IN_PAGE_PATH
  var MIN_PORT = 1024, MAX_PORT = 65535; // oauth::SIGN_IN_PAGE_PORTS
  var query = window.location.search;
  var params = new URLSearchParams(query);
  var state = params.get("state") || "";
  var last = state.split(".").pop();
  var port = /^[0-9]{1,5}$/.test(last) ? parseInt(last, 10) : NaN;
  var target = port >= MIN_PORT && port <= MAX_PORT
    ? "http://127.0.0.1:" + port + PATH + query
    : null;

  function showFallback(text) {
    document.getElementById("title").textContent = "Finish in Posta";
    document.getElementById("msg").textContent = text;
    document.getElementById("addr").textContent = window.location.href;
    document.getElementById("fallback").hidden = false;
  }
  document.getElementById("copy").onclick = function () {
    if (navigator.clipboard) navigator.clipboard.writeText(window.location.href);
  };

  if (!query || !state) {
    showFallback("This page only works as part of signing in from Posta. Start the sign-in from the Posta app.");
    return;
  }
  if (!target) {
    showFallback("This sign-in address does not say where Posta is listening.");
    return;
  }
  // Shown at once, in case the browser stays on this page (it blocks the
  // hop to 127.0.0.1, or Posta is not running). If the browser shows an
  // error page instead, the address in its address bar can be pasted too.
  document.getElementById("addr").textContent = window.location.href;
  document.getElementById("fallback").hidden = false;
  setTimeout(function () {
    showFallback("Posta could not be reached on this computer.");
  }, 4000);
  window.location.replace(target);
})();
