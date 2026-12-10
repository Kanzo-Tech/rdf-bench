// node run.mjs '{"workers":4,"budget_mb":512,"p":{"n":8000000,"m":40000000,"vertex_chunk":1048576,"edge_chunk":1048576}}'
import { createRequire } from "node:module"; const { chromium } = createRequire(import.meta.url)("playwright");
import { readFileSync } from "node:fs";
const browser = await chromium.launchPersistentContext(process.env.PROFILE ?? "./profile"); const page = await browser.newPage();
page.on("console", (m) => console.error(m.text())); page.on("pageerror", (e) => console.error("pageerror", e));
page.setDefaultTimeout(0);
await page.goto("http://127.0.0.1:8081/index.html");
const src = readFileSync(new URL(process.env.PLAN ?? "./e17.js", import.meta.url), "utf8");
const out = await page.evaluate(`(async () => { const ARGS = ${process.argv[2]}; ${src} })()`);
console.log(JSON.stringify(out));
await browser.close();
