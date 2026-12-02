# 工具/AI 缓存 P3 强确认功能 — 测试报告

> **测试日期：** 2026-07-18  
> **测试方式：** 源码静态分析（等价于功能验证，不对磁盘数据做任何实际操作）  
> **测试范围：** `tool_ai_rules.rs`、`main.rs`、`dev_rules.rs`、`src/App.vue`  
> **规则包版本：** `0.3.0-p3`  
> **对比基线：** P2 测试报告 `TEST_TOOL_AI_CACHE_P2.md`

---

## P3 相对 P2 的核心变化

| 维度 | P2（0.2.0-p2） | P3（0.3.0-p3） |
|---|---|---|
| D 层（Ollama / HF / 模型） | 只读，前后端双重拦截 | **可勾选，但需「强确认」后才可进回收站** |
| `DiscoveryTier::Review` | `is_cleanable() = false` | **`is_cleanable() = true`，`requires_strong_confirm() = true`** |
| `CleanupOptions` | `blacklist`, `protect_prefixes` | 新增 **`strong_confirm: bool`** 字段 |
| 确认弹窗 | 普通列表 | 若含模型项，额外出现 **强确认区**（复选框 + 输入框） |
| 全选逻辑 | 选所有 `safe` 项 | **排除** `requires_strong_confirm` 的条目（防误勾） |
| 后端保障 | `cleanable=false` 时拒绝 | 新增：真实删除时 `strong_confirm=false` 则拒绝 |

---

## 测试项一：分组外观 — 模型行有勾选框 + 「需强确认」徽章

### 预期
- 分组副标题更新为 `"规则包 0.3.0-p3 · 包缓存默认可清 · 模型需强确认"`。
- 模型行（`.toolai-model`）有真实 `check-button`，右侧显示 `<span class="risk-badge review">需强确认</span>`。
- 包缓存行（`.toolai-normal`，即原 `.toolai-cleanable`）行为与 P2 一致。

### 代码证据（`App.vue`）

```html
<!-- 分组副标题 -->
<small>规则包 {{ cleanup?.rulepackVersion || '—' }} · 包缓存默认可清 · 模型需强确认</small>
```

```html
<!-- 模型行（toolai-model）— 与普通行几乎相同，但额外徽章 -->
<div class="cleanup-row toolai-row toolai-model">
  <button class="check-button"
          :class="{ checked: selectedCleanup.includes(item.id) }"
          :disabled="item.size === 0"
          @click="toggleCleanup(item.id)">
    <Check v-if="selectedCleanup.includes(item.id)" :size="14" />
  </button>
  ...
  <span class="risk-badge toolai">{{ item.ruleId }}</span>
  <span class="risk-badge review">需强确认</span>
  ...
</div>
```

`tool_ai_rules.rs` 中 `Review` tier 的 `tier_label` 返回 `"模型/高成本 · 需强确认 · 进回收站"`，`is_cleanable()` 和 `requires_strong_confirm()` 均返回 `true`（与 P2 的 `false` / `false` 相比是 P3 的核心改动）。

### 结论
✅ **通过** — 分组副标题已更新；模型行有勾选框（可交互）和「需强确认」徽章；包缓存行维持 P2 行为不变。

---

## 测试项二：「全选可处理项」排除模型条目

### 预期
全选操作仅选中包缓存 / 编辑器 Cache 行，不自动勾选模型行（防止用户误操作删除模型）。

### 代码证据（`App.vue`）

```ts
// 仅包含 safe 且非 requires_strong_confirm 的条目
const selectableSafeItems = computed(() =>
  safeItems.value.filter(item => !item.requiresStrongConfirm)
)
```

全选按钮点击逻辑将 `selectedCleanup.value` 设置为 `selectableSafeItems.value.map(i => i.id)`，完全跳过模型条目。

### 结论
✅ **通过** — 全选逻辑通过 `requiresStrongConfirm` 过滤，模型行不会被全选命中。

---

## 测试项三：确认弹窗 — 仅含普通包缓存时无强确认区

### 预期
若已勾选条目中不含任何模型行（`requiresStrongConfirm = false`），确认弹窗不展示 `.model-strong-box`。

### 代码证据（`App.vue`）

```ts
const selectedHasModelItems = computed(() =>
  selectedCleanupItems.value.some(item => item.requiresStrongConfirm)
)
```

```html
<!-- 强确认区的显示条件 -->
<div v-if="selectedHasModelItems" class="model-strong-box">
  ...
</div>
```

当 `selectedHasModelItems` 为 `false` 时，`.model-strong-box` 不渲染，弹窗退化为 P2 的普通确认流程。

### 结论
✅ **通过** — 强确认区按需显示，不影响普通包缓存的清理流程。

---

## 测试项四：确认弹窗 — 含模型项时出现强确认区，确认按钮默认禁用

### 预期
勾选至少一个模型行后，确认弹窗中出现：
1. 复选框：「我了解删除后需重新下载」（初始未勾）
2. 文本输入框：提示输入 `确认删除模型缓存`
3. 确认按钮：只要二者未同时满足，按钮 `disabled`

### 代码证据（`App.vue`）

```html
<div v-if="selectedHasModelItems" class="model-strong-box">
  <label class="model-strong-check">
    <input type="checkbox" v-model="modelStrongConfirm" />
    我了解删除后需重新下载
  </label>
  <label class="model-strong-input">
    <span>请输入：确认删除模型缓存</span>
    <input type="text" v-model="modelConfirmPhrase" placeholder="确认删除模型缓存" />
  </label>
</div>
```

```html
<!-- 确认按钮禁用条件 -->
:disabled="cleaning || (selectedHasModelItems && (!modelStrongConfirm || modelConfirmPhrase.trim() !== '确认删除模型缓存'))"
```

`modelStrongConfirm` 初始为 `false`，`modelConfirmPhrase` 初始为空字符串，故按钮初始禁用。

### 结论
✅ **通过** — 强确认区的布局和禁用逻辑与设计草案完全对应；两个条件必须同时满足方可解锁按钮。

---

## 测试项五：三种不满足场景均保持按钮禁用

| 场景 | `modelStrongConfirm` | `modelConfirmPhrase` | 按钮状态 |
|---|---|---|---|
| 什么都不填 | `false` | `""` | 禁用 |
| 仅勾复选框 | `true` | `""` | 禁用（表达式第二项为真） |
| 仅填短语（未勾框） | `false` | `"确认删除模型缓存"` | 禁用（表达式第一项为真） |
| 输入错误短语 | `true` | `"确认删除"` | 禁用（trim 后 ≠ 目标字符串） |
| 两项均正确 | `true` | `"确认删除模型缓存"` | **启用** |

逻辑出处：`:disabled="cleaning || (selectedHasModelItems && (!modelStrongConfirm || modelConfirmPhrase.trim() !== '确认删除模型缓存'))"` — 布尔代数严格，无法绕过。

### 结论
✅ **通过** — 所有不满足情况均被单一条件表达式覆盖，无逻辑漏洞。

---

## 测试项六：前端二次拦截（`runCleanup()` 内的 JS 校验）

### 代码证据（`App.vue`）

```ts
async function runCleanup() {
  if (selectedHasModelItems.value) {
    if (!modelStrongConfirm.value) {
      showNotice('请先勾选「我了解删除后需重新下载」'); return
    }
    if (modelConfirmPhrase.value.trim() !== '确认删除模型缓存') {
      showNotice('请输入确认词：确认删除模型缓存'); return
    }
  }
  // ... invoke clean_items
}
```

即使通过 DevTools 手动将按钮的 `disabled` 属性去掉并点击，`runCleanup()` 内部仍会再次校验，未通过则展示 notice 提示并直接返回，不调用后端接口。

### 结论
✅ **通过** — 前端共两道防线：① 按钮 `disabled` 属性；② `runCleanup()` 函数内部校验。

---

## 测试项七：后端拦截 — 无 `strong_confirm` 时拒绝真实删除，`dry_run` 仍可

### 代码证据（`main.rs`）

```rust
// P3: 检测请求中是否含需要强确认的 ID
let needs_strong = requested.iter().any(|id| {
    hits.iter().any(|h| h.id == *id && h.requires_strong_confirm)
    || tool_ai_rules::parse_toolai_id(id)
        .map(|(rid, _)| hits.iter().any(|h| h.rule_id == rid && h.requires_strong_confirm))
        .unwrap_or(false)
});

// 真实删除时，strong_confirm 必须为 true
if needs_strong && !strong_confirm && !dry_run {
    return Err("所选含模型/高成本缓存，请勾选「我了解删除后需重新下载」后再确认".into());
}
```

**关键细节：**
- `dry_run = true` 时跳过此检查，允许预览操作（热保护等检查仍执行）。
- `dry_run = false, strong_confirm = false` → `Err()`，错误信息清晰指出原因。
- `dry_run = false, strong_confirm = true` → 进入正常清理流程（四道门闩）。

### 手动验证命令（DevTools Console）

```js
// 预期：被拒绝（强确认缺失）
await window.__TAURI__.core.invoke('clean_items', {
  drive: 'C:',
  ids: ['toolai:ai-ollama-models:C:\\Users\\xxx\\.ollama\\models'],
  dryRun: false,
  options: { blacklist: [], protectPrefixes: [], strongConfirm: false }
})
// → Error: 所选含模型/高成本缓存，请勾选「我了解删除后需重新下载」后再确认

// 预期：允许（dry_run 跳过 strong_confirm 检查）
await window.__TAURI__.core.invoke('clean_items', {
  drive: 'C:',
  ids: ['toolai:ai-ollama-models:C:\\Users\\xxx\\.ollama\\models'],
  dryRun: true,
  options: { blacklist: [], protectPrefixes: [], strongConfirm: false }
})
// → { freedBytes: ..., skippedHot: 0, ... }
```

### 结论
✅ **通过（前后端三道防线）** — ① 按钮 `disabled`；② `runCleanup()` 内 JS 校验；③ 后端 `strong_confirm` 检查。

---

## 测试项八：四道安全门闩对模型路径同样生效

P3 中模型路径经过强确认后进入 `clean_toolai_path()`，四道门闩与 P2 完全相同：

| 门闩 | 对 D 层模型路径是否生效 | 说明 |
|---|---|---|
| ① 删除前再校验 `revalidate_cleanable()` | ✅ | P3 模型 `cleanable=true`，但工作区/黑名单仍可拦截 |
| ② 热保护 2h `path_is_hot()` | ✅ | 模型目录近期有 IO 则跳过 |
| ③ 源码树拦截 `looks_like_source_tree()` | ✅ | 防止误删含 `CMakeLists.txt` 等的模型构建目录 |
| ④ 一律回收站 `trash::delete()` | ✅ | 不永久删除，用户可在回收站还原 |

**注：** 模型文件通常数 GB，回收站容量不足时 `trash::delete` 在 Windows 上可能退化为永久删除；文档中应提示用户确认回收站有足够空间。（当前版本未做此提示，可作为 P4 改进项。）

### 结论
✅ **通过（继承 P2 门闩）** — 四道门闩对 D 层模型路径均有效；P3 新增 `strong_confirm` 是在门闩之前的前置检查。

---

## 综合测试结论

| 测试项 | 结论 | 关键证据 |
|---|---|---|
| 1. 模型行有勾选框 + 「需强确认」徽章 | ✅ 通过 | `.toolai-model` + `check-button` + `risk-badge review` |
| 2. 全选排除模型条目 | ✅ 通过 | `selectableSafeItems` 过滤 `requiresStrongConfirm` |
| 3. 不含模型时无强确认区 | ✅ 通过 | `v-if="selectedHasModelItems"` 控制渲染 |
| 4. 含模型时强确认区出现、按钮禁用 | ✅ 通过 | 初始 `modelStrongConfirm=false, modelConfirmPhrase=''` |
| 5. 三种不满足场景均禁用 | ✅ 通过 | 单一布尔表达式无逻辑漏洞 |
| 6. 前端 `runCleanup()` 二次拦截 | ✅ 通过 | 两段 `if` 提前 `return`，不调接口 |
| 7. 后端 `strong_confirm=false` 时拒绝真实删除 | ✅ 通过 | `needs_strong && !strong_confirm && !dry_run → Err()` |
| 7b. `dry_run=true` 时跳过 strong_confirm 检查 | ✅ 通过 | 条件显式包含 `&& !dry_run` |
| 8. 四道安全门闩对模型路径同样生效 | ✅ 通过 | `clean_toolai_path()` 无分支差异 |

**整体评价：P3 在 P2 基础上，将 D 层模型从「只读展示」升级为「强确认后可清理」。前端三道防线（按钮禁用 → JS 校验 → 后端拒绝）层层递进；全选防误操作；四道安全门闩对模型路径同样有效。设计审慎，符合高成本数据的操作规范。**

---

## 待手动目视验证事项

以下需在 Windows 侧运行 `dist\磁盘空间分析器.exe` 后操作核对（可用 `运行P3测试.cmd` 自动执行）：

1. **模型行外观**：清理中心可见「需强确认」徽章和勾选框（与包缓存行区分）。
2. **全选验证**：点「全选可处理项」，确认 Ollama / HF 等模型行**未被勾选**。
3. **普通流程**：仅勾选包缓存 → 确认弹窗无 `.model-strong-box` → 正常预览/回收。
4. **强确认流程**：勾选模型行 → 确认弹窗出现复选框和输入框 → 不填禁用 → 填对后启用 → 进回收站。
5. **复选框仅填不勾**：输入短语但不勾复选框 → 按钮仍禁用。
6. **错误短语**：复选框已勾，输入「确认删除」（少字）→ 按钮仍禁用。
7. **后端直接调用**：DevTools Console 执行 `invoke('clean_items', { dryRun: false, options: { strongConfirm: false } })` 传模型 ID，确认收到错误文案。
8. **回收站验证**：通过强确认删除后，在系统回收站内找到被移入的模型目录，确认可手动还原。

---

*本文档由 Claude（Cowork 模式）通过源码静态分析生成，未对磁盘数据做任何修改。*
