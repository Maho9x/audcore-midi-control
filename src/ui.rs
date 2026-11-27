//! 界面：纯 GDI 绘制 + 命中测试交互。
//! 布局：标题栏 / 状态栏（含 MIDI 设备下拉）/ 左侧通道推子 / 右侧绑定面板 / 设置面板。

use crate::api::Cmd;
use crate::app;
use crate::paint::{button, checkbox, close_button, Canvas, FontKind};
use crate::state::*;
use crate::win32::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

pub const TITLEBAR_H: i32 = 44;
const STATUS_H: i32 = 58;          // 状态栏高度（两行内容：主状态 + 提示）
const STATUS_H_SINGLE: i32 = 36;   // 只有一行状态时的状态栏高度
const PANEL_W_MIN: i32 = 320;      // 右侧栏最小宽度（保证绑定按钮不溢出）
const PANEL_LEFT_MIN: i32 = 420;   // 左侧通道区至少保留的宽度
// 通道条：卡片宽 72px，内部按用户指定的固定像素锚点排布（逻辑像素）：
//   推子轨道中心距卡片左 20px；dB 数字 / db / 绑定标签与值 / 静音按钮
//   统一右对齐、右缘距卡片右 8px，左缘由把手右缘限定（不越过音量条）。
// 纵向自底向上锚定：通道名贴底、音量条底边距名称 6px、M 按钮下沿距音量条
// 底部 6px；顶部信息行高固定（字号下限 14px），行间距随窗口高度无级压缩。
const CARD_W: i32 = 72;            // 卡片实际宽度
const STRIP_W: i32 = CARD_W + 6;   // 通道条占位宽度（含卡片间 6px 间隙）
const FADER_X: i32 = 20;           // 推子轨道中心距卡片左边缘
const FADER_W: i32 = 4;            // 音量条中心细线宽度
const HANDLE_W: i32 = 16;          // 推子把手长（宽）16px
const HANDLE_H: i32 = 24;          // 推子把手高 24px
const RIGHT_PAD: i32 = 8;          // 右对齐元素距卡片右边缘
const PANEL_ROW_H: i32 = 74;       // 控制器绑定区每行高度（滚动偏移连续，仅行距用它）

/// 标题栏右上角「关闭」按钮（✕）的客户区矩形。绘制与命中测试共用。
pub fn close_button_rect(client_w: i32) -> Rect {
    Rect { left: client_w - 46, top: 8, right: client_w - 10, bottom: TITLEBAR_H - 8 }
}
/// 标题栏右上角「收起/展开侧栏」按钮矩形（位于 ✕ 左侧）。
pub fn panel_toggle_rect(client_w: i32) -> Rect {
    Rect { left: client_w - 84, top: 8, right: client_w - 52, bottom: TITLEBAR_H - 8 }
}
/// 判断客户区坐标是否落在关闭按钮上（供 WM_NCHITTEST 决定是否让系统处理拖动）。
pub fn is_titlebar_button(x: i32, y: i32, client_w: i32) -> bool {
    close_button_rect(client_w).contains(x, y) || panel_toggle_rect(client_w).contains(x, y)
}
/// 鼠标是否停在左右栏分隔条上（含拖动中），供窗口过程切换为左右调节光标。
pub fn wants_size_cursor() -> bool {
    UI.with(|u| {
        let st = u.borrow();
        st.drag_side.is_some() || st.hover == Some(HitKind::SideSplitDrag)
    })
}

// ---------------------------------------------------------------- 配色
const C_BG: u32 = 0x1c1e24;          // rgb(28,30,36)
const C_TITLE: u32 = 0x22242a;       // rgb(34,36,42)  bgr
const C_PANEL: u32 = 0x24262d;
const C_GROUP: u32 = 0x2a2d36;
const C_TEXT: u32 = 0xdcdfe4;        // rgb(220,223,228)
const WEAK: u32 = 0x8b909c;          // rgb(139,144,156)
const GREEN: u32 = 0x78c846;         // rgb(70,200,120)
const AMBER: u32 = 0x3cb4e6;         // rgb(230,180,60)
const RED: u32 = 0x5050c8;           // rgb(200,80,80)

// ---------------------------------------------------------------- 命中区域

/// MIDI 设备下拉菜单所属的设备类别
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DevKind {
    Input,
    Output,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HitKind {
    CloseWindow,      // 右上角 ✕：按「关闭时最小化到托盘」设置决定隐藏或退出
    TogglePanel,      // 右上角「收起/展开侧栏」
    SettingsToggle,
    Refresh,
    Reconnect,
    Fader(usize),
    Mute(usize),
    Learn(usize, u8),     // 0 = gain, 1 = mute
    Unbind(usize, u8),
    MuteMode(usize, bool), // bool = press mode
    Rescan,
    Disconnect,
    DevToggle(DevKind),    // 顶栏「输入 / 输出」设备下拉按钮
    DevItem(DevKind, usize), // 下拉菜单里的设备项
    CloseDevMenu,          // 菜单打开时点击菜单外区域：关闭菜单
    PanelThumbDrag,     // 拖动右侧控制器绑定区滚动条滑块
    PanelTrack,         // 点击控制器绑定区滚动条轨道翻页
    SettingsThumbDrag,  // 拖动设置面板滚动条滑块
    SettingsTrack,      // 点击设置面板滚动条轨道翻页
    SideSplitDrag,      // 拖动左右栏之间的垂直分隔条
    HScrollThumbDrag,   // 拖动底部横向滚动条滑块
    HScrollTrack,       // 点击底部横向滚动条轨道翻页
    Scale100,
    Scale125,
    Scale150,
    Scale200,
    CheckFader0db,
    CheckCloseToTray,
    CheckAutostart,
    CheckAutostartMin,
    CheckUnload,
    ClearToken,
    CloseSettings,
}

#[derive(Clone, Copy)]
struct HitRegion {
    rect: Rect,
    kind: HitKind,
}

// 一次 paint 期间收集的可点击区域（逻辑坐标，相对客户区）
thread_local! {
    static REGIONS: RefCell<Vec<HitRegion>> = RefCell::new(Vec::new());
    static UI: RefCell<UiState> = RefCell::new(UiState::new());
}

pub fn with_ui<F: FnOnce(&mut UiState)>(f: F) {
    UI.with(|u| f(&mut u.borrow_mut()));
}
/// 带返回值的 UI 访问（用于在闭包内取出待执行动作，闭包结束后再 dispatch）
pub fn with_ui_ret<R, F: FnOnce(&mut UiState) -> R>(f: F) -> R {
    UI.with(|u| f(&mut u.borrow_mut()))
}
/// 在 UI 借用之外执行动作。CloseWindow / Scale* 等会走到 app::* 或保存设置，
/// 后者可能再借 UI，因此这里保证当前没有任何 UI 借用存活。
pub fn dispatch_external(kind: HitKind, shared: &Shared) {
    match kind {
        HitKind::CloseWindow => {
            let to_tray = shared.lock().unwrap().settings.close_to_tray;
            if to_tray { app::hide_window(); } else { app::quit_app(); }
        }
        other => with_ui(|u| u.dispatch_action(other, shared)),
    }
}

// ---------------------------------------------------------------- 交互状态

pub struct UiState {
    pub show_settings: bool,
    hover: Option<HitKind>,
    pressed: Option<HitKind>,
    drag_fader: Option<usize>,
    scroll_x: i32,
    panel_scroll: i32,        // 右侧「控制器绑定」区滚动偏移（逻辑像素）
    settings_scroll: i32,     // 设置面板内容滚动偏移（逻辑像素）
    drag_thumb: Option<i32>,  // 拖动滚动条滑块：(鼠标y - 滑块顶)
    drag_sthumb: Option<i32>, // 拖动设置面板滚动条滑块：(鼠标y - 滑块顶)
    drag_side: Option<i32>,   // 拖动左右分隔条：(鼠标x - 分隔条x)
    drag_hscroll: Option<i32>,// 拖动横向滚动条滑块：(鼠标x - 滑块左)
    /// 顶栏 MIDI 设备下拉菜单：当前展开的设备类别（None = 收起）
    dev_menu: Option<DevKind>,
    menu_scroll: i32,         // 下拉菜单滚动偏移（设备过多时）
    /// 鼠标抬起时记录的动作，由窗口过程在 UI 借用之外执行
    /// （避免 dispatch_action 调 app 函数 → ui::with_ui 造成 RefCell 重入 panic）。
    pending_action: Option<HitKind>,
}

impl UiState {
    fn new() -> UiState {
        UiState {
            show_settings: false,
            hover: None,
            pressed: None,
            drag_fader: None,
            scroll_x: 0,
            panel_scroll: 0,
            settings_scroll: 0,
            drag_thumb: None,
            drag_sthumb: None,
            drag_side: None,
            drag_hscroll: None,
            dev_menu: None,
            menu_scroll: 0,
            pending_action: None,
        }
    }

    /// 取出并清空待执行动作（调用方在 with_ui 闭包外执行）
    pub fn take_action(&mut self) -> Option<HitKind> {
        self.pending_action.take()
    }

    pub fn on_hidden(&mut self) {
        self.pressed = None;
        self.drag_fader = None;
        self.drag_thumb = None;
        self.drag_sthumb = None;
        self.drag_side = None;
        self.drag_hscroll = None;
        self.dev_menu = None;
        self.hover = None;
        MENU_OPEN.with(|o| o.set(false));
    }
    pub fn on_shown(&mut self) {
        self.pressed = None;
        self.drag_fader = None;
        self.drag_thumb = None;
        self.drag_sthumb = None;
        self.drag_side = None;
        self.drag_hscroll = None;
        self.dev_menu = None;
        MENU_OPEN.with(|o| o.set(false));
    }
    pub fn on_mouse_leave(&mut self) {
        self.hover = None;
        self.pressed = None;
        TRACKED.store(false, Ordering::Relaxed);
    }

    /// 鼠标滚轮：展开下拉菜单时滚动菜单，否则滚动右侧控制器绑定区。
    /// delta 为 120 的整数倍（向上为正）。
    pub fn on_wheel(&mut self, hwnd: Hwnd, delta: i32) {
        if self.dev_menu.is_some() {
            if let Some((_, list_h, content_h)) = menu_geo() {
                let max = (content_h - list_h).max(0);
                let step = 56 * (delta / 120).abs().max(1);
                self.menu_scroll = (self.menu_scroll - if delta > 0 { step } else { -step })
                    .clamp(0, max);
                unsafe { InvalidateRect(hwnd, std::ptr::null(), 1); }
                return;
            }
        }
        // 设置面板打开时，滚轮优先滚动设置内容（内容比可视区高）
        if self.show_settings {
            if let Some((_, view_h, content_h)) = settings_geo() {
                let max = (content_h - view_h).max(0);
                let step = 48 * (delta / 120).abs().max(1);
                self.settings_scroll = (self.settings_scroll - if delta > 0 { step } else { -step })
                    .clamp(0, max);
                unsafe { InvalidateRect(hwnd, std::ptr::null(), 1); }
                return;
            }
        }
        let steps = (delta / 120).abs().max(1);
        let rows = if delta > 0 { -steps } else { steps };
        self.scroll_by(rows);
        unsafe { InvalidateRect(hwnd, std::ptr::null(), 1); }
    }

    pub fn on_mouse_move(&mut self, hwnd: Hwnd, x: i32, y: i32, shared: &Shared) {
        if let Some(idx) = self.drag_fader {
            self.update_fader(hwnd, idx, y, shared);
            return;
        }
        if let Some(grab) = self.drag_sthumb {
            // 设置面板滑块拖动：按鼠标 y 反推内容偏移
            if let Some((view_top, view_h, content_h)) = settings_geo() {
                let (track_top, track_h) = settings_track(view_top, view_h);
                let th = thumb_height(track_h, content_h);
                let max_scroll = (content_h - view_h).max(0);
                let ratio = if track_h > th {
                    (y - grab - track_top) as f32 / (track_h - th) as f32
                } else { 0.0 };
                self.settings_scroll = (ratio * max_scroll as f32).round().clamp(0.0, max_scroll as f32) as i32;
            }
            unsafe { InvalidateRect(hwnd, std::ptr::null(), 1); }
            return;
        }
        if let Some(grab) = self.drag_thumb {
            // 滑块拖动：根据鼠标 y 反推滚动偏移
            if let Some((list_top, list_h, content_h)) = panel_scroll_geo() {
                let (track_top, track_h) = panel_track(list_top, list_h);
                let thumb_h = thumb_height(track_h, content_h);
                let max_scroll = (content_h - list_h).max(0);
                let new_top = y - grab;
                let ratio = if track_h > thumb_h {
                    (new_top - track_top) as f32 / (track_h - thumb_h) as f32
                } else { 0.0 };
                // 无级滚动：不再吸附到整行，滑块与隔断都能连续跟随
                self.panel_scroll = (ratio * max_scroll as f32).round().max(0.0).min(max_scroll as f32) as i32;
            }
            unsafe { InvalidateRect(hwnd, std::ptr::null(), 1); }
            return;
        }
        if let Some(grab) = self.drag_side {
            if let Some((_, _, panel_x, panel_w)) = panel_body_geo() {
                let win_w = panel_x + panel_w;
                let max_x = (win_w - PANEL_W_MIN).max(PANEL_LEFT_MIN);
                let new_x = (x - grab).clamp(PANEL_LEFT_MIN, max_x);
                shared.lock().unwrap().settings.panel_width = win_w - new_x;
            }
            unsafe { InvalidateRect(hwnd, std::ptr::null(), 1); }
            return;
        }
        if let Some(grab) = self.drag_hscroll {
            if let Some((track_left, track_w, thumb_w, max_scroll)) = hscroll_geo() {
                let travel = (track_w - thumb_w).max(1);
                let ratio = (x - grab - track_left) as f32 / travel as f32;
                self.scroll_x = (ratio * max_scroll as f32).round().max(0.0).min(max_scroll as f32) as i32;
            }
            unsafe { InvalidateRect(hwnd, std::ptr::null(), 1); }
            return;
        }
        let hit = hit_test(x, y);
        if hit != self.hover {
            self.hover = hit;
            unsafe { InvalidateRect(hwnd, std::ptr::null(), 1); }
        }
        // 鼠标移入时用 TrackMouseEvent 请求 WM_MOUSELEAVE
        if hit.is_some() {
            track_leave(hwnd);
        }
    }

    pub fn on_mouse_down(&mut self, hwnd: Hwnd, x: i32, y: i32, shared: &Shared) {
        let hit = hit_test(x, y);
        self.pressed = hit;
        unsafe { SetCapture(hwnd); }
        match hit {
            Some(HitKind::Fader(idx)) => {
                self.drag_fader = Some(idx);
                self.update_fader(hwnd, idx, y, shared);
            }
            Some(HitKind::PanelThumbDrag) => {
                if let Some((track_top, _, _)) = panel_scroll_geo() {
                    let thumb_top = self.panel_scroll_to_thumb_top();
                    self.drag_thumb = Some(y - thumb_top.max(track_top));
                }
            }
            Some(HitKind::PanelTrack) => {
                // 点滑块上下的空白：按整行翻页（与滚轮一致的无级滚动不适用）
                if let Some((list_top, list_h, content_h)) = panel_scroll_geo() {
                    let (_, track_h) = panel_track(list_top, list_h);
                    let th = thumb_height(track_h, content_h);
                    let thumb_top = self.panel_scroll_to_thumb_top();
                    let page_rows = ((list_h - 24) / PANEL_ROW_H).max(1);
                    if y < thumb_top {
                        self.scroll_by(-page_rows);
                    } else if y > thumb_top + th {
                        self.scroll_by(page_rows);
                    }
                    unsafe { InvalidateRect(hwnd, std::ptr::null(), 1); }
                }
            }
            Some(HitKind::SettingsThumbDrag) => {
                if let Some((view_top, view_h, content_h)) = settings_geo() {
                    let (track_top, track_h) = settings_track(view_top, view_h);
                    let th = thumb_height(track_h, content_h);
                    let max_scroll = (content_h - view_h).max(0);
                    let thumb_top = track_top + if max_scroll > 0 {
                        (self.settings_scroll as f32 / max_scroll as f32 * (track_h - th) as f32).round() as i32
                    } else { 0 };
                    self.drag_sthumb = Some(y - thumb_top.max(track_top));
                }
            }
            Some(HitKind::SettingsTrack) => {
                if let Some((view_top, view_h, content_h)) = settings_geo() {
                    let (track_top, track_h) = settings_track(view_top, view_h);
                    let th = thumb_height(track_h, content_h);
                    let max_scroll = (content_h - view_h).max(0);
                    let thumb_top = track_top + if max_scroll > 0 {
                        (self.settings_scroll as f32 / max_scroll as f32 * (track_h - th) as f32).round() as i32
                    } else { 0 };
                    let page = (view_h - 24).max(24);
                    if y < thumb_top {
                        self.settings_scroll = (self.settings_scroll - page).max(0);
                    } else if y > thumb_top + th {
                        self.settings_scroll = (self.settings_scroll + page).min(max_scroll);
                    }
                    unsafe { InvalidateRect(hwnd, std::ptr::null(), 1); }
                }
            }
            Some(HitKind::SideSplitDrag) => {
                self.drag_side = Some(x - side_x());
            }
            Some(HitKind::HScrollThumbDrag) => {
                if let Some((track_left, track_w, thumb_w, max_scroll)) = hscroll_geo() {
                    let travel = (track_w - thumb_w).max(1);
                    let left = track_left + if max_scroll > 0 {
                        (self.scroll_x as f32 / max_scroll as f32 * travel as f32).round() as i32
                    } else { 0 };
                    self.drag_hscroll = Some(x - left);
                }
            }
            Some(HitKind::HScrollTrack) => {
                if let Some((track_left, track_w, thumb_w, max_scroll)) = hscroll_geo() {
                    let travel = (track_w - thumb_w).max(1);
                    let thumb_left = track_left + if max_scroll > 0 {
                        (self.scroll_x as f32 / max_scroll as f32 * travel as f32).round() as i32
                    } else { 0 };
                    let delta = if x < thumb_left { -travel } else { travel };
                    self.scroll_x = (self.scroll_x + delta).max(0).min(max_scroll);
                    unsafe { InvalidateRect(hwnd, std::ptr::null(), 1); }
                }
            }
            _ => {}
        }
        unsafe { InvalidateRect(hwnd, std::ptr::null(), 1); }
    }

    pub fn on_mouse_up(&mut self, hwnd: Hwnd, x: i32, y: i32, shared: &Shared) {
        unsafe { ReleaseCapture(); }
        if let Some(idx) = self.drag_fader.take() {
            self.update_fader(hwnd, idx, y, shared);
            self.pressed = None;
            unsafe { InvalidateRect(hwnd, std::ptr::null(), 1); }
            return;
        }
        if self.drag_sthumb.take().is_some() {
            self.pressed = None;
            unsafe { InvalidateRect(hwnd, std::ptr::null(), 1); }
            return;
        }
        if self.drag_thumb.take().is_some() {
            self.clamp_panel_scroll();
            self.pressed = None;
            unsafe { InvalidateRect(hwnd, std::ptr::null(), 1); }
            return;
        }
        if self.drag_side.take().is_some() {
            let (dir, settings) = {
                let st = shared.lock().unwrap();
                (st.data_dir.clone(), st.settings.clone())
            };
            let _ = crate::state::save_settings(&dir, &settings);
            self.pressed = None;
            unsafe { InvalidateRect(hwnd, std::ptr::null(), 1); }
            return;
        }
        if self.drag_hscroll.take().is_some() {
            self.pressed = None;
            unsafe { InvalidateRect(hwnd, std::ptr::null(), 1); }
            return;
        }
        let down = self.pressed.take();
        let up = hit_test(x, y);
        if down == up {
            // 只记录，不在此处执行：本方法运行在 UI 的 RefCell 借用内，
            // 而 dispatch_action 可能经 app 函数再次借 UI → 重入 panic。
            self.pending_action = down;
        }
        unsafe { InvalidateRect(hwnd, std::ptr::null(), 1); }
    }

    pub fn on_escape(&mut self, shared: &Shared) {
        if self.dev_menu.is_some() {
            self.dev_menu = None;
            return;
        }
        let mut st = shared.lock().unwrap();
        if st.learning.is_some() {
            st.learning = None;
            st.log("已取消学习绑定");
        }
        self.show_settings = false;
    }

    fn update_fader(&mut self, hwnd: Hwnd, idx: usize, y: i32, shared: &Shared) {
        let (track_top, track_h, top, id) = {
            let st = shared.lock().unwrap();
            let Some(ch) = st.channels.get(idx) else { return };
            let geo = fader_geometry(idx);
            let top = if st.settings.fader_max_0db { 0.0 } else { GAIN_MAX };
            (geo.top, geo.h, top, ch.id.clone())
        };
        // 与绘制严格互逆：把手中心在 [track_top + HANDLE_H/2,
        // track_top + track_h - HANDLE_H/2] 之间移动，行程 = track_h - HANDLE_H。
        // 旧公式按整条轨道取比例，导致靠近顶端的一段 dB 全被 clamp 成同一位置。
        let travel = (track_h - HANDLE_H).max(1);
        let mut t = 1.0 - (y - track_top - HANDLE_H / 2) as f32 / travel as f32;
        t = t.clamp(0.0, 1.0);
        let db = t_to_db(t, top);
        {
            let mut st = shared.lock().unwrap();
            if let Some(c) = st.channel_mut(&id) {
                c.gain_db = db;
            }
            st.pending_gain.push((id, db, std::time::Instant::now()));
        }
        app::request_repaint();
        unsafe { InvalidateRect(hwnd, std::ptr::null(), 1); }
    }

    fn dispatch_action(&mut self, kind: HitKind, shared: &Shared) {
        let dir = shared.lock().unwrap().data_dir.clone();
        let mut st = shared.lock().unwrap();
        match kind {
            HitKind::Fader(_) => {} // 推子在拖动流程中已处理
            HitKind::CloseWindow => {
                // 正常情况下 dispatch_external 已拦截；此处兜底
                drop(st);
                let to_tray = shared.lock().unwrap().settings.close_to_tray;
                if to_tray { app::hide_window(); } else { app::quit_app(); }
                return;
            }
            HitKind::SettingsToggle => {
                self.show_settings = !self.show_settings;
                if self.show_settings {
                    self.settings_scroll = 0;
                }
                // 侧栏收起时点「设置」要先把侧栏展开，否则设置面板没有位置可画
                if self.show_settings && st.settings.panel_collapsed {
                    st.settings.panel_collapsed = false;
                    let _ = crate::state::save_settings(&dir, &st.settings);
                }
            }
            HitKind::TogglePanel => {
                st.settings.panel_collapsed = !st.settings.panel_collapsed;
                let collapsed = st.settings.panel_collapsed;
                let _ = crate::state::save_settings(&dir, &st.settings);
                if collapsed {
                    self.show_settings = false;
                    self.drag_side = None;
                }
            }
            HitKind::Refresh => {
                let _ = app::tx().send(Cmd::Refresh);
            }
            HitKind::Reconnect => {
                st.retry_now = true;
                st.needs_authorization = false;
                st.log("手动重试连接声核");
            }
            HitKind::Mute(idx) => {
                if let Some(ch) = st.channels.get(idx) {
                    let id = ch.id.clone();
                    let mute = !ch.mute;
                    if let Some(c) = st.channel_mut(&id) { c.mute = mute; }
                    let _ = app::tx().send(Cmd::Mute(id, mute));
                }
            }
            HitKind::Learn(idx, p) => {
                if let Some(ch) = st.channels.get(idx) {
                    st.learning = Some((ch.id.clone(), if p == 0 { ParamKind::Gain } else { ParamKind::Mute }));
                }
                self.show_settings = false;
            }
            HitKind::Unbind(idx, p) => {
                if let Some(ch) = st.channels.get(idx) {
                    let key = bkey(&ch.id, if p == 0 { ParamKind::Gain } else { ParamKind::Mute });
                    st.settings.bindings.remove(&key);
                    let _ = crate::state::save_settings(&dir, &st.settings);
                    st.log(format!("已解除绑定：{key}"));
                }
            }
            HitKind::MuteMode(idx, press) => {
                if let Some(ch) = st.channels.get(idx) {
                    let key = bkey(&ch.id, ParamKind::Mute);
                    if let Some(b) = st.settings.bindings.get_mut(&key) {
                        b.mode = if press { "press" } else { "switch" }.into();
                    }
                    let _ = crate::state::save_settings(&dir, &st.settings);
                    st.log(if press { "静音绑定改为：按下切换(点动)" } else { "静音绑定改为：开关(自锁)" });
                }
            }
            HitKind::Rescan => {
                st.next_scan_in = 0;
                crate::midi::kick();
            }
            HitKind::Disconnect => {
                st.request_close = true;
                st.next_scan_in = 0;
                crate::midi::kick();
                st.log("已断开 MIDI 设备");
            }
            HitKind::DevToggle(kind) => {
                // 再点同一个按钮收起，点另一个按钮直接切到对应菜单
                self.dev_menu = if self.dev_menu == Some(kind) { None } else { Some(kind) };
                self.menu_scroll = 0;
            }
            HitKind::DevItem(kind, idx) => {
                let name = match kind {
                    DevKind::Input => st.midi_inputs.get(idx).cloned(),
                    DevKind::Output => st.midi_outputs.get(idx).cloned(),
                };
                if let Some(name) = name {
                    match kind {
                        DevKind::Input => st.request_open = Some(name),
                        DevKind::Output => st.request_output = Some(name),
                    }
                    st.next_scan_in = 0;
                    crate::midi::kick();
                }
                self.dev_menu = None;
                self.menu_scroll = 0;
            }
            HitKind::CloseDevMenu => {
                self.dev_menu = None;
                self.menu_scroll = 0;
            }
            HitKind::PanelThumbDrag | HitKind::PanelTrack
            | HitKind::SettingsThumbDrag | HitKind::SettingsTrack
            | HitKind::SideSplitDrag
            | HitKind::HScrollThumbDrag | HitKind::HScrollTrack => {} // 拖动流程中已处理
            HitKind::Scale100 | HitKind::Scale125 | HitKind::Scale150 | HitKind::Scale200 => {
                let scale = match kind {
                    HitKind::Scale100 => 1.0,
                    HitKind::Scale125 => 1.25,
                    HitKind::Scale150 => 1.5,
                    _ => 2.0,
                };
                st.settings.ui_scale = scale;
                let dir = st.data_dir.clone();
                let settings = st.settings.clone();
                drop(st);
                let _ = crate::state::save_settings(&dir, &settings);
                app::on_scale_changed();
            }
            HitKind::CheckFader0db => {
                st.settings.fader_max_0db = !st.settings.fader_max_0db;
                let _ = crate::state::save_settings(&dir, &st.settings);
                let msg = if st.settings.fader_max_0db { "推子刻度：通道上限 0 dB" } else { "推子刻度：通道上限 +12 dB" };
                st.log(msg);
            }
            HitKind::CheckCloseToTray => {
                st.settings.close_to_tray = !st.settings.close_to_tray;
                let _ = crate::state::save_settings(&dir, &st.settings);
            }
            HitKind::CheckAutostart => {
                let on = !st.settings.autostart;
                st.settings.autostart = on;
                let minimized = st.settings.autostart_minimized;
                let _ = crate::state::save_settings(&dir, &st.settings);
                match crate::platform::set_autostart(on, minimized) {
                    Ok(()) => st.log(if on { "已设置开机自启" } else { "已取消开机自启" }),
                    Err(e) => st.log(e),
                }
            }
            HitKind::CheckAutostartMin => {
                let on = !st.settings.autostart_minimized;
                st.settings.autostart_minimized = on;
                let _ = crate::state::save_settings(&dir, &st.settings);
                if st.settings.autostart {
                    let _ = crate::platform::set_autostart(true, on);
                }
            }
            HitKind::CheckUnload => {
                st.settings.unload_on_minimize = !st.settings.unload_on_minimize;
                let _ = crate::state::save_settings(&dir, &st.settings);
            }
            HitKind::ClearToken => {
                crate::state::drop_token(&dir);
                st.token = None;
                st.log("已清除授权凭证，稍后重新申请授权");
            }
            HitKind::CloseSettings => self.show_settings = false,
        }
    }
}

static TRACKED: AtomicBool = AtomicBool::new(false);

fn track_leave(hwnd: Hwnd) {
    if TRACKED.swap(true, Ordering::Relaxed) { return; }
    unsafe {
        let mut ev = TrackMouseEvent {
            cb_size: std::mem::size_of::<TrackMouseEvent>() as u32,
            flags: TME_LEAVE,
            hwnd_track: hwnd,
            hwnd_window: std::ptr::null_mut(),
            dw_time_out: 0,
        };
        TrackMouseEvent_fn(&mut ev);
    }
    // 复位在 on_mouse_leave 里完成（WM_MOUSELEAVE 到达即离开）
}

// TrackMouseEvent 在 user32；上面函数名冲突，单独声明别名
#[link(name = "user32")]
extern "system" {
    #[link_name = "TrackMouseEvent"]
    fn TrackMouseEvent_fn(ev: *mut TrackMouseEvent) -> i32;
}


fn hit_test(x: i32, y: i32) -> Option<HitKind> {
    // 设备下拉菜单是浮层：它打开时优先命中菜单项，其次两个下拉按钮，
    // 其余任何位置都当作「点击外部关闭菜单」，不会误触底层控件。
    let in_menu = MENU_HITS.with(|rs| {
        rs.borrow().iter().find(|r| r.rect.contains(x, y)).map(|r| r.kind)
    });
    if in_menu.is_some() {
        return in_menu;
    }
    let on_toggle = DEV_BTN_HITS.with(|rs| {
        rs.borrow().iter().find(|r| r.rect.contains(x, y)).map(|r| r.kind)
    });
    if MENU_OPEN.with(|o| o.get()) {
        return on_toggle.or(Some(HitKind::CloseDevMenu));
    }
    REGIONS.with(|rs| {
        for r in rs.borrow().iter() {
            if r.rect.contains(x, y) {
                return Some(r.kind);
            }
        }
        None
    })
}

#[derive(Clone, Copy)]
struct FaderGeo { top: i32, h: i32 }
fn fader_geometry(idx: usize) -> FaderGeo {
    // 与 paint 中的布局保持一致：由 paint 时写入缓存
    FADER_GEO.with(|g| {
        let cache = g.borrow();
        if let Some(v) = cache.get(idx) { *v } else { FaderGeo { top: STATUS_H + 46, h: 250 } }
    })
}
thread_local! {
    static FADER_GEO: RefCell<Vec<FaderGeo>> = RefCell::new(Vec::new());
}

// 右侧「控制器绑定」滚动条几何，由 paint 时写入，供命中/拖拽使用。
// (track_top, track_h, content_h)
thread_local! {
    static SCROLL_GEO: RefCell<Option<(i32, i32, i32)>> = const { RefCell::new(None) };
    static PANEL_BODY: RefCell<Option<(i32, i32, i32, i32)>> = const { RefCell::new(None) }; // body_y, body_h, panel_x, panel_w
    static SIDE_X: RefCell<i32> = const { RefCell::new(0) };
    // 横向滚动条：track_left, track_w, thumb_w, max_scroll
    static HSCROLL_GEO: RefCell<Option<(i32, i32, i32, i32)>> = const { RefCell::new(None) };
    // 设置面板滚动区几何：view_top, view_h, content_h
    static SETTINGS_GEO: RefCell<Option<(i32, i32, i32)>> = const { RefCell::new(None) };
    // 设备下拉菜单：菜单项命中区（浮层，优先于普通控件）、菜单可视列表几何、
    // 是否打开、两个下拉按钮命中区（菜单打开时仍可用）
    static MENU_HITS: RefCell<Vec<HitRegion>> = RefCell::new(Vec::new());
    static MENU_GEO: RefCell<Option<(i32, i32, i32)>> = const { RefCell::new(None) };
    static MENU_OPEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static DEV_BTN_HITS: RefCell<Vec<HitRegion>> = RefCell::new(Vec::new());
}
fn panel_scroll_geo() -> Option<(i32, i32, i32)> {
    SCROLL_GEO.with(|g| *g.borrow())
}
fn menu_geo() -> Option<(i32, i32, i32)> {
    MENU_GEO.with(|g| *g.borrow())
}
fn panel_body_geo() -> Option<(i32, i32, i32, i32)> {
    PANEL_BODY.with(|g| *g.borrow())
}
fn side_x() -> i32 {
    SIDE_X.with(|g| *g.borrow())
}
fn hscroll_geo() -> Option<(i32, i32, i32, i32)> {
    HSCROLL_GEO.with(|g| *g.borrow())
}
fn settings_geo() -> Option<(i32, i32, i32)> {
    SETTINGS_GEO.with(|g| *g.borrow())
}
/// 设置面板滚动条轨道 (top, h)：没有 ▲▼ 按钮，轨道就是整个可视区。
fn settings_track(view_top: i32, view_h: i32) -> (i32, i32) {
    (view_top, view_h.max(1))
}
/// 滑块高度：轨道越高、内容越少，滑块越长；下限 24px 保证可点。
fn thumb_height(track_h: i32, content_h: i32) -> i32 {
    if content_h <= track_h { return track_h.max(1); }
    ((track_h * track_h) / content_h).max(24)
}
/// 控制器绑定区滚动条轨道 (top, h)：与设置面板一致，轨道就是整个可视区，没有 ▲▼ 按钮。
fn panel_track(list_top: i32, list_h: i32) -> (i32, i32) {
    (list_top, list_h.max(1))
}
impl UiState {
    fn panel_scroll_to_thumb_top(&self) -> i32 {
        if let Some((list_top, list_h, content_h)) = panel_scroll_geo() {
            let (track_top, track_h) = panel_track(list_top, list_h);
            let thumb_h = thumb_height(track_h, content_h);
            let max_scroll = (content_h - list_h).max(0);
            if max_scroll <= 0 { return track_top; }
            track_top + (self.panel_scroll as f32 / max_scroll as f32 * (track_h - thumb_h) as f32).round() as i32
        } else { 0 }
    }
    /// dy 以「行」为单位，列表滚动始终按整行移动。
    fn scroll_by(&mut self, rows: i32) {
        let dy = rows * PANEL_ROW_H;
        if let Some((_, view_h, content_h)) = panel_scroll_geo() {
            let max_scroll = (content_h - view_h).max(0);
            self.panel_scroll = (self.panel_scroll + dy).max(0).min(max_scroll);
        } else {
            self.panel_scroll = (self.panel_scroll + dy).max(0);
        }
    }
    /// 松手时把滚动偏移夹回合法范围（窗口/内容变化后可能越界）。
    fn clamp_panel_scroll(&mut self) {
        if let Some((_, view_h, content_h)) = panel_scroll_geo() {
            let max_scroll = (content_h - view_h).max(0);
            self.panel_scroll = self.panel_scroll.max(0).min(max_scroll);
        } else {
            self.panel_scroll = self.panel_scroll.max(0);
        }
    }
}

// ---------------------------------------------------------------- 绘制主入口

pub fn paint(c: &Canvas, hwnd: Hwnd, shared: &Shared) {
    let w = c.w;
    let h = c.h;
    REGIONS.with(|r| r.borrow_mut().clear());
    MENU_HITS.with(|r| r.borrow_mut().clear());
    DEV_BTN_HITS.with(|r| r.borrow_mut().clear());

    // 读取快照（尽量缩短持锁时间）
    let snap = {
        let st = shared.lock().unwrap();
        Snap {
            conn: st.conn,
            version: st.version.clone(),
            channels: st.channels.clone(),
            inputs: st.midi_inputs.clone(),
            outputs: st.midi_outputs.clone(),
            open_input: st.open_input.clone(),
            open_output: st.open_output.clone(),
            activity: st.activity.clone(),
            learning: st.learning.clone(),
            midi_note: st.midi_note.clone(),
            next_scan_in: st.next_scan_in,
            fader_max_0db: st.settings.fader_max_0db,
            close_to_tray: st.settings.close_to_tray,
            autostart: st.settings.autostart,
            autostart_min: st.settings.autostart_minimized,
            unload: st.settings.unload_on_minimize,
            needs_auth: st.needs_authorization,
            token_present: st.token.is_some(),
            addr: st.settings.addr.clone(),
            bindings: st.settings.bindings.clone(),
            ui_scale: st.settings.ui_scale,
            panel_width: st.settings.panel_width,
            panel_collapsed: st.settings.panel_collapsed,
        }
    };

    // 标题栏
    c.fill(0, 0, w, TITLEBAR_H, C_TITLE);
    c.line(0, TITLEBAR_H - 1, w, TITLEBAR_H - 1, rgb(0x3a, 0x3d, 0x46));
    c.text("声核 MIDI 控制", 12, 0, 220, TITLEBAR_H, C_TEXT, FontKind::Bold);
    let close_rect = close_button_rect(w);
    let hover = UI.with(|u| u.borrow().hover);
    let close_hover = matches!(hover, Some(HitKind::CloseWindow));
    close_button(c, &close_rect, close_hover);
    REGIONS.with(|r| r.borrow_mut().push(HitRegion { rect: close_rect, kind: HitKind::CloseWindow }));

    // 「收起 / 展开侧栏」按钮：图标是一个矩形框，高亮的一侧表示侧栏所在边
    let toggle_rect = panel_toggle_rect(w);
    let tg_hover = matches!(hover, Some(HitKind::TogglePanel));
    c.round_rect(toggle_rect.left, toggle_rect.top, toggle_rect.w(), toggle_rect.h(),
        if tg_hover { rgb(0x33, 0x37, 0x40) } else { rgb(0x2a, 0x2d, 0x34) }, None, 4);
    {
        let icon_col = if tg_hover { rgb(0xe6, 0xe9, 0xef) } else { rgb(0xb8, 0xbc, 0xc6) };
        let bw = 16;
        let bh = 13;
        let bx = toggle_rect.left + (toggle_rect.w() - bw) / 2;
        let by = toggle_rect.top + (toggle_rect.h() - bh) / 2;
        c.rect_outline(bx, by, bw, bh, icon_col);
        if snap.panel_collapsed {
            c.fill(bx + 2, by + 2, 4, bh - 4, icon_col);          // 收起：框内左侧实心
        } else {
            c.fill(bx + bw - 6, by + 2, 4, bh - 4, icon_col);     // 展开：框内右侧实心
        }
    }
    REGIONS.with(|r| r.borrow_mut().push(HitRegion { rect: toggle_rect, kind: HitKind::TogglePanel }));

    // 状态栏：第一行 = 连接状态 + MIDI 设备选择 + 设置；第二行按需出现
    let sy = TITLEBAR_H;
    // 只有一行内容时状态栏收窄，避免「已授权」下方留出大块空白；
    // 需要第二行（授权提示 / MIDI 提示 / 最近 MIDI / 检测倒计时）时才用完整高度。
    let line2: Option<(String, u32)> = if snap.needs_auth {
        Some(("授权已失效或被拒绝：请在声核「设置 → API 连接管理」允许本程序，再点「重新连接」".into(), AMBER))
    } else if !snap.midi_note.is_empty() {
        Some((snap.midi_note.clone(), AMBER))
    } else if !snap.activity.is_empty() {
        Some((format!("最近 MIDI：{}", snap.activity), WEAK))
    } else if snap.open_input.is_none() {
        Some((format!("{} 秒后重新检测已设定的 MIDI 设备", snap.next_scan_in), WEAK))
    } else {
        None
    };
    let two_line = line2.is_some();
    let status_h = if two_line { STATUS_H } else { STATUS_H_SINGLE };
    c.fill(0, sy, w, status_h, C_PANEL);
    c.line(0, sy + status_h - 1, w, sy + status_h - 1, rgb(0x3a, 0x3d, 0x46));

    let dev_row = draw_status_row(c, &snap, w, sy, two_line, hover);
    if let Some((t, col)) = &line2 {
        c.text(t, 12, sy + 32, w - 24, 22, *col, FontKind::Small);
    }

    // 主体
    let body_y = sy + status_h;
    let body_h = h - body_y;
    let collapsed = snap.panel_collapsed;
    let panel_w = if collapsed {
        0
    } else {
        snap.panel_width.clamp(PANEL_W_MIN, (w - PANEL_LEFT_MIN).max(PANEL_W_MIN))
    };
    let panel_x = w - panel_w;

    draw_channels(c, &snap, body_y, panel_x, body_h);
    if !collapsed {
        if UI.with(|u| u.borrow().show_settings) {
            draw_settings(c, &snap, panel_x, body_y, panel_w, body_h);
        } else {
            draw_panel(c, &snap, panel_x, body_y, panel_w, body_h);
        }
    }

    // 左右栏之间的可拖动垂直分隔条（侧栏收起时不显示）
    SIDE_X.with(|g| *g.borrow_mut() = panel_x);
    if !collapsed {
        // 只保留一条细线：悬停/拖动时点亮，配「左右调节」光标提示可拖动，
        // 不再画中间的抓手装饰，避免和侧栏内容抢视觉。
        let side_hover = matches!(hover, Some(HitKind::SideSplitDrag));
        let side_rect = Rect { left: panel_x - 4, top: body_y, right: panel_x + 2, bottom: body_y + body_h };
        c.fill(side_rect.left + 2, side_rect.top, 2, side_rect.h(),
            if side_hover { rgb(0x6a, 0x8a, 0xa8) } else { rgb(0x3a, 0x3d, 0x46) });
        REGIONS.with(|r| r.borrow_mut().push(HitRegion { rect: side_rect, kind: HitKind::SideSplitDrag }));
    }

    // MIDI 设备下拉菜单：最后绘制，浮在通道区/侧栏之上
    let menu_kind = UI.with(|u| u.borrow().dev_menu);
    match menu_kind {
        Some(kind) => draw_dev_menu(c, &snap, kind, &dev_row, w, h),
        None => MENU_OPEN.with(|o| o.set(false)),
    }

    let _ = hwnd;
}

/// 顶栏两个下拉按钮的矩形，供下拉菜单定位
struct DevRowGeo {
    in_btn: Rect,
    out_btn: Rect,
}

/// 状态栏第一行：连接状态 + 「MIDI 设备 输入 / 输出 / 重新扫描 / 断开」+ 设置按钮。
/// 设备控件按可用宽度自适应：宽度不足时依次让出「通道数」「MIDI 设备」标题，
/// 保证两个下拉框始终有可读宽度、任何窗口宽度下都不重叠。
fn draw_status_row(c: &Canvas, snap: &Snap, w: i32, sy: i32, two_line: bool, hover: Option<HitKind>) -> DevRowGeo {
    const ROW_H: i32 = 26;      // 行内控件高度
    const GAP: i32 = 8;         // 组与组之间（用户指定 8px）
    const LBL_GAP: i32 = 6;     // 「输入 / 输出」与各自按钮之间
    let row_y = sy + if two_line { 4 } else { 5 };
    let mid_y = row_y + ROW_H / 2;

    // ---- 左：连接状态 ----
    let (dot, text) = match snap.conn {
        ConnState::Ready => (GREEN, "已授权"),
        ConnState::Pending => (AMBER, "待授权"),
        ConnState::Connecting => (AMBER, "连接中"),
        ConnState::Down => (RED, "未连接"),
    };
    c.circle(18, mid_y, 5, dot);
    let sw = c.text_width(text, FontKind::Normal).max(48);
    c.text(text, 30, row_y, sw + 4, ROW_H, C_TEXT, FontKind::Normal);
    let mut cx = 30 + sw + 16;

    // ---- 右：设置（授权失效时多一个「重新连接」）----
    let mut right_left = w - 92;
    if snap.needs_auth {
        let re = Rect { left: w - 190, top: row_y, right: w - 100, bottom: row_y + ROW_H };
        let rh = matches!(hover, Some(HitKind::Reconnect));
        button(c, &re, "重新连接", rh, false, true);
        REGIONS.with(|r| r.borrow_mut().push(HitRegion { rect: re, kind: HitKind::Reconnect }));
        right_left = re.left;
    }

    // ---- 中：MIDI 设备 ----
    let lab_dev = "MIDI 设备";
    let lab_in = "输入";
    let lab_out = "输出";
    let lw_dev = c.text_width(lab_dev, FontKind::Small);
    let lw_in = c.text_width(lab_in, FontKind::Small);
    let lw_out = c.text_width(lab_out, FontKind::Small);
    let bw_rescan = c.text_width("重新扫描", FontKind::Normal) + 26;
    let bw_disc = c.text_width("断开", FontKind::Normal) + 26;
    let chs = format!("通道 {}", snap.channels.len());
    let lw_chs = c.text_width(&chs, FontKind::Small) + 16;

    // 固定开销（不含两个下拉按钮）
    let base = lw_in + LBL_GAP + GAP + lw_out + LBL_GAP + GAP + bw_rescan + GAP + bw_disc;
    let area = (right_left - 12 - cx).max(0);
    let mut show_chs = true;
    let mut show_dev = true;
    let mut dd = 0;
    for (chs_on, dev_on) in [(true, true), (false, true), (false, false)] {
        let extra = (if chs_on { lw_chs } else { 0 }) + (if dev_on { lw_dev + GAP } else { 0 });
        show_chs = chs_on;
        show_dev = dev_on;
        dd = (area - base - extra) / 2;
        if dd >= 132 { break; }
    }
    let dd = dd.clamp(70, 260);

    if show_chs {
        c.text(&chs, cx, row_y, lw_chs, ROW_H, WEAK, FontKind::Small);
        cx += lw_chs;
    }
    if show_dev {
        // 层次：组标题（MIDI 设备）比字段标签（输入/输出）略亮
        c.text(lab_dev, cx, row_y, lw_dev + 4, ROW_H, rgb(0xb4, 0xb9, 0xc4), FontKind::Small);
        cx += lw_dev + GAP;
    }
    c.text(lab_in, cx, row_y, lw_in + 4, ROW_H, WEAK, FontKind::Small);
    cx += lw_in + LBL_GAP;
    let in_btn = Rect { left: cx, top: row_y, right: cx + dd, bottom: row_y + ROW_H };
    let in_open = matches!(open_dev_menu(), Some(DevKind::Input));
    select_button(c, &in_btn, snap.open_input.as_deref(), in_open,
        matches!(hover, Some(HitKind::DevToggle(DevKind::Input))));
    cx += dd + GAP;

    c.text(lab_out, cx, row_y, lw_out + 4, ROW_H, WEAK, FontKind::Small);
    cx += lw_out + LBL_GAP;
    let out_btn = Rect { left: cx, top: row_y, right: cx + dd, bottom: row_y + ROW_H };
    let out_open = matches!(open_dev_menu(), Some(DevKind::Output));
    select_button(c, &out_btn, snap.open_output.as_deref(), out_open,
        matches!(hover, Some(HitKind::DevToggle(DevKind::Output))));
    cx += dd + GAP;

    let rescan_rect = Rect { left: cx, top: row_y, right: cx + bw_rescan, bottom: row_y + ROW_H };
    button(c, &rescan_rect, "重新扫描", matches!(hover, Some(HitKind::Rescan)), false, false);
    REGIONS.with(|r| r.borrow_mut().push(HitRegion { rect: rescan_rect, kind: HitKind::Rescan }));
    cx += bw_rescan + GAP;

    let disc_rect = Rect { left: cx, top: row_y, right: cx + bw_disc, bottom: row_y + ROW_H };
    let connected = snap.open_input.is_some() || snap.open_output.is_some();
    if connected {
        button(c, &disc_rect, "断开", matches!(hover, Some(HitKind::Disconnect)), false, false);
    } else {
        // 未连接时按钮仍然占位（布局稳定），但不抢视觉焦点
        c.round_rect(disc_rect.left, disc_rect.top, disc_rect.w(), disc_rect.h(),
            rgb(0x2c, 0x2f, 0x37), Some(rgb(0x3b, 0x3f, 0x49)), 5);
        c.text_center("断开", disc_rect.left, disc_rect.top, disc_rect.w(), disc_rect.h(),
            rgb(0x66, 0x6c, 0x78), FontKind::Normal);
    }
    REGIONS.with(|r| r.borrow_mut().push(HitRegion { rect: disc_rect, kind: HitKind::Disconnect }));

    // 下拉按钮在菜单打开时也要能点（切换/收起），单独登记一份
    DEV_BTN_HITS.with(|rs| {
        rs.borrow_mut().push(HitRegion { rect: in_btn, kind: HitKind::DevToggle(DevKind::Input) });
        rs.borrow_mut().push(HitRegion { rect: out_btn, kind: HitKind::DevToggle(DevKind::Output) });
    });
    REGIONS.with(|rs| {
        rs.borrow_mut().push(HitRegion { rect: in_btn, kind: HitKind::DevToggle(DevKind::Input) });
        rs.borrow_mut().push(HitRegion { rect: out_btn, kind: HitKind::DevToggle(DevKind::Output) });
    });

    // ---- 最右：设置 ----
    let settings_rect = Rect { left: w - 92, top: row_y, right: w - 8, bottom: row_y + ROW_H };
    button(c, &settings_rect, "设置", matches!(hover, Some(HitKind::SettingsToggle)), false, false);
    REGIONS.with(|r| r.borrow_mut().push(HitRegion { rect: settings_rect, kind: HitKind::SettingsToggle }));

    DevRowGeo { in_btn, out_btn }
}

/// 当前展开的下拉菜单类别（供绘制按钮状态用）
fn open_dev_menu() -> Option<DevKind> {
    UI.with(|u| u.borrow().dev_menu)
}

/// 设备选择按钮：左侧显示当前设备名（未连接显示「选择设备」），右侧下拉箭头。
/// 底色与通用按钮同一套（设计系统统一），展开时加亮边框表示「已打开」。
fn select_button(c: &Canvas, r: &Rect, name: Option<&str>, open: bool, hover: bool) {
    let (fill, border) = if open {
        (rgb(0x4d, 0x53, 0x62), rgb(0x82, 0x9c, 0xb8))
    } else if hover {
        (rgb(0x55, 0x59, 0x66), rgb(0x66, 0x6b, 0x7a))
    } else {
        (rgb(0x44, 0x48, 0x55), rgb(0x66, 0x6b, 0x7a))
    };
    c.round_rect(r.left, r.top, r.w(), r.h(), fill, Some(border), 5);
    let (label, color) = match name {
        Some(n) => (n, rgb(0xe0, 0xe4, 0xec)),
        None => ("选择设备", rgb(0x9a, 0xa0, 0xac)),
    };
    c.text_fit(label, r.left + 9, r.top, r.w() - 28, r.h(), color, FontKind::Small);
    c.text_center("▾", r.right - 19, r.top, 14, r.h(),
        if open { rgb(0xf0, 0xf3, 0xf8) } else { rgb(0xb2, 0xb8, 0xc4) }, FontKind::Tiny);
}

/// 设备下拉菜单（浮层）：列出枚举到的 MIDI 设备，点击即连接。
fn draw_dev_menu(c: &Canvas, snap: &Snap, kind: DevKind, row: &DevRowGeo, w: i32, h: i32) {
    let (btn, items, open_name) = match kind {
        DevKind::Input => (row.in_btn, &snap.inputs, snap.open_input.as_deref()),
        DevKind::Output => (row.out_btn, &snap.outputs, snap.open_output.as_deref()),
    };
    let hover = UI.with(|u| u.borrow().hover);
    let item_h = 28;
    let pad = 6;
    let menu_w = (btn.w() + 40).max(220).min(w - 16);
    let mx = btn.left.min(w - 8 - menu_w).max(8);
    let my = btn.bottom + 4;
    let content_h = (items.len().max(1) as i32) * item_h;
    let list_h = (content_h + pad * 2).min((h - 8 - my).max(item_h + pad * 2)) - pad * 2;
    let menu_h = list_h + pad * 2;
    let scroll = UI.with(|u| u.borrow().menu_scroll).clamp(0, (content_h - list_h).max(0));
    MENU_GEO.with(|g| *g.borrow_mut() = Some((my + pad, list_h, content_h)));
    MENU_OPEN.with(|o| o.set(true));

    // 浮层：深色卡片 + 亮边，紧贴按钮下方；先描一圈更暗的边做出悬浮层次
    c.round_rect(mx - 1, my - 1, menu_w + 2, menu_h + 2, rgb(0x14, 0x15, 0x19), None, 7);
    c.round_rect(mx, my, menu_w, menu_h, rgb(0x26, 0x29, 0x32), Some(rgb(0x5f, 0x66, 0x77)), 6);
    let list_top = my + pad;
    let mut hits: Vec<HitRegion> = Vec::with_capacity(items.len());
    c.with_clip(mx + 1, list_top, menu_w - 2, list_h, || {
        if items.is_empty() {
            c.text("未枚举到 MIDI 设备", mx + 12, list_top, menu_w - 24, item_h, WEAK, FontKind::Small);
        }
        for (idx, name) in items.iter().enumerate() {
            let iy = list_top + (idx as i32) * item_h - scroll;
            if iy + item_h <= list_top || iy >= list_top + list_h { continue; }
            let hov = matches!(hover, Some(HitKind::DevItem(k, i)) if k == kind && i == idx);
            if hov {
                c.fill(mx + 2, iy + 1, menu_w - 4, item_h - 2, rgb(0x3a, 0x41, 0x50));
            }
            let open = open_name == Some(name.as_str());
            c.text(if open { "●" } else { "○" }, mx + 10, iy, 14, item_h,
                if open { GREEN } else { rgb(0x64, 0x6a, 0x78) }, FontKind::Tiny);
            c.text_fit(name, mx + 28, iy, menu_w - 40, item_h,
                if open { C_TEXT } else { rgb(0xc6, 0xcb, 0xd4) }, FontKind::Small);
            // 命中区裁到可视范围内，避免点到被裁掉的半行
            let top = iy.max(list_top);
            let bottom = (iy + item_h).min(list_top + list_h);
            if bottom - top > 4 {
                hits.push(HitRegion {
                    rect: Rect { left: mx + 2, top, right: mx + menu_w - 2, bottom },
                    kind: HitKind::DevItem(kind, idx),
                });
            }
        }
    });
    MENU_HITS.with(|rs| *rs.borrow_mut() = hits);
}

struct Snap {
    conn: ConnState,
    version: String,
    channels: Vec<Channel>,
    inputs: Vec<String>,
    outputs: Vec<String>,
    open_input: Option<String>,
    open_output: Option<String>,
    activity: String,
    learning: Option<(String, ParamKind)>,
    midi_note: String,
    next_scan_in: u32,
    fader_max_0db: bool,
    close_to_tray: bool,
    autostart: bool,
    autostart_min: bool,
    unload: bool,
    needs_auth: bool,
    token_present: bool,
    addr: String,
    bindings: BTreeMap<String, Binding>,
    ui_scale: f32,
    panel_width: i32,
    panel_collapsed: bool,
}

// ---------------------------------------------------------------- 通道条

fn draw_channels(c: &Canvas, snap: &Snap, body_y: i32, panel_x: i32, body_h: i32) {
    c.fill(0, body_y, panel_x, body_h, C_BG);
    let scroll_x = UI.with(|u| u.borrow().scroll_x);
    let hover = UI.with(|u| u.borrow().hover);
    let pressed = UI.with(|u| u.borrow().pressed);

    // 底部横向滚动条：通道区放不下时显示，可拖动滑块连续滚动
    let track_left = 12;
    let track_w = (panel_x - 24).max(1);
    let bar_y = body_y + body_h - 24;
    let content_w = 10 + (snap.channels.len() as i32) * STRIP_W;
    let view_w = track_w;
    let max_scroll = (content_w - view_w).max(0);
    let scroll_x = scroll_x.min(max_scroll);
    if max_scroll > 0 {
        let thumb_w = ((view_w as f32 / content_w as f32) * track_w as f32).round().max(32.0) as i32;
        let thumb_w = thumb_w.min(track_w);
        let travel = (track_w - thumb_w).max(1);
        let thumb_left = track_left + (scroll_x as f32 / max_scroll as f32 * travel as f32).round() as i32;
        c.round_rect(track_left, bar_y, track_w, 14, rgb(0x1e, 0x20, 0x26), Some(rgb(0x3a, 0x3d, 0x46)), 3);
        let th = Rect { left: thumb_left, top: bar_y, right: thumb_left + thumb_w, bottom: bar_y + 14 };
        let th_hover = matches!(hover, Some(HitKind::HScrollThumbDrag));
        c.round_rect(th.left, th.top, th.w(), th.h(),
            if th_hover { rgb(0x6a, 0x8a, 0xa8) } else { rgb(0x4a, 0x62, 0x78) }, None, 3);
        REGIONS.with(|rs| {
            // 先滑块后轨道：hit_test 取第一个命中，保证拖动滑块优先
            rs.borrow_mut().push(HitRegion { rect: th, kind: HitKind::HScrollThumbDrag });
            rs.borrow_mut().push(HitRegion {
                rect: Rect { left: track_left, top: bar_y, right: track_left + track_w, bottom: bar_y + 14 },
                kind: HitKind::HScrollTrack,
            });
        });
        HSCROLL_GEO.with(|g| *g.borrow_mut() = Some((track_left, track_w, thumb_w, max_scroll)));
    } else {
        HSCROLL_GEO.with(|g| *g.borrow_mut() = Some((track_left, track_w, track_w, 0)));
    }

    if snap.channels.is_empty() {
        c.text("声核里还没有通道，或者数据还没回来", 16, body_y + 40, panel_x - 32, 30, WEAK, FontKind::Normal);
        return;
    }

    let top = if snap.fader_max_0db { 0.0 } else { GAIN_MAX };
    let hh = body_h - 48;
    // 纵向布局自底向上推导，保证任何窗口高度下都不重叠：
    //   卡片底部 12px = 通道名(22px) + 4px 间隙 + 4px 通道色条 + 4px 边距
    //   -> 音量条底边在名称上方 6px -> M 按钮下沿距音量条底边恒为 6px
    //   顶部 6 行信息行高固定（字号硬下限 14px），只压缩行间空隙来适配高度。
    let name_h = 22;
    // 底部留白 12px：名称(22px) + 4px 间隙 + 4px 通道色条 + 4px 卡片下边距
    let name_top = (hh - 12 - name_h).max(0);    // 相对卡片顶
    let bar_bottom = name_top - 6;               // 音量条底边（相对卡片顶）
    let track_y_off = 10;
    let track_h = (bar_bottom - track_y_off).max(40);
    let m_size = 26;
    let m_bottom_off = bar_bottom - 6;           // M 按钮下沿（相对卡片顶）
    let m_top_off = m_bottom_off - m_size;
    // 顶部信息区：行高按字号固定，行间距按可用高度线性收缩（gk=1 时等于设计稿节奏）。
    const ROW_H: [i32; 6] = [28, 18, 20, 18, 20, 18]; // dB / db / 音量 / cc#14 / 静音 / cc#24
    const GAP_D: [i32; 5] = [6, 28, 2, 16, 2];        // 设计稿行间距
    let row_sum: i32 = ROW_H.iter().sum();
    let gap_sum: i32 = GAP_D.iter().sum();
    let info_top_off = 4;
    let budget = (m_top_off - 4) - info_top_off; // 末尾再留 4px 与 M 按钮分隔
    let gk = ((budget - row_sum) as f32 / gap_sum as f32).clamp(0.0, 1.0);
    let mut rows = [0i32; 6];
    let mut ry = info_top_off;
    for i in 0..6 {
        rows[i] = ry;
        ry += ROW_H[i];
        if i < 5 { ry += (GAP_D[i] as f32 * gk).round() as i32; }
    }
    let mut geos = Vec::with_capacity(snap.channels.len());
    for (idx, ch) in snap.channels.iter().enumerate() {
        let x = 10 + (idx as i32) * STRIP_W - scroll_x;
        if x + CARD_W < 0 || x > panel_x { continue; }
        let y = body_y + 12;
        let muted = ch.mute;
        // 插画配色：中性深灰卡片，静音时整卡变暗
        let card_fill = if muted { rgb(0x14, 0x14, 0x14) } else { rgb(0x2d, 0x2d, 0x2d) };
        let card_border = if muted { rgb(0x1e, 0x1e, 0x1e) } else { rgb(0x39, 0x39, 0x39) };
        let num_col = if muted { rgb(0x6b, 0x6b, 0x6b) } else { rgb(0xe6, 0xe6, 0xe6) };
        let label_col = if muted { rgb(0x4a, 0x4a, 0x4a) } else { rgb(0xa8, 0xa8, 0xa8) };
        let val_col = if muted { rgb(0x44, 0x44, 0x44) } else { rgb(0xc4, 0xc4, 0xc4) };
        c.round_rect(x, y, CARD_W, hh, card_fill, Some(card_border), 4);

        // 音量条：中心距卡片左边缘 20px、线宽 4px，从卡片顶部一直贯穿到底部；
        // dB 数字与绑定信息都位于音量条右侧，不再占用顶部横幅。
        let track_w = FADER_W;
        let track_x = x + FADER_X - track_w / 2;
        let track_y = y + track_y_off;
        geos.push(FaderGeo { top: track_y, h: track_h });
        let bar_bottom_y = track_y + track_h;
        c.round_rect(track_x, track_y, track_w, track_h,
            if muted { rgb(0x30, 0x30, 0x30) } else { rgb(0x6c, 0x72, 0x7a) }, None, 3);

        // 推子把手：16 x 24 的竖向圆角方块，横跨音量条
        let handle_w = HANDLE_W;
        let handle_h = HANDLE_H;
        // 线性均分：t=1 时把手顶与轨道顶齐平，t=0 时把手底与轨道底齐平（=-60 dB）。
        // 行程用 track_h - handle_h，避免顶端一段 dB 被 clamp 成同一个位置。
        let shown_db = ch.gain_db.clamp(GAIN_MIN, top);
        let t = db_to_t(shown_db, top);
        let travel = (track_h - handle_h).max(1);
        let handle_y = track_y + ((1.0 - t) * travel as f32).round() as i32;
        let handle_left = track_x - (handle_w - track_w) / 2;
        let fader_hover = matches!(hover, Some(HitKind::Fader(i)) if i == idx);
        let handle_fill = if muted {
            rgb(0x50, 0x50, 0x50)
        } else if fader_hover {
            rgb(0xf2, 0xf2, 0xf2)
        } else {
            rgb(0xd9, 0xd9, 0xd9)
        };
        c.round_rect(handle_left, handle_y, handle_w, handle_h, handle_fill, None, 3);
        let fader_region = Rect {
            left: handle_left - 3, top: track_y - 4,
            right: handle_left + handle_w + 3, bottom: track_y + track_h + 4,
        };
        REGIONS.with(|rs| rs.borrow_mut().push(HitRegion { rect: fader_region, kind: HitKind::Fader(idx) }));

        // 右上 dB 数值：主体 20px、小数 14px，整体右对齐到距右 8px；
        // 左缘不越过把手右缘（x+28），所以数字始终在音量条右侧、不会跑到顶部。
        let right_edge = x + CARD_W - RIGHT_PAD;
        let info_left = x + FADER_X + HANDLE_W / 2;
        let info_w = right_edge - info_left;
        let trunc_i = shown_db.trunc() as i32;
        // -0.5 这类值 trunc 后会丢掉负号，单独补回 "-0"
        let int_s = if shown_db < 0.0 && trunc_i == 0 { "-0".to_string() } else { trunc_i.to_string() };
        let frac_s = format!(".{}", ((shown_db.abs() * 10.0).round() as i32) % 10);
        let iw = c.text_width(&int_s, FontKind::Value);
        let fw = c.text_width(&frac_s, FontKind::Tiny);
        // 空间不足（-60 这类长数值）时省略小数，保证主体完整。
        let show_frac = iw + fw <= info_w;
        let num_x = right_edge - if show_frac { iw + fw } else { iw };
        c.text(&int_s, num_x, y + rows[0], iw + 2, ROW_H[0], num_col, FontKind::Value);
        if show_frac {
            c.text(&frac_s, num_x + iw, y + rows[0] + 6, fw + 2, ROW_H[0] - 6, num_col, FontKind::Tiny);
        }
        c.text_right("db", info_left, y + rows[1], info_w, ROW_H[1], label_col, FontKind::Tiny);

        // 右侧绑定信息：标签 16px、值 14px，连同 cc#14 / cc#24 全部右对齐到
        // 距右 8px，与 dB 数字、静音按钮共享同一条右边缘。
        let gb = snap.bindings.get(&bkey(&ch.id, ParamKind::Gain)).map(short_label).unwrap_or_else(|| "—".into());
        let mb = snap.bindings.get(&bkey(&ch.id, ParamKind::Mute)).map(short_label).unwrap_or_else(|| "—".into());
        let learn_g = matches!(&snap.learning, Some((id, ParamKind::Gain)) if id == &ch.id);
        let learn_m = matches!(&snap.learning, Some((id, ParamKind::Mute)) if id == &ch.id);
        c.text_right("音量", info_left, y + rows[2], info_w, ROW_H[2], label_col, FontKind::Small);
        c.text_right(if learn_g { "学…" } else { &gb }, info_left, y + rows[3], info_w, ROW_H[3],
            if learn_g { AMBER } else { val_col }, FontKind::Tiny);
        c.text_right("静音", info_left, y + rows[4], info_w, ROW_H[4], label_col, FontKind::Small);
        c.text_right(if learn_m { "学…" } else { &mb }, info_left, y + rows[5], info_w, ROW_H[5],
            if learn_m { AMBER } else { val_col }, FontKind::Tiny);

        // 静音按钮：右缘距卡片右边缘 8px；下沿恒定在音量条底边上方 6px
        let m_left = right_edge - m_size;
        let m_bottom = bar_bottom_y - 6;
        let m_rect = Rect {
            left: m_left,
            top: m_bottom - m_size,
            right: m_left + m_size,
            bottom: m_bottom,
        };
        let mh = matches!(hover, Some(HitKind::Mute(i)) if i == idx);
        let mp = matches!(pressed, Some(HitKind::Mute(i)) if i == idx) && mh;
        let m_fill = if muted {
            rgb(0xe0, 0x5a, 0x3c)
        } else if mp {
            rgb(0x6f, 0xa5, 0x3b)
        } else {
            rgb(0x8b, 0xc3, 0x4a)
        };
        c.round_rect(m_rect.left, m_rect.top, m_rect.w(), m_rect.h(), m_fill,
            if mh { Some(rgb(0xf0, 0xf0, 0xf0)) } else { None }, 4);
        c.text_center("M", m_rect.left, m_rect.top, m_rect.w(), m_rect.h(),
            rgb(0x24, 0x24, 0x24), FontKind::Bold);
        REGIONS.with(|rs| rs.borrow_mut().push(HitRegion { rect: m_rect, kind: HitKind::Mute(idx) }));

        // 底部通道名：16px 白色居中；卡片最底部是一条 4px 通道色色条，
        // 直角、左右各内缩 6px，静音时与整卡一起压暗。
        let name_top_y = bar_bottom_y + 6;
        let title = ch.title();
        let title_w = c.text_width(title, FontKind::Small).min(CARD_W - 16);
        let box_w = title_w + 2;
        let box_x = x + (CARD_W - box_w) / 2;
        let name_col = if muted { rgb(0x6b, 0x6b, 0x6b) } else { rgb(0xff, 0xff, 0xff) };
        c.text_center(title, box_x, name_top_y, box_w, name_h, name_col, FontKind::Small);

        let chan_col = color_of(ch);
        let bar_col = if muted { dim_color(chan_col, 0.45) } else { chan_col };
        c.fill(x + 6, y + hh - 8, CARD_W - 12, 4, bar_col);
    }

    FADER_GEO.with(|g| *g.borrow_mut() = geos);
}

// ---------------------------------------------------------------- 右侧面板

fn draw_panel(c: &Canvas, snap: &Snap, x: i32, y: i32, w: i32, h: i32) {
    c.fill(x, y, w, h, C_PANEL);
    c.line(x, y, x, y + h, rgb(0x3a, 0x3d, 0x46));
    let hover = UI.with(|u| u.borrow().hover);
    let panel_scroll = UI.with(|u| u.borrow().panel_scroll);

    // 记录右栏主体几何，供左右分隔条拖动使用
    PANEL_BODY.with(|g| *g.borrow_mut() = Some((y, h, x, w)));

    // 右栏只保留「控制器绑定」：MIDI 设备已移到顶栏，分组铺满整个可用高度。
    let top_y = y + 8;
    let group_h = (h - 16).max(60);
    c.round_rect(x + 8, top_y, w - 16, group_h, C_GROUP, Some(rgb(0x3a, 0x3d, 0x46)), 6);
    c.text("控制器绑定", x + 18, top_y + 6, w - 36, 24, C_TEXT, FontKind::Bold);

    let row_h = PANEL_ROW_H;
    let list_top = top_y + 34;
    // 半行由下面的裁剪遮罩处理：会被裁掉但不会漏出。
    let list_h = (group_h - 34 - 8).max(24);
    let list_bottom = list_top + list_h;
    // 与设置面板同一套滚动条：10px 宽圆角滑块，无轨道底色、无箭头
    let sb_w = 10;
    let sb_x = x + w - 22;
    let content_h = (snap.channels.len() as i32) * row_h;
    let max_scroll = (content_h - list_h).max(0);
    let scroll = panel_scroll.min(max_scroll);

    let rows_visible = content_h > list_h;
    // 记录滚动条轨道几何（供滑块拖动/滚轮使用）
    SCROLL_GEO.with(|g| *g.borrow_mut() = Some((list_top, list_h, content_h)));

    // 命中区域同样裁剪到可视区，避免点到被遮罩的半行按钮
    let push_region = |rect: Rect, kind: HitKind| {
        let r = Rect { top: rect.top.max(list_top), bottom: rect.bottom.min(list_bottom), ..rect };
        if r.h() > 3 { REGIONS.with(|rs| rs.borrow_mut().push(HitRegion { rect: r, kind })); }
    };

    // 裁剪遮罩：列表内容只画在 [list_top, list_bottom) 内，隔断任意高度都不漏字。
    c.with_clip(x + 8, list_top, w - 16, list_h, || {
    for (idx, ch) in snap.channels.iter().enumerate() {
        let row_top = list_top + (idx as i32) * row_h - scroll;
        // 部分可见的行也绘制，由裁剪区决定显示多少
        if row_top + row_h <= list_top || row_top >= list_bottom { continue; }
        let cy = row_top;
        c.circle(x + 24, cy + 12, 4, color_of(ch));
        c.text(ch.title(), x + 34, cy + 2, 180, 22, C_TEXT, FontKind::Normal);
        let mut py = cy + 22;
        for p in [0u8, 1u8] {
            let param = if p == 0 { ParamKind::Gain } else { ParamKind::Mute };
            let key = bkey(&ch.id, param);
            let binding = snap.bindings.get(&key);
            let learning = matches!(&snap.learning, Some((id, pa)) if id == &ch.id && *pa == param);
            let label = format!("{}：", param.label());
            c.text(&label, x + 22, py, 44, 22, WEAK, FontKind::Small);

            let learn_rect = Rect { left: x + 68, top: py + 1, right: x + 158, bottom: py + 21 };
            let lh = matches!(hover, Some(HitKind::Learn(i, pp)) if i == idx && pp == p);
            let learn_text: String = if learning { "请动一下…".into() } else if let Some(b) = binding { short_label(b) } else { "学习".into() };
            button(c, &learn_rect, &learn_text, lh, learning, binding.is_none());
            push_region(learn_rect, HitKind::Learn(idx, p));

            if binding.is_some() && !learning {
                let unbind_rect = Rect { left: x + 162, top: py + 1, right: x + 186, bottom: py + 21 };
                let uh = matches!(hover, Some(HitKind::Unbind(i, pp)) if i == idx && pp == p);
                button(c, &unbind_rect, "✕", uh, false, false);
                push_region(unbind_rect, HitKind::Unbind(idx, p));

                if p == 1 {
                    let b = binding.unwrap();
                    let press = b.is_press();
                    let sw_rect = Rect { left: x + 192, top: py + 1, right: x + 236, bottom: py + 21 };
                    let pr_rect = Rect { left: x + 240, top: py + 1, right: x + 284, bottom: py + 21 };
                    let sw_h = matches!(hover, Some(HitKind::MuteMode(i, false)) if i == idx);
                    let pr_h = matches!(hover, Some(HitKind::MuteMode(i, true)) if i == idx);
                    button(c, &sw_rect, "开关", sw_h || !press, false, !press);
                    button(c, &pr_rect, "按下", pr_h || press, false, press);
                    push_region(sw_rect, HitKind::MuteMode(idx, false));
                    push_region(pr_rect, HitKind::MuteMode(idx, true));
                }
            }
            py += 24;
        }
    }
    });

    // 滚动条：只有滑块，没有箭头和轨道底色（与设置面板一致）
    if rows_visible {
        let (track_top, track_h) = panel_track(list_top, list_h);
        let th = thumb_height(track_h, content_h);
        let thumb_top = if max_scroll > 0 {
            track_top + (scroll as f32 / max_scroll as f32 * (track_h - th) as f32).round() as i32
        } else { track_top };
        let th_rect = Rect { left: sb_x, top: thumb_top, right: sb_x + sb_w, bottom: thumb_top + th };
        let th_hover = matches!(hover, Some(HitKind::PanelThumbDrag));
        c.round_rect(th_rect.left, th_rect.top, th_rect.w(), th_rect.h(),
            if th_hover { rgb(0x6a, 0x8a, 0xa8) } else { rgb(0x4a, 0x62, 0x78) }, None, sb_w / 2);
        // 先压滑块再压轨道：hit_test 取第一个命中的区域，滑块优先
        REGIONS.with(|rs| {
            rs.borrow_mut().push(HitRegion { rect: th_rect, kind: HitKind::PanelThumbDrag });
            rs.borrow_mut().push(HitRegion {
                rect: Rect { left: sb_x, top: track_top, right: sb_x + sb_w, bottom: track_top + track_h },
                kind: HitKind::PanelTrack,
            });
        });
    }

}

// ---------------------------------------------------------------- 设置面板

/// 设置面板内容高度（不含固定标题行）：内容比可视区高时出现滚动条。
fn settings_content_h(snap: &Snap) -> i32 {
    let mut h = 24 + 22;                    // 声核连接 标题 + 地址
    if !snap.version.is_empty() { h += 22; } // 声核版本
    h += 30;                                // 授权行
    h += 34;                                // 刷新通道
    h += 26 + 30 + 34;                      // 推子与窗口：标题 + 2 个复选
    h += 26 + 34;                           // 界面缩放：标题 + 按钮行
    h += 26 + 30 + 30 + 34;                 // 启动与最小化：标题 + 3 个复选
    h += 22 + 22 + 10;                      // 底部两行说明 + 下留白
    h
}

fn draw_settings(c: &Canvas, snap: &Snap, x: i32, y: i32, w: i32, h: i32) {
    c.fill(x, y, w, h, C_PANEL);
    c.line(x, y, x, y + h, rgb(0x3a, 0x3d, 0x46));
    let hover = UI.with(|u| u.borrow().hover);

    // ---- 固定标题行（不随内容滚动）----
    let close_rect = Rect { left: x + w - 46, top: y + 8, right: x + w - 12, bottom: y + 34 };
    let ch = matches!(hover, Some(HitKind::CloseSettings));
    button(c, &close_rect, "✕", ch, false, false);
    REGIONS.with(|rs| rs.borrow_mut().push(HitRegion { rect: close_rect, kind: HitKind::CloseSettings }));
    c.text("设置", x + 18, y + 12, w - 80, 26, C_TEXT, FontKind::Bold);

    // ---- 可滚动内容区 ----
    let view_top = y + 46;
    let view_h = (h - 52).max(40);
    let content_h = settings_content_h(snap);
    let max_scroll = (content_h - view_h).max(0);
    let scroll = UI.with(|u| u.borrow().settings_scroll).clamp(0, max_scroll);
    SETTINGS_GEO.with(|g| *g.borrow_mut() = Some((view_top, view_h, content_h)));

    let has_sb = max_scroll > 0;
    // 出现滚动条时内容整体收窄，避免文字压到滚动条上
    let cw = if has_sb { w - 36 - 16 } else { w - 36 };
    let content_right = x + 18 + cw;

    let region_start = REGIONS.with(|rs| rs.borrow().len());

    c.with_clip(x, view_top, w, view_h, || {
    let mut cy = view_top - scroll;

    c.text("声核连接", x + 18, cy, cw, 22, GREEN, FontKind::Bold);
    cy += 24;
    c.text(&format!("地址：{}", snap.addr), x + 18, cy, cw, 22, WEAK, FontKind::Small);
    cy += 22;
    if !snap.version.is_empty() {
        c.text(&format!("声核版本：{}", snap.version), x + 18, cy, cw, 22, WEAK, FontKind::Small);
        cy += 22;
    }
    c.text(&format!("授权：{}", if snap.token_present { "已有凭证" } else { "无凭证（下次连接需允许）" }),
        x + 18, cy, cw - 84, 22, WEAK, FontKind::Small);
    if snap.token_present {
        let rect = Rect { left: content_right - 80, top: cy + 1, right: content_right, bottom: cy + 21 };
        let hh = matches!(hover, Some(HitKind::ClearToken));
        button(c, &rect, "清除", hh, false, false);
        REGIONS.with(|rs| rs.borrow_mut().push(HitRegion { rect, kind: HitKind::ClearToken }));
    }
    cy += 30;
    // 「刷新通道」从顶栏移到这里：顶栏留给 MIDI 设备，通道列表平时会自动同步
    let refresh_rect = Rect { left: x + 18, top: cy, right: x + 110, bottom: cy + 22 };
    let rh = matches!(hover, Some(HitKind::Refresh));
    button(c, &refresh_rect, "刷新通道", rh, false, false);
    REGIONS.with(|rs| rs.borrow_mut().push(HitRegion { rect: refresh_rect, kind: HitKind::Refresh }));
    c.text("重新拉取通道列表", x + 118, cy, (content_right - x - 118).max(0), 22, WEAK, FontKind::Tiny);
    cy += 34;

    c.text("推子与窗口", x + 18, cy, cw, 22, GREEN, FontKind::Bold);
    cy += 26;
    checkbox_line(c, x + 18, cy, cw, "声核通道上限为 0 dB（推子刻度随之变化）", snap.fader_max_0db, hover, HitKind::CheckFader0db);
    cy += 30;
    checkbox_line(c, x + 18, cy, cw, "点 ✕ 最小化到托盘（否则退出程序）", snap.close_to_tray, hover, HitKind::CheckCloseToTray);
    cy += 34;

    // 界面缩放：四档按钮
    c.text("界面缩放", x + 18, cy, cw, 22, GREEN, FontKind::Bold);
    cy += 26;
    let scales: [(f32, &str, HitKind); 4] = [
        (1.0, "100%", HitKind::Scale100),
        (1.25, "125%", HitKind::Scale125),
        (1.5, "150%", HitKind::Scale150),
        (2.0, "200%", HitKind::Scale200),
    ];
    for (i, (val, label, kind)) in scales.iter().enumerate() {
        // 按钮宽度按内容可用宽度均分，避免最右一档被窗口边缘裁掉
        let bw = ((cw - 3 * 8) / 4).max(56);
        let rect = Rect { left: x + 18 + (i as i32) * (bw + 8), top: cy, right: x + 18 + (i as i32) * (bw + 8) + bw, bottom: cy + 24 };
        let hov = matches!(hover, Some(k) if k == *kind);
        button(c, &rect, label, hov, (snap.ui_scale - *val).abs() < 0.01, false);
        REGIONS.with(|rs| rs.borrow_mut().push(HitRegion { rect, kind: *kind }));
    }
    cy += 34;

    c.text("启动与最小化", x + 18, cy, cw, 22, GREEN, FontKind::Bold);
    cy += 26;
    checkbox_line(c, x + 18, cy, cw, "开机自动启动", snap.autostart, hover, HitKind::CheckAutostart);
    cy += 30;
    checkbox_line(c, x + 18, cy, cw, "开机启动时最小化到托盘", snap.autostart_min, hover, HitKind::CheckAutostartMin);
    cy += 30;
    checkbox_line(c, x + 18, cy, cw, "隐藏时释放界面内存", snap.unload, hover, HitKind::CheckUnload);
    cy += 34;

    // 说明文字按内容宽度拆成两行短句：侧栏最窄时也不会被右缘裁掉
    c.text("窗口位置、缩放自动记住。", x + 18, cy, cw, 20, WEAK, FontKind::Small);
    cy += 22;
    c.text("右键托盘图标可退出程序。", x + 18, cy, cw, 20, WEAK, FontKind::Small);
    });

    // 滚出可视区的控件不应该能被点到：把内容命中区裁到可视范围内
    REGIONS.with(|rs| {
        let mut v = rs.borrow_mut();
        let mut i = region_start;
        while i < v.len() {
            let r = &mut v[i];
            r.rect.top = r.rect.top.max(view_top);
            r.rect.bottom = r.rect.bottom.min(view_top + view_h);
            if r.rect.bottom - r.rect.top > 3 { i += 1; } else { v.remove(i); }
        }
    });

    // ---- 滚动条：只有滑块，没有箭头和轨道底色 ----
    if has_sb {
        let sb_w = 10;
        let sb_x = x + w - 22;
        let (track_top, track_h) = settings_track(view_top, view_h);
        let th = thumb_height(track_h, content_h);
        let thumb_top = if max_scroll > 0 {
            track_top + (scroll as f32 / max_scroll as f32 * (track_h - th) as f32).round() as i32
        } else { track_top };
        let th_rect = Rect { left: sb_x, top: thumb_top, right: sb_x + sb_w, bottom: thumb_top + th };
        let th_hover = matches!(hover, Some(HitKind::SettingsThumbDrag));
        c.round_rect(th_rect.left, th_rect.top, th_rect.w(), th_rect.h(),
            if th_hover { rgb(0x6a, 0x8a, 0xa8) } else { rgb(0x4a, 0x62, 0x78) }, None, sb_w / 2);
        // 先压滑块再压轨道：hit_test 取第一个命中的区域，滑块优先
        REGIONS.with(|rs| {
            rs.borrow_mut().push(HitRegion { rect: th_rect, kind: HitKind::SettingsThumbDrag });
            rs.borrow_mut().push(HitRegion {
                rect: Rect { left: sb_x, top: track_top, right: sb_x + sb_w, bottom: track_top + track_h },
                kind: HitKind::SettingsTrack,
            });
        });
    }
}

fn checkbox_line(c: &Canvas, x: i32, y: i32, w: i32, label: &str, checked: bool, hover: Option<HitKind>, kind: HitKind) {
    let size = 18;
    checkbox(c, x, y + 2, size, checked);
    c.text(label, x + 26, y, w - 26, 22, if matches!(hover, Some(k) if k == kind) { C_TEXT } else { WEAK }, FontKind::Small);
    REGIONS.with(|rs| rs.borrow_mut().push(HitRegion { rect: Rect { left: x, top: y, right: x + w, bottom: y + 22 }, kind }));
}

// ---------------------------------------------------------------- 辅助

fn color_of(ch: &Channel) -> u32 {
    if let Some(hex) = &ch.color {
        if let Some(c) = parse_hex(hex) { return c; }
    }
    let palette = [
        rgb(0x33, 0xd6, 0x9a), rgb(0x24, 0xc5, 0xd9), rgb(0xa8, 0x79, 0xe8),
        rgb(0xd5, 0x91, 0xb4), rgb(0x8f, 0xb7, 0x7e), rgb(0xf3, 0xad, 0x50),
        rgb(0x9b, 0xaa, 0xb9),
    ];
    palette[(ch.index.max(0) as usize) % palette.len()]
}

/// 把 rgb() 颜色按比例压暗（f = 0.45 时约为原亮度的 45%），色相不变。
/// 注意 rgb() 是 COLORREF 布局：R 在低字节、B 在高字节。
fn dim_color(c: u32, f: f32) -> u32 {
    let r = ((c & 0xFF) as f32 * f) as u8;
    let g = (((c >> 8) & 0xFF) as f32 * f) as u8;
    let b = (((c >> 16) & 0xFF) as f32 * f) as u8;
    rgb(r, g, b)
}

fn parse_hex(s: &str) -> Option<u32> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 { return None; }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some(rgb(r, g, b))
}

fn short_label(b: &Binding) -> String {
    match b.kind.as_str() {
        "cc" => format!("cc#{}", b.number),
        "note" => format!("n{}", b.number),
        "pb" => "bend".into(),
        other => other.into(),
    }
}
