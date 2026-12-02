/**
 * 展示用格式化函数。
 *
 * 从 `App.vue` 与 `MediaCenter.vue` 里各复制一份的 `formatSize` 合并而来——
 * 两份实现逐字相同，留着必然分叉。
 *
 * **行为与合并前完全一致**，包括几个容易被当成 bug 的点：
 * - `formatSize(0)` 得到 `0 B`（B/KB 一档不保留小数）
 * - 负数不做特殊处理，会原样带负号
 * - 超过 TB 时继续用 TB 显示（如 `1024.0 TB`），不引入 PB
 *
 * 回归基线由 `scripts/format-check.mjs` 固定，改动前先跑它。
 */

const SIZE_UNITS = ['B', 'KB', 'MB', 'GB', 'TB'] as const

export function formatSize(bytes = 0): string {
  const units = SIZE_UNITS
  let value = bytes
  let unit = 0
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024
    unit += 1
  }
  return `${value.toFixed(unit < 2 ? 0 : 1)} ${units[unit]}`
}

export function formatCount(value = 0): string {
  return new Intl.NumberFormat('zh-CN').format(value)
}
