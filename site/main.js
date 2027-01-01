// Shimmer RGB website. devices.json holds [brand, model, kind, ID, status] rows, the status an index
// into STATUS.
document.documentElement.classList.add("js");

const $ = (s, el = document) => el.querySelector(s);
const $$ = (s, el = document) => [...el.querySelectorAll(s)];
const REPO = "Armin-GS/shimmer-rgb";
const STATUS = ["Works", "Needs testing", "Recognized"];

// ── LED strip ─────────────────────────────────────────────────────
// As many 14 px LEDs as fit 10 px apart, the hues spread over its length.
const strip = $(".strip");
function fillStrip() {
  const style = getComputedStyle(strip);
  const room = strip.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
  const count = Math.max(2, Math.floor((room + 10) / 24));
  if (count === strip.children.length) return;
  strip.replaceChildren(...Array.from({ length: count }, (_, i) => {
    const led = document.createElement("i");
    led.style.setProperty("--i", i);
    led.style.setProperty("--h", Math.round(200 + (i * 165) / (count - 1)));
    return led;
  }));
}
new ResizeObserver(fillStrip).observe(strip);

// ── Screenshot slideshow ──────────────────────────────────────────
// The next tab opens when the open tab's bar has filled (style.css). A click stops this until the
// slideshow has had no hover or focus for 4 s.
const show = $(".tabs");
const tabs = $$('[role="tab"]');
const shot = $("#tabshot img");
function pick(tab) {
  tabs.forEach(t => t.setAttribute("aria-selected", t === tab));
  shot.style.opacity = 0;
  setTimeout(() => { shot.src = tab.dataset.img; shot.alt = tab.dataset.alt; shot.style.opacity = 1; }, 150);
}
let resume;
function idle() {
  clearTimeout(resume);
  if (!show.matches(":hover") && !show.querySelector(":focus-visible")) resume = setTimeout(() => show.classList.add("auto"), 4000);
}
for (const tab of tabs) {
  tab.addEventListener("click", () => { show.classList.remove("auto"); pick(tab); idle(); });
  tab.addEventListener("animationend", () => {
    if (show.classList.contains("auto")) pick(tabs[(tabs.indexOf(tab) + 1) % tabs.length]);
  });
  new Image().src = tab.dataset.img;
}
show.addEventListener("pointerenter", () => clearTimeout(resume));
show.addEventListener("focusin", () => clearTimeout(resume));
show.addEventListener("pointerleave", () => { if (!show.classList.contains("auto")) idle(); });
show.addEventListener("focusout", () => setTimeout(() => { if (!show.classList.contains("auto")) idle(); }));

// ── Risk levels ───────────────────────────────────────────────────
// One device row stepping through the five levels.
const LEVELS = [
  ["Maker's own software", "Shimmer RGB sends what the maker's own software sends to this device."],
  ["Established lighting app", "Shimmer RGB sends what an established lighting app sends to this device."],
  ["Another proven tool", "Shimmer RGB follows another tool known to work with this device."],
  ["Close match", "No source drives this exact device, so Shimmer RGB drives it like a close match of the same maker and command set."],
  ["Distant match", "No source drives this exact device, so Shimmer RGB drives it like a device of another maker or command set."],
];
const risk = $(".risk");
let level = 2;
function showLevel() {
  level = (level % 5) + 1;
  risk.dataset.level = level;
  $(".risk-dot", risk).textContent = level;
  $(".risk-name", risk).textContent = LEVELS[level - 1][0];
  $(".risk-text", risk).textContent = "Level " + level + ": " + LEVELS[level - 1][1];
}
if (!matchMedia("(prefers-reduced-motion: reduce)").matches) setInterval(showLevel, 2800);

// ── Reveal each section once as it scrolls into view ──────────────
const seen = new IntersectionObserver(entries => {
  for (const e of entries) if (e.isIntersecting) { e.target.classList.add("seen"); seen.unobserve(e.target); }
}, { threshold: 0.12 });
$$(".reveal").forEach(el => seen.observe(el));

// ── Latest release: version, channel and direct download links ────
fetch(`https://api.github.com/repos/${REPO}/releases?per_page=5`)
  .then(r => (r.ok ? r.json() : []))
  .then(list => {
    const rel = list.find(r => !r.draft);
    if (!rel) return;
    const version = rel.tag_name.replace(/^v/, "");
    $$("[data-version]").forEach(el => (el.textContent = version));
    $$("[data-channel]").forEach(el => (el.textContent = rel.prerelease ? "Beta" : "Stable"));
    const date = new Date(rel.published_at).toLocaleDateString(undefined, { year: "numeric", month: "long", day: "numeric" });
    $$("[data-release]").forEach(el => (el.textContent = `Version ${version}, published ${date}`));
    for (const link of $$("[data-asset]")) {
      const asset = rel.assets.find(a => a.name.endsWith(link.dataset.asset));
      if (asset) link.href = asset.browser_download_url;
    }
  })
  .catch(() => {});

// ── Device search ─────────────────────────────────────────────────
const input = $("#q");
const table = $("#list");
const more = $("#more");
const LIMIT = 100;
let rows = null;
let loading = false;

function cell(tr, text, cls) {
  const td = tr.insertCell();
  td.textContent = text;
  if (cls) td.className = cls;
  return td;
}

function head(names) {
  table.tHead.rows[0].replaceChildren(...names.map(n => Object.assign(document.createElement("th"), { textContent: n })));
}

function brands(body) {
  head(["Brand", "Models", "Works", "Needs testing", "Recognized"]);
  const by = new Map();
  for (const r of rows) {
    const c = by.get(r[0]) || [0, 0, 0];
    c[r[4]]++;
    by.set(r[0], c);
  }
  const list = [...by].sort((a, b) => b[1][0] - a[1][0] || b[1][1] - a[1][1] || a[0].localeCompare(b[0]));
  for (const [brand, c] of list) {
    const tr = body.insertRow();
    tr.className = "brand-row";
    tr.tabIndex = 0;
    tr.title = `Show every ${brand} model`;
    const pick = () => { input.value = brand; render(); input.focus(); };
    tr.addEventListener("click", pick);
    tr.addEventListener("keydown", e => { if (e.key === "Enter") pick(); });
    cell(tr, brand);
    cell(tr, c[0] + c[1] + c[2]);
    c.forEach((n, i) => cell(tr, n, "s" + i));
  }
  more.hidden = true;
}

function models(body, query) {
  head(["Model", "Kind", "ID", "Status"]);
  const terms = query.toLowerCase().split(/\s+/);
  const hits = rows.filter(r => {
    const text = (r[0] + " " + r[1] + " " + r[2] + " " + r[3]).toLowerCase();
    return terms.every(t => text.includes(t));
  }).sort((a, b) => a[4] - b[4] || a[1].localeCompare(b[1]));
  for (const r of hits.slice(0, LIMIT)) {
    const tr = body.insertRow();
    cell(tr, r[1]);
    cell(tr, r[2]);
    cell(tr, "").append(Object.assign(document.createElement("code"), { textContent: r[3] }));
    cell(tr, STATUS[r[4]], "s" + r[4]);
  }
  if (!hits.length) {
    const td = cell(body.insertRow(), "Nothing matches. Devices on WLED or Windows Dynamic Lighting work without being listed, and anything OpenRGB lights can be lit through it.", "muted");
    td.colSpan = 4;
  }
  more.hidden = hits.length <= LIMIT;
  more.textContent = `Showing ${LIMIT} of ${hits.length.toLocaleString()} models. Add a word to narrow the search.`;
}

function render() {
  if (!rows) return;
  const body = document.createElement("tbody");
  const query = input.value.trim();
  query ? models(body, query) : brands(body);
  table.tBodies[0].replaceWith(body);
}

function load() {
  if (rows || loading) return;
  loading = true;
  fetch("devices.json")
    .then(r => r.json())
    .then(data => {
      rows = data;
      const count = s => rows.filter(r => r[4] === s).length;
      const round = n => (Math.floor(n / 100) * 100).toLocaleString("en-US");
      $$("[data-driven]").forEach(el => (el.textContent = round(count(0) + count(1)) + "+"));
      $$("[data-known]").forEach(el => (el.textContent = round(rows.length)));
      render();
    })
    .catch(() => (loading = false));
}

let timer;
input.addEventListener("input", () => { clearTimeout(timer); timer = setTimeout(render, 120); });
input.addEventListener("focus", load);
new IntersectionObserver((e, o) => { if (e[0].isIntersecting) { load(); o.disconnect(); } }, { rootMargin: "600px" })
  .observe($("#devices"));
