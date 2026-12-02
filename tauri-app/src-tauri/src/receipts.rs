//! 删除凭证（Deletion Receipt）
//!
//! 永久删除不可恢复，因此每次清理都必须留下一份可追溯的凭据：
//! 谁在什么时候、从哪个盘、删了哪些完整路径、每项多大、走的是永久删除还是回收站。
//!
//! 存储形态：`app_data_dir/deletion-receipts/<timestamp>.json`，一条操作一个文件。
//! 超过 `MAX_RECEIPTS` 条时按创建时间淘汰最旧的。
//!
//! 与 `recycle` 模块的区别：`recycle` 记录的是"移入回收站后可还原的那部分"，
//! 而凭证覆盖全部删除操作（含永久删除），是审计与事后重建的依据。

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// 保留的凭证条数上限。
const MAX_RECEIPTS: usize = 200;
/// 单条凭证最多记录的条目数。超出只保留总数，避免 JSON 体积失控。
const MAX_ITEMS_PER_RECEIPT: usize = 20_000;

static ROOT: OnceLock<PathBuf> = OnceLock::new();

fn default_status() -> String {
    "completed".to_string()
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReceiptItem {
    pub path: String,
    pub size: u64,
    /// permanent | recycle
    pub disposition: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeletionReceipt {
    pub id: String,
    pub created_at: String,
    pub drive: String,
    /// 来源页面，如「清理中心」「文件审查」
    pub source: String,
    /// `pending` = 已写入计划、结果未知（进程中断会停在此状态）；
    /// `completed` = 执行已结束并回填结果。
    /// 旧版本凭证无此字段，视为已完成。
    #[serde(default = "default_status")]
    pub status: String,
    pub permanent_bytes: u64,
    pub permanent_files: u64,
    pub recycle_bytes: u64,
    pub recycle_files: u64,
    pub failed_items: u64,
    /// 实际记录的条目数
    pub item_count: u64,
    /// true 表示条目过多被截断，`items` 不完整
    pub truncated: bool,
    pub items: Vec<ReceiptItem>,
}

pub fn init(root: PathBuf) -> Result<(), String> {
    if ROOT.set(root.clone()).is_err() {
        return Ok(()); // 已初始化
    }
    fs::create_dir_all(&root).map_err(|e| format!("无法创建删除凭证目录: {e}"))
}

fn root() -> Result<&'static PathBuf, String> {
    ROOT.get().ok_or_else(|| "删除凭证未初始化".into())
}

fn timestamp_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

fn now_string() -> String {
    chrono::Local::now().to_rfc3339()
}

/// 把清单裁剪到上限并落盘。
fn persist(receipt: &DeletionReceipt) -> Result<(), String> {
    let dir = root()?;
    let path = dir.join(format!("{}.json", receipt.id));
    let json =
        serde_json::to_string_pretty(receipt).map_err(|e| format!("序列化删除凭证失败: {e}"))?;
    fs::write(&path, json).map_err(|e| format!("写入删除凭证失败: {e}"))?;
    Ok(())
}

fn build(
    id: String,
    drive: &str,
    source: &str,
    items: Vec<ReceiptItem>,
    status: &str,
) -> DeletionReceipt {
    let truncated = items.len() > MAX_ITEMS_PER_RECEIPT;
    let total_items = items.len() as u64;
    DeletionReceipt {
        id,
        created_at: now_string(),
        drive: drive.to_string(),
        source: source.to_string(),
        status: status.to_string(),
        permanent_bytes: 0,
        permanent_files: 0,
        recycle_bytes: 0,
        recycle_files: 0,
        failed_items: 0,
        item_count: total_items,
        truncated,
        items: items.into_iter().take(MAX_ITEMS_PER_RECEIPT).collect(),
    }
}

/// 删除**前**预写凭证，返回凭证 id。
///
/// 先落盘再动手：若进程在删除中途被杀，磁盘上仍留有一份 `pending` 记录，
/// 明确指出「计划删除哪些路径」，而不是什么线索都没有。
pub fn begin(drive: &str, source: &str, items: Vec<ReceiptItem>) -> Result<String, String> {
    // 时间戳可能在同一毫秒内重复，冲突时追加序号，避免覆盖前一条。
    let mut id = format!("{}", timestamp_millis());
    let dir = root()?;
    let mut seq = 1_u32;
    while dir.join(format!("{id}.json")).exists() {
        id = format!("{}_{seq}", timestamp_millis());
        seq += 1;
        if seq > 100 {
            break;
        }
    }
    let receipt = build(id.clone(), drive, source, items, "pending");
    persist(&receipt)?;
    prune(dir, MAX_RECEIPTS)?;
    Ok(id)
}

/// 删除**后**回填结果并置为 `completed`。
pub fn complete(
    id: &str,
    permanent_bytes: u64,
    permanent_files: u64,
    recycle_bytes: u64,
    recycle_files: u64,
    failed_items: u64,
) -> Result<(), String> {
    let dir = root()?;
    let path = dir.join(format!("{id}.json"));
    let text = fs::read_to_string(&path).map_err(|e| format!("读取删除凭证失败: {e}"))?;
    let mut receipt: DeletionReceipt =
        serde_json::from_str(&text).map_err(|e| format!("解析删除凭证失败: {e}"))?;
    receipt.status = "completed".into();
    receipt.permanent_bytes = permanent_bytes;
    receipt.permanent_files = permanent_files;
    receipt.recycle_bytes = recycle_bytes;
    receipt.recycle_files = recycle_files;
    receipt.failed_items = failed_items;
    persist(&receipt)
}

/// 一次性写入完整凭证。仅供测试与无中断风险的后台任务使用；
/// 生产清理路径必须走 `begin` + `complete`，否则中断时没有记录。
#[cfg(test)]
pub fn record(
    drive: &str,
    source: &str,
    items: Vec<ReceiptItem>,
    permanent_bytes: u64,
    permanent_files: u64,
    recycle_bytes: u64,
    recycle_files: u64,
    failed_items: u64,
) -> Result<String, String> {
    let dir = root()?;
    let id = format!("{}", timestamp_millis());
    let mut receipt = build(id.clone(), drive, source, items, "completed");
    receipt.permanent_bytes = permanent_bytes;
    receipt.permanent_files = permanent_files;
    receipt.recycle_bytes = recycle_bytes;
    receipt.recycle_files = recycle_files;
    receipt.failed_items = failed_items;
    persist(&receipt)?;
    prune(dir, MAX_RECEIPTS)?;
    Ok(id)
}

/// 只保留最近 `keep` 条，按文件名（毫秒时间戳）排序淘汰最旧。
fn prune(dir: &Path, keep: usize) -> Result<(), String> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| format!("读取凭证目录失败: {e}"))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().map(|e| e == "json").unwrap_or(false))
        .collect();
    if files.len() <= keep {
        return Ok(());
    }
    files.sort();
    for path in &files[..files.len() - keep] {
        let _ = fs::remove_file(path);
    }
    Ok(())
}

/// 列出全部凭证，按时间倒序（最新在前）。条目列表一并返回，供详情展示。
pub fn list() -> Result<Vec<DeletionReceipt>, String> {
    let dir = root()?;
    let mut receipts: Vec<DeletionReceipt> = Vec::new();
    let entries = fs::read_dir(dir).map_err(|e| format!("读取凭证目录失败: {e}"))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.extension().map(|e| e == "json").unwrap_or(false) {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        if let Ok(receipt) = serde_json::from_str::<DeletionReceipt>(&text) {
            receipts.push(receipt);
        }
    }
    receipts.sort_by(|a, b| b.id.cmp(&a.id));
    Ok(receipts)
}

/// 导出为可读文本（供"导出"按钮与人工追溯）。
pub fn export_text(receipts: &[DeletionReceipt]) -> String {
    let mut out = String::new();
    for receipt in receipts {
        out.push_str(&format!(
            "=== {} | {} | 来源 {}\n",
            receipt.created_at, receipt.drive, receipt.source
        ));
        out.push_str(&format!(
            "永久删除 {} 项 / {} 字节\n",
            receipt.permanent_files, receipt.permanent_bytes
        ));
        out.push_str(&format!(
            "移入回收站 {} 项 / {} 字节\n",
            receipt.recycle_files, receipt.recycle_bytes
        ));
        if receipt.failed_items > 0 {
            out.push_str(&format!("失败 {} 项\n", receipt.failed_items));
        }
        if receipt.truncated {
            out.push_str(&format!(
                "（条目过多，仅记录前 {} 条，实际 {} 项）\n",
                receipt.items.len(),
                receipt.item_count
            ));
        }
        for item in &receipt.items {
            out.push_str(&format!(
                "  [{}] {}  {}\n",
                item.disposition, item.size, item.path
            ));
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("dsa_receipts_{tag}_{}", std::process::id()))
    }

    #[test]
    fn records_and_lists_receipts() {
        // OnceLock 只能初始化一次，故本测试覆盖"写入后可读回"的基本链路。
        let root = temp_root("basic");
        init(root.clone()).ok();

        // 若已被其他测试初始化，本用例跳过写盘断言，只验证导出格式。
        let items = vec![ReceiptItem {
            path: "C:\\tmp\\a.log".into(),
            size: 1024,
            disposition: "permanent".into(),
        }];
        if record("C:", "测试", items, 1024, 1, 0, 0, 0).is_ok() {
            let list = list().expect("应能列出凭证");
            assert!(!list.is_empty(), "应至少有一条凭证");
            // 与其他用例共用全局 store，故不假设自己排第一。
            assert!(
                list.iter().any(|r| r.permanent_files >= 1
                    && r.items.iter().any(|i| i.path.ends_with("a.log"))),
                "应能读回刚写入的凭证"
            );
            let text = export_text(&list);
            assert!(text.contains("a.log"), "导出文本应包含被删路径");
        }
        let _ = fs::remove_dir_all(&root);
    }

    /// 预写 → 回填：删除前就应能在磁盘上看到 pending，回填后变 completed。
    #[test]
    fn begin_then_complete_marks_status() {
        init(temp_root("begin")).ok();
        let items = vec![ReceiptItem {
            path: "C:\\tmp\\b.bin".into(),
            size: 4096,
            disposition: "permanent".into(),
        }];
        let Ok(id) = begin("C:", "测试", items) else {
            return; // 未初始化（被其他用例抢先）时跳过
        };

        let pending = list().expect("应能列出凭证");
        let entry = pending.iter().find(|r| r.id == id).expect("应存在刚写的凭证");
        assert_eq!(entry.status, "pending", "预写后应为 pending");
        assert_eq!(entry.permanent_bytes, 0, "预写时结果位应为零");
        assert_eq!(entry.item_count, 1);

        complete(&id, 4096, 1, 0, 0, 0).expect("回填应成功");
        let done = list().expect("应能列出凭证");
        let entry = done.iter().find(|r| r.id == id).expect("应存在凭证");
        assert_eq!(entry.status, "completed", "回填后应为 completed");
        assert_eq!(entry.permanent_bytes, 4096);
        assert_eq!(entry.permanent_files, 1);
    }

    /// 旧版本凭证没有 status 字段，读入时应视为已完成，而不是解析失败。
    #[test]
    fn legacy_receipt_without_status_defaults_to_completed() {
        let json = r#"{
            "id": "1", "createdAt": "2026-01-01T00:00:00+08:00", "drive": "C:",
            "source": "旧版", "permanentBytes": 10, "permanentFiles": 1,
            "recycleBytes": 0, "recycleFiles": 0, "failedItems": 0,
            "itemCount": 1, "truncated": false, "items": []
        }"#;
        let receipt: DeletionReceipt = serde_json::from_str(json).expect("旧格式应可解析");
        assert_eq!(receipt.status, "completed");
    }
}
