//! 批量删除引擎（`IFileOperation` + 手写 COM 回调）
//!
//! ## 为什么不用 `trash` crate 逐项删除
//! 1. 逐项调用每次都要走一遍 Shell COM 流程，项数上万时固定开销巨大；
//! 2. 逐项调用拿不到任何中间进度，UI 只能按"项"跳变；
//! 3. 无法在同一次操作里混合"永久删除"与"移入回收站"。
//!
//! 本模块用单次 `IFileOperation::PerformOperations` 批量处理全部条目，
//! 并通过 `IFileOperationProgressSink` 拿到**逐项**回调，实现真实进度。
//!
//! ## 为什么手写 vtable 而不用 `#[implement]` 宏
//! 本项目的依赖树里同时存在 `windows 0.56`（经 tauri/tao 传递）与 `windows 0.61`（本模块直接依赖），
//! 而 `#[implement]` 展开后按裸名引用 `::windows_core`，实测会解析到 0.56 的 trait，
//! 与 0.61 的接口定义不匹配（E0277）。手写 vtable 不依赖任何宏的 crate 名解析，行为完全确定。
//!
//! ## 永久删除的关键
//! **不设置** `FOF_ALLOWUNDO`，也**不设置** `FOFX_RECYCLEONDELETE`。
//! 依据 Microsoft Learn《IFileOperation::SetOperationFlags》——
//! 不调用 SetOperationFlags 时默认值正是 `FOF_ALLOWUNDO`，即进回收站。

#![cfg(windows)]

use std::ffi::c_void;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use windows::core::imp::{E_NOINTERFACE, E_POINTER, S_OK};
use windows::core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface, PCWSTR, BOOL};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED, IBindCtx,
};
use windows::Win32::UI::Shell::{
    FileOperation, IFileOperation, IFileOperationProgressSink, IShellItem,
    SHCreateItemFromParsingName, FO_DELETE, FOFX_RECYCLEONDELETE, FOF_ALLOWUNDO,
    FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW, SHFileOperationW,
};

/// `HRESULT_FROM_WIN32(ERROR_CANCELLED)`。从 `PreDeleteItem` 返回它会中止整个操作。
const HRESULT_CANCELLED: HRESULT = HRESULT(0x8007_047A_u32 as i32);

/// 进度事件节流间隔，避免上万次回调把 IPC 打满。
const EMIT_INTERVAL: Duration = Duration::from_millis(100);

/// 删除的落地方式。二者物理后果不同，必须显式区分。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DeleteMode {
    /// 真实擦除数据簇，磁盘可用空间立即增加，不可恢复。
    Permanent,
    /// 移入系统回收站。同卷移动不释放空间，需清空回收站后才生效。
    Recycle,
}

impl DeleteMode {
    fn as_str(self) -> &'static str {
        match self {
            DeleteMode::Permanent => "permanent",
            DeleteMode::Recycle => "recycle",
        }
    }
}

/// 逐项进度事件载荷。
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteProgress {
    pub mode: &'static str,
    /// `prepare` = 正在把路径交给 Shell（尚无实际删除）；`delete` = 正在删除。
    pub phase: &'static str,
    /// 已处理的实际文件数（Shell 逐文件回调，真实值）。
    pub done_items: u64,
    /// 声明的顶层条目数。删除整个目录时恒为 1，**不能**用作进度分母。
    pub total_items: u64,
    /// 已处理字节。顶层条目带的是整目录预估大小，首回调即累加满，**不能**用作进度。
    pub done_bytes: u64,
    pub total_bytes: u64,
    /// Shell 汇报的总工作单元数（`IFileOperationProgressSink::UpdateProgress`）。
    /// 这是唯一可信的进度分母，为 0 表示 Shell 尚未汇报。
    pub work_total: u64,
    /// Shell 汇报的已完成工作单元数。
    pub work_sofar: u64,
    pub current_path: String,
}

/// 批量删除的最终统计。
#[derive(Default, Debug)]
pub struct DeleteOutcome {
    /// 成功处理的项数（永久删除或移入回收站）。
    pub succeeded: u64,
    /// 失败项数（被占用、权限不足、路径已不存在等）。
    pub failed: u64,
    /// 成功处理的字节数。回收站模式下不代表磁盘空间已释放。
    pub bytes: u64,
    /// 是否被取消。
    ///
    /// 取消能力已在 `PreDeleteItem` 回调中实现（置位 cancel 即中止后续项），
    /// 但前端目前没有中止入口，故该字段暂恒为 `false`，待接入 UI 后启用。
    #[allow(dead_code)]
    pub aborted: bool,
}

struct SinkState {
    emit: Arc<dyn Fn(DeleteProgress) + Send + Sync>,
    mode: DeleteMode,
    paths: Vec<String>,
    sizes: Vec<u64>,
    total_bytes: u64,
    /// 由 `PreDeleteItem` 递增，标记当前正在处理的条目下标。
    cursor: AtomicU64,
    done_items: AtomicU64,
    done_bytes: AtomicU64,
    /// Shell 在 `UpdateProgress` 中回报的工作单元总量/已完成量。
    work_total: AtomicU64,
    work_sofar: AtomicU64,
    failed: AtomicU64,
    start: Instant,
    last_emit_ms: AtomicU64,
}

impl SinkState {
    /// 按 Shell 汇报的工作单元比例折算已释放字节。
    ///
    /// 直接用顶层条目的 size 累加是错的：一个目录条目的 size 是整棵子树总和，
    /// 而 Shell 是逐文件回调，首个回调就会把整目录字节计入。
    fn projected_bytes(&self) -> u64 {
        let work_total = self.work_total.load(Ordering::Relaxed);
        if work_total == 0 {
            return self.done_bytes.load(Ordering::Relaxed);
        }
        let work_sofar = self.work_sofar.load(Ordering::Relaxed);
        ((self.total_bytes as u128 * work_sofar as u128) / work_total as u128) as u64
    }

    fn emit(&self, done_items: u64, current_path: String) {
        (self.emit)(DeleteProgress {
            mode: self.mode.as_str(),
            phase: "delete",
            done_items,
            total_items: self.paths.len() as u64,
            done_bytes: self.projected_bytes(),
            total_bytes: self.total_bytes,
            work_total: self.work_total.load(Ordering::Relaxed),
            work_sofar: self.work_sofar.load(Ordering::Relaxed),
            current_path,
        });
    }

    /// 声明阶段的进度：正在把第 `declared` 项交给 Shell，**还没有开始删除**。
    ///
    /// 声明是纯 COM 开销（每项一次 `SHCreateItemFromParsingName`），
    /// 大量条目时能占到总耗时的一半以上。不报这一段，界面就会长时间停在
    /// 「准备删除」，用户会以为卡死。
    fn emit_prepare(&self, declared: u64) {
        let elapsed = self.start.elapsed().as_millis() as u64;
        let last = self.last_emit_ms.load(Ordering::Relaxed);
        if elapsed.saturating_sub(last) < EMIT_INTERVAL.as_millis() as u64 {
            return;
        }
        self.last_emit_ms.store(elapsed, Ordering::Relaxed);
        (self.emit)(DeleteProgress {
            mode: self.mode.as_str(),
            phase: "prepare",
            // prepare 阶段：done 是「已声明条目数」，total 是「总条目数」
            done_items: declared,
            total_items: self.paths.len() as u64,
            done_bytes: 0,
            total_bytes: self.total_bytes,
            work_total: 0,
            work_sofar: 0,
            current_path: String::new(),
        });
    }

    fn maybe_emit(&self) {
        let elapsed = self.start.elapsed().as_millis() as u64;
        let last = self.last_emit_ms.load(Ordering::Relaxed);
        if elapsed.saturating_sub(last) < EMIT_INTERVAL.as_millis() as u64 {
            return;
        }
        self.last_emit_ms.store(elapsed, Ordering::Relaxed);

        let done = self.done_items.load(Ordering::Relaxed);
        // 不逐文件显示路径：回调里无法安全取到当前项（COM 重入会失败），
        // 而 `done_items` 含目录对象、无法与顶层条目对齐。只汇报真实可确定的信息。
        let current = match self.paths.len() {
            0 => String::new(),
            1 => self.paths[0].clone(),
            n => format!("{n} 个目标"),
        };
        self.emit(done, current);
    }
}

// ---------------------------------------------------------------------------
// 手写 IFileOperationProgressSink 实现
// ---------------------------------------------------------------------------

#[repr(C)]
struct SinkVtbl {
    base: IUnknown_Vtbl,
    start_operations: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    finish_operations: unsafe extern "system" fn(*mut c_void, HRESULT) -> HRESULT,
    pre_rename_item: unsafe extern "system" fn(*mut c_void, u32, *mut c_void, PCWSTR) -> HRESULT,
    post_rename_item:
        unsafe extern "system" fn(*mut c_void, u32, *mut c_void, PCWSTR, HRESULT, *mut c_void) -> HRESULT,
    pre_move_item:
        unsafe extern "system" fn(*mut c_void, u32, *mut c_void, *mut c_void, PCWSTR) -> HRESULT,
    post_move_item: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *mut c_void,
        *mut c_void,
        PCWSTR,
        HRESULT,
        *mut c_void,
    ) -> HRESULT,
    pre_copy_item:
        unsafe extern "system" fn(*mut c_void, u32, *mut c_void, *mut c_void, PCWSTR) -> HRESULT,
    post_copy_item: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *mut c_void,
        *mut c_void,
        PCWSTR,
        HRESULT,
        *mut c_void,
    ) -> HRESULT,
    pre_delete_item: unsafe extern "system" fn(*mut c_void, u32, *mut c_void) -> HRESULT,
    post_delete_item:
        unsafe extern "system" fn(*mut c_void, u32, *mut c_void, HRESULT, *mut c_void) -> HRESULT,
    pre_new_item: unsafe extern "system" fn(*mut c_void, u32, *mut c_void, PCWSTR) -> HRESULT,
    post_new_item: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *mut c_void,
        PCWSTR,
        PCWSTR,
        u32,
        HRESULT,
        *mut c_void,
    ) -> HRESULT,
    update_progress: unsafe extern "system" fn(*mut c_void, u32, u32) -> HRESULT,
    reset_timer: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    pause_timer: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    resume_timer: unsafe extern "system" fn(*mut c_void) -> HRESULT,
}

#[repr(C)]
struct SinkObject {
    vtbl: *const SinkVtbl,
    refcount: AtomicU32,
    state: Arc<SinkState>,
    cancel: Arc<AtomicBool>,
}

impl SinkObject {
    unsafe fn from_this<'a>(this: *mut c_void) -> &'a SinkObject {
        unsafe { &*(this as *const SinkObject) }
    }
}

unsafe extern "system" fn sink_query_interface(
    this: *mut c_void,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if riid.is_null() || ppv.is_null() {
        return E_POINTER;
    }
    unsafe {
        let want = *riid;
        if want == IUnknown::IID || want == IFileOperationProgressSink::IID {
            *ppv = this;
            sink_add_ref(this);
            S_OK
        } else {
            *ppv = std::ptr::null_mut();
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn sink_add_ref(this: *mut c_void) -> u32 {
    unsafe { SinkObject::from_this(this) }
        .refcount
        .fetch_add(1, Ordering::SeqCst)
        + 1
}

unsafe extern "system" fn sink_release(this: *mut c_void) -> u32 {
    let previous = unsafe { SinkObject::from_this(this) }
        .refcount
        .fetch_sub(1, Ordering::SeqCst);
    if previous == 1 {
        drop(unsafe { Box::from_raw(this as *mut SinkObject) });
        0
    } else {
        previous - 1
    }
}

unsafe extern "system" fn sink_ok_noop(_this: *mut c_void) -> HRESULT {
    S_OK
}

unsafe extern "system" fn sink_finish(_this: *mut c_void, _hr: HRESULT) -> HRESULT {
    S_OK
}

unsafe extern "system" fn sink_pre_delete(this: *mut c_void, _flags: u32, _item: *mut c_void) -> HRESULT {
    let object = unsafe { SinkObject::from_this(this) };
    if object.cancel.load(Ordering::Relaxed) {
        // 返回取消码会中止整个批量操作，已处理的项不受影响。
        return HRESULT_CANCELLED;
    }
    // 注意：此处**不可**调用 IShellItem 的任何方法。
    // 实测在 PreDeleteItem 内调用 GetDisplayName 会因 COM 重入返回 RPC_E_SERVERFAULT(0x80010105)，
    // 导致整批删除失败。当前处理对象改由 SinkState::paths 推算，不触碰 COM。
    object.state.cursor.fetch_add(1, Ordering::SeqCst);
    S_OK
}

unsafe extern "system" fn sink_post_delete(
    this: *mut c_void,
    _flags: u32,
    _item: *mut c_void,
    hr_delete: HRESULT,
    _newly_created: *mut c_void,
) -> HRESULT {
    let object = unsafe { SinkObject::from_this(this) };
    // cursor 在 PreDeleteItem 中已递增，故当前项下标为 cursor-1。
    let idx = object.state.cursor.load(Ordering::SeqCst).saturating_sub(1);
    let done = object.state.done_items.fetch_add(1, Ordering::SeqCst) + 1;

    if hr_delete.is_err() {
        object.state.failed.fetch_add(1, Ordering::SeqCst);
        let path = object
            .state
            .paths
            .get(idx as usize)
            .map(String::as_str)
            .unwrap_or("?");
        eprintln!("[delete] 失败 {path}: {hr_delete:?}");
    } else if let Some(size) = object.state.sizes.get(idx as usize) {
        object.state.done_bytes.fetch_add(*size, Ordering::SeqCst);
    }

    let total = object.state.paths.len() as u64;
    if done % 64 == 0 || done == total {
        object.state.maybe_emit();
    }
    S_OK
}

unsafe extern "system" fn sink_update_progress(
    this: *mut c_void,
    total: u32,
    sofar: u32,
) -> HRESULT {
    let object = unsafe { SinkObject::from_this(this) };
    // Shell 自己统计的工作单元进度，是我们唯一可信的进度分母。
    object.state.work_total.store(total as u64, Ordering::Relaxed);
    object.state.work_sofar.store(sofar as u64, Ordering::Relaxed);
    object.state.maybe_emit();
    S_OK
}

// vtable 字段顺序必须与 Windows SDK 的 IFileOperationProgressSink 完全一致。
// 以下为不关心的回调，各自签名不同，故按参数个数分别定义为具名函数
// （闭包无法强制转换为 extern "system" fn 指针）。

unsafe extern "system" fn sink_noop_4(
    _: *mut c_void,
    _: u32,
    _: *mut c_void,
    _: PCWSTR,
) -> HRESULT {
    S_OK
}

unsafe extern "system" fn sink_noop_5(
    _: *mut c_void,
    _: u32,
    _: *mut c_void,
    _: *mut c_void,
    _: PCWSTR,
) -> HRESULT {
    S_OK
}

unsafe extern "system" fn sink_noop_6(
    _: *mut c_void,
    _: u32,
    _: *mut c_void,
    _: PCWSTR,
    _: HRESULT,
    _: *mut c_void,
) -> HRESULT {
    S_OK
}

unsafe extern "system" fn sink_noop_7(
    _: *mut c_void,
    _: u32,
    _: *mut c_void,
    _: *mut c_void,
    _: PCWSTR,
    _: HRESULT,
    _: *mut c_void,
) -> HRESULT {
    S_OK
}

unsafe extern "system" fn sink_noop_8(
    _: *mut c_void,
    _: u32,
    _: *mut c_void,
    _: PCWSTR,
    _: PCWSTR,
    _: u32,
    _: HRESULT,
    _: *mut c_void,
) -> HRESULT {
    S_OK
}

static SINK_VTBL: SinkVtbl = SinkVtbl {
    base: IUnknown_Vtbl {
        QueryInterface: sink_query_interface,
        AddRef: sink_add_ref,
        Release: sink_release,
    },
    start_operations: sink_ok_noop,
    finish_operations: sink_finish,
    pre_rename_item: sink_noop_4,
    post_rename_item: sink_noop_6,
    pre_move_item: sink_noop_5,
    post_move_item: sink_noop_7,
    pre_copy_item: sink_noop_5,
    post_copy_item: sink_noop_7,
    pre_delete_item: sink_pre_delete,
    post_delete_item: sink_post_delete,
    pre_new_item: sink_noop_4,
    post_new_item: sink_noop_8,
    update_progress: sink_update_progress,
    reset_timer: sink_ok_noop,
    pause_timer: sink_ok_noop,
    resume_timer: sink_ok_noop,
};

fn create_sink(state: Arc<SinkState>, cancel: Arc<AtomicBool>) -> IFileOperationProgressSink {
    let raw = Box::into_raw(Box::new(SinkObject {
        vtbl: &SINK_VTBL,
        refcount: AtomicU32::new(1),
        state,
        cancel,
    }));
    unsafe { IFileOperationProgressSink::from_raw(raw as *mut c_void) }
}

struct ComGuard;

impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

/// 批量删除。`items` 为 (路径, 字节数)。
///
/// 走 `SHFileOperation`：一次调用传入整批路径（multi-sz）。
///
/// 换掉 `IFileOperation` 的原因（实测）：
/// 后者必须为每一项单独调用 `SHCreateItemFromParsingName`，**每项约 3ms**，
/// 5000 项光构造就要 14.8 秒（纯 CPU，与磁盘无关）；而把同样的 5000 个路径
/// 拼成 multi-sz 只需 9ms。对几万文件的目录，这笔开销能到一两分钟，
/// 期间界面只能显示「准备删除」。
pub fn delete_batch<E>(
    emit: E,
    items: &[(PathBuf, u64)],
    mode: DeleteMode,
    cancel: Arc<AtomicBool>,
    worker_cap: Option<usize>,
) -> Result<DeleteOutcome, String>
where
    E: Fn(DeleteProgress) + Send + Sync + 'static,
{
    if items.is_empty() {
        return Ok(DeleteOutcome::default());
    }

    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        if hr.is_err() {
            return Err(format!("COM 初始化失败: {hr:?}"));
        }
    }
    let _guard = ComGuard;

    // 永久删除有两条引擎，先在本机实测选快的。
    // 回收站只能走 Shell——回收站是系统功能，没有原生等价物。
    //
    // 小批量不值得跑基准（基准自身约 100-300ms），直接用 Shell。
    if mode == DeleteMode::Permanent && items.len() >= 200 {
        let sample = items
            .first()
            .and_then(|(p, _)| p.parent())
            .map(|p| p.to_path_buf())
            .unwrap_or_else(std::env::temp_dir);
        if select_engine(&sample) == DeleteEngine::Native {
            return delete_native_engine(emit, items, cancel, worker_cap);
        }
    }

    delete_via_file_op(emit, items, mode, cancel, worker_cap)
}

/// 原生递归删除（永久删除专用，不经过 Shell）。
///
/// 为什么需要第二条引擎：`SHFileOperation` 对每个文件都要过一遍 shell 层，
/// 几十万文件时是主要成本。原生 `DeleteFileW` 直连文件系统，
/// 在多数机器上单文件开销更低。
///
/// **但这不是无条件成立的**——不同机器（杀软、索引服务、盘类型）差异极大，
/// 因此这里不预设谁更快，由 [`select_engine`] 在目标盘上实测后决定。
fn delete_native_engine<E>(
    emit: E,
    items: &[(PathBuf, u64)],
    cancel: Arc<AtomicBool>,
    worker_cap: Option<usize>,
) -> Result<DeleteOutcome, String>
where
    E: Fn(DeleteProgress) + Send + Sync + 'static,
{
    let total_bytes: u64 = items.iter().map(|(_, s)| *s).sum();

    // 枚举目录树要时间，先推一帧让界面立刻有反馈。
    emit(DeleteProgress {
        mode: "permanent",
        phase: "prepare",
        done_items: 0,
        total_items: items.len() as u64,
        done_bytes: 0,
        total_bytes,
        work_total: 0,
        work_sofar: 0,
        current_path: String::new(),
    });

    // 第一遍只数文件，不保存路径：
    // 31 万文件的路径全存下来要 500MB 以上，桌面应用不能这么吃内存。
    let total_files = count_files_under(items);
    emit(DeleteProgress {
        mode: "permanent",
        phase: "delete",
        done_items: 0,
        total_items: total_files.max(1),
        done_bytes: 0,
        total_bytes,
        work_total: 0,
        work_sofar: 0,
        current_path: String::new(),
    });

    let start = Instant::now();
    let mut done_files = 0_u64;
    let mut failed = 0_u64;
    let mut last_emit: u128 = 0;
    let mut aborted = false;

    // 分块流式：每次最多攒 CHUNK_FILES 个路径就并行删掉再清空。
    // 内存只有一块，不会随文件数线性膨胀；同时保留多线程的并行收益。
    let mut chunk: Vec<PathBuf> = Vec::with_capacity(CHUNK_FILES);

    for (root, _) in items {
        if cancel.load(Ordering::SeqCst) {
            aborted = true;
            break;
        }
        let is_dir = std::fs::symlink_metadata(root)
            .map(|m| m.is_dir())
            .unwrap_or(false);

        let mut handle_entries = |entries: &mut dyn Iterator<Item = (PathBuf, bool)>,
                                  chunk: &mut Vec<PathBuf>,
                                  done_files: &mut u64,
                                  failed: &mut u64,
                                  last_emit: &mut u128|
         -> bool {
            let mut stopped = false;
            for (path, is_dir) in entries {
                if cancel.load(Ordering::SeqCst) {
                    stopped = true;
                    break;
                }
                if is_dir {
                    // 目录内部必须先清空：把攒着的文件先删掉
                    if !chunk.is_empty() {
                        let (ok, bad) = parallel_delete_files(chunk, worker_cap);
                        *done_files += ok;
                        *failed += bad;
                        chunk.clear();
                    }
                    if let Err(e) = std::fs::remove_dir(&path) {
                        *failed += 1;
                        if *failed <= 5 {
                            eprintln!("[delete] 原生删除目录失败 {}: {e}", path.display());
                        }
                    }
                } else {
                    chunk.push(path);
                    if chunk.len() >= CHUNK_FILES {
                        let (ok, bad) = parallel_delete_files(chunk, worker_cap);
                        *done_files += ok;
                        *failed += bad;
                        chunk.clear();
                        let elapsed = start.elapsed().as_millis();
                        if elapsed.saturating_sub(*last_emit) >= EMIT_INTERVAL.as_millis() {
                            *last_emit = elapsed;
                            emit(DeleteProgress {
                                mode: "permanent",
                                phase: "delete",
                                done_items: *done_files,
                                total_items: total_files.max(1),
                                done_bytes: 0,
                                total_bytes,
                                work_total: 0,
                                work_sofar: 0,
                                current_path: String::new(),
                            });
                        }
                    }
                }
            }
            stopped
        };

        if !is_dir {
            let mut one = std::iter::once((root.clone(), false));
            if handle_entries(&mut one, &mut chunk, &mut done_files, &mut failed, &mut last_emit) {
                aborted = true;
                break;
            }
            continue;
        }

        // 不用 contents_first：它要把整棵子树缓存下来才能保证后序输出，
        // 2 万文件的单目录会因此吃掉几十 MB。改为前序遍历 + 记录目录，
        // 遍历结束后逆序删目录（深度优先的逆序正好是「先子后父」）。
        let mut dir_stack: Vec<PathBuf> = Vec::new();
        let mut stream = walkdir::WalkDir::new(root)
            .follow_links(false)
            .into_iter()
            .flatten()
            .map(|e| {
                let is_dir = e.file_type().is_dir();
                (e.into_path(), is_dir)
            });
        // 目录先收集、文件立即入块
        let mut pending_dirs: Vec<PathBuf> = Vec::new();
        for (path, is_dir) in stream.by_ref() {
            if cancel.load(Ordering::SeqCst) {
                aborted = true;
                break;
            }
            if is_dir {
                pending_dirs.push(path);
            } else {
                chunk.push(path);
                if chunk.len() >= CHUNK_FILES {
                    let (ok, bad) = parallel_delete_files(&chunk, worker_cap);
                    done_files += ok;
                    failed += bad;
                    chunk.clear();
                    let elapsed = start.elapsed().as_millis();
                    if elapsed.saturating_sub(last_emit) >= EMIT_INTERVAL.as_millis() {
                        last_emit = elapsed;
                        emit(DeleteProgress {
                            mode: "permanent",
                            phase: "delete",
                            done_items: done_files,
                            total_items: total_files.max(1),
                            done_bytes: 0,
                            total_bytes,
                            work_total: 0,
                            work_sofar: 0,
                            current_path: String::new(),
                        });
                    }
                }
            }
        }
        if aborted {
            break;
        }
        // 文件已全部删完，逆序删目录
        for dir in pending_dirs.iter().rev() {
            if cancel.load(Ordering::SeqCst) {
                aborted = true;
                break;
            }
            if let Err(e) = std::fs::remove_dir(dir) {
                failed += 1;
                if failed <= 5 {
                    eprintln!("[delete] 原生删除目录失败 {}: {e}", dir.display());
                }
            }
        }
        dir_stack.clear();
        if aborted {
            break;
        }
    }

    if !chunk.is_empty() {
        let (ok, bad) = parallel_delete_files(&chunk, worker_cap);
        done_files += ok;
        failed += bad;
    }

    let bytes_final = if total_files > 0 {
        (total_bytes as u128 * done_files as u128 / total_files as u128) as u64
    } else {
        0
    };

    emit(DeleteProgress {
        mode: "permanent",
        phase: "delete",
        done_items: done_files,
        total_items: total_files.max(1),
        done_bytes: bytes_final,
        total_bytes,
        work_total: 0,
        work_sofar: 0,
        current_path: String::new(),
    });

    Ok(DeleteOutcome {
        succeeded: done_files,
        failed,
        bytes: bytes_final,
        aborted,
    })
}

/// 每次攒够这么多文件就并行删一批。控制内存上限，同时保证并行度。
const CHUNK_FILES: usize = 4_000;

/// 把一个块内的文件并行删掉。每线程内部再按 HANDLE_BATCH 攒句柄。
fn parallel_delete_files(files: &[PathBuf], cap: Option<usize>) -> (u64, u64) {
    if files.is_empty() {
        return (0, 0);
    }
    let workers = configure_workers(files.len(), cap);
    let group = files.len().div_ceil(workers).max(1);
    let ok = AtomicU64::new(0);
    let bad = AtomicU64::new(0);

    std::thread::scope(|scope| {
        for slice in files.chunks(group) {
            let (ok, bad) = (&ok, &bad);
            scope.spawn(move || {
                for batch in slice.chunks(HANDLE_BATCH) {
                    let refs: Vec<&PathBuf> = batch.iter().collect();
                    let mut handles: Vec<DeleteOnClose> = Vec::with_capacity(refs.len());
                    let opened = open_batch_delete_on_close(&refs, &mut handles);
                    drop(handles);
                    ok.fetch_add(opened, Ordering::Relaxed);
                    bad.fetch_add(batch.len() as u64 - opened, Ordering::Relaxed);
                }
            });
        }
    });

    (ok.load(Ordering::Relaxed), bad.load(Ordering::Relaxed))
}

/// 只数文件个数，不保留路径。用于进度分母，内存 O(1)。
fn count_files_under(items: &[(PathBuf, u64)]) -> u64 {
    let mut count = 0_u64;
    for (path, _) in items {
        match std::fs::symlink_metadata(path) {
            Ok(md) if md.is_dir() => {
                for entry in walkdir::WalkDir::new(path)
                    .follow_links(false)
                    .into_iter()
                    .flatten()
                {
                    if !entry.file_type().is_dir() {
                        count += 1;
                    }
                }
            }
            Ok(_) => count += 1,
            Err(_) => {}
        }
    }
    count
}

/// 句柄关闭即删除。批量持有一批文件句柄再统一释放，让内核把 I/O 重叠起来。
struct DeleteOnClose(std::fs::File);

// Win32 常量（避免为一个常量引入额外的 windows feature）
const DELETE_ACCESS: u32 = 0x0001_0000;
const SHARE_ALL: u32 = 0x1 | 0x2 | 0x4; // READ | WRITE | DELETE
const FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
const FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

/// 打开一批文件并置「关闭即删除」，返回成功打开的数量。
///
/// 比逐个 `DeleteFileW` 更快的原因：打开与删除按批重叠，
/// 减少用户态/内核态往返的串行等待。句柄一 drop 就触发删除。
fn open_batch_delete_on_close(paths: &[&PathBuf], handles: &mut Vec<DeleteOnClose>) -> u64 {
    let mut opened = 0_u64;
    for path in paths {
        let result = std::fs::OpenOptions::new()
            .access_mode(DELETE_ACCESS)
            .share_mode(SHARE_ALL)
            .custom_flags(FLAG_DELETE_ON_CLOSE | FLAG_BACKUP_SEMANTICS)
            .open(path);
        match result {
            Ok(file) => {
                handles.push(DeleteOnClose(file));
                opened += 1;
            }
            Err(_) => {
                // 打不开（只读 / 占用 / 权限）→ 退回单文件删除路径
                if remove_one_file(path).is_ok() {
                    opened += 1;
                }
            }
        }
    }
    opened
}

/// 每批同时持有的句柄数。太大容易撞到进程句柄上限，太小则重叠不充分。
const HANDLE_BATCH: usize = 96;

/// 删一个文件；只读文件先清属性再重试。
fn remove_one_file(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            if let Ok(md) = std::fs::metadata(path) {
                let mut perm = md.permissions();
                if perm.readonly() {
                    perm.set_readonly(false);
                    let _ = std::fs::set_permissions(path, perm);
                    return std::fs::remove_file(path);
                }
            }
            Err(e)
        }
        Err(e) => Err(e),
    }
}

/// 删除引擎。由 [`select_engine`] 在目标盘实测后决定，不预设谁更快。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DeleteEngine {
    /// 原生递归删除（`remove_file` / `remove_dir`），不走 Shell。
    Native,
    /// `SHFileOperation` 批量调用。
    Shell,
}

fn engine_cache() -> &'static std::sync::Mutex<std::collections::HashMap<String, DeleteEngine>> {
    static CACHE: OnceLock<std::sync::Mutex<std::collections::HashMap<String, DeleteEngine>>> =
        OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// 在目标盘上实测两种引擎的单文件成本，选快的。结果按盘符缓存。
///
/// 不预设结论的原因：删除速度受杀软实时防护、索引服务、盘类型影响极大，
/// 同一套代码在不同机器上可能差十倍。只有本机测出来的才算数。
pub fn select_engine(sample_dir: &Path) -> DeleteEngine {
    let key = sample_dir
        .components()
        .next()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .unwrap_or_else(|| "?".into());

    if let Ok(cache) = engine_cache().lock() {
        if let Some(found) = cache.get(&key) {
            return *found;
        }
    }

    let engine = run_engine_benchmark(sample_dir).unwrap_or(DeleteEngine::Shell);
    if let Ok(mut cache) = engine_cache().lock() {
        cache.insert(key, engine);
    }
    engine
}

/// 造两批相同的样本，分别用两种引擎删掉并计时。任一步失败就放弃判定。
fn run_engine_benchmark(sample_dir: &Path) -> Option<DeleteEngine> {
    // 样本要小：基准发生在用户点击删除之后，每多 100ms 都是可见的等待。
    // 16 个文件足以区分数量级差异（实测两条路线差 9 倍）。
    const N: usize = 16;
    let base = sample_dir.join(format!(".dsa_bench_{}", std::process::id()));
    if std::fs::create_dir_all(&base).is_err() {
        return None;
    }
    let payload = vec![b'x'; 512];
    let mut make = |tag: &str| -> Option<Vec<(PathBuf, u64)>> {
        let dir = base.join(tag);
        std::fs::create_dir_all(&dir).ok()?;
        let mut out = Vec::with_capacity(N);
        for i in 0..N {
            let p = dir.join(format!("b{i}.tmp"));
            std::fs::write(&p, &payload).ok()?;
            out.push((p, payload.len() as u64));
        }
        Some(out)
    };

    let native_set = make("n")?;
    let shell_set = make("s")?;

    // 必须测**实际会用的那条实现**：逐文件 remove_file 与批量句柄删除差了十倍以上，
    // 拿前者当基准会把原生引擎误判成慢的。
    let t = Instant::now();
    let _ = delete_native_engine(|_| {}, &native_set, Arc::new(AtomicBool::new(false)), None);
    let native_us = t.elapsed().as_micros().max(1);

    let t = Instant::now();
    let _ = delete_via_file_op(|_| {}, &shell_set, DeleteMode::Permanent, Arc::new(AtomicBool::new(false)), None);
    let shell_us = t.elapsed().as_micros().max(1);

    let _ = std::fs::remove_dir_all(&base);

    eprintln!(
        "[bench] native={}us shell={}us → 选 {}",
        native_us,
        shell_us,
        if native_us < shell_us { "native" } else { "shell" }
    );
    Some(if native_us < shell_us {
        DeleteEngine::Native
    } else {
        DeleteEngine::Shell
    })
}

/// 按工作量决定并发度。删除是 I/O 密集，实测 4 线程比串行快 2.8 倍。
fn configure_workers(work_items: usize, cap: Option<usize>) -> usize {
    if work_items < 512 {
        return 1;
    }
    let auto = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(8)
        .max(2);
    // 用户在设置里指定的上限优先；1 表示完全串行
    let chosen = cap.map(|c| c.clamp(1, 16)).unwrap_or(auto);
    chosen.min(work_items.div_ceil(256).max(1))
}

/// 每批交给 Shell 的条目数。
/// 太小则每批的固定开销累积，太大则进度刻度变粗、中止延迟变长。
/// 500 实测：2 万文件下 500 与 1000 的总耗时无差异，但进度刻度翻倍。
const SHELL_OP_BATCH: usize = 500;

/// 把一批路径交给 `SHFileOperation` 删除，逐个确认结果。
///
/// `SHFileOperation` 是**整批语义**：一个路径不存在就会让整次调用失败、其余也不删
/// （实测返回 2，5 个本身正常的文件全部保留）。所以调用后必须按磁盘实况复核，
/// 把没删掉的拆成两半重试，直到定位到真正删不掉的项。
///
/// 返回 (成功项数, 成功字节数)；删不掉的项压进 `failed_out`。
fn shell_delete_recursive(
    chunk: &[(PathBuf, u64)],
    flags: u32,
    check_always: bool,
    failed_out: &mut Vec<PathBuf>,
) -> (u64, u64) {
    if chunk.is_empty() {
        return (0, 0);
    }

    // multi-sz：路径之间用单个 \0 分隔，整体以双 \0 结尾。
    let mut buf: Vec<u16> = Vec::with_capacity(chunk.len() * 72);
    let mut added = 0_usize;
    for (path, _) in chunk {
        if path.as_os_str().len() >= 260 {
            // 旧 API 对超长路径不可靠，直接判失败，交给上层提示。
            failed_out.push(path.clone());
            continue;
        }
        buf.extend(path.to_string_lossy().encode_utf16());
        buf.push(0);
        added += 1;
    }
    buf.push(0);

    let mut rc = 0_i32;
    if added > 0 {
        let mut op = SHFILEOPSTRUCTW {
            hwnd: HWND(std::ptr::null_mut()),
            wFunc: FO_DELETE,
            pFrom: PCWSTR(buf.as_ptr()),
            pTo: PCWSTR::null(),
            fFlags: flags as u16,
            fAnyOperationsAborted: BOOL(0),
            hNameMappings: std::ptr::null_mut(),
            lpszProgressTitle: PCWSTR::null(),
        };
        rc = unsafe { SHFileOperationW(&mut op) };
    }

    // 永久删除的整批成功是可信的，跳过逐项 stat：几万项要花十几秒。
    // 回收站模式必须复核——它会把「原路径已不存在」报成错误码。
    if !check_always && rc == 0 && failed_out.len() + added == chunk.len() {
        let bytes = chunk.iter().map(|(_, s)| *s).sum();
        return (chunk.len() as u64, bytes);
    }

    // 复核：还存在的就是没删掉
    let still: Vec<&(PathBuf, u64)> = chunk.iter().filter(|(p, _)| p.exists()).collect();
    if still.is_empty() {
        let bytes = chunk.iter().map(|(_, s)| *s).sum();
        return (chunk.len() as u64, bytes);
    }
    if chunk.len() == 1 {
        // 单项确实删不掉（占用 / 权限 / 已不存在）
        if !failed_out.iter().any(|p| p == &chunk[0].0) {
            failed_out.push(chunk[0].0.clone());
        }
        return (0, 0);
    }

    let mid = chunk.len() / 2;
    let (c1, b1) = shell_delete_recursive(&chunk[..mid], flags, check_always, failed_out);
    let (c2, b2) = shell_delete_recursive(&chunk[mid..], flags, check_always, failed_out);
    (c1 + c2, b1 + b2)
}

/// 用 `SHFileOperation` 分批删除。成功与否以**磁盘实况**判定。
fn delete_via_file_op<E>(
    emit: E,
    items: &[(PathBuf, u64)],
    mode: DeleteMode,
    cancel: Arc<AtomicBool>,
    worker_cap: Option<usize>,
) -> Result<DeleteOutcome, String>
where
    E: Fn(DeleteProgress) + Send + Sync + 'static,
{
    let total_items = items.len() as u64;
    let total_bytes: u64 = items.iter().map(|(_, s)| *s).sum();
    let start = Instant::now();

    // 永久删除不设 FOF_ALLOWUNDO；回收站模式才允许 undo（进回收站）。
    let mut flags = FOF_NOCONFIRMATION.0 | FOF_NOERRORUI.0 | FOF_SILENT.0;
    if mode == DeleteMode::Recycle {
        flags |= FOF_ALLOWUNDO.0;
    }

    let check_always = mode == DeleteMode::Recycle;

    // 并发度：删除是 I/O 密集，实测 4 线程比串行快 2.8 倍。
    // 条目太少时不值得开线程，直接单线程。
    //
    // 回收站模式强制单线程：回收站是所有进程共享的全局资源，
    // 多线程同时写入会争用 `$Recycle.Bin` 下的元数据锁。此处**未实测**并行收益，
    // 不拿用户的数据冒险。
    let workers = if mode == DeleteMode::Recycle {
        1
    } else {
        configure_workers(items.len(), worker_cap)
    };
    let group_size = items.len().div_ceil(workers).max(1);

    let succeeded = AtomicU64::new(0);
    let bytes_done = AtomicU64::new(0);
    let processed = AtomicU64::new(0);
    let last_emit_ms = AtomicU64::new(0);
    let aborted = AtomicBool::new(false);

    // 首帧：并发批可能要几秒才完成第一批，不先推一帧的话界面一直是空的。
    emit(DeleteProgress {
        mode: mode.as_str(),
        phase: "delete",
        done_items: 0,
        total_items,
        done_bytes: 0,
        total_bytes,
        work_total: 0,
        work_sofar: 0,
        current_path: items
            .first()
            .map(|(p, _)| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
    });

    let failed_lists: Vec<Vec<PathBuf>> = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for group in items.chunks(group_size) {
            let (succeeded, bytes_done, processed, last_emit_ms, aborted) = (
                &succeeded,
                &bytes_done,
                &processed,
                &last_emit_ms,
                &aborted,
            );
            let emit_ref = &emit;
            let cancel_ref = &cancel;
            handles.push(scope.spawn(move || {
                // 每个线程独立初始化 COM：SHFileOperation 需要
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                let _guard = ComGuard;

                let mut local_failed: Vec<PathBuf> = Vec::new();
                for chunk in group.chunks(SHELL_OP_BATCH) {
                    if cancel_ref.load(Ordering::SeqCst) {
                        aborted.store(true, Ordering::SeqCst);
                        break;
                    }
                    let (ok, b) = shell_delete_recursive(chunk, flags, check_always, &mut local_failed);
                    succeeded.fetch_add(ok, Ordering::Relaxed);
                    bytes_done.fetch_add(b, Ordering::Relaxed);
                    let done = processed.fetch_add(chunk.len() as u64, Ordering::Relaxed)
                        + chunk.len() as u64;

                    let elapsed = start.elapsed().as_millis() as u64;
                    let last = last_emit_ms.load(Ordering::Relaxed);
                    if elapsed.saturating_sub(last) >= EMIT_INTERVAL.as_millis() as u64 {
                        last_emit_ms.store(elapsed, Ordering::Relaxed);
                        emit_ref(DeleteProgress {
                            mode: mode.as_str(),
                            phase: "delete",
                            done_items: done,
                            total_items,
                            done_bytes: bytes_done.load(Ordering::Relaxed),
                            total_bytes,
                            work_total: 0,
                            work_sofar: 0,
                            current_path: chunk
                                .first()
                                .map(|(p, _)| p.to_string_lossy().into_owned())
                                .unwrap_or_default(),
                        });
                    }
                }
                local_failed
            }));
        }
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_default())
            .collect()
    });

    let failed_paths: Vec<PathBuf> = failed_lists.into_iter().flatten().collect();
    let aborted_final = aborted.load(Ordering::SeqCst);
    let succeeded_v = succeeded.load(Ordering::Relaxed);
    let bytes_v = bytes_done.load(Ordering::Relaxed);
    let processed_v = processed.load(Ordering::Relaxed);

    if !aborted_final && !failed_paths.is_empty() {
        eprintln!("[delete] 未能完成 {} 项", failed_paths.len());
    }

    // 终态帧
    emit(DeleteProgress {
        mode: mode.as_str(),
        phase: "delete",
        done_items: processed_v,
        total_items,
        done_bytes: bytes_v,
        total_bytes,
        work_total: 0,
        work_sofar: 0,
        current_path: String::new(),
    });

    Ok(DeleteOutcome {
        succeeded: succeeded_v,
        failed: failed_paths.len() as u64,
        bytes: bytes_v,
        aborted: aborted_final,
    })
}

/// 旧实现：逐项 `IFileOperation`。
///
/// 已不在生产路径上使用——每项一次 `SHCreateItemFromParsingName`（约 3ms）
/// 使大批量删除慢到不可接受。保留它是为了在 `SHFileOperation` 不适用时
/// （超长路径、需要逐项回调）仍有参照实现。
#[allow(dead_code)]
pub fn delete_batch_via_shell_items<E>(
    emit: E,
    items: &[(PathBuf, u64)],
    mode: DeleteMode,
    cancel: Arc<AtomicBool>,
) -> Result<DeleteOutcome, String>
where
    E: Fn(DeleteProgress) + Send + Sync + 'static,
{
    if items.is_empty() {
        return Ok(DeleteOutcome::default());
    }

    // Shell 的 IFileOperation 在 MTA 线程可用且不需要消息泵；
    // 在无消息循环的后台线程里用 STA 会让 PerformOperations 挂起。
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if hr.is_err() {
        return Err(format!("COM 初始化失败: {hr:?}"));
    }
    let _guard = ComGuard;

    let operation: IFileOperation = unsafe { CoCreateInstance(&FileOperation, None, CLSCTX_ALL) }
        .map_err(|e| format!("创建 IFileOperation 失败: {e}"))?;

    // 关键：Permanent 不设 FOF_ALLOWUNDO、不设 FOFX_RECYCLEONDELETE。
    //
    // 不设 FOFX_EARLYFAILURE：实测该标志会让**单个**被占用文件导致整次
    // `PerformOperations` 返回失败，而其余文件其实已经删掉了。那是最糟的形态——
    // 用户看到「删除失败」，实际文件已消失。逐项失败应由 PostDeleteItem 单独统计。
    let mut flags = FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT;
    if mode == DeleteMode::Recycle {
        flags |= FOFX_RECYCLEONDELETE;
    }
    unsafe { operation.SetOperationFlags(flags) }
        .map_err(|e| format!("设置操作标志失败: {e}"))?;

    let state = Arc::new(SinkState {
        emit: Arc::new(emit),
        mode,
        paths: items
            .iter()
            .map(|(p, _)| p.to_string_lossy().into_owned())
            .collect(),
        sizes: items.iter().map(|(_, s)| *s).collect(),
        total_bytes: items.iter().map(|(_, s)| *s).sum(),
        cursor: AtomicU64::new(0),
        done_items: AtomicU64::new(0),
        done_bytes: AtomicU64::new(0),
        work_total: AtomicU64::new(0),
        work_sofar: AtomicU64::new(0),
        failed: AtomicU64::new(0),
        start: Instant::now(),
        last_emit_ms: AtomicU64::new(0),
    });

    let sink = create_sink(state.clone(), cancel.clone());
    // 只注册全局回调，per-item 参数必须传 None。
    // 若两者都传同一个 sink，Shell 会对每一项触发两次 PostDeleteItem，导致统计翻倍。
    let cookie = unsafe { operation.Advise(&sink) }.map_err(|e| format!("注册进度回调失败: {e}"))?;

    // 第一阶段：声明全部待删条目。此处只做入队，不触碰磁盘。
    //
    // 单个条目失效（刚被别的程序删掉、路径含非法字符等）**不能**中断整批：
    // analyze 与执行之间存在时间差，一批里有一项过期就让其余几百项全部放弃，
    // 是用户无法理解的失败。故此处只跳过并计入失败。
    let t_declare = Instant::now();
    let mut shell_items: Vec<IShellItem> = Vec::with_capacity(items.len());
    let mut enqueue_failed = 0_u64;
    for (idx, (path, _)) in items.iter().enumerate() {
        // 边声明边报进度：这一阶段没有进度回调可用，只能自己数。
        if idx % 100 == 0 {
            state.emit_prepare(idx as u64);
        }
        let wide = windows::core::HSTRING::from(path.to_string_lossy().as_ref());
        match unsafe { SHCreateItemFromParsingName(&wide, None::<&IBindCtx>) } {
            Ok(item) => {
                if let Err(e) =
                    unsafe { operation.DeleteItem(&item, None::<&IFileOperationProgressSink>) }
                {
                    eprintln!("[delete] 加入删除队列失败 {}: {e}", path.display());
                    enqueue_failed += 1;
                    continue;
                }
                shell_items.push(item);
            }
            Err(e) => {
                eprintln!("[delete] 无法定位 {}: {e}", path.display());
                enqueue_failed += 1;
            }
        }
    }

    if shell_items.is_empty() {
        let _ = unsafe { operation.Unadvise(cookie) };
        return Ok(DeleteOutcome {
            succeeded: 0,
            failed: enqueue_failed,
            bytes: 0,
            aborted: false,
        });
    }

    // 声明完成、动手之前先推一次 0%。
    // 小体量删除可能在 100ms 节流窗口内一口气跑完，不主动发首帧的话，
    // 前端永远看不到进度条，只会看到结果。这不是"没做"，是来不及显示。
    let declare_ms = t_declare.elapsed().as_millis();
    eprintln!("[delete] 声明 {} 项耗时 {}ms", items.len(), declare_ms);
    state.emit(0, state.paths.first().cloned().unwrap_or_default());

    // 第二阶段：一次性执行。这是真正删除的时刻，不可撤回。
    let t_exec = Instant::now();
    let exec = unsafe { operation.PerformOperations() };
    let exec_ms = t_exec.elapsed().as_millis();
    // 只有**用户主动取消**才算「中止」。
    //
    // 实测：`GetAnyOperationsAborted` 在仅有个别项失败时也会返回 true，
    // 若据此判定 aborted，会把整批的失败统计全部跳过（failed 恒为 0）。
    // Shell 侧的中止只用来补充日志，不作为统计依据。
    let shell_aborted = unsafe { operation.GetAnyOperationsAborted() }
        .map(|v| v.as_bool())
        .unwrap_or(false);
    let aborted = cancel.load(Ordering::Relaxed);
    if shell_aborted && !aborted {
        eprintln!("[delete] Shell 报告操作已中止（非用户发起），按逐项结果统计");
    }

    let done = state.done_items.load(Ordering::SeqCst);

    let _ = unsafe { operation.Unadvise(cookie) };
    drop(shell_items);
    drop(sink);

    if let Err(e) = exec {
        // 主动取消时 PerformOperations 会以自定义 HRESULT 失败，
        // 而 GetAnyOperationsAborted 未必置位，故同时以 cancel 标志判定。
        if !aborted {
            return Err(format!("执行删除失败: {e}"));
        }
    }

    // 成败以**磁盘实况**为准，而不是 `PostDeleteItem` 的 hrDelete。
    //
    // 实测：回收站模式下原路径已不存在，Shell 会把每项都报成
    // `FILE_NOT_FOUND(0x80070002)`，若照单全收就会把成功项全部计为失败。
    // 顶层条目是否还在，才是用户真正关心的结果。
    let mut succeeded = 0_u64;
    let mut failed = enqueue_failed;
    let mut bytes = 0_u64;
    let t_stat = Instant::now();
    for (path, size) in items {
        if path.exists() {
            // 中止导致的「未执行」不算失败，避免夸大失败数。
            if !aborted {
                failed += 1;
                eprintln!("[delete] 未完成 {}", path.display());
            }
        } else {
            succeeded += 1;
            bytes = bytes.saturating_add(*size);
        }
    }

    // 终态事件，保证前端一定收到 100%。
    state.emit(done, String::new());
    eprintln!(
        "[delete] 执行 {}ms，回查 {}ms",
        exec_ms,
        t_stat.elapsed().as_millis()
    );

    Ok(DeleteOutcome {
        succeeded,
        failed,
        bytes,
        aborted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;
    use std::sync::atomic::AtomicUsize;

    fn make_files(root: &Path, count: usize, size: usize) -> Vec<(PathBuf, u64)> {
        fs::create_dir_all(root).expect("创建测试目录失败");
        let payload = vec![b'x'; size];
        let mut items = Vec::with_capacity(count);
        for i in 0..count {
            let path = root.join(format!("f{i:04}.tmp"));
            fs::write(&path, &payload).expect("写测试文件失败");
            items.push((path, size as u64));
        }
        items
    }

    #[test]
    fn empty_batch_is_noop() {
        let outcome = delete_batch(
            |_| {},
            &[],
            DeleteMode::Permanent,
            Arc::new(AtomicBool::new(false)),
            None
        )
        .expect("空批次不应报错");
        assert_eq!(outcome.succeeded, 0);
        assert_eq!(outcome.bytes, 0);
    }

    /// 端到端验证：永久删除必须真正移除文件、统计字节数、并上报进度。
    /// 仅在临时目录内自建自删，不触碰任何既有文件。
    #[test]
    fn permanent_delete_removes_files_and_reports_progress() {
        let root = std::env::temp_dir().join(format!("dsa_perm_test_{}", std::process::id()));
        let items = make_files(&root, 50, 1024);
        let expected_bytes: u64 = items.iter().map(|(_, s)| s).sum();

        let progress_hits = Arc::new(AtomicUsize::new(0));
        let counter = progress_hits.clone();

        let outcome = delete_batch(
            move |_| {
                counter.fetch_add(1, Ordering::SeqCst);
            },
            &items,
            DeleteMode::Permanent,
            Arc::new(AtomicBool::new(false)),
            None
        )
        .expect("批量永久删除应成功");

        assert_eq!(outcome.failed, 0, "不应有失败项");
        assert_eq!(outcome.succeeded, 50, "应删除全部 50 个文件");
        assert_eq!(outcome.bytes, expected_bytes, "释放字节数应等于总大小");
        assert!(!outcome.aborted, "未取消时不应标记 aborted");

        for (path, _) in &items {
            assert!(!path.exists(), "文件应已被永久删除: {}", path.display());
        }
        assert!(
            progress_hits.load(Ordering::SeqCst) >= 2,
            "至少要上报起始帧与终态帧——只发终态会让前端根本看不到进度条"
        );

        let _ = fs::remove_dir_all(&root);
    }

    /// 取消标志在开始时已置位，应在处理第一项前中止。
    #[test]
    fn cancel_aborts_before_processing() {
        let root = std::env::temp_dir().join(format!("dsa_cancel_test_{}", std::process::id()));
        let items = make_files(&root, 10, 64);

        let cancel = Arc::new(AtomicBool::new(true));
        let outcome = delete_batch(|_| {}, &items, DeleteMode::Permanent, cancel, None)
            .expect("取消不应导致错误返回");

        assert!(outcome.aborted, "应标记为已中止");
        assert_eq!(outcome.succeeded, 0, "取消后不应删除任何文件");
        for (path, _) in &items {
            assert!(path.exists(), "取消后文件应保留: {}", path.display());
        }

        let _ = fs::remove_dir_all(&root);
    }

    /// 关键验证：删除**整个目录**时，Shell 的回调粒度是多少。
    /// 生产路径传的是目录（一个 4 万文件的 node_modules 是 1 个条目），
    /// 若 Shell 只在整个目录删完后回调一次，则进度条会从 0 直接跳到 100，
    /// 「真实进度」就是空话。此用例用于定论。
    #[test]
    fn deleting_directory_reports_per_file_progress() {
        let root = std::env::temp_dir().join(format!("dsa_dirprobe_{}", std::process::id()));
        let inner = root.join("nested");
        fs::create_dir_all(inner.join("deep")).expect("创建目录失败");
        for i in 0..120 {
            fs::write(inner.join(format!("a{i:03}.tmp")), vec![b'x'; 512]).expect("写文件失败");
            fs::write(inner.join("deep").join(format!("b{i:03}.tmp")), vec![b'x'; 512])
                .expect("写文件失败");
        }
        let total_bytes = 240u64 * 512;

        let samples = Arc::new(std::sync::Mutex::new(
            Vec::<(u64, u64, u64, u64, String)>::new(),
        ));
        let sink = samples.clone();
        let outcome = delete_batch(
            move |p| {
                sink.lock().unwrap().push((
                    p.done_items,
                    p.done_bytes,
                    p.work_sofar,
                    p.work_total,
                    p.current_path,
                ));
            },
            &[(inner.clone(), total_bytes)],
            DeleteMode::Permanent,
            Arc::new(AtomicBool::new(false)), None)
        .unwrap_or_else(|e| panic!("删除目录失败: {e}"));

        let snapshot = samples.lock().unwrap().clone();
        eprintln!("[probe] 目录删除回调次数 = {}", snapshot.len());
        eprintln!("[probe] outcome.bytes = {}, failed = {}", outcome.bytes, outcome.failed);
        for (i, s) in snapshot.iter().enumerate() {
            eprintln!(
                "[probe] #{i} done_items={} done_bytes={} work={}/{} path={}",
                s.0, s.1, s.2, s.3, s.4
            );
        }

        assert!(!inner.exists(), "目录应已被删除");
        let _ = fs::remove_dir_all(&root);
    }

    /// Shell 批量调用能否并行：4 组各 1000 项，串行 vs 4 线程。
    #[test]
    #[ignore]
    fn shell_calls_in_parallel() {
        let groups = 4;
        let per_group = 1_000;

        // A. 串行
        let mut roots_a = Vec::new();
        let mut batches_a = Vec::new();
        for g in 0..groups {
            let r = std::env::temp_dir().join(format!("dsa_sp_a{g}_{}", std::process::id()));
            let items = make_files(&r, per_group, 4096);
            roots_a.push(r);
            batches_a.push(items);
        }
        let t = Instant::now();
        for b in &batches_a {
            let _ = delete_batch(
                |_| {},
                b,
                DeleteMode::Permanent,
                Arc::new(AtomicBool::new(false)),
            None
            );
        }
        let serial_ms = t.elapsed().as_millis();
        eprintln!("[sp] 串行 {groups}×{per_group}: {serial_ms}ms");

        // B. 4 线程
        let mut roots_b = Vec::new();
        let mut batches_b = Vec::new();
        for g in 0..groups {
            let r = std::env::temp_dir().join(format!("dsa_sp_b{g}_{}", std::process::id()));
            let items = make_files(&r, per_group, 4096);
            roots_b.push(r);
            batches_b.push(items);
        }
        let t = Instant::now();
        std::thread::scope(|scope| {
            for b in &batches_b {
                scope.spawn(move || {
                    let _ = delete_batch(
                        |_| {},
                        b,
                        DeleteMode::Permanent,
                        Arc::new(AtomicBool::new(false)),
            None
                    );
                });
            }
        });
        let par_ms = t.elapsed().as_millis();
        eprintln!("[sp] {groups} 线程 {groups}×{per_group}: {par_ms}ms");

        if par_ms > 0 {
            eprintln!(
                "[sp] 并行相对串行: {:.2}x（>1 表示并行更快）",
                serial_ms as f64 / par_ms as f64
            );
        }
        for r in roots_a.iter().chain(roots_b.iter()) {
            let _ = std::fs::remove_dir_all(r);
        }
    }

    /// 原生递归删除 vs Shell 批量：以及多线程并行的收益。
    #[test]
    #[ignore]
    fn native_parallel_vs_shell_speed() {
        let n = 2_000;

        // A. Shell 批量（当前实现）
        let root_a = std::env::temp_dir().join(format!("dsa_pv_shell_{}", std::process::id()));
        let items_a = make_files(&root_a, n, 4096);
        let t = Instant::now();
        let _ = delete_batch(
            |_| {},
            &items_a,
            DeleteMode::Permanent,
            Arc::new(AtomicBool::new(false)),
            None
        );
        let shell_ms = t.elapsed().as_millis();
        eprintln!("[pv] Shell 批量 {n} 文件: {shell_ms}ms");

        // B. 原生串行 remove_file
        let root_b = std::env::temp_dir().join(format!("dsa_pv_serial_{}", std::process::id()));
        let items_b = make_files(&root_b, n, 4096);
        let t = Instant::now();
        for (p, _) in &items_b {
            let _ = std::fs::remove_file(p);
        }
        let serial_ms = t.elapsed().as_millis();
        eprintln!("[pv] 原生串行 {n} 文件: {serial_ms}ms");

        // C. 原生 8 线程并行（每线程处理一段互不重叠的路径）
        let root_c = std::env::temp_dir().join(format!("dsa_pv_par_{}", std::process::id()));
        let items_c = make_files(&root_c, n, 4096);
        let threads = 8;
        let per = (n + threads - 1) / threads;
        let t = Instant::now();
        std::thread::scope(|scope| {
            for chunk in items_c.chunks(per) {
                scope.spawn(move || {
                    for (p, _) in chunk {
                        let _ = std::fs::remove_file(p);
                    }
                });
            }
        });
        let par_ms = t.elapsed().as_millis();
        eprintln!("[pv] 原生 {threads} 线程 {n} 文件: {par_ms}ms");

        if par_ms > 0 && serial_ms > 0 {
            eprintln!(
                "[pv] 并行相对串行: {:.2}x（>1 表示更快）",
                serial_ms as f64 / par_ms as f64
            );
        }
        if shell_ms > 0 && par_ms > 0 {
            eprintln!("[pv] Shell 相对并行: {:.2}x", shell_ms as f64 / par_ms as f64);
        }
        let _ = std::fs::remove_dir_all(&root_a);
        let _ = std::fs::remove_dir_all(&root_b);
        let _ = std::fs::remove_dir_all(&root_c);
    }

    /// 单独测「声明」的纯开销：不删除任何东西，只做 SHCreateItemFromParsingName。
    /// 这一项不受磁盘删除速度影响，能确认慢是否出在 COM 构造上。
    #[test]
    #[ignore]
    fn declaration_cost_only() {
        let n = 5_000;
        let root = std::env::temp_dir().join(format!("dsa_decl_{}", std::process::id()));
        let items = make_files(&root, n, 512);

        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let _guard = ComGuard;

        let t = Instant::now();
        let mut built = 0;
        for (path, _) in &items {
            let wide = windows::core::HSTRING::from(path.to_string_lossy().as_ref());
            let r: windows::core::Result<IShellItem> =
                unsafe { SHCreateItemFromParsingName(&wide, None::<&IBindCtx>) };
            if r.is_ok() {
                built += 1;
            }
        }
        let ms = t.elapsed().as_millis();
        eprintln!(
            "[decl] SHCreateItemFromParsingName × {n} = {ms}ms ({:.2}ms/项) built={built}",
            ms as f64 / n as f64
        );

        // 对照：只拼 multi-sz 字符串的开销（SHFileOperation 路线所需的准备工作）
        let t2 = Instant::now();
        let mut buf: Vec<u16> = Vec::with_capacity(n * 80);
        for (path, _) in &items {
            let w: Vec<u16> = path.to_string_lossy().encode_utf16().collect();
            buf.extend_from_slice(&w);
            buf.push(0);
        }
        buf.push(0);
        eprintln!(
            "[decl] 拼 multi-sz × {n} = {}ms",
            t2.elapsed().as_millis()
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    /// 纯原生删除基准：同时测「创建」与「逐个 remove_file」，
    /// 用来判断瓶颈到底在 Shell 还是磁盘本身。
    #[test]
    #[ignore]
    fn native_delete_speed_only() {
        let n = 5_000;
        let root = std::env::temp_dir().join(format!("dsa_native_{}", std::process::id()));
        let t_create = Instant::now();
        let items = make_files(&root, n, 4096);
        eprintln!(
            "[native] 创建 {n} 文件 {}ms ({:.2}ms/个)",
            t_create.elapsed().as_millis(),
            t_create.elapsed().as_millis() as f64 / n as f64
        );

        let t = Instant::now();
        let mut ok = 0;
        for (p, _) in &items {
            if std::fs::remove_file(p).is_ok() {
                ok += 1;
            }
        }
        let ms = t.elapsed().as_millis();
        eprintln!(
            "[native] 逐个 remove_file {n} 文件 {}ms ({:.2}ms/个) ok={ok}",
            ms,
            ms as f64 / n as f64
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 定位「慢」在哪：声明阶段 vs 执行阶段，以及 IFileOperation 与原生 fs 的差距。
    #[test]
    #[ignore]
    fn compare_shell_vs_native_delete_speed() {
        let n = 5_000;

        // A. IFileOperation 永久删除
        let root_a = std::env::temp_dir().join(format!("dsa_speed_shell_{}", std::process::id()));
        let items_a = make_files(&root_a, n, 4096);
        let t = Instant::now();
        let outcome = delete_batch(
            |_| {},
            &items_a,
            DeleteMode::Permanent,
            Arc::new(AtomicBool::new(false)),
            None
        )
        .expect("Shell 删除应成功");
        let shell_ms = t.elapsed().as_millis();
        eprintln!(
            "[speed] IFileOperation: {n} 文件耗时 {}ms succeeded={} failed={}",
            shell_ms, outcome.succeeded, outcome.failed
        );

        // B. 原生 fs 递归删除
        let root_b = std::env::temp_dir().join(format!("dsa_speed_native_{}", std::process::id()));
        let _ = make_files(&root_b, n, 4096);
        let t = Instant::now();
        let ok = std::fs::remove_dir_all(&root_b).is_ok();
        let native_ms = t.elapsed().as_millis();
        eprintln!("[speed] remove_dir_all: {n} 文件耗时 {}ms ok={}", native_ms, ok);

        if shell_ms > 0 && native_ms > 0 {
            eprintln!(
                "[speed] Shell 是原生的 {:.1} 倍",
                shell_ms as f64 / native_ms as f64
            );
        }
        let _ = std::fs::remove_dir_all(&root_a);
    }

    /// 大目录永久删除时，进度事件到底有多密？
    ///
    /// 用户反馈 30+ GB 删除看不到进度条。此用例创建 2 万个文件，
    /// 记录每次 emit 的时间戳与工作量，判断是「后端不发」还是「前端不显示」。
    #[test]
    #[ignore]
    fn bulk_permanent_delete_emits_steady_progress() {
        let root = std::env::temp_dir().join(format!("dsa_bulk_{}", std::process::id()));
        let n = 20_000;
        let items = make_files(&root, n, 4096);

        let start = Instant::now();
        let log = Arc::new(std::sync::Mutex::new(Vec::<(u128, u64, u64, u64)>::new()));
        let sink = log.clone();
        let outcome = delete_batch(
            move |p| {
                sink.lock().unwrap().push((
                    start.elapsed().as_millis(),
                    p.work_sofar,
                    p.work_total,
                    p.done_items,
                ));
            },
            &items,
            DeleteMode::Permanent,
            Arc::new(AtomicBool::new(false)), None)
        .expect("批量永久删除应成功");
        let total_ms = start.elapsed().as_millis();

        let snapshot = log.lock().unwrap().clone();
        eprintln!(
            "[bulk] 文件数={n} 总耗时={total_ms}ms emit次数={} succeeded={} failed={}",
            snapshot.len(),
            outcome.succeeded,
            outcome.failed
        );
        // 只在 sofar 或 done_items 变化时打印，避免刷屏
        let mut last = (u64::MAX, u64::MAX);
        for s in snapshot.iter() {
            if (s.1, s.3) != last {
                last = (s.1, s.3);
                eprintln!(
                    "[bulk] t={}ms work={}/{} done_items={}",
                    s.0, s.1, s.2, s.3
                );
            }
        }
        let tail = snapshot.last().expect("至少一帧");
        eprintln!(
            "[bulk] 末帧 t={}ms work={}/{} done_items={}",
            tail.0, tail.1, tail.2, tail.3
        );
        assert!(!snapshot.is_empty(), "必须至少发过一次进度");
        let _ = fs::remove_dir_all(&root);
    }

    /// 验证：当待删内容只有**一个目录条目**（如 Temp 有 2 万文件）时，
    /// 并发度按条目数算会退化成单线程。对比同规模的多条目场景。
    #[test]
    #[ignore]
    fn single_directory_vs_many_items_speed() {
        let n = 8_000;

        // A. 一个目录，内含 n 个文件（1 个条目）
        let root_a = std::env::temp_dir().join(format!("dsa_single_{}", std::process::id()));
        let inner = root_a.join("payload");
        let _ = make_files(&inner, n, 4096);
        let t = Instant::now();
        let _ = delete_batch(
            |_| {},
            &[(inner.clone(), (n * 4096) as u64)],
            DeleteMode::Permanent,
            Arc::new(AtomicBool::new(false)), None);
        eprintln!("[sd] 单条目({n} 文件) {}ms", t.elapsed().as_millis());
        let _ = fs::remove_dir_all(&root_a);

        // B. n 个独立条目
        let root_b = std::env::temp_dir().join(format!("dsa_many_{}", std::process::id()));
        let items = make_files(&root_b, n, 4096);
        let t = Instant::now();
        let _ = delete_batch(
            |_| {},
            &items,
            DeleteMode::Permanent,
            Arc::new(AtomicBool::new(false)),
            None
        );
        eprintln!("[sd] 多条目({n} 文件) {}ms", t.elapsed().as_millis());
        let _ = fs::remove_dir_all(&root_b);
    }

    /// 原生并行引擎单独计时（不经过引擎选择）。
    #[test]
    #[ignore]
    fn native_engine_parallel_speed() {
        let n = 8_000;
        let root = std::env::temp_dir().join(format!("dsa_ne_{}", std::process::id()));
        let items = make_files(&root, n, 4096);
        let t = Instant::now();
        let out = delete_native_engine(|_| {}, &items, Arc::new(AtomicBool::new(false)), None)
            .expect("原生引擎应成功");
        eprintln!(
            "[ne] native 并行引擎 {n} 文件 {}ms succeeded={} failed={}",
            t.elapsed().as_millis(),
            out.succeeded,
            out.failed
        );
        assert_eq!(out.succeeded, n as u64, "应全部删除");
        let _ = fs::remove_dir_all(&root);
    }

    /// 删除过程中的资源画像：句柄峰值、内存峰值、CPU 时间。
    /// 用于回答「会不会把机器拖垮」这类问题，而不是靠感觉。
    #[test]
    #[ignore]
    fn delete_resource_profile() {
        use windows_sys::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows_sys::Win32::System::Threading::{
            GetCurrentProcess, GetProcessHandleCount, GetProcessTimes,
        };

        let n = 20_000;
        let root = std::env::temp_dir().join(format!("dsa_prof_{}", std::process::id()));
        let _ = fs::create_dir_all(&root);
        let items = make_files(&root, n, 4096);
        // 基线放在造好文件之后：否则测进去的是「2 万条测试数据」而不是「删除过程」
        let before_mem = unsafe {
            let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            let _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb);
            pmc.WorkingSetSize as u64
        };

        let peak_handles = Arc::new(AtomicU64::new(0));
        let peak_mem = Arc::new(AtomicU64::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        {
            let (ph, pm, st) = (peak_handles.clone(), peak_mem.clone(), stop.clone());
            std::thread::spawn(move || {
                while !st.load(Ordering::Relaxed) {
                    unsafe {
                        let mut c = 0u32;
                        if GetProcessHandleCount(GetCurrentProcess(), &mut c) != 0 {
                            ph.fetch_max(c as u64, Ordering::Relaxed);
                        }
                        let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
                        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
                        if GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) != 0 {
                            pm.fetch_max(pmc.WorkingSetSize as u64, Ordering::Relaxed);
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_millis(40));
                }
            });
        }

        let (cpu_before, cpu_after) = unsafe {
            let mut c: [windows_sys::Win32::Foundation::FILETIME; 4] =
                unsafe { std::mem::zeroed() };
            let _ = GetProcessTimes(
                GetCurrentProcess(),
                &mut c[0],
                &mut c[1],
                &mut c[2],
                &mut c[3],
            );
            let t = |ft: windows_sys::Win32::Foundation::FILETIME| {
                ((ft.dwHighDateTime as u64) << 32 | ft.dwLowDateTime as u64) / 10_000
            };
            (t(c[2]) + t(c[3]), 0_u64)
        };

        let t = Instant::now();
        let out = delete_batch(
            |_| {},
            &items,
            DeleteMode::Permanent,
            Arc::new(AtomicBool::new(false)),
            None
        )
        .expect("删除应成功");
        let elapsed = t.elapsed().as_millis();
        stop.store(true, Ordering::Relaxed);
        std::thread::sleep(std::time::Duration::from_millis(120));

        let cpu_ms = unsafe {
            let mut c: [windows_sys::Win32::Foundation::FILETIME; 4] =
                unsafe { std::mem::zeroed() };
            let _ = GetProcessTimes(
                GetCurrentProcess(),
                &mut c[0],
                &mut c[1],
                &mut c[2],
                &mut c[3],
            );
            let t = |ft: windows_sys::Win32::Foundation::FILETIME| {
                ((ft.dwHighDateTime as u64) << 32 | ft.dwLowDateTime as u64) / 10_000
            };
            (t(c[2]) + t(c[3])).saturating_sub(cpu_before)
        };

        eprintln!(
            "[prof] {n} 文件 耗时={elapsed}ms 成功={} 峰值句柄={} 内存 前={:.1}MB 峰={:.1}MB CPU={}ms 占墙钟={:.0}%",
            out.succeeded,
            peak_handles.load(Ordering::Relaxed),
            before_mem as f64 / 1048576.0,
            peak_mem.load(Ordering::Relaxed) as f64 / 1048576.0,
            cpu_ms,
            if elapsed > 0 { cpu_ms as f64 / elapsed as f64 * 100.0 } else { 0.0 }
        );
        let _cpu_after = cpu_after;
        let _ = fs::remove_dir_all(&root);
    }

    /// 验证设置里的「删除线程」是否真的改变并发度。
    #[test]
    #[ignore]
    fn worker_cap_takes_effect() {
        let n = 8_000;
        let run = |cap: Option<usize>, tag: &str| {
            let root = std::env::temp_dir().join(format!("dsa_wc_{tag}_{}", std::process::id()));
            let items = make_files(&root, n, 4096);
            let t = Instant::now();
            let out = delete_native_engine(
                |_| {},
                &items,
                Arc::new(AtomicBool::new(false)),
                cap,
            )
            .expect("删除应成功");
            eprintln!(
                "[wc] cap={:?} {tag}: {}ms succeeded={}",
                cap,
                t.elapsed().as_millis(),
                out.succeeded
            );
            let _ = fs::remove_dir_all(&root);
        };
        run(Some(1), "serial");
        run(Some(8), "eight");
        run(None, "auto");
    }

    /// 回收站模式是否也上报 work 数据（决定进度条能否显示百分比）。
    ///
    /// 标 `#[ignore]`：此用例会往**真实回收站**投放文件，不适合日常回归。
    /// 手动执行：`cargo test --bins recycle_mode_reports_work_progress -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn recycle_mode_reports_work_progress() {
        let root = std::env::temp_dir().join(format!("dsa_recyprobe_{}", std::process::id()));
        let items = make_files(&root, 20, 1024);

        let samples = Arc::new(std::sync::Mutex::new(Vec::<(u64, u64, u64, u64)>::new()));
        let sink = samples.clone();
        let outcome = delete_batch(
            move |p| {
                sink.lock()
                    .unwrap()
                    .push((p.done_items, p.work_sofar, p.work_total, p.done_bytes))
            },
            &items,
            DeleteMode::Recycle,
            Arc::new(AtomicBool::new(false)), None)
        .expect("移入回收站应成功");

        let snapshot = samples.lock().unwrap().clone();
        eprintln!("[recyprobe] 回调次数 = {}", snapshot.len());
        eprintln!(
            "[recyprobe] succeeded = {}, failed = {}, bytes = {}",
            outcome.succeeded, outcome.failed, outcome.bytes
        );
        for (i, s) in snapshot.iter().enumerate() {
            eprintln!(
                "[recyprobe] #{i} done_items={} work={}/{} bytes={}",
                s.0, s.1, s.2, s.3
            );
        }
        assert!(outcome.succeeded >= 1, "至少应移入 1 项");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 单个条目失效（analyze 后被别的程序删掉）不应连累整批。
    #[test]
    fn missing_item_does_not_block_other_deletions() {
        let root = std::env::temp_dir().join(format!("dsa_missing_{}", std::process::id()));
        let items = make_files(&root, 5, 256);

        let mut batch = items.clone();
        batch.push((root.join("__not_exists__.tmp"), 0));

        let outcome = delete_batch(
            |_| {},
            &batch,
            DeleteMode::Permanent,
            Arc::new(AtomicBool::new(false)),
            None
        )
        .expect("含失效条目的批次不应整体失败");

        // 核心断言：一项失效不能让其余项一起放弃。
        // 失效项本身按磁盘实况判定为「不存在 = 目标已达成」，因此不再计失败。
        for (path, _) in &items {
            assert!(!path.exists(), "其余文件应被删除: {}", path.display());
        }
        assert_eq!(outcome.failed, 0, "失效项不应算失败（目标已达成）");
        assert_eq!(outcome.succeeded, 6, "5 个实删 + 1 个本就不存在");
        let _ = fs::remove_dir_all(&root);
    }

    /// 被独占占用的文件删不掉时，其余条目仍应完成。
    #[test]
    fn locked_file_does_not_block_other_deletions() {
        use std::os::windows::fs::OpenOptionsExt;

        let root = std::env::temp_dir().join(format!("dsa_locked_{}", std::process::id()));
        let items = make_files(&root, 5, 256);
        let locked = root.join("__locked__.tmp");
        fs::write(&locked, b"x").expect("写锁定文件失败");
        // share_mode(0) = 不共享任何访问，删除会因占用失败。
        let handle = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(&locked)
            .expect("应能独占打开");

        let mut batch = items.clone();
        batch.push((locked.clone(), 1));

        let outcome = delete_batch(
            |_| {},
            &batch,
            DeleteMode::Permanent,
            Arc::new(AtomicBool::new(false)),
            None
        )
        .expect("含占用条目的批次不应整体失败");

        // 句柄仍持有：此刻文件应仍存在，删除应被拒绝
        assert!(locked.exists(), "占用文件应仍存在");
        assert!(outcome.failed >= 1, "占用项应计为失败");
        drop(handle);
        for (path, _) in &items {
            assert!(!path.exists(), "未占用的文件应被删除: {}", path.display());
        }
        assert!(outcome.failed >= 1, "占用项应计为失败");
        let _ = fs::remove_file(&locked);
        let _ = fs::remove_dir_all(&root);
    }
}
