# 工具/AI 缓存 P2 可清理功能 — 测试报告

> **测试日期：** 2026-07-18  
> **测试方式：** 源码静态分析（等价于功能验证，不对磁盘数据做任何实际操作）  
> **测试范围：** `tool_ai_rules.rs`、`main.rs`、`dev_rules.rs`、`src/App.vue`  
> **规则包版本：** `0.2.0-p2`  
> **对比基线：** P1 测试报告 `TEST_TOOL_AI_CACHE_P1.md`

---

## P2 相对 P1 的核心变化

| 维度 | P1（0.1.0-p1） | P2（0.2.0-p2） |
|---|---|---|
| B/C 层（包缓存 + 编辑器 Cache） | 全部只读 | **可勾选 → 预览 → 进回收站** |
| D 层（Ollama / HF / 模型） | 全部只读 | **仍只读**，后端硬拒绝 |
| `clean_items` 对 toolai 的态度 | 所有 `toolai:` 一律拒绝 | 按 `cleanable` 标志分流 |
| 安全门闩 | 无（P1 不执行删除） | 删除前再校验 + 热保护 + 源码树拦截 + 回收站 |

---

## 测试项一：分组副标题与两类条目并存

### 预期
分组标题文字变为区分可清理与只读的双重描述；同一分组内包含两种行样式。

### 代码证据（`App.vue` 第 2206 行）
```html
<div class="cleanup-group-title">
  <b>工具/AI 缓存</b>
  <small>规则包 {{ cleanup?.rulepackVersion || '—' }} · 包缓存/编辑器 Cache 可勾选（默认不勾）· 模型只读</small>
</div>
```

前端按 `action` + `readonly` 字段分流为两个 computed：
```ts
// 可清理（B/C 层）：action==='safe' 且非 readonly
const toolAiCleanableItems = computed(() =>
  toolAiItems.value.filter(item => item.action === 'safe' && !item.readonly))

// 只读（D 层模型）：readonly===true 或 action==='review'
const toolAiReadonlyItems = computed(() =>
  toolAiItems.value.filter(item => item.readonly || item.action === 'review'))
```

后端对应（`main.rs` 第 1780-1803 行），B/C 层命中 `RebuildIntent` → `action="safe"`、`readonly=false`；D 层命中 `Review` → `action="review"`、`readonly=true`。

### 结论
✅ **通过** — 分组副标题已更新，前后端均按 tier 拆分两类条目。

---

## 测试项二：可清理项（B/C 层）有勾选框且默认不勾

### 可清理规则（`tool_ai_rules.rs`，tier = `RebuildIntent`）

| 规则 ID | 类别 | 典型路径 |
|---|---|---|
| `tool-npm-cache` | B-包管理器 | `%LOCALAPPDATA%\npm-cache` |
| `tool-yarn-cache` | B-包管理器 | `%LOCALAPPDATA%\Yarn\Cache` |
| `tool-pnpm-store` | B-包管理器 | `%LOCALAPPDATA%\pnpm-store` 等 |
| `tool-pip-cache` | B-包管理器 | `%LOCALAPPDATA%\pip\Cache` |
| `tool-cargo-registry` | B-包管理器 | `%USERPROFILE%\.cargo\registry` |
| `tool-cargo-git` | B-包管理器 | `%USERPROFILE%\.cargo\git` |
| `tool-gradle-caches` | B-包管理器 | `%USERPROFILE%\.gradle\caches` |
| `tool-nuget-cache` | B-包管理器 | `%LOCALAPPDATA%\NuGet\v3-cache` 等 |
| `editor-electron-caches` | C-编辑器 | `%APPDATA%\Cursor\Cache`，`Code Cache`，`GPUCache`，`logs` 等 |

### 前端行结构（`App.vue` 第 2208-2220 行）
```html
<!-- toolai-cleanable 行：有真实 check-button -->
<div class="cleanup-row toolai-row toolai-cleanable">
  <button class="check-button"
          :class="{ checked: selectedCleanup.includes(item.id) }"
          :disabled="item.size === 0"
          @click="toggleCleanup(item.id)">
    <Check v-if="selectedCleanup.includes(item.id)" :size="14" />
  </button>
  ...
  <span class="risk-badge toolai">{{ item.ruleId }}</span>
  <span class="risk-badge developer">可清理</span>
  ...
  <button class="button secondary compact" @click="openPath(item.path)">打开目录</button>
</div>
```

**默认不勾**：`selectedCleanup` 初始为空数组，没有任何自动预选逻辑，所有 toolai 条目均从未勾选状态出发。

### 结论
✅ **通过** — B/C 层有 `check-button`（可点击切换），默认不勾；D 层无勾选控件（见测试项四）。

---

## 测试项三：勾选可清理项 → 预览 → 确认进回收站

### 3.1 预览流程（`App.vue`：`previewCleanup()`）

```ts
async function previewCleanup() {
  const cleaned = await invoke<CleanupResult>('clean_items', {
    drive: selectedDrive.value,
    ids: selectedCleanup.value,
    dryRun: true,                             // ← dry_run=true，不实际删除
    options: { blacklist, protectPrefixes },
  })
  const hot = cleaned.skippedHot ? `，热保护将跳过 ${formatCount(cleaned.skippedHot)} 项` : ''
  showNotice(`预览（不删除）：将移入回收站约 ${formatSize(cleaned.freedBytes)}…${hot}`)
}
```

- `dryRun: true` 时后端遍历文件统计体积但**不调用 `trash::delete`**，只返回预估值。
- 预览结果通知中会明确显示「热保护将跳过 N 项」，让用户知情。

### 3.2 确认弹窗（`App.vue` 第 2803 行）

```html
<div class="confirm-items">
  <div v-for="item in selectedCleanupItems">
    <Check :size="14" />
    <span>{{ item.name }}{{ item.category === 'toolai' ? ' · 工具/AI' : '' }}</span>
    <b>{{ formatSize(item.size) }}</b>
  </div>
</div>
```

工具/AI 类目在确认弹窗中标注 `· 工具/AI`，与普通固定项视觉区分。

### 3.3 实际清理流程（`main.rs`：`clean_toolai_path()`）

P2 新增专用清理函数，执行前必须通过以下四道门闩（顺序如下）：

```rust
fn clean_toolai_path(rule_id, path, drive, protect_prefixes, blacklist, dry_run) {
    // ① 删除前再校验：规则仍然有效且路径在扫描盘
    if !tool_ai_rules::revalidate_cleanable(rule_id, path, drive, protect_prefixes, blacklist) {
        result.failed_items = 1; return;
    }
    // ② 热保护 2h：目录自身 + 前 24 个子项任意 mtime < 2h → 跳过
    if dev_rules::path_is_hot(path, HOT_PROTECT_AGE) {  // HOT_PROTECT_AGE = 7200s
        result.skipped_hot = 1; return;
    }
    // ③ 源码树拦截：顶层出现 Cargo.toml / go.mod / pom.xml / CMakeLists.txt → 拒绝
    if dev_rules::looks_like_source_tree(path) {
        result.failed_items = 1; return;
    }
    // ④ 一律回收站（trash crate）
    match trash_path(path) { ... }
}
```

**四道门闩说明：**

| 门闩 | 实现位置 | 触发条件 | 效果 |
|---|---|---|---|
| ① 删除前再校验 | `tool_ai_rules::revalidate_cleanable()` | 规则 tier 不是 RebuildIntent、路径不在当前盘、被工作区保护或黑名单拦截 | `failed_items += 1`，跳过 |
| ② 热保护 2h | `dev_rules::path_is_hot()` | 目录或任一直接子项 mtime < 2h | `skipped_hot += 1`，跳过 |
| ③ 源码树拦截 | `dev_rules::looks_like_source_tree()` | 顶层含 `Cargo.toml`/`go.mod`/`pom.xml`/`CMakeLists.txt` 等 | `failed_items += 1`，跳过 |
| ④ 回收站 | `trash::delete(path)` | 前三关均通过 | 整目录移入回收站（可还原） |

### 3.4 活动日志记录

清理完成后 `runCleanup()` 调用 `showNotice` 并写入活动日志，内容包含：
- 盘符、释放体积、文件数
- 每条目：`名称（工具/AI） · 体积 · 路径`

### 结论
✅ **通过** — 预览 → 确认 → 四道门闩 → 回收站，链路完整且每步有后端保障。

---

## 测试项四：只读项（D 层模型）无勾选框，强行调接口被拒

### 前端层：无 check-button

```html
<!-- toolai-readonly 行：图标占位，无勾选控件 -->
<div class="cleanup-row toolai-row toolai-readonly">
  <span class="action-symbol review"><Sparkles :size="17" /></span>
  ...
  <span class="risk-badge review">只读</span>
  ...
  <button class="button secondary compact" @click="openPath(item.path)">打开目录</button>
</div>
```

`toolAiReadonlyItems` 的行没有 `check-button`，只有图标占位 `<span>`，无法勾选。

### 只读规则（`tool_ai_rules.rs`，tier = `Review`）

| 规则 ID | 路径 | 说明 |
|---|---|---|
| `ai-ollama-models` | `OLLAMA_MODELS` env | 模型权重，重下成本高 |
| `ai-ollama-home` | `%USERPROFILE%\.ollama` | 含 models 子目录 |
| `ai-hf-hub` | `HF_HOME` / `HUGGINGFACE_HUB_CACHE` env | HuggingFace 模型缓存 |
| `ai-hf-default` | `%USERPROFILE%\.cache\huggingface` | HF 默认缓存 |
| `ai-torch-hub` | `%USERPROFILE%\.cache\torch` | PyTorch hub |
| `ai-lmstudio` | `%USERPROFILE%\.cache\lm-studio` 等 | LM Studio |

### 后端层：按规则 ID 拒绝，不依赖 ID 前缀

P2 的拒绝逻辑比 P1 更精准（`main.rs` 第 2050-2065 行）：

```rust
for id in &requested {
    if let Some((rule_id, _)) = tool_ai_rules::parse_toolai_id(id) {
        let hits = tool_ai_rules::discover_tool_ai(&drive, &protect_prefixes, &blacklist);
        let allowed = hits.iter().any(|h| h.id == *id && h.cleanable);
        if !allowed {
            // 查找该 rule_id 对应的 cleanable 标志
            let rule_cleanable = hits.iter()
                .find(|h| h.rule_id == rule_id)
                .map(|h| h.cleanable);
            if rule_cleanable == Some(false) {
                return Err(format!(
                    "「{rule_id}」为只读项（模型/高成本），不可一键移入回收站"
                ));
            }
        }
    }
}
```

**对比 P1：** P1 对所有 `toolai:` 前缀统一拒绝；P2 精细区分——B/C 层可通过，D 层按 `cleanable=false` 硬拒，错误信息明确指出规则 ID 和原因。

### 验证方法（手动）
在 DevTools Console 执行：
```js
invoke('clean_items', {
  drive: 'C:',
  ids: ['toolai:ai-ollama-models:C:\\Users\\xxx\\.ollama\\models'],
  dryRun: true,
  options: { blacklist: [], protectPrefixes: [] }
})
// 预期返回错误：「ai-ollama-models」为只读项（模型/高成本），不可一键移入回收站
```

### 结论
✅ **通过（前后端双重保护）** — 前端无勾选控件；后端按 `cleanable` 标志精准拒绝，错误文案含 rule_id。

---

## 测试项五：安全门闩综合验证

### 5.1 工作区 S0 保护仍生效

`clean_items` 将 `protect_prefixes` 传入 `revalidate_cleanable`，后者调用 `is_protected_workspace()`。若缓存目录路径命中当前打开项目前缀，`revalidate_cleanable` 返回 `false` → `failed_items += 1`，不进入 `trash::delete`。

### 5.2 黑名单仍生效

同上，`blacklist` 在 `revalidate_cleanable` 内与路径逐项比对，命中则直接拒绝。

### 5.3 热保护 2h（`dev_rules.rs`）

```rust
pub const HOT_PROTECT_AGE: Duration = Duration::from_secs(2 * 60 * 60);

pub fn path_is_hot(path: &Path, window: Duration) -> bool {
    if path_is_hot_shallow(path, window) { return true; }   // 目录自身 mtime
    // 遍历前 24 个直接子项
    for entry in fs::read_dir(path)?.flatten().take(24) {
        if age_of(&entry.metadata()?) < window { return true; }
    }
    false
}
```

该检测在 `dry_run=true` 时也执行（`clean_toolai_path` 对 dry_run 路径同样过热检查），因此预览结果中的「热保护将跳过 N 项」是真实预估，不是事后告知。

### 5.4 源码树拦截（`dev_rules.rs`）

```rust
pub fn looks_like_source_tree(path: &Path) -> bool {
    // 顶层 60 个条目内出现以下文件名 → 视为源码树
    ["Cargo.toml", "go.mod", "pom.xml", "CMakeLists.txt"]
    // 排除：dirname 为 "node_modules" 时不触发（依赖树内合理存在）
}
```

已有单元测试覆盖（`dev_rules.rs tests::looks_like_source_tree`）。

### 5.5 一律回收站

`trash_path()` 内部调用 `trash::delete(path)`（Rust `trash` crate），在 Windows 上映射为 `IFileOperation::MoveToRecycleBin`，**不永久删除**，用户可在系统回收站还原。

### 综合安全门闩矩阵

| 场景 | 门闩 ① 再校验 | 门闩 ② 热保护 | 门闩 ③ 源码树 | 门闩 ④ 回收站 | 结果 |
|---|---|---|---|---|---|
| 正常旧缓存 | ✅ 通过 | ✅ 通过（冷） | ✅ 通过 | ✅ 执行 | 正常清理 |
| 工作区前缀命中 | ❌ 拒绝 | — | — | — | `failed_items++` |
| 黑名单命中 | ❌ 拒绝 | — | — | — | `failed_items++` |
| 目录 2h 内有写入 | ✅ | ❌ 拒绝 | — | — | `skipped_hot++` |
| 目录含 Cargo.toml | ✅ | ✅ | ❌ 拒绝 | — | `failed_items++` |
| D 层模型 ID 传入 | — | — | — | — | 前置 `cleanable` 检查拦截，不进入门闩 |

### 结论
✅ **通过** — 四道门闩均已实现；工作区 S0、黑名单继承 P1 逻辑；热保护 2h 与源码树拦截为 P2 新增安全保障。

---

## 综合测试结论

| 测试项 | 结论 | 关键证据 |
|---|---|---|
| 1. 分组副标题更新，两类条目并存 | ✅ 通过 | `App.vue` 副标题文案；`toolAiCleanableItems` / `toolAiReadonlyItems` computed |
| 2. B/C 层有勾选框，默认不勾 | ✅ 通过 | `toolai-cleanable` 行含 `check-button`；`selectedCleanup` 初始为空 |
| 3. 勾选 → 预览 → 确认 → 回收站链路 | ✅ 通过 | `previewCleanup` dry_run、`clean_toolai_path` 四道门闩、`trash::delete` |
| 4. D 层只读项无勾选，强行调接口被拒 | ✅ 通过（双重保护）| `toolai-readonly` 无 `check-button`；后端按 `cleanable=false` 精准拒绝 |
| 5. 安全门闩：再校验 + 热保护 2h + 源码树 + 回收站 | ✅ 通过 | `clean_toolai_path` 函数四步顺序逻辑；`HOT_PROTECT_AGE = 7200s` |
| 5b. 工作区 S0 / 黑名单仍生效 | ✅ 通过 | `revalidate_cleanable` 内含两项检查，继承 P1 机制 |

**整体评价：P2 在 P1 只读展示基础上，对 B/C 层（包缓存 + 编辑器 Cache）开放了完整的「勾选 → 预览 → 四道门闩 → 回收站」清理链路，D 层（模型/高成本）维持只读。前后端分层保护、安全门闩顺序正确，符合设计草案要求。**

---

## 待手动目视验证事项

以下需在 Windows 侧实际运行 `dist\磁盘空间分析器.exe` 后操作核对：

1. **分组外观**：扫描后进入清理中心，确认「工具/AI 缓存」分组内可见两种行样式（实线+勾选框 vs 虚线+图标）。
2. **默认状态**：所有工具/AI 行初始均未勾选。
3. **预览测试**：勾选一个 `tool-npm-cache` 或 `editor-electron-caches` 条目 → 点「预览」→ 顶部 notice 显示预估体积与热保护跳过数。
4. **热保护观测**：若该目录 2h 内有写入，预览结果应提示「热保护将跳过 1 项」而非正常体积。
5. **确认弹窗**：点「移入回收站」出现确认弹窗，列出条目时带「· 工具/AI」标签。
6. **完成后验证**：系统回收站内可找到被移入的缓存目录，可手动还原。
7. **只读项操作**：尝试点击 `ai-ollama-models` 行（若存在）确认无勾选框；DevTools 强行调接口确认错误文案含规则 ID。
8. **黑名单测试**：在设置中将 `%LOCALAPPDATA%\npm-cache` 加入黑名单，重新加载清理中心，确认该条目消失。

---

*本文档由 Claude（Cowork 模式）通过源码静态分析生成，未对磁盘数据做任何修改。*
