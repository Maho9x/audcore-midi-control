//! 任务栏托盘：常驻隐藏窗口 + Shell_NotifyIcon，处理图标点击、右键菜单、控制消息。
//! 与主窗口同处一个消息循环；主窗口销毁后本窗口仍在，故所有控制消息都不会丢。

use crate::app;
use crate::win32::*;
use std::sync::OnceLock;

pub const TRAY_CLASS: &str = "AudcoreMidiTrayWnd";

static CREATED_MSG: OnceLock<u32> = OnceLock::new();

/// exe 内嵌图标资源（ID 1），取不到退回系统默认图标。
pub fn app_icon() -> Hicon {
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let icon = LoadIconW(instance, 1 as *const u16);
        if icon.is_null() {
            LoadIconW(std::ptr::null_mut(), IDI_APPLICATION as *const u16)
        } else {
            icon
        }
    }
}

fn created_msg() -> u32 {
    *CREATED_MSG.get_or_init(|| {
        let name = wide("TaskbarCreated");
        unsafe { RegisterWindowMessageW(name.as_ptr()) }
    })
}

fn add_icon(hwnd: Hwnd) {
    unsafe {
        let mut data = Box::new(NotifyIconDataW {
            cb_size: std::mem::size_of::<NotifyIconDataW>() as u32,
            hwnd,
            uid: 1,
            flags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            callback_message: TRAY_CB,
            hicon: app_icon(),
            tip: [0; 128],
            state: 0,
            state_mask: 0,
            info: [0; 256],
            timeout_or_version: 0,
            info_title: [0; 64],
            info_flags: 0,
            guid_item: [0; 16],
            balloon_icon: std::ptr::null_mut(),
        });
        let tip = wide("声核 MIDI 控制 —— 双击打开窗口");
        let n = tip.len().min(data.tip.len());
        data.tip[..n].copy_from_slice(&tip[..n]);
        Shell_NotifyIconW(NIM_ADD, &mut *data);
        let _ = Box::into_raw(data); // 图标存活期间保持数据（故意泄漏，进程退出时回收）
    }
}

extern "system" fn tray_wnd_proc(hwnd: Hwnd, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe {
        match msg {
            TRAY_CB => {
                match lp as usize {
                    // 只响应左键按下/抬起/双击；绝不能把 WM_MOUSEMOVE(0x0200) 当恢复 ——
                    // 否则右键菜单关闭后鼠标仍在托盘图标上移动，窗口会立刻又弹出来。
                    0x0201 | 0x0202 | 0x0203 => app::handle_show_message(),
                    0x0205 => show_menu(hwnd),                                       // 右键菜单
                    _ => {}
                }
                return 0;
            }
            MSG_SHOW => { app::handle_show_message(); return 0; }
            MSG_HIDE => { app::handle_hide_message(); return 0; }
            WM_REPAINT => { app::handle_repaint_message(); return 0; }
            MSG_QUIT => { PostQuitMessage(0); return 0; }
            m if m == created_msg() && created_msg() != 0 => { add_icon(hwnd); return 0; }
            WM_TIMER => { return 0; }
            WM_CLOSE => { ShowWindow(hwnd, SW_HIDE); return 0; }
            WM_DESTROY => { Shell_NotifyIconW(NIM_DELETE, std::ptr::null_mut()); return 0; }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

unsafe fn show_menu(hwnd: Hwnd) {
    let menu = CreatePopupMenu();
    if menu.is_null() { return; }
    let items = [(1usize, "显示窗口"), (2usize, "隐藏到托盘"), (3usize, "退出")];
    for (id, text) in items {
        let w = wide(text);
        AppendMenuW(menu, MF_STRING, id, w.as_ptr());
    }
    let mut pt = Point::default();
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_RETURNCMD, pt.x, pt.y, 0, hwnd, std::ptr::null());
    DestroyMenu(menu);
    match cmd {
        1 => app::handle_show_message(),
        2 => app::handle_hide_message(),
        3 => app::quit_app(),
        _ => {}
    }
}

/// 注册托盘窗口类并创建常驻隐藏窗口 + 图标。
pub fn register_and_create() -> Option<Hwnd> {
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class_name = wide(TRAY_CLASS);
        let cls = WndClassW {
            style: 0,
            wnd_proc: tray_wnd_proc as *const () as usize,
            cls_extra: 0,
            wnd_extra: 0,
            instance,
            icon: app_icon(),
            cursor: std::ptr::null_mut(),
            background: std::ptr::null_mut(),
            menu_name: std::ptr::null(),
            class_name: class_name.as_ptr(),
        };
        RegisterClassW(&cls);

        let name = wide("");
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class_name.as_ptr(),
            name.as_ptr(),
            WS_POPUP,
            0, 0, 0, 0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null_mut(),
        );
        if hwnd.is_null() { return None; }
        app::set_tray_hwnd(hwnd);
        add_icon(hwnd);
        // 不需要定时器：控制消息靠 PostMessage 唤醒，空闲完全睡眠。
        Some(hwnd)
    }
}

/// 已有实例在运行时（第二实例调用）：找到托盘窗口请它显示主窗口。
pub fn show_existing() {
    let class = wide(TRAY_CLASS);
    unsafe {
        let h = FindWindowW(class.as_ptr(), std::ptr::null());
        if !h.is_null() {
            PostMessageW(h, MSG_SHOW, 0, 0);
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }
}
