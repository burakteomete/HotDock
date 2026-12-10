// HotDock settings: the side menu, the pages, and the line to the dock.
// The dock (Rust) hears us through chrome.webview.postMessage(JSON text) and answers with
// JSON messages. We send: ready, shown, set {key, value}, drag, minimize, close, open {url}.
// It sends: state {prefs, facts} once the page is up, and page {page}.
"use strict";

const host = window.chrome && window.chrome.webview;
function send(kind, extra) {
  if (host) host.postMessage(JSON.stringify(Object.assign({ kind }, extra || {})));
}
const esc = (text) => String(text).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);

// ---------------------------------------------------------------- settings

// Every setting a page offers, with what it is until the user changes it. The dock keeps
// the changed ones (settings.json, "prefs") and uses those it already knows.
// The App colours list comes from the dock with the other settings (it keeps the defaults).
const DEFAULTS = {
  "behaviour.hide": 0, "behaviour.fullscreen": true, "behaviour.motion": true, "behaviour.reduce": true,
  "behaviour.minimize": true, "behaviour.middle": 0, "behaviour.lock": false,
  "behaviour.previews": true, "behaviour.delay": 2, "behaviour.labels": true,
  "screens.apps": 0, "screens.widgets": true, "screens.newScreens": true,
  "dock.tint": "#1C1C20", "themes.glass": 0, "themes.grain": false, "themes.grainAmount": 6, "themes.accent": 0, "themes.custom": "", "dock.dotCustom": "", "widgets.media.colourCustom": "",
  "apps.on": true, "apps.rest": 0, "apps.restBar": "#1C1C20", "apps.restBack": "#1C1C20", "apps.list": [],
  "prefs.lang": 0, "prefs.clock": 0,

  "dock.size": 1, "dock.attached": true, "dock.glass": 50, "dock.tiles": 12, "dock.corner": 20, "dock.dot": "orange", "dock.dotOpacity": 100, "dock.tileGap": 6.4,
  "dock.sepLeft": true, "dock.sepRight": true,
  "widgets.dock": ["sep:1", "media", "claude", "apps", "system", "sep:2", "tray", "status", "clock"],
  "widgets.media.colour": "white", "widgets.media.idle": "keep", "widgets.dragAlways": false,
  "widgets.battery.colour": "blue", "widgets.battery.low": true, "widgets.battery.saver": true,
  claude: false,
};
const HOVER_DEFAULT = { on: true, open: 0, close: 1 };
let S = Object.assign({}, DEFAULTS);
let F = { version: "0.1.0", screens: [], apps: [] };
// What only this window remembers (which screen or app is selected, open menus…).
const ui = { screen: -1, app: 0, adding: false, reset: "idle", licences: false, copied: false, widget: "media", cat: "all", query: "" };

function set(key, value) {
  S[key] = value;
  send("set", { key, value });
  draw();
}
const smartHide = () => S["behaviour.hide"] === 1;

// ---------------------------------------------------------------- building blocks

function sw(key, title, desc, extra) {
  return `<div class="r"><div class="t">${title}${desc ? `<div class="d">${desc}</div>` : ""}</div>` +
    `<button class="sw" role="switch" aria-checked="${!!S[key]}" data-sw="${key}" aria-label="${esc(title)}"${extra || ""}><span></span></button></div>`;
}
function segButtons(key, labels) {
  return `<div class="seg" role="group">` + labels.map((label, i) =>
    `<button data-seg="${key}" data-v="${i}" aria-pressed="${S[key] === i}">${label}</button>`).join("") + `</div>`;
}
function seg(key, title, labels, desc) {
  return `<div class="r"><div class="t">${title}${desc ? `<div class="d">${desc}</div>` : ""}</div>${segButtons(key, labels)}</div>`;
}
// The room between tiles, in design units: a tenth's precision, written the reader's way.
const gapText = (v) => (Math.round(Number(v) * 10) / 10).toLocaleString(english() ? "en-US" : "tr-TR");
function slider(key, label, min, max, shown, desc, step) {
  return `<label class="r"><span class="t">${label}${desc ? `<span class="d" style="display: block">${desc}</span>` : ""}</span><input type="range" min="${min}" max="${max}"${step ? ` step="${step}"` : ""} value="${S[key]}" data-range="${key}" style="width: 220px; accent-color: var(--blue)"><span data-shown="${key}" style="width: 44px; text-align: right; font-size: 13px; color: #A1A1A6">${shown(S[key])}</span></label>`;
}
const heading = (text) => `<h2 class="h2">${text}</h2>`;
const card = (inner, cls) => `<div class="card${cls ? " " + cls : ""}">${inner}</div>`;

// ---------------------------------------------------------------- the side menu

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
const icon = (name, size) => `<svg aria-hidden="true" width="${size || 18}" height="${size || 18}" viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.6">${ICON[name]}</svg>`;
const CHEV_DOWN = '<svg class="chev" aria-hidden="true" width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M2 3.5 5 6.5 8 3.5"/></svg>';
const CHEV_RIGHT = '<svg class="chev" aria-hidden="true" width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 2 6.5 5 3.5 8"/></svg>';

const PAGES = {
  home: { title: "Ana sayfa", draw: drawHome },
  dock: { title: "Dock", draw: drawDock },
  behaviour: { title: "Davranış", draw: drawBehaviour },
  "widgets-dock": { title: "Dock'taki widget'lar", draw: drawWidgets, full: true },
  "widgets-gallery": { title: "Widget galerisi", draw: drawGallery },
  screens: { title: "Ekranlar", draw: drawScreens },
  themes: { title: "Temalar", draw: drawThemes },
  "themes-apps": { title: "Uygulama renkleri", draw: drawAppColours },
  prefs: { title: "Tercihler", draw: drawPrefs },
  about: { title: "Hakkında", draw: drawAbout },
};
function current() {
  const page = (location.hash || "#home").slice(1);
  return PAGES[page] ? page : "home";
}
const here = (page) => (current() === page ? ' aria-current="page"' : "");
const link = (page, label, iconName) => `<a class="nav" href="#${page}"${here(page)}>${icon(iconName)}${label}</a>`;
const sub = (page, label) => `<a class="nav sub" href="#${page}"${here(page)}>${label}</a>`;
function group(first, label, iconName, children) {
  if (!current().startsWith(first.split("-")[0])) return `<a class="nav" href="#${first}" aria-expanded="false">${icon(iconName)}${label}${CHEV_RIGHT}</a>`;
  return `<a class="nav group-open" href="#${first}" aria-expanded="true">${icon(iconName)}${label}${CHEV_DOWN}</a>` + children.map(([p, l]) => sub(p, l)).join("");
}
function drawSide() {
  document.getElementById("side").innerHTML =
    `<a class="logo" href="#home"${here("home")} aria-label="HotDock: Ana sayfa"><img src="logo.png" alt=""></a>` +
    `<label class="search"><span style="position:absolute;width:1px;height:1px;overflow:hidden;clip:rect(0 0 0 0)">Ayarlarda ara</span><input type="search" placeholder="Ara"></label>` +
    link("home", "Ana sayfa", "home") + link("dock", "Dock", "dock") + link("behaviour", "Davranış", "behaviour") +
    group("widgets-dock", "Widget'lar", "widgets", [["widgets-dock", "Dock'takiler"], ["widgets-gallery", "Galeri"]]) +
    link("screens", "Ekranlar", "screens") +
    group("themes", "Temalar", "themes", [["themes", "Görünüm"], ["themes-apps", "Uygulama renkleri"]]) +
    `<div class="spacer"></div>` +
    `<div class="foot"><a class="nav" href="#prefs"${here("prefs")}>${icon("prefs", 14)}Tercihler</a><span class="bar" aria-hidden="true"></span><a class="nav" href="#about"${here("about")}>${icon("about", 14)}Hakkında</a></div>`;
}

// What has the keys, as a selector that finds it again once the page is drawn anew (a
// slider moved with the arrow keys keeps them after each step).
function focusKey(element) {
  if (!element || !document.getElementById("content").contains(element)) return null;
  const parts = [...element.attributes]
    .filter((a) => a.name.startsWith("data-") || a.name === "aria-label")
    .map((a) => `[${a.name}="${CSS.escape(a.value)}"]`);
  return parts.length ? element.tagName.toLowerCase() + parts.join("") : null;
}
// Which widget's details were drawn last (their scroll is kept while it stays chosen).
let drawnWidget = null;

// The accent colour: what the pages draw in blue by default.
function applyAccent() {
  const custom = S["themes.accent"] === 4 && /^#[0-9a-f]{6}$/i.test(S["themes.custom"] || "");
  const hex = custom ? S["themes.custom"] : (ACCENTS[S["themes.accent"]] || ACCENTS[0])[1];
  const n = parseInt(hex.slice(1), 16), r = n >> 16 & 255, g = n >> 8 & 255, b = n & 255;
  const strong = "#" + [r, g, b].map((c) => Math.round(c * 0.85).toString(16).padStart(2, "0")).join("");
  const light = (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255;
  const root = document.documentElement.style;
  root.setProperty("--blue", hex);
  root.setProperty("--blue-strong", hex === ACCENTS[0][1] ? "#0A6CD9" : strong);
  root.setProperty("--on-accent", light > 0.62 ? "#1C1C20" : "#FFFFFF");
}

function draw() {
  applyAccent();
  // Animations off on the Behaviour page: the pages keep still too.
  document.body.classList.toggle("still", S["behaviour.motion"] === false);
  const page = current();
  const info = PAGES[page];
  document.documentElement.lang = english() ? "en" : "tr";
  document.title = english() ? `HotDock settings: ${inEnglish(info.title)}` : `HotDock ayarları: ${info.title}`;
  document.getElementById("title").textContent = info.title;
  drawSide();
  const content = document.getElementById("content");
  const same = content.dataset.page === page;
  const keep = same ? content.scrollTop : 0;
  // The Widgets page's two columns scroll on their own: they stay where they were (the
  // details only while the same widget is chosen).
  const inner = same ? [...content.querySelectorAll(".wlist, .wdetail")].map((el) => el.scrollTop) : [];
  const sameWidget = drawnWidget === ui.widget;
  const refocus = same ? focusKey(document.activeElement) : null;
  // A key being typed survives the page being drawn anew.
  const typing = same ? (document.getElementById("githubkey") || {}).value : "";
  content.dataset.page = page;
  content.classList.toggle("full", !!info.full);
  content.innerHTML = info.draw ? info.draw() : `<div class="soon"><b>${info.title}</b>Bu sayfa bir sonraki adımda geliyor.</div>`;
  content.scrollTop = keep;
  drawnWidget = ui.widget;
  content.querySelectorAll(".wlist, .wdetail").forEach((el, i) => {
    if (inner[i] !== undefined && (el.classList.contains("wlist") || sameWidget)) el.scrollTop = inner[i];
  });
  const again = refocus && content.querySelector(refocus);
  if (again) again.focus({ preventScroll: true });
  const field = typing && document.getElementById("githubkey");
  if (field) field.value = typing;
  translate(document.body);
}

// ---------------------------------------------------------------- Ana sayfa

// A shortcut HotDock makes for itself (to the program as it is now), or takes away.
function shortcutRow(place, title) {
  const has = !!(F.shortcuts || {})[place];
  return `<div class="r"><div class="t">${title}</div><button class="btn" data-shortcut="${place}">${has ? "Kaldır" : "Oluştur"}</button></div>`;
}
// Installing HotDock for this user, or taking it away.
function installCard() {
  const inst = F.install || { state: "none" };
  if (inst.state === "here") {
    if (ui.uninstall) {
      return card(`<div class="r"><div class="t">HotDock kaldırılsın mı?<div class="d">Windows görev çubuğun geri gelir; HotDock artık Windows ile başlamaz, kısayolları ve klasörü silinir.</div></div></div>
<div class="r"><div class="t">Ayarlarımı da sil<div class="d">Kapalıysa yeniden kurduğunda kaldığın yerden devam edersin.</div></div><button class="sw" role="switch" aria-checked="${!!ui.wipe}" data-wipe aria-label="Ayarlarımı da sil"><span></span></button></div>
<div class="r" style="justify-content: flex-end; gap: 8px"><button class="btn" data-uninstall="cancel">Vazgeç</button><button class="btn" data-uninstall="go" style="background: #C4352B; color: #FFFFFF">Evet, kaldır</button></div>`);
    }
    return card(`<div class="r"><div class="t">Kurulu · sürüm ${esc(inst.version || "")}<div class="d">${esc(inst.folder || "")}</div></div><button class="btn" data-uninstall="ask" style="color: #FF6961">Kaldır…</button></div>`);
  }
  const elsewhere = inst.state === "elsewhere";
  const title = elsewhere ? `Kurulu sürüm ${esc(inst.version || "")}` : "Bu bilgisayara kur";
  const text = elsewhere ? `Bu pencere başka bir kopyadan açıldı (sürüm ${esc(F.version || "")}). Kurarsan kurulu olanın yerine geçer.`
    : "HotDock şu an indirildiği yerden çalışıyor. Kurunca kendi klasörüne taşınır, Başlat menüsüne ve Windows'un Yüklü uygulamalar listesine eklenir. Yönetici izni gerekmez.";
  const label = ui.installing ? "Kuruluyor…" : elsewhere ? "Bunu kur" : "Kur";
  const failed = ui.installError ? `<div class="d" style="color: #FF6961">Kurulamadı: ${esc(ui.installError)}</div>` : "";
  return card(`<div class="r"><div class="t">${title}<div class="d">${text}</div>${failed}</div><button class="btn" data-install${ui.installing ? ' aria-disabled="true"' : ""} style="background: #0A6CD9; color: #FFFFFF; flex: none">${label}</button></div>`);
}
function drawHome() {
  const on = F.enabled !== false;
  return `
<section class="hero"><img src="flame.png" alt="">
<div style="flex: 1; min-width: 0"><div class="title">${on ? "HotDock açık" : "HotDock kapalı"}</div><div class="text">${on ? "Windows görev çubuğunun yerinde. Kapatırsan görev çubuğu ve tepsi hemen geri gelir." : "Windows görev çubuğu geri geldi. Bu pencereyi kapatınca HotDock da kapanır."}</div></div>
<button class="sw big warm" role="switch" aria-checked="${on}" data-enabled aria-label="HotDock"><span></span></button></section>
${card(`<div class="r"><div class="t">Windows ile başlat<div class="d">Oturum açınca HotDock kendiliğinden gelir.</div></div><button class="sw warm" role="switch" aria-checked="${!!F.startup}" data-startup aria-label="Windows ile başlat"><span></span></button></div>
${shortcutRow("desktop", "Masaüstü kısayolu")}
${shortcutRow("start", "Başlat menüsü kısayolu")}`)}
${installCard()}
<div class="tiles">
<a class="tile" href="#widgets-dock"><b>Widget'ları düzenle</b><span>Ekle, kaldır, sırala; her birinin ayarları.</span></a>
<a class="tile" href="#dock"><b>Dock'un görünümü</b><span>Boyut, cam, karolar, ayraçlar.</span></a>
</div>
<div class="spacer"></div>
<p class="muted" style="text-align: right">HotDock ${esc(F.version)}</p>`;
}

// ---------------------------------------------------------------- Davranış

function drawBehaviour() {
  const hide = S["behaviour.hide"];
  const scene = [{ win: "26px", bar: "0%" }, { win: "0px", bar: "110%" }, { win: "46px", bar: "110%" }][hide] || { win: "26px", bar: "0%" };
  const text = ["Dock hep görünür; ekranı dolduran pencereler dock'un üstünde biter.",
    "Bir pencere dock'a değince dock aşağı çekilir. Fareyi ekranın altına götürünce geri gelir.",
    "Dock gizli durur. Fareyi ekranın altına götürünce gelir."][hide] || "";
  return `<div class="cols"><div class="stack">
<section>${heading("Gizleme")}${card(`
<div class="r" style="display: block"><div style="display: flex; flex-wrap: wrap; align-items: center; gap: 10px 12px"><div class="t">Otomatik gizle</div>${segButtons("behaviour.hide", ["Kapalı", "Akıllı", "Hep"])}</div>
<div class="scene" aria-hidden="true"><div class="win" style="bottom: ${scene.win}"></div><div class="bar" style="transform: translate(-50%, ${scene.bar})"></div></div>
<div class="d" style="margin-top: 8px">${text}</div>
${hide === 1 ? `<div class="note">Bu modda uygulama renkleri kapanır: pencere ekranı doldurunca dock zaten çekilir. <a href="#themes-apps">Uygulama renkleri</a></div>` : ""}</div>
${sw("behaviour.fullscreen", "Tam ekranda çekil", "Oyun, video ve sunumlar dock'un üstüne çıkar.")}`)}</section>
<section>${heading("Hareket")}${card(
    sw("behaviour.motion", "Animasyonlar", "Karoların genişlemesi, simgelerin kayması, logonun sallanması.") +
    sw("behaviour.reduce", "Windows'un \"hareketi azalt\" ayarına uy", "Windows'ta açıksa animasyonlar kısalır."))}</section>
</div><div class="stack">
<section>${heading("Tıklama ve sürükleme")}${card(
    sw("behaviour.minimize", "Öndeki uygulamaya tıklayınca küçült") +
    seg("behaviour.middle", "Orta tık", ["Yeni pencere", "Pencereyi kapat", "Hiçbiri"]) +
    sw("behaviour.lock", "Dock'u kilitle", "Simgeler ve widget'lar sürüklenip yer değiştirmez.") +
    `<div class="r"><div class="d" style="margin: 0">Shift + tık yeni pencere açar. Ctrl + Shift + tık yönetici olarak açar.</div></div>`)}</section>
<section>${heading("Üstüne gelince")}${card(
    sw("behaviour.previews", "Pencere önizlemeleri", "Açık uygulamanın pencereleri küçük resim olarak görünür.") +
    `<div class="r${S["behaviour.previews"] ? "" : " dim"}"><div class="t">Bekleme</div>${segButtons("behaviour.delay", ["Anında", "250 ms", "450 ms", "700 ms"])}</div>` +
    sw("behaviour.labels", "İsim etiketi", "Çalışmayan uygulamaların adını gösterir."))}</section>
</div></div>`;
}

// ---------------------------------------------------------------- Ekranlar

const screenKey = (s) => `screens.dock.${s.x}_${s.y}`;
const screenDock = (s) => s.primary || S[screenKey(s)] !== false;
const screensInOrder = () => (F.screens.length ? F.screens : [{ x: 0, y: 0, width: 2560, height: 1440, scale: 125, hz: 144, primary: true }])
  .slice().sort((a, b) => (b.primary - a.primary) || (a.x - b.x));
function drawScreens() {
  const order = screensInOrder();
  if (ui.screen < 0 || ui.screen >= order.length) ui.screen = 0;
  // The map: every screen at its place, scaled to fit, with a little gap between them.
  const left = Math.min(...order.map((s) => s.x)), top = Math.min(...order.map((s) => s.y));
  const right = Math.max(...order.map((s) => s.x + s.width)), bottom = Math.max(...order.map((s) => s.y + s.height));
  const k = Math.min(500 / (right - left), 170 / (bottom - top));
  const gap = 5;
  const others = order.filter((s) => !s.primary);
  const mons = order.map((s, i) => {
    const w = s.width * k - gap * 2, h = s.height * k - gap * 2;
    const x = (s.x - left) * k + gap, y = (s.y - top) * k + gap;
    const many = s.primary || S["screens.apps"] === 0;
    const tiles = s.primary || S["screens.widgets"];
    const dock = screenDock(s) ? `<span class="dk">${tiles ? "<b></b><b></b>" : ""}<i></i><i></i>${many ? "<i></i><i></i><i></i>" : ""}${tiles ? "<b></b><b></b>" : ""}</span>` : "";
    return `<button class="mon" data-screen="${i}" aria-pressed="${ui.screen === i}" aria-label="Ekran ${i + 1}" style="left:${x}px;top:${y}px;width:${w}px;height:${h}px">${i + 1}${dock}</button>`;
  }).join("");
  const shown = order[ui.screen];
  const name = shown.primary ? "Ana ekran" : (others.length > 1 ? `Ekran ${ui.screen + 1}` : "İkinci ekran");
  const side = shown.primary ? "" : (shown.x < 0 ? " · solda" : shown.x > 0 ? " · sağda" : "");
  const spec = `${shown.width} × ${shown.height} · %${shown.scale}${shown.hz ? ` · ${shown.hz} Hz` : ""}${side}`;
  const detail = shown.primary
    ? `<div style="font-size: 12px; line-height: 1.45; color: #A1A1A6">Ana ekranda dock hep açık. Kapatmak için Ana sayfa'daki büyük anahtarı kullan.</div>`
    : `<div style="display: flex; align-items: center; gap: 12px"><div style="flex: 1; font-size: 14px; font-weight: 500">Bu ekranda dock</div><button class="sw" role="switch" aria-checked="${screenDock(shown)}" data-screen-dock="${ui.screen}" aria-label="Bu ekranda dock"><span></span></button></div>`;
  const otherDim = others.length > 0 && others.every((s) => !screenDock(s)) ? "dim" : "";
  return `<section><div class="card" style="display: flex; padding: 0">
<div class="mapbox"><div class="map" role="group" aria-label="Ekran düzeni" style="width:${(right - left) * k}px;height:${(bottom - top) * k}px">${mons}</div></div>
<div class="screeninfo"><div style="display: flex; align-items: center; gap: 8px"><span style="font-size: 16px; font-weight: 700">${name}</span>${shown.primary ? '<span class="chip">Ana ekran</span>' : ""}</div>
<div style="font-size: 12px; color: #A1A1A6">${spec}</div><div style="flex: 1"></div>${detail}</div>
</div></section>
<section>${heading("Diğer ekranlardaki dock")}${card(
    seg("screens.apps", "Uygulamalar", ["Hepsi", "Yalnızca o ekrandakiler"], S["screens.apps"] === 0 ? "Ana ekranın dock'unun aynısı." : "Sabitler hep görünür; açık uygulamalar yalnızca penceresi o ekrandaysa.") +
    sw("screens.widgets", "Widget'lar", "Kapalıyken diğer ekranlarda yalnızca uygulamalar olur.") +
    sw("screens.newScreens", "Yeni takılan ekranlarda da aç", "Bir ekran bağlayınca dock orada kendiliğinden belirir."), otherDim)}</section>
<p class="muted" style="margin: 0 4px">Ekran eklenince, çıkarılınca ya da çözünürlük değişince dock kendiliğinden yeniden yerleşir. Windows görev çubuğu dock'un olduğu her ekranda gizli kalır.</p>`;
}

// ---------------------------------------------------------------- Temalar · Görünüm

// A theme is a set of the Dock page's settings: glass strength and tint, tiles, dots.
const PRESETS = [
  ["HotDock", "Varsayılan. Koyu cam, turuncu noktalar.", { "dock.glass": 50, "dock.tint": "#1C1C20", "dock.tiles": 12, "dock.dot": "orange" }],
  ["Gece", "Neredeyse opak; dikkat dağıtmaz.", { "dock.glass": 88, "dock.tint": "#101012", "dock.tiles": 20, "dock.dot": "white" }],
  ["Berrak", "İnce cam; duvar kâğıdın öne çıkar.", { "dock.glass": 18, "dock.tint": "#1C1C20", "dock.tiles": 8, "dock.dot": "blue" }],
  ["Kor", "Sıcak, kahve tonlu cam.", { "dock.glass": 66, "dock.tint": "#402216", "dock.tiles": 14, "dock.dot": "orange" }],
];
const DOT_HEX = { orange: "#FF9F0A", blue: "#0A84FF", white: "#F5F5F7" };
// The glass colour at a strength (0-100), as the page draws it.
function glassColour(tint, strength) {
  const n = parseInt(String(tint || "#1C1C20").slice(1), 16) || 0x1C1C20;
  return `rgba(${n >> 16 & 255},${n >> 8 & 255},${n & 255},${(strength / 100).toFixed(2)})`;
}
// The theme whose settings are all as they are now, if any.
const presetNow = () => PRESETS.findIndex(([, , set]) => Object.entries(set).every(([key, value]) => S[key] === value));
const ACCENTS = [["Mavi", "#0A84FF"], ["Turuncu", "#FF9F0A"], ["Yeşil", "#30D158"], ["Pembe", "#FF6482"]];
const PLUS = '<svg aria-hidden="true" width="12" height="12" viewBox="0 0 12 12" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 1.5v9M1.5 6h9"/></svg>';
// The "+" after a row of colours: any colour, which then joins the row as its last dot.
function customColour(pickKey, pickValue, customKey) {
  const custom = S[customKey];
  const value = JSON.stringify(pickValue);
  const dot = custom ? `<button class="swatch-dot" data-set="${pickKey}" data-value="${esc(value)}" aria-label="Kendi rengin" aria-pressed="${JSON.stringify(S[pickKey]) === value}" style="background: ${esc(custom)}"></button>` : "";
  return dot + `<button class="plus" title="Başka bir renk seç" aria-label="Başka bir renk seç" aria-haspopup="dialog" data-pick="${esc(["custom", pickKey, value, customKey].join("|"))}">${PLUS}</button>`;
}
function drawThemes() {
  const now = presetNow();
  const presets = PRESETS.map(([name, text, set], i) =>
    `<button class="preset" data-preset="${i}" aria-pressed="${now === i}">` +
    `<span class="wall"><span class="mini" style="background: ${glassColour(set["dock.tint"], set["dock.glass"])}; --dot: ${DOT_HEX[set["dock.dot"]]}"><i style="background: #4A90D9"></i><i style="background: #E8B04A"></i><i style="background: #D97757"></i><b></b><i style="background: #3C9A5F"></i></span></span>` +
    `<span class="txt"><b>${name}</b><span>${text}</span></span></button>`).join("");
  const accents = ACCENTS.map(([name, hex], i) => `<button class="swatch-dot" data-set="themes.accent" data-value="${i}" aria-label="${name}" aria-pressed="${S["themes.accent"] === i}" style="background: ${hex}"></button>`).join("");
  const list = S["apps.list"] || [];
  const chip = smartHide() ? `<span class="chip warn">Kapalı · akıllı gizleme açık</span>` : `<span class="chip">${S["apps.on"] ? `Açık · ${list.length} uygulama` : "Kapalı"}</span>`;
  return `<section>${heading("Hazır temalar")}<div class="presets" role="group" aria-label="Hazır temalar">${presets}</div>
<p class="muted" style="margin: 10px 4px 0">Tema, Dock sayfasındaki cam, karo ve nokta ayarlarını birlikte değiştirir; sonra tek tek oynayabilirsin.</p></section>
<section>${heading("Renk ve cam")}${card(
    seg("themes.glass", "Cam", ["Buzlu", "Berrak"], S["themes.glass"] === 0 ? "Dock'un arkası yumuşakça bulanıklaşır." : "Dock'un arkası bulanıklaşmadan, olduğu gibi görünür.") +
    sw("themes.grain", "Doku", "Windows'un kendi görev çubuğundaki gibi camın üstünde ince bir kumlanma.") +
    (S["themes.grain"] ? slider("themes.grainAmount", "Doku yoğunluğu", 1, 20, (v) => "%" + v) : "") +
    `<div class="r"><div class="t">Vurgu rengi<div class="d">Ayarlar'daki seçili öğeler, seçim düğmeleri, kaydırıcılar ve odak halkası.</div></div><div role="group" aria-label="Vurgu rengi" style="display: flex; align-items: center; gap: 8px">${accents}${customColour("themes.accent", 4, "themes.custom")}</div></div>` +
    `<div class="r"><div class="t">Uygulama renkleri<div class="d">Bir pencere ekranı doldurunca dock o uygulamanın rengine bürünür.</div></div>${chip}<a class="btn" href="#themes-apps">Düzenle</a></div>` +
    `<div class="r"><div class="t">Renk modu</div><span style="font-size: 13px; color: #C7C7CC">Koyu</span><span class="chip">Açık tema yakında</span></div>`)}</section>`;
}

// ---------------------------------------------------------------- Temalar · Uygulama renkleri

const BADGE = ["#0A84FF", "#FF9F0A", "#30D158", "#FF6482", "#BF5AF2", "#64D2FF", "#FFD60A"];
const badgeColour = (name) => BADGE[[...name].reduce((sum, c) => sum + c.charCodeAt(0), 0) % BADGE.length];
const initials = (name) => name.split(/\s+/).map((w) => w[0]).join("").slice(0, 2).toUpperCase() || "?";
const candidates = () => {
  const taken = new Set((S["apps.list"] || []).map((a) => a.exe));
  return F.apps.filter((a) => a.exe && !taken.has(a.exe));
};
function drawAppColours() {
  const locked = smartHide();
  const live = S["apps.on"] && !locked;
  const list = S["apps.list"] || [];
  if (ui.app >= list.length) ui.app = list.length - 1;
  const glass = { bar: "rgba(28,28,32,0.55)", back: "transparent" };
  let pv;
  if (ui.app >= 0 && list[ui.app]) {
    const a = list[ui.app];
    pv = Object.assign({ win: a.win || a.back, caption: `${esc(a.name)} ekranı doldurduğunda` }, live ? { bar: a.bar, back: a.back } : glass);
  } else {
    pv = Object.assign({ win: "#2A2A30", caption: "listede olmayan bir uygulama ekranı doldurduğunda" }, live && S["apps.rest"] === 1 ? { bar: S["apps.restBar"], back: S["apps.restBack"] } : glass);
  }
  const rows = list.map((a, i) => `<div class="r app" data-app="${i}" aria-selected="${ui.app === i}">
<span class="ico" style="background: ${esc(a.icon || badgeColour(a.name))}">${esc(initials(a.name))}</span><div class="t" style="min-width: 0">${esc(a.name)}</div>
<button class="swatch" style="background: ${esc(a.bar)}" data-pick="app|${i}|bar" aria-haspopup="dialog" aria-label="${esc(a.name)}: dock rengi"></button>
<button class="swatch" style="background: ${esc(a.back)}" data-pick="app|${i}|back" aria-haspopup="dialog" aria-label="${esc(a.name)}: arka rengi"></button>
<button class="x" data-app-remove="${i}" aria-label="${esc(a.name)} listeden çıkar">×</button></div>`).join("");
  const more = candidates();
  const pick = ui.adding ? `<div class="pick" role="menu" aria-label="Eklenecek uygulama">${more.length
    ? more.map((c, k) => `<button role="menuitem" data-app-add="${k}"><span class="ico" style="width: 22px; height: 22px; font-size: 11px; background: ${badgeColour(c.name)}">${esc(initials(c.name))}</span>${esc(c.name)}<span style="margin-left: auto; font-size: 11px; color: #A1A1A6">Dock'ta</span></button>`).join("")
    : `<div style="padding: 8px; font-size: 12px; color: #A1A1A6">Dock'taki uygulamaların hepsi listede.</div>`}</div>` : "";
  const dim = live ? "" : "dim";
  return `<div class="cols"><div class="stack"><section>
${locked ? `<div class="notice" role="status">Akıllı gizleme açıkken uygulama renkleri kullanılamaz: pencere ekranı doldurunca dock zaten çekilir. <a href="#behaviour">Davranış'ta değiştir</a></div>` : ""}
<div class="card" style="padding-top: 6px">
<div class="r"><div class="t">Uygulama rengine bürün<div class="d">Bir pencere ekranı doldurunca dock onun rengini alır.</div></div><button class="sw" role="switch" aria-checked="${live}" ${locked ? 'aria-disabled="true" style="opacity: .5; cursor: not-allowed"' : 'data-sw="apps.on"'} aria-label="Uygulama rengine bürün"><span></span></button></div>
<div class="pv ${dim}" aria-label="Önizleme"><div class="win" style="background: ${esc(pv.win)}"></div><div class="back" style="background: ${esc(pv.back)}"></div><div class="pill" style="background: ${esc(pv.bar)}"><i></i><i></i><b></b><i></i><i></i><i></i><b></b></div></div>
<div class="d" style="margin: -4px 0 12px">Önizleme: ${pv.caption}</div></div></section>
<section>${heading("Listede olmayan uygulamalar")}<div class="card ${dim}">
<div class="r"${S["apps.rest"] === 1 ? "" : ' style="border-bottom-color: transparent"'}><div class="t">Ekranı doldurunca<div class="d">${S["apps.rest"] === 0 ? "Dock her zamanki camıyla kalır." : "Dock aşağıdaki renklere bürünür."}</div></div>${segButtons("apps.rest", ["Normal görünüm", "Varsayılan renk"])}</div>
${S["apps.rest"] === 1 ? `<div class="r"><div class="t">Varsayılan renkler</div><span class="colh">Dock</span><button class="swatch" style="background: ${esc(S["apps.restBar"])}" data-pick="colour|apps.restBar" aria-haspopup="dialog" aria-label="Varsayılan dock rengi"></button><span class="colh">Arka</span><button class="swatch" style="background: ${esc(S["apps.restBack"])}" data-pick="colour|apps.restBack" aria-haspopup="dialog" aria-label="Varsayılan arka rengi"></button></div>` : ""}
</div></section></div>
<section style="position: relative">${heading("Uygulamalar")}<div class="card ${dim}" style="padding-bottom: 8px">
<div class="r" style="padding: 10px 0 6px; border-bottom: 1px solid #323238"><div class="d" style="flex: 1; margin: 0">Dock: barın boş yerleri · Arka: dock'un arkası</div><span class="colh">Dock</span><span class="colh">Arka</span><span style="width: 28px"></span></div>
${rows}
<div style="padding-top: 8px"><button class="btn" data-toggle-add aria-expanded="${ui.adding}" style="width: 100%; justify-content: center">+ Uygulama ekle</button></div></div>${pick}</section></div>`;
}

// ---------------------------------------------------------------- Tercihler

// What a file button last did, in place of its description for a while.
function fileNote(what, plain) {
  const done = ui.file && ui.file.what === what ? ui.file : null;
  if (!done) return plain;
  if (what === "export") return done.ok ? '<span style="color: #30D158">Kaydedildi.</span>' : '<span style="color: #FF6961">Dosya yazılamadı.</span>';
  return done.ok ? '<span style="color: #30D158">Ayarlar yüklendi.</span>' : '<span style="color: #FF6961">Bu dosya okunamadı; HotDock ayarları dosyası mı?</span>';
}
function drawPrefs() {
  const reset = ui.reset === "idle" ? `<button class="btn" data-reset="asking" style="color: #FF6961">Sıfırla…</button>`
    : ui.reset === "asking" ? `<div style="display: flex; gap: 8px"><button class="btn" data-reset="idle">Vazgeç</button><button class="btn" data-reset="done" style="background: #C4352B; color: #FFFFFF">Sıfırla</button></div>`
    : `<span style="font-size: 13px; color: #30D158">Sıfırlandı</span>`;
  const state = (on) => `<span class="chip">${on ? "Açık" : "Kapalı"}</span>`;
  return `<div class="cols"><div class="stack">
<section>${heading("Dil ve biçim")}${card(seg("prefs.lang", "Dil", ["Windows'a uy", "Türkçe", "English"]) + seg("prefs.clock", "Saat", ["Windows'a uy", "24 saat", "12 saat"]))}</section>
<section>${heading("Gizlilik")}${card(`<div class="r"><div class="d" style="margin: 0; font-size: 13px; color: #C7C7CC">HotDock hiçbir veri göndermez, güncelleme denetlemez. İnternete yalnızca açtığın widget'lar çıkar:</div></div>
<div class="r"><div class="t">Claude kullanımı<div class="d">api.anthropic.com</div></div>${state(S.claude)}</div>
<div class="r"><div class="t">GitHub etkinliği<div class="d">api.github.com</div></div>${state(onDock().includes("github"))}</div>`)}</section>
</div><div class="stack">
<section>${heading("Ayarlar dosyası")}${card(`<div class="r"><div class="t">Dışa aktar<div class="d">${fileNote("export", "Tüm ayarları tek bir dosyaya kaydeder.")}</div></div><button class="btn" data-file="export">Kaydet…</button></div>
<div class="r"><div class="t">İçe aktar<div class="d">${fileNote("import", "Kaydettiğin dosyadan ayarları geri yükler.")}</div></div><button class="btn" data-file="import">Dosya seç…</button></div>`)}</section>
<section>${heading("Sorun giderme")}${card(`<div class="r"><div class="t">Günlük klasörünü aç<div class="d">Hata kayıtları yalnızca bu bilgisayarda durur.</div></div><button class="btn" data-logs>Aç</button></div>
<div class="r"><div class="t">Ayarları sıfırla<div class="d">Her şey ilk açılıştaki hâline döner. Sabit uygulamalar kalır.</div></div>${reset}</div>`)}</section>
</div></div>`;
}

// ---------------------------------------------------------------- Hakkında

function drawAbout() {
  return `<section class="abouthero"><div class="art"><img src="logo.png" alt="HotDock"></div><div style="flex: 1; min-width: 0">
<div style="font-size: 13px; color: #A1A1A6">Sürüm ${esc(F.version)} · geliştirme sürümü</div>
<div style="font-size: 14px; line-height: 1.5; margin-top: 6px; max-width: 48ch">Windows için açık kaynak dock. Görev çubuğunun yerine geçer; cam görünüm, widget'lar ve hızlı animasyonlar.</div>
<div style="display: flex; flex-wrap: wrap; gap: 8px; margin-top: 14px">
<a class="btn" href="https://github.com/burakteomete/HotDock" data-external>Kaynak kodu</a>
<a class="btn" href="https://github.com/burakteomete/HotDock/releases" data-external>Sürümler</a>
<a class="btn" href="https://github.com/burakteomete/HotDock/issues" data-external>Sorun bildir</a>
<button class="btn" data-copy-version>${ui.copied ? "Kopyalandı" : "Sürüm bilgisini kopyala"}</button></div>
<div style="font-size: 12px; color: #A1A1A6; margin-top: 12px">HotDock güncelleme denetlemez; yeni sürümler GitHub'da yayımlanır.</div></div></section>
<section>${heading("Açık kaynak lisanslar")}${card(`<div class="r"><div class="t">HotDock<div class="d">Copyright © 2026 Burak</div></div><span class="chip">MIT</span></div>
<div class="r"><div class="t">windows-rs<div class="d">Microsoft · 11 paket</div></div><span class="chip">MIT / Apache-2.0</span></div>
<div class="r"><div class="t">serde, serde_json<div class="d">4 paket</div></div><span class="chip">MIT / Apache-2.0</span></div>
<div class="r"><div class="t">Inter yazı tipi<div class="d">Rasmus Andersson</div></div><span class="chip">SIL OFL 1.1</span></div>
<div class="r"><div class="t">7 küçük yardımcı kitaplık<div class="d">itoa, memchr, syn ve diğerleri</div></div><button class="btn" data-licences aria-expanded="${ui.licences}">${ui.licences ? "Gizle" : "Göster"}</button>
${ui.licences ? `<div class="d" style="flex-basis: 100%; margin: 0">itoa, memchr, proc-macro2, quote, syn, unicode-ident, zmij. Hepsinin lisans metinleri, sürüm paketindeki THIRD-PARTY-NOTICES.txt dosyasında.</div>` : ""}</div>`)}</section>`;
}


// ---------------------------------------------------------------- Dock

const FAMILY = [{ bar: 44, cell: 36, icon: 26 }, { bar: 54, cell: 42, icon: 27 }, { bar: 72, cell: 56, icon: 40 }];
const DOTS = [["orange", "Turuncu", "#FF9F0A"], ["blue", "Mavi", "#0A84FF"], ["white", "Beyaz", "#F5F5F7"]];
function drawDock() {
  const fam = FAMILY[S["dock.size"]] || FAMILY[1];
  const k = 0.62;
  const px = (v) => Math.round(v * k) + "px";
  const corner = S["dock.corner"];
  const dotHex = { orange: "#FF9F0A", blue: "#0A84FF", white: "#F5F5F7", custom: S["dock.dotCustom"] }[S["dock.dot"]] || "#FF9F0A";
  const item = (w, h, r, bg, edge, dot) => `<span style="flex: none; width: ${w}; height: ${h}; border-radius: ${r}; background: ${bg}; box-shadow: ${edge}; position: relative"><span style="position: absolute; left: 50%; bottom: -${px(5)}; transform: translateX(-50%); width: 4px; height: 4px; border-radius: 2px; background: ${dot}"></span></span>`;
  const tile = (w) => item(px(w), px(fam.bar - 10), px(Math.max(corner - 4, 4)), `rgba(0,0,0,${S["dock.tiles"] / 100})`, "inset 0 0 0 1px rgba(255,255,255,0.18)", "transparent");
  // A running app's dot at the chosen strength; the one in front full and wider.
  const runningDot = `color-mix(in srgb, ${dotHex} ${S["dock.dotOpacity"]}%, transparent)`;
  const app = (bg, running) => item(px(fam.icon), px(fam.icon), px(fam.icon * 0.24), bg, "none", running ? runningDot : "transparent");
  const sep = item("2px", px(fam.bar * 0.5), "1px", "rgba(255,255,255,0.31)", "none", "transparent");
  const glyph = item(px(fam.icon * 0.7), px(fam.icon * 0.7), px(4), "rgba(245,245,247,0.85)", "none", "transparent");
  syncClaude();
  const apps = app("#4A90D9", true) + app("#E8B04A", true) + app("#D97757", false) + app("#3C9A5F", true) + app("#7A5CC8", false);
  const widths = { media: 192, claude: 159, system: 125, tray: 48, status: 70, clock: 128, github: 150, desktop: 16 };
  let items = glyph + glyph + onDock().map((id) => isSep(id) ? sep : id === "apps" ? apps : tile(widths[id] || 120)).join("");
  const attached = S["dock.attached"];
  const radius = attached ? `${px(corner)} ${px(corner)} 0 0` : px(corner);
  const main = screensInOrder()[0];
  return `<div aria-label="Önizleme" class="dockpv"><div id="dockbar" style="position: absolute; left: 50%; bottom: ${attached ? "0px" : "10px"}; transform: translateX(-50%); height: ${px(fam.bar)}; display: flex; align-items: center; gap: ${px(8)}; padding: 0 ${px(7)}; border-radius: ${radius}; background: ${glassColour(S["dock.tint"], S["dock.glass"])}; box-shadow: inset 0 1px 0 rgba(255,255,255,0.32), 0 6px 18px rgba(0,0,0,0.18)">${items}</div></div>
${card(seg("dock.size", "Boyut", ["Kompakt", "Orta", "Büyük"]) +
    sw("dock.attached", "Ekrana yapışık", "Altta boşluk kalmaz, ekran tarafındaki köşeler düz olur.") +
    `<div class="r"><div class="t">Ekran</div><span style="font-size: 13px; color: #A1A1A6">Birincil ekran · ${main.width} × ${main.height}</span></div>`)}
${card(slider("dock.glass", "Cam koyuluğu", 0, 100, (v) => "%" + v) + slider("dock.tiles", "Karo koyuluğu", 0, 40, (v) => "%" + v) + slider("dock.corner", "Köşe yuvarlaklığı", 8, 28, (v) => String(v)) +
    `<div class="r"><div class="t">Açık uygulama noktası</div><div role="group" aria-label="Açık uygulama noktası rengi" style="display: flex; align-items: center; gap: 8px">${DOTS.map(([id, name, hex]) => `<button class="swatch-dot" data-set="dock.dot" data-value='"${id}"' aria-label="${name}" aria-pressed="${S["dock.dot"] === id}" style="background: ${hex}"></button>`).join("")}${customColour("dock.dot", "custom", "dock.dotCustom")}</div></div>` +
    slider("dock.dotOpacity", "Nokta opaklığı", 10, 100, (v) => "%" + v, "Öndeki uygulamanın noktası her zaman tam renk.") +
    slider("dock.tileGap", "Karolar arası boşluk", 0, 16, gapText, "Yalnızca yan yana duran karolar; ayraçların yanı değişmez.", 0.4))}
${card(`<div class="r"><div class="t">Ayraçlar<div class="d">İstediğin kadar ayracı Widget'lar sayfasında ekleyip istediğin yere sürükleyebilirsin.</div></div><a class="btn" href="#widgets-dock">Widget'lar'a git</a></div>`)}`;
}

// ---------------------------------------------------------------- Widget'lar · Dock'takiler

const WIDGETS = {
  media: { shots: ["media", "media-wide"], cat: "media", name: "Medya", expands: true, desc: "Çalan parça, kapak ve oynat düğmesi. Üstüne gelince önceki ve sonraki çıkar; birden çok kaynak varsa kapağın yanındaki okla seçilir.", short: "Çalan parça, kapak ve oynat düğmesi; üstüne gelince önceki ve sonraki.", expandHint: "Önceki ve sonraki düğmeleri gösterir.", note: "Windows'un medya oturumunu okur; internete çıkmaz.",
    previews: [["Normal", 220, "", "linear-gradient(135deg,#FF9F0A,#EB6A7C)", "Çalan parça", "Sanatçı", "❚❚"], ["Üstüne gelince", 262, "", "linear-gradient(135deg,#FF9F0A,#EB6A7C)", "Çalan parça", "Sanatçı", "◂◂  ❚❚  ▸▸"]] },
  claude: { shots: ["claude", "claude-wide"], cat: "accounts", name: "Claude kullanımı", expands: true, desc: "Claude Code'daki oturum ve haftalık kullanımın. Dar hâlde oturum ve kalan süre; üstüne gelince haftalık da görünür.", short: "Claude Code oturum ve haftalık kullanım. Yalnızca okur.", expandHint: "Haftalık satırını gösterir.", note: "Claude Code'un bu bilgisayardaki girişini yalnızca okur: yenilemez, hiçbir şey yazmaz. İnternette yalnızca api.anthropic.com ile konuşur. Varsayılan kapalı.",
    previews: [["Normal", 200, "C", "#D97757", "Oturum   4s 4dk", "▬▬▭▭▭▭", "%7"], ["Üstüne gelince", 240, "C", "#D97757", "Oturum   ▬▭▭▭   %7", "Haftalık  ▬▬▬▭   %41", ""]] },
  system: { shots: ["system", "system-wide"], cat: "system", name: "Sistem göstergeleri", expands: true, desc: "Ekran kartının sıcaklığı, işlemci ve bellek. Üstüne gelince çubuklar da görünür.", short: "Ekran kartı sıcaklığı, işlemci ve bellek.", expandHint: "CPU ve RAM çubuklarını gösterir.", note: "İşlemci sıcaklığı çekirdek sürücüsü gerektirdiği için yok. Tıklayınca Görev Yöneticisi açılır.",
    previews: [["Normal", 158, "41°", "#2C2C30", "CPU   4%", "RAM  56%", ""], ["Üstüne gelince", 216, "41°", "#2C2C30", "CPU  ▬▭▭▭▭   4%", "RAM ▬▬▬▭▭  56%", ""]] },
  battery: { shots: ["battery"], cat: "system", name: "Pil", desc: "Pilin doluluğu, karonun içinde suyla. Prize takılıyken şimşek çıkar ve su dalgalanır; şarj olurken kabarcıklar yükselir.", short: "Pilin doluluğu; şarj olurken dalgalanır.", note: "Pilde çalışırken su durgun kalır, pil animasyona harcanmasın diye. Tıklayınca Windows'un güç ve pil ayarları açılır.", previews: [["Dock'ta", 46, "", "linear-gradient(180deg,#62B1E9,#1C76D9)", "", "78", ""]] },
  tray: { shots: ["tray"], cat: "system", name: "Tepsi", desc: "Bildirim alanındaki simgeler. Oka tıklayınca panel açılır.", short: "Bildirim alanındaki simgeler, oka tıklayınca.", note: "Simgeler Windows'un kendi tepsisiyle aynı kalır.", previews: [["Dock'ta", 60, "⌃", "transparent", "", "", ""]] },
  status: { shots: ["status"], cat: "system", name: "Ağ ve ses", desc: "Bağlantı ve ses düzeyi. Tıklayınca Windows'un hızlı ayarları açılır.", short: "Bağlantı ve ses; tekerlekle ses ayarı.", note: "", previews: [["Dock'ta", 88, "", "transparent", "▭   ◁))", "", ""]] },
  clock: { shots: ["clock"], cat: "system", name: "Tarih ve saat", desc: "Gün adı, tarih ve saat. Tıklayınca Windows'un takvimi açılır.", short: "Gün adı, tarih ve saat; tıklayınca takvim.", note: "", previews: [["Dock'ta", 160, "", "transparent", "CUMARTESİ", "28 Kas", "21:10"]] },
  desktop: { cat: "tools", name: "Masaüstünü göster", desc: "Tıklayınca bütün pencereler küçülür ve masaüstü görünür; bir daha tıklayınca hepsi geri gelir. Klavyedeki Win+D ile aynı.", short: "Pencereleri küçültür, bir daha tıklayınca geri getirir.", note: "Windows görev çubuğunun en sağındaki ince şeridin yerine geçer.", previews: [["Dock'ta", 20, "", "transparent", "", "", ""]] },
  apps: { cat: "apps", fixed: true, name: "Uygulamalar", desc: "Sabitlenmiş ve açık uygulamalar. Dock'tan kaldırılamaz; sürükleyerek widget'ların arasında yerini seçebilirsin.", short: "", note: "", previews: [] },
  github: { shots: ["github", "github-wide"], cat: "accounts", name: "GitHub etkinliği", expands: true, desc: "Katkı ızgaran, bu hafta ve serin. Üstüne gelince bugünkü katkılar da görünür.", short: "Katkı ızgaran, bu hafta ve serin.", expandHint: "Bugünü ve daha geniş ızgarayı gösterir.", note: "İnternette yalnızca api.github.com ile konuşur. Tıklayınca hemen yeniden sorar; anahtar yoksa buraya getirir.",
    previews: [["Normal", 150, "▦", "#0E4429", "23 hafta", "2 seri", ""]] },
};
const SOON = [
  { id: "net", cat: "system", name: "Ağ hızı", short: "Anlık indirme ve yükleme hızı.", width: 150, line1: "İndirme", line2: "Yükleme" },
  { id: "storage", cat: "system", name: "Depolama", short: "Disklerdeki boş alan.", width: 120, line1: "Disk C", line2: "Boş alan" },
  { id: "bt", cat: "tools", name: "Bluetooth pil", short: "Bağlı kulaklık ve farenin pili.", width: 120, line1: "Kulaklık", line2: "Pil" },
  { id: "focus", cat: "tools", name: "Odak zamanlayıcısı", short: "Çalışma ve mola süreleri.", width: 130, line1: "Odak", line2: "Süre" },
];
// A separator is an item of the list like a widget: "sep:<number>", as many as wanted.
const isSep = (id) => typeof id === "string" && id.startsWith("sep:");
const SEPARATOR = { cat: "tools", sep: true, name: "Ayraç", desc: "İki öğe arasına ince bir çizgi. Sürükleyerek istediğin yere koy; istediğin kadar ekleyebilirsin.", short: "", note: "", previews: [] };
const widgetOf = (id) => WIDGETS[id] || (isSep(id) ? SEPARATOR : null);
const onDock = () => (S["widgets.dock"] || []).filter((id) => widgetOf(id));
// The Claude tile is real: it is on the dock exactly when it is turned on.
function syncClaude() {
  const list = onDock();
  // The apps have a place among the widgets; a list from before they had one gets them
  // where they always were: before the first widget that sits right of them.
  if (!list.includes("apps")) {
    const at = list.findIndex((id) => ["system", "tray", "status", "clock"].includes(id));
    list.splice(at < 0 ? list.length : at, 0, "apps");
  }
  // A list from before separators were items of their own gets them where the Dock page's
  // two switches had them: after Search, and before the notification area's arrow.
  if (!S["widgets.sepModel"] && !list.some(isSep)) {
    if (S["dock.sepRight"] !== false && list.includes("tray")) list.splice(list.indexOf("tray"), 0, "sep:2");
    if (S["dock.sepLeft"] !== false) list.unshift("sep:1");
  }
  if (S.claude && !list.includes("claude")) list.splice(Math.min(list.includes("media") ? list.indexOf("media") + 1 : 0, list.length), 0, "claude");
  if (!S.claude && list.includes("claude")) list.splice(list.indexOf("claude"), 1);
  S["widgets.dock"] = list;
}
function setDock(list) {
  const claude = list.includes("claude");
  if (claude !== !!S.claude) { S.claude = claude; send("set", { key: "claude", value: claude }); }
  set("widgets.dock", list);
  // From now on the list says where the separators are.
  if (!S["widgets.sepModel"]) set("widgets.sepModel", true);
}
const hoverOf = (id) => Object.assign({}, HOVER_DEFAULT, S[`widgets.hover.${id}`] || {});
// A picture of a widget as the dock draws it (taken at 125%, shown at its size in points).
const shotImage = (name) => `<img src="widgets/${name}.png" alt="" style="display: block; height: 45.6px">`;
function shotPreview(name, caption) {
  return `<div style="display: flex; flex-direction: column; align-items: center; gap: 8px"><div class="wpv shot">${shotImage(name)}</div><span style="font-size: 11px; color: #C7B8AE">${caption}</span></div>`;
}
// The show-desktop tile: narrow, a thin upright line in it, as on the dock.
const desktopTile = (height) => `<div class="wtile" style="width: 20px; height: ${height}px; padding: 0; justify-content: center"><span style="width: 2px; height: ${Math.round(height * 0.4)}px; border-radius: 1px; background: rgba(245,245,247,0.6)"></span></div>`;
function preview([caption, width, iconText, iconBg, line1, line2, end]) {
  if (ui.widget === "desktop") return `<div style="display: flex; flex-direction: column; align-items: center; gap: 8px"><div class="wpv">${desktopTile(48)}</div><span style="font-size: 11px; color: #C7B8AE">${caption}</span></div>`;
  return `<div style="display: flex; flex-direction: column; align-items: center; gap: 8px"><div class="wpv"><div class="wtile" style="width: ${width}px">` +
    `<span class="wico" style="background: ${iconBg}">${esc(iconText)}</span><span style="display: flex; flex-direction: column; gap: 2px; min-width: 0; flex: 1"><span>${esc(line1)}</span><span style="color: #A6A6B0; font-weight: 500">${esc(line2)}</span></span><span style="flex: none; color: #F5F5F7">${esc(end)}</span>` +
    `</div></div><span style="font-size: 11px; color: #C7B8AE">${caption}</span></div>`;
}
// The apps' place, drawn as a few app icons with the dots under the running ones.
function appsPreview() {
  const icons = [["#4A90D9", true], ["#E8B04A", true], ["#D97757", false], ["#3C9A5F", true], ["#7A5CC8", false]];
  return `<div style="display: flex; flex-direction: column; align-items: center; gap: 8px"><div class="wpv"><div style="display: flex; gap: 10px; padding: 10px 14px">${icons.map(([bg, on]) =>
    `<span style="position: relative; width: 30px; height: 30px; border-radius: 8px; background: ${bg}"><span style="position: absolute; left: 50%; bottom: -7px; transform: translateX(-50%); width: 4px; height: 4px; border-radius: 2px; background: ${on ? "rgba(255,159,10,0.8)" : "transparent"}"></span></span>`).join("")}</div></div><span style="font-size: 11px; color: #C7B8AE">Dock'ta</span></div>`;
}
// A separator between two tiles, as on the dock.
function separatorPreview() {
  const tile = `<span style="width: 44px; height: 30px; border-radius: 8px; background: rgba(0,0,0,0.25); box-shadow: inset 0 0 0 1px rgba(255,255,255,0.14)"></span>`;
  return `<div style="display: flex; flex-direction: column; align-items: center; gap: 8px"><div class="wpv"><div style="display: flex; align-items: center; gap: 10px; padding: 10px 14px">${tile}<span style="width: 2px; height: 24px; border-radius: 1px; background: linear-gradient(rgba(255,255,255,0), rgba(255,255,255,0.4) 25%, rgba(255,255,255,0.4) 75%, rgba(255,255,255,0))"></span>${tile}</div></div><span style="font-size: 11px; color: #C7B8AE">Dock'ta</span></div>`;
}
function drawWidgets() {
  const list = onDock();
  if (!list.includes(ui.widget)) ui.widget = list[0] || "media";
  const w = widgetOf(ui.widget);
  const rows = list.map((id, i) => {
    const it = widgetOf(id);
    const badge = id === "github" ? ((F.github || {}).state === "connected" ? "genişler" : "bağlı değil") : it.expands ? "genişler" : it.fixed ? "sabit" : "";
    return `<div class="wrow" data-widget="${id}" data-index="${i}" aria-selected="${ui.widget === id}" role="button" tabindex="0"><svg aria-hidden="true" width="14" height="14" viewBox="0 0 14 14" fill="#8E8E96"><circle cx="5" cy="3" r="1.2"/><circle cx="9" cy="3" r="1.2"/><circle cx="5" cy="7" r="1.2"/><circle cx="9" cy="7" r="1.2"/><circle cx="5" cy="11" r="1.2"/><circle cx="9" cy="11" r="1.2"/></svg><span style="flex: 1; font-size: 14px; font-weight: 500">${it.name}</span><span style="font-size: 11px; color: #FFB340">${badge}</span></div>`;
  }).join("");
  const h = hoverOf(ui.widget);
  const delays = [["open", "Genişleme gecikmesi", "Fare geldikten ne kadar sonra.", ["Anında", "150 ms", "300 ms", "500 ms"]], ["close", "Daralma gecikmesi", "Fare çekildikten ne kadar sonra.", ["Anında", "120 ms", "300 ms", "600 ms"]]];
  const hover = w.expands ? card(`<div class="r"><div class="t">Üstüne gelince genişlesin<div class="d">${w.expandHint}</div></div><button class="sw" role="switch" aria-checked="${h.on}" data-hover="${ui.widget}:on" aria-label="Üstüne gelince genişlesin"><span></span></button></div>` +
    delays.map(([part, label, hint, options]) => `<div class="r${h.on ? "" : " dim"}"><div class="t">${label}<div class="d">${hint}</div></div><div class="seg" role="group" aria-label="${label}">${options.map((o, i) => `<button data-hover="${ui.widget}:${part}:${i}" aria-pressed="${h[part] === i}">${o}</button>`).join("")}</div></div>`).join("") +
    `<div class="r"><div class="d" style="margin: 0">Varsayılanlar şimdiki hâl: anında genişler, 120 ms sonra daralır.</div></div>`) : "";
  const colours = [["white", "Beyaz", "#F5F5F7"], ["pink", "Pembe", "#EB6A7C"], ["blue", "Mavi", "#0A84FF"], ["green", "Yeşil", "#30D158"], ["orange", "Turuncu", "#FF9F0A"]];
  const media = ui.widget === "media" ? card(`<div class="r"><div class="t">İlerleme çizgisi rengi</div><div role="group" aria-label="İlerleme çizgisi rengi" style="display: flex; align-items: center; gap: 8px">${colours.map(([id, name, hex]) => `<button class="swatch-dot" data-set="widgets.media.colour" data-value='"${id}"' aria-label="${name}" aria-pressed="${S["widgets.media.colour"] === id}" style="background: ${hex}"></button>`).join("")}${customColour("widgets.media.colour", "custom", "widgets.media.colourCustom")}</div></div>` +
    `<div class="r"><div class="t">Hiçbir şey çalmıyorken<div class="d">Karo yerinde kalırsa uygulamalar kaymaz.</div></div><div class="seg" role="group">${[["keep", "Yerinde kalsın"], ["hide", "Gizlensin"]].map(([id, label]) => `<button data-set="widgets.media.idle" data-value='"${id}"' aria-pressed="${S["widgets.media.idle"] === id}">${label}</button>`).join("")}</div></div>`) : "";
  const battery = ui.widget === "battery" ? card(`<div class="r"><div class="t">Renk</div><div class="seg" role="group" aria-label="Renk">${[["blue", "Mavi"], ["green", "Yeşil"]].map(([id, label]) => `<button data-set="widgets.battery.colour" data-value='"${id}"' aria-pressed="${S["widgets.battery.colour"] === id}">${label}</button>`).join("")}</div></div>` +
    sw("widgets.battery.low", "Azalınca uyarsın", "Pilde çalışırken %20'de sarı, %10'da kırmızı olur.") +
    sw("widgets.battery.saver", "Enerji tasarrufunda sarı", "Windows'un enerji tasarrufu açıkken su sarı olur, iPhone'daki Düşük Güç Modu gibi.")) : "";
  const power = F.battery || {};
  const powerNow = power.percent == null ? "Bu bilgisayarda pil yok" : `%${power.percent} · ${power.charging ? "şarj oluyor" : power.plugged ? "prize takılı" : "pilde"}${power.saver ? " · enerji tasarrufu" : ""}`;
  const gh = F.github || { state: "none", login: "", key: false };
  const ghStatus = { connected: ["#30D158", `Bağlı · @${esc(gh.login)}`], waiting: ["#FFB340", "Bağlanıyor…"], rejected: ["#FF453A", "Anahtar reddedildi; yenisini yapıştır"], failed: ["#FFB340", "GitHub'a ulaşılamadı; biraz sonra yeniden denenecek"], none: ["#8E8E93", "Bağlı değil"] }[gh.state] || ["#8E8E93", "Bağlı değil"];
  const github = ui.widget === "github" ? `<div class="card" style="padding: 16px; display: flex; flex-direction: column; gap: 12px">
<div style="display: flex; align-items: center; gap: 8px; font-size: 14px; font-weight: 500"><span style="width: 8px; height: 8px; border-radius: 4px; background: ${ghStatus[0]}"></span><span style="flex: 1">${ghStatus[1]}</span>${gh.key ? `<button class="btn" data-github-forget style="min-height: 32px; padding: 0 12px">Anahtarı kaldır</button>` : ""}</div>
<label style="display: flex; flex-direction: column; gap: 6px; font-size: 12px; color: #A1A1A6">${gh.key ? "Yeni anahtar" : "GitHub anahtarı"}<span style="display: flex; gap: 8px"><input type="password" id="githubkey" placeholder="github_pat_…" autocomplete="off" spellcheck="false" style="flex: 1; min-width: 0; font-size: 13px; background: #1C1C20; border: 1px solid #3A3A41; border-radius: 9px; padding: 9px 12px"><button class="btn" data-github-save style="background: #0A6CD9; color: #FFFFFF">Kaydet</button></span></label>
<ol class="d" style="margin: 0; padding-left: 18px; line-height: 1.6">
<li>GitHub'da Settings → Developer settings → Fine-grained tokens → Generate new token.</li>
<li>Repository access: <b>Public repositories</b> yeterli; başka izin gerekmez.</li>
<li>Anahtarı buraya yapıştırıp Kaydet'e bas.</li></ol>
<div class="d" style="margin: 0">Anahtar bu bilgisayarda Windows'un şifrelemesiyle saklanır; ayar dosyasına ve log'a yazılmaz.</div></div>` : "";
  const facts = { claude: [["Hesap", { connected: "Bağlı · Claude Code", signedOut: "Claude Code'u aç", failed: "Bağlanamadı", waiting: S.claude ? "Bağlanıyor" : "Kapalı" }[F.claude] || "Kapalı"], ["Tıklayınca", F.claude === "signedOut" ? "Claude Code'u açar, oturum yenilenir" : "Hemen yeniden sorar"]],
    system: [["Ekran kartı", F.gpu || "Bulunamadı"], ["Renk değişimi", "75 °C turuncu · 90 °C kırmızı"]], tray: [["Panelde satır başına", "5 simge"]], desktop: [["Klavye kısayolu", "Win+D"]], battery: [["Şu an", powerNow], ["Renk değişimi", S["widgets.battery.low"] ? "%20 sarı · %10 kırmızı" : "Kapalı"]], status: [["Fare tekerleği", "Sesi %2 değiştirir"]], clock: [["Saat biçimi", "Windows'un ayarı"]] }[ui.widget];
  const factRows = facts ? card(facts.map(([label, value]) => `<div class="r"><span class="t">${label}</span><span style="font-size: 13px; color: #A1A1A6">${esc(value)}</span></div>`).join("")) : "";
  return `<section aria-label="Widget listesi" class="wlist"><h2 class="h2" style="margin: 0 0 2px">Dock'ta, soldan sağa</h2>${rows}
<div style="display: flex; gap: 8px"><a href="#widgets-gallery" class="wadd" style="flex: 1"><svg aria-hidden="true" width="14" height="14" viewBox="0 0 14 14" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"><path d="M7 2v10M2 7h10"/></svg>Widget ekle</a>
<button class="wadd" data-add-separator style="flex: 1; background: none; font-family: inherit; cursor: pointer"><svg aria-hidden="true" width="14" height="14" viewBox="0 0 14 14" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"><path d="M7 2v10"/></svg>Ayraç ekle</button></div>
<p class="muted" style="margin: 4px 2px 0; line-height: 1.5">Sürükleyerek sırala. Bu sayfa açıkken dock'ta da sürükleyebilir, − ile kaldırabilirsin. Yeni widget'lar Galeri'den eklenir; ayraçları buradan ekleyip istediğin yere sürükle.</p>
${card(sw("widgets.dragAlways", "Dock'ta her zaman sürüklensin", "Kapalıyken widget'lar dock'ta yalnızca bu sayfa ya da Galeri açıkken sürüklenir."))}</section>
<section aria-label="Seçili widget" class="wdetail">
<div style="display: flex; align-items: flex-start; gap: 16px"><div style="flex: 1; min-width: 0"><h2 style="margin: 0; font-size: 20px; font-weight: 700">${w.name}</h2><p style="margin: 6px 0 0; font-size: 13px; line-height: 1.5; color: #A1A1A6">${w.desc}</p></div>
${w.fixed ? "" : `<button class="btn" data-remove-widget="${ui.widget}" style="min-height: 38px; padding: 0 16px">${w.sep ? "Kaldır" : "Dock'tan kaldır"}</button>`}</div>
<div class="wstage">${ui.widget === "apps" ? appsPreview() : w.sep ? separatorPreview() : w.shots ? w.shots.map((shot, i) => shotPreview(shot, w.shots.length === 1 ? "Dock'ta" : i === 0 ? "Normal" : "Üstüne gelince")).join("") : w.previews.map(preview).join("")}</div>
${hover}${media}${battery}${github}${factRows}
${w.note ? `<p class="muted" style="line-height: 1.5">${w.note}</p>` : ""}</section>`;
}

// ---------------------------------------------------------------- Widget'lar · Galeri

// Every card the Gallery has, "Yakında" ones too.
const galleryItems = () => Object.entries(WIDGETS).filter(([, w]) => !w.fixed).map(([id, w]) => ({ id, cat: w.cat, name: w.name, short: w.short, p: w.previews[0], shot: w.shots && w.shots[0], soon: false }))
  .concat(SOON.map((w) => ({ id: w.id, cat: w.cat, name: w.name, short: w.short, p: ["", w.width, "", "transparent", w.line1, w.line2, ""], soon: true })));
function galleryCards() {
  const q = ui.query.trim().toLocaleLowerCase("tr");
  const list = onDock();
  const all = galleryItems();
  return all.filter((w) => (ui.cat === "all" || w.cat === ui.cat) && (!q || w.name.toLocaleLowerCase("tr").includes(q) || inEnglish(w.name).toLowerCase().includes(q))).map((w) => {
    const on = list.includes(w.id);
    const label = w.soon ? "Yakında" : on ? "Dock'ta" : "Ekle";
    const [, width, iconText, iconBg, line1, line2] = w.p;
    const tile = w.id === "desktop" ? desktopTile(42) : w.shot ? shotImage(w.shot) : `<div class="wtile" style="width: ${Math.round(width * 0.91)}px; height: 42px"><span class="wico" style="width: 30px; height: 30px; background: ${iconBg}">${esc(iconText)}</span><span style="display: flex; flex-direction: column; gap: 2px; min-width: 0; flex: 1"><span>${esc(line1)}</span><span style="color: #A6A6B0; font-weight: 500">${esc(line2)}</span></span></div>`;
    return `<div class="gcard${w.soon ? " dim" : ""}"><div class="gstage"><div class="wpv${w.shot ? " shot" : ""}">${tile}</div></div>
<div style="display: flex; align-items: center; gap: 8px"><span style="flex: 1; font-size: 14px; font-weight: 600">${w.name}</span><span style="font-size: 11px; color: #FFB340">${w.id === "github" ? "anahtar gerekir" : ""}</span></div>
<p style="margin: 0; font-size: 12px; line-height: 1.5; color: #A1A1A6; min-height: 36px">${w.short}</p>
<button class="gadd" ${w.soon || on ? 'aria-disabled="true"' : `data-add-widget="${w.id}"`}>${label}</button></div>`;
  }).join("");
}
function drawGallery() {
  const cats = [["all", "Tümü"], ["media", "Medya"], ["system", "Sistem"], ["accounts", "Hesaplar"], ["tools", "Araçlar"]];
  return `<div style="display: flex; flex-wrap: wrap; align-items: center; gap: 10px">
<label style="flex: none"><span style="position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0)">Widget ara</span><input type="search" placeholder="Widget ara" value="${esc(ui.query)}" data-gallery-search style="width: 220px; font-size: 13px; background: #26262B; border: 1px solid #3A3A41; border-radius: 10px; padding: 9px 12px"></label>
<div role="group" aria-label="Kategori" style="display: flex; flex-wrap: wrap; gap: 6px">${cats.map(([id, label]) => {
    // How many cards the category has (what a click on it shows, before any search).
    const count = galleryItems().filter((w) => id === "all" || w.cat === id).length;
    return `<button class="pillbtn" data-cat="${id}" aria-pressed="${ui.cat === id}">${label} <span class="pcount">(${count})</span></button>`;
  }).join("")}</div></div>
<div class="ggrid" id="ggrid">${galleryCards()}</div>
<p class="muted">Bu sayfa açıkken dock'taki widget'ları sürükleyerek sıralayabilir, köşelerindeki − ile kaldırabilirsin. Dock'a sağ tıklayıp "Dock'u düzenle" deyince de bu sayfa açılır.</p>`;
}

// ---------------------------------------------------------------- what the user does

document.addEventListener("click", (event) => {
  const on = (selector) => event.target.closest(selector);
  let el;
  if ((el = on("[data-pick]"))) return openPicker(el);
  if ((el = on("[data-preset]"))) {
    const [, , values] = PRESETS[Number(el.dataset.preset)];
    for (const [key, value] of Object.entries(values)) {
      S[key] = value;
      send("set", { key, value });
    }
    return draw();
  }
  // Where Windows keeps it, not a setting: the dock answers with the new state.
  // HotDock on or off: the dock steps aside (the Windows taskbar comes back) or takes over.
  if ((el = on("[data-enabled]"))) {
    F.enabled = F.enabled === false;
    send("set", { key: "home.enabled", value: F.enabled });
    return draw();
  }
  if ((el = on("[data-shortcut]"))) {
    const place = el.dataset.shortcut;
    const has = !!(F.shortcuts || {})[place];
    F.shortcuts = Object.assign({}, F.shortcuts, { [place]: !has });
    send("set", { key: "home.shortcut." + place, value: !has });
    return draw();
  }
  if ((el = on("[data-startup]"))) {
    F.startup = !F.startup;
    send("set", { key: "home.startup", value: F.startup });
    return draw();
  }
  if ((el = on("[data-sw]"))) return set(el.dataset.sw, !S[el.dataset.sw]);
  if ((el = on("[data-seg]"))) return set(el.dataset.seg, Number(el.dataset.v));
  if ((el = on("[data-set]"))) return set(el.dataset.set, JSON.parse(el.dataset.value));
  if ((el = on("[data-screen-dock]"))) {
    const s = screensInOrder()[Number(el.dataset.screenDock)];
    if (s) set(screenKey(s), !screenDock(s));
    return;
  }
  if ((el = on("[data-screen]"))) { ui.screen = Number(el.dataset.screen); return draw(); }
  if ((el = on("[data-hover]"))) {
    const [id, part, value] = el.dataset.hover.split(":");
    const h = hoverOf(id);
    h[part] = part === "on" ? !h.on : Number(value);
    return set(`widgets.hover.${id}`, h);
  }
  if ((el = on("[data-remove-widget]"))) {
    const list = onDock().filter((id) => id !== el.dataset.removeWidget);
    ui.widget = list[0] || "media";
    return setDock(list);
  }
  if ((el = on("[data-add-separator]"))) {
    const list = onDock();
    const next = list.filter(isSep).reduce((most, id) => Math.max(most, Number(id.slice(4)) || 0), 0) + 1;
    list.push(`sep:${next}`);
    ui.widget = `sep:${next}`;
    return setDock(list);
  }
  if ((el = on("[data-github-save]"))) {
    const field = document.getElementById("githubkey");
    const key = field ? field.value.trim() : "";
    if (field) field.value = "";
    if (key) send("github", { key });
    return;
  }
  if ((el = on("[data-github-forget]"))) { send("github", { forget: true }); return; }
  if ((el = on("[data-add-widget]"))) {
    ui.widget = el.dataset.addWidget;
    return setDock(onDock().concat([el.dataset.addWidget]));
  }
  if ((el = on("[data-cat]"))) { ui.cat = el.dataset.cat; return draw(); }
  if ((el = on("[data-widget]"))) {
    if (dragged) return;
    ui.widget = el.dataset.widget;
    return draw();
  }
  if ((el = on("[data-app-remove]"))) {
    const list = (S["apps.list"] || []).slice();
    list.splice(Number(el.dataset.appRemove), 1);
    ui.app = -1;
    return set("apps.list", list);
  }
  if ((el = on("[data-app-add]"))) {
    const c = candidates()[Number(el.dataset.appAdd)];
    if (!c) return;
    const list = S["apps.list"] || [];
    ui.adding = false;
    ui.app = list.length;
    return set("apps.list", list.concat([{ name: c.name, exe: c.exe, win: "#1C1C20", bar: "#1C1C20", back: "#1C1C20" }]));
  }
  if (on("[data-toggle-add]")) { ui.adding = !ui.adding; return draw(); }
  if ((el = on("[data-app]")) && !on("label, button")) { ui.app = Number(el.dataset.app); return draw(); }
  if ((el = on("[data-install]"))) {
    if (ui.installing) return;
    ui.installing = true;
    ui.installError = "";
    send("install");
    return draw();
  }
  if ((el = on("[data-uninstall]"))) {
    const what = el.dataset.uninstall;
    if (what === "go") send("uninstall", { keep: !ui.wipe });
    ui.uninstall = what === "ask";
    if (what !== "ask") ui.wipe = false;
    return draw();
  }
  if ((el = on("[data-wipe]"))) { ui.wipe = !ui.wipe; return draw(); }
  if ((el = on("[data-reset]"))) {
    ui.reset = el.dataset.reset;
    if (ui.reset === "done") send("reset");
    return draw();
  }
  if ((el = on("[data-file]"))) { ui.file = null; return send(el.dataset.file); }
  if ((el = on("[data-logs]"))) return send("logs");
  if (on("[data-licences]")) { ui.licences = !ui.licences; return draw(); }
  if (on("[data-copy-version]")) {
    if (navigator.clipboard) navigator.clipboard.writeText(`HotDock ${F.version}`).catch(() => {});
    ui.copied = true;
    return draw();
  }
  // Links to the outside open in the user's browser; nothing navigates this window away.
  const a = on("a");
  if (a) {
    const href = a.getAttribute("href") || "";
    if (href.startsWith("#")) return;
    event.preventDefault();
    if (a.hasAttribute("data-external")) send("open", { url: a.href });
  }
});
// Colours are taken when the colour picker closes (redrawing under it would close it).
// Sliders show their value while moving and are kept when let go.
document.addEventListener("input", (event) => {
  const t = event.target;
  if (t.matches("[data-range]")) {
    const key = t.dataset.range;
    S[key] = Number(t.value);
    const shown = document.querySelector(`[data-shown="${key}"]`);
    if (shown) shown.textContent = key === "dock.corner" ? t.value : key === "dock.tileGap" ? gapText(t.value) : say("%" + t.value);
    const bar = document.getElementById("dockbar");
    if (bar && key === "dock.glass") bar.style.background = glassColour(S["dock.tint"], S[key]);
  }
  if (t.matches("[data-gallery-search]")) {
    ui.query = t.value;
    const grid = document.getElementById("ggrid");
    grid.innerHTML = galleryCards();
    translate(grid);
  }
});
document.addEventListener("change", (event) => {
  const t = event.target;
  if (t.matches("[data-range]")) return set(t.dataset.range, Number(t.value));
});

// ---------------------------------------------------------------- English

// The pages are written in Turkish; in English (Preferences → Dil, or Windows in English
// with "Windows'a uy"), what they show is put into English after each drawing: every text
// and label found in this list, and the few that carry numbers or names by pattern.
// Anything else (app names, the GPU's name, codes) stays as it is.
const EN_WORDS = new Map([
[
"Pil",
"Battery"
],
[
"Pilin doluluğu, karonun içinde suyla. Prize takılıyken şimşek çıkar ve su dalgalanır; şarj olurken kabarcıklar yükselir.",
"How full the battery is, as water in the tile. Plugged in, a bolt shows and the water moves; while charging, bubbles rise."
],
[
"Pilin doluluğu; şarj olurken dalgalanır.",
"How full the battery is; it moves while charging."
],
[
"Pilde çalışırken su durgun kalır, pil animasyona harcanmasın diye. Tıklayınca Windows'un güç ve pil ayarları açılır.",
"On battery the water lies still, so as not to spend the battery on animation. A click opens Windows' power and battery settings."
],
[
"Renk",
"Colour"
],
[
"Azalınca uyarsın",
"Warn when low"
],
[
"Pilde çalışırken %20'de sarı, %10'da kırmızı olur.",
"On battery it turns yellow at 20% and red at 10%."
],
[
"Enerji tasarrufunda sarı",
"Yellow in energy saver"
],
[
"Windows'un enerji tasarrufu açıkken su sarı olur, iPhone'daki Düşük Güç Modu gibi.",
"While Windows' energy saver is on, the water turns yellow, like Low Power Mode on an iPhone."
],
[
"Şu an",
"Now"
],
[
"Bu bilgisayarda pil yok",
"This computer has no battery"
],
[
"%20 sarı · %10 kırmızı",
"Yellow at 20% · red at 10%"
],
[
"+ Uygulama ekle",
"+ Add app"
],
[
"12 saat",
"12-hour"
],
[
"24 saat",
"24-hour"
],
[
"7 küçük yardımcı kitaplık",
"7 small helper libraries"
],
[
"75 °C turuncu · 90 °C kırmızı",
"75 °C orange · 90 °C red"
],
[
"Akıllı",
"Smart"
],
[
"Akıllı gizleme açıkken uygulama renkleri kullanılamaz: pencere ekranı doldurunca dock zaten çekilir.",
"App colours can't be used with smart hiding: when a window fills the screen, the dock steps away anyway."
],
[
"Altta boşluk kalmaz, ekran tarafındaki köşeler düz olur.",
"No gap at the bottom; the corners on the screen's edge are square."
],
[
"Ana ekran",
"Main screen"
],
[
"Ana ekranda dock hep açık. Kapatmak için Ana sayfa'daki büyük anahtarı kullan.",
"The main screen always has the dock. To turn it off, use the big switch on Home."
],
[
"Ana ekranın dock'unun aynısı.",
"The same as the main screen's dock."
],
[
"Ana sayfa",
"Home"
],
[
"Anahtar bu bilgisayarda Windows'un şifrelemesiyle saklanır; ayar dosyasına ve log'a yazılmaz.",
"The key is kept on this computer, encrypted by Windows; it never goes into the settings file or the log."
],
[
"Anahtar reddedildi; yenisini yapıştır",
"Key rejected; paste a new one"
],
[
"Anahtarı buraya yapıştırıp Kaydet'e bas.",
"Paste the key here and press Save."
],
[
"Anahtarı kaldır",
"Remove key"
],
[
"Animasyonlar",
"Animations"
],
[
"Anlık indirme ve yükleme hızı.",
"Download and upload speed right now."
],
[
"Anında",
"At once"
],
[
"Araçlar",
"Tools"
],
[
"Arka",
"Back"
],
[
"Ayarlar",
"Settings"
],
[
"Ayarlar dosyası",
"Settings file"
],
[
"Ayarlar yüklendi.",
"Settings loaded."
],
[
"Ayarlar'daki seçili öğeler, seçim düğmeleri, kaydırıcılar ve odak halkası.",
"Selected items, choice buttons, sliders and the focus ring in Settings."
],
[
"Ayarlarda ara",
"Search settings"
],
[
"Ayarları sıfırla",
"Reset settings"
],
[
"Bu sayfa açıkken dock'taki widget'ları sürükleyerek sıralayabilir, köşelerindeki − ile kaldırabilirsin. Dock'a sağ tıklayıp \"Dock'u düzenle\" deyince de bu sayfa açılır.",
"While this page is open you can drag the widgets on the dock to reorder them, and take one off with the − in its corner. \"Edit dock\" in the dock's right-click menu opens this page too."
],
[
"Dock'ta her zaman sürüklensin",
"Drag on the dock any time"
],
[
"Kapalıyken widget'lar dock'ta yalnızca bu sayfa ya da Galeri açıkken sürüklenir.",
"When off, widgets move on the dock only while this page or the Gallery is open."
],
[
"Ayraç",
"Separator"
],
[
"Ayraç ekle",
"Add separator"
],
[
"Ayraçlar",
"Separators"
],
[
"Aç",
"Open"
],
[
"Açık",
"On"
],
[
"Açık kaynak lisanslar",
"Open source licences"
],
[
"Açık tema yakında",
"Light theme soon"
],
[
"Açık uygulama noktası",
"Running app dot"
],
[
"Açık uygulama noktası rengi",
"Running app dot colour"
],
[
"Açık uygulamanın pencereleri küçük resim olarak görünür.",
"A running app's windows show as thumbnails."
],
[
"Ağ hızı",
"Network speed"
],
[
"Ağ ve ses",
"Network and sound"
],
[
"Bağlanamadı",
"Couldn't connect"
],
[
"Bağlantı ve ses düzeyi. Tıklayınca Windows'un hızlı ayarları açılır.",
"Connection and volume. A click opens Windows' quick settings."
],
[
"Bağlantı ve ses; tekerlekle ses ayarı.",
"Connection and sound; the wheel sets the volume."
],
[
"Bağlanıyor",
"Connecting"
],
[
"Bağlanıyor…",
"Connecting…"
],
[
"Bağlı değil",
"Not connected"
],
[
"bağlı değil",
"not connected"
],
[
"Bağlı kulaklık ve farenin pili.",
"Battery of connected headphones and mouse."
],
[
"Başka bir renk seç",
"Choose another colour"
],
[
"Başlat menüsü kısayolu",
"Start menu shortcut"
],
[
"Bekleme",
"Wait"
],
[
"Berrak",
"Clear"
],
[
"Beyaz",
"White"
],
[
"Bildirim alanındaki simgeler, oka tıklayınca.",
"Notification area icons, behind the arrow."
],
[
"Bildirim alanındaki simgeler. Oka tıklayınca panel açılır.",
"Notification area icons. A click on the arrow opens the panel."
],
[
"Bir ekran bağlayınca dock orada kendiliğinden belirir.",
"Plug in a screen and the dock appears there on its own."
],
[
"Bir pencere dock'a değince dock aşağı çekilir. Fareyi ekranın altına götürünce geri gelir.",
"When a window touches the dock, the dock slides down. Move the pointer to the bottom of the screen and it comes back."
],
[
"Bir pencere ekranı doldurunca dock o uygulamanın rengine bürünür.",
"When a window fills the screen, the dock takes on that app's colour."
],
[
"Bir pencere ekranı doldurunca dock onun rengini alır.",
"When a window fills the screen, the dock takes its colour."
],
[
"Bluetooth pil",
"Bluetooth battery"
],
[
"Boyut",
"Size"
],
[
"Boyut, cam, karolar, ayraçlar.",
"Size, glass, tiles, separators."
],
[
"Boş alan",
"Free space"
],
[
"Bu dosya okunamadı; HotDock ayarları dosyası mı?",
"This file couldn't be read; is it a HotDock settings file?"
],
[
"Bu ekranda dock",
"Dock on this screen"
],
[
"Bu modda uygulama renkleri kapanır: pencere ekranı doldurunca dock zaten çekilir.",
"App colours are off in this mode: when a window fills the screen, the dock steps away anyway."
],
[
"Bugünü ve daha geniş ızgarayı gösterir.",
"Shows today and a wider grid."
],
[
"Buzlu",
"Frosted"
],
[
"Büyük",
"Large"
],
[
"CPU ve RAM çubuklarını gösterir.",
"Shows the CPU and RAM bars."
],
[
"Cam",
"Glass"
],
[
"Cam koyuluğu",
"Glass darkness"
],
[
"Doku",
"Grain"
],
[
"Masaüstünü göster",
"Show desktop"
],
[
"Tıklayınca bütün pencereler küçülür ve masaüstü görünür; bir daha tıklayınca hepsi geri gelir. Klavyedeki Win+D ile aynı.",
"A click minimizes every window and shows the desktop; another click brings them all back. The same as Win+D on the keyboard."
],
[
"Pencereleri küçültür, bir daha tıklayınca geri getirir.",
"Minimizes the windows; another click brings them back."
],
[
"Windows görev çubuğunun en sağındaki ince şeridin yerine geçer.",
"Takes the place of the thin strip at the far right of the Windows taskbar."
],
[
"Klavye kısayolu",
"Keyboard shortcut"
],
[
"Karolar arası boşluk",
"Space between tiles"
],
[
"Yalnızca yan yana duran karolar; ayraçların yanı değişmez.",
"Only between tiles side by side; the room beside separators stays."
],
[
"Doku yoğunluğu",
"Grain strength"
],
[
"Windows'un kendi görev çubuğundaki gibi camın üstünde ince bir kumlanma.",
"A fine grain over the glass, as on Windows' own taskbar."
],
[
"Claude Code oturum ve haftalık kullanım. Yalnızca okur.",
"Claude Code session and weekly usage. Read only."
],
[
"Claude Code'daki oturum ve haftalık kullanımın. Dar hâlde oturum ve kalan süre; üstüne gelince haftalık da görünür.",
"Your session and weekly usage in Claude Code. Narrow, the session and time left; on hover, the week too."
],
[
"Claude Code'u aç",
"Open Claude Code"
],
[
"Claude Code'un bu bilgisayardaki girişini yalnızca okur: yenilemez, hiçbir şey yazmaz. İnternette yalnızca api.anthropic.com ile konuşur. Varsayılan kapalı.",
"Only reads Claude Code's sign-in on this computer: never refreshes it, never writes anything. On the internet it talks only to api.anthropic.com. Off by default."
],
[
"Claude kullanımı",
"Claude usage"
],
[
"Daralma gecikmesi",
"Narrowing delay"
],
[
"Davranış",
"Behaviour"
],
[
"Davranış'ta değiştir",
"Change in Behaviour"
],
[
"Depolama",
"Storage"
],
[
"Dil",
"Language"
],
[
"Dil ve biçim",
"Language and format"
],
[
"Disklerdeki boş alan.",
"Free space on your drives."
],
[
"Diğer ekranlardaki dock",
"Docks on other screens"
],
[
"Dock aşağıdaki renklere bürünür.",
"The dock takes on the colours below."
],
[
"Dock gizli durur. Fareyi ekranın altına götürünce gelir.",
"The dock stays hidden. Move the pointer to the bottom of the screen and it comes."
],
[
"Dock hep görünür; ekranı dolduran pencereler dock'un üstünde biter.",
"The dock is always visible; windows that fill the screen end above it."
],
[
"Dock her zamanki camıyla kalır.",
"The dock keeps its usual glass."
],
[
"Dock'ta",
"On the dock"
],
[
"Dock'ta, soldan sağa",
"On the dock, left to right"
],
[
"Dock'taki widget'lar",
"Widgets on the dock"
],
[
"Dock'takiler",
"On the dock"
],
[
"Dock'tan kaldır",
"Remove from dock"
],
[
"Dock'u kilitle",
"Lock the dock"
],
[
"Dock'un arkası yumuşakça bulanıklaşır.",
"What's behind the dock is softly blurred."
],
[
"Dock'un arkası bulanıklaşmadan, olduğu gibi görünür.",
"What's behind the dock shows as it is, not blurred."
],
[
"Dock'un görünümü",
"The dock's look"
],
[
"Dock: barın boş yerleri · Arka: dock'un arkası",
"Dock: the bar's empty parts · Back: behind the dock"
],
[
"Dosya seç…",
"Choose file…"
],
[
"Dosya yazılamadı.",
"The file couldn't be written."
],
[
"Doygunluk ve parlaklık (oklarla)",
"Saturation and brightness (arrow keys)"
],
[
"Düzenle",
"Edit"
],
[
"Dışa aktar",
"Export"
],
[
"Ekle",
"Add"
],
[
"Ekle, kaldır, sırala; her birinin ayarları.",
"Add, remove, reorder; each one's settings."
],
[
"Ekran",
"Screen"
],
[
"Ekran düzeni",
"Screen layout"
],
[
"Ekran eklenince, çıkarılınca ya da çözünürlük değişince dock kendiliğinden yeniden yerleşir. Windows görev çubuğu dock'un olduğu her ekranda gizli kalır.",
"When a screen is added, removed or changes resolution, the dock rearranges itself. The Windows taskbar stays hidden on every screen with a dock."
],
[
"Ekran kartı",
"Graphics card"
],
[
"Ekran kartı sıcaklığı, işlemci ve bellek.",
"Graphics card temperature, processor and memory."
],
[
"Ekran kartının sıcaklığı, işlemci ve bellek. Üstüne gelince çubuklar da görünür.",
"The graphics card's temperature, processor and memory. On hover, the bars too."
],
[
"Ekrana yapışık",
"On the screen's edge"
],
[
"Ekranlar",
"Screens"
],
[
"Ekranı doldurunca",
"When it fills the screen"
],
[
"Fare geldikten ne kadar sonra.",
"How long after the pointer arrives."
],
[
"Fare tekerleği",
"Mouse wheel"
],
[
"Fare çekildikten ne kadar sonra.",
"How long after the pointer leaves."
],
[
"Galeri",
"Gallery"
],
[
"Gece",
"Night"
],
[
"Genişleme gecikmesi",
"Widening delay"
],
[
"GitHub anahtarı",
"GitHub key"
],
[
"GitHub etkinliği",
"GitHub activity"
],
[
"GitHub'a ulaşılamadı; biraz sonra yeniden denenecek",
"Couldn't reach GitHub; it will try again soon"
],
[
"GitHub'da Settings → Developer settings → Fine-grained tokens → Generate new token.",
"On GitHub: Settings → Developer settings → Fine-grained tokens → Generate new token."
],
[
"Gizleme",
"Hiding"
],
[
"Gizlensin",
"Hide it"
],
[
"Gizlilik",
"Privacy"
],
[
"Görünüm",
"Appearance"
],
[
"Göster",
"Show"
],
[
"Gün adı, tarih ve saat. Tıklayınca Windows'un takvimi açılır.",
"Day, date and time. A click opens Windows' calendar."
],
[
"Gün adı, tarih ve saat; tıklayınca takvim.",
"Day, date and time; a click opens the calendar."
],
[
"Günlük klasörünü aç",
"Open the log folder"
],
[
"Haftalık satırını gösterir.",
"Shows the weekly row."
],
[
"Hakkında",
"About"
],
[
"Hareket",
"Motion"
],
[
"Hata kayıtları yalnızca bu bilgisayarda durur.",
"Error records stay on this computer only."
],
[
"Hazır temalar",
"Themes"
],
[
"Hemen yeniden sorar",
"Asks again at once"
],
[
"Claude Code'u açar, oturum yenilenir",
"Opens Claude Code, which renews the sign-in"
],
[
"Hepsi",
"All"
],
[
"Hep",
"Always"
],
[
"Her şey ilk açılıştaki hâline döner. Sabit uygulamalar kalır.",
"Everything goes back to how it was the first time. Pinned apps stay."
],
[
"Hesap",
"Account"
],
[
"Hesaplar",
"Accounts"
],
[
"Hiçbir şey çalmıyorken",
"When nothing is playing"
],
[
"Hiçbiri",
"Nothing"
],
[
"HotDock açık",
"HotDock is on"
],
[
"HotDock güncelleme denetlemez; yeni sürümler GitHub'da yayımlanır.",
"HotDock doesn't check for updates; new versions are published on GitHub."
],
[
"HotDock hiçbir veri göndermez, güncelleme denetlemez. İnternete yalnızca açtığın widget'lar çıkar:",
"HotDock sends no data and doesn't check for updates. Only the widgets you turn on go online:"
],
[
"HotDock kapalı",
"HotDock is off"
],
[
"HotDock: Ana sayfa",
"HotDock: Home"
],
[
"Inter yazı tipi",
"Inter typeface"
],
[
"Kaldır",
"Remove"
],
[
"Kapalı",
"Off"
],
[
"Kapalı · akıllı gizleme açık",
"Off · smart hiding is on"
],
[
"Kapalıyken diğer ekranlarda yalnızca uygulamalar olur.",
"When off, other screens show apps only."
],
[
"Kapat",
"Close"
],
[
"Karo koyuluğu",
"Tile darkness"
],
[
"Karo yerinde kalırsa uygulamalar kaymaz.",
"If the tile stays, the apps don't shift."
],
[
"Karoların genişlemesi, simgelerin kayması, logonun sallanması.",
"Tiles widening, icons sliding, the logo's wiggle."
],
[
"Kategori",
"Category"
],
[
"Katkı ızgaran, bu hafta ve serin.",
"Your contribution grid, this week and your streak."
],
[
"Katkı ızgaran, bu hafta ve serin. Üstüne gelince bugünkü katkılar da görünür.",
"Your contribution grid, this week and your streak. On hover, today's contributions too."
],
[
"Kaydedildi.",
"Saved."
],
[
"Kaydet",
"Save"
],
[
"Kaydettiğin dosyadan ayarları geri yükler.",
"Loads settings back from a file you saved."
],
[
"Kaydet…",
"Save…"
],
[
"Kaynak kodu",
"Source code"
],
[
"Kendi rengin",
"Your own colour"
],
[
"Kompakt",
"Compact"
],
[
"Kopyalandı",
"Copied"
],
[
"Koyu",
"Dark"
],
[
"Kulaklık",
"Headphones"
],
[
"Köşe yuvarlaklığı",
"Corner roundness"
],
[
"Listede olmayan uygulamalar",
"Apps not on the list"
],
[
"Masaüstü kısayolu",
"Desktop shortcut"
],
[
"Mavi",
"Blue"
],
[
"Medya",
"Media"
],
[
"Neredeyse opak; dikkat dağıtmaz.",
"Almost opaque; nothing distracting."
],
[
"Nokta opaklığı",
"Dot strength"
],
[
"Normal",
"Normal"
],
[
"Normal görünüm",
"Normal look"
],
[
"Odak",
"Focus"
],
[
"Odak zamanlayıcısı",
"Focus timer"
],
[
"Oluştur",
"Create"
],
[
"Orta",
"Medium"
],
[
"Orta tık",
"Middle click"
],
[
"Otomatik gizle",
"Auto-hide"
],
[
"Oturum açınca HotDock kendiliğinden gelir.",
"HotDock comes up by itself when you sign in."
],
[
"Oyun, video ve sunumlar dock'un üstüne çıkar.",
"Games, videos and presentations come over the dock."
],
[
"Panelde satır başına",
"Per row in the panel"
],
[
"Pembe",
"Pink"
],
[
"Pencere önizlemeleri",
"Window previews"
],
[
"Pencereyi kapat",
"Close the window"
],
[
"Rasmus Andersson",
"Rasmus Andersson"
],
[
"Renk değişimi",
"Colour change"
],
[
"Renk kodu",
"Colour code"
],
[
"Renk modu",
"Colour mode"
],
[
"Renk seç",
"Choose a colour"
],
[
"Renk ve cam",
"Colour and glass"
],
[
"Saat",
"Clock"
],
[
"Saat biçimi",
"Clock format"
],
[
"Sabitlenmiş ve açık uygulamalar. Dock'tan kaldırılamaz; sürükleyerek widget'ların arasında yerini seçebilirsin.",
"Pinned and running apps. They can't be removed from the dock; drag them to choose their place among the widgets."
],
[
"Sanatçı",
"Artist"
],
[
"Seçili widget",
"Selected widget"
],
[
"Shift + tık yeni pencere açar. Ctrl + Shift + tık yönetici olarak açar.",
"Shift + click opens a new window. Ctrl + Shift + click opens as administrator."
],
[
"Simgeler Windows'un kendi tepsisiyle aynı kalır.",
"The icons stay the same as in Windows' own notification area."
],
[
"Simgeler ve widget'lar sürüklenip yer değiştirmez.",
"Icons and widgets can't be dragged to another place."
],
[
"Sistem",
"System"
],
[
"Sistem göstergeleri",
"System gauges"
],
[
"Sorun bildir",
"Report a problem"
],
[
"Sorun giderme",
"Troubleshooting"
],
[
"Süre",
"Duration"
],
[
"Sürükleyerek sırala. Bu sayfa açıkken dock'ta da sürükleyebilir, − ile kaldırabilirsin. Yeni widget'lar Galeri'den eklenir; ayraçları buradan ekleyip istediğin yere sürükle.",
"Drag to reorder. While this page is open you can also drag them on the dock, and take one off with its −. New widgets come from the Gallery; add separators here and drag them where you like."
],
[
"Sürüm bilgisini kopyala",
"Copy version info"
],
[
"Sürümler",
"Releases"
],
[
"Sıcak, kahve tonlu cam.",
"Warm, brown-tinted glass."
],
[
"Sıfırla",
"Reset"
],
[
"Sıfırla…",
"Reset…"
],
[
"Sıfırlandı",
"Reset done"
],
[
"Tam ekranda çekil",
"Step behind full-screen apps"
],
[
"Tamam",
"Done"
],
[
"Tarih ve saat",
"Date and time"
],
[
"Tema, Dock sayfasındaki cam, karo ve nokta ayarlarını birlikte değiştirir; sonra tek tek oynayabilirsin.",
"A theme changes the Dock page's glass, tile and dot settings together; you can adjust each one afterwards."
],
[
"Temalar",
"Themes"
],
[
"Tepsi",
"Notification area"
],
[
"Tercihler",
"Preferences"
],
[
"Turuncu",
"Orange"
],
[
"Tüm ayarları tek bir dosyaya kaydeder.",
"Saves every setting into one file."
],
[
"Tümü",
"All"
],
[
"Türkçe",
"Türkçe"
],
[
"Tıklama ve sürükleme",
"Clicking and dragging"
],
[
"Tıklayınca",
"On click"
],
[
"Uygulama rengine bürün",
"Take on the app's colour"
],
[
"Uygulama renkleri",
"App colours"
],
[
"Uygulamalar",
"Apps"
],
[
"Varsayılan arka rengi",
"Default back colour"
],
[
"Varsayılan dock rengi",
"Default dock colour"
],
[
"Varsayılan renk",
"Default colour"
],
[
"Varsayılan renkler",
"Default colours"
],
[
"Varsayılan. Koyu cam, turuncu noktalar.",
"The default. Dark glass, orange dots."
],
[
"Varsayılanlar şimdiki hâl: anında genişler, 120 ms sonra daralır.",
"Defaults: widens at once, narrows after 120 ms."
],
[
"Vazgeç",
"Cancel"
],
[
"itoa, memchr, proc-macro2, quote, syn, unicode-ident, zmij. Hepsinin lisans metinleri, sürüm paketindeki THIRD-PARTY-NOTICES.txt dosyasında.",
"itoa, memchr, proc-macro2, quote, syn, unicode-ident, zmij. All their licence texts are in THIRD-PARTY-NOTICES.txt, in the release package."
],
[
"Bu bilgisayara kur",
"Install on this computer"
],
[
"HotDock şu an indirildiği yerden çalışıyor. Kurunca kendi klasörüne taşınır, Başlat menüsüne ve Windows'un Yüklü uygulamalar listesine eklenir. Yönetici izni gerekmez.",
"HotDock is running from where it was downloaded. Installed, it moves to a folder of its own and joins the Start menu and Windows' list of installed apps. No administrator rights needed."
],
[
"Kur",
"Install"
],
[
"Kuruluyor…",
"Installing…"
],
[
"Bunu kur",
"Install this one"
],
[
"Kaldır…",
"Uninstall…"
],
[
"HotDock kaldırılsın mı?",
"Uninstall HotDock?"
],
[
"Windows görev çubuğun geri gelir; HotDock artık Windows ile başlamaz, kısayolları ve klasörü silinir.",
"The Windows taskbar comes back; HotDock no longer starts with Windows, and its shortcuts and folder are deleted."
],
[
"Ayarlarımı da sil",
"Delete my settings too"
],
[
"Kapalıysa yeniden kurduğunda kaldığın yerden devam edersin.",
"Off, you pick up where you left off if you install it again."
],
[
"Evet, kaldır",
"Yes, uninstall"
],
[
"Vurgu rengi",
"Accent colour"
],
[
"Widget ara",
"Search widgets"
],
[
"Widget ekle",
"Add widget"
],
[
"Widget galerisi",
"Widget gallery"
],
[
"Widget listesi",
"Widget list"
],
[
"Widget'lar",
"Widgets"
],
[
"Widget'lar'a git",
"Go to Widgets"
],
[
"Widget'ları düzenle",
"Edit widgets"
],
[
"Windows görev çubuğu geri geldi. Bu pencereyi kapatınca HotDock da kapanır.",
"The Windows taskbar is back. Closing this window closes HotDock too."
],
[
"Windows görev çubuğunun yerinde. Kapatırsan görev çubuğu ve tepsi hemen geri gelir.",
"In place of the Windows taskbar. Turn it off and the taskbar and notification area come back at once."
],
[
"Windows ile başlat",
"Start with Windows"
],
[
"Windows için açık kaynak dock. Görev çubuğunun yerine geçer; cam görünüm, widget'lar ve hızlı animasyonlar.",
"An open source dock for Windows. It takes the taskbar's place: a glass look, widgets and quick animations."
],
[
"Windows'a uy",
"As Windows"
],
[
"Windows'ta açıksa animasyonlar kısalır.",
"If it's on in Windows, animations get shorter."
],
[
"Windows'un \"hareketi azalt\" ayarına uy",
"Follow Windows' \"reduce motion\" setting"
],
[
"Windows'un ayarı",
"Windows' setting"
],
[
"Windows'un medya oturumunu okur; internete çıkmaz.",
"Reads Windows' media session; doesn't go online."
],
[
"Yakında",
"Soon"
],
[
"Yalnızca o ekrandakiler",
"Only those on that screen"
],
[
"Yeni anahtar",
"New key"
],
[
"Yeni pencere",
"New window"
],
[
"Yeni takılan ekranlarda da aç",
"Also on newly plugged-in screens"
],
[
"Yerinde kalsın",
"Keep it in place"
],
[
"Yeşil",
"Green"
],
[
"Yükleme",
"Upload"
],
[
"anahtar gerekir",
"needs a key"
],
[
"genişler",
"widens"
],
[
"sabit",
"fixed"
],
[
"itoa, memchr, syn ve diğerleri",
"itoa, memchr, syn and others"
],
[
"yeterli; başka izin gerekmez.",
"is enough; no other permission is needed."
],
[
"Çalan parça",
"Now playing"
],
[
"Çalan parça, kapak ve oynat düğmesi. Üstüne gelince önceki ve sonraki çıkar; birden çok kaynak varsa kapağın yanındaki okla seçilir.",
"What's playing, the cover and a play button. On hover, previous and next appear; with more than one source, the arrow next to the cover picks one."
],
[
"Çalan parça, kapak ve oynat düğmesi; üstüne gelince önceki ve sonraki.",
"What's playing, the cover and a play button; on hover, previous and next."
],
[
"Çalışma ve mola süreleri.",
"Work and break times."
],
[
"Çalışmayan uygulamaların adını gösterir.",
"Shows the names of apps that aren't running."
],
[
"Önceki ve sonraki düğmeleri gösterir.",
"Shows the previous and next buttons."
],
[
"Öndeki uygulamanın noktası her zaman tam renk.",
"The app in front always has its dot in the full colour."
],
[
"Öndeki uygulamaya tıklayınca küçült",
"Minimize the app in front when clicked"
],
[
"Önizleme",
"Preview"
],
[
"Önizleme: listede olmayan bir uygulama ekranı doldurduğunda",
"Preview: when an app not on the list fills the screen"
],
[
"Üstüne gelince",
"On hover"
],
[
"Üstüne gelince genişlesin",
"Widen on hover"
],
[
"İki öğe arasına ince bir çizgi. Sürükleyerek istediğin yere koy; istediğin kadar ekleyebilirsin.",
"A thin line between two items. Drag it where you like; add as many as you want."
],
[
"İkinci ekran",
"Second screen"
],
[
"İlerleme çizgisi rengi",
"Progress line colour"
],
[
"İnce cam; duvar kâğıdın öne çıkar.",
"Thin glass; your wallpaper comes forward."
],
[
"İndirme",
"Download"
],
[
"İnternette yalnızca api.github.com ile konuşur. Tıklayınca hemen yeniden sorar; anahtar yoksa buraya getirir.",
"On the internet it talks only to api.github.com. A click asks again at once; with no key, it brings you here."
],
[
"İsim etiketi",
"Name label"
],
[
"İstediğin kadar ayracı Widget'lar sayfasında ekleyip istediğin yere sürükleyebilirsin.",
"Add as many separators as you like on the Widgets page and drag them anywhere."
],
[
"İçe aktar",
"Import"
],
[
"İşlemci sıcaklığı çekirdek sürücüsü gerektirdiği için yok. Tıklayınca Görev Yöneticisi açılır.",
"No processor temperature: it would need a kernel driver. A click opens Task Manager."
],
[
"CUMARTESİ",
"SATURDAY"
],
[
"PAZAR",
"SUNDAY"
],
[
"PAZARTESİ",
"MONDAY"
],
[
"SALI",
"TUESDAY"
],
[
"ÇARŞAMBA",
"WEDNESDAY"
],
[
"PERŞEMBE",
"THURSDAY"
],
[
"CUMA",
"FRIDAY"
],
[
"Hiçbir şey çalmıyor",
"Nothing playing"
],
[
"Çalmıyor",
"Not playing"
],
[
"Simge yok",
"No icons"
]
]);
EN_WORDS.set("Ara", "Search");
const EN_PATTERNS = [
  [/^%(\d+) · şarj oluyor( · enerji tasarrufu)?$/, (m, p, e) => `${p}% · charging${e ? " · energy saver" : ""}`],
  [/^%(\d+) · prize takılı( · enerji tasarrufu)?$/, (m, p, e) => `${p}% · plugged in${e ? " · energy saver" : ""}`],
  [/^%(\d+) · pilde( · enerji tasarrufu)?$/, (m, p, e) => `${p}% · on battery${e ? " · energy saver" : ""}`],
  [/^Kurulu · sürüm (.*)$/, "Installed · version $1"],
  [/^Kurulu sürüm (.*)$/, "Installed version $1"],
  [/^Bu pencere başka bir kopyadan açıldı \(sürüm (.*)\)\. Kurarsan kurulu olanın yerine geçer\.$/, "This window comes from another copy (version $1). Installed, it takes the place of the installed one."],
  [/^Kurulamadı: (.*)$/, "Couldn't install: $1"],
  [/^(.+) listeden çıkar$/, "Remove $1 from the list"],
  [/^(.+): dock rengi$/, "$1: dock colour"],
  [/^(.+): arka rengi$/, "$1: back colour"],
  [/^Birincil ekran · (.+)$/, "Main screen · $1"],
  [/^(\d+ × \d+) · %(\d+) · (\d+) Hz · solda$/, "$1 · $2% · $3 Hz · on the left"],
  [/^(\d+ × \d+) · %(\d+) · (\d+) Hz · sağda$/, "$1 · $2% · $3 Hz · on the right"],
  [/^(\d+ × \d+) · %(\d+) · (\d+) Hz$/, "$1 · $2% · $3 Hz"],
  [/^Bağlı · (.+)$/, "Connected · $1"],
  [/^Açık · (\d+) uygulama$/, "On · $1 apps"],
  [/^Önizleme: (.+) ekranı doldurduğunda$/, "Preview: when $1 fills the screen"],
  [/^Ekran (\d+)$/, "Screen $1"],
  [/^(.+) · (\d+) paket$/, "$1 · $2 packages"],
  [/^(\d+) paket$/, "$1 packages"],
  [/^(\d+) simge$/, "$1 icons"],
  [/^(\d+) seri$/, "$1 streak"],
  [/^(\d+) hafta$/, "$1 week"],
  [/^Sürüm (.+) · geliştirme sürümü$/, "Version $1 · development build"],
  [/^%(\d+)$/, "$1%"],
  [/^Sesi %(\d+) değiştirir$/, "Changes the volume by $1%"],
  [/^Oturum(\s+)(\d+)s (\d+)dk$/, "Session$1$2h $3m"],
  [/^Oturum(\s+)(\S+)(\s+)%(\d+)$/, "Session$1$2$3$4%"],
  [/^Haftalık(\s+)(\S+)(\s+)%(\d+)$/, "Weekly$1$2$3$4%"]
];

function english() {
  const choice = S["prefs.lang"];
  return choice === 2 || (choice !== 1 && !/^tr\b/i.test(navigator.language || ""));
}
function inEnglish(text) {
  const plain = text.trim();
  if (!plain) return text;
  let found = EN_WORDS.get(plain);
  if (found === undefined) {
    for (const [pattern, out] of EN_PATTERNS) {
      if (pattern.test(plain)) { found = plain.replace(pattern, out); break; }
    }
  }
  return found === undefined ? text : text.replace(plain, found);
}
// What the page says, in the language the user reads (for texts built outside drawing).
const say = (text) => (english() ? inEnglish(text) : text);
function translate(root) {
  if (!english()) return;
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
    acceptNode: (node) => (node.parentElement && node.parentElement.closest("script, style, input, textarea") ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT),
  });
  let node;
  while ((node = walker.nextNode())) {
    const turned = inEnglish(node.nodeValue);
    if (turned !== node.nodeValue) node.nodeValue = turned;
  }
  [root, ...root.querySelectorAll("[aria-label], [title], [placeholder], [alt]")].forEach((el) => {
    if (!el.getAttribute) return;
    for (const name of ["aria-label", "title", "placeholder", "alt"]) {
      const value = el.getAttribute(name);
      if (value) {
        const turned = inEnglish(value);
        if (turned !== value) el.setAttribute(name, turned);
      }
    }
  });
}

// ---------------------------------------------------------------- colour picker

// Our own colour picker in place of Windows' colour window: there, a dark starting colour
// left the brightness bar at the bottom, so every click on the rainbow gave the same
// near-black. Here the square is brightness and saturation together, the bar the hue, and
// the code can be typed. The page (and the dock) change when the pointer is let go, a key
// rests, or a code is entered — not on every move.
const picker = { el: null, h: 0, s: 0, v: 0, apply: null, from: null, timer: 0 };

function hexToHsv(hex) {
  const m = /^#?([0-9a-f]{6})$/i.exec(String(hex || "").trim());
  if (!m) return null;
  const n = parseInt(m[1], 16);
  const r = (n >> 16 & 255) / 255, g = (n >> 8 & 255) / 255, b = (n & 255) / 255;
  const max = Math.max(r, g, b), min = Math.min(r, g, b), d = max - min;
  let h = 0;
  if (d) h = max === r ? ((g - b) / d + 6) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
  return { h: h * 60, s: max ? d / max : 0, v: max };
}
function hsvToHex(h, s, v) {
  const f = (n) => {
    const k = (n + h / 60) % 6;
    return Math.round(255 * (v - v * s * Math.max(0, Math.min(k, 4 - k, 1))));
  };
  return "#" + [f(5), f(3), f(1)].map((c) => c.toString(16).padStart(2, "0")).join("").toUpperCase();
}

function makePicker() {
  const el = document.createElement("div");
  el.id = "picker";
  el.hidden = true;
  el.setAttribute("role", "dialog");
  el.setAttribute("aria-label", "Renk seç");
  el.innerHTML = `<div class="sv" tabindex="0" role="slider" aria-label="Doygunluk ve parlaklık (oklarla)"><i class="knob"></i></div>
<div class="hue" tabindex="0" role="slider" aria-label="Ton" aria-valuemin="0" aria-valuemax="360"><i class="knob"></i></div>
<div class="prow"><span class="pv"></span><input class="hex" maxlength="7" spellcheck="false" autocomplete="off" aria-label="Renk kodu"><button class="btn" data-picker-done>Tamam</button></div>`;
  document.body.appendChild(el);
  picker.el = el;
  translate(el);

  const sv = el.querySelector(".sv"), hue = el.querySelector(".hue"), hex = el.querySelector(".hex");
  const follow = (area, move) => (event) => {
    if (event.button !== 0) return;
    event.preventDefault();
    area.setPointerCapture(event.pointerId);
    area.focus();
    move(event);
    const moving = (e) => move(e);
    const done = () => {
      area.removeEventListener("pointermove", moving);
      area.removeEventListener("pointerup", done);
      area.removeEventListener("pointercancel", done);
      commitPicker();
    };
    area.addEventListener("pointermove", moving);
    area.addEventListener("pointerup", done);
    area.addEventListener("pointercancel", done);
  };
  sv.addEventListener("pointerdown", follow(sv, (e) => {
    const r = sv.getBoundingClientRect();
    picker.s = Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
    picker.v = 1 - Math.min(1, Math.max(0, (e.clientY - r.top) / r.height));
    showPicker();
  }));
  hue.addEventListener("pointerdown", follow(hue, (e) => {
    const r = hue.getBoundingClientRect();
    picker.h = 360 * Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
    showPicker();
  }));
  // Arrow keys move in small steps (Shift: bigger); the colour is taken a moment after
  // the last key.
  const keys = (area) => (event) => {
    const step = event.shiftKey ? 0.1 : 0.02;
    const k = event.key;
    if (area === sv) {
      if (k === "ArrowLeft") picker.s = Math.max(0, picker.s - step);
      else if (k === "ArrowRight") picker.s = Math.min(1, picker.s + step);
      else if (k === "ArrowUp") picker.v = Math.min(1, picker.v + step);
      else if (k === "ArrowDown") picker.v = Math.max(0, picker.v - step);
      else return;
    } else {
      if (k === "ArrowLeft" || k === "ArrowDown") picker.h = Math.max(0, picker.h - step * 180);
      else if (k === "ArrowRight" || k === "ArrowUp") picker.h = Math.min(360, picker.h + step * 180);
      else return;
    }
    event.preventDefault();
    showPicker();
    clearTimeout(picker.timer);
    picker.timer = setTimeout(commitPicker, 350);
  };
  sv.addEventListener("keydown", keys(sv));
  hue.addEventListener("keydown", keys(hue));
  hex.addEventListener("input", () => {
    const hsv = hexToHsv(hex.value);
    if (hsv) { Object.assign(picker, hsv); showPicker(true); }
  });
  hex.addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      const hsv = hexToHsv(hex.value);
      if (hsv) { Object.assign(picker, hsv); showPicker(); commitPicker(); closePicker(false); }
    }
  });
  hex.addEventListener("focus", () => hex.select());
  el.querySelector("[data-picker-done]").addEventListener("click", () => { commitPicker(); closePicker(false); });
  // A press anywhere else closes it (what was let go is already taken).
  document.addEventListener("pointerdown", (event) => {
    if (!el.hidden && !el.contains(event.target) && !event.target.closest("[data-pick]")) closePicker(false);
  }, true);
}

function showPicker(typing) {
  const el = picker.el, colour = hsvToHex(picker.h, picker.s, picker.v);
  el.style.setProperty("--h", String(Math.round(picker.h)));
  const sv = el.querySelector(".sv .knob"), hue = el.querySelector(".hue .knob");
  sv.style.left = `${picker.s * 100}%`;
  sv.style.top = `${(1 - picker.v) * 100}%`;
  sv.style.background = colour;
  hue.style.left = `${picker.h / 3.6}%`;
  el.querySelector(".hue").setAttribute("aria-valuenow", String(Math.round(picker.h)));
  el.querySelector(".sv").setAttribute("aria-valuetext", colour);
  el.querySelector(".pv").style.background = colour;
  if (!typing) el.querySelector(".hex").value = colour;
}

function commitPicker() {
  clearTimeout(picker.timer);
  if (picker.apply) picker.apply(hsvToHex(picker.h, picker.s, picker.v));
}

function closePicker(back) {
  if (!picker.el || picker.el.hidden) return;
  picker.el.hidden = true;
  picker.apply = null;
  // Back to the button it opened from (it may have been drawn anew).
  if (back && picker.from) {
    const again = document.querySelector(`[data-pick="${CSS.escape(picker.from)}"]`);
    if (again) again.focus({ preventScroll: true });
  }
}

// What a picker button changes: a colour of its own next to a row of colours (and it is
// chosen), a single colour setting, or one of an app's two colours.
function openPicker(button) {
  if (!picker.el) makePicker();
  const pick = button.dataset.pick;
  const [mode, a, b, c] = pick.split("|");
  let start, apply;
  if (mode === "custom") {
    const chosen = button.parentElement.querySelector('[aria-pressed="true"]');
    start = S[c] || (chosen && getComputedStyle(chosen).backgroundColor) || "#FF9F0A";
    apply = (hex) => {
      if (S[c] === hex && JSON.stringify(S[a]) === b) return;
      S[c] = hex;
      send("set", { key: c, value: hex });
      set(a, JSON.parse(b));
    };
  } else if (mode === "colour") {
    start = S[a];
    apply = (hex) => { if (S[a] !== hex) { ui.app = -1; set(a, hex); } };
  } else {
    const i = Number(a);
    start = ((S["apps.list"] || [])[i] || {})[b];
    apply = (hex) => {
      const list = S["apps.list"] || [];
      if (!list[i] || list[i][b] === hex) return;
      ui.app = i;
      set("apps.list", list.map((app, k) => (k === i ? Object.assign({}, app, { [b]: hex }) : app)));
    };
  }
  // A colour the page shows as rgb(...) becomes its code.
  const rgb = /^rgb\((\d+),\s*(\d+),\s*(\d+)\)$/.exec(start || "");
  if (rgb) start = "#" + rgb.slice(1).map((n) => Number(n).toString(16).padStart(2, "0")).join("");
  Object.assign(picker, hexToHsv(start) || { h: 30, s: 0.95, v: 1 }, { apply, from: pick });
  const el = picker.el;
  el.hidden = false;
  showPicker();
  // Below the button, or above it if there is no room; always inside the window.
  const r = button.getBoundingClientRect(), w = el.offsetWidth, h = el.offsetHeight;
  const left = Math.min(Math.max(8, r.left + r.width / 2 - w / 2), innerWidth - w - 8);
  const top = r.bottom + 8 + h <= innerHeight - 8 ? r.bottom + 8 : Math.max(8, r.top - 8 - h);
  el.style.left = `${Math.round(left)}px`;
  el.style.top = `${Math.round(top)}px`;
  el.querySelector(".sv").focus({ preventScroll: true });
}

let dragged = false;
document.addEventListener("pointerdown", (event) => {
  const row = event.target.closest(".wrow");
  if (!row || event.button !== 0) return;
  const startY = event.clientY;
  const rows = [...document.querySelectorAll(".wrow")];
  const from = rows.indexOf(row);
  let to = from;
  dragged = false;
  const move = (e) => {
    const dy = e.clientY - startY;
    if (!dragged && Math.abs(dy) < 4) return;
    dragged = true;
    row.classList.add("dragging");
    row.style.transform = `translateY(${dy}px)`;
    const centre = row.getBoundingClientRect().top + row.offsetHeight / 2;
    to = rows.filter((r) => r !== row).filter((r) => r.getBoundingClientRect().top + r.offsetHeight / 2 < centre).length;
  };
  const up = () => {
    document.removeEventListener("pointermove", move);
    document.removeEventListener("pointerup", up);
    if (dragged && to !== from) {
      const list = onDock();
      const [id] = list.splice(from, 1);
      list.splice(to, 0, id);
      set("widgets.dock", list);
    } else if (dragged) {
      draw();
    }
    setTimeout(() => { dragged = false; }, 0);
  };
  document.addEventListener("pointermove", move);
  document.addEventListener("pointerup", up);
});

window.addEventListener("hashchange", () => { ui.adding = false; draw(); send("shown", { page: current() }); });
if (host) {
  host.addEventListener("message", (event) => {
    const message = event.data || {};
    if (message.kind === "state") {
      S = Object.assign({}, DEFAULTS, message.prefs || {});
      F = Object.assign(F, message.facts || {});
      syncClaude();
      draw();
    } else if (message.kind === "file") {
      ui.file = { what: message.what, ok: !!message.ok };
      draw();
      clearTimeout(ui.fileTimer);
      ui.fileTimer = setTimeout(() => { ui.file = null; if (current() === "prefs") draw(); }, 6000);
    } else if (message.kind === "page" && PAGES[message.page]) {
      location.hash = message.page;
    } else if (message.kind === "install") {
      // "Kur" did not work (when it does, the installed copy takes over).
      ui.installing = false;
      ui.installError = message.error || "?";
      draw();
    } else if (message.kind === "select" && widgetOf(message.widget)) {
      // A widget clicked on the dock while it is being edited: its settings.
      ui.widget = message.widget;
      if (current() === "widgets-dock") draw();
      else location.hash = "widgets-dock";
    }
  });
}

// Pressing the header (not its button) moves the window.
document.getElementById("header").addEventListener("mousedown", (event) => {
  if (event.button === 0 && !event.target.closest("button")) {
    event.preventDefault();
    send("drag");
  }
});
document.getElementById("close").addEventListener("click", () => send("close"));
document.addEventListener("keydown", (event) => {
  if (event.key === "Escape") {
    if (!picker.el.hidden) { closePicker(true); return; }
    if (ui.adding) { ui.adding = false; return draw(); }
    send("close");
  }
});
document.addEventListener("dragstart", (event) => event.preventDefault());

draw();
send("ready");

// Enter in the key field saves it, as the button does.
document.addEventListener("keydown", (event) => {
  if (event.key === "Enter" && event.target.id === "githubkey") {
    event.preventDefault();
    const save = document.querySelector("[data-github-save]");
    if (save) save.click();
  }
});
