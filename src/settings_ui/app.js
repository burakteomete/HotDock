// HotDock settings: the side menu, the pages, and the line to the dock.
// The dock (Rust) hears us through chrome.webview.postMessage(JSON text) and answers with
// JSON messages. Kinds we send: ready, drag, minimize, close, open (a GitHub address).
"use strict";

const host = window.chrome && window.chrome.webview;
function send(kind, extra) {
  if (host) host.postMessage(JSON.stringify(Object.assign({ kind }, extra || {})));
}

const ICON = {
  home: '<path d="M3 9.5 10 4l7 5.5V16a1 1 0 0 1-1 1h-3.5v-4.5h-5V17H4a1 1 0 0 1-1-1Z" stroke-linejoin="round"/>',
  dock: '<rect x="2.5" y="12" width="15" height="5" rx="2"/><rect x="5.5" y="4" width="4" height="5.5" rx="1"/><rect x="10.5" y="4" width="4" height="5.5" rx="1"/>',
  behaviour: '<path d="M3 6h14M3 14h14"/><circle cx="7.5" cy="6" r="2" fill="#1C1C20"/><circle cx="12.5" cy="14" r="2" fill="#1C1C20"/>',
  widgets: '<rect x="3" y="3" width="6" height="6" rx="1.5"/><rect x="11" y="3" width="6" height="6" rx="1.5"/><rect x="3" y="11" width="6" height="6" rx="1.5"/><rect x="11" y="11" width="6" height="6" rx="1.5"/>',
  screens: '<rect x="2.5" y="3.5" width="15" height="10" rx="1.5"/><path d="M7 17h6M10 13.5V17"/>',
  themes: '<path d="M10 3s5 5.2 5 8.5a5 5 0 0 1-10 0C5 8.2 10 3 10 3Z" stroke-linejoin="round"/>',
  prefs: '<circle cx="10" cy="10" r="7"/><path d="M3 10h14M10 3c2 2.2 2.8 4.6 2.8 7S12 14.8 10 17c-2-2.2-2.8-4.6-2.8-7S8 5.2 10 3Z"/>',
  about: '<circle cx="10" cy="10" r="7"/><path d="M10 9.2v4.6M10 6.4v.1" stroke-linecap="round"/>',
};
function icon(name, size) {
  const s = size || 18;
  return `<svg aria-hidden="true" width="${s}" height="${s}" viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.6">${ICON[name]}</svg>`;
}
const CHEV_DOWN = '<svg class="chev" aria-hidden="true" width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M2 3.5 5 6.5 8 3.5"/></svg>';
const CHEV_RIGHT = '<svg class="chev" aria-hidden="true" width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 2 6.5 5 3.5 8"/></svg>';

// Every page: its title and how it is drawn. Pages not built yet say so.
const PAGES = {
  home: { title: "Ana sayfa", draw: drawHome },
  dock: { title: "Dock" },
  behaviour: { title: "Davranış" },
  "widgets-dock": { title: "Widget'lar" },
  "widgets-gallery": { title: "Galeri" },
  screens: { title: "Ekranlar" },
  themes: { title: "Temalar" },
  "themes-apps": { title: "Uygulama renkleri" },
  prefs: { title: "Tercihler" },
  about: { title: "Hakkında" },
};

function current() {
  const page = (location.hash || "#home").slice(1);
  return PAGES[page] ? page : "home";
}

function link(page, label, iconName) {
  const here = current() === page;
  return `<a class="nav" href="#${page}"${here ? ' aria-current="page"' : ""}>${icon(iconName)}${label}</a>`;
}
function sub(page, label) {
  const here = current() === page;
  return `<a class="nav sub" href="#${page}"${here ? ' aria-current="page"' : ""}>${label}</a>`;
}
function group(first, label, iconName, children) {
  const open = current().startsWith(first.split("-")[0]);
  if (!open) return `<a class="nav" href="#${first}" aria-expanded="false">${icon(iconName)}${label}${CHEV_RIGHT}</a>`;
  return `<a class="nav group-open" href="#${first}" aria-expanded="true">${icon(iconName)}${label}${CHEV_DOWN}</a>` + children.map(([p, l]) => sub(p, l)).join("");
}
function footLink(page, label) {
  const here = current() === page;
  return `<a class="nav" href="#${page}"${here ? ' aria-current="page"' : ""}>${icon(page, 14)}${label}</a>`;
}

function drawSide() {
  const home = current() === "home";
  document.getElementById("side").innerHTML =
    `<a class="logo" href="#home"${home ? ' aria-current="page"' : ""} aria-label="HotDock: Ana sayfa"><img src="logo.png" alt=""></a>` +
    `<label class="search"><span style="position:absolute;width:1px;height:1px;overflow:hidden;clip:rect(0 0 0 0)">Ayarlarda ara</span><input type="search" placeholder="Ara"></label>` +
    link("home", "Ana sayfa", "home") +
    link("dock", "Dock", "dock") +
    link("behaviour", "Davranış", "behaviour") +
    group("widgets-dock", "Widget'lar", "widgets", [["widgets-dock", "Dock'takiler"], ["widgets-gallery", "Galeri"]]) +
    link("screens", "Ekranlar", "screens") +
    group("themes", "Temalar", "themes", [["themes", "Görünüm"], ["themes-apps", "Uygulama renkleri"]]) +
    `<div class="spacer"></div>` +
    `<div class="foot">${footLink("prefs", "Tercihler")}<span class="bar" aria-hidden="true"></span>${footLink("about", "Hakkında")}</div>`;
}

function draw() {
  const page = current();
  const info = PAGES[page];
  document.title = `HotDock ayarları: ${info.title}`;
  document.getElementById("title").textContent = info.title;
  drawSide();
  const content = document.getElementById("content");
  content.scrollTop = 0;
  if (info.draw) {
    info.draw(content);
  } else {
    content.innerHTML = `<div class="soon"><b>${info.title}</b>Bu sayfa bir sonraki adımda geliyor.</div>`;
  }
}

// ---------------------------------------------------------------- pages

function drawHome(content) {
  content.innerHTML = `
<section class="hero">
<img src="flame.png" alt="">
<div style="flex: 1; min-width: 0">
<div class="title">HotDock açık</div>
<div class="text">Windows görev çubuğunun yerinde. Kapatırsan görev çubuğu ve tepsi hemen geri gelir.</div>
</div>
<button class="sw big" role="switch" aria-checked="true" aria-label="HotDock"><span></span></button>
</section>
<div class="card">
<div class="r"><div class="t">Windows ile başlat<div class="d">Oturum açınca HotDock kendiliğinden gelir.</div></div><button class="sw" role="switch" aria-checked="true" aria-label="Windows ile başlat"><span></span></button></div>
<div class="r"><div class="t">Masaüstü kısayolu</div><button class="btn">Oluştur</button></div>
<div class="r"><div class="t">Başlat menüsü kısayolu</div><button class="btn">Oluştur</button></div>
</div>
<div class="tiles">
<a class="tile" href="#widgets-dock"><b>Widget'ları düzenle</b><span>Ekle, kaldır, sırala; her birinin ayarları.</span></a>
<a class="tile" href="#dock"><b>Dock'un görünümü</b><span>Boyut, cam, karolar, ayraçlar.</span></a>
</div>
<div class="spacer"></div>
<p class="muted">HotDock 0.1.0 · Telemetri yok, güncelleme denetimi yok. İnternete yalnızca açtığın widget'lar çıkar (Claude, GitHub). <a href="https://github.com/burakteomete/HotDock" data-external>Kaynak kodu GitHub'da</a></p>`;
}

// ---------------------------------------------------------------- the window

window.addEventListener("hashchange", () => { draw(); send("shown", { page: current() }); });
if (host) {
  host.addEventListener("message", (event) => {
    const message = event.data || {};
    if (message.kind === "page" && PAGES[message.page]) location.hash = message.page;
  });
}

// Pressing the header (not its button) moves the window; a double click does nothing.
document.getElementById("header").addEventListener("mousedown", (event) => {
  if (event.button === 0 && !event.target.closest("button")) {
    event.preventDefault();
    send("drag");
  }
});
document.getElementById("close").addEventListener("click", () => send("close"));
document.addEventListener("keydown", (event) => {
  if (event.key === "Escape") send("close");
});
// Links to the outside open in the user's browser; nothing navigates this window away.
document.addEventListener("click", (event) => {
  const a = event.target.closest("a");
  if (!a) return;
  const href = a.getAttribute("href") || "";
  if (href.startsWith("#")) return;
  event.preventDefault();
  if (a.hasAttribute("data-external")) send("open", { url: a.href });
});
// Switches flip (they reach the dock in a later step).
document.addEventListener("click", (event) => {
  const s = event.target.closest(".sw");
  if (s) s.setAttribute("aria-checked", s.getAttribute("aria-checked") === "true" ? "false" : "true");
});
document.addEventListener("dragstart", (event) => event.preventDefault());

draw();
send("ready");
