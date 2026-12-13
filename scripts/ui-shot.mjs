// Capture one URL at exact viewport widths through the Chrome DevTools Protocol
// (no dependencies; Node 22+ has fetch and WebSocket). Chrome windows can't go below
// ~500px, so the viewport is emulated instead of sized.
//   node scripts/ui-shot.mjs <chrome.exe> <url> <out-prefix> 1440,1024,768,390
import { spawn } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const [chrome, url, prefix, widthsArg = "1440"] = process.argv.slice(2);
if (!chrome || !url || !prefix) throw new Error("usage: ui-shot.mjs <chrome> <url> <out-prefix> <widths>");
const port = 9300 + Math.floor(Math.random() * 500);
const proc = spawn(chrome, [
  "--headless=new", "--disable-gpu", "--hide-scrollbars", `--remote-debugging-port=${port}`,
  `--user-data-dir=${mkdtempSync(join(tmpdir(), "ui-shot-"))}`, "about:blank",
], { stdio: "ignore" });

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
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
  const pending = new Map();
  ws.onmessage = (m) => {
    const msg = JSON.parse(m.data);
    if (msg.method === "Fetch.requestPaused") {
      const { requestId, request } = msg.params;
      const headers = Object.entries({ ...request.headers, authorization: `Bearer ${process.env.UI_SHOT_TOKEN}` }).map(([name, value]) => ({ name, value: String(value) }));
      ws.send(JSON.stringify({ id: ++id, method: "Fetch.continueRequest", params: { requestId, headers } }));
    }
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
  await send("Page.enable");
  // UI_SHOT_DARK=1 captures the dark theme: the app reads its theme from this stored preference.
  if (process.env.UI_SHOT_DARK)
    await send("Page.addScriptToEvaluateOnNewDocument", {
      source: `localStorage.setItem("optix.ui", JSON.stringify({ state: { railCollapsed: false, theme: "dark" }, version: 0 }))`,
    });
  // UI_SHOT_TOKEN=<dev token> signs the page in, so screens show real data.
  if (process.env.UI_SHOT_TOKEN)
    await send("Fetch.enable", { patterns: [{ urlPattern: `${new URL(url).origin}/*` }] }); // the token goes to our own server only
  for (const w of widthsArg.split(",").map(Number)) {
    const h = w <= 430 ? 844 : 900;
    await send("Emulation.setDeviceMetricsOverride", { width: w, height: h, deviceScaleFactor: 1, mobile: w <= 430 });
    await send("Page.navigate", { url });
    // Let the SPA fetch its data; then wait until the network is quiet-ish.
    await sleep(3500);
    // UI_SHOT_FULL=1 captures the whole page height, not just the viewport.
    const { data } = await send("Page.captureScreenshot", { format: "png", captureBeyondViewport: !!process.env.UI_SHOT_FULL });
    const file = `${prefix}-${w}.png`;
    writeFileSync(file, Buffer.from(data, "base64"));
    console.log(`shot ${file}`);
  }
  ws.close();
} finally {
  proc.kill();
}
