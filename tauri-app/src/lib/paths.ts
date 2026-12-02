/**
 * 路径与文件类型判定。
 *
 * 从 `App.vue` 抽出。这三个函数原本都只做字符串处理，不碰任何响应式状态，
 * 属于零风险的搬运对象——抽出来之后可以脱离界面直接跑基线。
 *
 * 行为与抽出前逐字一致，回归基线见 `scripts/paths-check.mjs`。
 */

/** 统一成反斜杠、去掉结尾多余的分隔符。 */
export function normalizeWinPath(path: string): string {
  return path.replace(/\//g, '\\').replace(/\\+$/, '')
}

export interface RegionTag {
  id: string
  label: string
  color: string
}

/**
 * 按路径猜「这块空间属于什么」。
 *
 * 判定优先级即下方顺序：先认用户缓存，再认用户文档，最后才是系统与项目，
 * 因为 `C:\Users\x\AppData\...` 同时命中 "users" 与其它规则。
 */
export function classifyRegion(path: string): RegionTag {
  const p = normalizeWinPath(path).toLowerCase()
  const drive = p.slice(0, 2)
  if (
    p.includes('\\users\\') &&
    (p.includes('\\appdata\\local\\temp') ||
      p.includes('\\appdata\\local\\packages') ||
      p.includes('\\appdata\\roaming'))
  ) {
    return { id: 'user-cache', label: '用户缓存/应用数据', color: '#f59e0b' }
  }
  if (
    p.includes('\\users\\') &&
    (p.includes('\\downloads') ||
      p.includes('\\desktop') ||
      p.includes('\\documents') ||
      p.includes('\\videos') ||
      p.includes('\\pictures') ||
      p.includes('\\music'))
  ) {
    return { id: 'user-files', label: '用户文档与下载', color: '#3b82f6' }
  }
  if (p.includes('\\users\\')) return { id: 'user-other', label: '其他用户目录', color: '#6366f1' }
  if (
    p.includes('\\program files') ||
    p.includes('\\program files (x86)') ||
    p.includes('\\windows\\') ||
    p.includes('\\programdata\\')
  ) {
    return { id: 'system-apps', label: '系统与已装程序', color: '#ef4444' }
  }
  if (p.includes('\\$recycle.bin') || p.includes('\\system volume information')) {
    return { id: 'system-meta', label: '系统元数据', color: '#94a3b8' }
  }
  if (
    /\\(projects?|code|repos?|dev|src|work|workspace|github|gitlab)\\/i.test(p) ||
    p.includes('\\node_modules') ||
    p.includes('\\target\\')
  ) {
    return { id: 'projects', label: '项目与开发', color: '#10b981' }
  }
  if (p.includes('\\games') || p.includes('\\steam') || p.includes('\\epic') || p.includes('\\xbox')) {
    return { id: 'games', label: '游戏', color: '#a855f7' }
  }
  return { id: 'other', label: `${drive.toUpperCase()} 其他`, color: '#64748b' }
}

/** 按扩展名归类，用于「文件类型」视图。 */
export function fileKindLabel(name: string): string {
  const ext = name.includes('.') ? name.split('.').pop()!.toLowerCase() : ''
  if (['exe', 'msi', 'msix', 'apk', 'dmg', 'pkg'].includes(ext)) return '安装包'
  if (['iso', 'img', 'vhd', 'vhdx', 'wim'].includes(ext)) return '镜像'
  if (['zip', '7z', 'rar', 'tar', 'gz', 'bz2', 'xz', 'cab'].includes(ext)) return '压缩包'
  if (['mp4', 'mkv', 'avi', 'mov', 'wmv', 'flv', 'webm', 'm4v'].includes(ext)) return '视频'
  if (['mp3', 'flac', 'wav', 'aac', 'm4a', 'ogg', 'wma'].includes(ext)) return '音频'
  if (['jpg', 'jpeg', 'png', 'gif', 'webp', 'bmp', 'tiff', 'psd', 'raw'].includes(ext)) return '图片'
  if (['pdf', 'doc', 'docx', 'xls', 'xlsx', 'ppt', 'pptx', 'txt', 'md'].includes(ext)) return '文档'
  return '其他'
}
