//! 系统盘隐性占用。
//!
//! 资源管理器不显示、但确实吃盘的几个项目：
//! - `hiberfil.sys`  休眠文件，约等于内存的 40%～100%
//! - `pagefile.sys`  页面文件，默认等于物理内存；**可能在非系统盘**
//! - `swapfile.sys`  UWP 交换文件，通常几百 MB
//! - 系统还原点      卷影副本，占用不在文件树里
//! - `WinSxS`        组件存储，硬链接让「目录大小」严重虚高，只能用 DISM 分析
//!
//! 设计约束：
//! - 只用 `metadata` 读大小，不读文件内容，不需要管理员权限
//! - 部分项目（还原点、WinSxS）必须有管理员才能取到准确值，取不到时明确标成
//!   `needs_admin`，**不猜、不估算**
//! - 只读展示 + 给出官方命令，本模块不代执行任何修改

use std::path::Path;
use std::process::Command;

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReservedItem {
    pub id: String,
    pub name: String,
    /// 实际命中的路径；跨盘扫描时可能有多条
    pub path: String,
    /// 占用的字节数；None 表示读不到（需要管理员或该项不存在）
    pub bytes: Option<u64>,
    /// `ok` | `absent` | `needs_admin` | `unsupported`
    pub status: String,
    /// 一句话说明当前状态
    pub hint: String,
    /// 可选的官方命令，供用户自行执行
    pub command: Option<String>,
}

fn make(
    id: &str,
    name: &str,
    path: String,
    bytes: Option<u64>,
    status: &str,
    hint: &str,
    command: Option<&str>,
) -> ReservedItem {
    ReservedItem {
        id: id.into(),
        name: name.into(),
        path,
        bytes,
        status: status.into(),
        hint: hint.into(),
        command: command.map(|c| c.to_string()),
    }
}

/// 列出当前存在的盘符（C 到 Z）。
fn drives() -> Vec<String> {
    ('C'..='Z')
        .map(|c| format!("{c}:"))
        .filter(|d| Path::new(&format!("{d}\\")).exists())
        .collect()
}

/// 在全部盘符里找某个固定名称的系统文件。
fn find_across_drives(file: &str) -> Option<(String, u64)> {
    for drive in drives() {
        let p = format!("{drive}\\{file}");
        if let Ok(md) = std::fs::metadata(&p) {
            return Some((p, md.len()));
        }
    }
    None
}

pub fn scan() -> Vec<ReservedItem> {
    let mut out = Vec::new();

    // 休眠文件
    out.push(match find_across_drives("hiberfil.sys") {
        Some((path, bytes)) => make(
            "hiberfil",
            "休眠文件",
            path,
            Some(bytes),
            "ok",
            "与物理内存同量级",
            Some("powercfg /hibernate off"),
        ),
        None => make(
            "hiberfil",
            "休眠文件",
            String::new(),
            None,
            "absent",
            "未启用休眠",
            Some("powercfg /hibernate off"),
        ),
    });

    // 页面文件（可能不在系统盘）
    out.push(match find_across_drives("pagefile.sys") {
        Some((path, bytes)) => make(
            "pagefile",
            "页面文件",
            path,
            Some(bytes),
            "ok",
            "可迁移到其它盘或限制大小",
            None,
        ),
        None => make(
            "pagefile",
            "页面文件",
            String::new(),
            None,
            "absent",
            "未检测到页面文件",
            None,
        ),
    });

    // UWP 交换文件
    out.push(match find_across_drives("swapfile.sys") {
        Some((path, bytes)) => make(
            "swapfile",
            "UWP 交换文件",
            path,
            Some(bytes),
            "ok",
            "由系统管理，通常无需处理",
            None,
        ),
        None => make(
            "swapfile",
            "UWP 交换文件",
            String::new(),
            None,
            "absent",
            "未检测到",
            None,
        ),
    });

    // 系统还原点：只能通过 vssadmin 读取，需要管理员
    out.push(scan_shadow_storage());

    // WinSxS：目录大小因硬链接严重虚高，不做统计
    let winsxs = Path::new("C:\\Windows\\WinSxS");
    out.push(if winsxs.exists() {
        make(
            "winsxs",
            "组件存储 WinSxS",
            winsxs.to_string_lossy().into_owned(),
            None,
            "unsupported",
            "硬链接导致目录大小虚高，需用 DISM 分析",
            Some("DISM /Online /Cleanup-Image /AnalyzeComponentStore"),
        )
    } else {
        make(
            "winsxs",
            "组件存储 WinSxS",
            String::new(),
            None,
            "absent",
            "未找到",
            None,
        )
    });

    out
}

/// 解析 `vssadmin list shadowstorage` 的「已用卷影副本存储空间」。
///
/// 非管理员执行会失败，此时标成 `needs_admin`——手册上的常见做法是估算，
/// 这里不估算：读不到就是读不到。
fn scan_shadow_storage() -> ReservedItem {
    let output = Command::new("vssadmin")
        .args(["list", "shadowstorage"])
        .creation_flags_no_window()
        .output();

    let text = match output {
        Ok(o) if o.status.success() => {
            String::from_utf8_lossy(&o.stdout).into_owned()
        }
        _ => {
            return make(
                "restore",
                "系统还原点",
                String::new(),
                None,
                "needs_admin",
                "读取需要管理员权限",
                Some("vssadmin list shadowstorage"),
            )
        }
    };

    match parse_shadow_used(&text) {
        Some(bytes) => make(
            "restore",
            "系统还原点",
            String::new(),
            Some(bytes),
            "ok",
            "卷影副本占用，不在文件树中",
            Some("vssadmin list shadowstorage"),
        ),
        None => make(
            "restore",
            "系统还原点",
            String::new(),
            None,
            "needs_admin",
            "未解析到占用数据",
            Some("vssadmin list shadowstorage"),
        ),
    }
}

/// 从 vssadmin 输出里取第一处「已用卷影副本存储空间」的字节数。
fn parse_shadow_used(text: &str) -> Option<u64> {
    for line in text.lines() {
        if !line.contains("已用") && !line.to_lowercase().contains("used") {
            continue;
        }
        if let Some(bytes) = first_size_bytes(line) {
            return Some(bytes);
        }
    }
    None
}

/// 把 "12.34 GB" / "512 MB" 这类片段换算成字节。
fn first_size_bytes(line: &str) -> Option<u64> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    for i in 0..tokens.len().saturating_sub(1) {
        let Ok(value) = tokens[i].replace(',', "").parse::<f64>() else {
            continue;
        };
        let unit = tokens[i + 1].to_uppercase();
        let factor = match unit.as_str() {
            "B" | "BYTES" => 1.0,
            u if u.starts_with("KB") => 1024.0,
            u if u.starts_with("MB") => 1024.0 * 1024.0,
            u if u.starts_with("GB") => 1024.0 * 1024.0 * 1024.0,
            u if u.starts_with("TB") => 1024.0 * 1024.0 * 1024.0 * 1024.0,
            _ => continue,
        };
        return Some((value * factor) as u64);
    }
    None
}

/// 子进程不弹控制台窗口。独立成 trait 以便集中处理。
trait NoWindow {
    fn creation_flags_no_window(&mut self) -> &mut Self;
}

impl NoWindow for Command {
    fn creation_flags_no_window(&mut self) -> &mut Self {
        use std::os::windows::process::CommandExt;
        self.creation_flags(0x0800_0000) // CREATE_NO_WINDOW
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sizes_from_vssadmin_output() {
        // 期望值用同一套换算推导，避免手算写错数字
        let gb = |v: f64| Some((v * 1024.0 * 1024.0 * 1024.0) as u64);
        let mb = |v: f64| Some((v * 1024.0 * 1024.0) as u64);
        assert_eq!(first_size_bytes("  已用卷影副本存储空间: 12.34 GB"), gb(12.34));
        assert_eq!(
            first_size_bytes("Used Shadow Copy Storage space: 512 MB"),
            mb(512.0)
        );
        assert_eq!(first_size_bytes("no numbers here"), None);
    }

    #[test]
    fn parses_used_line_only() {
        let sample = "卷影副本存储关联\n   卷: (C:)\n   已用卷影副本存储空间: 1 GB\n";
        assert_eq!(parse_shadow_used(sample), Some(1073741824));
    }

    #[test]
    fn scan_returns_all_categories() {
        let items = scan();
        let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
        for expected in ["hiberfil", "pagefile", "swapfile", "restore", "winsxs"] {
            assert!(ids.contains(&expected), "缺少 {expected}: {ids:?}");
        }
        // 读不到大小的一项必须是 None，不能是 0
        for item in &items {
            if item.status != "ok" {
                assert!(item.bytes.is_none(), "{} 未就绪却有字节数", item.id);
            }
        }
    }
}
