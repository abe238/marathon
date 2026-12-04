/* Visit counting for this website (Google Analytics). This file is only on the website: the Marathon app
   and its command line tool do not contain it and send nothing.
   It loads Google's script only on the live site, and not at all when the browser asks not to be tracked
   (Global Privacy Control or Do Not Track) or is driven by automation. Until a real measurement ID replaces
   G-PENDING, it loads nothing. */
(function () {
  var ID = "G-00NVZ2VJSV";
  var LIVE_HOST = "marathon.abediaz.ai";
  if (ID === "G-PENDING") return;
  if (location.hostname !== LIVE_HOST) return;
  if (navigator.webdriver === true) return;
  if (navigator.globalPrivacyControl === true) return;
  if (navigator.doNotTrack === "1" || window.doNotTrack === "1") return;

  window.dataLayer = window.dataLayer || [];
  window.gtag = function () { window.dataLayer.push(arguments); };
  window.gtag("js", new Date());
  window.gtag("config", ID);
  var s = document.createElement("script");
  s.async = true;
  s.src = "https://www.googletagmanager.com/gtag/js?id=" + ID;
  document.head.appendChild(s);

  function send(name, params) { try { window.gtag("event", name, params || {}); } catch (e) {} }

  /* Where on the page something happened: the nearest section, or the header or footer. */
  function place(el) {
    var sec = el.closest("section[id], header, footer, nav");
    if (!sec) return "page";
    return sec.id || sec.tagName.toLowerCase();
  }

  /* Fixed names only: never the copied text itself. */
  var TOOLS = ["curl", "brew", "npx", "uvx", "cargo"];
  var REPO = "https://github.com/abe238/marathon";

  function start() {
    /* Copy buttons on the install options carry a fixed tool name. A hand-selected copy of a command counts too. */
    document.addEventListener("copy", function () {
      var sel = window.getSelection && window.getSelection();
      if (!sel || !sel.anchorNode) return;
      var node = sel.anchorNode.nodeType === 1 ? sel.anchorNode : sel.anchorNode.parentElement;
      var opt = node && node.closest(".opt");
      if (!opt) return;
      var btn = opt.querySelector("[data-copy]");
      var tool = btn ? btn.getAttribute("data-copy") : "other";
      send("copy_install", { command: TOOLS.indexOf(tool) >= 0 ? tool : "other", location: place(opt), via: "select" });
    });
    document.addEventListener("click", function (ev) {
      var t = ev.target;
      if (!t || !t.closest) return;
      var cp = t.closest("[data-copy]");
      if (cp) {
        var tool = cp.getAttribute("data-copy");
        send("copy_install", { command: TOOLS.indexOf(tool) >= 0 ? tool : "other", location: place(cp), via: "button" });
        return;
      }
      var a = t.closest("a[href]");
      if (!a) return;
      var href = a.getAttribute("href");
      if (a.hasAttribute("data-download")) send("download_click", { location: place(a) });
      else if (href === REPO || href.indexOf(REPO + "/") === 0) send("repo_click", { location: place(a) });
    });

    /* Which sections people reach: each one is reported once per page view. */
    if ("IntersectionObserver" in window) {
      var seen = {};
      var io = new IntersectionObserver(function (entries) {
        entries.forEach(function (e) {
          if (!e.isIntersecting || seen[e.target.id]) return;
          seen[e.target.id] = true;
          send("section_view", { section: e.target.id });
        });
      }, { threshold: 0.3 });
      Array.prototype.forEach.call(document.querySelectorAll("section[id]"), function (el) { io.observe(el); });
    }
  }
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", start);
  else start();
})();
