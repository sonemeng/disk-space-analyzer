/**
 * formatSize / formatCount 的回归基线。
 *
 * 这两个函数原本在 App.vue 与 MediaCenter.vue 里各有一份完全相同的副本，
 * 合并时用这个脚本采集「合并前」的实际输出并固定下来，确保搬家不改行为。
 *
 * 运行：node --experimental-strip-types scripts/format-check.mjs
 * （Node 22 自带类型剥离，不需要额外依赖或测试框架）
 */
import { formatSize, formatCount } from '../tauri-app/src/lib/format.ts'

// 合并前的实际输出，逐条固定
const SIZE_CASES = [
  [0, '0 B'],
  [1, '1 B'],
  [1023, '1023 B'],
  [1024, '1 KB'],
  [1536, '2 KB'], // 1.5 在 B/KB 档被 toFixed(0) 四舍五入
  [1024 * 1024 - 1, '1024 KB'],
  [1024 * 1024, '1.0 MB'],
  [1024 * 1024 * 1024, '1.0 GB'],
  [1.5 * 1024 * 1024 * 1024, '1.5 GB'],
  [1024 ** 4, '1.0 TB'],
  [1024 ** 5, '1024.0 TB'], // 不引入 PB，继续用 TB
  // 负数不参与单位换算（while 条件 value >= 1024 对负数不成立）
  [-2048, '-2048 B'],
]

const COUNT_CASES = [
  [0, '0'],
  [9, '9'],
  [999, '999'],
  [1000, '1,000'],
  [1234567, '1,234,567'],
]

let failed = 0
for (const [input, expected] of SIZE_CASES) {
  const actual = formatSize(input)
  if (actual !== expected) {
    failed += 1
    console.error(`[format] formatSize(${input}) = "${actual}"，期望 "${expected}"`)
  }
}
for (const [input, expected] of COUNT_CASES) {
  const actual = formatCount(input)
  if (actual !== expected) {
    failed += 1
    console.error(`[format] formatCount(${input}) = "${actual}"，期望 "${expected}"`)
  }
}

if (failed > 0) {
  console.error(`[format] ${failed} 项不符`)
  process.exit(1)
}
console.log(
  `[format] 全部通过：size ${SIZE_CASES.length} 项、count ${COUNT_CASES.length} 项`,
)
