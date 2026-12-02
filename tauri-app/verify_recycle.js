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

async function evalJs(expression, awaitPromise = false) {
  const r = await cdp('Runtime.evaluate', { expression, returnByValue: true, awaitPromise });
  if (r.exceptionDetails) throw new Error(r.exceptionDetails.text + ' :: ' + JSON.stringify(r.exceptionDetails.exception));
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
  if (!page) throw new Error('no page');
  ws = new (require('ws'))(page.webSocketDebuggerUrl);
  await new Promise(r => ws.on('open', r));
  await cdp('Page.enable');
  await cdp('Runtime.enable');
  await sleep(1500);

  // 1. 确认页面加载 & 侧边导航
  const title = await evalJs('document.querySelector("h1") ? document.querySelector("h1").textContent : document.title');
  console.log('TITLE:', title);

  // 2. 点击"清理中心"
  const clickedCleanup = await evalJs(`(() => {
    const btns = [...document.querySelectorAll('.main-nav button')];
    const b = btns.find(x => x.textContent.includes('清理中心'));
    if (!b) return false;
    b.click();
    return true;
  })()`);
  console.log('CLICKED_CLEANUP:', clickedCleanup);
  await sleep(2500);

  // 3. 检查"回收站"按钮与"清理记录"
  const hasRecycleBtn = await evalJs(`(() => {
    const btns = [...document.querySelectorAll('.cleanup-actions button')];
    const recycle = btns.find(x => x.textContent.includes('回收站'));
    const history = btns.find(x => x.textContent.includes('清理记录'));
    return { recycle: !!recycle, history: !!history, labels: btns.map(b => b.textContent.trim().slice(0, 30)) };
  })()`);
  console.log('CLEANUP_ACTIONS:', JSON.stringify(hasRecycleBtn));
  await sleep(300);

  // 4. 打开回收站 modal
  const opened = await evalJs(`(() => {
    const btns = [...document.querySelectorAll('.cleanup-actions button')];
    const b = btns.find(x => x.textContent.includes('回收站'));
    if (!b) return 'no-btn';
    b.click();
    return 'clicked';
  })()`);
  await sleep(1500);
  const modalState = await evalJs(`(() => {
    const m = document.querySelector('.recycle-bin-dialog');
    const g = document.querySelector('.recycle-bin-group');
    return {
      modal: !!m,
      title: m ? m.querySelector('h2')?.textContent : null,
      entries: document.querySelectorAll('.recycle-bin-group').length,
      tip: document.querySelector('.recycle-bin-tip')?.textContent?.trim() || null,
      emptyMsg: m ? m.textContent.includes('回收站为空') : null,
    };
  })()`);
  console.log('RECYCLE_MODAL:', JSON.stringify(modalState));
  await sleep(500);

  // 5. 关闭 modal，打开"清理记录"
  await evalJs(`(() => {
    const m = document.querySelector('.recycle-bin-dialog');
    if (m) m.querySelector('.dialog-close')?.click();
    return true;
  })()`);
  await sleep(600);
  const historyState = await evalJs(`(() => {
    const btns = [...document.querySelectorAll('.cleanup-actions button')];
    const b = btns.find(x => x.textContent.includes('清理记录'));
    if (!b) return 'no-btn';
    b.click();
    return 'clicked';
  })()`);
  await sleep(1500);
  const historyModal = await evalJs(`(() => {
    const m = document.querySelector('.cleanup-history-dialog');
    return {
      modal: !!m,
      title: m ? m.querySelector('h2')?.textContent : null,
      tip: m ? m.querySelector('.recycle-bin-tip')?.textContent?.trim() || null : null,
    };
  })()`);
  console.log('HISTORY_MODAL:', JSON.stringify(historyModal));

  // 截图
  const shot = await cdp('Page.captureScreenshot', { format: 'png' });
  const fs = require('fs');
  fs.writeFileSync('C:\\Users\\ADMINI~1\\AppData\\Local\\Temp\\opencode\\recycle_ui.png', Buffer.from(shot.data, 'base64'));
  console.log('SCREENSHOT_SAVED');
  ws.close();
  process.exit(0);
})().catch(e => { console.error('FAIL:', e.message); try { ws && ws.close(); } catch {} process.exit(1); });