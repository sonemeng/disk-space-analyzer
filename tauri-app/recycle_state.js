const CDP_PORT = process.env.CDP_PORT || '9227';
const http = require('http');
let seq = 0;
let ws;

function cdp(method, params = {}) {
  return new Promise((resolve, reject) => {
    const id = ++seq;
    const onMsg = (data) => {
      const msg = JSON.parse(data.toString());
      if (msg.id === id) {
        ws.off('message', onMsg);
        if (msg.error) reject(new Error(msg.error.message));
        else resolve(msg.result);
      }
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
    http.get(`http://127.0.0.1:${CDP_PORT}/json`, res => {
      let data = '';
      res.on('data', c => data += c);
      res.on('end', () => resolve(JSON.parse(data)));
    }).on('error', reject);
  });
  const page = pages.find(p => p.type === 'page');
  ws = new (require('ws'))(page.webSocketDebuggerUrl);
  await new Promise(r => ws.on('open', r));
  await cdp('Runtime.enable');
  await sleep(1000);

  const state = await evalJs(`(() => {
    const header = document.querySelector('header.topbar h1')?.textContent || '?';
    const mainText = document.querySelector('.workspace')?.innerText?.slice(0, 400) || 'none';
    const hasH2 = [...document.querySelectorAll('h2')].map(h => h.textContent.trim()).slice(0, 5);
    return { header, mainText, h2: hasH2 };
  })()`);
  console.log('STATE:', JSON.stringify(state, null, 1));
  // 页面内是否有清理中心入口
  const nav = await evalJs(`(() => {
    const pageField = window.__vue_app__ ? 'vue-debug-present' : 'no-vue-mark';
    return { pageField };
  })()`);
  console.log('NAV:', JSON.stringify(nav));
  const shot = await cdp('Page.captureScreenshot', { format: 'png' });
  require('fs').writeFileSync('C:\\Users\\ADMINI~1\\AppData\\Local\\Temp\\opencode\\recycle_state.png', Buffer.from(shot.data, 'base64'));
  console.log('SHOT_SAVED');
  ws.close();
  process.exit(0);
})().catch(e => { console.error('FAIL:', e.message); ws && ws.close(); process.exit(1); });