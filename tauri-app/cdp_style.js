const http = require('http');
const WebSocket = require(require.resolve('ws', { paths: [__dirname] }));
async function main() {
  const list = await new Promise((resolve, reject) => {
    http.get('http://127.0.0.1:9222/json', res => {
      let d = ''; res.on('data', c => d += c); res.on('end', () => resolve(JSON.parse(d)));
    }).on('error', reject);
  });
  const page = list[0];
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  let id = 0; const pending = new Map();
  ws.on('message', raw => {
    const msg = JSON.parse(raw.toString());
    if (msg.id && pending.has(msg.id)) { pending.get(msg.id)(msg); pending.delete(msg.id); }
  });
  function send(method, params = {}) {
    return new Promise((resolve, reject) => {
      const myId = ++id;
      const t = setTimeout(() => reject(new Error('timeout ' + method)), 8000);
      pending.set(myId, m => { clearTimeout(t); resolve(m); });
      ws.send(JSON.stringify({ id: myId, method, params }));
    });
  }
  await new Promise((r, j) => { ws.on('open', r); ws.on('error', j); });
  await send('Runtime.enable');
  const expr = `
(() => {
  const app = document.querySelector('.app-shell');
  const sidebar = document.querySelector('.sidebar');
  const main = document.querySelector('.workspace');
  const cs = (el) => el ? getComputedStyle(el) : null;
  const pick = (s) => s ? ({display:s.display, visibility:s.visibility, opacity:s.opacity, color:s.color, background:s.backgroundColor, width:s.width, height:s.height, zIndex:s.zIndex}) : null;
  return {
    body: pick(cs(document.body)),
    appShell: pick(cs(app)),
    sidebar: pick(cs(sidebar)),
    workspace: pick(cs(main)),
    appInnerLen: document.getElementById('app')?.innerHTML?.length,
    textSample: document.querySelector('h1')?.textContent,
    cssRules: document.styleSheets.length,
  };
})()
`;
  const res = await send('Runtime.evaluate', { expression: expr, returnByValue: true });
  console.log(JSON.stringify(res.result?.value || res, null, 2));
  // screenshot via CDP
  const shot = await send('Page.captureScreenshot', { format: 'png', fromSurface: true });
  const b64 = shot.result?.data;
  if (b64) {
    require('fs').writeFileSync('webview_shot.png', Buffer.from(b64, 'base64'));
    console.log('screenshot_bytes', Buffer.from(b64, 'base64').length);
  } else {
    console.log('no screenshot', JSON.stringify(shot).slice(0,500));
  }
  ws.close();
}
main().catch(e => { console.error(e); process.exit(1); });
