# CDP Tester MCP — 安装与使用指南

## 是什么

`cdp-tester-mcp.js` 是一个 MCP 服务器，让 Claude 可以直接通过 Chrome DevTools Protocol
（CDP）连接并控制任何以 `--remote-debugging-port` 启动的 Electron / Tauri 应用，
无需再手动运行测试脚本。

## 暴露给 Claude 的工具

| 工具 | 作用 |
|---|---|
| `cdp_connect` | 连接到指定 host:port 的 CDP 端点 |
| `cdp_disconnect` | 断开连接 |
| `cdp_status` | 查看当前连接状态 |
| `cdp_eval` | 在应用渲染进程中执行任意 JavaScript |
| `cdp_screenshot` | 截图并保存到磁盘 |
| `cdp_dom_query` | 用 CSS selector 查询 DOM 元素及其属性 |
| `cdp_tauri_invoke` | 调用 Tauri 后端命令（`invoke`） |
| `cdp_click` | 点击指定 selector 的元素 |
| `cdp_type` | 向输入框注入文字（自动触发 Vue/React 响应式事件） |
| `cdp_wait_for` | 轮询 JS 表达式直到返回真值 |

## 安装（一次性）

### 1. 安装依赖

```powershell
# 在本项目目录执行（已有 ws 则跳过）
cd "C:\Users\Administrator\Desktop\磁盘空间分析器"
npm install ws
```

### 2. 添加到 Claude Desktop 配置

打开配置文件：
```
%APPDATA%\Claude\claude_desktop_config.json
```

添加以下内容（注意路径用双反斜杠）：
```json
{
  "mcpServers": {
    "cdp-tester": {
      "command": "node",
      "args": ["C:\\Users\\Administrator\\Desktop\\磁盘空间分析器\\cdp-tester-mcp.js"]
    }
  }
}
```

### 3. 重启 Claude Desktop

重启后在左下角工具列表可以看到 `cdp-tester` 的 10 个工具。

---

## 使用示例

### 直接测试（无需脚本）

1. 启动应用（带调试端口）：
   ```powershell
   .\dist\磁盘空间分析器.exe --remote-debugging-port=9222
   ```

2. 在应用里完成扫描 → 进入清理中心

3. 直接告诉 Claude：
   > 连接 127.0.0.1:9222，测试 P4 的编辑器缓存扩充功能，
   > 检查 editor-electron-caches 命中情况并截图

Claude 会自动调用 `cdp_connect` → `cdp_eval` → `cdp_tauri_invoke` →
`cdp_screenshot` → 返回测试结论，**全程不需要你手动跑任何脚本**。

### 常用一句话指令

```
连接 127.0.0.1:9222 → 截图当前页面
连接后查询 .toolai-cleanable 有几行
调 analyze_cleanup，drive=C:，看 editor-electron-caches 命中了哪些路径
勾选第一个 editor-electron 行，然后点预览，看 notice 显示什么
```

---

## 注意事项

- MCP 服务器维持一条持久 WebSocket 连接，同一 Claude 会话内无需重复 connect
- `cdp_eval` 支持异步表达式，设 `await_promise: true` 即可
- `cdp_type` 会触发 Vue 的 reactive 更新（使用 `HTMLInputElement.prototype.value` setter），
  直接赋值 `el.value = ...` 对 Vue 无效，这里已处理好
- 截图默认存到 `cdp-screenshots/<label>-<timestamp>.png`，
  可通过 `save_path` 指定自定义路径
- 如果应用重启，需要重新调 `cdp_connect`

---

## 故障排查

| 症状 | 原因 | 解决 |
|---|---|---|
| `Cannot reach CDP at 127.0.0.1:9222` | 应用未以调试模式启动 | 加 `--remote-debugging-port=9222` 参数 |
| `__TAURI__.core.invoke not found` | 连接了普通网页而非 Tauri 应用 | 检查 target_index 参数 |
| `cdp_type` 后 Vue 状态未更新 | 某些框架需要额外事件 | 在 expression 里手动 dispatch `input` 事件 |
| MCP 工具列表没出现 | 配置文件路径有误 / 未重启 | 检查 JSON 格式，重启 Claude Desktop |
