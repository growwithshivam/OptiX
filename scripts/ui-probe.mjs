// List what goes wrong on each page: console errors and warnings, uncaught exceptions and
// failed requests, through the Chrome DevTools Protocol (no dependencies; Node 22+).
//   node scripts/ui-probe.mjs <chrome.exe> <base-url> /,/jobs,/creators
// Exits 1 when any page has a problem, so it can be used as a check.
import { spawn } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

// A fourth argument of widths (1024,768,390) also checks each page for sideways scrolling.
const [chrome, base, routesArg, widthsArg = ""] = process.argv.slice(2);
if (!chrome || !base || !routesArg) throw new Error("usage: ui-probe.mjs <chrome> <base-url> </route,/route>");
const port = 9300 + Math.floor(Math.random() * 500);
const proc = spawn(chrome, [
  "--headless=new", "--disable-gpu", `--remote-debugging-port=${port}`,
  `--user-data-dir=${mkdtempSync(join(tmpdir(), "ui-probe-"))}`, "about:blank",
], { stdio: "ignore" });

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let total = 0;
try {
  let target;
  for (let i = 0; i < 50 && !target; i++) {
    await sleep(200);
    target = await fetch(`http://127.0.0.1:${port}/json/list`).then((r) => r.json()).then((l) => l.find((t) => t.type === "page")).catch(() => undefined);
  }
  if (!target) throw new Error("chrome did not expose a page target");
  const ws = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((r, j) => { ws.onopen = r; ws.onerror = j; });
  let id = 0;
  let found = [];
  const urls = new Map();
  const pending = new Map();
  ws.onmessage = (m) => {
    const msg = JSON.parse(m.data);
    const p = msg.params;
    if (msg.method === "Fetch.requestPaused") {
      const { requestId, request } = msg.params;
      const headers = Object.entries({ ...request.headers, authorization: `Bearer ${process.env.UI_SHOT_TOKEN}` }).map(([name, value]) => ({ name, value: String(value) }));
      ws.send(JSON.stringify({ id: ++id, method: "Fetch.continueRequest", params: { requestId, headers } }));
    }
    if (msg.method === "Runtime.consoleAPICalled" && ["error", "warning"].includes(p.type))
      found.push(`console.${p.type}: ${p.args.map((a) => a.value ?? a.description ?? "").join(" ").slice(0, 300)}`);
    if (msg.method === "Runtime.exceptionThrown")
      found.push(`exception: ${(p.exceptionDetails.exception?.description ?? p.exceptionDetails.text).slice(0, 300)}`);
    if (msg.method === "Log.entryAdded" && ["error", "warning"].includes(p.entry.level))
      found.push(`log.${p.entry.level}: ${p.entry.text.slice(0, 200)} ${(p.entry.url ?? "").replace(base, "")}`);
    if (msg.method === "Network.requestWillBeSent") urls.set(p.requestId, p.request.url);
    if (msg.method === "Network.responseReceived" && p.response.status >= 400)
      found.push(`http ${p.response.status}: ${p.response.url.replace(base, "")}`);
    if (msg.method === "Network.loadingFailed" && !p.canceled)
      found.push(`request failed (${p.errorText}): ${(urls.get(p.requestId) ?? "").replace(base, "")}`);
    if (msg.id && pending.has(msg.id)) {
      const { resolve, reject } = pending.get(msg.id);
      pending.delete(msg.id);
      msg.error ? reject(new Error(msg.error.message)) : resolve(msg.result);
    }
  };
  const send = (method, params = {}) => new Promise((resolve, reject) => {
    pending.set(++id, { resolve, reject });
    ws.send(JSON.stringify({ id, method, params }));
  });
  for (const d of ["Page", "Runtime", "Log", "Network"]) await send(`${d}.enable`);
  if (process.env.UI_SHOT_TOKEN) await send("Fetch.enable", { patterns: [{ urlPattern: `${base}/*` }] }); // the token goes to our own server only
  for (const route of routesArg.split(",")) {
    found = [];
    await send("Page.navigate", { url: base + route });
    await sleep(4500);
    for (const w of widthsArg.split(",").filter(Boolean).map(Number)) {
      await send("Emulation.setDeviceMetricsOverride", { width: w, height: 900, deviceScaleFactor: 1, mobile: w <= 430 });
      await sleep(400);
      const { result } = await send("Runtime.evaluate", { expression: "document.documentElement.scrollWidth - document.documentElement.clientWidth" });
      if (result.value > 1) {
        // Name the innermost element that sticks out, so the fix is not a guess.
        const who = await send("Runtime.evaluate", {
          expression: `(() => { const out = [...document.querySelectorAll("body *")].filter((e) => e.getBoundingClientRect().right > document.documentElement.clientWidth + 1);
            const e = out.filter((x) => !out.some((y) => y !== x && x.contains(y)))[0];
            return e ? e.tagName.toLowerCase() + "." + String(e.className).slice(0, 80) + " '" + e.textContent.trim().slice(0, 40) + "'" : "?"; })()`,
        });
        found.push(`scrolls sideways by ${result.value}px at ${w}px wide: ${who.result.value}`);
      }
    }
    if (widthsArg) await send("Emulation.clearDeviceMetricsOverride");
    const unique = [...new Set(found)];
    total += unique.length;
    console.log(`${route}: ${unique.length ? `${unique.length} problem(s)` : "clean"}`);
    for (const f of unique) console.log(`    ${f}`);
  }
  console.log(`total problems: ${total}`);
  ws.close();
} finally {
  proc.kill();
}
process.exit(total ? 1 : 0);
