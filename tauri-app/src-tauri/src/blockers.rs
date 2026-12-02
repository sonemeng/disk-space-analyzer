//! 删除失败原因诊断。
//!
//! 删除失败只报一个数字（「跳过 3 项」）对用户没有意义——真正要知道的是
//! **哪一项、被谁占用**。Windows 的 Restart Manager 可以回答后半句：
//! 注册文件路径后，`RmGetList` 返回正在使用它的进程名与 PID。
//!
//! 边界：
//! - 不申请提权，只能看到当前用户可见的进程（与其它模块的安全模型一致）
//! - 单个文件查询约 1-5ms（要遍历系统进程），故调用方必须限制条目数
//! - Restart Manager 找不到占用者时不代表文件可删（可能是权限/只读/路径过长），
//!   此时回落到错误分类，不臆断为「被占用」

use std::path::{Path, PathBuf};

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
use windows::Win32::System::RestartManager::{
    RmEndSession, RmGetList, RmRegisterResources, RmStartSession, CCH_RM_SESSION_KEY,
    RM_PROCESS_INFO,
};

/// 一次删除中未能处理的条目及其原因。
#[derive(Clone, Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockerInfo {
    pub path: String,
    /// `occupied` | `permission` | `missing` | `readonly` | `unknown`
    pub reason: String,
    /// 占用进程名（仅 `occupied` 时有值）
    pub process: Option<String>,
    pub pid: u32,
    /// 供前端直接展示的一行描述（序列化时一并带出）
    pub detail: String,
}

impl BlockerInfo {
    fn describe(&self) -> String {
        match self.reason.as_str() {
            "occupied" => match (&self.process, self.pid) {
                (Some(name), pid) if pid > 0 => format!("被 {name}（PID {pid}）占用"),
                (Some(name), _) => format!("被 {name} 占用"),
                _ => "被其它进程占用".into(),
            },
            "permission" => "权限不足".into(),
            "missing" => "路径已不存在".into(),
            "readonly" => "只读属性无法清除".into(),
            _ => "未知原因".into(),
        }
    }
}

/// 查询哪些进程正在占用给定文件。
///
/// `limit` 是硬上限：超过部分不再查询，避免大量失败时拖住删除后的收尾。
pub fn diagnose(paths: &[PathBuf], limit: usize) -> Vec<BlockerInfo> {
    let mut out = Vec::new();
    for path in paths.iter().take(limit) {
        let mut info = diagnose_one(path);
        info.detail = info.describe();
        out.push(info);
    }
    out
}

fn diagnose_one(path: &Path) -> BlockerInfo {
    let as_str = path.to_string_lossy().into_owned();

    // 文件本身已不在：这不是「删不掉」，是目标已达成，但调用方把这批当失败收入了，
    // 这里如实说明原因，让用户自己判断。
    if !path.exists() {
        return BlockerInfo {
            path: as_str,
            reason: "missing".into(),
            process: None,
            pid: 0,
            detail: String::new(),
        };
    }

    match query_holders(path) {
        Some((name, pid)) => BlockerInfo {
            path: as_str,
            reason: "occupied".into(),
            process: Some(name),
            pid,
            detail: String::new(),
        },
        None => {
            // 没有可见进程占用 → 用文件属性推断
            let reason = if std::fs::metadata(path)
                .map(|m| m.permissions().readonly())
                .unwrap_or(false)
            {
                "readonly"
            } else {
                // 打开失败但无占用者，通常是 ACL 限制
                "permission"
            };
            BlockerInfo {
                path: as_str,
                reason: reason.into(),
                process: None,
                pid: 0,
                detail: String::new(),
            }
        }
    }
}

/// 用 Restart Manager 查单个文件的占用进程。查不到返回 None。
fn query_holders(path: &Path) -> Option<(String, u32)> {
    unsafe {
        let mut session = 0_u32;
        let mut key = [0_u16; CCH_RM_SESSION_KEY as usize + 1];
        let rc_start = RmStartSession(&mut session, None, PWSTR(key.as_mut_ptr()));
        if rc_start != ERROR_SUCCESS {
            eprintln!("[blockers] RmStartSession 失败: {rc_start:?}");
            return None;
        }

        let wide: Vec<u16> = path
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let files = [PCWSTR(wide.as_ptr())];
        let registered = RmRegisterResources(session, Some(&files), None, None);
        if registered != ERROR_SUCCESS {
            eprintln!("[blockers] RmRegisterResources 失败: {registered:?}");
        }

        let mut result = None;
        if registered == ERROR_SUCCESS {
            let mut needed = 0_u32;
            let mut reasons = 0_u32;
            let mut buffer = vec![RM_PROCESS_INFO::default(); 16];
            // `pnprocinfo` 是 in/out：入参必须是**提供的数组容量**，
            // 传 0 会让 API 直接返回 ERROR_MORE_DATA（234），一条记录都拿不到。
            let mut count = buffer.len() as u32;

            let mut rc = RmGetList(
                session,
                &mut needed,
                &mut count,
                Some(buffer.as_mut_ptr()),
                &mut reasons,
            );
            // buffer 不够时按 needed 扩容重试一次
            if rc == ERROR_MORE_DATA && needed as usize > buffer.len() {
                buffer = vec![RM_PROCESS_INFO::default(); needed as usize];
                count = buffer.len() as u32;
                rc = RmGetList(
                    session,
                    &mut needed,
                    &mut count,
                    Some(buffer.as_mut_ptr()),
                    &mut reasons,
                );
            }

            if rc == ERROR_SUCCESS && count > 0 {
                let info = &buffer[0];
                let name = wide_to_string(&info.strAppName);
                let pid = info.Process.dwProcessId;
                if !name.is_empty() {
                    result = Some((name, pid));
                }
            }
        }

        let _ = RmEndSession(session);
        result
    }
}

fn wide_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 文件确实被本进程持有打开句柄时，诊断应能指出占用者。
    ///
    /// 注意：必须用**不含 FILE_SHARE_DELETE** 的共享模式打开，否则文件依然可删，
    /// Restart Manager 会正确地判定为「没有阻塞删除的进程」——这一点是实测出来的，
    /// Rust 的 `File::open` 默认带 FILE_SHARE_DELETE，直接用它构造不出占用场景。
    #[test]
    fn detects_holder_of_open_file() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = std::env::temp_dir().join(format!("dsa_block_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("held.bin");
        std::fs::write(&file, b"x").expect("写入测试文件");

        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0x1) // FILE_SHARE_READ only，不允许 DELETE
            .open(&file);
        let info = diagnose_one(&file);

        if held.is_ok() {
            assert_eq!(info.reason, "occupied", "应识别为被占用: {info:?}");
            assert!(info.process.is_some(), "应给出进程名: {info:?}");
        }
        drop(held);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 不存在的路径不应被判为「被占用」。
    #[test]
    fn missing_path_is_reported_as_missing() {
        let info = diagnose_one(Path::new("C:\\__definitely_not_here__.tmp"));
        assert_eq!(info.reason, "missing");
    }

    /// 上限必须生效，避免大量失败时卡住收尾。
    #[test]
    fn respects_limit() {
        let paths: Vec<PathBuf> = (0..50)
            .map(|i| PathBuf::from(format!("C:\\__none_{i}__.tmp")))
            .collect();
        assert_eq!(diagnose(&paths, 20).len(), 20);
    }
}
