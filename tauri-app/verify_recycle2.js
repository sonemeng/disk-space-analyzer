const CDP_PORT = process.env.CDP_PORT || '9227';
const http = require('http');
let seq = 0, ws;
function cdp(method, params = {}) {
  return new Promise((resolve, reject) => {
    const id = ++seq;
    const onMsg = (data) => {
      const msg = JSON.parse(data.toString());
      if (msg.id === id) { ws.off('message', onMsg); msg.error ? reject(new Error(msg.error.message)) : resolve(msg.result); }
    };
    ws.on('message', onMsg);
    ws.send(JSON.stringify({ id, method, params }));
  });
}
function sleep(ms) { return new Promise(r => setTimeout(r, ms)); }
async function evalJs(expression) {
  const r = await cdp('Runtime.evaluate', { expression, returnByValue: true });
  if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails));
  return r.result.value;
}
(async () => {
  const pages = await new Promise((resolve, reject) => {
    http.get(`http://127.0.0.1:${CDP_PORT}/json`, res => { let data = ''; res.on('data', c => data += c); res.on('end', () => resolve(JSON.parse(data))); }).on('error', reject);
  });
  const page = pages.find(p => p.type === 'page');
  ws = new (require('ws'))(page.webSocketDebuggerUrl);
  await new Promise(r => ws.on('open', r));
  await cdp('Runtime.enable');
  await sleep(1200);
  const triggers = await evalJs(`(() => [...document.querySelectorAll('.settings-trigger')].map(b => ({ txt: b.textContent.trim().slice(0, 40), title: b.title })))()`);
  console.log('SIDEBAR_TRIGGERS:', JSON.stringify(triggers));
  const opened = await evalJs(`(() => {
    const b = [...document.querySelectorAll('.settings-trigger')].find(x => x.title.includes('回收桶'));
    if (!b) return 'no-btn';
    b.click(); return 'clicked';
  })()`);
  console.log('OPEN_RECYCLE:', opened);
  await sleep(1500);
  const modal = await evalJs(`(() => {
    const m = document.querySelector('.recycle-bin-dialog');
    if (!m) return { modal: false };
    return { modal: true, title: m.querySelector('h2')?.textContent, tip: m.querySelector('.recycle-bin-tip')?.textContent?.trim() || null, closeBtn: !!m.querySelector('.dialog-close') };
  })()`);
  console.log('RECYCLE_MODAL:', JSON.stringify(modal));
  const shot = await cdp('Page.captureScreenshot', { format: 'png' });
  require('fs').writeFileSync('C:\\Users\\ADMINI~1\\AppData\\Local\\Temp\\opencode\\recycle_ui.png', Buffer.from(shot.data, 'base64'));
  console.log('SHOT_SAVED');
  ws.close(); process.exit(0);
})().catch(e => { console.error('FAIL:', e.message); ws && ws.close(); process.exit(1); });
