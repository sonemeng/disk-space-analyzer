//! 清理记录 + 系统回收站工具。
//! 删除文件仍走 Windows 系统回收站（不额外占空间、资源管理器可见、卸载无残留），
//! 应用内只记录"每次清理删了什么"（来源/标签/大小/路径清单），
//! 并提供打开/清空系统回收站的入口。
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// 应用数据根目录（app_data_dir/recycle-bin），由 main.rs setup 时初始化
static BIN_ROOT: OnceLock<PathBuf> = OnceLock::new();

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredItem {
    /// 原路径
    pub original: String,
    /// 文件大小（记录用）
    pub size: u64,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecycleEntry {
    pub id: String,
    pub created_at: String,
    pub source: String,
    pub label: String,
    pub total_bytes: u64,
    pub file_count: u64,
    pub items: Vec<StoredItem>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecycleSummary {
    pub entries: Vec<RecycleEntry>,
    pub total_bytes: u64,
}

pub fn init(root: PathBuf) -> Result<(), String> {
    if BIN_ROOT.set(root.clone()).is_err() {
        return Ok(()); // 已初始化
    }
    fs::create_dir_all(&root).map_err(|e| format!("无法创建回收站记录目录: {e}"))
}

fn bin_dir() -> Result<&'static PathBuf, String> {
    BIN_ROOT.get().ok_or_else(|| "回收站记录未初始化".into())
}

fn entries_path() -> Result<PathBuf, String> {
    Ok(bin_dir()?.join("entries.json"))
}

fn now_string() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}.{:03}", now.as_secs(), now.subsec_millis())
}

fn read_entries() -> Result<Vec<RecycleEntry>, String> {
    let path = entries_path()?;
    if !path.exists() {
        return Ok(Vec::new());
    }
    let content = fs::read_to_string(&path).map_err(|e| format!("读取清理记录失败: {e}"))?;
    if content.trim().is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str(&content).map_err(|e| format!("解析清理记录失败: {e}"))
}

fn write_entries(entries: &[RecycleEntry]) -> Result<(), String> {
    let path = entries_path()?;
    let content =
        serde_json::to_string_pretty(entries).map_err(|e| format!("序列化清理记录失败: {e}"))?;
    fs::write(path, content).map_err(|e| format!("保存清理记录失败: {e}"))
}

fn size_of_path(path: &Path) -> u64 {
    let metadata = fs::metadata(path);
    match metadata {
        Ok(m) if m.is_file() => m.len(),
        Ok(_) => walkdir::WalkDir::new(path)
            .follow_links(false)
            .into_iter()
            .flatten()
            .filter_map(|e| e.metadata().ok())
            .filter(|m| m.is_file())
            .fold(0_u64, |acc, m| acc.saturating_add(m.len())),
        Err(_) => 0,
    }
}

/// 记录一次清理动作（文件已由调用方移入系统回收站）
/// 把 `(路径, 字节数)` 转成存储条目。
///
/// 单独抽出来是为了可被测试直接验证：`record_cleanup` 依赖全局 store，
/// 多个用例并行时会互相清空，不适合断言内容。
fn to_stored_items(items_in: Vec<(PathBuf, u64)>) -> Vec<StoredItem> {
    items_in
        .into_iter()
        .map(|(path, size)| StoredItem {
            original: path.to_string_lossy().into_owned(),
            size,
        })
        .collect()
}

/// 记录一次清理。
///
/// `items` 必须是 `(路径, 字节数)`，且**字节数要在移入回收站之前**取好：
/// 移到回收站后原路径已不存在，任何事后统计都只能得到 0。
pub fn record_cleanup(
    items_in: Vec<(PathBuf, u64)>,
    source: &str,
    label: &str,
) -> Result<(), String> {
    if items_in.is_empty() {
        return Ok(());
    }
    let mut entries = read_entries()?;
    let items = to_stored_items(items_in);
    let total_bytes: u64 = items.iter().map(|item| item.size).sum();
    entries.push(RecycleEntry {
        id: now_string(),
        created_at: now_string(),
        source: source.to_string(),
        label: label.to_string(),
        total_bytes,
        file_count: items.len() as u64,
        items,
    });
    // 最多保留 200 条记录，超出丢弃最旧的
    if entries.len() > 200 {
        entries.drain(..entries.len() - 200);
    }
    write_entries(&entries)
}

pub fn list_entries() -> Result<RecycleSummary, String> {
    let entries = read_entries()?;
    let total_bytes: u64 = entries.iter().map(|e| e.total_bytes).sum();
    Ok(RecycleSummary {
        entries,
        total_bytes,
    })
}

pub fn clear_entries() -> Result<(), String> {
    write_entries(&[])
}

/// 统计系统回收站（$Recycle.Bin）占用大小
pub fn system_bin_bytes() -> u64 {    let mut total = 0_u64;
    for drive_letter in (b'A'..=b'Z').map(|b| (b as char).to_string()) {
        let root = PathBuf::from(format!("{drive_letter}:\\"));
        if !root.exists() {
            continue;
        }
        let bin = root.join("$Recycle.Bin");
        total = total.saturating_add(size_of_path(&bin));
    }
    total
}

/// 打开系统回收站窗口
#[cfg(windows)]
pub fn open_system_bin() -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let verb: Vec<u16> = std::ffi::OsStr::new("open")
        .encode_wide()
        .chain(Some(0))
        .collect();
    let target: Vec<u16> =
        std::ffi::OsStr::new("shell:RecycleBinFolder")
            .encode_wide()
            .chain(Some(0))
            .collect();
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize > 32 {
        Ok(())
    } else {
        Err("无法打开系统回收站".into())
    }
}

#[cfg(not(windows))]
pub fn open_system_bin() -> Result<(), String> {
    Err("此操作仅支持 Windows".into())
}

/// 清空系统回收站（不可恢复）
#[cfg(windows)]
pub fn empty_system_bin() -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::{SHEmptyRecycleBinW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI};
    let result = unsafe { SHEmptyRecycleBinW(std::ptr::null_mut(), std::ptr::null(), SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI) };
    if result == 0 {
        Ok(())
    } else {
        Err(format!("清空系统回收站失败，错误码 {result}"))
    }
}

#[cfg(not(windows))]
pub fn empty_system_bin() -> Result<(), String> {
    Err("此操作仅支持 Windows".into())
}

/// 历史清理快照（清理前自动记录，供后续对比查看）
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupSnapshot {
    pub id: String,
    pub created_at: String,
    pub drive: String,
    pub entries: Vec<SnapshotEntry>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotEntry {
    pub source: String,
    pub label: String,
    pub paths: Vec<SnapshotPath>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotPath {
    pub path: String,
    pub size: u64,
    pub modified_days: Option<u64>,
}

pub fn save_cleanup_snapshot(
    drive: &str,
    from_entries: Vec<SnapshotEntry>,
) -> Result<String, String> {
    let dir = bin_dir()?.parent().unwrap().join("cleanup-snapshots");
    fs::create_dir_all(&dir).map_err(|e| format!("无法创建快照目录: {e}"))?;
    let id = now_string();
    let snapshot = CleanupSnapshot {
        id: id.clone(),
        created_at: now_string(),
        drive: drive.to_string(),
        entries: from_entries,
    };
    let path = dir.join(format!("{id}.json"));
    let content = serde_json::to_string_pretty(&snapshot)
        .map_err(|e| format!("序列化快照失败: {e}"))?;
    fs::write(path, content).map_err(|e| format!("保存快照失败: {e}"))?;
    Ok(id)
}

pub fn list_cleanup_snapshots() -> Result<Vec<CleanupSnapshot>, String> {
    let dir = bin_dir()?.parent().unwrap().join("cleanup-snapshots");
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut result = Vec::new();
    for entry in fs::read_dir(&dir).map_err(|e| format!("读取快照目录失败: {e}"))? {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry.path().extension().map(|e| e == "json").unwrap_or(false) {
            if let Ok(content) = fs::read_to_string(entry.path()) {
                if let Ok(snap) = serde_json::from_str::<CleanupSnapshot>(&content) {
                    result.push(snap);
                }
            }
        }
    }
    result.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    Ok(result)
}

pub fn delete_cleanup_snapshot(id: &str) -> Result<(), String> {
    let dir = bin_dir()?.parent().unwrap().join("cleanup-snapshots");
    let path = dir.join(format!("{id}.json"));
    if path.exists() {
        fs::remove_file(path).map_err(|e| format!("删除快照失败: {e}"))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 系统回收站健康检查
//
// Windows 回收站每删除一个顶层项，会在 <盘>:\$Recycle.Bin\<SID>\ 下留下一对文件：
//   $R<ID>  实际数据（文件或目录）
//   $I<ID>  索引元数据（原路径、删除时间、大小）
// 条目过多时系统"清空回收站"可能中途失败：$R 已删（空间释放），$I 残留成"孤儿"。
// 资源管理器打开回收站要逐条解析 $I 并核对 $R，孤儿会让它反复失败重试，表现为打开卡死。
// ---------------------------------------------------------------------------

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecycleDriveHealth {
    pub drive: String,
    /// false 表示存在无权限访问的 SID 目录（如 S-1-5-18），统计不完整
    pub accessible: bool,
    pub index_files: u64,
    pub data_files: u64,
    pub orphan_indexes: u64,
    pub orphan_bytes: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecycleHealth {
    pub drives: Vec<RecycleDriveHealth>,
    pub total_orphans: u64,
    pub total_orphan_bytes: u64,
}

#[cfg(windows)]
fn collect_orphans() -> (RecycleHealth, Vec<std::path::PathBuf>) {
    let mut drives = Vec::new();
    let mut orphan_paths = Vec::new();

    for letter in b'A'..=b'Z' {
        let drive = format!("{}:", letter as char);
        let root = PathBuf::from(format!("{drive}\\$Recycle.Bin"));
        if !root.is_dir() {
            continue;
        }

        let mut accessible = true;
        let mut index_files = 0_u64;
        let mut data_files = 0_u64;
        let mut orphan_indexes = 0_u64;
        let mut orphan_bytes = 0_u64;

        let Ok(sids) = fs::read_dir(&root) else {
            continue;
        };
        for sid in sids.flatten() {
            let sid_dir = sid.path();
            if !sid_dir.is_dir() {
                continue;
            }
            let Ok(entries) = fs::read_dir(&sid_dir) else {
                // 典型：S-1-5-18 需要 SYSTEM 权限
                accessible = false;
                continue;
            };
            // 每个 SID 目录内独立配对：`$R`/`$I` 的 ID 只在同一 SID 目录内唯一。
            // 跨 SID 共用一个集合会把「另一个 SID 的同名 ID」当成有效数据，
            // 从而漏判孤儿（不危险，但清理不彻底）。
            let mut data_ids: std::collections::HashSet<String> =
                std::collections::HashSet::new();
            // (ID, 索引文件大小, 索引文件路径)
            let mut index_entries: Vec<(String, u64, PathBuf)> = Vec::new();
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                let upper = name.to_ascii_uppercase();
                if let Some(rest) = upper.strip_prefix("$R") {
                    data_ids.insert(rest.to_string());
                } else if let Some(rest) = upper.strip_prefix("$I") {
                    index_files += 1;
                    let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                    index_entries.push((rest.to_string(), size, entry.path()));
                }
            }
            data_files += data_ids.len() as u64;
            for (id, size, path) in index_entries {
                if !data_ids.contains(&id) {
                    orphan_indexes += 1;
                    orphan_bytes = orphan_bytes.saturating_add(size);
                    orphan_paths.push(path);
                }
            }
        }

        if index_files == 0 && data_files == 0 && accessible {
            continue;
        }

        drives.push(RecycleDriveHealth {
            drive,
            accessible,
            index_files,
            data_files,
            orphan_indexes,
            orphan_bytes,
        });
    }

    let total_orphans = drives.iter().map(|d| d.orphan_indexes).sum();
    let total_orphan_bytes = drives.iter().map(|d| d.orphan_bytes).sum();
    (
        RecycleHealth {
            drives,
            total_orphans,
            total_orphan_bytes,
        },
        orphan_paths,
    )
}

#[cfg(not(windows))]
fn collect_orphans() -> (RecycleHealth, Vec<std::path::PathBuf>) {
    (
        RecycleHealth {
            drives: Vec::new(),
            total_orphans: 0,
            total_orphan_bytes: 0,
        },
        Vec::new(),
    )
}

/// 只读扫描各盘回收站，统计 `$I` / `$R` 与孤儿索引。
pub fn system_health() -> RecycleHealth {
    collect_orphans().0
}

/// 删除孤儿 `$I` 索引。**只删索引，不触碰任何 `$R` 数据文件**。
/// 返回 (已删除, 失败)。
pub fn purge_orphan_indexes() -> (u64, u64) {
    let (_, paths) = collect_orphans();
    let mut removed = 0_u64;
    let mut failed = 0_u64;
    for path in paths {
        match fs::remove_file(&path) {
            Ok(()) => removed += 1,
            Err(_) => failed += 1,
        }
    }
    (removed, failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(name: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join(format!("disk-analyzer-recycle-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn records_cleanup_entries_and_caps_at_200() {
        let root = temp_root("record");
        init(root.join("bin")).unwrap();
        let src = root.join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("a.txt"), "hello".as_bytes()).unwrap();

        record_cleanup(vec![(src.join("a.txt"), 5)], "测试", "单测文件").unwrap();
        let summary = list_entries().unwrap();
        assert_eq!(summary.entries.len(), 1);
        assert_eq!(summary.entries[0].file_count, 1);
        assert_eq!(summary.total_bytes, 5);

        for _ in 0..210 {
            record_cleanup(vec![(src.join("a.txt"), 5)], "测试", "批量").unwrap();
        }
        assert_eq!(list_entries().unwrap().entries.len(), 200);

        clear_entries().unwrap();
        assert!(list_entries().unwrap().entries.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    /// 记录必须使用调用方传入的字节数，而不是再去 stat 已移走的路径。
    #[test]
    fn record_cleanup_keeps_size_of_removed_paths() {
        let gone = PathBuf::from(r"C:\not\exist\x.bin");
        let items = to_stored_items(vec![(gone, 12_345)]);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].size, 12_345, "应保留调用方传入的字节数，不得回填 0");
        let total: u64 = items.iter().map(|i| i.size).sum();
        assert_eq!(total, 12_345);
    }

    /// 只读校验：真实扫描本机回收站，断言统计自洽，并打印实测值供对账。
    /// 不硬编码具体数字（各机器不同），只保证结构正确。
    #[test]
    fn system_health_is_self_consistent() {
        let health = system_health();
        let sum_orphans: u64 = health.drives.iter().map(|d| d.orphan_indexes).sum();
        assert_eq!(health.total_orphans, sum_orphans, "汇总数应等于各盘之和");
        for drive in &health.drives {
            assert!(
                drive.orphan_indexes <= drive.index_files,
                "孤儿数不应超过索引总数（{}）",
                drive.drive
            );
        }
        eprintln!(
            "[health] 盘数={} 孤儿={} 孤儿占用={}B",
            health.drives.len(),
            health.total_orphans,
            health.total_orphan_bytes
        );
        for drive in &health.drives {
            eprintln!(
                "[health] {} $I={} $R={} 孤儿={} 可访问={}",
                drive.drive, drive.index_files, drive.data_files, drive.orphan_indexes, drive.accessible
            );
        }
    }
}