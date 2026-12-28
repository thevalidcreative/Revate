// Opens every page of the built site, or of a live one, and reports what is broken.
//
//   node scripts/check.mjs [address]    default: http://localhost:4321
//
// Needs Playwright with Chromium.
import { createRequire } from "node:module";

const { chromium } = createRequire(import.meta.url)("playwright");
const site = (process.argv[2] ?? "http://localhost:4321").replace(/\/$/, "");
const home = "https://revate.thevalidcreative.com";
const problems = new Set();
const get = async (url) => {
  const answer = await fetch(url);
  return { ok: answer.ok, status: answer.status, text: await answer.text() };
};

const map = (await get(`${site}/sitemap-0.xml`)).text;
const paths = [...map.matchAll(/<loc>(.*?)<\/loc>/g)].map((m) => new URL(m[1]).pathname);
if (paths.length < 40) problems.add(`only ${paths.length} pages in the sitemap`);

const browser = await chromium.launch();
const ids = new Map();
const links = [];
const outside = new Set();
const widths = [1440, 820, 375];

async function visit(path) {
  const page = await browser.newPage({ viewport: { width: widths[0], height: 900 } });
  page.on("pageerror", (e) => problems.add(`${path}: ${e.message}`));
  page.on("console", (m) => m.type() === "error" && problems.add(`${path}: ${m.text()}`));
  page.on("response", (r) => r.status() >= 400 && problems.add(`${path}: ${r.status()} ${r.url()}`));
  await page.goto(site + path, { waitUntil: "load" });
  const found = await page.evaluate(async () => {
    for (const img of document.images) img.loading = "eager";
    await Promise.all([...document.images].map((i) => i.decode().catch(() => {})));
    return {
      ids: [...document.querySelectorAll("[id]")].map((e) => e.id),
      links: [...document.querySelectorAll("a[href]")].map((a) => a.href),
      broken: [...document.images].filter((i) => !i.naturalWidth).map((i) => i.src),
      noAlt: [...document.images].filter((i) => !i.hasAttribute("alt")).map((i) => i.src),
      titles: document.querySelectorAll("h1").length,
      description: document.querySelector("meta[name=description]")?.content ?? "",
    };
  });
  ids.set(path, new Set(found.ids));
  for (const url of found.links) links.push([path, url]);
  for (const src of found.broken) problems.add(`${path}: picture does not load ${src}`);
  for (const src of found.noAlt) problems.add(`${path}: picture without alt text ${src}`);
  if (found.titles !== 1) problems.add(`${path}: ${found.titles} main headings`);
  if (found.description.length < 30) problems.add(`${path}: no description`);
  for (const width of widths) {
    await page.setViewportSize({ width, height: 900 });
    const extra = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
    if (extra > 0) problems.add(`${path}: ${extra}px too wide at ${width}px`);
  }
  await page.close();
}
const queue = [...paths];
await Promise.all(Array.from({ length: 6 }, async () => {
  while (queue.length) await visit(queue.shift());
}));

for (const [from, link] of links) {
  const url = new URL(link);
  if (!/^https?:/.test(url.protocol)) continue;
  if (url.origin !== site && url.origin !== home) {
    outside.add(link);
    continue;
  }
  const target = ids.get(url.pathname);
  if (!target) {
    if (!/\.\w+$/.test(url.pathname)) problems.add(`${from}: links to missing page ${url.pathname}`);
  } else if (url.hash && url.hash !== "#_top" && !target.has(decodeURIComponent(url.hash.slice(1)))) {
    problems.add(`${from}: links to missing heading ${url.pathname}${url.hash}`);
  }
}

// Search has to find articles, and an unknown address must say so.
const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
await page.goto(site);
for (const [words, wanted] of [["wayland clicks", "/record/wayland/"], ["damaged", "/start/macos/"], ["gif", "/export/"], ["password", "/automate/hide-private-details/"]]) {
  await page.keyboard.press("Control+k");
  await page.locator(".pagefind-ui__search-input").fill(words);
  await page.locator(".pagefind-ui__result-link").first().waitFor({ timeout: 10_000 }).catch(() => {});
  await page.waitForTimeout(600);
  const hits = await page.locator(".pagefind-ui__result-link").evaluateAll((all) => all.map((a) => a.getAttribute("href")));
  if (!hits.some((h) => h.includes(wanted))) problems.add(`search for "${words}" does not find ${wanted}`);
  await page.keyboard.press("Escape");
}
const missing = await get(`${site}/there-is-no-such-page/`);
if (missing.status !== 404 || !missing.text.includes("This page does not exist")) problems.add(`unknown pages answer ${missing.status}`);
await browser.close();

console.log(`${paths.length} pages, ${links.length} links, ${outside.size} addresses elsewhere`);
console.log([...outside].sort().join("\n"));
console.log(problems.size ? `\n${problems.size} problems:\n${[...problems].join("\n")}` : "\nNo problems found.");
process.exit(problems.size ? 1 : 0);
