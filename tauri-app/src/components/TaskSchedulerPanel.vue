<script setup lang="ts">
/**
 * 计划任务诊断面板。
 *
 * 只做两件事：
 * 1. 按证据分类展示全部任务（含隐藏任务）
 * 2. 允许删除「卸载残留」——即动作程序所在目录都已不存在的任务
 *
 * 系统任务（更新 / 安全防护 / 备份还原）一律只读：误禁用的后果远大于磁盘占用。
 * 删除残留时每条都先导出 XML 备份，删后复查，复查不过就回滚。
 * 未提权时整批拒绝——回滚依赖注册任务，实测未提权时该调用返回拒绝访问。
 */
import { computed, onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import {
  AlertTriangle,
  Check,
  ChevronDown,
  LoaderCircle,
  RefreshCw,
  ShieldAlert,
  X,
} from '@lucide/vue'

interface TaskItem {
  path: string
  name: string
  exe: string
  category: string
  state: string
  reason: string
  nextRun: string
  lastResult: number
  /** 后端已按 SCHED_S_* 状态码过滤，前端不要再自行判定 */
  lastOk: boolean
}

interface ScanResult {
  elevated: boolean
  items: TaskItem[]
}

interface RemovalItem {
  path: string
  ok: boolean
  message: string
  rolledBack: boolean
}

interface RemovalReport {
  removed: number
  failed: number
  backupDir: string
  items: RemovalItem[]
}

const items = ref<TaskItem[]>([])
const elevated = ref(false)
const loading = ref(false)
const error = ref('')
const filter = ref<'all' | 'suspect' | 'third' | 'system'>('all')
const keyword = ref('')
const expanded = ref('')
const selected = ref<string[]>([])
const confirming = ref(false)
const removing = ref(false)
const report = ref<RemovalReport | null>(null)

const CATEGORY_LABEL: Record<string, string> = {
  orphan: '卸载残留',
  broken: '路径失效',
  third_party: '第三方',
  security: '安全防护',
  update: '系统更新',
  backup: '备份还原',
  maintenance: '磁盘维护',
  system: '系统组件',
}

const STATE_LABEL: Record<string, string> = {
  ready: '就绪',
  running: '运行中',
  disabled: '已禁用',
  queued: '排队中',
  unknown: '未知',
}

async function load() {
  loading.value = true
  error.value = ''
  try {
    const result = await invoke<ScanResult>('scan_scheduled_tasks')
    items.value = result.items
    elevated.value = result.elevated
    // 重新扫描后丢掉已不存在的选择
    const alive = new Set(result.items.filter((i) => i.category === 'orphan').map((i) => i.path))
    selected.value = selected.value.filter((path) => alive.has(path))
  } catch (value) {
    error.value = typeof value === 'string' ? value : '读取计划任务失败'
  } finally {
    loading.value = false
  }
}

const counts = computed(() => {
  const suspect = items.value.filter(
    (item) => item.category === 'orphan' || item.category === 'broken',
  ).length
  const third = items.value.filter((item) =>
    ['orphan', 'broken', 'third_party'].includes(item.category),
  ).length
  const failed = items.value.filter((item) => !item.lastOk).length
  return { total: items.value.length, suspect, third, system: items.value.length - third, failed }
})

const visible = computed(() => {
  let list = items.value
  if (filter.value === 'suspect') {
    list = list.filter((item) => item.category === 'orphan' || item.category === 'broken')
  } else if (filter.value === 'third') {
    list = list.filter((item) =>
      ['orphan', 'broken', 'third_party'].includes(item.category),
    )
  } else if (filter.value === 'system') {
    list = list.filter(
      (item) => !['orphan', 'broken', 'third_party'].includes(item.category),
    )
  }
  const key = keyword.value.trim().toLowerCase()
  if (key) {
    list = list.filter(
      (item) =>
        item.name.toLowerCase().includes(key) ||
        item.path.toLowerCase().includes(key) ||
        item.exe.toLowerCase().includes(key),
    )
  }
  return list
})

/** 当前列表里可删除的残留 */
const deletableInView = computed(() => visible.value.filter((item) => item.category === 'orphan'))
const allSelected = computed(
  () =>
    deletableInView.value.length > 0 &&
    deletableInView.value.every((item) => selected.value.includes(item.path)),
)

function toggle(path: string) {
  expanded.value = expanded.value === path ? '' : path
}

function toggleSelect(path: string) {
  selected.value = selected.value.includes(path)
    ? selected.value.filter((p) => p !== path)
    : [...selected.value, path]
}

function toggleSelectAll() {
  selected.value = allSelected.value ? [] : deletableInView.value.map((item) => item.path)
}

async function runRemoval() {
  if (!selected.value.length) return
  removing.value = true
  error.value = ''
  try {
    const result = await invoke<RemovalReport>('remove_orphan_tasks', {
      paths: selected.value,
    })
    report.value = result
    confirming.value = false
    selected.value = []
    await load()
  } catch (value) {
    error.value = typeof value === 'string' ? value : '删除残留任务失败'
    confirming.value = false
  } finally {
    removing.value = false
  }
}

function badgeClass(category: string): string {
  if (category === 'orphan') return 'badge orphan'
  if (category === 'broken') return 'badge broken'
  if (category === 'third_party') return 'badge third'
  if (category === 'security') return 'badge security'
  if (category === 'update') return 'badge update'
  if (category === 'backup') return 'badge backup'
  if (category === 'maintenance') return 'badge maintenance'
  return 'badge system'
}

onMounted(load)
</script>

<template>
  <section class="panel task-panel">
    <div class="panel-heading">
      <div>
        <span class="panel-kicker">SYSTEM</span>
        <h2>计划任务</h2>
      </div>
      <button class="button ghost" :disabled="loading" @click="load">
        <RefreshCw :size="15" :class="{ spin: loading }" /> 刷新
      </button>
    </div>

    <p v-if="error" class="task-error">{{ error }}</p>

    <div v-if="loading && !items.length" class="task-empty">
      <LoaderCircle :size="26" class="spin" /><span>正在读取</span>
    </div>

    <template v-else-if="items.length">
      <div class="task-summary">
        <span>共 <b>{{ counts.total }}</b> 项</span>
        <span>第三方 <b>{{ counts.third }}</b></span>
        <span :class="{ warn: counts.suspect > 0 }">残留 <b>{{ counts.suspect }}</b></span>
        <span :class="{ warn: counts.failed > 0 }">上次失败 <b>{{ counts.failed }}</b></span>
      </div>

      <div v-if="counts.suspect > 0" class="task-danger">
        <AlertTriangle :size="14" />
        <span>残留任务的程序目录已不存在，删除前会导出备份到本机</span>
        <button
          class="button danger compact"
          :disabled="!selected.length || !elevated"
          :title="elevated ? '' : '需要以管理员身份运行'"
          @click="confirming = true"
        >
          删除残留{{ selected.length ? ` (${selected.length})` : '' }}
        </button>
      </div>
      <div v-if="!elevated && counts.suspect > 0" class="task-hint">
        <ShieldAlert :size="13" />
        <span>未以管理员身份运行：删除已禁用。回滚需要注册任务，未提权时该操作会被系统拒绝。</span>
      </div>

      <div v-if="report" class="task-report" :class="{ bad: report.failed > 0 }">
        <b>已删除 {{ report.removed }} 项</b>
        <span v-if="report.failed"> · 失败 {{ report.failed }} 项</span>
        <small v-if="report.backupDir" :title="report.backupDir">备份：{{ report.backupDir }}</small>
        <ul v-if="report.failed">
          <li v-for="item in report.items.filter((i) => !i.ok)" :key="item.path">
            {{ item.path }} — {{ item.message }}
          </li>
        </ul>
      </div>

      <div class="task-tools">
        <div class="task-filters">
          <button type="button" :class="{ active: filter === 'all' }" @click="filter = 'all'">
            全部
          </button>
          <button
            type="button"
            :class="{ active: filter === 'suspect' }"
            @click="filter = 'suspect'"
          >
            残留
          </button>
          <button
            type="button"
            :class="{ active: filter === 'third' }"
            @click="filter = 'third'"
          >
            第三方
          </button>
          <button
            type="button"
            :class="{ active: filter === 'system' }"
            @click="filter = 'system'"
          >
            系统
          </button>
          <button
            v-if="deletableInView.length"
            type="button"
            class="select-all"
            @click="toggleSelectAll"
          >
            {{ allSelected ? '取消全选' : '全选残留' }}
          </button>
        </div>
        <input v-model="keyword" class="task-search" type="search" placeholder="按名称 / 路径筛选" />
      </div>

      <div v-if="!visible.length" class="task-empty">
        {{ filter === 'suspect' && !keyword ? '未发现卸载残留' : '没有匹配的任务' }}
      </div>

      <div v-else class="task-list">
        <div
          v-for="item in visible"
          :key="item.path"
          class="task-row"
          :class="{ open: expanded === item.path }"
        >
          <div class="task-head">
            <span class="task-check">
              <button
                v-if="item.category === 'orphan'"
                type="button"
                class="check-box"
                :class="{ checked: selected.includes(item.path) }"
                :aria-label="`选择 ${item.name}`"
                :disabled="!elevated"
                @click="toggleSelect(item.path)"
              >
                <Check v-if="selected.includes(item.path)" :size="12" />
              </button>
            </span>
            <button type="button" class="task-main" @click="toggle(item.path)">
              <ChevronDown :size="14" class="task-caret" />
              <span class="task-name">
                <b>{{ item.name }}</b>
                <small :title="item.path">{{ item.path }}</small>
              </span>
              <span :class="badgeClass(item.category)">{{
                CATEGORY_LABEL[item.category] ?? item.category
              }}</span>
              <span class="task-state" :class="{ off: item.state === 'disabled' }">
                {{ STATE_LABEL[item.state] ?? item.state }}
              </span>
              <span class="task-next">{{ item.nextRun || '—' }}</span>
            </button>
          </div>
          <div v-if="expanded === item.path" class="task-detail">
            <div><span>动作程序</span><em>{{ item.exe || '无独立程序' }}</em></div>
            <div><span>分类依据</span><em>{{ item.reason }}</em></div>
            <div v-if="!item.lastOk" class="fail">
              <AlertTriangle :size="13" /><span>上次运行返回码</span>
              <em>{{ item.lastResult }}（0x{{ item.lastResult.toString(16).toUpperCase() }}）</em>
            </div>
          </div>
        </div>
      </div>
    </template>

    <div v-if="confirming" class="modal-backdrop">
      <section class="confirm-dialog" role="dialog" aria-modal="true" aria-label="删除残留任务">
        <button class="dialog-close" aria-label="关闭" @click="confirming = false"><X :size="18" /></button>
        <span class="dialog-icon"><AlertTriangle :size="24" /></span>
        <h2>删除 {{ selected.length }} 个残留任务</h2>
        <p>每条会先导出完整 XML 到本机备份目录，再删除并复查；复查未消失会自动回滚。</p>
        <div class="confirm-items">
          <div v-for="path in selected" :key="path"><span>{{ path }}</span></div>
        </div>
        <div class="dialog-actions">
          <button class="button secondary" :disabled="removing" @click="confirming = false">取消</button>
          <button class="button danger-solid" :disabled="removing" @click="runRemoval">
            <LoaderCircle v-if="removing" :size="15" class="spin" />{{ removing ? '删除中' : '确认删除' }}
          </button>
        </div>
      </section>
    </div>
  </section>
</template>

<style scoped>
.task-panel {
  display: grid;
  gap: 0;
}
.task-error {
  margin: 12px 0 0;
  font-size: 11px;
  color: #9f2e1e;
}
.task-empty {
  min-height: 220px;
  display: flex;
  flex-direction: column;
  gap: 10px;
  align-items: center;
  justify-content: center;
  color: #8a94a3;
  font-size: 11px;
}
.task-summary {
  display: flex;
  flex-wrap: wrap;
  gap: 18px;
  margin-top: 14px;
  padding: 11px 14px;
  border-radius: 5px;
  background: #fafbfc;
  border: 1px solid #e7eaee;
  font-size: 10px;
  color: #667085;
}
.task-summary b {
  color: #1d2939;
  font-size: 12px;
  margin-left: 3px;
}
.task-summary .warn b {
  color: #b4491f;
}
.task-danger {
  display: flex;
  align-items: center;
  gap: 10px;
  margin-top: 10px;
  padding: 10px 13px;
  border-radius: 5px;
  background: #fff7ed;
  border: 1px solid #fed7aa;
  color: #9a3412;
  font-size: 10px;
}
.task-danger span {
  flex: 1;
}
.task-hint {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 8px;
  font-size: 10px;
  color: #94620d;
}
.task-report {
  margin-top: 10px;
  padding: 10px 13px;
  border-radius: 5px;
  background: #eff8f4;
  border: 1px solid #bfe2d5;
  color: #176b50;
  font-size: 10px;
}
.task-report.bad {
  background: #fef0ed;
  border-color: #f8c6bd;
  color: #9f2e1e;
}
.task-report small {
  display: block;
  margin-top: 5px;
  color: #609381;
  word-break: break-all;
}
.task-report ul {
  margin: 6px 0 0;
  padding-left: 16px;
  display: grid;
  gap: 3px;
}
.task-tools {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  margin: 12px 0 4px;
}
.task-filters {
  display: inline-flex;
  align-items: center;
  gap: 2px;
}
.task-filters button {
  border: 0;
  background: transparent;
  color: #7d8896;
  font-size: 10px;
  padding: 4px 10px;
  border-radius: 4px;
}
.task-filters button.active {
  background: #eef1f4;
  color: #1d2939;
  font-weight: 650;
}
.task-filters .select-all {
  margin-left: 8px;
  color: #3475b8;
}
.task-search {
  width: 200px;
  height: 28px;
  border: 1px solid #d7dce2;
  border-radius: 5px;
  padding: 0 9px;
  font-size: 10px;
  color: #344054;
  outline: 0;
}
.task-search:focus {
  border-color: #9ca8b4;
}
.task-list {
  display: grid;
}
.task-row {
  border-bottom: 1px solid #edf0f2;
}
.task-row:last-child {
  border-bottom: 0;
}
.task-head {
  display: flex;
  align-items: center;
  gap: 2px;
}
.task-check {
  width: 22px;
  display: grid;
  place-items: center;
  flex: none;
}
.check-box {
  width: 16px;
  height: 16px;
  border: 1px solid #b8c0ca;
  border-radius: 3px;
  background: #fff;
  color: #fff;
  display: grid;
  place-items: center;
  padding: 0;
}
.check-box.checked {
  background: #c94331;
  border-color: #c94331;
}
.check-box:disabled {
  opacity: 0.4;
  cursor: not-allowed;
}
.task-main {
  flex: 1;
  min-width: 0;
  border: 0;
  background: transparent;
  padding: 9px 4px;
  display: grid;
  grid-template-columns: 14px minmax(0, 1fr) 76px 58px 112px;
  gap: 10px;
  align-items: center;
  text-align: left;
}
.task-main:hover {
  background: #fafbfc;
}
.task-caret {
  color: #98a2b3;
  transition: transform 0.15s ease;
}
.task-row.open .task-caret {
  transform: rotate(180deg);
}
.task-name {
  min-width: 0;
}
.task-name b {
  display: block;
  font-size: 11px;
  color: #1d2939;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.task-name small {
  display: block;
  margin-top: 2px;
  font-size: 9px;
  color: #98a2b3;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.badge {
  justify-self: start;
  font-size: 9px;
  padding: 2px 7px;
  border-radius: 3px;
  white-space: nowrap;
  background: #f2f4f7;
  color: #667085;
}
.badge.orphan {
  background: #fce9e5;
  color: #c43d28;
}
.badge.broken {
  background: #fbf1dc;
  color: #94620d;
}
.badge.third {
  background: #e7f0fb;
  color: #3475b8;
}
.badge.security {
  background: #e5f5ef;
  color: #218b68;
}
.badge.update {
  background: #eef1f4;
  color: #475467;
}
.badge.backup {
  background: #f3eefb;
  color: #6c4bb6;
}
.badge.maintenance {
  background: #e6f4f7;
  color: #21738b;
}
.task-state {
  font-size: 9px;
  color: #218b68;
  white-space: nowrap;
}
.task-state.off {
  color: #98a2b3;
}
.task-next {
  font-size: 9px;
  color: #667085;
  white-space: nowrap;
  text-align: right;
}
.task-detail {
  padding: 2px 4px 11px 28px;
  display: grid;
  gap: 5px;
}
.task-detail > div {
  display: grid;
  grid-template-columns: 66px minmax(0, 1fr);
  gap: 10px;
  font-size: 9px;
}
.task-detail span {
  color: #98a2b3;
  white-space: nowrap;
}
.task-detail em {
  font-style: normal;
  color: #475467;
  word-break: break-all;
}
.task-detail .fail em {
  color: #b4491f;
}
.task-detail .fail {
  grid-template-columns: 13px 66px minmax(0, 1fr);
  align-items: center;
  color: #b4491f;
}
.confirm-items {
  max-height: 220px;
  overflow: auto;
}

@media (max-width: 1050px) {
  .task-main {
    grid-template-columns: 14px minmax(0, 1fr) 76px 58px;
  }
  .task-next {
    display: none;
  }
}
</style>
