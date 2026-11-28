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
const DEFAULT_APPS = [
  { name: "Spotify", exe: "spotify.exe", icon: "#1DB954", win: "#121212", bar: "#121212", back: "#000000" },
  { name: "Photoshop", exe: "photoshop.exe", icon: "#31A8FF", win: "#323232", bar: "#323232", back: "#323232" },
  { name: "Dosya Gezgini", exe: "explorer.exe", icon: "#E8B04A", win: "#1C1C1C", bar: "#1C1C1C", back: "#1C1C1C" },
  { name: "Steam", exe: "steam.exe", icon: "#2A475E", win: "#171D25", bar: "#171D25", back: "#171D25" },
  { name: "Unity", exe: "unity.exe", icon: "#4C4C4C", win: "#141414", bar: "#141414", back: "#141414" },
  { name: "VS Code", exe: "code.exe", icon: "#007ACC", win: "#191920", bar: "#191920", back: "#191920" },
  { name: "Claude", exe: "claude.exe", icon: "#D97757", win: "#191919", bar: "#191919", back: "#191919" },
];
const DEFAULTS = {
  "behaviour.hide": 0, "behaviour.fullscreen": true, "behaviour.motion": true, "behaviour.reduce": true,
  "behaviour.minimize": true, "behaviour.middle": 0, "behaviour.lock": false,
  "behaviour.previews": true, "behaviour.delay": 2, "behaviour.labels": true,
  "screens.apps": 0, "screens.widgets": true, "screens.newScreens": true,
  "themes.preset": 0, "themes.glass": 0, "themes.accent": 0, "themes.custom": "",
  "apps.on": true, "apps.rest": 0, "apps.restBar": "#1C1C20", "apps.restBack": "#1C1C20", "apps.list": DEFAULT_APPS,
  "prefs.lang": 0, "prefs.clock": 0,
  claude: false,
};
let S = Object.assign({}, DEFAULTS);
let F = { version: "0.1.0", screens: [], apps: [] };
// What only this window remembers (which screen or app is selected, open menus…).
const ui = { screen: -1, app: 0, adding: false, reset: "idle", licences: false, copied: false };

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
  dock: { title: "Dock" },
  behaviour: { title: "Davranış", draw: drawBehaviour },
  "widgets-dock": { title: "Widget'lar" },
  "widgets-gallery": { title: "Galeri" },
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

function draw() {
  const page = current();
  const info = PAGES[page];
  document.title = `HotDock ayarları: ${info.title}`;
  document.getElementById("title").textContent = info.title;
  drawSide();
  const content = document.getElementById("content");
  const keep = content.dataset.page === page ? content.scrollTop : 0;
  content.dataset.page = page;
  content.innerHTML = info.draw ? info.draw() : `<div class="soon"><b>${info.title}</b>Bu sayfa bir sonraki adımda geliyor.</div>`;
  content.scrollTop = keep;
}

// ---------------------------------------------------------------- Ana sayfa

function drawHome() {
  return `
<section class="hero"><img src="flame.png" alt="">
<div style="flex: 1; min-width: 0"><div class="title">HotDock açık</div><div class="text">Windows görev çubuğunun yerinde. Kapatırsan görev çubuğu ve tepsi hemen geri gelir.</div></div>
<button class="sw big" role="switch" aria-checked="true" aria-label="HotDock"><span></span></button></section>
${card(`<div class="r"><div class="t">Windows ile başlat<div class="d">Oturum açınca HotDock kendiliğinden gelir.</div></div><button class="sw" role="switch" aria-checked="true" aria-label="Windows ile başlat"><span></span></button></div>
<div class="r"><div class="t">Masaüstü kısayolu</div><button class="btn">Oluştur</button></div>
<div class="r"><div class="t">Başlat menüsü kısayolu</div><button class="btn">Oluştur</button></div>`)}
<div class="tiles">
<a class="tile" href="#widgets-dock"><b>Widget'ları düzenle</b><span>Ekle, kaldır, sırala; her birinin ayarları.</span></a>
<a class="tile" href="#dock"><b>Dock'un görünümü</b><span>Boyut, cam, karolar, ayraçlar.</span></a>
</div>
<div class="spacer"></div>
<p class="muted">HotDock ${esc(F.version)} · Telemetri yok, güncelleme denetimi yok. İnternete yalnızca açtığın widget'lar çıkar (Claude, GitHub). <a href="https://github.com/burakteomete/HotDock" data-external>Kaynak kodu GitHub'da</a></p>`;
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

const PRESETS = [
  ["HotDock", "Varsayılan. Koyu cam, turuncu noktalar.", "rgba(28,28,32,0.5)", "rgba(255,159,10,0.85)"],
  ["Gece", "Neredeyse opak; dikkat dağıtmaz.", "rgba(16,16,18,0.88)", "#F5F5F7"],
  ["Berrak", "İnce cam; duvar kâğıdın öne çıkar.", "rgba(28,28,32,0.18)", "#0A84FF"],
  ["Kor", "Sıcak, kahve tonlu cam.", "rgba(64,34,22,0.66)", "#FF9F0A"],
];
const ACCENTS = [["Mavi", "#0A84FF"], ["Turuncu", "#FF9F0A"], ["Yeşil", "#30D158"], ["Pembe", "#FF6482"]];
function drawThemes() {
  const presets = PRESETS.map(([name, text, glass, dot], i) =>
    `<button class="preset" data-set="themes.preset" data-value="${i}" aria-pressed="${S["themes.preset"] === i}">` +
    `<span class="wall"><span class="mini" style="background: ${glass}; --dot: ${dot}"><i style="background: #4A90D9"></i><i style="background: #E8B04A"></i><i style="background: #D97757"></i><b></b><i style="background: #3C9A5F"></i></span></span>` +
    `<span class="txt"><b>${name}</b><span>${text}</span></span></button>`).join("");
  const accents = ACCENTS.map(([name, hex], i) => `<button class="swatch-dot" data-set="themes.accent" data-value="${i}" aria-label="${name}" aria-pressed="${S["themes.accent"] === i}" style="background: ${hex}"></button>`).join("");
  const custom = S["themes.custom"];
  const customDot = custom ? `<button class="swatch-dot" data-set="themes.accent" data-value="4" aria-label="Kendi rengin" aria-pressed="${S["themes.accent"] === 4}" style="background: ${esc(custom)}"></button>` : "";
  const list = S["apps.list"] || [];
  const chip = smartHide() ? `<span class="chip warn">Kapalı · akıllı gizleme açık</span>` : `<span class="chip">${S["apps.on"] ? `Açık · ${list.length} uygulama` : "Kapalı"}</span>`;
  return `<section>${heading("Hazır temalar")}<div class="presets" role="group" aria-label="Hazır temalar">${presets}</div>
<p class="muted" style="margin: 10px 4px 0">Tema, Dock sayfasındaki cam, karo ve nokta ayarlarını birlikte değiştirir; sonra tek tek oynayabilirsin.</p></section>
<section>${heading("Renk ve cam")}${card(
    seg("themes.glass", "Cam", ["Buzlu", "Berrak"], S["themes.glass"] === 0 ? "Arkadaki duvar kâğıdı yumuşakça bulanıklaşır." : "Duvar kâğıdı daha net görünür. Wallpaper Engine açıkken buzlu cama dönülür.") +
    `<div class="r"><div class="t">Vurgu rengi<div class="d">Seçili öğeler ve odak halkası.</div></div><div role="group" aria-label="Vurgu rengi" style="display: flex; align-items: center; gap: 8px">${accents}${customDot}<label class="plus" title="Başka bir renk seç"><span aria-hidden="true">+</span><input type="color" value="${esc(custom || "#BF5AF2")}" data-custom-accent aria-label="Başka bir renk seç"></label></div></div>` +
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
<label class="swatch" style="background: ${esc(a.bar)}"><input type="color" value="${esc(a.bar)}" data-app-colour="${i}:bar" aria-label="${esc(a.name)}: dock rengi"></label>
<label class="swatch" style="background: ${esc(a.back)}"><input type="color" value="${esc(a.back)}" data-app-colour="${i}:back" aria-label="${esc(a.name)}: arka rengi"></label>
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
${S["apps.rest"] === 1 ? `<div class="r"><div class="t">Varsayılan renkler</div><span class="colh">Dock</span><label class="swatch" style="background: ${esc(S["apps.restBar"])}"><input type="color" value="${esc(S["apps.restBar"])}" data-colour="apps.restBar" aria-label="Varsayılan dock rengi"></label><span class="colh">Arka</span><label class="swatch" style="background: ${esc(S["apps.restBack"])}"><input type="color" value="${esc(S["apps.restBack"])}" data-colour="apps.restBack" aria-label="Varsayılan arka rengi"></label></div>` : ""}
</div></section></div>
<section style="position: relative">${heading("Uygulamalar")}<div class="card ${dim}" style="padding-bottom: 8px">
<div class="r" style="padding: 10px 0 6px; border-bottom: 1px solid #323238"><div class="d" style="flex: 1; margin: 0">Dock: barın boş yerleri · Arka: dock'un arkası</div><span class="colh">Dock</span><span class="colh">Arka</span><span style="width: 28px"></span></div>
${rows}
<div style="padding-top: 8px"><button class="btn" data-toggle-add aria-expanded="${ui.adding}" style="width: 100%; justify-content: center">+ Uygulama ekle</button></div></div>${pick}</section></div>`;
}

// ---------------------------------------------------------------- Tercihler

function drawPrefs() {
  const reset = ui.reset === "idle" ? `<button class="btn" data-reset="asking" style="color: #FF6961">Sıfırla…</button>`
    : ui.reset === "asking" ? `<div style="display: flex; gap: 8px"><button class="btn" data-reset="idle">Vazgeç</button><button class="btn" data-reset="done" style="background: #C4352B; color: #FFFFFF">Sıfırla</button></div>`
    : `<span style="font-size: 13px; color: #30D158">Sıfırlandı</span>`;
  const state = (on) => `<span class="chip">${on ? "Açık" : "Kapalı"}</span>`;
  return `<div class="cols"><div class="stack">
<section>${heading("Dil ve biçim")}${card(seg("prefs.lang", "Dil", ["Windows'a uy", "Türkçe", "English"]) + seg("prefs.clock", "Saat", ["Windows'a uy", "24 saat", "12 saat"]))}</section>
<section>${heading("Gizlilik")}${card(`<div class="r"><div class="d" style="margin: 0; font-size: 13px; color: #C7C7CC">HotDock hiçbir veri göndermez, güncelleme denetlemez. İnternete yalnızca açtığın widget'lar çıkar:</div></div>
<div class="r"><div class="t">Claude kullanımı<div class="d">api.anthropic.com</div></div>${state(S.claude)}</div>
<div class="r"><div class="t">GitHub etkinliği<div class="d">api.github.com</div></div>${state(false)}</div>`)}</section>
</div><div class="stack">
<section>${heading("Ayarlar dosyası")}${card(`<div class="r"><div class="t">Dışa aktar<div class="d">Tüm ayarları tek bir dosyaya kaydeder.</div></div><button class="btn">Kaydet…</button></div>
<div class="r"><div class="t">İçe aktar<div class="d">Kaydettiğin dosyadan ayarları geri yükler.</div></div><button class="btn">Dosya seç…</button></div>
<div class="r"><div class="t">Eski HotDock'tan al<div class="d">Sabit uygulamaları ve sıralarını bir kez daha alır.</div></div><button class="btn">Yeniden al</button></div>`)}</section>
<section>${heading("Sorun giderme")}${card(`<div class="r"><div class="t">Günlük klasörünü aç<div class="d">Hata kayıtları yalnızca bu bilgisayarda durur.</div></div><button class="btn">Aç</button></div>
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
${ui.licences ? `<div class="d" style="flex-basis: 100%; margin: 0">itoa, memchr, proc-macro2, quote, syn, unicode-ident, zmij. Her birinin lisans metni uygulamada tam olarak gösterilir.</div>` : ""}</div>`)}</section>`;
}

// ---------------------------------------------------------------- what the user does

document.addEventListener("click", (event) => {
  const on = (selector) => event.target.closest(selector);
  let el;
  if ((el = on("[data-sw]"))) return set(el.dataset.sw, !S[el.dataset.sw]);
  if ((el = on("[data-seg]"))) return set(el.dataset.seg, Number(el.dataset.v));
  if ((el = on("[data-set]"))) return set(el.dataset.set, JSON.parse(el.dataset.value));
  if ((el = on("[data-screen-dock]"))) {
    const s = screensInOrder()[Number(el.dataset.screenDock)];
    if (s) set(screenKey(s), !screenDock(s));
    return;
  }
  if ((el = on("[data-screen]"))) { ui.screen = Number(el.dataset.screen); return draw(); }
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
  if ((el = on("[data-reset]"))) { ui.reset = el.dataset.reset; return draw(); }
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
document.addEventListener("change", (event) => {
  const t = event.target;
  if (t.matches("[data-custom-accent]")) {
    S["themes.custom"] = t.value;
    send("set", { key: "themes.custom", value: t.value });
    return set("themes.accent", 4);
  }
  if (t.matches("[data-colour]")) { ui.app = -1; return set(t.dataset.colour, t.value); }
  if (t.matches("[data-app-colour]")) {
    const [i, part] = t.dataset.appColour.split(":");
    const list = (S["apps.list"] || []).map((a, k) => (k === Number(i) ? Object.assign({}, a, { [part]: t.value }) : a));
    ui.app = Number(i);
    return set("apps.list", list);
  }
});

window.addEventListener("hashchange", () => { ui.adding = false; draw(); send("shown", { page: current() }); });
if (host) {
  host.addEventListener("message", (event) => {
    const message = event.data || {};
    if (message.kind === "state") {
      S = Object.assign({}, DEFAULTS, message.prefs || {});
      F = Object.assign(F, message.facts || {});
      draw();
    } else if (message.kind === "page" && PAGES[message.page]) {
      location.hash = message.page;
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
    if (ui.adding) { ui.adding = false; return draw(); }
    send("close");
  }
});
document.addEventListener("dragstart", (event) => event.preventDefault());

draw();
send("ready");
