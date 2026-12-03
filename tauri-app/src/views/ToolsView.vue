<script setup lang="ts">
/**
 * 系统工具页。
 *
 * 从 App.vue 整页搬出。七个面板共用 toolsTab / toolsBusy 与杀进程逻辑，
 * 属于一个整体单元：拆单块必然要透传回调，整页搬反而边界干净。
 *
 * 提示与错误仍走宿主 App 的通知条，避免出现两套提示样式。
 */
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { Activity, AppWindow, CalendarClock, ChevronRight, Eye, FolderOpen, HardDrive, LoaderCircle, Power, RadioTower, RefreshCw, Search, Server, ShieldCheck } from '@lucide/vue'
import SystemReservedPanel from '../components/SystemReservedPanel.vue'
import TaskSchedulerPanel from '../components/TaskSchedulerPanel.vue'
import { formatCount, formatSize } from '../lib/format'

/** 与宿主一致：仅桌面应用内可用；此处本地声明，避免为一个常量加 prop。 */
const isTauri = '__TAURI_INTERNALS__' in window

const props = defineProps<{
  /** 宿主通知条：props.notify(text, holdMs?, kind?, detail?) */
  notify: (text: string, holdMs?: number, kind?: any, detail?: string) => void
  /** 宿主错误提示 */
  reportError: (value: unknown) => void
  /** 在资源管理器中定位；宿主其他页面也在用，故由宿主提供 */
  openPath: (path: string, selectFile?: boolean) => void
}>()

const PORT_STATES = ['CLOSE-WAIT', 'ESTABLISHED', 'LISTENING', 'SYN-SENT', 'TIME-WAIT']

function armKill(pid: number) {
  if (killArmPid.value === pid) {
    killArmPid.value = 0
    void doKill(pid)
    return
  }
  killArmPid.value = pid
  props.notify('再次点击「结束进程」确认终止', 3000, 'notice')
  if (killArmTimer) clearTimeout(killArmTimer)
  killArmTimer = window.setTimeout(() => { killArmPid.value = 0 }, 3000)
}

function armService(name: string) {
  if (serviceArm.value === name) {
    serviceArm.value = ''
    void doService(name)
    return
  }
  serviceArm.value = name
  if (serviceArmTimer) clearTimeout(serviceArmTimer)
  serviceArmTimer = window.setTimeout(() => { serviceArm.value = '' }, 3000)
}

const cpuHistory = ref<number[]>([])

const filteredPorts = computed(() => {
  const kw = portFilter.value.trim().toLowerCase()
  return ports.value.filter((p) => {
    if (portFilterProtocol.value !== 'all' && p.protocol !== portFilterProtocol.value) return false
    if (portFilterState.value !== 'all' && p.state !== portFilterState.value) return false
    if (!kw) return true
    return p.localPort.includes(kw) || p.process.toLowerCase().includes(kw) || String(p.pid).includes(kw) || p.localAddress.toLowerCase().includes(kw)
  })
})

const filteredProcesses = computed(() => {
  const kw = processFilter.value.trim().toLowerCase()
  if (!kw) return processes.value
  return processes.value.filter((p) => p.name.toLowerCase().includes(kw) || String(p.pid).includes(kw) || (p.company ?? '').toLowerCase().includes(kw) || (p.windowTitle ?? '').toLowerCase().includes(kw))
})

const filteredServices = computed(() => {
  const kw = serviceFilter.value.trim().toLowerCase()
  if (!kw) return services.value
  return services.value.filter((s) => s.name.toLowerCase().includes(kw) || s.displayName.toLowerCase().includes(kw))
})

const iconOf = (path: string | null | undefined) => (path ? iconCache.value[path] ?? '' : '')

const killArmPid = ref(0)

async function loadPorts() {
  if (!isTauri) return
  toolsBusy.value = 'ports'
  try {
    ports.value = await invoke<PortEntry[]>('list_ports')
    void ensureIcons(ports.value.map((p) => p.path))
  } catch (value) { props.reportError(value) }
  finally { toolsBusy.value = '' }
}

async function loadProcesses() {
  if (!isTauri) return
  toolsBusy.value = 'processes'
  try {
    processes.value = await invoke<ProcessEntry[]>('list_processes')
    void ensureIcons(processes.value.map((p) => p.path))
  } catch (value) { props.reportError(value) }
  finally { toolsBusy.value = '' }
}

async function loadRecycleHealth() {
  if (!isTauri) {
    recycleHealth.value = { drives: [], totalOrphans: 0, totalOrphanBytes: 0 }
    return
  }
  recycleHealthLoading.value = true
  try {
    recycleHealth.value = await invoke<RecycleHealth>('recycle_health')
  } catch (value) {
    props.reportError(value)
  } finally {
    recycleHealthLoading.value = false
  }
}

async function loadServices() {
  if (!isTauri) return
  toolsBusy.value = 'services'
  try {
    const data = await invoke<ServiceOverview>('list_services')
    serviceOverview.value = data
    services.value = data.services
    cpuHistory.value.push(data.cpuPercent)
    memHistory.value.push(data.memoryPercent)
    capHistory()
  } catch (value) { props.reportError(value) }
  finally { toolsBusy.value = '' }
}

async function loadStartupItems() {
  if (!isTauri) return
  toolsBusy.value = 'startup'
  try {
    startupItems.value = await invoke<StartupItem[]>('list_startup_items')
  } catch (value) { props.reportError(value) }
  finally { toolsBusy.value = '' }
}

const memHistory = ref<number[]>([])

function openProcessDir(proc: ProcessEntry) {
  if (!proc.path) return
  const file = proc.path.replace(/\/$/, '')
  const slash = file.lastIndexOf('\\')
  void props.openPath(slash > 0 ? file.slice(0, slash) : file)
}

function openStartupLocation(item: StartupItem) {
  if (!item.filePath) return
  const file = item.filePath.replace(/\/$/, '')
  const slash = file.lastIndexOf('\\')
  const isFolder = item.location.includes('启动文件夹')
  void props.openPath(isFolder ? file : (slash > 0 ? file.slice(0, slash) : file))
}

const portFilter = ref('')

const portFilterProtocol = ref<'all' | 'TCP' | 'UDP'>('all')

const portFilterState = ref<string>('all')

const ports = ref<PortEntry[]>([])

const processFilter = ref('')

const processes = ref<ProcessEntry[]>([])

const purgeArmed = ref(false)

async function purgeOrphans() {
  if (!purgeArmed.value) {
    purgeArmed.value = true
    window.setTimeout(() => { purgeArmed.value = false }, 5000)
    return
  }
  purgeArmed.value = false
  if (!isTauri) return
  try {
    const result = await invoke<{ removed: number; failed: number }>('purge_recycle_orphans')
    const fail = result.failed ? ` · 失败 ${formatCount(result.failed)} 个` : ''
    props.notify(`已清理 ${formatCount(result.removed)} 个孤儿索引${fail}`)
    await loadRecycleHealth()
  } catch (value) {
    props.reportError(value)
  }
}

const recycleHealth = ref<RecycleHealth | null>(null)

const recycleHealthLoading = ref(false)

const serviceArm = ref('')

const serviceFilter = ref('')

const serviceOverview = ref<ServiceOverview | null>(null)

const services = ref<ServiceEntry[]>([])

function shortLocation(loc: string) {
  return loc.replace(' · 当前用户', '').replace(' · 本机', '')
}

const showStartupPaths = ref(false)

const sparkLatest = (h: number[]) => (h.length ? h[h.length - 1] : 0)

function sparkPoints(h: number[], w = 100, hh = 30): string {
  if (h.length < 2) return ''
  const max = Math.max(...h, 1)
  const min = Math.min(...h, 0)
  const range = max - min || 1
  const step = w / (h.length - 1)
  return h.map((v, i) => `${(i * step).toFixed(1)},${(hh - 2 - ((v - min) / range) * (hh - 4)).toFixed(1)}`).join(' ')
}

const startupItems = ref<StartupItem[]>([])

function svcSwitchOn(s: ServiceEntry) {
  return serviceArm.value === s.name ? s.state !== 'Running' : s.state === 'Running'
}

function toggleShowStartupPaths() {
  showStartupPaths.value = !showStartupPaths.value
  localStorage.setItem('disk-analyzer-show-startup-paths', showStartupPaths.value ? '1' : '0')
}

async function toggleStartupItem(item: StartupItem) {
  toolsBusy.value = item.key
  try {
    await invoke(item.enabled ? 'disable_startup_item' : 'enable_startup_item', { key: item.key })
    props.notify(item.enabled ? `已禁用「${item.name}」，备份已保存可随时恢复` : `已恢复「${item.name}」`, 3500, 'notice')
    await loadStartupItems()
  } catch (value) { props.reportError(value) }
  finally { toolsBusy.value = '' }
}

const toolsBusy = ref('')

const toolsTab = ref<'startup' | 'ports' | 'services' | 'processes' | 'recycle' | 'reserved' | 'tasks'>('startup')


// 采样只在服务页激活时运行。组件只在工具页挂载，所以挂载/卸载即可对应页面切换。
watch(toolsTab, (t) => {
  if (t === 'services') startSystemSampling()
  else stopSystemSampling()
  if (t === 'recycle' && !recycleHealth.value) void loadRecycleHealth()
})
onMounted(() => {
  if (toolsTab.value === 'services') startSystemSampling()
})
onBeforeUnmount(() => {
  stopSystemSampling()
})
function capHistory() {
  if (cpuHistory.value.length > HISTORY_MAX) cpuHistory.value = cpuHistory.value.slice(-HISTORY_MAX)
  if (memHistory.value.length > HISTORY_MAX) memHistory.value = memHistory.value.slice(-HISTORY_MAX)
}

function startSystemSampling() {
  stopSystemSampling()
  loadTimer = window.setInterval(async () => {
    try {
      const s = await invoke<SystemLoad>('sample_system_load')
      cpuHistory.value.push(s.cpuPercent)
      memHistory.value.push(s.memoryPercent)
      capHistory()
    } catch { /* 采样失败静默，下轮重试 */ }
  }, 2000)
}

function stopSystemSampling() {
  if (loadTimer) { clearInterval(loadTimer); loadTimer = undefined }
}

async function doKill(pid: number) {
  toolsBusy.value = `kill:${pid}`
  try {
    await invoke('kill_process', { pid, force: true })
    props.notify(`已结束进程 (PID ${pid})`, 3000, 'notice')
    if (toolsTab.value === 'ports') void loadPorts()
    if (toolsTab.value === 'processes') void loadProcesses()
  } catch (value) { props.reportError(value) }
  finally { toolsBusy.value = '' }
}

async function doService(name: string) {
  const entry = services.value.find((s) => s.name === name)
  const action = entry?.state === 'Running' ? 'stop' : 'start'
  toolsBusy.value = `svc:${name}`
  try {
    await invoke('set_service', { name, action })
    props.notify(entry?.state === 'Running' ? `已停止服务 ${name}` : `已启动服务 ${name}`, 3000, 'notice')
    await loadServices()
  } catch (value) { props.reportError(value) }
  finally { toolsBusy.value = '' }
}

let killArmTimer: number | undefined

let serviceArmTimer: number | undefined

const HISTORY_MAX = 48

interface PortEntry {
  protocol: string
  localAddress: string
  localPort: string
  remoteAddress: string
  remotePort: string
  state: string
  pid: number
  process: string
  path: string | null
}

interface ProcessEntry {
  pid: number
  name: string
  cpuPercent: number
  memoryBytes: number
  path: string | null
  company: string | null
  windowTitle: string | null
}

interface RecycleHealth {
  drives: RecycleDriveHealth[]
  totalOrphans: number
  totalOrphanBytes: number
}

interface ServiceEntry {
  name: string
  displayName: string
  state: string
  startMode: string
}

interface ServiceOverview {
  cpuPercent: number
  memoryPercent: number
  memoryUsedBytes: number
  memoryTotalBytes: number
  services: ServiceEntry[]
}

interface StartupItem {
  name: string
  command: string
  location: string
  enabled: boolean
  filePath: string | null
  icon: string | null
  key: string
}

interface SystemLoad {
  cpuPercent: number
  memoryPercent: number
  memoryUsedBytes: number
  memoryTotalBytes: number
}

async function ensureIcons(paths: Array<string | null | undefined>) {
  if (!isTauri) return
  const missing = [...new Set(paths.filter((p): p is string => !!p && !iconCache.value[p]))]
  if (!missing.length) return
  try {
    const map = await invoke<Record<string, string>>('extract_icons', { paths: missing })
    iconCache.value = { ...iconCache.value, ...map }
  } catch { /* 提取失败静默降级为无图标 */ }
}

const iconCache = ref<Record<string, string>>({})

let loadTimer: number | undefined


interface RecycleDriveHealth {
  drive: string
  accessible: boolean
  indexFiles: number
  dataFiles: number
  orphanIndexes: number
  orphanBytes: number
}

</script>

<template>
  <div class="tools-shell">
    <section class="tools-hero">
      <div class="tools-hero-icon"><Activity :size="26" /></div>
      <div class="tools-hero-copy">
        <span class="panel-kicker">SYSTEM</span>
        <h2>系统工具</h2>
        <p>管理开机启动项、排查端口占用、查看系统服务与实时进程。</p>
      </div>
      <div class="tools-hero-stats">
        <div><b>{{ startupItems.length }}</b><span>启动项</span></div>
        <div><b>{{ services.length }}</b><span>服务</span></div>
        <div><b>{{ processes.length }}</b><span>进程</span></div>
      </div>
    </section>

    <nav class="tools-nav" aria-label="系统工具">
      <button :class="{ active: toolsTab === 'startup' }" @click="toolsTab = 'startup'; loadStartupItems()"><span class="tools-nav-icon"><Power :size="18" /></span><span class="tools-nav-copy"><b>启动项</b><small>随开机运行的程序</small></span><ChevronRight :size="15" /></button>
      <button :class="{ active: toolsTab === 'ports' }" @click="toolsTab = 'ports'; loadPorts()"><span class="tools-nav-icon"><RadioTower :size="18" /></span><span class="tools-nav-copy"><b>端口占用</b><small>哪些进程占用了端口</small></span><ChevronRight :size="15" /></button>
      <button :class="{ active: toolsTab === 'services' }" @click="toolsTab = 'services'; loadServices()"><span class="tools-nav-icon"><Server :size="18" /></span><span class="tools-nav-copy"><b>系统服务</b><small>实时负载与启停控制</small></span><ChevronRight :size="15" /></button>
      <button :class="{ active: toolsTab === 'processes' }" @click="toolsTab = 'processes'; loadProcesses()"><span class="tools-nav-icon"><AppWindow :size="18" /></span><span class="tools-nav-copy"><b>进程管理</b><small>CPU / 内存实时视图</small></span><ChevronRight :size="15" /></button>
      <button :class="{ active: toolsTab === 'recycle' }" @click="toolsTab = 'recycle'; loadRecycleHealth()"><span class="tools-nav-icon"><ShieldCheck :size="18" /></span><span class="tools-nav-copy"><b>回收站索引</b><small>数据与索引配对检查</small></span><ChevronRight :size="15" /></button>
      <button :class="{ active: toolsTab === 'reserved' }" @click="toolsTab = 'reserved'"><span class="tools-nav-icon"><HardDrive :size="18" /></span><span class="tools-nav-copy"><b>系统占用</b><small>休眠 / 页面文件 / 还原点</small></span><ChevronRight :size="15" /></button>
      <button :class="{ active: toolsTab === 'tasks' }" @click="toolsTab = 'tasks'"><span class="tools-nav-icon"><CalendarClock :size="18" /></span><span class="tools-nav-copy"><b>计划任务</b><small>按证据分类，只读</small></span><ChevronRight :size="15" /></button>

    </nav>

    <template v-if="toolsTab === 'startup'">
      <section class="panel">
        <div class="panel-heading"><div><span class="panel-kicker">开机启动</span><h2>启动项管理</h2></div>
          <div class="panel-actions">
            <button class="button ghost" title="显示 / 隐藏完整路径" @click="toggleShowStartupPaths"><Eye :size="15" /> {{ showStartupPaths ? '隐藏路径' : '显示路径' }}</button>
            <button class="button ghost" :disabled="toolsBusy === 'startup'" @click="loadStartupItems()"><RefreshCw :size="15" :class="{ spin: toolsBusy === 'startup' }" /> 刷新</button>
          </div></div>
        <div v-if="!startupItems.length" class="empty-state"><LoaderCircle v-if="toolsBusy === 'startup'" :size="26" class="spin" /><p v-else>未检测到启动项，点击右上「刷新」重新枚举。</p></div>
        <div v-else class="tools-list startup-list">
          <div v-for="item in startupItems" :key="item.key" class="tools-row" :class="{ off: !item.enabled }">
            <span class="tools-row-icon plain"><img v-if="item.icon" :src="item.icon" alt="" /><Power v-else :size="16" /></span>
            <div class="tools-row-main">
              <b>{{ item.name }}</b>
              <small v-if="showStartupPaths" class="mono dim clickable" :title="item.filePath || item.command" @click="openStartupLocation(item)">{{ item.filePath || item.command }}</small>
              <small v-else-if="item.command && !item.location.includes('启动文件夹')" class="mono dim" :title="item.command">{{ item.command }}</small>
            </div>
            <span class="tools-location"><span :class="item.location.includes('启动文件夹') ? 'folder' : 'run'" :title="item.location">{{ shortLocation(item.location) }}</span></span>
            <label class="toggle" :title="item.enabled ? '点击禁用' : '点击恢复'">
              <input type="checkbox" :checked="item.enabled" :disabled="toolsBusy === item.key" @change="toggleStartupItem(item)" />
              <svg viewBox="0 0 60 30" class="tg-svg" :class="{ on: item.enabled }" aria-hidden="true">
                <rect class="tg-track" x="0" y="0" width="60" height="30" rx="15" />
                <circle class="tg-thumb" cx="15" cy="15" r="13" />
                <circle class="tg-hi" cx="13" cy="11" r="4" />
              </svg>
            </label>
          </div>
        </div>
        <p class="panel-footnote">路径默认折叠显示，点击蓝色小字可打开所在文件夹；「显示路径」开关展示完整路径。禁用会移除注册表值或重命名启动项，备份在应用数据目录可随时恢复。</p>
      </section>
    </template>

    <template v-else-if="toolsTab === 'ports'">
      <section class="panel">
        <div class="panel-heading"><div><span class="panel-kicker">网络端口</span><h2>端口占用</h2></div>
          <div class="panel-actions">
            <input v-model="portFilter" class="filter-input" placeholder="过滤端口 / 进程 / PID" />
            <div class="seg"><button :class="{ active: portFilterProtocol === 'all' }" @click="portFilterProtocol = 'all'">全部协议</button><button :class="{ active: portFilterProtocol === 'TCP' }" @click="portFilterProtocol = 'TCP'">TCP</button><button :class="{ active: portFilterProtocol === 'UDP' }" @click="portFilterProtocol = 'UDP'">UDP</button></div>
            <select v-model="portFilterState" class="filter-select">
              <option value="all">全部状态</option>
              <option v-for="s in PORT_STATES" :key="s" :value="s">{{ s }}</option>
            </select>
            <button class="button ghost" :disabled="toolsBusy === 'ports'" @click="loadPorts()"><RefreshCw :size="15" :class="{ spin: toolsBusy === 'ports' }" /> 刷新</button>
          </div></div>
        <div v-if="!filteredPorts.length" class="empty-state"><p>{{ ports.length ? '没有匹配的端口条目' : '暂无数据，点击「刷新」读取 netstat。' }}</p></div>
        <div v-else class="tools-list ports-list">
          <div v-for="p in filteredPorts" :key="`${p.pid}-${p.localAddress}-${p.localPort}-${p.remotePort}-${p.state}`" class="tools-row port-row">
            <span class="protocol-badge" :class="p.protocol.toLowerCase()">{{ p.protocol }}</span>
            <div class="port-addrs">
              <b class="mono">{{ p.localAddress }}:{{ p.localPort }}</b>
              <small v-if="p.remotePort && p.remotePort !== '*'" class="mono dim">→ {{ p.remoteAddress }}:{{ p.remotePort }}</small>
            </div>
            <span class="port-state" :class="p.state === 'LISTENING' ? 'listen' : 'other'"><i /><em>{{ p.state || '—' }}</em></span>
            <div class="tools-row-main port-main">
              <img v-if="iconOf(p.path)" :src="iconOf(p.path)" alt="" />
              <div><b>{{ p.process }}</b><small class="mono dim">PID {{ p.pid }}</small></div>
            </div>
            <button type="button" class="toggle" :title="killArmPid === p.pid ? '再次点击确认终止' : '结束进程 (taskkill /F)'" :disabled="toolsBusy === `kill:${p.pid}`" @click="armKill(p.pid)">
              <svg viewBox="0 0 60 30" class="tg-svg kill" :class="{ armed: killArmPid === p.pid }" aria-hidden="true"><rect class="tg-track" x="0" y="0" width="60" height="30" rx="15" /><circle class="tg-thumb" cx="15" cy="15" r="13" /><circle class="tg-hi" cx="13" cy="11" r="4" /></svg>
            </button>
          </div>
        </div>
        <p class="panel-footnote">共 {{ filteredPorts.length }} 条 · 「结束进程」以 taskkill /F 仅结束非系统关键进程。</p>
      </section>
    </template>

    <template v-else-if="toolsTab === 'services'">
      <section class="panel">
        <div class="panel-heading"><div><span class="panel-kicker">系统服务</span><h2>服务与负载</h2></div>
          <div class="panel-actions">
            <input v-model="serviceFilter" class="filter-input" placeholder="过滤服务名称" />
            <button class="button ghost" :disabled="toolsBusy === 'services'" @click="loadServices()"><RefreshCw :size="15" :class="{ spin: toolsBusy === 'services' }" /> 刷新</button>
          </div></div>
        <div v-if="!serviceOverview" class="empty-state"><LoaderCircle v-if="toolsBusy === 'services'" :size="26" class="spin" /><p v-else>点击「刷新」读取服务与系统负载。</p></div>
        <template v-else>
          <div class="meters-row">
            <div class="meter-card">
              <div class="meter-top"><b>CPU 占用</b><em>{{ sparkLatest(cpuHistory).toFixed(1) }}%</em></div>
              <svg class="spark" viewBox="0 0 100 30" preserveAspectRatio="none"><polyline v-if="cpuHistory.length > 1" :points="sparkPoints(cpuHistory)" /></svg>
              <span>每 2 秒实时采样 · 最近 {{ cpuHistory.length }} 次</span>
            </div>
            <div class="meter-card">
              <div class="meter-top"><b>物理内存</b><em>{{ sparkLatest(memHistory).toFixed(1) }}%</em></div>
              <svg class="spark mem" viewBox="0 0 100 30" preserveAspectRatio="none"><polyline v-if="memHistory.length > 1" :points="sparkPoints(memHistory)" /></svg>
              <span>{{ formatSize(serviceOverview.memoryUsedBytes) }} / {{ formatSize(serviceOverview.memoryTotalBytes) }}</span>
            </div>
            <div class="meter-card">
              <div class="meter-top"><b>服务状态</b><em>{{ services.filter(s => s.state === 'Running').length }} 运行中</em></div>
              <div class="meter-track mini"><i :style="{ width: `${services.length ? services.filter(s => s.state === 'Running').length / services.length * 100 : 0}%` }" /></div>
              <span>共 {{ services.length }} 个服务</span>
            </div>
          </div>
          <div class="tools-list svc-list">
            <div v-for="s in filteredServices" :key="s.name" class="tools-row svc-row">
              <span class="svc-state" :class="s.state === 'Running' ? 'run' : 'stopped'"><i /><em>{{ s.state === 'Running' ? '运行中' : '已停止' }}</em></span>
              <div class="tools-row-main"><b>{{ s.displayName }}</b><small class="mono dim" :title="s.name">{{ s.name }}</small></div>
              <span class="svc-mode" :title="s.startMode"><i :class="s.startMode === 'Automatic' || s.startMode === 'AutomaticDelayed' ? 'auto' : s.startMode === 'Manual' ? 'manual' : 'disabled'" /><em>{{ s.startMode === 'Automatic' ? '自动' : s.startMode === 'AutomaticDelayed' ? '自动(延迟)' : s.startMode === 'Manual' ? '手动' : s.startMode === 'Disabled' ? '已禁用' : s.startMode }}</em></span>
              <button type="button" class="toggle" :class="{ on: svcSwitchOn(s) }" :title="serviceArm === s.name ? '再次点击确认' : s.state === 'Running' ? '停止服务' : '启动服务'" :disabled="toolsBusy === `svc:${s.name}`" @click="armService(s.name)">
                <svg viewBox="0 0 60 30" class="tg-svg" :class="{ on: svcSwitchOn(s) }" aria-hidden="true"><rect class="tg-track" x="0" y="0" width="60" height="30" rx="15" /><circle class="tg-thumb" cx="15" cy="15" r="13" /><circle class="tg-hi" cx="13" cy="11" r="4" /></svg>
              </button>
            </div>
            <div v-if="!filteredServices.length" class="empty-state"><p>没有匹配的服务</p></div>
          </div>
        </template>
        <p class="panel-footnote">启动/停止服务需管理员权限。</p>
      </section>
    </template>

    <template v-else-if="toolsTab === 'tasks'">
      <TaskSchedulerPanel />
    </template>

    <template v-else-if="toolsTab === 'reserved'">
      <SystemReservedPanel />
    </template>

    <template v-else-if="toolsTab === 'recycle'">
      <section class="cleanup-list panel">
        <div class="cleanup-toolbar">
          <div><h2>回收站索引</h2><p>数据文件（$R）与索引记录（$I）的配对情况。孤儿索引会让资源管理器打开回收站变慢。</p></div>
          <div class="cleanup-actions">
            <button class="button secondary" :disabled="recycleHealthLoading" @click="loadRecycleHealth"><LoaderCircle v-if="recycleHealthLoading" :size="16" class="spin" /><Search v-else :size="16" /> 重新检查</button>
            <button class="button danger" :disabled="!recycleHealth?.totalOrphans" @click="purgeOrphans">{{ purgeArmed ? '再次点击确认' : '清理孤儿索引' }}</button>
          </div>
        </div>
        <div v-if="recycleHealth && recycleHealth.drives.length" class="table-wrap">
          <table>
            <thead><tr><th>盘符</th><th>索引 $I</th><th>数据 $R</th><th>孤儿</th><th>占用</th></tr></thead>
            <tbody>
              <tr v-for="d in recycleHealth.drives" :key="d.drive">
                <td><b>{{ d.drive }}</b></td>
                <td>{{ formatCount(d.indexFiles) }}</td>
                <td>{{ formatCount(d.dataFiles) }}</td>
                <td :class="{ 'text-danger': d.orphanIndexes > 0 }">{{ formatCount(d.orphanIndexes) }}</td>
                <td class="muted">{{ formatSize(d.orphanBytes) }}</td>
              </tr>
            </tbody>
          </table>
        </div>
        <div v-else-if="!recycleHealthLoading" class="no-matches">未发现回收站条目</div>
        <div class="cleanup-footnote"><ShieldCheck :size="16" /><span>共 {{ formatCount(recycleHealth?.totalOrphans ?? 0) }} 个孤儿索引 · {{ formatSize(recycleHealth?.totalOrphanBytes ?? 0) }}。清理只删索引，不删数据文件。</span></div>
      </section>
    </template>
    <template v-else-if="toolsTab === 'processes'">
      <section class="panel">
        <div class="panel-heading"><div><span class="panel-kicker">实时进程</span><h2>进程管理</h2></div>
          <div class="panel-actions">
            <input v-model="processFilter" class="filter-input" placeholder="过滤进程名 / PID / 公司" />
            <button class="button ghost" :disabled="toolsBusy === 'processes'" @click="loadProcesses()"><RefreshCw :size="15" :class="{ spin: toolsBusy === 'processes' }" /> 刷新</button>
          </div></div>
        <div v-if="!filteredProcesses.length" class="empty-state"><LoaderCircle v-if="toolsBusy === 'processes'" :size="26" class="spin" /><p v-else>暂无进程数据，点击「刷新」采样（约 1 秒）。</p></div>
        <div v-else class="tools-list proc-list">
          <div v-for="p in filteredProcesses" :key="p.pid" class="tools-row proc-row">
            <span class="tools-row-icon plain"><img v-if="iconOf(p.path)" :src="iconOf(p.path)" alt="" /><AppWindow v-else :size="16" /></span>
            <div class="tools-row-main"><b>{{ p.name }}</b><small v-if="p.windowTitle" class="dim" :title="p.windowTitle">{{ p.windowTitle }}</small><small v-else-if="p.company" class="dim">{{ p.company }}</small></div>
            <span class="proc-cpu"><b>{{ p.cpuPercent.toFixed(0) }}%</b><i><em :style="{ width: `${Math.min(100, p.cpuPercent)}%` }" /></i></span>
            <b class="proc-mem mono">{{ formatSize(p.memoryBytes) }}</b>
            <div class="proc-actions">
              <button class="icon-button" title="打开所在文件夹" :disabled="!p.path" @click="openProcessDir(p)"><FolderOpen :size="15" /></button>
              <button type="button" class="toggle" :title="killArmPid === p.pid ? '再次点击确认终止' : '结束进程'" :disabled="toolsBusy === `kill:${p.pid}`" @click="armKill(p.pid)">
                <svg viewBox="0 0 60 30" class="tg-svg kill" :class="{ armed: killArmPid === p.pid }" aria-hidden="true"><rect class="tg-track" x="0" y="0" width="60" height="30" rx="15" /><circle class="tg-thumb" cx="15" cy="15" r="13" /><circle class="tg-hi" cx="13" cy="11" r="4" /></svg>
              </button>
            </div>
          </div>
        </div>
        <p class="panel-footnote">CPU 为两次采样差值估算（约 0.9s 窗口），结束进程使用 taskkill /F，系统关键进程不可结束。</p>
      </section>
    </template>
  </div>
</template>
