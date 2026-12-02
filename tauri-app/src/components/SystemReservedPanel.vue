<script setup lang="ts">
/**
 * 系统盘隐性占用面板。
 *
 * 「C 盘莫名其妙少了 30G」的四个答案——休眠文件、页面文件、还原点、WinSxS——
 * 资源管理器都不显示。本面板只读取大小并给出可复制的官方命令，
 * **不代为执行任何修改**（关休眠、删还原点都不可逆）。
 *
 * 从 App.vue 抽出：状态与命令都是这一块独有的，不依赖主界面。
 */
import { onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { LoaderCircle, RefreshCw } from '@lucide/vue'
import { formatSize } from '../lib/format'

interface ReservedItem {
  id: string
  name: string
  path: string
  bytes: number | null
  status: string
  hint: string
  command?: string | null
}

const isTauri = '__TAURI_INTERNALS__' in window

const items = ref<ReservedItem[]>([])
const loading = ref(false)
const error = ref('')
/** 刚复制的命令，用于在按钮上给一次即时反馈 */
const copied = ref('')

async function load() {
  if (!isTauri) {
    error.value = '仅在桌面应用中可用'
    return
  }
  loading.value = true
  error.value = ''
  try {
    items.value = await invoke<ReservedItem[]>('scan_system_reserved')
  } catch (value) {
    error.value = typeof value === 'string' ? value : '读取系统占用失败'
  } finally {
    loading.value = false
  }
}

function statusLabel(status: string): string {
  switch (status) {
    case 'ok':
      return '已读取'
    case 'absent':
      return '未启用'
    case 'needs_admin':
      return '需管理员'
    case 'unsupported':
      return '需另分析'
    default:
      return status
  }
}

async function copyCommand(command: string) {
  try {
    await navigator.clipboard.writeText(command)
    copied.value = command
    window.setTimeout(() => {
      if (copied.value === command) copied.value = ''
    }, 1500)
  } catch {
    // 剪贴板不可用时至少把命令露出来
    copied.value = command
  }
}

onMounted(load)
</script>

<template>
  <section class="panel">
    <div class="panel-heading">
      <div>
        <span class="panel-kicker">SYSTEM</span>
        <h2>系统盘隐性占用</h2>
      </div>
      <button class="button ghost" :disabled="loading" @click="load">
        <RefreshCw :size="15" :class="{ spin: loading }" /> 刷新
      </button>
    </div>

    <p v-if="error" class="reserved-error">{{ error }}</p>

    <div v-if="!items.length" class="empty-state">
      <LoaderCircle v-if="loading" :size="26" class="spin" />
      <p v-else>点击右上「刷新」读取</p>
    </div>

    <div v-else class="reserved-list">
      <div v-for="item in items" :key="item.id" class="reserved-row">
        <div class="reserved-main">
          <b>{{ item.name }}</b>
          <small v-if="item.path" class="mono dim" :title="item.path">{{ item.path }}</small>
          <small v-else class="dim">{{ item.hint }}</small>
        </div>
        <strong class="reserved-size">{{ item.bytes !== null ? formatSize(item.bytes) : '—' }}</strong>
        <span class="reserved-status" :class="item.status">{{ statusLabel(item.status) }}</span>
        <button
          v-if="item.command"
          class="text-button"
          :title="item.command"
          @click="copyCommand(item.command)"
        >
          {{ copied === item.command ? '已复制' : '复制命令' }}
        </button>
        <span v-else class="reserved-noop" />
      </div>
    </div>
  </section>
</template>

<style scoped>
.reserved-error {
  margin: 12px 0 0;
  font-size: 11px;
  color: #9f2e1e;
}

.reserved-list {
  display: grid;
  gap: 0;
}
.reserved-row {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto auto 82px;
  align-items: center;
  gap: 12px;
  padding: 11px 2px;
  border-bottom: 1px solid #edf0f2;
}
.reserved-row:last-child {
  border-bottom: 0;
}
.reserved-main {
  min-width: 0;
}
.reserved-main b {
  display: block;
  font-size: 11px;
  color: #1d2939;
}
.reserved-main small {
  display: block;
  margin-top: 2px;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.reserved-size {
  font-size: 13px;
  color: #1d2939;
  white-space: nowrap;
}
.reserved-status {
  font-size: 9px;
  padding: 2px 7px;
  border-radius: 3px;
  background: #e5f5ef;
  color: #218b68;
  white-space: nowrap;
}
.reserved-status.absent {
  background: #f2f4f7;
  color: #667085;
}
.reserved-status.needs_admin {
  background: #fbf1dc;
  color: #94620d;
}
.reserved-status.unsupported {
  background: #e7f0fb;
  color: #3475b8;
}
.reserved-noop {
  display: block;
}

</style>
