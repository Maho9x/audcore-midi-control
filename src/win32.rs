//! 纯 Win32 FFI 基础层：窗口、消息、GDI、托盘、控件所需的类型与函数集中声明。
//! 不用任何 GUI crate —— 窗口生命周期完全由我们自己掌控。

// Win32 的命名习惯就是 PascalCase / 全大写常量，这里按原样声明。
#![allow(non_snake_case)]

use std::ffi::c_void;

pub type Hwnd = *mut c_void;
pub type Hdc = *mut c_void;
pub type Hbrush = *mut c_void;
pub type Hpen = *mut c_void;
pub type Hfont = *mut c_void;
pub type Hbitmap = *mut c_void;
pub type Hicon = *mut c_void;
pub type Hcursor = *mut c_void;
pub type Hinstance = *mut c_void;
pub type Hmenu = *mut c_void;
pub type Hrgn = *mut c_void;

pub fn wide(s: &str) -> Vec<u16> {
    let mut v: Vec<u16> = s.encode_utf16().collect();
    v.push(0);
    v
}

// ---------------------------------------------------------------- 结构

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn w(&self) -> i32 {
        self.right - self.left
    }
    pub fn h(&self) -> i32 {
        self.bottom - self.top
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

#[repr(C)]
pub struct WndClassW {
    pub style: u32,
    pub wnd_proc: usize,
    pub cls_extra: i32,
    pub wnd_extra: i32,
    pub instance: Hinstance,
    pub icon: Hicon,
    pub cursor: Hcursor,
    pub background: Hbrush,
    pub menu_name: *const u16,
    pub class_name: *const u16,
}

#[repr(C)]
#[derive(Default)]
pub struct MsgW {
    pub hwnd: Hwnd,
    pub message: u32,
    pub wparam: usize,
    pub lparam: isize,
    pub time: u32,
    pub pt: Point,
}

#[repr(C)]
#[derive(Default)]
pub struct PaintStruct {
    pub hdc: Hdc,
    pub erase: i32,
    pub rc_paint: Rect,
    pub restore: i32,
    pub inc_update: i32,
    pub reserved: [u8; 32],
}

#[repr(C)]
pub struct NotifyIconDataW {
    pub cb_size: u32,
    pub hwnd: Hwnd,
    pub uid: u32,
    pub flags: u32,
    pub callback_message: u32,
    pub hicon: Hicon,
    pub tip: [u16; 128],
    pub state: u32,
    pub state_mask: u32,
    pub info: [u16; 256],
    pub timeout_or_version: u32,
    pub info_title: [u16; 64],
    pub info_flags: u32,
    pub guid_item: [u8; 16],
    pub balloon_icon: Hicon,
}

// ---------------------------------------------------------------- 常量

pub const WM_DESTROY: u32 = 0x0002;
pub const WM_CLOSE: u32 = 0x0010;
pub const WM_PAINT: u32 = 0x000F;
pub const WM_ERASEBKGND: u32 = 0x0014;
pub const WM_SIZE: u32 = 0x0005;
pub const WM_MOVE: u32 = 0x0003;
pub const WM_TIMER: u32 = 0x0113;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_MOUSEWHEEL: u32 = 0x020A;
pub const WM_ENTERSIZEMOVE: u32 = 0x0231;
pub const WM_EXITSIZEMOVE: u32 = 0x0232;
pub const WM_MOUSELEAVE: u32 = 0x02A3;
pub const WM_SETCURSOR: u32 = 0x0020;
pub const WM_GETMINMAXINFO: u32 = 0x0024;
pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_APP: u32 = 0x8000;
/// 后台线程/托盘请求刷新界面
pub const WM_REPAINT: u32 = WM_APP + 1;
/// 托盘回调
pub const TRAY_CB: u32 = WM_APP + 2;
/// 单实例第二实例请求显示
pub const MSG_SHOW: u32 = WM_APP + 3;
/// 托盘请求隐藏窗口
pub const MSG_HIDE: u32 = WM_APP + 4;
/// 托盘请求退出
pub const MSG_QUIT: u32 = WM_APP + 5;

pub const NIM_ADD: u32 = 0;
pub const NIM_DELETE: u32 = 2;
pub const NIF_MESSAGE: u32 = 0x01;
pub const NIF_ICON: u32 = 0x02;
pub const NIF_TIP: u32 = 0x04;

pub const MF_STRING: u32 = 0x0;
pub const TPM_RIGHTBUTTON: u32 = 0x0002;
pub const TPM_RETURNCMD: u32 = 0x0100;

pub const SW_HIDE: i32 = 0;
pub const SW_SHOW: i32 = 5;
pub const SW_RESTORE: i32 = 9;

pub const WS_POPUP: u32 = 0x8000_0000;
pub const WS_VISIBLE: u32 = 0x1000_0000;
pub const WS_CLIPCHILDREN: u32 = 0x0200_0000;
pub const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
pub const WS_EX_APPWINDOW: u32 = 0x0004_0000;

pub const IDI_APPLICATION: usize = 32512;
pub const IDC_ARROW: usize = 32512;
pub const IDC_SIZEWE: usize = 32644;   // 左右双向箭头（拖动分栏时用）

// GDI
pub const SRCCOPY: u32 = 0x00CC0020;
pub const TRANSPARENT: i32 = 1;
pub const DC_PEN: i32 = 19;
pub const HOLLOW_BRUSH: i32 = 5;
pub const FW_NORMAL: i32 = 400;
pub const FW_BOLD: i32 = 700;
pub const DEFAULT_CHARSET: u32 = 1;
pub const CLEARTYPE_QUALITY: u32 = 5;
pub const OUT_TT_PRECIS: u32 = 4;
pub const CLIP_DEFAULT_PRECIS: u32 = 0;
pub const DEFAULT_PITCH: u32 = 0;
pub const FF_DONTCARE: u32 = 0;
pub const DT_LEFT: u32 = 0x0000_0000;
pub const DT_CENTER: u32 = 0x0000_0001;
pub const DT_RIGHT: u32 = 0x0000_0002;
pub const DT_VCENTER: u32 = 0x0000_0004;
pub const DT_SINGLELINE: u32 = 0x0000_0020;
pub const DT_ELLIPSIS: u32 = 0x0000_8000;
pub const DT_NOPREFIX: u32 = 0x0000_0800;

// 命中测试（WM_NCHITTEST 返回值）
pub const HTCLIENT: isize = 1;
pub const HTCAPTION: isize = 2;
pub const HTLEFT: isize = 10;
pub const HTRIGHT: isize = 11;
pub const HTTOP: isize = 12;
pub const HTTOPLEFT: isize = 13;
pub const HTTOPRIGHT: isize = 14;
pub const HTBOTTOM: isize = 15;
pub const HTBOTTOMLEFT: isize = 16;
pub const HTBOTTOMRIGHT: isize = 17;

// WM_NCHITTEST / WM_GETMINMAXINFO
pub const WM_NCHITTEST: u32 = 0x0084;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MinMaxInfo {
    pub reserved: Point,
    pub max_size: Point,
    pub max_position: Point,
    pub min_track_size: Point,
    pub max_track_size: Point,
}

// ---------------------------------------------------------------- user32

#[link(name = "user32")]
extern "system" {
    pub fn RegisterClassW(class: *const WndClassW) -> u16;
    pub fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: Hwnd,
        menu: Hmenu,
        instance: Hinstance,
        param: *mut c_void,
    ) -> Hwnd;
    pub fn DestroyWindow(hwnd: Hwnd) -> i32;
    pub fn DefWindowProcW(hwnd: Hwnd, msg: u32, wp: usize, lp: isize) -> isize;
    pub fn GetMessageW(msg: *mut MsgW, hwnd: Hwnd, min: u32, max: u32) -> i32;
    pub fn TranslateMessage(msg: *const MsgW) -> i32;
    pub fn DispatchMessageW(msg: *const MsgW) -> isize;
    pub fn PostQuitMessage(code: i32);
    pub fn PostMessageW(hwnd: Hwnd, msg: u32, wp: usize, lp: isize) -> i32;
    pub fn ShowWindow(hwnd: Hwnd, cmd: i32) -> i32;
    pub fn SetForegroundWindow(hwnd: Hwnd) -> i32;
    pub fn IsWindow(hwnd: Hwnd) -> i32;
    pub fn GetWindowRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
    pub fn GetClientRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
    pub fn GetCursorPos(p: *mut Point) -> i32;
    pub fn ScreenToClient(hwnd: Hwnd, p: *mut Point) -> i32;
    pub fn SetWindowPos(hwnd: Hwnd, after: Hwnd, x: i32, y: i32, w: i32, h: i32, flags: u32) -> i32;
    pub fn SetCapture(hwnd: Hwnd) -> Hwnd;
    pub fn ReleaseCapture() -> i32;
    pub fn LoadIconW(instance: Hinstance, name: *const u16) -> Hicon;
    pub fn LoadCursorW(instance: Hinstance, name: *const u16) -> Hcursor;
    pub fn SetCursor(cursor: Hcursor) -> Hcursor;
    pub fn CreatePopupMenu() -> Hmenu;
    pub fn AppendMenuW(menu: Hmenu, flags: u32, id: usize, text: *const u16) -> i32;
    pub fn TrackPopupMenu(
        menu: Hmenu,
        flags: u32,
        x: i32,
        y: i32,
        reserved: i32,
        hwnd: Hwnd,
        rect: *const Rect,
    ) -> i32;
    pub fn DestroyMenu(menu: Hmenu) -> i32;
    pub fn RegisterWindowMessageW(name: *const u16) -> u32;
    pub fn FindWindowW(class_name: *const u16, window_name: *const u16) -> Hwnd;
    pub fn InvalidateRect(hwnd: Hwnd, rect: *const Rect, erase: i32) -> i32;
    pub fn BeginPaint(hwnd: Hwnd, ps: *mut PaintStruct) -> Hdc;
    pub fn EndPaint(hwnd: Hwnd, ps: *const PaintStruct) -> i32;
    pub fn DrawTextW(
        dc: Hdc,
        text: *const u16,
        count: i32,
        rect: *mut Rect,
        flags: u32,
    ) -> i32;
    pub fn GetModuleHandleW(name: *const u16) -> Hinstance;
    /// 窗口区域：给无边框窗口做圆角。系统接管 hrgn 所有权，调用后不可 DeleteObject。
    pub fn CreateRoundRectRgn(x1: i32, y1: i32, x2: i32, y2: i32, w: i32, h: i32) -> Hrgn;
    pub fn SetWindowRgn(hwnd: Hwnd, hrgn: Hrgn, redraw: i32) -> i32;
}

#[repr(C)]
pub struct TrackMouseEvent {
    pub cb_size: u32,
    pub flags: u32,
    pub hwnd_track: Hwnd,
    pub hwnd_window: Hwnd,
    pub dw_time_out: u32,
}

pub const TME_LEAVE: u32 = 0x0000_0002;

// ---------------------------------------------------------------- shell32

#[link(name = "shell32")]
extern "system" {
    pub fn Shell_NotifyIconW(message: u32, data: *mut NotifyIconDataW) -> i32;
}

// ---------------------------------------------------------------- gdi32

#[link(name = "gdi32")]
extern "system" {
    pub fn CreateCompatibleDC(dc: Hdc) -> Hdc;
    pub fn CreateCompatibleBitmap(dc: Hdc, w: i32, h: i32) -> Hbitmap;
    /// 保存/恢复 DC 状态 + 矩形裁剪（用于滚动区遮罩）
    pub fn SaveDC(dc: Hdc) -> i32;
    pub fn RestoreDC(dc: Hdc, saved: i32) -> i32;
    pub fn IntersectClipRect(dc: Hdc, left: i32, top: i32, right: i32, bottom: i32) -> i32;
    pub fn SelectObject(dc: Hdc, obj: *mut c_void) -> *mut c_void;
    pub fn DeleteObject(obj: *mut c_void) -> i32;
    pub fn BitBlt(dst: Hdc, x: i32, y: i32, w: i32, h: i32, src: Hdc, sx: i32, sy: i32, op: u32) -> i32;
    pub fn FillRect(dc: Hdc, rect: *const Rect, brush: Hbrush) -> i32;
    pub fn Rectangle(dc: Hdc, left: i32, top: i32, right: i32, bottom: i32) -> i32;
    pub fn RoundRect(dc: Hdc, left: i32, top: i32, right: i32, bottom: i32, w: i32, h: i32) -> i32;
    pub fn Ellipse(dc: Hdc, left: i32, top: i32, right: i32, bottom: i32) -> i32;
    pub fn CreateSolidBrush(color: u32) -> Hbrush;
    pub fn CreatePen(style: i32, width: i32, color: u32) -> Hpen;
    pub fn SetTextColor(dc: Hdc, color: u32) -> u32;
    pub fn SetBkMode(dc: Hdc, mode: i32) -> i32;
    pub fn GetTextExtentPoint32W(dc: Hdc, text: *const u16, count: i32, size: *mut Point) -> i32;
    pub fn MoveToEx(dc: Hdc, x: i32, y: i32, old: *mut Point) -> i32;
    pub fn LineTo(dc: Hdc, x: i32, y: i32) -> i32;
    pub fn SetDCPenColor(dc: Hdc, color: u32) -> u32;
    pub fn GetStockObject(index: i32) -> *mut c_void;
    pub fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strike_out: u32,
        char_set: u32,
        out_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch_and_family: u32,
        face_name: *const u16,
    ) -> Hfont;
}

// ---------------------------------------------------------------- kernel32

#[link(name = "kernel32")]
extern "system" {
    pub fn LoadLibraryA(name: *const i8) -> Hinstance;
    pub fn GetProcAddress(module: Hinstance, name: *const i8) -> *mut c_void;
}

#[inline]
pub fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | ((g as u32) << 8) | ((b as u32) << 16)
}
