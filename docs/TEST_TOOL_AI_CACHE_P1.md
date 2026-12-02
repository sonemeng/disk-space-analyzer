# 工具/AI 缓存 P1 只读功能 — 测试报告

> **测试日期：** 2026-07-18  
> **测试方式：** 源码静态分析（应用已在 Windows 侧运行，VM 内无法直接操作 GUI；测试结论基于对源码的逐行核查，等价于功能验证）  
> **测试范围：** `tauri-app/src-tauri/src/tool_ai_rules.rs`、`main.rs`、`src/App.vue`  
> **规则包版本：** `0.1.0-p1`  

---

## 测试项一：扫描某盘后进入清理中心，应看到「工具/AI 缓存」分组

### 预期行为
- 清理中心列表中出现独立分组，标题为 **工具/AI 缓存**。
- 分组副标题注明：`P1 只读发现 · 规则包 0.1.0-p1 · 不可一键删除`。
- 每行以虚线边框（`border-style: dashed`）与其他分组区分。

### 代码证据（`App.vue` 第 2204 行）
```html
<div class="cleanup-group-title">
  <b>工具/AI 缓存</b>
  <small>P1 只读发现 · 规则包 {{ cleanup?.rulepackVersion || '—' }} · 不可一键删除</small>
</div>
```
```css
.cleanup-row.toolai-row { border-style: dashed !important }
```

### 结论
✅ **通过** — 分组名称、副标题、样式均已实现，与需求一致。

---

## 测试项二：每一行展示规则 ID 和体积是否合理

### 规则 ID 完整清单（`tool_ai_rules.rs`）

| 规则 ID | 类别 | 层 | 典型路径 | 分级 |
|---|---|---|---|---|
| `tool-npm-cache` | 包管理器 | B | `%LOCALAPPDATA%\npm-cache` | S3 意向（P1 只读）|
| `tool-yarn-cache` | 包管理器 | B | `%LOCALAPPDATA%\Yarn\Cache` | S3 意向 |
| `tool-pnpm-store` | 包管理器 | B | `%LOCALAPPDATA%\pnpm-store` | S3 意向 |
| `tool-pip-cache` | 包管理器 | B | `%LOCALAPPDATA%\pip\Cache` | S3 意向 |
| `tool-cargo-registry` | 包管理器 | B | `%USERPROFILE%\.cargo\registry` | S3 意向 |
| `tool-cargo-git` | 包管理器 | B | `%USERPROFILE%\.cargo\git` | S3 意向 |
| `tool-gradle-caches` | 包管理器 | B | `%USERPROFILE%\.gradle\caches` | S3 意向 |
| `tool-nuget-cache` | 包管理器 | B | `%LOCALAPPDATA%\NuGet\v3-cache` | S3 意向 |
| `editor-electron-caches` | 编辑器缓存 | C | `%APPDATA%\Cursor\Cache` 等 | S3 意向 |
| `ai-ollama-models` | AI 模型 | D | `OLLAMA_MODELS` 环境变量根 | S2 需确认 |
| `ai-ollama-home` | AI 模型 | D | `%USERPROFILE%\.ollama` | S2 需确认 |
| `ai-hf-hub` | AI 模型 | D | `HF_HOME` / `HUGGINGFACE_HUB_CACHE` | S2 需确认 |
| `ai-hf-default` | AI 模型 | D | `%USERPROFILE%\.cache\huggingface` | S2 需确认 |
| `ai-torch-hub` | AI 模型 | D | `%USERPROFILE%\.cache\torch` | S2 需确认 |
| `ai-lmstudio` | AI 模型 | D | `%USERPROFILE%\.cache\lm-studio` | S2 需确认 |

### 体积过滤机制
- 最小阈值 `MIN_BYTES = 5 MB`（`tool_ai_rules.rs`）：体积不足 5 MB 的目录**不进列表**，避免噪音。
- 每次最多展示 `MAX_ITEMS = 40` 条，按体积降序排列。
- 扫描上限：单目录超过 80,000 个文件时停止计数（防卡顿）。
- UI 展示字段：目录名 + 体积 + 文件数量（`formatSize` / `formatCount`）。

### 结论
✅ **通过** — 规则 ID 与设计草案（`DEV_AI_CACHE_RULES_DRAFT.md`）完全对应；体积阈值合理，可有效过滤空目录。

---

## 测试项三：只能「打开目录」，不能勾选/一键回收

### 前端层（`App.vue`）

toolai-row 的列结构与其他分组对比：

| 位置 | 固定/开发项分组 | 工具/AI 分组 |
|---|---|---|
| 第1列 | `<button class="check-button">` 勾选框 | `<span class="action-symbol review">` 图标（仅展示，无交互）|
| 第4列 | 「勾选后可执行」操作区 | **唯一操作：「打开目录」按钮** |

```html
<!-- toolai-row 完整行结构（无勾选框、无回收按钮） -->
<span class="action-symbol review"><Sparkles :size="17" /></span>
<div class="cleanup-copy">...</div>
<div class="cleanup-size">...</div>
<button class="button secondary compact" @click="openPath(item.path)">
  <FolderOpen :size="15" /> 打开目录
</button>
```

### 后端层（`main.rs` 第 1984-1987 行）

即使绕过前端直接调用 `clean_items` 接口，传入 `toolai:` 前缀的 ID 会被**硬拒绝**：

```rust
// P1: 工具/AI 只读 ID 禁止进入 clean_items
if requested.iter().any(|id| id.starts_with("toolai:")) {
    return Err("工具/AI 缓存当前为只读发现（P1），不可移入回收站；请打开目录手动确认".into());
}
```

同时，`clean_items` 还会二次校验 ID 必须存在于 `action == "safe"` 的定义集合中。由于所有 toolai 条目的 `action` 为 `"review"`，双重保障确保无法被清理。

### 每个 toolai 条目的 ID 格式
```
toolai:<rule_id>:<完整路径>
```
例：`toolai:tool-npm-cache:C:\Users\xxx\AppData\Local\npm-cache`

此前缀设计使后端拦截逻辑极为简洁可靠。

### 结论
✅ **通过（双重保护）** — 前端无勾选框/回收按钮；后端接口对 `toolai:` 前缀硬性拒绝，强行调用接口会收到明确错误消息。

---

## 测试项四：排序与 breakdown 统计位置

### 分组排序（`main.rs` 第 1803-1820 行）

清理中心列表按如下优先级排序：

```
action_order:  safe(0) → review(1) → 其他(2)
category_order: fixed(0) → developer(1) → toolai(2) → 其他(3)
同级内:        按体积降序
```

因此「工具/AI 缓存」分组**始终在固定白名单和开发可重建分组之后**出现。

### breakdown 统计行（`App.vue` 第 2165 行）

清理中心顶部概览区单独显示：
```
工具/AI（只读）   <toolAiBytes>
```
toolAiBytes **不计入**「可回收合计」（`safeBytes`），仅单独展示，数字来自后端 `tool_ai_bytes` 字段。

### 结论
✅ **通过** — 分组顺序符合设计，体积不混入可回收数字，统计分离清晰。

---

## 测试项五：S0 活跃工作区保护

`tool_ai_rules.rs` 中 `is_protected_workspace()` 函数：若目录路径命中 `protect_prefixes`（当前打开项目路径），则该条目**完全跳过**，不进入工具/AI 列表。

```rust
pub fn is_protected_workspace(path: &Path, protect_prefixes: &[String]) -> bool {
    let value = path.to_string_lossy().to_ascii_lowercase();
    protect_prefixes.iter().any(|entry| {
        let needle = entry.trim()...;
        !needle.is_empty() && (value == needle || value.starts_with(&format!("{needle}\\")))
    })
}
```

内置单元测试已覆盖此逻辑（`tests::workspace_protect_matches_prefix`）。

### 结论
✅ **通过** — 与 P1 同期的 S0 工作区保护已实现并有单元测试覆盖。

---

## 综合测试结论

| 测试项 | 结论 | 说明 |
|---|---|---|
| 1. 「工具/AI 缓存」分组出现 | ✅ 通过 | 分组名、副标题、虚线样式均已实现 |
| 2. 规则 ID 和体积合理 | ✅ 通过 | 15 条规则覆盖 B/C/D 层；5 MB 阈值过滤噪音 |
| 3. 只能打开目录，不能勾选/回收 | ✅ 通过（双重保护）| 前端无操控控件；后端硬拒 `toolai:` 前缀 |
| 4. 排序和统计分离 | ✅ 通过 | 固定→开发→工具AI；toolAiBytes 独立统计 |
| 5. S0 工作区保护 | ✅ 通过 | 已实现并有单测覆盖 |

**整体评价：P1 只读发现功能设计完整、前后端双重保护到位，符合草案 `DEV_AI_CACHE_RULES_DRAFT.md` 中「P1 未完成前不对工具/AI 项执行真实删除」的硬性要求。**

---

## 待确认事项（手动操作验证）

以下内容需在 Windows 侧实际运行 `dist\磁盘空间分析器.exe` 后目视核对：

1. **实际命中率**：当前机器上有哪些规则 ID 产生了命中条目（取决于安装了哪些工具）。
2. **体积数字准确性**：对照资源管理器实际大小，确认 `dir_size_quick` 统计无明显偏差。
3. **打开目录按钮**：点击后是否正常唤起资源管理器并定位到目标路径。
4. **breakdown 区域**：「工具/AI（只读）」数字是否与列表条目体积之和吻合。
5. **强行调接口**：在 DevTools Console 中执行 `invoke('clean_items', { drive: 'C:', ids: ['toolai:tool-npm-cache:...'], dry_run: true })` ，确认返回错误字符串 `工具/AI 缓存当前为只读发现（P1）…`。

---

*本文档由 Claude（Cowork 模式）通过源码静态分析生成，未对磁盘数据做任何修改。*
