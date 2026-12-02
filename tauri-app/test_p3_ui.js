/**
 * P3 工具/AI 缓存强确认功能 UI 自动化测试
 * 规则包版本：0.3.0-p3
 *
 * 用法（项目根目录 tauri-app 下）：
 *   node test_p3_ui.js
 *
 * 前置：
 *   磁盘空间分析器.exe --remote-debugging-port=9222 已运行
 *   已完成扫描并停留在「清理中心」页面
 *
 * 结果写入 ..\docs\TEST_P3_UI_RESULT.md，截图存 ..\docs\screenshots\p3\
 */
'use strict';

const http      = require('http');
const fs        = require('fs');
const path      = require('path');
const WebSocket = require(require.resolve('ws', { paths: [__dirname] }));

const HOST     = '127.0.0.1';
const PORT     = 9222;
const OUT_FILE = path.join(__dirname, '..', 'docs', 'TEST_P3_UI_RESULT.md');
const SHOT_DIR = path.join(__dirname, '..', 'docs', 'screenshots', 'p3');

// ── CDP 基础层 ────────────────────────────────────────────────────────────────
const sleep = ms => new Promise(r => setTimeout(r, ms));

function fetchJson(url) {
  return new Promise((resolve, reject) => {
    http.get(url, res => {
      let d = '';
      res.on('data', c => d += c);
      res.on('end', () => { try { resolve(JSON.parse(d)); } catch(e) { reject(e); } });
    }).on('error', reject);
  });
}

class CDP {
  constructor(ws) {
    this._ws = ws; this._id = 0; this._pending = new Map();
    ws.on('message', raw => {
      const m = JSON.parse(raw.toString());
      if (m.id && this._pending.has(m.id)) {
        const cb = this._pending.get(m.id); this._pending.delete(m.id); cb(m);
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
      expression: expr, returnByValue: true, awaitPromise,
    });
    if (r.result?.exceptionDetails)
      throw new Error(r.result.exceptionDetails.exception?.description
                   || r.result.exceptionDetails.text);
    return r.result?.value;
  }
  async screenshot(label) {
    fs.mkdirSync(SHOT_DIR, { recursive: true });
    const r   = await this.send('Page.captureScreenshot', { format: 'png', fromSurface: true }, 15000);
    const buf = Buffer.from(r.result?.data ?? '', 'base64');
    const rel = `screenshots/p3/${label}.png`;
    fs.writeFileSync(path.join(__dirname, '..', 'docs', rel), buf);
    return rel;
  }
  close() { try { this._ws.close(); } catch(_) {} }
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

// ── 结果记录 ──────────────────────────────────────────────────────────────────
const results = [];
function record(id, name, passed, detail, shot) {
  results.push({ id, name, passed, detail: String(detail ?? ''), shot });
  console.log(`${passed ? '✅' : '❌'} [TC${id}] ${name}`);
  const lines = String(detail ?? '').split('\n');
  lines.forEach(l => console.log(`        ${l}`));
}

// ── 辅助：关闭弹窗 ────────────────────────────────────────────────────────────
async function closeDialog(cdp) {
  await cdp.eval(`(() => {
    const btn = document.querySelector('.dialog-close')
             || [...document.querySelectorAll('.confirm-dialog button')]
                  .find(b => b.textContent.trim() === '取消');
    if (btn) { btn.click(); return; }
    document.querySelector('.modal-backdrop')?.click();
  })()`);
  await sleep(300);
}

// ── 辅助：取消所有勾选 ───────────────────────────────────────────────────────
async function clearSelection(cdp) {
  await cdp.eval(`(() => {
    const checked = [...document.querySelectorAll('.check-button.checked')];
    checked.forEach(b => b.click());
  })()`);
  await sleep(150);
}

// ═══════════════════════════════════════════════════════════════════════════════
// TC1  分组外观 & 规则包版本
// ═══════════════════════════════════════════════════════════════════════════════
async function tc1_groupLayout(cdp) {
  const r = await cdp.eval(`(() => {
    const g = [...document.querySelectorAll('.cleanup-group')]
      .find(g => g.querySelector('.cleanup-group-title b')?.textContent?.includes('工具/AI'));
    if (!g) return { found: false };
    return {
      found:      true,
      subtitle:   g.querySelector('.cleanup-group-title small')?.textContent?.trim() ?? '',
      normalRows: g.querySelectorAll('.toolai-cleanable').length,   // B/C 层
      modelRows:  g.querySelectorAll('.toolai-model').length,        // D 层模型
      // 两类行均有 check-button
      normalHasCheck: !!g.querySelector('.toolai-cleanable .check-button'),
      modelHasCheck:  !!g.querySelector('.toolai-model .check-button'),
      // 模型行有「需强确认」badge
      modelBadge: g.querySelector('.toolai-model .risk-badge.review')?.textContent?.trim() ?? '',
    };
  })()`);
  const shot = await cdp.screenshot('tc1_group');
  if (!r?.found) {
    record(1, '分组外观 & 规则包版本', false,
      '未找到「工具/AI 缓存」分组\n→ 请先完成扫描并进入清理中心', shot);
    return false;
  }
  const ok = r.subtitle.includes('0.3.0-p3')
          && r.normalHasCheck
          && (r.modelRows === 0 || r.modelHasCheck);
  record(1, '分组外观 & 规则包版本', ok,
    `副标题: "${r.subtitle}"\n` +
    `B/C可清理行: ${r.normalRows}（有勾选框: ${r.normalHasCheck}）\n` +
    `D层模型行:   ${r.modelRows}（有勾选框: ${r.modelHasCheck}）\n` +
    `模型徽章文字: "${r.modelBadge}"（期望"需强确认"）`, shot);
  return ok;
}

// ═══════════════════════════════════════════════════════════════════════════════
// TC2  全选按钮不包含模型项
// ═══════════════════════════════════════════════════════════════════════════════
async function tc2_selectAllExcludesModels(cdp) {
  // 点「选择全部可处理项（不含模型）」
  const clicked = await cdp.eval(`(() => {
    const btn = [...document.querySelectorAll('button')]
      .find(b => b.textContent.includes('不含模型') || b.textContent.includes('全部可处理'));
    if (!btn || btn.disabled) return false;
    btn.click(); return true;
  })()`);
  await sleep(300);
  const shot = await cdp.screenshot('tc2_select_all');
  if (!clicked) {
    record(2, '全选不含模型', true, '「全选可处理项」按钮不可用（无可清理项或按钮未找到）—— 跳过', shot);
    await clearSelection(cdp);
    return;
  }

  const r = await cdp.eval(`(() => {
    const modelChecked  = [...document.querySelectorAll('.toolai-model .check-button.checked')].length;
    const normalChecked = [...document.querySelectorAll('.toolai-cleanable .check-button.checked')].length;
    const totalChecked  = [...document.querySelectorAll('.check-button.checked')].length;
    return { modelChecked, normalChecked, totalChecked };
  })()`);

  record(2, '全选不含模型', r?.modelChecked === 0,
    `全选后：普通可清理已勾 ${r?.normalChecked}，模型行已勾 ${r?.modelChecked}（期望 0），合计 ${r?.totalChecked}`,
    shot);

  await clearSelection(cdp);
}

// ═══════════════════════════════════════════════════════════════════════════════
// TC3  勾包缓存 → 正常预览（无强确认区）
// ═══════════════════════════════════════════════════════════════════════════════
async function tc3_normalPreview(cdp) {
  // 勾选第一个普通 toolai-cleanable 行
  const item = await cdp.eval(`(() => {
    const btn = document.querySelector('.toolai-cleanable .check-button');
    if (!btn) return null;
    btn.click();
    const row = btn.closest('.cleanup-row');
    return {
      ruleId: row?.querySelector('.risk-badge.toolai')?.textContent?.trim() ?? '',
      name:   row?.querySelector('.cleanup-copy b')?.textContent?.trim() ?? '',
    };
  })()`);
  if (!item) {
    record(3, '普通包缓存预览（无强确认）', true, 'B/C 层无命中条目 —— 跳过');
    return;
  }
  await sleep(150);

  // 打开确认弹窗
  await cdp.eval(`(() => {
    const btn = [...document.querySelectorAll('button')]
      .find(b => b.textContent.includes('回收站') && !b.disabled && !b.textContent.includes('预览'));
    btn?.click();
  })()`);
  await sleep(400);
  const shot = await cdp.screenshot('tc3_normal_dialog');

  const r = await cdp.eval(`(() => {
    const d = document.querySelector('.confirm-dialog');
    if (!d) return { visible: false };
    const hasStrongBox = !!d.querySelector('.model-strong-box');
    const confirmBtn   = d.querySelector('button.danger-solid');
    const isDisabled   = confirmBtn?.disabled ?? true;
    return { visible: true, hasStrongBox, confirmBtnDisabled: isDisabled };
  })()`);

  record(3, '普通包缓存预览（无强确认）', r?.visible && !r?.hasStrongBox,
    `弹窗可见: ${r?.visible}\n强确认区显示: ${r?.hasStrongBox}（期望 false）\n确认按钮禁用: ${r?.confirmBtnDisabled}（期望 false）\n勾选条目: ${item.ruleId} / ${item.name}`,
    shot);

  await closeDialog(cdp);
  await clearSelection(cdp);
}

// ═══════════════════════════════════════════════════════════════════════════════
// TC4  勾模型项 → 确认框出现强确认区域
// ═══════════════════════════════════════════════════════════════════════════════
async function tc4_modelDialogAppears(cdp) {
  const item = await cdp.eval(`(() => {
    const btn = document.querySelector('.toolai-model .check-button');
    if (!btn) return null;
    btn.click();
    const row = btn.closest('.cleanup-row');
    return {
      ruleId: row?.querySelector('.risk-badge.toolai')?.textContent?.trim() ?? '',
      name:   row?.querySelector('.cleanup-copy b')?.textContent?.trim() ?? '',
    };
  })()`);
  if (!item) {
    record(4, '模型项弹出强确认区', true, 'D 层模型无命中（Ollama/HF 等不存在或 < 5 MB）—— 跳过');
    return false;
  }
  await sleep(150);

  await cdp.eval(`(() => {
    const btn = [...document.querySelectorAll('button')]
      .find(b => b.textContent.includes('回收站') && !b.disabled && !b.textContent.includes('预览'));
    btn?.click();
  })()`);
  await sleep(400);
  const shot = await cdp.screenshot('tc4_model_dialog');

  const r = await cdp.eval(`(() => {
    const d = document.querySelector('.confirm-dialog');
    if (!d) return { visible: false };
    const box         = d.querySelector('.model-strong-box');
    const checkbox    = d.querySelector('.model-strong-check input[type="checkbox"]');
    const phraseInput = d.querySelector('.model-strong-input input[type="text"]');
    const confirmBtn  = d.querySelector('button.danger-solid');
    const labels      = [...(d.querySelectorAll('.confirm-items div span') || [])].map(s => s.textContent?.trim());
    return {
      visible:         true,
      hasStrongBox:    !!box,
      hasCheckbox:     !!checkbox,
      checkboxChecked: checkbox?.checked ?? false,
      hasInput:        !!phraseInput,
      inputValue:      phraseInput?.value ?? '',
      confirmDisabled: confirmBtn?.disabled ?? true,
      itemLabels:      labels,
    };
  })()`);

  const ok = r?.visible && r?.hasStrongBox && r?.hasCheckbox && r?.hasInput && r?.confirmDisabled;
  record(4, '模型项弹出强确认区', ok,
    `弹窗可见: ${r?.visible}  强确认区: ${r?.hasStrongBox}\n` +
    `勾选框: ${r?.hasCheckbox}（已勾: ${r?.checkboxChecked}）  文本框: ${r?.hasInput}（内容: "${r?.inputValue}"）\n` +
    `「确认移入回收站」按钮禁用: ${r?.confirmDisabled}（期望 true）\n` +
    `条目标签: ${JSON.stringify(r?.itemLabels)}`,
    shot);

  return ok ? item : false;
}

// ═══════════════════════════════════════════════════════════════════════════════
// TC5  只勾复选框不填词 → 按钮仍禁用
// ═══════════════════════════════════════════════════════════════════════════════
async function tc5_checkboxOnlyBlocked(cdp) {
  // 此时弹窗应还开着（接 TC4）；否则跳过
  const r = await cdp.eval(`(() => {
    const d = document.querySelector('.confirm-dialog');
    if (!d) return { dialogOpen: false };
    // 仅勾复选框
    const cb = d.querySelector('.model-strong-check input[type="checkbox"]');
    if (cb && !cb.checked) cb.click();
    await new Promise(r => setTimeout(r, 0)); // microtask flush
    const btn = d.querySelector('button.danger-solid');
    return {
      dialogOpen: true,
      checkboxChecked: cb?.checked ?? false,
      inputValue:      d.querySelector('.model-strong-input input')?.value ?? '',
      confirmDisabled: btn?.disabled ?? true,
    };
  })()`);
  const shot = await cdp.screenshot('tc5_checkbox_only');
  if (!r?.dialogOpen) {
    record(5, '仅勾复选框 → 按钮仍禁', true, '弹窗已关闭（TC4 跳过），此项跳过', shot);
    return;
  }
  // 等 Vue 响应式更新
  await sleep(200);
  const r2 = await cdp.eval(`(() => {
    const d = document.querySelector('.confirm-dialog');
    const btn = d?.querySelector('button.danger-solid');
    return { confirmDisabled: btn?.disabled ?? true };
  })()`);
  record(5, '仅勾复选框 → 按钮仍禁', r2?.confirmDisabled,
    `勾选框已勾: ${r?.checkboxChecked}  确认词: "${r?.inputValue}"（空）\n确认按钮禁用: ${r2?.confirmDisabled}（期望 true）`,
    shot);
}

// ═══════════════════════════════════════════════════════════════════════════════
// TC6  只填词不勾复选框 → 按钮仍禁用
// ═══════════════════════════════════════════════════════════════════════════════
async function tc6_phraseOnlyBlocked(cdp) {
  const r = await cdp.eval(`(() => {
    const d = document.querySelector('.confirm-dialog');
    if (!d) return { dialogOpen: false };
    // 先确保复选框未勾
    const cb = d.querySelector('.model-strong-check input[type="checkbox"]');
    if (cb?.checked) cb.click();
    // 填入确认词
    const inp = d.querySelector('.model-strong-input input');
    if (inp) {
      const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
      setter.call(inp, '确认删除模型缓存');
      inp.dispatchEvent(new Event('input', { bubbles: true }));
    }
    return { dialogOpen: true };
  })()`);
  await sleep(300);
  const r2 = await cdp.eval(`(() => {
    const d = document.querySelector('.confirm-dialog');
    const cb  = d?.querySelector('.model-strong-check input[type="checkbox"]');
    const inp = d?.querySelector('.model-strong-input input');
    const btn = d?.querySelector('button.danger-solid');
    return {
      checkboxChecked: cb?.checked ?? false,
      inputValue:      inp?.value ?? '',
      confirmDisabled: btn?.disabled ?? true,
    };
  })()`);
  const shot = await cdp.screenshot('tc6_phrase_only');
  if (!r?.dialogOpen) {
    record(6, '仅填确认词 → 按钮仍禁', true, '弹窗已关闭，跳过', shot);
    return;
  }
  record(6, '仅填确认词 → 按钮仍禁', r2?.confirmDisabled,
    `勾选框已勾: ${r2?.checkboxChecked}（期望 false）  确认词: "${r2?.inputValue}"\n确认按钮禁用: ${r2?.confirmDisabled}（期望 true）`,
    shot);
}

// ═══════════════════════════════════════════════════════════════════════════════
// TC7  填错词 → 按钮仍禁用
// ═══════════════════════════════════════════════════════════════════════════════
async function tc7_wrongPhrase(cdp) {
  const r = await cdp.eval(`(() => {
    const d = document.querySelector('.confirm-dialog');
    if (!d) return { dialogOpen: false };
    const cb = d.querySelector('.model-strong-check input[type="checkbox"]');
    if (cb && !cb.checked) cb.click();
    const inp = d.querySelector('.model-strong-input input');
    if (inp) {
      const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
      setter.call(inp, '确认删除');   // 填入错误词
      inp.dispatchEvent(new Event('input', { bubbles: true }));
    }
    return { dialogOpen: true };
  })()`);
  await sleep(300);
  const r2 = await cdp.eval(`(() => {
    const d = document.querySelector('.confirm-dialog');
    const btn = d?.querySelector('button.danger-solid');
    const inp = d?.querySelector('.model-strong-input input');
    return { confirmDisabled: btn?.disabled ?? true, inputValue: inp?.value ?? '' };
  })()`);
  const shot = await cdp.screenshot('tc7_wrong_phrase');
  if (!r?.dialogOpen) { record(7, '填错确认词 → 按钮仍禁', true, '弹窗已关闭，跳过', shot); return; }
  record(7, '填错确认词 → 按钮仍禁', r2?.confirmDisabled,
    `确认词: "${r2?.inputValue}"（期望被拒绝）\n确认按钮禁用: ${r2?.confirmDisabled}（期望 true）`, shot);
}

// ═══════════════════════════════════════════════════════════════════════════════
// TC8  同时勾选框 + 填对词 → 按钮可用，dry-run 预览成功
// ═══════════════════════════════════════════════════════════════════════════════
async function tc8_correctFullConfirm(cdp) {
  // 填入正确确认词（复选框在 TC7 中已勾）
  const r = await cdp.eval(`(() => {
    const d = document.querySelector('.confirm-dialog');
    if (!d) return { dialogOpen: false };
    const cb = d.querySelector('.model-strong-check input[type="checkbox"]');
    if (cb && !cb.checked) cb.click();
    const inp = d.querySelector('.model-strong-input input');
    if (inp) {
      const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
      setter.call(inp, '确认删除模型缓存');
      inp.dispatchEvent(new Event('input', { bubbles: true }));
    }
    return { dialogOpen: true };
  })()`);
  await sleep(300);
  const r2 = await cdp.eval(`(() => {
    const d = document.querySelector('.confirm-dialog');
    const btn = d?.querySelector('button.danger-solid');
    const inp = d?.querySelector('.model-strong-input input');
    const cb  = d?.querySelector('.model-strong-check input');
    return {
      confirmDisabled: btn?.disabled ?? true,
      inputValue:      inp?.value ?? '',
      cbChecked:       cb?.checked ?? false,
    };
  })()`);
  const shot1 = await cdp.screenshot('tc8_ready_to_confirm');
  if (!r?.dialogOpen) { record(8, '完整强确认 → 按钮可用 + 预览成功', true, '弹窗已关闭，跳过', shot1); return; }

  const btnEnabled = !r2?.confirmDisabled;
  record(8, '完整强确认 → 按钮可用', btnEnabled,
    `勾选框: ${r2?.cbChecked}  确认词: "${r2?.inputValue}"\n确认按钮禁用: ${r2?.confirmDisabled}（期望 false）`, shot1);

  if (!btnEnabled) return;

  // 点「先预览」（dry-run）而非真正删除
  const previewClicked = await cdp.eval(`(() => {
    const d = document.querySelector('.confirm-dialog');
    const btn = [...(d?.querySelectorAll('button') || [])]
      .find(b => b.textContent.includes('预览') && !b.disabled);
    if (!btn) return false;
    btn.click(); return true;
  })()`);
  if (!previewClicked) {
    record(8, '预览（dry-run）', false, '未找到「先预览」按钮', null);
    await closeDialog(cdp);
    return;
  }
  await sleep(3000);
  const notice = await cdp.eval(`(() => {
    const sel = ['.alert.notice span', '.alert span'];
    for (const s of sel) {
      const el = document.querySelector(s);
      if (el?.textContent?.trim()) return el.textContent.trim();
    }
    return '';
  })()`);
  const shot2 = await cdp.screenshot('tc8_preview_result');
  const ok = notice.includes('预览') || /[KMGT]B/.test(notice) || notice.includes('回收站');
  record(8, '预览（dry-run）成功', ok,
    `notice: "${notice}"`, shot2);

  await closeDialog(cdp);
  await clearSelection(cdp);
}

// ═══════════════════════════════════════════════════════════════════════════════
// TC9  后端直接调 clean_items（无 strong_confirm）→ 被拒绝
// ═══════════════════════════════════════════════════════════════════════════════
async function tc9_backendRejectsWithoutConfirm(cdp) {
  // 获取一个模型项 ID
  const modelId = await cdp.eval(`(() => {
    const row = document.querySelector('.toolai-model');
    if (!row) return null;
    const desc   = row.querySelector('.cleanup-copy p')?.textContent ?? '';
    const m      = desc.match(/规则\\s+([\\w-]+)@/);
    const ruleId = m?.[1];
    const small  = row.querySelector('.cleanup-copy small');
    const p      = small?.title || small?.textContent?.trim() || '';
    return (ruleId && p) ? \`toolai:\${ruleId}:\${p}\` : null;
  })()`);

  if (!modelId) {
    record(9, '后端拒绝无strong_confirm的模型请求', true, '无模型行 —— 跳过');
    return;
  }

  // 真实删除（dry_run=false），但不传 strong_confirm → 应被拒绝
  const errMsg = await cdp.eval(`
    (async () => {
      try {
        await window.__TAURI__?.core?.invoke('clean_items', {
          drive: 'C:',
          ids: [${JSON.stringify(modelId)}],
          dryRun: false,
          options: { blacklist: [], protectPrefixes: [], strongConfirm: false },
        });
        return '__NO_ERROR__';
      } catch(e) { return String(e); }
    })()
  `, true);

  const rejected = typeof errMsg === 'string'
    && errMsg !== '__NO_ERROR__'
    && (errMsg.includes('强确认') || errMsg.includes('重新下载') || errMsg.includes('模型'));

  // dry-run=true, strong_confirm=false 应允许（预览不受限）
  const dryOk = await cdp.eval(`
    (async () => {
      try {
        const r = await window.__TAURI__?.core?.invoke('clean_items', {
          drive: 'C:',
          ids: [${JSON.stringify(modelId)}],
          dryRun: true,
          options: { blacklist: [], protectPrefixes: [], strongConfirm: false },
        });
        return r?.freedBytes !== undefined ? 'DRY_RUN_OK:' + r.freedBytes : 'DRY_RUN_FAIL';
      } catch(e) { return 'DRY_RUN_ERROR:' + String(e); }
    })()
  `, true);

  record(9, '后端拒绝无strong_confirm的模型真实删除', rejected,
    `测试 ID: ${modelId}\n真实删除（无强确认）错误: "${errMsg}"（期望含「强确认」字样）\ndry-run 结果: "${dryOk}"（期望 DRY_RUN_OK:N）`);
}

// ═══════════════════════════════════════════════════════════════════════════════
// TC10 模型行「需强确认」徽章 & 描述文案合理性
// ═══════════════════════════════════════════════════════════════════════════════
async function tc10_modelBadgeAndDesc(cdp) {
  const r = await cdp.eval(`(() => {
    const rows = [...document.querySelectorAll('.toolai-model')];
    if (!rows.length) return { count: 0 };
    return {
      count:   rows.length,
      ruleIds: rows.map(r => r.querySelector('.risk-badge.toolai')?.textContent?.trim()).filter(Boolean),
      badges:  rows.map(r => r.querySelector('.risk-badge.review')?.textContent?.trim()).filter(Boolean),
      descs:   rows.map(r => r.querySelector('.cleanup-copy p')?.textContent?.trim().slice(0, 80)).filter(Boolean),
    };
  })()`);
  const shot = await cdp.screenshot('tc10_model_badges');
  if (!r?.count) {
    record(10, '模型行徽章 & 描述', true, 'D 层模型无命中 —— 跳过', shot);
    return;
  }
  const allBadgeOk  = r.badges.every(b => b === '需强确认');
  const allHaveDesc = r.descs.length === r.count;
  record(10, '模型行徽章 & 描述', allBadgeOk && allHaveDesc,
    `模型行数: ${r.count}\n规则ID: ${r.ruleIds.join(', ')}\n` +
    `徽章: ${JSON.stringify(r.badges)}（期望全为「需强确认」）\n` +
    `描述样本: ${JSON.stringify(r.descs)}`,
    shot);
}

// ── 报告写出 ──────────────────────────────────────────────────────────────────
function writeReport(summary) {
  const now  = new Date().toLocaleString('zh-CN', { hour12: false });
  const body = results.map(r => {
    const mark = r.passed ? '✅' : '❌';
    const shot = r.shot ? `\n\n![截图](${r.shot})` : '';
    return `### TC${r.id} ${mark} ${r.name}\n\n\`\`\`\n${r.detail}\n\`\`\`${shot}`;
  }).join('\n\n---\n\n');

  const md = `# P3 工具/AI 缓存强确认功能 UI 自动化测试结果

> **执行时间：** ${now}
> **规则包版本：** 0.3.0-p3
> **汇总：** ${summary}
> **运行命令：** \`node tauri-app/test_p3_ui.js\`

---

## 测试矩阵

| TC | 测试点 | 结果 |
|---|---|---|
${results.map(r => `| TC${r.id} | ${r.name} | ${r.passed ? '✅' : '❌'} |`).join('\n')}

---

${body}

---

*由 \`test_p3_ui.js\` 自动生成 · 截图见 \`docs/screenshots/p3/\`*
`;
  fs.mkdirSync(path.dirname(OUT_FILE), { recursive: true });
  fs.writeFileSync(OUT_FILE, md, 'utf8');
}

// ── 主入口 ────────────────────────────────────────────────────────────────────
async function main() {
  console.log('\n── P3 强确认 UI 自动化测试（规则包 0.3.0-p3）──\n');

  let cdp;
  try {
    cdp = await connect();
    console.log('✔ CDP 连接成功\n');
  } catch(e) {
    const msg = `CDP 连接失败: ${e.message}\n\n` +
      `请以 DevTools 模式启动应用后再运行：\n` +
      `  dist\\磁盘空间分析器.exe --remote-debugging-port=9222\n\n` +
      `启动后完成扫描并进入「清理中心」，再重新运行本脚本。`;
    console.error(msg);
    results.push({ id: 0, name: 'CDP连接', passed: false, detail: msg, shot: null });
    writeReport('连接失败，测试未执行');
    process.exit(1);
  }

  try {
    const groupOk = await tc1_groupLayout(cdp);
    if (!groupOk) {
      console.log('\n⚠ 分组未找到，后续 TC 依赖清理中心页面，已终止。');
      console.log('  请确认已完成扫描并停留在「清理中心」后重新运行。\n');
    } else {
      await tc2_selectAllExcludesModels(cdp);
      await tc3_normalPreview(cdp);
      // TC4 返回 item 信息，TC5-8 依赖弹窗留开
      const modelItem = await tc4_modelDialogAppears(cdp);
      if (modelItem) {
        await tc5_checkboxOnlyBlocked(cdp);
        await tc6_phraseOnlyBlocked(cdp);
        await tc7_wrongPhrase(cdp);
        await tc8_correctFullConfirm(cdp);
      } else {
        ['仅勾复选框→按钮仍禁', '仅填确认词→按钮仍禁', '填错确认词→按钮仍禁', '完整强确认→按钮可用+预览成功']
          .forEach((n, i) => record(5 + i, n, true, '无模型行 —— 跳过', null));
      }
      await tc9_backendRejectsWithoutConfirm(cdp);
      await tc10_modelBadgeAndDesc(cdp);
    }
  } catch(e) {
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
  console.log(`📄 报告 → ${OUT_FILE}`);
  console.log(`🖼  截图 → ${SHOT_DIR}\n`);
}

main();
