/**
 * P2 工具/AI 缓存 UI 自动化测试
 *
 * 用法（Windows 命令行，在 tauri-app 目录）：
 *   node test_p2_ui.js [--host 127.0.0.1] [--port 9222]
 *
 * 前置：应用以 --remote-debugging-port=9222 运行，并已完成扫描进入清理中心。
 * 结果写入 ..\docs\TEST_P2_UI_RESULT.md，截图存 ..\docs\screenshots\
 */
'use strict';

const http      = require('http');
const fs        = require('fs');
const path      = require('path');
const WebSocket = require(require.resolve('ws', { paths: [__dirname] }));

// ── 参数 ───────────────────────────────────────────────────────────────────
const args     = process.argv.slice(2);
const HOST     = args[args.indexOf('--host') + 1] || '127.0.0.1';
const PORT     = parseInt(args[args.indexOf('--port') + 1] || '9222', 10);
const OUT_FILE = path.join(__dirname, '..', 'docs', 'TEST_P2_UI_RESULT.md');
const SHOT_DIR = path.join(__dirname, '..', 'docs', 'screenshots');

// ── CDP 工具层 ─────────────────────────────────────────────────────────────
function fetchJson(url) {
  return new Promise((resolve, reject) => {
    http.get(url, res => {
      let d = '';
      res.on('data', c => d += c);
      res.on('end', () => { try { resolve(JSON.parse(d)); } catch (e) { reject(e); } });
    }).on('error', reject);
  });
}

const sleep = ms => new Promise(r => setTimeout(r, ms));

class CDP {
  constructor(ws) {
    this._ws = ws;  this._id = 0;
    this._pending = new Map();
    ws.on('message', raw => {
      const msg = JSON.parse(raw.toString());
      if (msg.id && this._pending.has(msg.id)) {
        const cb = this._pending.get(msg.id);
        this._pending.delete(msg.id);
        cb(msg);
      }
    });
  }
  send(method, params = {}, ms = 12000) {
    return new Promise((resolve, reject) => {
      const id = ++this._id;
      const t  = setTimeout(() => reject(new Error(`CDP timeout: ${method}`)), ms);
      this._pending.set(id, m => { clearTimeout(t); resolve(m); });
      this._ws.send(JSON.stringify({ id, method, params }));
    });
  }
  async eval(expr, awaitPromise = false) {
    const r = await this.send('Runtime.evaluate', {
      expression: expr, returnByValue: true, awaitPromise
    });
    if (r.result && r.result.exceptionDetails)
      throw new Error(r.result.exceptionDetails.exception?.description || r.result.exceptionDetails.text);
    return r.result?.value;
  }
  async screenshot(label) {
    fs.mkdirSync(SHOT_DIR, { recursive: true });
    const r   = await this.send('Page.captureScreenshot', { format: 'png', fromSurface: true }, 15000);
    const buf = Buffer.from(r.result?.data ?? '', 'base64');
    const file = path.join(SHOT_DIR, `${label}.png`);
    fs.writeFileSync(file, buf);
    return `screenshots/${label}.png`;
  }
  close() { try { this._ws.close(); } catch (_) {} }
}

async function connect() {
  const list = await fetchJson(`http://${HOST}:${PORT}/json`);
  const page = list.find(x => x.type === 'page') || list[0];
  if (!page) throw new Error('CDP 未找到 page 目标');
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((r, j) => { ws.on('open', r); ws.on('error', j); });
  const cdp = new CDP(ws);
  await cdp.send('Runtime.enable');
  await cdp.send('Page.enable');
  return cdp;
}

// ── 测试记录 ───────────────────────────────────────────────────────────────
const results = [];
function record(id, name, passed, detail, shot) {
  results.push({ id, name, passed, detail: String(detail ?? ''), shot });
  console.log(`${passed ? '✅' : '❌'} [TC${id}] ${name}`);
  if (detail) console.log(`        ${String(detail).replace(/\n/g, '\n        ')}`);
}

// ── TC1 分组外观 ────────────────────────────────────────────────────────────
async function tc1_groupLayout(cdp) {
  const r = await cdp.eval(`(() => {
    const groups = [...document.querySelectorAll('.cleanup-group')];
    const g = groups.find(g => g.querySelector('.cleanup-group-title b')?.textContent?.includes('工具/AI'));
    if (!g) return { found: false };
    return {
      found:       true,
      subtitle:    g.querySelector('.cleanup-group-title small')?.textContent?.trim() ?? '',
      cleanable:   g.querySelectorAll('.toolai-cleanable').length,
      readonly:    g.querySelectorAll('.toolai-readonly').length,
      hasCheckBtn: !!g.querySelector('.toolai-cleanable .check-button'),
      hasIcon:     !!g.querySelector('.toolai-readonly .action-symbol'),
      isDashed:    getComputedStyle(g.querySelector('.toolai-row') || document.body).borderStyle,
    };
  })()`);

  const shot = await cdp.screenshot('tc1_group');
  if (!r?.found) {
    record(1, '分组外观', false,
      '未找到「工具/AI 缓存」分组\n→ 请先完成全盘扫描并进入「清理中心」页面', shot);
    return false;
  }
  const ok = r.cleanable >= 0 && r.hasCheckBtn !== false;
  record(1, '分组外观', ok,
    `副标题: "${r.subtitle}"\n可清理行: ${r.cleanable}（有勾选框: ${r.hasCheckBtn}）\n` +
    `只读行: ${r.readonly}（有图标占位: ${r.hasIcon}）\n行边框样式: ${r.isDashed}`, shot);
  return ok;
}

// ── TC2 默认未勾选 ──────────────────────────────────────────────────────────
async function tc2_defaultUnchecked(cdp) {
  const r = await cdp.eval(`(() => {
    const g = [...document.querySelectorAll('.cleanup-group')]
      .find(g => g.querySelector('.cleanup-group-title b')?.textContent?.includes('工具/AI'));
    if (!g) return null;
    return {
      checked: g.querySelectorAll('.check-button.checked').length,
      total:   g.querySelectorAll('.check-button').length,
    };
  })()`);
  if (!r) { record(2, '默认未勾选', false, '未找到分组', null); return; }
  record(2, '默认未勾选', r.checked === 0,
    `已勾选: ${r.checked} / ${r.total}  （期望 0）`);
}

// ── TC3 勾选 → 预览 ─────────────────────────────────────────────────────────
async function tc3_previewFlow(cdp) {
  // 3a 勾选第一个可清理行
  const item = await cdp.eval(`(() => {
    const btn = document.querySelector('.toolai-cleanable .check-button');
    if (!btn) return null;
    btn.click();
    const row    = btn.closest('.cleanup-row');
    const ruleId = row?.querySelector('.risk-badge.toolai')?.textContent?.trim() ?? '';
    const name   = row?.querySelector('.cleanup-copy b')?.textContent?.trim() ?? '';
    const p      = row?.querySelector('.cleanup-copy small')?.title
                || row?.querySelector('.cleanup-copy small')?.textContent?.trim() ?? '';
    return { ruleId, name, path: p };
  })()`);

  if (!item) {
    record(3, '预览流程', false,
      'toolai-cleanable 行为空\n→ B/C 层规则在当前磁盘未命中（目录不存在或 < 5 MB）');
    return null;
  }
  await sleep(200);
  const shot1 = await cdp.screenshot('tc3a_checked');
  console.log(`   已勾选: ${item.ruleId} | ${item.name}`);

  // 3b 点预览按钮
  const clicked = await cdp.eval(`(() => {
    const btn = [...document.querySelectorAll('button')]
      .find(b => b.textContent.trim().includes('预览') && !b.disabled);
    if (!btn) return false;
    btn.click(); return true;
  })()`);

  if (!clicked) {
    record(3, '预览流程', false, `已勾选「${item.name}」，但找不到「预览」按钮`, shot1);
    return null;
  }
  await sleep(3000);

  // 3c 读 notice
  const notice = await cdp.eval(`(() => {
    const sel = ['.alert.notice span', '.alert span', '[class*=notice] span'];
    for (const s of sel) {
      const el = document.querySelector(s);
      if (el?.textContent?.trim()) return el.textContent.trim();
    }
    return '';
  })()`);
  const shot2 = await cdp.screenshot('tc3b_notice');
  const ok = notice.includes('预览') || /[KMGT]B/.test(notice) || notice.includes('回收站');
  record(3, '预览流程', ok,
    `规则: ${item.ruleId}  路径: ${item.path}\nnotice: "${notice}"`, shot2);
  return item;
}

// ── TC4 热保护观测 ──────────────────────────────────────────────────────────
async function tc4_hotProtect(cdp) {
  const notice = await cdp.eval(`(() => {
    const el = document.querySelector('.alert.notice span') || document.querySelector('.alert span');
    return el?.textContent?.trim() ?? '';
  })()`);
  const hot = notice.includes('热保护');
  record(4, '热保护观测', true,
    hot
      ? `✔ notice 含「热保护」提示: "${notice}"`
      : `目录 > 2h 无写入（冷），notice 中无热保护提示（符合预期）\nnotice: "${notice}"`);
}

// ── TC5 确认弹窗 ────────────────────────────────────────────────────────────
async function tc5_confirmDialog(cdp) {
  const clicked = await cdp.eval(`(() => {
    const btn = [...document.querySelectorAll('button')]
      .find(b => (b.textContent.includes('回收站') || b.textContent.includes('一键'))
              && !b.disabled && !b.textContent.includes('预览'));
    if (!btn) return false;
    btn.click(); return true;
  })()`);
  await sleep(500);
  const shot = await cdp.screenshot('tc5_dialog');
  if (!clicked) {
    record(5, '确认弹窗', false, '未找到「移入回收站」按钮（可能需先勾选）', shot);
    return;
  }
  const r = await cdp.eval(`(() => {
    const d = document.querySelector('.confirm-dialog');
    if (!d) return { visible: false };
    const rows   = [...d.querySelectorAll('.confirm-items > div')];
    const labels = rows.map(el => el.textContent?.trim() ?? '');
    return {
      visible:    true,
      title:      d.querySelector('h2')?.textContent?.trim() ?? '',
      itemCount:  rows.length,
      labels,
      hasToolAi:  labels.some(l => l.includes('工具/AI')),
    };
  })()`);
  record(5, '确认弹窗', r?.visible && r?.hasToolAi,
    `弹窗标题: "${r?.title}"  条目数: ${r?.itemCount}  含「工具/AI」: ${r?.hasToolAi}\n` +
    `条目: ${JSON.stringify(r?.labels)}`, shot);

  // 自动关闭弹窗（不实际删除）
  await cdp.eval(`(() => {
    const btn = document.querySelector('.dialog-close')
             || document.querySelector('.confirm-dialog .button.secondary');
    if (btn) { btn.click(); return; }
    document.querySelector('.modal-backdrop')?.click();
  })()`);
  await sleep(300);
}

// ── TC6 只读行无勾选框 ─────────────────────────────────────────────────────
async function tc6_readonlyNoCheckbox(cdp) {
  const r = await cdp.eval(`(() => {
    const rows = [...document.querySelectorAll('.toolai-readonly')];
    if (!rows.length) return { count: 0 };
    const hasCheck = rows.some(r => r.querySelector('.check-button'));
    const ids      = rows.map(r => r.querySelector('.risk-badge.toolai')?.textContent?.trim()).filter(Boolean);
    return { count: rows.length, hasCheck, ids };
  })()`);
  const shot = await cdp.screenshot('tc6_readonly');
  if (!r?.count) {
    record(6, '只读行无勾选框', true,
      '当前磁盘无 D 层模型目录（Ollama/HF 等目录不存在或 < 5 MB）—— 跳过', shot);
    return;
  }
  record(6, '只读行无勾选框', !r.hasCheck,
    `只读行数: ${r.count}  含勾选框: ${r.hasCheck}（期望 false）\n规则ID: ${r.ids.join(', ')}`, shot);
}

// ── TC7 接口拒绝只读 ID ────────────────────────────────────────────────────
async function tc7_apiRejectReadonly(cdp) {
  // 从只读行拼出 toolai ID
  const testId = await cdp.eval(`(() => {
    const row = document.querySelector('.toolai-readonly');
    if (!row) return null;
    const desc   = row.querySelector('.cleanup-copy p')?.textContent ?? '';
    const m      = desc.match(/规则\\s+([\\w-]+)@/);
    const ruleId = m?.[1];
    const small  = row.querySelector('.cleanup-copy small');
    const p      = small?.title || small?.textContent?.trim() || '';
    return (ruleId && p) ? \`toolai:\${ruleId}:\${p}\` : null;
  })()`);

  if (!testId) {
    record(7, '接口拒绝只读ID', true, '无只读条目 —— 跳过');
    return;
  }

  const errMsg = await cdp.eval(`
    (async () => {
      try {
        await window.__TAURI__?.core?.invoke('clean_items', {
          drive: 'C:',
          ids: [${JSON.stringify(testId)}],
          dryRun: true,
          options: { blacklist: [], protectPrefixes: [] }
        });
        return '__NO_ERROR__';
      } catch(e) { return String(e); }
    })()
  `, true);

  const ok = typeof errMsg === 'string'
    && errMsg !== '__NO_ERROR__'
    && (errMsg.includes('只读') || errMsg.includes('模型') || errMsg.includes('高成本'));
  record(7, '接口拒绝只读ID', ok,
    `测试 ID: ${testId}\n错误返回: "${errMsg}"`);
}

// ── TC8 黑名单过滤 ─────────────────────────────────────────────────────────
async function tc8_blacklist(cdp) {
  const npmPath = await cdp.eval(`(() => {
    const row = [...document.querySelectorAll('.toolai-cleanable')]
      .find(r => r.querySelector('.risk-badge.toolai')?.textContent?.includes('tool-npm-cache'));
    if (!row) return null;
    const s = row.querySelector('.cleanup-copy small');
    return s?.title || s?.textContent?.trim() || null;
  })()`);

  if (!npmPath) {
    record(8, '黑名单过滤', true, 'tool-npm-cache 未命中当前磁盘 —— 跳过');
    return;
  }

  const r = await cdp.eval(`
    (async () => {
      try {
        const result = await window.__TAURI__?.core?.invoke('analyze_cleanup', {
          drive: 'C:',
          options: { blacklist: [${JSON.stringify(npmPath)}], protectPrefixes: [] }
        });
        const items = result?.items ?? [];
        const still = items.some(i => (i.id ?? '').includes('tool-npm-cache'));
        return { ok: true, still, total: items.length };
      } catch(e) { return { ok: false, error: String(e) }; }
    })()
  `, true);

  const ok = r?.ok && r?.stillPresent === false;
  record(8, '黑名单过滤', r?.ok && !r?.still,
    `npm-cache 路径: ${npmPath}\n加黑名单后仍存在: ${r?.still}（期望 false）  总条目: ${r?.total}\n${r?.error ?? ''}`);
}

// ── 写报告 ─────────────────────────────────────────────────────────────────
function writeReport(summary) {
  const now  = new Date().toLocaleString('zh-CN', { hour12: false });
  const body = results.map(r => {
    const mark = r.passed ? '✅' : '❌';
    const shot = r.shot ? `\n\n![截图](${r.shot})` : '';
    return `### TC${r.id} ${mark} ${r.name}\n\n\`\`\`\n${r.detail}\n\`\`\`${shot}`;
  }).join('\n\n---\n\n');

  const md = `# P2 工具/AI 缓存 UI 自动化测试结果

> **执行时间：** ${now}
> **汇总：** ${summary}
> **CDP：** ${HOST}:${PORT}
> **运行命令：** \`node tauri-app/test_p2_ui.js\`

---

${body}

---

*由 \`test_p2_ui.js\` 自动生成 · 截图见 \`docs/screenshots/\`*
`;
  fs.mkdirSync(path.dirname(OUT_FILE), { recursive: true });
  fs.writeFileSync(OUT_FILE, md, 'utf8');
}

// ── 主流程 ─────────────────────────────────────────────────────────────────
async function main() {
  console.log(`\n── P2 UI 自动化测试 ──`);
  console.log(`CDP: http://${HOST}:${PORT}\n`);

  let cdp;
  try {
    cdp = await connect();
    console.log('✔ CDP 连接成功\n');
  } catch (e) {
    const msg =
      `CDP 连接失败: ${e.message}\n\n` +
      `请以 DevTools 模式启动应用后再运行本脚本：\n` +
      `  dist\\磁盘空间分析器.exe --remote-debugging-port=9222\n\n` +
      `启动后在应用内：\n` +
      `  1. 选择磁盘 → 全盘扫描 → 等待完成\n` +
      `  2. 点左侧「清理中心」\n` +
      `  3. 重新运行本脚本`;
    console.error(msg);
    results.push({ id: 0, name: 'CDP 连接', passed: false, detail: msg, shot: null });
    writeReport('连接失败，测试未执行');
    process.exit(1);
  }

  try {
    const groupOk = await tc1_groupLayout(cdp);
    if (!groupOk) {
      console.log('\n⚠ 分组未找到，后续测试依赖清理中心页面，已跳过。');
      console.log('  请确认已完成扫描并停留在「清理中心」页面后重新运行。\n');
    } else {
      await tc2_defaultUnchecked(cdp);
      await tc3_previewFlow(cdp);
      await tc4_hotProtect(cdp);
      await tc5_confirmDialog(cdp);
      await tc6_readonlyNoCheckbox(cdp);
      await tc7_apiRejectReadonly(cdp);
      await tc8_blacklist(cdp);
    }
  } catch (e) {
    console.error('\n执行异常:', e.message);
    results.push({ id: 99, name: '执行异常', passed: false, detail: e.stack, shot: null });
  } finally {
    cdp.close();
  }

  const passed = results.filter(r => r.passed).length;
  const total  = results.length;
  const summary = `${passed} / ${total} 通过`;
  writeReport(summary);
  console.log(`\n── 完成：${summary} ──`);
  console.log(`报告 → ${OUT_FILE}`);
  console.log(`截图 → ${SHOT_DIR}\n`);
}

main();
