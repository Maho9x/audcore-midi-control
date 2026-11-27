//! 应用核心：全局上下文、主窗口生命周期、消息分发、后台重绘桥接。
//!
//! 架构要点（彻底抛弃 eframe 的关键）：
//! - 主窗口用原生 Win32 类创建，隐藏 = DestroyWindow，显示 = CreateWindowExW 重建。
//! - 托盘窗口常驻（隐藏、无标题、WS_EX_TOOLWINDOW），承担消息泵和控制消息中枢。
//! - 所有控制消息（显示/隐藏/退出/重绘）都发给常驻的托盘窗口，
//!   即使主窗口被销毁也不会丢消息 —— 这是 eframe 做不到的。

use crate::api::Cmd;
use crate::paint::Canvas;
use crate::state::{self, Shared};
use crate::ui;
use crate::win32::*;
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::OnceLock;
use std::time::Instant;

pub const MAIN_CLASS: &str = "AudcoreMidiMainWindow";
pub const WINDOW_TITLE: &str = "声核 MIDI 控制";
/// 窗口最小高度（逻辑像素）：原为 520，按要求放宽到其 2/3（≈347）。
/// 创建窗口与 WM_GETMINMAXINFO 共用，保证两处一致。
const MIN_WIN_H: f32 = 347.0;

static SHARED: OnceLock<Shared> = OnceLock::new();
static TX: OnceLock<Sender<Cmd>> = OnceLock::new();
static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
static LAST_GEO_SAVE: OnceLock<std::sync::Mutex<Instant>> = OnceLock::new();
/// 拖动/缩放期间暂停几何保存
static GEOMETRY_BUSY: AtomicIsize = AtomicIsize::new(0);

pub fn init(shared: Shared, tx: Sender<Cmd>) {
    let scale = shared.lock().unwrap().settings.ui_scale;
    PREV_SCALE.store((scale * 100.0).round() as isize, Ordering::Relaxed);
    let _ = SHARED.set(shared);
    let _ = TX.set(tx);
    let _ = LAST_GEO_SAVE.set(std::sync::Mutex::new(Instant::now()));
}

pub fn shared() -> &'static Shared {
    SHARED.get().expect("shared not initialized")
}
pub fn tx() -> &'static Sender<Cmd> {
    TX.get().expect("tx not initialized")
}

/// 当前界面缩放倍率
fn ui_scale() -> f32 {
    let s = shared().lock().unwrap().settings.ui_scale;
    if s > 0.1 { s } else { 1.0 }
}
/// 物理像素坐标 → 逻辑坐标
#[inline]
fn to_logical(v: i32, scale: f32) -> i32 {
    (v as f32 / scale).round() as i32
}

/// 缩放档位变化后：把窗口物理尺寸按新倍率调整，保持逻辑可视区域不变。
pub fn on_scale_changed() {
    let Some(h) = main_hwnd() else { return };
    let scale = ui_scale();
    unsafe {
        let mut r = Rect::default();
        if GetWindowRect(h, &mut r) != 0 {
            let old_scale = PREV_SCALE.load(Ordering::Relaxed) as f32 / 100.0;
            let old_scale = if old_scale > 0.1 { old_scale } else { 1.0 };
            let cw = r.w() as f32 / old_scale * scale;
            let ch = r.h() as f32 / old_scale * scale;
            SetWindowPos(h, std::ptr::null_mut(), r.left, r.top, cw.round() as i32, ch.round() as i32, 0x0004); // SWP_NOZORDER
            save_geometry_now(h);
        }
    }
    PREV_SCALE.store((scale * 100.0).round() as isize, Ordering::Relaxed);
    if let Some(h) = main_hwnd() {
        unsafe { InvalidateRect(h, std::ptr::null(), 1); }
    }
}

static PREV_SCALE: AtomicIsize = AtomicIsize::new(100);

pub fn main_hwnd() -> Option<Hwnd> {
    let h = MAIN_HWND.load(Ordering::Relaxed);
    if h != 0 { Some(h as Hwnd) } else { None }
}
fn set_main_hwnd(h: Hwnd) {
    MAIN_HWND.store(h as isize, Ordering::Relaxed);
}
pub fn tray_hwnd() -> Option<Hwnd> {
    let h = TRAY_HWND.load(Ordering::Relaxed);
    if h != 0 { Some(h as Hwnd) } else { None }
}
pub fn set_tray_hwnd(h: Hwnd) {
    TRAY_HWND.store(h as isize, Ordering::Relaxed);
}

// ---------------------------------------------------------------- 重绘桥接

/// 后台线程（API/MIDI）调用：请求重绘。发给常驻托盘窗口，主窗口销毁时消息不会丢。
pub fn request_repaint() {
    if let Some(h) = tray_hwnd() {
        unsafe {
            PostMessageW(h, WM_REPAINT, 0, 0);
        }
    }
}

/// 内置 repaint 闭包（交给 api::spawn / midi::spawn）
pub fn repaint_callback() -> state::Repaint {
    std::sync::Arc::new(request_repaint)
}

// ---------------------------------------------------------------- 窗口生命周期

/// 创建（或恢复）主窗口。可从托盘线程/单实例第二实例调用。
pub fn show_window() {
    // 已在：恢复 + 置前
    if let Some(h) = main_hwnd() {
        unsafe {
            if IsWindow(h) != 0 {
                ShowWindow(h, SW_RESTORE);
                ShowWindow(h, SW_SHOW);
                SetForegroundWindow(h);
                return;
            }
        }
        set_main_hwnd(std::ptr::null_mut());
    }
    create_main_window();
}

/// 隐藏到托盘：真正销毁主窗口。进程留在托盘，GetMessage 继续阻塞 → 0% CPU、后台进程。
pub fn hide_window() {
    let Some(h) = main_hwnd() else { return };
    unsafe {
        // 先保存几何
        save_geometry_now(h);
        if IsWindow(h) != 0 {
            DestroyWindow(h);
        }
    }
    set_main_hwnd(std::ptr::null_mut());
    ui::with_ui(|u| u.on_hidden());
    shared().lock().unwrap().log("窗口已销毁，进程留在托盘(双击托盘图标恢复)");
    request_repaint();
}

/// 退出程序：通知托盘窗口（常驻），由它 PostQuitMessage。
pub fn quit_app() {
    {
        let mut st = shared().lock().unwrap();
        st.quit = true;
    }
    if let Some(h) = tray_hwnd() {
        unsafe { PostMessageW(h, MSG_QUIT, 0, 0); }
    }
}

fn create_main_window() {
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class_name = wide(MAIN_CLASS);
        let title = wide(WINDOW_TITLE);

        // 读取上次的窗口尺寸与位置（逻辑像素 → 这里直接用物理像素，
        // 进程已声明 DPI 感知，坐标系统一）
        let (x, y, w, h) = {
            let st = shared().lock().unwrap();
            if let Some(g) = st.settings.window {
                (g[0] as i32, g[1] as i32, g[2] as i32, g[3] as i32)
            } else {
                (180, 120, 1180, 720)
            }
        };
        let scale = ui_scale();
        let min_w = (800.0 * scale).round() as i32;
        let min_h = (MIN_WIN_H * scale).round() as i32;
        let w = w.max(min_w);
        let h = h.max(min_h);

        let hwnd = CreateWindowExW(
            WS_EX_APPWINDOW,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN,
            x, y, w, h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null_mut(),
        );
        if hwnd.is_null() {
            shared().lock().unwrap().log("创建主窗口失败");
            return;
        }
        set_main_hwnd(hwnd);
        apply_round_region(hwnd);
        ui::with_ui(|u| u.on_shown());
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        shared().lock().unwrap().log("窗口已创建并显示");
        InvalidateRect(hwnd, std::ptr::null(), 1);
    }
}

/// 给无边框窗口设置 4px 圆角区域。
fn apply_round_region(hwnd: Hwnd) {
    unsafe {
        let mut r = Rect::default();
        if GetClientRect(hwnd, &mut r) == 0 { return; }
        let w = r.w();
        let h = r.h();
        if w <= 0 || h <= 0 { return; }
        let hr = CreateRoundRectRgn(0, 0, w + 1, h + 1, 8, 8); // 直径 8 → 半径 4px
        if !hr.is_null() {
            SetWindowRgn(hwnd, hr, 1); // 系统接管 hrgn 所有权
        }
    }
}

pub fn register_main_class() -> bool {
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class_name = wide(MAIN_CLASS);
        let cls = WndClassW {
            style: 0,
            wnd_proc: main_wnd_proc as *const () as usize,
            cls_extra: 0,
            wnd_extra: 0,
            instance,
            icon: crate::tray::app_icon(),
            cursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW as *const u16),
            background: std::ptr::null_mut(),
            menu_name: std::ptr::null(),
            class_name: class_name.as_ptr(),
        };
        RegisterClassW(&cls) != 0
    }
}

/// 保存窗口位置尺寸到 settings（节流写盘）
fn save_geometry_if_due(hwnd: Hwnd) {
    if GEOMETRY_BUSY.load(Ordering::Relaxed) != 0 {
        return;
    }
    let mut r = Rect::default();
    unsafe {
        if GetWindowRect(hwnd, &mut r) == 0 { return; }
    }
    if r.w() < 300 || r.h() < 200 { return; }

    let geo = [r.left as f32, r.top as f32, r.w() as f32, r.h() as f32];
    let mut st = shared().lock().unwrap();
    let changed = match st.settings.window {
        Some(p) => (p[0] - geo[0]).abs() > 2.0 || (p[1] - geo[1]).abs() > 2.0
            || (p[2] - geo[2]).abs() > 2.0 || (p[3] - geo[3]).abs() > 2.0,
        None => true,
    };
    if !changed { return; }
    st.settings.window = Some(geo);

    let due = {
        let g = LAST_GEO_SAVE.get().unwrap();
        match g.lock() {
            Ok(mut t) => {
                if t.elapsed().as_millis() > 600 {
                    *t = Instant::now();
                    true
                } else { false }
            }
            Err(_) => false,
        }
    };
    if due {
        let dir = st.data_dir.clone();
        let _ = state::save_settings(&dir, &st.settings);
    }
}

fn save_geometry_now(hwnd: Hwnd) {
    let mut r = Rect::default();
    unsafe {
        if GetWindowRect(hwnd, &mut r) == 0 { return; }
    }
    if r.w() < 300 || r.h() < 200 { return; }
    let mut st = shared().lock().unwrap();
    st.settings.window = Some([r.left as f32, r.top as f32, r.w() as f32, r.h() as f32]);
    let dir = st.data_dir.clone();
    let _ = state::save_settings(&dir, &st.settings);
}

// ---------------------------------------------------------------- 主窗口过程

extern "system" fn main_wnd_proc(hwnd: Hwnd, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        WM_ERASEBKGND => return 1,

        WM_PAINT => {
            let mut ps = PaintStruct::default();
            unsafe {
                let hdc = BeginPaint(hwnd, &mut ps);
                let mut client = Rect::default();
                GetClientRect(hwnd, &mut client);
                let scale = shared().lock().unwrap().settings.ui_scale;
                let canvas = Canvas::begin(hdc, client.w(), client.h(), scale);
                ui::paint(&canvas, hwnd, shared());
                canvas.finish(hdc);
                EndPaint(hwnd, &ps);
            }
            return 0;
        }

        WM_ENTERSIZEMOVE => {
            // 拖动/缩放开始：暂停几何写盘，避免高频 GetWindowRect + 锁 + 磁盘 IO
            GEOMETRY_BUSY.store(1, Ordering::Relaxed);
            return 0;
        }

        WM_EXITSIZEMOVE => {
            // 松手时保存一次几何并恢复
            GEOMETRY_BUSY.store(0, Ordering::Relaxed);
            save_geometry_now(hwnd);
            unsafe { InvalidateRect(hwnd, std::ptr::null(), 1); }
            return 0;
        }

        WM_SIZE => {
            // 尺寸变化后重建圆角区域
            apply_round_region(hwnd);
            save_geometry_if_due(hwnd);
            unsafe { InvalidateRect(hwnd, std::ptr::null(), 1); }
            return 0;
        }

        WM_MOVE => {
            // 拖动期间只重绘（位图/字体已缓存，很轻），不写盘
            save_geometry_if_due(hwnd);
            unsafe { InvalidateRect(hwnd, std::ptr::null(), 1); }
            return 0;
        }

        WM_NCHITTEST => {
            // 交给系统处理标题栏拖动与八方向缩放 —— 完全同步、极快，不会"未响应"。
            let px = ((lp as u32) & 0xFFFF) as i32;
            let py = ((lp as u32) >> 16) as i32;
            let mut r = Rect::default();
            unsafe {
                if GetWindowRect(hwnd, &mut r) == 0 { return HTCLIENT; }
            }
            const EDGE: i32 = 7;
            let near_l = px - r.left <= EDGE;
            let near_r = r.right - px <= EDGE;
            let near_t = py - r.top <= EDGE;
            let near_b = r.bottom - py <= EDGE;
            let hit = match (near_l, near_r, near_t, near_b) {
                (true, _, true, _) => HTTOPLEFT,
                (_, true, _, true) => HTBOTTOMRIGHT,
                (_, true, true, _) => HTTOPRIGHT,
                (true, _, _, true) => HTBOTTOMLEFT,
                (true, _, _, _) => HTLEFT,
                (_, true, _, _) => HTRIGHT,
                (_, _, true, _) => HTTOP,
                (_, _, _, true) => HTBOTTOM,
                _ => {
                    // 标题栏：空白处可拖动；「隐藏到托盘」按钮必须返回 HTCLIENT，
                    // 否则系统把点击当成非客户区（NC）操作，按钮收不到 WM_LBUTTONDOWN。
                    let mut local = Point { x: px, y: py };
                    let mut cr = Rect::default();
                    unsafe {
                        ScreenToClient(hwnd, &mut local);
                        GetClientRect(hwnd, &mut cr);
                    }
                    let scale = ui_scale();
                    let lx = to_logical(local.x, scale);
                    let ly = to_logical(local.y, scale);
                    let logical_w = to_logical(cr.w(), scale);
                    if ly >= 0 && ly < ui::TITLEBAR_H
                        && !ui::is_titlebar_button(lx, ly, logical_w)
                    {
                        HTCAPTION
                    } else {
                        HTCLIENT
                    }
                }
            };
            return hit;
        }

        WM_GETMINMAXINFO => {
            unsafe {
                let mmi = &mut *(lp as *mut MinMaxInfo);
                let scale = ui_scale();
                mmi.min_track_size.x = (800.0 * scale).round() as i32;
                mmi.min_track_size.y = (MIN_WIN_H * scale).round() as i32;
            }
            return 0;
        }

        WM_LBUTTONDOWN => {
            let scale = ui_scale();
            let x = to_logical(((lp as u32) & 0xFFFF) as i32, scale);
            let y = to_logical(((lp as u32) >> 16) as i32, scale);
            ui::with_ui(|u| u.on_mouse_down(hwnd, x, y, shared()));
            return 0;
        }

        WM_LBUTTONUP => {
            let scale = ui_scale();
            let x = to_logical(((lp as u32) & 0xFFFF) as i32, scale);
            let y = to_logical(((lp as u32) >> 16) as i32, scale);
            // 先在 UI 借用内取动作，借用结束后再执行，避免 dispatch_action
            // → app 函数 → ui::with_ui 的 RefCell 重入 panic。
            let action = ui::with_ui_ret(|u| {
                u.on_mouse_up(hwnd, x, y, shared());
                u.take_action()
            });
            if let Some(kind) = action {
                ui::dispatch_external(kind, shared());
            }
            return 0;
        }

        WM_MOUSEMOVE => {
            let scale = ui_scale();
            let x = to_logical(((lp as u32) & 0xFFFF) as i32, scale);
            let y = to_logical(((lp as u32) >> 16) as i32, scale);
            ui::with_ui(|u| u.on_mouse_move(hwnd, x, y, shared()));
            return 0;
        }

        WM_MOUSEWHEEL => {
            let delta = ((wp as u32) >> 16) as i16 as i32;
            ui::with_ui(|u| u.on_wheel(hwnd, delta));
            return 0;
        }

        WM_SETCURSOR => {
            // 客户区内、鼠标位于左右栏分隔条（或正在拖动）时显示左右调节光标；
            // 其余情况交给 DefWindowProc 恢复类光标（箭头）。
            if (lp as u32 & 0xFFFF) as isize == HTCLIENT && ui::wants_size_cursor() {
                unsafe {
                    SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_SIZEWE as *const u16));
                }
                return 1;
            }
        }

        WM_MOUSELEAVE => {
            ui::with_ui(|u| u.on_mouse_leave());
            return 0;
        }

        WM_KEYDOWN => {
            // VK_ESCAPE = 0x1B：取消学习 / 取消编辑焦点
            if wp == 0x1B {
                ui::with_ui(|u| u.on_escape(shared()));
            }
            return 0;
        }

        WM_CLOSE => {
            // 无原生标题栏，但系统消息仍可能到达（如 Alt+F4）：
            // 按"关闭到托盘"设置决定
            let to_tray = shared().lock().unwrap().settings.close_to_tray;
            if to_tray { hide_window(); } else { quit_app(); }
            return 0;
        }

        WM_DESTROY => {
            // 主窗口被销毁：不 PostQuitMessage（进程留在托盘）
            return 0;
        }

        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// 供托盘/单实例使用：注册并显示（内部消息入口）
pub fn handle_show_message() {
    show_window();
}
pub fn handle_hide_message() {
    hide_window();
}
pub fn handle_repaint_message() {
    if let Some(h) = main_hwnd() {
        unsafe {
            if IsWindow(h) != 0 {
                InvalidateRect(h, std::ptr::null(), 1);
            }
        }
    }
}

/// 设置 DPI 感知，避免坐标/字体在高 DPI 下错位。
pub fn set_dpi_awareness() {
    type SetProcessDpiAwarenessContextFn = unsafe extern "system" fn(isize) -> i32;
    unsafe {
        if let Some(f) = get_proc::<SetProcessDpiAwarenessContextFn>("user32.dll", "SetProcessDpiAwarenessContext") {
            // DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 = -4
            f(-4);
            return;
        }
        // 回退到旧 API
        type SetProcessDPIAwareFn = unsafe extern "system" fn() -> i32;
        if let Some(f) = get_proc::<SetProcessDPIAwareFn>("user32.dll", "SetProcessDPIAware") {
            f();
        }
    }
}

fn get_proc<T>(dll: &str, name: &str) -> Option<T> {
    use std::ffi::CString;
    unsafe {
        let dll = CString::new(dll).ok()?;
        let name = CString::new(name).ok()?;
        let module = LoadLibraryA(dll.as_ptr());
        if module.is_null() { return None; }
        let addr = GetProcAddress(module, name.as_ptr());
        if addr.is_null() { return None; }
        Some(std::mem::transmute_copy::<*mut c_void, T>(&addr))
    }
}
