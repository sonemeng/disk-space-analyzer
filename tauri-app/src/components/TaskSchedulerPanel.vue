<script setup lang="ts">
/**
 * 计划任务诊断面板。
 *
 * 只读：不给「一键禁用」。计划任务里混着系统更新、安全防护、备份与还原点创建，
 * 误禁用的后果比磁盘占用严重得多。本面板的职责是把「这是什么、为什么这么归类」
 * 讲清楚，并指出唯一的真正垃圾——指向已卸载软件的残留任务。
 */
import { computed, onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { AlertTriangle, ChevronDown, LoaderCircle, RefreshCw } from '@lucide/vue'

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

const items = ref<TaskItem[]>([])
const loading = ref(false)
const error = ref('')
const filter = ref<'all' | 'suspect' | 'third' | 'system'>('all')
const keyword = ref('')
const expanded = ref('')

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
    items.value = await invoke<TaskItem[]>('scan_scheduled_tasks')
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

function toggle(path: string) {
  expanded.value = expanded.value === path ? '' : path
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
          <button type="button" class="task-head" @click="toggle(item.path)">
            <ChevronDown :size="14" class="task-caret" />
            <span class="task-name">
              <b>{{ item.name }}</b>
              <small :title="item.path">{{ item.path }}</small>
            </span>
            <span :class="badgeClass(item.category)">{{ CATEGORY_LABEL[item.category] ?? item.category }}</span>
            <span class="task-state" :class="{ off: item.state === 'disabled' }">
              {{ STATE_LABEL[item.state] ?? item.state }}
            </span>
            <span class="task-next">{{ item.nextRun || '—' }}</span>
          </button>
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
.task-tools {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  margin: 12px 0 4px;
}
.task-filters {
  display: inline-flex;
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
  width: 100%;
  border: 0;
  background: transparent;
  padding: 9px 4px;
  display: grid;
  grid-template-columns: 14px minmax(0, 1fr) 76px 58px 112px;
  gap: 10px;
  align-items: center;
  text-align: left;
}
.task-head:hover {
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

@media (max-width: 1050px) {
  .task-head {
    grid-template-columns: 14px minmax(0, 1fr) 76px 58px;
  }
  .task-next {
    display: none;
  }
}
</style>
