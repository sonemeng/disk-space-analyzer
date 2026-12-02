//! 计划任务诊断：只读枚举 + 按证据分类。
//!
//! 为什么不给「一键禁用」：
//! 计划任务里混着系统更新、安全防护、备份与还原点创建。误禁用更新任务的后果是
//! 系统长期不打补丁；误禁用安全任务是直接把防护关掉。这两类比磁盘空间重要得多，
//! 所以本模块只做**分类与取证**，把「这是什么、为什么这么归类」讲清楚，
//! 不提供任何开关。真正的删除能力留给「卸载残留」这一类，且必须先导出 XML。

use serde::Serialize;

/// 一个计划任务的诊断结果。
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskItem {
    /// 完整路径，如 `\Microsoft\Windows\Defrag\ScheduledDefrag`
    pub path: String,
    pub name: String,
    /// 第一个绝对路径的可执行动作（已展开环境变量）；没有则空。
    pub exe: String,
    /// `security` / `update` / `backup` / `maintenance` / `system` / `third_party` / `orphan` / `broken`
    pub category: String,
    /// `ready` / `running` / `disabled` / `queued` / `unknown`
    pub state: String,
    /// 分类依据，直接展示给用户，不含劝告式措辞。
    pub reason: String,
    /// 下次运行时间 `YYYY-MM-DD HH:MM`；没有下一次则为空。
    pub next_run: String,
    /// 上次运行返回码原值，供显示。
    pub last_result: u32,
    /// 上次运行是否算失败。判定规则见 `is_real_failure`。
    pub last_ok: bool,
}

/// 按任务路径归类。只看路径，不猜意图。
pub fn category_of(task_path: &str) -> &'static str {
    let p = task_path.to_ascii_lowercase();
    if !p.starts_with("\\microsoft\\") {
        return "third_party";
    }
    // 顺序有意义：安全 > 更新 > 备份 > 维护 > 其他系统
    if p.contains("\\windows defender\\")
        || p.contains("\\securityhealth\\")
        || p.contains("\\windows security\\")
    {
        return "security";
    }
    if p.contains("\\windowsupdate\\")
        || p.contains("\\updateorchestrator\\")
        || p.contains("\\servicing\\")
        || p.contains("\\installservice\\")
        || p.contains("\\usoclient\\")
    {
        return "update";
    }
    if p.contains("\\systemrestore\\")
        || p.contains("\\windowsbackup\\")
        || p.contains("\\backup\\")
        || p.contains("\\filehistory\\")
    {
        return "backup";
    }
    if p.contains("\\defrag\\")
        || p.contains("\\diskfootprint\\")
        || p.contains("\\chkdsk\\")
        || p.contains("\\storage\\")
    {
        return "maintenance";
    }
    "system"
}

/// 展开常见的系统环境变量。
///
/// 只处理简单形式（`%windir%` 这类），不处理带参数或嵌套引用的情况；
/// 展开不了就原样返回，让后续判断自然落到「非绝对路径」分支。
fn expand_env(raw: &str) -> String {
    let mut text = raw.trim().to_string();
    if text.len() >= 2 && text.starts_with('"') && text.ends_with('"') {
        text = text[1..text.len() - 1].to_string();
    }
    let pairs: [(&str, Option<std::ffi::OsString>); 5] = [
        ("%windir%", std::env::var_os("WINDIR")),
        ("%systemroot%", std::env::var_os("SystemRoot")),
        ("%systemdrive%", std::env::var_os("SystemDrive")),
        ("%programfiles%", std::env::var_os("ProgramFiles")),
        ("%programfiles(x86)%", std::env::var_os("ProgramFiles(x86)")),
    ];
    for (token, value) in pairs {
        if let Some(v) = value {
            let lowered = text.to_ascii_lowercase();
            if lowered.contains(token) {
                let v = v.to_string_lossy().into_owned();
                // 用大小写不敏感的方式替换：逐段重建
                let mut out = String::with_capacity(text.len());
                let mut rest = text.as_str();
                while let Some(idx) = rest.to_ascii_lowercase().find(token) {
                    out.push_str(&rest[..idx]);
                    out.push_str(&v);
                    rest = &rest[idx + token.len()..];
                }
                out.push_str(rest);
                text = out;
            }
        }
    }
    text
}

/// 任务返回码是否算「真的失败」。
///
/// 任务计划服务除了 0 之外还有一串 `SCHED_S_*` 状态码，它们表示
/// 「正在运行 / 从未运行 / 已被禁用 / 没有下一次」这类正常状态，不是错误。
/// 只看 `!= 0` 会把它们全算成失败——本机实测因此误报 110 条。
fn is_real_failure(code: u32) -> bool {
    match code {
        0 => false,
        // 0x41300 READY / 0x41301 RUNNING / 0x41302 DISABLED /
        // 0x41303 HAS_NOT_RUN / 0x41304 NO_MORE_RUNS /
        // 0x41305 NOT_SCHEDULED / 0x41306 TERMINATED / 0x41307 NO_TRIGGERS
        0x41300..=0x41307 => false,
        _ => true,
    }
}

/// OLE 自动化日期 → `YYYY-MM-DD HH:MM`。
///
/// 任务计划 API 的 `NextRunTime` 返回的是 DATE（自 1899-12-30 起的天数），
/// 不是 Unix 时间戳，直接用会差 70 年。
pub fn ole_date_to_text(value: f64) -> String {
    if !value.is_finite() || value <= 0.0 {
        return String::new();
    }
    // 1899-12-30 距 1970-01-01 是 25569 天
    let total_days = value.trunc() as i64 - 25_569;
    let minutes = ((value.fract() * 24.0 * 60.0).round() as i64).rem_euclid(1440);
    let (year, month, day) = civil_from_days(total_days);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        minutes / 60,
        minutes % 60
    )
}

/// Howard Hinnant 的 days -> (y, m, d)，对 1970 附近与远期都成立。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// `C:\...` 或 `\\server\...` 形式才算绝对路径。
fn is_absolute_windows(path: &str) -> bool {
    let bytes: Vec<char> = path.chars().take(3).collect();
    if bytes.len() >= 2 && bytes[1] == ':' && bytes[0].is_ascii_alphabetic() {
        return true;
    }
    path.starts_with("\\\\")
}

/// 检查一个可执行动作，返回分类与依据。
///
/// 返回 `None` 表示「无法判断」（相对路径、非 exe、空），此时沿用任务本身分类。
pub fn probe_executable(raw: &str) -> Option<(&'static str, String)> {
    let expanded = expand_env(raw);
    if expanded.is_empty() || !is_absolute_windows(&expanded) {
        return None;
    }
    let path = std::path::Path::new(&expanded);
    if path.exists() {
        return None;
    }
    // 父目录也不存在 → 软件已被卸载，任务定义残留
    let parent_gone = path.parent().map(|p| !p.exists()).unwrap_or(false);
    if parent_gone {
        Some(("orphan", format!("指向的程序与所在目录都不存在：{expanded}")))
    } else {
        Some(("broken", format!("目录还在但程序缺失（可能版本升级换名）：{expanded}")))
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::*;
    use windows::core::{BSTR, Interface};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::System::TaskScheduler::{ITaskService, TaskScheduler, TASK_STATE};

    struct ComGuard;
    impl Drop for ComGuard {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }

    fn state_name(state: TASK_STATE) -> String {
        match state.0 {
            1 => "disabled",
            2 => "queued",
            3 => "ready",
            4 => "running",
            _ => "unknown",
        }
        .to_string()
    }

    /// 取任务里第一个绝对路径的执行动作。
    fn first_executable(task: &windows::Win32::System::TaskScheduler::IRegisteredTask) -> String {
        unsafe {
            let Ok(definition) = task.Definition() else {
                return String::new();
            };
            let Ok(actions) = definition.Actions() else {
                return String::new();
            };
            let mut count = 0_i32;
            if actions.Count(&mut count).is_err() || count <= 0 {
                return String::new();
            }
            for index in 1..=count {
                let Ok(action) = actions.get_Item(index) else {
                    continue;
                };
                let Ok(exec) = action.cast::<windows::Win32::System::TaskScheduler::IExecAction>()
                else {
                    continue;
                };
                let mut raw = BSTR::new();
                if exec.Path(&mut raw).is_err() {
                    continue;
                }
                let text = expand_env(&raw.to_string());
                if is_absolute_windows(&text) {
                    return text;
                }
            }
            String::new()
        }
    }

    /// 把一个任务转成诊断条目。
    fn to_item(task: &windows::Win32::System::TaskScheduler::IRegisteredTask) -> ScheduledTaskItem {
        let path = unsafe { task.Path() }
            .map(|b| b.to_string())
            .unwrap_or_default();
        let name = unsafe { task.Name() }
            .map(|b| b.to_string())
            .unwrap_or_default();
        let state = unsafe { task.State() }
            .map(state_name)
            .unwrap_or_else(|_| "unknown".into());
        let exe = first_executable(task);

        let base = category_of(&path);
        let overlay = if exe.is_empty() {
            None
        } else {
            probe_executable(&exe)
        };

        // 只有第三方任务才允许被标为「卸载残留」：
        // 系统任务指向的文件缺失通常意味着组件被移除或版本变更，
        // 标成可清理会诱导用户删掉系统项。
        let (category, reason) = match (base, overlay) {
            ("third_party", Some(("orphan", why))) => ("orphan", why),
            ("third_party", Some(("broken", why))) => ("broken", why),
            (_, Some((_, why))) => (base, format!("{}；{why}", category_label(base))),
            (_, None) => (
                base,
                if exe.is_empty() {
                    format!("{}；由系统组件触发，无独立程序", category_label(base))
                } else {
                    format!("{}；程序存在", category_label(base))
                },
            ),
        };

        let next_run = unsafe { task.NextRunTime() }
            .map(ole_date_to_text)
            .unwrap_or_default();
        let last_result = unsafe { task.LastTaskResult() }.unwrap_or(0) as u32;
        let last_ok = !is_real_failure(last_result);

        ScheduledTaskItem {
            path,
            name,
            exe,
            category: category.to_string(),
            state,
            reason,
            next_run,
            last_result,
            last_ok,
        }
    }

    /// 递归收集一个文件夹下的任务与子文件夹。
    ///
    /// `GetFolder("\\")` 只给出根层任务，系统任务全在 `\Microsoft\Windows\...`
    /// 这类子目录里，不递归会漏掉九成。
    fn collect_folder(
        folder: &windows::Win32::System::TaskScheduler::ITaskFolder,
        depth: usize,
        out: &mut Vec<ScheduledTaskItem>,
    ) {
        if let Ok(tasks) = unsafe { folder.GetTasks(1) } {
            let total = unsafe { tasks.Count() }.unwrap_or(0);
            for index in 1..=total {
                if let Ok(task) = unsafe { tasks.get_Item(&VARIANT::from(index)) } {
                    out.push(to_item(&task));
                }
            }
        }
        // 防御异常深的目录树，正常不会超过 5 层
        if depth >= 8 {
            return;
        }
        if let Ok(folders) = unsafe { folder.GetFolders(0) } {
            let total = unsafe { folders.Count() }.unwrap_or(0);
            for index in 1..=total {
                if let Ok(sub) = unsafe { folders.get_Item(&VARIANT::from(index)) } {
                    collect_folder(&sub, depth + 1, out);
                }
            }
        }
    }

    /// 枚举全部计划任务（含隐藏任务与所有子目录）。
    pub fn scan() -> Result<Vec<ScheduledTaskItem>, String> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let _guard = ComGuard;

        let service: ITaskService = unsafe {
            CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("连接任务计划服务失败: {e}"))?
        };
        unsafe {
            let empty = VARIANT::default();
            service
                .Connect(&empty, &empty, &empty, &empty)
                .map_err(|e| format!("连接任务计划服务失败: {e}"))?;
        }
        let root = unsafe { service.GetFolder(&BSTR::from("\\")) }
            .map_err(|e| format!("读取任务根目录失败: {e}"))?;

        let mut out = Vec::new();
        collect_folder(&root, 0, &mut out);

        // 有问题的排前面，便于一眼看到重点
        out.sort_by_key(|item| match item.category.as_str() {
            "orphan" => 0,
            "broken" => 1,
            "third_party" => 2,
            _ => 3,
        });
        Ok(out)
    }
}

fn category_label(category: &str) -> &'static str {
    match category {
        "security" => "安全防护",
        "update" => "系统更新",
        "backup" => "备份与还原",
        "maintenance" => "磁盘与系统维护",
        "system" => "系统组件",
        "third_party" => "第三方软件",
        "orphan" => "卸载残留",
        "broken" => "路径失效",
        _ => "未知",
    }
}

#[cfg(target_os = "windows")]
pub use platform::scan;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_by_evidence_only() {
        assert_eq!(category_of("\\Microsoft\\Windows\\Defrag\\ScheduledDefrag"), "maintenance");
        assert_eq!(
            category_of("\\Microsoft\\Windows\\Windows Defender\\Windows Defender Scheduled Scan"),
            "security"
        );
        assert_eq!(
            category_of("\\Microsoft\\Windows\\UpdateOrchestrator\\Schedule Scan"),
            "update"
        );
        assert_eq!(category_of("\\Microsoft\\Windows\\SystemRestore\\SR"), "backup");
        assert_eq!(category_of("\\GoogleUpdateTaskMachineCore"), "third_party");
        // 大小写不敏感
        assert_eq!(category_of("\\microsoft\\windows\\defrag\\x"), "maintenance");
    }

    #[test]
    fn expands_common_variables() {
        let text = expand_env("\"%windir%\\System32\\cmd.exe\"");
        assert!(text.starts_with("C:") || !text.contains("%windir%"), "应展开或原样: {text}");
        assert!(!text.starts_with('"'), "应去掉包裹引号: {text}");
        assert!(!text.to_ascii_lowercase().contains("%windir%"), "应展开 windir: {text}");
    }

    #[test]
    fn missing_parent_directory_is_orphan() {
        let fake = "C:\\__dsa_not_exist_dir__\\sub\\updater.exe";
        let got = probe_executable(fake).expect("应给出判断");
        assert_eq!(got.0, "orphan");
        assert!(got.1.contains("__dsa_not_exist_dir__"));
    }

    #[test]
    fn status_codes_are_not_failures() {
        // SCHED_S_* 是状态，不是错误
        assert!(!is_real_failure(0));
        assert!(!is_real_failure(0x41301), "正在运行不是失败");
        assert!(!is_real_failure(0x41303), "从未运行不是失败");
        assert!(!is_real_failure(0x41306), "被终止不是失败");
        // 真正的失败码
        assert!(is_real_failure(0x1));
        assert!(is_real_failure(0x8004_EE04));
        assert!(is_real_failure(0xC000_013A));
    }

    #[test]
    fn converts_ole_date() {
        // 45000.5 = 2023-03-15 12:00（OLE 日期的公开基准点）
        assert_eq!(ole_date_to_text(45_000.5), "2023-03-15 12:00");
        // 0 或异常值表示「没有下一次」
        assert_eq!(ole_date_to_text(0.0), "");
        assert_eq!(ole_date_to_text(f64::NAN), "");
    }

    #[test]
    fn relative_paths_are_not_judged() {
        assert!(probe_executable("cmd.exe").is_none());
        assert!(probe_executable("").is_none());
    }

    #[test]
    fn existing_executable_is_not_flagged() {
        let exe = std::env::current_exe().expect("取当前进程路径");
        assert!(probe_executable(&exe.to_string_lossy()).is_none());
    }

    /// 实测本机任务分布。`cargo test --bins task_sched -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn probe_local_task_distribution() {
        let items = scan().expect("枚举应成功");
        let mut by_cat: std::collections::BTreeMap<&str, usize> = Default::default();
        for item in &items {
            *by_cat.entry(item.category.as_str()).or_default() += 1;
        }
        eprintln!("[tasks] 总数={}", items.len());
        for (k, v) in &by_cat {
            eprintln!("[tasks] {k}: {v}");
        }
        for item in items.iter().filter(|i| i.category == "orphan" || i.category == "broken") {
            eprintln!("[tasks] 可疑 {} | {} | {}", item.path, item.exe, item.reason);
        }
        let failed: Vec<_> = items.iter().filter(|i| !i.last_ok).collect();
        eprintln!("[tasks] 真实失败: {}", failed.len());
        for item in failed.iter().take(8) {
            eprintln!(
                "[tasks] 失败 0x{:X} | {} | exe={}",
                item.last_result, item.path, item.exe
            );
        }
        // 抽样看下次运行时间是否合理（不是 1970 也不是 2070）
        for item in items.iter().filter(|i| !i.next_run.is_empty()).take(4) {
            eprintln!("[tasks] 下次 {} | {}", item.next_run, item.path);
        }
        // 人工核对分类是否合理：非 system 类逐条打印
        for item in items.iter().filter(|i| i.category != "system") {
            eprintln!("[tasks] {} | {} | exe={}", item.category, item.path, item.exe);
        }
        assert!(!items.is_empty(), "本机应至少有一个计划任务");
    }
}
