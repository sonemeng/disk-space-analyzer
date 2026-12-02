#!/usr/bin/env node
/**
 * CDP Tester MCP Server
 * ─────────────────────────────────────────────────────────────────────────────
 * Gives Claude direct tools to connect to and test any Electron / Tauri app
 * via Chrome DevTools Protocol — no intermediate scripts needed.
 *
 * Tools exposed to Claude:
 *   cdp_connect        – connect to a running app's debug port
 *   cdp_disconnect     – close the connection
 *   cdp_status         – check if connected
 *   cdp_eval           – run JavaScript in the app's renderer process
 *   cdp_screenshot     – capture a screenshot and save to disk
 *   cdp_dom_query      – query DOM elements and return structured data
 *   cdp_tauri_invoke   – call a Tauri backend command (invoke)
 *   cdp_click          – simulate a click on a CSS selector
 *   cdp_type           – type text into a focused / targeted input
 *   cdp_wait_for       – poll until a JS expression returns truthy
 *
 * Setup (one-time):
 *   cd <this directory>
 *   npm install ws
 *
 * Add to Claude Desktop config  (%APPDATA%\Claude\claude_desktop_config.json):
 *   {
 *     "mcpServers": {
 *       "cdp-tester": {
 *         "command": "node",
 *         "args": ["C:\\path\\to\\cdp-tester-mcp.js"]
 *       }
 *     }
 *   }
 *
 * Usage in Claude session:
 *   1. Start your app:  dist\磁盘空间分析器.exe --remote-debugging-port=9222
 *   2. Ask Claude:  "连接到 127.0.0.1:9222 并测试清理中心的 P4 功能"
 *   3. Claude calls cdp_connect → cdp_eval / cdp_screenshot → cdp_disconnect
 */
'use strict';

const readline = require('readline');
const http     = require('http');
const fs       = require('fs');
const path     = require('path');

// ── WebSocket shim (use local ws if available, else native) ───────────────────
let WebSocket;
try {
  WebSocket = require('ws');
} catch {
  // Node 22+ has native WebSocket
  WebSocket = globalThis.WebSocket;
}

// ── Persistent CDP session ────────────────────────────────────────────────────
let session = null; // { ws, cdp, host, port, targetTitle }

// Default connection params — change these if your app uses a different port
const DEFAULT_HOST = '127.0.0.1';
const DEFAULT_PORT = 9222;

// Auto-connect: called before any tool that needs a live session.
// If already connected, returns immediately.
// If not, tries DEFAULT_HOST:DEFAULT_PORT silently.
async function autoConnect() {
  if (session) return null; // already connected
  try {
    const list = await fetchJson(`http://${DEFAULT_HOST}:${DEFAULT_PORT}/json`);
    const pages = list.filter(t => t.type === 'page');
    if (!pages.length) return `No page targets at ${DEFAULT_HOST}:${DEFAULT_PORT}. Is the app running with --remote-debugging-port=${DEFAULT_PORT}?`;
    const target = pages[0];
    const ws = new WebSocket(target.webSocketDebuggerUrl);
    await new Promise((r, j) => { ws.on('open', r); ws.on('error', j); });
    const cdp = new CDP(ws);
    await cdp.send('Runtime.enable');
    await cdp.send('Page.enable');
    session = { cdp, host: DEFAULT_HOST, port: DEFAULT_PORT, targetTitle: target.title || target.url };
    return null; // success, no error
  } catch (e) {
    return `Auto-connect to ${DEFAULT_HOST}:${DEFAULT_PORT} failed: ${e.message}\nMake sure the app is running with --remote-debugging-port=${DEFAULT_PORT}`;
  }
}

class CDP {
  constructor(ws) {
    this._ws  = ws;
    this._id  = 0;
    this._pend = new Map();
    this._events = [];
    ws.on('message', raw => {
      const msg = JSON.parse(raw.toString());
      if (msg.id && this._pend.has(msg.id)) {
        const cb = this._pend.get(msg.id);
        this._pend.delete(msg.id);
        cb(msg);
      } else if (msg.method) {
        this._events.push(msg);
        if (this._events.length > 200) this._events.shift();
      }
    });
  }

  send(method, params = {}, timeoutMs = 15000) {
    return new Promise((resolve, reject) => {
      const id = ++this._id;
      const t  = setTimeout(() => reject(new Error(`CDP timeout: ${method}`)), timeoutMs);
      this._pend.set(id, m => { clearTimeout(t); resolve(m); });
      this._ws.send(JSON.stringify({ id, method, params }));
    });
  }

  async eval(expression, awaitPromise = false, timeoutMs = 15000) {
    const r = await this.send('Runtime.evaluate', {
      expression,
      returnByValue: true,
      awaitPromise,
      timeout: timeoutMs - 1000,
    }, timeoutMs);
    if (r.result?.exceptionDetails) {
      const ex = r.result.exceptionDetails;
      throw new Error(ex.exception?.description || ex.text || 'JS exception');
    }
    return r.result?.result?.value;
  }

  async screenshot(savePath) {
    const r   = await this.send('Page.captureScreenshot', { format: 'png', fromSurface: true }, 20000);
    const buf = Buffer.from(r.result?.data ?? '', 'base64');
    fs.mkdirSync(path.dirname(savePath), { recursive: true });
    fs.writeFileSync(savePath, buf);
    return buf.length;
  }

  close() { try { this._ws.close(); } catch (_) {} }
}

// ── Helpers ───────────────────────────────────────────────────────────────────
function fetchJson(url) {
  return new Promise((resolve, reject) => {
    http.get(url, res => {
      let d = '';
      res.on('data', c => d += c);
      res.on('end', () => { try { resolve(JSON.parse(d)); } catch (e) { reject(e); } });
    }).on('error', reject);
  });
}

function sleep(ms) { return new Promise(r => setTimeout(r, ms)); }

function ok(content)  { return { content: [{ type: 'text', text: String(content) }] }; }
function err(msg)     { return { content: [{ type: 'text', text: `ERROR: ${msg}` }], isError: true }; }

// ── Tool implementations ──────────────────────────────────────────────────────
const tools = {

  // ── cdp_connect ─────────────────────────────────────────────────────────────
  async cdp_connect({ host = '127.0.0.1', port = 9222, target_index = 0 }) {
    if (session) { session.cdp.close(); session = null; }
    let list;
    try { list = await fetchJson(`http://${host}:${port}/json`); }
    catch (e) { return err(`Cannot reach CDP at ${host}:${port} — ${e.message}\nMake sure the app was launched with --remote-debugging-port=${port}`); }

    const pages = list.filter(t => t.type === 'page');
    if (!pages.length) return err('No page targets found at CDP endpoint');
    const target = pages[Math.min(target_index, pages.length - 1)];

    const ws = new WebSocket(target.webSocketDebuggerUrl);
    await new Promise((r, j) => { ws.on('open', r); ws.on('error', j); });
    const cdp = new CDP(ws);
    await cdp.send('Runtime.enable');
    await cdp.send('Page.enable');

    session = { cdp, host, port, targetTitle: target.title || target.url };
    return ok(`Connected to "${session.targetTitle}" at ${host}:${port}\nPage targets found: ${pages.length}\nIndex used: ${Math.min(target_index, pages.length - 1)}`);
  },

  // ── cdp_disconnect ───────────────────────────────────────────────────────────
  async cdp_disconnect() {
    if (!session) return ok('Already disconnected');
    session.cdp.close();
    session = null;
    return ok('Disconnected');
  },

  // ── cdp_status ───────────────────────────────────────────────────────────────
  async cdp_status() {
    if (!session) {
      const connErr = await autoConnect();
      if (connErr) return ok(`Not connected. ${connErr}`);
    }
    return ok(`Connected to "${session.targetTitle}" at ${session.host}:${session.port}`);
  },

  // ── cdp_eval ─────────────────────────────────────────────────────────────────
  async cdp_eval({ expression, await_promise = false, timeout_ms = 12000 }) {
    const connErr = await autoConnect();
    if (connErr) return err(connErr);
    try {
      const val = await session.cdp.eval(expression, await_promise, timeout_ms);
      const out = val === undefined ? '(undefined)' : JSON.stringify(val, null, 2);
      return ok(out);
    } catch (e) {
      return err(e.message);
    }
  },

  // ── cdp_screenshot ───────────────────────────────────────────────────────────
  async cdp_screenshot({ save_path, label = 'screenshot' }) {
    const connErr = await autoConnect();
    if (connErr) return err(connErr);
    try {
      const outPath = save_path || path.join(process.cwd(), 'cdp-screenshots', `${label}-${Date.now()}.png`);
      const bytes   = await session.cdp.screenshot(outPath);
      return ok(`Screenshot saved: ${outPath} (${(bytes / 1024).toFixed(1)} KB)`);
    } catch (e) {
      return err(e.message);
    }
  },

  // ── cdp_dom_query ────────────────────────────────────────────────────────────
  async cdp_dom_query({ selector, properties = ['textContent', 'className', 'disabled'] }) {
    const connErr = await autoConnect();
    if (connErr) return err(connErr);
    const propsJson = JSON.stringify(properties);
    const expr = `(() => {
      const els = [...document.querySelectorAll(${JSON.stringify(selector)})];
      return els.slice(0, 30).map(el => {
        const result = { tagName: el.tagName.toLowerCase() };
        for (const p of ${propsJson}) {
          try { result[p] = el[p]; } catch (_) {}
        }
        return result;
      });
    })()`;
    try {
      const val = await session.cdp.eval(expr, false, 10000);
      if (!Array.isArray(val) || val.length === 0) {
        return ok(`No elements matching "${selector}"`);
      }
      return ok(`Found ${val.length} element(s) matching "${selector}":\n${JSON.stringify(val, null, 2)}`);
    } catch (e) {
      return err(e.message);
    }
  },

  // ── cdp_tauri_invoke ─────────────────────────────────────────────────────────
  async cdp_tauri_invoke({ command, args = {}, timeout_ms = 20000 }) {
    const connErr = await autoConnect();
    if (connErr) return err(connErr);
    // Build args object for Tauri v2 invoke (positional object)
    const argsJson = JSON.stringify(args);
    const expr = `
      (async () => {
        try {
          const invoke = window.__TAURI__?.core?.invoke || window.__TAURI__?.tauri?.invoke;
          if (!invoke) throw new Error('__TAURI__.core.invoke not found — is this a Tauri app?');
          const result = await invoke(${JSON.stringify(command)}, ${argsJson});
          return { ok: true, result };
        } catch (e) {
          return { ok: false, error: String(e) };
        }
      })()
    `;
    try {
      const val = await session.cdp.eval(expr, true, timeout_ms);
      if (val?.ok) {
        return ok(`invoke("${command}") succeeded:\n${JSON.stringify(val.result, null, 2)}`);
      } else {
        return ok(`invoke("${command}") returned error:\n${val?.error}`);
      }
    } catch (e) {
      return err(e.message);
    }
  },

  // ── cdp_click ────────────────────────────────────────────────────────────────
  async cdp_click({ selector, nth = 0, delay_ms = 200 }) {
    const connErr = await autoConnect();
    if (connErr) return err(connErr);
    const expr = `(() => {
      const els = [...document.querySelectorAll(${JSON.stringify(selector)})];
      const el = els[${nth}];
      if (!el) return { found: false };
      el.click();
      return { found: true, tag: el.tagName, text: el.textContent?.trim().slice(0, 60) };
    })()`;
    try {
      const val = await session.cdp.eval(expr);
      if (!val?.found) return ok(`No element at index ${nth} matching "${selector}"`);
      await sleep(delay_ms);
      return ok(`Clicked: <${val.tag}> "${val.text}"`);
    } catch (e) {
      return err(e.message);
    }
  },

  // ── cdp_type ─────────────────────────────────────────────────────────────────
  async cdp_type({ selector, text, nth = 0, trigger_input_event = true }) {
    const connErr = await autoConnect();
    if (connErr) return err(connErr);
    const expr = `(() => {
      const els = [...document.querySelectorAll(${JSON.stringify(selector)})];
      const el = els[${nth}];
      if (!el) return { found: false };
      // Trigger Vue/React reactive update
      const nativeInputValueSetter = Object.getOwnPropertyDescriptor(
        window.HTMLInputElement.prototype, 'value'
      )?.set || Object.getOwnPropertyDescriptor(
        window.HTMLTextAreaElement.prototype, 'value'
      )?.set;
      if (nativeInputValueSetter) nativeInputValueSetter.call(el, ${JSON.stringify(text)});
      else el.value = ${JSON.stringify(text)};
      if (${trigger_input_event}) {
        el.dispatchEvent(new Event('input',  { bubbles: true }));
        el.dispatchEvent(new Event('change', { bubbles: true }));
      }
      return { found: true, tag: el.tagName, value: el.value };
    })()`;
    try {
      const val = await session.cdp.eval(expr);
      if (!val?.found) return ok(`No element at index ${nth} matching "${selector}"`);
      return ok(`Typed into <${val.tag}>: "${val.value}"`);
    } catch (e) {
      return err(e.message);
    }
  },

  // ── cdp_wait_for ─────────────────────────────────────────────────────────────
  async cdp_wait_for({ expression, timeout_ms = 10000, poll_ms = 300 }) {
    const connErr = await autoConnect();
    if (connErr) return err(connErr);
    const deadline = Date.now() + timeout_ms;
    while (Date.now() < deadline) {
      try {
        const val = await session.cdp.eval(expression, false, 5000);
        if (val) return ok(`Condition met: ${JSON.stringify(val)}`);
      } catch (_) {}
      await sleep(poll_ms);
    }
    return err(`Timeout after ${timeout_ms}ms waiting for: ${expression}`);
  },
};

// ── MCP protocol (JSON-RPC 2.0 over stdio) ────────────────────────────────────
const TOOL_SCHEMAS = {
  cdp_connect: {
    description: 'Connect to a running Electron/Tauri app via Chrome DevTools Protocol. The app must be launched with --remote-debugging-port=PORT.',
    inputSchema: {
      type: 'object',
      properties: {
        host:         { type: 'string',  default: '127.0.0.1', description: 'CDP host (usually 127.0.0.1)' },
        port:         { type: 'integer', default: 9222,        description: 'CDP port (matches --remote-debugging-port value)' },
        target_index: { type: 'integer', default: 0,           description: 'Which page target to attach to (0 = first)' },
      },
    },
  },
  cdp_disconnect: {
    description: 'Close the current CDP connection.',
    inputSchema: { type: 'object', properties: {} },
  },
  cdp_status: {
    description: 'Check whether CDP is currently connected and to which target.',
    inputSchema: { type: 'object', properties: {} },
  },
  cdp_eval: {
    description: 'Evaluate a JavaScript expression in the connected app\'s renderer process and return the result.',
    inputSchema: {
      type: 'object',
      required: ['expression'],
      properties: {
        expression:    { type: 'string',  description: 'JavaScript to evaluate' },
        await_promise: { type: 'boolean', default: false, description: 'Set true if expression returns a Promise' },
        timeout_ms:    { type: 'integer', default: 12000 },
      },
    },
  },
  cdp_screenshot: {
    description: 'Capture a PNG screenshot of the app window and save it to disk.',
    inputSchema: {
      type: 'object',
      properties: {
        label:     { type: 'string', description: 'Label used in the auto-generated filename' },
        save_path: { type: 'string', description: 'Full path to save the PNG. If omitted, saves to cdp-screenshots/<label>-<timestamp>.png' },
      },
    },
  },
  cdp_dom_query: {
    description: 'Query DOM elements matching a CSS selector and return their properties.',
    inputSchema: {
      type: 'object',
      required: ['selector'],
      properties: {
        selector:   { type: 'string', description: 'CSS selector' },
        properties: { type: 'array',  items: { type: 'string' }, default: ['textContent', 'className', 'disabled'], description: 'DOM properties to read from each element' },
      },
    },
  },
  cdp_tauri_invoke: {
    description: 'Call a Tauri backend command via window.__TAURI__.core.invoke and return the result or error.',
    inputSchema: {
      type: 'object',
      required: ['command'],
      properties: {
        command:    { type: 'string', description: 'Tauri command name (e.g. "analyze_cleanup", "clean_items")' },
        args:       { type: 'object', description: 'Arguments object passed to invoke', default: {} },
        timeout_ms: { type: 'integer', default: 20000 },
      },
    },
  },
  cdp_click: {
    description: 'Simulate a click on the nth element matching a CSS selector.',
    inputSchema: {
      type: 'object',
      required: ['selector'],
      properties: {
        selector: { type: 'string' },
        nth:      { type: 'integer', default: 0, description: 'Zero-based index into the matched elements' },
        delay_ms: { type: 'integer', default: 200, description: 'Milliseconds to wait after click' },
      },
    },
  },
  cdp_type: {
    description: 'Type text into an input or textarea, triggering Vue/React reactive events.',
    inputSchema: {
      type: 'object',
      required: ['selector', 'text'],
      properties: {
        selector:            { type: 'string' },
        text:                { type: 'string', description: 'Text to set as the input value' },
        nth:                 { type: 'integer', default: 0 },
        trigger_input_event: { type: 'boolean', default: true, description: 'Fire input/change events so Vue/React updates state' },
      },
    },
  },
  cdp_wait_for: {
    description: 'Poll a JavaScript expression until it returns a truthy value or timeout.',
    inputSchema: {
      type: 'object',
      required: ['expression'],
      properties: {
        expression: { type: 'string',  description: 'JS expression that should eventually become truthy' },
        timeout_ms: { type: 'integer', default: 10000 },
        poll_ms:    { type: 'integer', default: 300, description: 'Polling interval in ms' },
      },
    },
  },
};

function mcpResponse(id, result) {
  return JSON.stringify({ jsonrpc: '2.0', id, result });
}
function mcpError(id, code, message) {
  return JSON.stringify({ jsonrpc: '2.0', id, error: { code, message } });
}

async function handleRequest(req) {
  const { id, method, params } = req;

  if (method === 'initialize') {
    return mcpResponse(id, {
      protocolVersion: '2024-11-05',
      capabilities: { tools: {} },
      serverInfo: { name: 'cdp-tester', version: '1.0.0' },
    });
  }

  if (method === 'notifications/initialized') return null;
  if (method === 'ping') return mcpResponse(id, {});

  if (method === 'tools/list') {
    return mcpResponse(id, {
      tools: Object.entries(TOOL_SCHEMAS).map(([name, schema]) => ({
        name,
        description: schema.description,
        inputSchema: schema.inputSchema,
      })),
    });
  }

  if (method === 'tools/call') {
    const { name, arguments: args = {} } = params || {};
    if (!tools[name]) return mcpError(id, -32601, `Unknown tool: ${name}`);
    try {
      const result = await tools[name](args);
      return mcpResponse(id, result);
    } catch (e) {
      return mcpResponse(id, { content: [{ type: 'text', text: `Unexpected error: ${e.message}` }], isError: true });
    }
  }

  return mcpError(id, -32601, `Method not found: ${method}`);
}

// ── Entry point ───────────────────────────────────────────────────────────────
const rl = readline.createInterface({ input: process.stdin, terminal: false });
rl.on('line', async line => {
  const trimmed = line.trim();
  if (!trimmed) return;
  let req;
  try { req = JSON.parse(trimmed); } catch { return; }
  try {
    const response = await handleRequest(req);
    if (response) process.stdout.write(response + '\n');
  } catch (e) {
    process.stdout.write(mcpError(req?.id ?? null, -32603, e.message) + '\n');
  }
});

process.on('SIGINT',  () => { if (session) session.cdp.close(); process.exit(0); });
process.on('SIGTERM', () => { if (session) session.cdp.close(); process.exit(0); });

process.stderr.write('[cdp-tester MCP] Ready. Waiting for connections...\n');
