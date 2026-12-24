// Looks at the viewer in a headless Chrome with a throwaway profile and saves pictures. No window opens anywhere.
//   N54TUNE_HOME=<trial store> node tools/server_look.mjs <n54tune> <out folder> <step> ...
// A step is a page (`p/car/r/1`), or `do:<JavaScript>` run in the page, or `post:<path>:<json>` sent as the page would.
// `shot:<name>:<CSS selector>` saves one part of the page at double size, light and dark.
// Each page is taken at 1280 and 390 px, light and dark; ONE=1 takes 1280 light only, PHONE=1 loads and takes it at 390 only. Errors in the page are printed.
import { spawn } from 'node:child_process';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const [program, out, ...steps] = process.argv.slice(2);
if (!process.env.N54TUNE_HOME) { console.error('set N54TUNE_HOME to a trial store'); process.exit(1); }
mkdirSync(out, { recursive: true });
const tmp = mkdtempSync(join(tmpdir(), 'n54look-')), sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const wait = async (f, what) => { for (let i = 0; i < 200; i++) { const x = f(); if (x) return x; await sleep(50); } throw new Error('no ' + what); };
// the viewer hands its address to the browser only: a stand-in for xdg-open catches it
writeFileSync(join(tmp, 'xdg-open'), `#!/bin/sh\necho "$1" > "${tmp}/address"\n`); chmodSync(join(tmp, 'xdg-open'), 0o700);
const env = { ...process.env, PATH: `${tmp}:${process.env.PATH}` }; delete env.N54TUNE_NO_BROWSER;
const view = spawn(program, ['view'], { env, stdio: ['ignore', 'ignore', 'inherit'] });
const chrome = spawn('google-chrome', ['--headless=new', '--remote-debugging-port=0', `--user-data-dir=${tmp}/profile`, '--no-first-run', '--hide-scrollbars', 'about:blank'], { stdio: 'ignore' });
let code = 0;
try {
  const read = (f) => existsSync(f) && readFileSync(f, 'utf8').trim();
  const address = await wait(() => read(join(tmp, 'address')), 'viewer');
  const port = (await wait(() => read(join(tmp, 'profile/DevToolsActivePort')), 'Chrome')).split('\n')[0];
  const tab = (await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()).find((t) => t.type === 'page');
  const ws = new WebSocket(tab.webSocketDebuggerUrl); await new Promise((r) => ws.addEventListener('open', r));
  let id = 0; const open = new Map();
  ws.addEventListener('message', (e) => {
    const m = JSON.parse(e.data);
    if (m.id) { open.get(m.id)(m); open.delete(m.id); } else if (m.method === 'Runtime.exceptionThrown') { code = 1; console.log('PAGE ERROR', m.params.exceptionDetails.exception?.description || m.params.exceptionDetails.text); }
    else if (m.method === 'Log.entryAdded' && m.params.entry.level === 'error') { code = 1; console.log('PAGE LOG', m.params.entry.text, m.params.entry.url || ''); }
  });
  const cdp = (method, params = {}) => new Promise((r) => { open.set(++id, r); ws.send(JSON.stringify({ id, method, params })); });
  const run = async (js) => { const r = await cdp('Runtime.evaluate', { expression: js, awaitPromise: true, returnByValue: true, replMode: true }); if (r.result.exceptionDetails) { code = 1; console.log('STEP FAILED', r.result.exceptionDetails.exception?.description); } return r.result.result?.value; };
  await cdp('Page.enable'); await cdp('Runtime.enable'); await cdp('Log.enable');
  const size = (w, dark) => Promise.all([cdp('Emulation.setDeviceMetricsOverride', { width: w, height: w < 500 ? 844 : 900, deviceScaleFactor: 1, mobile: w < 500 }), cdp('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: dark ? 'dark' : 'light' }] })]);
  await size(process.env.PHONE ? 390 : 1280, false); await cdp('Page.navigate', { url: address }); await sleep(1200);
  let n = 0;
  for (const step of steps) {
    if (step.startsWith('do:')) { console.log(step.slice(0, 60), '->', JSON.stringify(await run(step.slice(3)))); await sleep(600); }
    else if (step.startsWith('post:')) { const [, path, body] = /^post:([^:]*):(.*)$/s.exec(step); console.log(path, '->', String(await run(`await api(${JSON.stringify(path)}, ${body}).then((x) => JSON.stringify(x), (e) => 'REFUSED ' + e.message)`)).slice(0, 300)); continue; }
    else if (step.startsWith('shot:')) {
      const [, name, selector] = /^shot:([^:]*):(.*)$/s.exec(step);
      for (const dark of [false, true]) {
        await size(1280, dark); await cdp('Emulation.setDeviceMetricsOverride', { width: 1280, height: 3000, deviceScaleFactor: 2, mobile: false }); await sleep(500);
        const r = await run(`(() => { const r = document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect(); return { x: r.x + scrollX, y: r.y + scrollY, width: r.width, height: r.height }; })()`);
        const shot = await cdp('Page.captureScreenshot', { format: 'png', clip: { ...r, scale: 1 }, captureBeyondViewport: true });
        writeFileSync(join(out, `${name}-${dark ? 'dark' : 'light'}.png`), Buffer.from(shot.result.data, 'base64'));
      }
      await size(1280, false); continue;
    }
    else { await run(`location.hash = ${JSON.stringify('#/' + step)}; route()`); await sleep(1500); }
    n++;
    for (const [w, dark] of process.env.PHONE ? [[390, false]] : process.env.ONE ? [[1280, false]] : [[1280, false], [390, false], [1280, true], [390, true]]) {
      await size(w, dark); await sleep(350);
      const wide = await run('document.documentElement.scrollWidth - innerWidth'); if (wide > 0) { code = 1; console.log(`step ${n} at ${w}: the page is ${wide} px too wide`); }
      const tall = await run('document.documentElement.scrollHeight');
      await cdp('Emulation.setDeviceMetricsOverride', { width: w, height: Math.min(tall, 5000), deviceScaleFactor: 1, mobile: w < 500 }); await sleep(250);
      const shot = await cdp('Page.captureScreenshot', { format: 'png' });
      writeFileSync(join(out, `${n}-${w}-${dark ? 'dark' : 'light'}.png`), Buffer.from(shot.result.data, 'base64'));
    }
    await size(process.env.PHONE ? 390 : 1280, false);
  }
  ws.close();
} catch (e) { code = 1; console.error(e.message); } finally {
  view.kill(); chrome.kill(); await sleep(500); rmSync(tmp, { recursive: true, force: true, maxRetries: 5 });
}
process.exit(code);
