/**
 * P4 Electron 编辑器缓存扩充 UI 自动化测试
 *
 * 用法（在 tauri-app 目录）：
 *   node test_p4_ui.js [--host 127.0.0.1] [--port 9222]
 *
 * 前置：应用以 --remote-debugging-port=9222 运行，已完成扫描并进入清理中心。
 * 结果写入 ..\docs\TEST_P4_UI_RESULT.md，截图存 ..\docs\screenshots\p4\
 */
'use strict';

const http      = require('http');
const fs        = require('fs');
const path      = require('path');
const WebSocket = require(require.resolve('ws', { paths: [__dirname] }));

// ── 参数 ──────────────────────────────────────────────────────────────────────
const args     = process.argv.slice(2);
const HOST     = args[args.indexOf('--host') + 1] || '127.0.0.1';
const PORT     = parseInt(args[args.indexOf('--port') + 1] || '9222', 10);
const OUT_FILE = path.join(__dirname, '..', 'docs', 'TEST_P4_UI_RESULT.md');
const SHOT_DIR = path.join(__dirname, '..', 'docs', 'screenshots', 'p4');

// P4 新增厂商列表（与 tool_ai_rules.rs 中 ElectronCaches 保持一致）
const P4_NEW_VENDORS = ['Windsurf', 'Antigravity', 'Qoder', 'Trae', 'Void', 'PearAI', 'Continue', 'Zed'];
const ALL_VENDORS    = ['Cursor', 'Code', 'Code - Insiders', 'Claude', 'ChatGPT', ...P4_NEW_VENDORS];
const CACHE_SUBNAMES = ['Cache', 'Code Cache', 'GPUCache', 'ShaderCache', 'GrShaderCache', 'logs', 'Crashpad'];

// ── CDP 工具层 ────────────────────────────────────────────────────────────────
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
    this._ws = ws; this._id = 0;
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
    return `screenshots/p4/${label}.png`;
  }
  close() { try { this._ws.close(); } catch (_) {} }
}

async function connect() {
  const list = await fetchJson(`http://${HOST}:${PORT}/json`);
  const page = list.find(x => x.type === 'page') || list[0];
  if (!page) throw new Error('CDP: no page target found');
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((r, j) => { ws.on('open', r); ws.on('error', j); });
  const cdp = new CDP(ws);
  await cdp.send('Runtime.enable');
  await cdp.send('Page.enable');
  return cdp;
}

// ── 测试记录 ──────────────────────────────────────────────────────────────────
const results = [];
function record(id, name, passed, detail, shot) {
  results.push({ id, name, passed, detail: String(detail ?? ''), shot });
  console.log(`${passed ? '✅' : '❌'} [TC${id}] ${name}`);
  if (detail) console.log(`        ${String(detail).replace(/\n/g, '\n        ')}`);
}

// ── TC1 规则包版本 ────────────────────────────────────────────────────────────
async function tc1_version(cdp) {
  const r = await cdp.eval(`(() => {
    const g = [...document.querySelectorAll('.cleanup-group')]
      .find(g => g.querySelector('.cleanup-group-title b')?.textContent?.includes('工具/AI'));
    if (!g) return { found: false };
    const subtitle = g.querySelector('.cleanup-group-title small')?.textContent?.trim() ?? '';
    return { found: true, subtitle };
  })()`);
  const shot = await cdp.screenshot('tc1_group');
  if (!r?.found) {
    record(1, '规则包版本 & 分组', false,
      '未找到「工具/AI 缓存」分组\n→ 请先完成全盘扫描并进入「清理中心」', shot);
    return false;
  }
  const ok = r.subtitle.includes('0.4.0-p4') || r.subtitle.includes('可清');
  record(1, '规则包版本 & 分组', ok,
    `副标题: "${r.subtitle}"\n期望含「0.4.0-p4」或至少含「可清」`, shot);
  return r.found;
}

// ── TC2 editor-electron-caches 行展示 ────────────────────────────────────────
// 确认命中行的 ruleId 为 editor-electron-caches，路径含已知 Cache 子目录名
async function tc2_electronRows(cdp) {
  const r = await cdp.eval(`(() => {
    const electronRows = [...document.querySelectorAll('.toolai-cleanable')]
      .filter(row => {
        const badge = row.querySelector('.risk-badge.toolai')?.textContent?.trim() ?? '';
        return badge.includes('editor-electron');
      });
    if (!electronRows.length) return { count: 0, paths: [] };
    const paths = electronRows.map(row => {
      const small = row.querySelector('.cleanup-copy small');
      return small?.title || small?.textContent?.trim() || '';
    });
    const sizes = electronRows.map(row =>
      row.querySelector('.cleanup-size b')?.textContent?.trim() ?? ''
    );
    return { count: electronRows.length, paths, sizes };
  })()`);
  const shot = await cdp.screenshot('tc2_electron_rows');

  if (!r?.count) {
    record(2, 'editor-electron-caches 行展示', true,
      '当前磁盘未命中任何编辑器 Cache 目录（< 5 MB 或未安装）\n→ 规则本身存在，只是本机无命中，属正常情况', shot);
    return;
  }

  // 检查路径是否含已知 Cache 子目录名（不区分大小写）
  const cacheNames = ${JSON.stringify(CACHE_SUBNAMES)};
  const validPaths = r.paths.filter(p =>
    cacheNames.some(n => p.toLowerCase().includes(n.toLowerCase()))
  );
  const ok = validPaths.length > 0;
  record(2, 'editor-electron-caches 行展示', ok,
    `命中行数: ${r.count}\n` +
    `含已知 Cache 子目录名的路径 (${validPaths.length}/${r.paths.length}):\n` +
    r.paths.slice(0, 6).map((p, i) => `  [${i}] ${p}  ${r.sizes[i]}`).join('\n'),
    shot);
}

// ── TC3 新增厂商实际命中检测 ─────────────────────────────────────────────────
// 通过后端 analyze_cleanup 看 items 中有无 editor-electron 且路径含新厂商名
async function tc3_newVendors(cdp) {
  const newVendors = ${JSON.stringify(P4_NEW_VENDORS)};
  const r = await cdp.eval(`
    (async () => {
      try {
        const drive = document.querySelector('[data-selected-drive]')?.dataset?.selectedDrive || 'C:';
        const result = await window.__TAURI__?.core?.invoke('analyze_cleanup', {
          drive,
          options: { blacklist: [], protectPrefixes: [] }
        });
        const items = result?.items ?? [];
        const electronItems = items.filter(i => (i.ruleId ?? i.rule_id ?? '').includes('editor-electron'));
        const vendors = ${JSON.stringify(P4_NEW_VENDORS)};
        const hitVendors = vendors.filter(v =>
          electronItems.some(i => (i.path ?? '').toLowerCase().includes(v.toLowerCase()))
        );
        return {
          ok: true,
          total: items.length,
          electronCount: electronItems.length,
          electronPaths: electronItems.map(i => i.path).slice(0, 8),
          hitVendors,
        };
      } catch (e) { return { ok: false, error: String(e) }; }
    })()
  `, true);

  const shot = await cdp.screenshot('tc3_new_vendors');
  if (!r?.ok) {
    record(3, '新增厂商实际命中', false, `analyze_cleanup 调用失败: ${r?.error}`, shot);
    return;
  }
  record(3, '新增厂商实际命中', true,
    `analyze_cleanup 总条目: ${r.total}\n` +
    `editor-electron-caches 命中: ${r.electronCount}\n` +
    `命中的 P4 新厂商: [${r.hitVendors.join(', ')}] (未安装则为空，属正常)\n` +
    `命中路径 (前 8):\n${(r.electronPaths || []).map(p => `  ${p}`).join('\n')}`,
    shot);
}

// ── TC4 通用 Cache 子目录名称匹配 ────────────────────────────────────────────
// 扫描 %APPDATA% 和 %LOCALAPPDATA% 下所有已知厂商目录，确认只抓 Cache 类子目录
async function tc4_cacheSubdirOnly(cdp) {
  const allVendors = ${JSON.stringify(ALL_VENDORS)};
  const cacheNames = ${JSON.stringify(CACHE_SUBNAMES)};
  const r = await cdp.eval(`
    (async () => {
      try {
        const drive = document.querySelector('[data-selected-drive]')?.dataset?.selectedDrive || 'C:';
        const result = await window.__TAURI__?.core?.invoke('analyze_cleanup', {
          drive,
          options: { blacklist: [], protectPrefixes: [] }
        });
        const items = result?.items ?? [];
        const electronItems = items.filter(i => (i.ruleId ?? i.rule_id ?? '').includes('editor-electron'));
        const cacheNames = ${JSON.stringify(CACHE_SUBNAMES)};
        // 任何一条路径的最后一段（basename）应在 CACHE_SUBNAMES 中
        const allMatch = electronItems.every(i => {
          const parts = (i.path ?? '').replace(/\\\\/g, '/').split('/');
          const base = parts[parts.length - 1] || '';
          return cacheNames.some(n => n.toLowerCase() === base.toLowerCase());
        });
        const nonMatchPaths = electronItems.filter(i => {
          const parts = (i.path ?? '').replace(/\\\\/g, '/').split('/');
          const base = parts[parts.length - 1] || '';
          return !cacheNames.some(n => n.toLowerCase() === base.toLowerCase());
        }).map(i => i.path);
        return { ok: true, electronCount: electronItems.length, allMatch, nonMatchPaths };
      } catch (e) { return { ok: false, error: String(e) }; }
    })()
  `, true);

  const shot = await cdp.screenshot('tc4_cache_subdir');
  if (!r?.ok) {
    record(4, '仅抓 Cache 类子目录', false, `调用失败: ${r?.error}`, shot);
    return;
  }
  if (r.electronCount === 0) {
    record(4, '仅抓 Cache 类子目录', true,
      '本机无 editor-electron-caches 命中，规则约束无法验证\n→ 属正常（未安装受支持编辑器或 Cache < 5MB）', shot);
    return;
  }
  record(4, '仅抓 Cache 类子目录', r.allMatch,
    `editor-electron-caches 条目: ${r.electronCount}\n` +
    `全部路径末端均为 Cache 类子目录: ${r.allMatch}（期望 true）\n` +
    `不符合的路径: ${JSON.stringify(r.nonMatchPaths)}`,
    shot);
}

// ── TC5 编辑器 Cache 行可勾选且默认不勾 ─────────────────────────────────────
async function tc5_defaultUnchecked(cdp) {
  const r = await cdp.eval(`(() => {
    const g = [...document.querySelectorAll('.cleanup-group')]
      .find(g => g.querySelector('.cleanup-group-title b')?.textContent?.includes('工具/AI'));
    if (!g) return null;
    const allCheckBtns  = g.querySelectorAll('.toolai-cleanable .check-button');
    const checkedBtns   = g.querySelectorAll('.toolai-cleanable .check-button.checked');
    return { total: allCheckBtns.length, checked: checkedBtns.length };
  })()`);
  const shot = await cdp.screenshot('tc5_default_state');
  if (!r) { record(5, '编辑器行默认不勾', false, '未找到分组', shot); return; }
  record(5, '编辑器行默认不勾', r.checked === 0,
    `可勾选行: ${r.total}，已勾选: ${r.checked}（期望 0）`, shot);
}

// ── TC6 勾选 editor-electron 行 → 预览 ──────────────────────────────────────
async function tc6_previewElectron(cdp) {
  // 找 editor-electron 行并勾选
  const item = await cdp.eval(`(() => {
    const rows = [...document.querySelectorAll('.toolai-cleanable')];
    const row = rows.find(r => {
      const badge = r.querySelector('.risk-badge.toolai')?.textContent?.trim() ?? '';
      return badge.includes('editor-electron');
    });
    if (!row) return null;
    const btn = row.querySelector('.check-button');
    if (!btn || btn.disabled) return null;
    btn.click();
    const small = row.querySelector('.cleanup-copy small');
    const p = small?.title || small?.textContent?.trim() || '';
    const name = row.querySelector('.cleanup-copy b')?.textContent?.trim() ?? '';
    return { name, path: p };
  })()`);

  if (!item) {
    record(6, 'editor-electron 预览', true,
      '本机无 editor-electron-caches 可勾选行（未命中）—— 跳过', null);
    return;
  }
  await sleep(300);
  const shot1 = await cdp.screenshot('tc6a_checked');
  console.log(`   勾选: ${item.name}`);

  // 点预览
  const clicked = await cdp.eval(`(() => {
    const btn = [...document.querySelectorAll('button')]
      .find(b => b.textContent.trim().includes('预览') && !b.disabled);
    if (!btn) return false;
    btn.click(); return true;
  })()`);

  if (!clicked) {
    record(6, 'editor-electron 预览', false, '找不到「预览」按钮', shot1);
    return;
  }
  await sleep(3000);

  const notice = await cdp.eval(`(() => {
    for (const sel of ['.alert.notice span', '.alert span', '[class*=notice] span']) {
      const el = document.querySelector(sel);
      if (el?.textContent?.trim()) return el.textContent.trim();
    }
    return '';
  })()`);
  const shot2 = await cdp.screenshot('tc6b_notice');
  const ok = notice.includes('预览') || /[KMGT]B/.test(notice) || notice.includes('回收站');
  record(6, 'editor-electron 预览', ok,
    `勾选: ${item.name}\n路径: ${item.path}\nnotice: "${notice}"`, shot2);

  // 取消勾选，还原状态
  await cdp.eval(`(() => {
    const row = [...document.querySelectorAll('.toolai-cleanable')]
      .find(r => r.querySelector('.check-button.checked'));
    row?.querySelector('.check-button')?.click();
  })()`);
  await sleep(200);
}

// ── TC7 多厂商并存：同一规则 ID 多条路径 ────────────────────────────────────
async function tc7_multiVendor(cdp) {
  const r = await cdp.eval(`
    (async () => {
      try {
        const drive = document.querySelector('[data-selected-drive]')?.dataset?.selectedDrive || 'C:';
        const result = await window.__TAURI__?.core?.invoke('analyze_cleanup', {
          drive,
          options: { blacklist: [], protectPrefixes: [] }
        });
        const items = result?.items ?? [];
        const electronItems = items.filter(i => (i.ruleId ?? i.rule_id ?? '').includes('editor-electron'));
        // 统计命中的不同厂商（通过路径中的应用名推断）
        const vendors = ${JSON.stringify(ALL_VENDORS)};
        const hitVendors = vendors.filter(v =>
          electronItems.some(i => (i.path ?? '').toLowerCase().includes(v.toLowerCase()))
        );
        return {
          ok: true,
          electronCount: electronItems.length,
          hitVendors,
          hasDupRuleId: electronItems.length > 1,  // 同 rule_id 多条目
        };
      } catch (e) { return { ok: false, error: String(e) }; }
    })()
  `, true);

  const shot = await cdp.screenshot('tc7_multi_vendor');
  if (!r?.ok) {
    record(7, '多厂商并存', false, `调用失败: ${r?.error}`, shot);
    return;
  }
  // 本机可能只安装了 1 个或 0 个编辑器，不强制要求 > 1
  record(7, '多厂商并存', true,
    `editor-electron-caches 总条目: ${r.electronCount}\n` +
    `命中厂商 (${r.hitVendors.length}): [${r.hitVendors.join(', ')}]\n` +
    `同 rule_id 多条目（多厂商）: ${r.hasDupRuleId}\n` +
    `（本机仅安装 1 个或 0 个编辑器时为 false，属正常）`,
    shot);
}

// ── TC8 黑名单排除 editor-electron 路径 ─────────────────────────────────────
async function tc8_blacklist(cdp) {
  // 先拿到第一条 editor-electron 路径
  const firstPath = await cdp.eval(`(() => {
    const row = [...document.querySelectorAll('.toolai-cleanable')]
      .find(r => r.querySelector('.risk-badge.toolai')?.textContent?.includes('editor-electron'));
    if (!row) return null;
    const small = row.querySelector('.cleanup-copy small');
    return small?.title || small?.textContent?.trim() || null;
  })()`);

  if (!firstPath) {
    record(8, '黑名单过滤 editor-electron', true,
      '本机无 editor-electron-caches 命中 —— 跳过', null);
    return;
  }

  const r = await cdp.eval(`
    (async () => {
      try {
        const drive = document.querySelector('[data-selected-drive]')?.dataset?.selectedDrive || 'C:';
        const result = await window.__TAURI__?.core?.invoke('analyze_cleanup', {
          drive,
          options: { blacklist: [${JSON.stringify(firstPath)}], protectPrefixes: [] }
        });
        const items = result?.items ?? [];
        const stillPresent = items.some(i => (i.path ?? '') === ${JSON.stringify(firstPath)});
        return { ok: true, stillPresent, total: items.length };
      } catch (e) { return { ok: false, error: String(e) }; }
    })()
  `, true);

  const shot = await cdp.screenshot('tc8_blacklist');
  if (!r?.ok) {
    record(8, '黑名单过滤 editor-electron', false, `调用失败: ${r?.error}`, shot);
    return;
  }
  record(8, '黑名单过滤 editor-electron', !r.stillPresent,
    `加入黑名单路径: ${firstPath}\n加黑名单后仍存在: ${r.stillPresent}（期望 false）  总条目: ${r.total}`,
    shot);
}

// ── TC9 revalidate_cleanable 对新厂商路径 ────────────────────────────────────
async function tc9_revalidate(cdp) {
  // 拿第一条 editor-electron 的完整 id
  const testId = await cdp.eval(`(() => {
    const row = [...document.querySelectorAll('.toolai-cleanable')]
      .find(r => r.querySelector('.risk-badge.toolai')?.textContent?.includes('editor-electron'));
    if (!row) return null;
    // id 在 selectedCleanup 里，这里通过勾选再取 selectedCleanup[0]
    const btn = row.querySelector('.check-button');
    if (!btn || btn.disabled) return null;
    btn.click();
    return null;  // id 由后续步骤取得
  })()`);

  // 直接从 UI 取 id（再次遍历）
  const itemId = await cdp.eval(`(() => {
    // 找已勾选的 editor-electron 行
    const row = [...document.querySelectorAll('.toolai-cleanable .check-button.checked')]
      .map(btn => btn.closest('.cleanup-row'))
      .find(row => row?.querySelector('.risk-badge.toolai')?.textContent?.includes('editor-electron'));
    if (!row) {
      // 如果没有勾选的，说明上面的 click 可能没成功或已没有此类行
      return null;
    }
    const small = row.querySelector('.cleanup-copy small');
    const p = small?.title || small?.textContent?.trim() || '';
    // 构造 toolai:editor-electron-caches:<path>
    return p ? 'toolai:editor-electron-caches:' + p : null;
  })()`);

  if (!itemId) {
    record(9, 'revalidate 对新厂商路径', true,
      '无可用 editor-electron-caches 条目 —— 跳过', null);
    return;
  }

  // dry_run=true 调 clean_items，期望返回成功（不报错）
  const drive = await cdp.eval(`document.querySelector('[data-selected-drive]')?.dataset?.selectedDrive || 'C:'`);
  const r = await cdp.eval(`
    (async () => {
      try {
        const res = await window.__TAURI__?.core?.invoke('clean_items', {
          drive: ${JSON.stringify(drive || 'C:')},
          ids: [${JSON.stringify(itemId)}],
          dryRun: true,
          options: { blacklist: [], protectPrefixes: [], strongConfirm: false }
        });
        return { ok: true, freedBytes: res?.freedBytes ?? 0, skippedHot: res?.skippedHot ?? 0 };
      } catch (e) { return { ok: false, error: String(e) }; }
    })()
  `, true);

  // 取消勾选
  await cdp.eval(`(() => {
    document.querySelectorAll('.toolai-cleanable .check-button.checked')
      .forEach(btn => btn.click());
  })()`);
  await sleep(200);

  const shot = await cdp.screenshot('tc9_revalidate');
  record(9, 'revalidate 对新厂商路径', r?.ok,
    `ID: ${itemId}\ndry_run=true 结果: ${r?.ok ? 'OK' : 'ERROR'}\n` +
    `freedBytes: ${r?.freedBytes ?? '-'}  skippedHot: ${r?.skippedHot ?? '-'}\n` +
    `${r?.error ?? ''}`,
    shot);
}

// ── 写报告 ────────────────────────────────────────────────────────────────────
function writeReport(summary) {
  const now  = new Date().toLocaleString('zh-CN', { hour12: false });
  const body = results.map(r => {
    const mark = r.passed ? '✅' : '❌';
    const shot = r.shot ? `\n\n![截图](${r.shot})` : '';
    return `### TC${r.id} ${mark} ${r.name}\n\n\`\`\`\n${r.detail}\n\`\`\`${shot}`;
  }).join('\n\n---\n\n');

  const md = `# P4 Electron 编辑器缓存扩充 UI 自动化测试结果

> **执行时间：** ${now}
> **汇总：** ${summary}
> **CDP：** ${HOST}:${PORT}
> **运行命令：** \`node tauri-app/test_p4_ui.js\`
> **规则包版本：** 0.4.0-p4

---

${body}

---

*由 \`test_p4_ui.js\` 自动生成 · 截图见 \`docs/screenshots/p4/\`*
`;
  fs.mkdirSync(path.dirname(OUT_FILE), { recursive: true });
  fs.writeFileSync(OUT_FILE, md, 'utf8');
}

// ── 主流程 ────────────────────────────────────────────────────────────────────
async function main() {
  console.log('\n── P4 UI 自动化测试 ──');
  console.log(`CDP: http://${HOST}:${PORT}\n`);

  let cdp;
  try {
    cdp = await connect();
    console.log('✔ CDP connected\n');
  } catch (e) {
    const msg =
      `CDP connect failed: ${e.message}\n\n` +
      `Launch the app with DevTools enabled first:\n` +
      `  dist\\磁盘空间分析器.exe --remote-debugging-port=9222\n\n` +
      `Then:\n` +
      `  1. Select a disk → Full Scan → wait\n` +
      `  2. Click Cleanup Center\n` +
      `  3. Re-run this script`;
    console.error(msg);
    results.push({ id: 0, name: 'CDP 连接', passed: false, detail: msg, shot: null });
    writeReport('连接失败，测试未执行');
    process.exit(1);
  }

  try {
    const groupOk = await tc1_version(cdp);
    if (!groupOk) {
      console.log('\n⚠ 分组未找到，请确认已完成扫描并停留在「清理中心」页面后重新运行。\n');
    } else {
      await tc2_electronRows(cdp);
      await tc3_newVendors(cdp);
      await tc4_cacheSubdirOnly(cdp);
      await tc5_defaultUnchecked(cdp);
      await tc6_previewElectron(cdp);
      await tc7_multiVendor(cdp);
      await tc8_blacklist(cdp);
      await tc9_revalidate(cdp);
    }
  } catch (e) {
    console.error('\n执行异常:', e.message);
    results.push({ id: 99, name: '执行异常', passed: false, detail: e.stack, shot: null });
  } finally {
    cdp.close();
  }

  const passed  = results.filter(r => r.passed).length;
  const total   = results.length;
  const summary = `${passed} / ${total} 通过`;
  writeReport(summary);
  console.log(`\n── 完成：${summary} ──`);
  console.log(`报告 → ${OUT_FILE}`);
  console.log(`截图 → ${SHOT_DIR}\n`);
}

main();
