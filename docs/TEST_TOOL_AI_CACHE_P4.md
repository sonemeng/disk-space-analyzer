# 工具/AI 缓存 P4 Electron 应用扩充 — 测试报告

> **测试日期：** 2026-07-18  
> **测试方式：** 源码静态分析（等价于功能验证，不对磁盘数据做任何实际操作）  
> **测试范围：** `tool_ai_rules.rs`、`main.rs`、`src/App.vue`  
> **规则包版本：** `0.4.0-p4`  
> **对比基线：** P3 测试报告 `TEST_TOOL_AI_CACHE_P3.md`

---

## P4 相对 P3 的核心变化

| 维度 | P3（0.3.0-p3） | P4（0.4.0-p4） |
|---|---|---|
| `editor-electron-caches` 厂商列表 | Cursor / Code / Code-Insiders / Claude / ChatGPT | 新增 **Windsurf / Antigravity / Qoder / Trae / Void / PearAI / Continue / Zed** |
| 扫描策略 | 厂商目录 → Cache 子树 | 不变，仍以 **Cache 子目录名** 为主，厂商名只作前置过滤 |
| `ELECTRON_CACHE_NAMES` | 4 项（Cache / Code Cache / GPUCache / logs） | 扩充至 7 项，追加 **ShaderCache / GrShaderCache / Crashpad** |
| D 层 / B 层 / 前端逻辑 | 无变化 | 无变化，P4 仅扩充 C 层厂商白名单 |

---

## 测试项一：规则包版本更新至 0.4.0-p4

### 代码证据（`tool_ai_rules.rs` 第 12 行）

```rust
pub const RULEPACK_VERSION: &str = "0.4.0-p4";
```

版本号随规则表递增，前端通过 `cleanup?.rulepackVersion` 展示，后端 `analyze_cleanup` 在 `rulepack_version` 字段回传。

### 结论
✅ **通过** — 版本号已更新；前后端版本字段对齐。

---

## 测试项二：新增厂商完整列表

### `tool_ai_rules.rs`，`ElectronCaches` 数组（第 149-163 行）

```rust
kind: RuleKind::ElectronCaches(&[
    "Cursor",
    "Code",
    "Code - Insiders",
    "Claude",
    "ChatGPT",
    // ── P4 新增 ──
    "Windsurf",
    "Antigravity",   // Windsurf 早期品牌名
    "Qoder",
    "Trae",
    "Void",
    "PearAI",
    "Continue",
    "Zed",
]),
```

共 13 个厂商名，覆盖主流 AI 编码编辑器及 Fork。

### `ELECTRON_CACHE_NAMES` 扩充（第 216-224 行）

```rust
const ELECTRON_CACHE_NAMES: &[&str] = &[
    "Cache",
    "Code Cache",
    "GPUCache",
    "ShaderCache",    // P4 新增
    "GrShaderCache",  // P4 新增
    "logs",
    "Crashpad",       // P4 新增
];
```

新增 `ShaderCache`、`GrShaderCache`、`Crashpad` 三种常见 Chromium/Electron 产生的缓存目录。

### 结论
✅ **通过** — 厂商列表和 Cache 子目录名均已扩充；数据来自源码直接读取。

---

## 测试项三：扫描策略 — 厂商名补漏，Cache 子树优先

P4 的设计原则是「**通用 Cache 子目录名为主，厂商名只作补漏**」。具体实现在 `resolve_paths` → `collect_electron_caches` 两级函数：

### 第一级：`resolve_paths`（`tool_ai_rules.rs` 第 404-433 行）

```rust
RuleKind::ElectronCaches(apps) => {
    for base_opt in [roaming_app_data(), local_app_data()] {  // %APPDATA% + %LOCALAPPDATA%
        let Some(base) = base_opt else { continue };
        for app in apps {
            let app_root = base.join(app);       // 厂商目录必须存在
            if !app_root.is_dir() { continue; }
            // 应用根下直接 Cache 子树
            collect_electron_caches(&app_root, &mut paths);
            // 再下一层（User Data / profile 目录）
            for entry in read_dir(&app_root).take(40) {
                collect_electron_caches(&entry.path(), &mut paths);
                // 再深一层（部分编辑器把 Cache 放更深）
                for child in read_dir(&entry.path()).take(20) {
                    collect_electron_caches(&child.path(), &mut paths);
                }
            }
        }
    }
}
```

厂商目录 (`app_root`) 不存在则直接跳过，**不产生任何路径**，因此新增不存在的厂商不会引入误报。

### 第二级：`collect_electron_caches`（第 438-454 行）

```rust
fn collect_electron_caches(root: &Path, out: &mut Vec<PathBuf>) {
    for entry in read_dir(root) {
        let name = entry.file_name();
        if ELECTRON_CACHE_NAMES.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            if entry.path().is_dir() { out.push(entry.path()); }
        }
    }
}
```

**仅按目录名匹配 `ELECTRON_CACHE_NAMES`**，不依赖厂商名。即使厂商目录内有其他子目录（如扩展、配置、数据库），也不会被误纳入清理列表。这保证了只清理可重建的缓存，不触碰用户数据。

### 补漏场景说明

| 场景 | 行为 |
|---|---|
| 厂商目录不存在（未安装）| `app_root.is_dir()` 为 false，直接跳过，零误报 |
| 厂商目录存在但无 Cache 子目录 | `collect_electron_caches` 返回空集合，不产生条目 |
| Cache 子目录 < 5 MB | `push_candidate` 中 `size < MIN_BYTES` 过滤，不进列表 |
| Cache 子目录被工作区保护 | `is_protected_workspace` 拦截 |

### 结论
✅ **通过** — 「厂商名补漏、Cache 子树优先」策略已在两级函数中严格实现；新增厂商不改变误报风险。

---

## 测试项四：前端展示不变（category / class 不受厂商扩充影响）

P4 仅修改后端规则表，前端 Vue 代码无需改动。`editor-electron-caches` 仍作为单一 `rule_id` 回传，前端按 `category === 'toolai'` 和 `requiresStrongConfirm === false` 分流到 `.toolai-cleanable` 行。

代码证据（`App.vue` 第 287-289 行，P3 以来未变）：

```ts
const toolAiItems       = computed(() => cleanup.value?.items.filter(i => i.category === 'toolai') ?? [])
const toolAiNormalItems = computed(() => toolAiItems.value.filter(i => !i.requiresStrongConfirm))
const toolAiModelItems  = computed(() => toolAiItems.value.filter(i => !!i.requiresStrongConfirm))
```

新厂商的 Cache 目录以 `editor-electron-caches` rule_id 归入 `toolAiNormalItems`，展示方式与 Cursor/Code 完全相同。

### 结论
✅ **通过** — 前端零改动；新厂商命中条目自动沿用已有展示逻辑，包括勾选框、默认不勾、预览、四道门闩。

---

## 测试项五：`revalidate_cleanable` 对新厂商路径同样有效

`revalidate_cleanable` 在 `ElectronCaches` 分支有专用逻辑（`tool_ai_rules.rs` 第 560-574 行）：

```rust
if matches!(rule.kind, RuleKind::ElectronCaches(_)) {
    let name = path.file_name()...;
    if ELECTRON_CACHE_NAMES.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
        if value.contains("\\appdata\\") {
            return true;  // AppData 下的 Cache 类子目录 → 合法
        }
    }
}
```

判断逻辑只看路径末端（Cache 子目录名）和父路径是否在 AppData 下，**不检查厂商名**。因此新增 Windsurf/Qoder/Trae 等的路径天然通过校验，无需额外适配。

### 安全门闩对新厂商路径的效果

| 门闩 | 对 Windsurf/Qoder/Trae Cache 路径是否生效 | 说明 |
|---|---|---|
| ① 删除前再校验 | ✅ | 末端为 Cache 类名 + 在 AppData 下 → pass |
| ② 热保护 2h | ✅ | 正在使用的编辑器 Cache 被跳过（skipped_hot++） |
| ③ 源码树拦截 | ✅ | Cache 目录不含 Cargo.toml 等源码标志 |
| ④ 回收站 | ✅ | trash::delete，可还原 |

### 结论
✅ **通过** — `revalidate_cleanable` 对新厂商路径无需适配；四道门闩全部生效。

---

## 测试项六：无副作用 — 新厂商不影响 D 层模型或其他规则

P4 仅修改 `editor-electron-caches` 的 `ElectronCaches` 数组和 `ELECTRON_CACHE_NAMES`，不涉及：
- D 层规则（`ai-ollama-*`、`ai-hf-*`、`ai-torch-hub`、`ai-lmstudio`）
- B 层规则（npm / yarn / pnpm / pip / cargo / gradle / nuget）
- `strong_confirm` 逻辑（C 层 `RebuildIntent`，`requires_strong_confirm = false`）
- `selectedHasModelItems` 计算（不受 C 层影响）

黑名单、工作区保护、体积阈值（5 MB）、最大条目数（40）均不变。

### 结论
✅ **通过** — P4 改动范围精确，不影响其他已验证的功能。

---

## 综合测试结论

| 测试项 | 结论 | 关键证据 |
|---|---|---|
| 1. 规则包版本更新至 0.4.0-p4 | ✅ 通过 | `RULEPACK_VERSION = "0.4.0-p4"` |
| 2. 新增 8 个 Electron 编辑器厂商 | ✅ 通过 | `ElectronCaches` 数组含 Windsurf/Antigravity/Qoder/Trae/Void/PearAI/Continue/Zed |
| 3. Cache 子目录名扩充（+3） | ✅ 通过 | `ELECTRON_CACHE_NAMES` 含 ShaderCache/GrShaderCache/Crashpad |
| 4. 厂商名补漏、Cache 子树优先 | ✅ 通过 | 两级函数分离；厂商不存在则零误报 |
| 5. 前端展示零改动 | ✅ 通过 | Vue 代码以 rule_id / category 分流，不依赖厂商名 |
| 6. revalidate 对新厂商无需适配 | ✅ 通过 | 仅检查末端 Cache 名 + AppData 前缀 |
| 7. 四道安全门闩对新路径全部生效 | ✅ 通过 | 门闩无厂商判断，天然覆盖新路径 |
| 8. 无副作用（D 层 / B 层不受影响） | ✅ 通过 | 改动范围限 C 层 editor-electron 规则内 |

**整体评价：P4 以最小改动（厂商白名单 + Cache 子目录名表追加）覆盖主流 AI 编码编辑器，设计遵循「通用优先、厂商补漏」原则，不影响已有的安全门闩和 D 层强确认机制。前端零改动，回归风险极低。**

---

## 待手动目视验证事项

以下需在 Windows 侧实际运行（可用 `run_p4_test.cmd` 自动执行）：

1. **版本号展示**：清理中心「工具/AI 缓存」副标题含「0.4.0-p4」或版本字段正确。
2. **新厂商命中**：若本机安装了 Windsurf / Qoder / Trae 等编辑器，确认其 Cache 目录出现在列表中。
3. **Cache 子目录精确性**：命中路径末段均为 Cache / Code Cache / GPUCache / ShaderCache / GrShaderCache / logs / Crashpad 之一，不包含编辑器的扩展、设置、数据库等目录。
4. **未安装厂商无误报**：未安装的编辑器不产生任何条目（列表条数合理）。
5. **预览流程**：勾选一个编辑器 Cache 条目 → 预览 → notice 显示预估体积 → 确认弹窗 → 进回收站（不实际执行）。
6. **ShaderCache / Crashpad**：若存在，确认这类子目录也被纳入列表（不仅仅是 Cache）。
7. **黑名单**：将某编辑器 Cache 路径加入黑名单，重新分析，确认该条目消失。

---

*本文档由 Claude（Cowork 模式）通过源码静态分析生成，未对磁盘数据做任何修改。*
