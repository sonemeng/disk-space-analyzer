const http = require('http');
const WebSocket = require(require.resolve('ws', { paths: [__dirname] }));

async function main() {
  const list = await new Promise((resolve, reject) => {
    http.get('http://127.0.0.1:9222/json', res => {
      let d = '';
      res.on('data', c => d += c);
      res.on('end', () => resolve(JSON.parse(d)));
    }).on('error', reject);
  });
  console.log('PAGES', JSON.stringify(list, null, 2));
  const page = list.find(x => x.type === 'page') || list[0];
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  let id = 0;
  const pending = new Map();
  const logs = [];
  ws.on('message', raw => {
    const msg = JSON.parse(raw.toString());
    if (msg.method) logs.push('EVENT ' + msg.method + ' ' + JSON.stringify(msg.params).slice(0, 300));
    if (msg.id && pending.has(msg.id)) {
      pending.get(msg.id)(msg);
      pending.delete(msg.id);
    }
  });
  function send(method, params = {}) {
    return new Promise((resolve, reject) => {
      const myId = ++id;
      const timer = setTimeout(() => reject(new Error('timeout ' + method)), 5000);
      pending.set(myId, (msg) => { clearTimeout(timer); resolve(msg); });
      ws.send(JSON.stringify({ id: myId, method, params }));
    });
  }
  await new Promise((resolve, reject) => {
    ws.on('open', resolve);
    ws.on('error', reject);
  });
  console.log('WS open');
  console.log(JSON.stringify(await send('Runtime.enable')));
  console.log(JSON.stringify(await send('Page.enable')));
  await new Promise(r => setTimeout(r, 1000));
  const evalRes = await send('Runtime.evaluate', {
    expression: '({href: location.href, ready: document.readyState, html: document.documentElement.outerHTML.slice(0,2500), app: (document.getElementById("app")||{}).innerHTML || "NO", scripts:[...document.scripts].map(s=>s.src)})',
    returnByValue: true,
    awaitPromise: false
  });
  console.log('EVAL', JSON.stringify(evalRes, null, 2));
  const res = await send('Runtime.evaluate', {
    expression: 'JSON.stringify(performance.getEntriesByType("resource").map(r=>({name:r.name,dur:r.duration,size:r.transferSize})))',
    returnByValue: true
  });
  console.log('RES', JSON.stringify(res, null, 2));
  console.log('LOGS', logs.join('\n'));
  ws.close();
}
main().catch(e => { console.error('FAIL', e); process.exit(1); });
