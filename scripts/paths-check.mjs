/**
 * paths.ts 的回归基线。
 *
 * 三个函数都从 App.vue 原样搬出，期望值是**搬运前实测得到的**，
 * 用来保证搬家不改行为。运行：
 *   node --experimental-strip-types scripts/paths-check.mjs
 */
import { classifyRegion, fileKindLabel, normalizeWinPath } from '../tauri-app/src/lib/paths.ts'

const NORMALIZE = [
  ['C:/Users/a/b', 'C:\\Users\\a\\b'],
  ['C:\\Users\\a\\b\\\\', 'C:\\Users\\a\\b'],
  ['D:/x/', 'D:\\x'],
  ['', ''],
]

const KIND = [
  ['setup.exe', '安装包'],
  ['win11.ISO', '镜像'],
  ['a.7z', '压缩包'],
  ['movie.MKV', '视频'],
  ['song.flac', '音频'],
  ['pic.PNG', '图片'],
  ['doc.pdf', '文档'],
  ['noext', '其他'],
  ['archive.tar.gz', '压缩包'], // 取最后一个点后的扩展
  ['.gitignore', '其他'], // 隐藏文件最后一个点后是 gitignore
]

const REGION = [
  ['C:\\Users\\a\\AppData\\Local\\Temp\\x', 'user-cache'],
  ['C:\\Users\\a\\Downloads\\big.iso', 'user-files'],
  ['C:\\Users\\a\\something', 'user-other'],
  ['C:\\Program Files\\App\\a.dll', 'system-apps'],
  ['C:\\Windows\\System32\\x', 'system-apps'],
  ['C:\\$Recycle.Bin\\S-1-5\\$R123', 'system-meta'],
  ['E:\\projects\\foo\\node_modules\\x', 'projects'],
  ['E:\\code\\bar\\x', 'projects'],
  ['E:\\Steam\\steamapps\\x', 'games'],
  ['E:\\data\\video.mp4', 'other'],
]

let failed = 0

for (const [input, expected] of NORMALIZE) {
  const actual = normalizeWinPath(input)
  if (actual !== expected) {
    failed += 1
    console.error(`[paths] normalizeWinPath(${JSON.stringify(input)}) = ${JSON.stringify(actual)}，期望 ${JSON.stringify(expected)}`)
  }
}

for (const [input, expected] of KIND) {
  const actual = fileKindLabel(input)
  if (actual !== expected) {
    failed += 1
    console.error(`[paths] fileKindLabel(${input}) = ${actual}，期望 ${expected}`)
  }
}

for (const [input, expected] of REGION) {
  const actual = classifyRegion(input).id
  if (actual !== expected) {
    failed += 1
    console.error(`[paths] classifyRegion(${input}).id = ${actual}，期望 ${expected}`)
  }
}

// 兜底分支的标签带盘符，单独校验
const other = classifyRegion('E:\\data\\video.mp4')
if (other.label !== 'E: 其他') {
  failed += 1
  console.error(`[paths] 兜底标签 = ${other.label}，期望 "E: 其他"`)
}

if (failed > 0) {
  console.error(`[paths] ${failed} 项不符`)
  process.exit(1)
}
console.log(
  `[paths] 全部通过：normalize ${NORMALIZE.length}、kind ${KIND.length}、region ${REGION.length} + 兜底标签`,
)
