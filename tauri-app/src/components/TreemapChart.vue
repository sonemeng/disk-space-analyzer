<script setup lang="ts">
/**
 * 目录占用方块图（squarified treemap）。
 *
 * 只负责「把 (名称, 大小) 画成面积成比例的方块」，不含业务判断。
 * 面积与字节数严格成正比，因此能一眼看出「哪一块最大」——
 * 这是列表排行做不到的（列表只能按顺序念数字）。
 */
import { computed, ref } from 'vue'

export interface TreemapItem {
  name: string
  path: string
  size: number
}

const props = withDefaults(
  defineProps<{
    items: TreemapItem[]
    /** 最多画多少块，其余合并成「其它」 */
    maxCells?: number
  }>(),
  { maxCells: 24 },
)

const emit = defineEmits<{ (e: 'select', path: string): void }>()

interface Cell {
  item: TreemapItem
  /** 百分比坐标 0-100 */
  x: number
  y: number
  w: number
  h: number
}

/** 色板：按序号取，保证相邻块颜色可区分 */
const PALETTE = [
  '#e8583e', '#e79a3c', '#4b8dcc', '#38a47c', '#8b6cc9',
  '#d9698a', '#5aa8a0', '#c9a227', '#7a8ea8', '#b05f3c',
]

const hovered = ref<string | null>(null)

const cells = computed<Cell[]>(() => {
  const usable = props.items.filter(i => i.size > 0)
  if (!usable.length) return []

  const sorted = [...usable].sort((a, b) => b.size - a.size)
  let head = sorted
  const rest: TreemapItem[] = []
  if (sorted.length > props.maxCells) {
    head = sorted.slice(0, props.maxCells - 1)
    const tail = sorted.slice(props.maxCells - 1)
    rest.push({
      name: `其它 ${tail.length} 项`,
      path: '',
      size: tail.reduce((sum, i) => sum + i.size, 0),
    })
  }
  const all = [...head, ...rest]
  return squarify(all, 0, 0, 100, 100)
})

/**
 * squarified treemap：每次取一行放进短边，直到长宽比变差再换行。
 * 参考 Bruls/Huizing/van Wijk 的经典做法，用一个简化的 worst 度量。
 */
function squarify(items: TreemapItem[], x: number, y: number, w: number, h: number): Cell[] {
  const out: Cell[] = []
  const total = items.reduce((sum, i) => sum + i.size, 0)
  if (total <= 0 || w <= 0 || h <= 0) return out

  // 把字节换算成面积
  const scaled = items.map(item => ({ item, area: (item.size / total) * w * h }))
  let rest = scaled
  let rect = { x, y, w, h }

  while (rest.length) {
    const shortSide = Math.min(rect.w, rect.h)
    let row: typeof rest = []
    let best = Number.POSITIVE_INFINITY

    for (const entry of rest) {
      const candidate = [...row, entry]
      const ratio = worstRatio(candidate, shortSide)
      if (ratio > best) break
      best = ratio
      row = candidate
    }
    if (!row.length) row = [rest[0]]

    const rowArea = row.reduce((sum, r) => sum + r.area, 0)
    // 宽矩形切竖条（固定宽度、按面积分高度），高矩形切横条（反过来）
    const vertical = rect.w >= rect.h
    const thickness = vertical
      ? rowArea / Math.max(rect.h, Number.EPSILON)
      : rowArea / Math.max(rect.w, Number.EPSILON)

    let cursor = vertical ? rect.y : rect.x
    for (const entry of row) {
      const span = entry.area / Math.max(thickness, Number.EPSILON)
      if (vertical) {
        // 竖条：宽 = thickness，高 = span
        out.push({ item: entry.item, x: rect.x, y: cursor, w: thickness, h: span })
      } else {
        // 横条：宽 = span，高 = thickness
        out.push({ item: entry.item, x: cursor, y: rect.y, w: span, h: thickness })
      }
      cursor += span
    }

    if (vertical) {
      rect = { x: rect.x + thickness, y: rect.y, w: rect.w - thickness, h: rect.h }
    } else {
      rect = { x: rect.x, y: rect.y + thickness, w: rect.w, h: rect.h - thickness }
    }
    rest = rest.slice(row.length)
  }

  return out
}

/** 行内最差长宽比，越小越接近正方形 */
function worstRatio(row: { area: number }[], side: number): number {
  if (!row.length || side <= 0) return Number.POSITIVE_INFINITY
  const sum = row.reduce((s, r) => s + r.area, 0)
  const max = Math.max(...row.map(r => r.area))
  const min = Math.min(...row.map(r => r.area))
  if (sum <= 0 || min <= 0) return Number.POSITIVE_INFINITY
  return Math.max((side * side * max) / (sum * sum), (sum * sum) / (side * side * min))
}

function colorOf(index: number): string {
  return PALETTE[index % PALETTE.length]
}

/** 面积太小的块不写字，否则全是重叠的碎字 */
function showLabel(cell: Cell): boolean {
  return cell.w > 11 && cell.h > 9
}

function sizeText(bytes: number): string {
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let value = bytes
  let unit = 0
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024
    unit += 1
  }
  return `${value >= 100 || unit === 0 ? Math.round(value) : value.toFixed(1)} ${units[unit]}`
}
</script>

<template>
  <div class="treemap" role="img" aria-label="目录占用方块图">
    <div
      v-for="(cell, index) in cells"
      :key="cell.item.path || cell.item.name"
      class="treemap-cell"
      :class="{ hovered: hovered === (cell.item.path || cell.item.name) }"
      :style="{
        left: cell.x + '%',
        top: cell.y + '%',
        width: cell.w + '%',
        height: cell.h + '%',
        background: colorOf(index),
      }"
      :title="`${cell.item.name} · ${sizeText(cell.item.size)}`"
      @mouseenter="hovered = cell.item.path || cell.item.name"
      @mouseleave="hovered = null"
      @click="cell.item.path && emit('select', cell.item.path)"
    >
      <template v-if="showLabel(cell)">
        <b>{{ cell.item.name }}</b>
        <small>{{ sizeText(cell.item.size) }}</small>
      </template>
    </div>
    <p v-if="!cells.length" class="treemap-empty">扫描后显示</p>
  </div>
</template>

<style scoped>
.treemap {
  position: relative;
  width: 100%;
  aspect-ratio: 16 / 9;
  min-height: 240px;
  border-radius: 6px;
  overflow: hidden;
  background: #f2f4f7;
}
.treemap-cell {
  position: absolute;
  box-sizing: border-box;
  border: 1px solid #ffffffcc;
  border-radius: 2px;
  padding: 6px 7px;
  overflow: hidden;
  cursor: pointer;
  transition: filter 0.12s ease;
}
.treemap-cell:hover,
.treemap-cell.hovered {
  filter: brightness(1.08) saturate(1.05);
  z-index: 1;
}
.treemap-cell b {
  display: block;
  color: #fff;
  font-size: 11px;
  line-height: 1.25;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  text-shadow: 0 1px 2px #00000040;
}
.treemap-cell small {
  display: block;
  margin-top: 2px;
  color: #ffffffdd;
  font-size: 9px;
  text-shadow: 0 1px 2px #00000040;
}
.treemap-empty {
  position: absolute;
  inset: 0;
  display: grid;
  place-items: center;
  margin: 0;
  color: #98a2b3;
  font-size: 10px;
}
</style>
