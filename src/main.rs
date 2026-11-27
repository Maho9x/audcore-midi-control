#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! 声核 MIDI 控制 —— 纯 Win32 重写版。
//!
//! 架构（弃用 eframe 的根本原因）：
//! - 主窗口：原生 Win32 类，隐藏 = DestroyWindow，显示 = CreateWindowExW 重建；无状态残留。
//! - 托盘：常驻隐藏窗口，与主窗口共用 GetMessageW 消息循环；主窗口销毁后消息泵照常运转。
//! - 后台：API 线程(WebSocket) / MIDI 线程(winmm) 均无 UI 依赖，靠 PostMessage 请求重绘。
//! - 隐藏后无任何可见窗口、GetMessage 阻塞 → CPU 0%、任务管理器归为「后台进程」。

mod api;
mod app;
mod midi;
mod paint;
mod platform;
mod state;
mod tray;
mod ui;
mod win32;
mod ws;

use crate::win32::*;
use std::sync::mpsc;

fn main() {
    // 诊断兜底：任何 panic 都写进 app.log，避免静默退出查不到原因。
    {
        let dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|p| p.join("data")));
        std::panic::set_hook(Box::new(move |info| {
            let line = format!("[PANIC] {info} @ {}", std::thread::current().name().unwrap_or("?"));
            eprintln!("{line}");
            if let Some(dir) = &dir {
                let _ = std::fs::create_dir_all(dir);
                state::append_log(&dir.join("app.log"), &line);
            }
        }));
    }

    app::set_dpi_awareness();

    // 单实例：已有进程在跑 → 请它显示窗口，本实例退出。
    if !platform::single_instance("Local\\audcore-midi-control") {
        tray::show_existing();
        return;
    }

    let dir = state::data_dir();
    let _ = std::fs::create_dir_all(&dir);

    let settings = state::load_settings(&dir);
    let token = state::load_token(&dir);
    let start_minimized = std::env::args().any(|a| a == "--minimized" || a == "-m");

    let mut st = state::App::new(dir.clone());
    st.settings = settings.clone();
    st.token = token;
    st.autostart = platform::autostart_enabled();
    st.midi_inputs = midi::enumerate_inputs();
    st.midi_outputs = midi::enumerate_outputs();
    let (inputs, outputs) = (st.midi_inputs.len(), st.midi_outputs.len());
    st.log(format!("程序启动：{inputs} 个 MIDI 输入 / {outputs} 个输出"));
    st.log(format!("声核 API：{}", st.settings.addr));
    let shared: state::Shared = std::sync::Arc::new(std::sync::Mutex::new(st));

    // 开机自启项与设置保持一致
    match platform::set_autostart(settings.autostart, settings.autostart_minimized) {
        Ok(()) if settings.autostart => {
            shared.lock().unwrap().log("已同步开机自启项（HKCU Run）");
        }
        Ok(()) => {}
        Err(e) => shared.lock().unwrap().log(format!("同步开机自启失败：{e}")),
    }

    let (tx, rx) = mpsc::channel::<api::Cmd>();
    let repaint = app::repaint_callback();
    app::init(shared.clone(), tx.clone());

    // 注册窗口类与托盘
    if !app::register_main_class() {
        shared.lock().unwrap().log("注册主窗口类失败");
        return;
    }
    if tray::register_and_create().is_none() {
        shared.lock().unwrap().log("创建托盘窗口失败");
        return;
    }

    // 启动后台线程（完全不依赖 UI，窗口销毁重建期间持续工作）
    api::spawn(shared.clone(), rx, repaint.clone());
    midi::spawn(shared.clone(), tx.clone(), repaint.clone());
    shared.lock().unwrap().log("后台线程已启动");

    // 首窗：--minimized 时不建主窗口，只留托盘
    if !start_minimized {
        app::show_window();
    } else {
        shared.lock().unwrap().log("以最小化方式启动：仅在托盘运行");
    }

    // 主消息循环：隐藏主窗口后托盘窗口仍在 → GetMessage 阻塞（0% CPU）。
    let mut msg = MsgW::default();
    loop {
        let rc = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
        if rc <= 0 {
            break;
        }
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if shared.lock().unwrap().quit {
            break;
        }
    }

    // 清理
    unsafe {
        if let Some(h) = app::main_hwnd() {
            if IsWindow(h) != 0 { DestroyWindow(h); }
        }
    }
    shared.lock().unwrap().log("程序退出");
}
