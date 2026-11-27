//! MIDI 线程：winmm 设备枚举、自动连接上次设备、10 秒热插拔轮询、CC/音符/音高轮解析、LED 反馈。

use crate::api::Cmd;
use crate::state::*;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, Instant};

type Hmidiin = *mut c_void;
type Hmidiout = *mut c_void;

const MIDI_CALLBACK_FUNCTION: u32 = 0x0003_0000;
const MIM_CLOSE: u32 = 0x03C2;
const MIM_DATA: u32 = 0x03C3;
const MIM_ERROR: u32 = 0x03C5;
const SCAN_INTERVAL: Duration = Duration::from_secs(10);
const GAIN_INTERVAL_MS: u128 = 35;

/// winmm 在设备被拔掉（或端口被关闭）时回调 MIM_CLOSE，用来发现掉线。
static DEVICE_CLOSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[repr(C)]
struct MidiInCapsW {
    w_mid: u16,
    w_pid: u16,
    v_driver_version: u32,
    sz_pname: [u16; 32],
    w_channel_mask: u16,
    dw_support: u32,
}

#[repr(C)]
struct MidiOutCapsW {
    w_mid: u16,
    w_pid: u16,
    v_driver_version: u32,
    sz_pname: [u16; 32],
    w_technology: u16,
    w_voices: u16,
    w_notes: u16,
    w_channel_mask: u16,
    dw_support: u32,
}

#[link(name = "winmm")]
extern "system" {
    fn midiInGetNumDevs() -> u32;
    fn midiInGetDevCapsW(id: usize, caps: *mut MidiInCapsW, size: u32) -> u32;
    fn midiInOpen(handle: *mut Hmidiin, id: u32, cb: usize, instance: usize, flags: u32) -> u32;
    fn midiInStart(h: Hmidiin) -> u32;
    fn midiInReset(h: Hmidiin) -> u32;
    fn midiInClose(h: Hmidiin) -> u32;

    fn midiOutGetNumDevs() -> u32;
    fn midiOutGetDevCapsW(id: usize, caps: *mut MidiOutCapsW, size: u32) -> u32;
    fn midiOutOpen(handle: *mut Hmidiout, id: u32, cb: usize, instance: usize, flags: u32) -> u32;
    fn midiOutClose(h: Hmidiout) -> u32;
    fn midiOutShortMsg(h: Hmidiout, msg: u32) -> u32;
}

// ---------------------------------------------------------------- 回调与队列

fn queue() -> &'static Mutex<Vec<(u8, u8, u8)>> {
    static Q: OnceLock<Mutex<Vec<(u8, u8, u8)>>> = OnceLock::new();
    Q.get_or_init(|| Mutex::new(Vec::new()))
}

/// MIDI 线程的唤醒器：有消息、或界面要改设备时立刻醒来，其余时间睡着。
fn wake() -> &'static (Mutex<u64>, std::sync::Condvar) {
    static W: OnceLock<(Mutex<u64>, std::sync::Condvar)> = OnceLock::new();
    W.get_or_init(|| (Mutex::new(0), std::sync::Condvar::new()))
}

fn notify_worker() {
    let (lock, cvar) = wake();
    let mut gen = lock.lock().unwrap();
    *gen = gen.wrapping_add(1);
    cvar.notify_one();
}

/// 等到有活干，或最多等 `timeout`。
fn wait_for_work(timeout: Duration) {
    let (lock, cvar) = wake();
    let guard = lock.lock().unwrap();
    let _ = cvar.wait_timeout(guard, timeout);
}

fn repaint_slot() -> &'static Mutex<Option<Repaint>> {
    static R: OnceLock<Mutex<Option<Repaint>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(None))
}

fn wake_ui() {
    if let Ok(slot) = repaint_slot().lock() {
        if let Some(r) = slot.as_ref() {
            r();
        }
    }
}

/// 界面/托盘改了设备相关的请求字段后调用，叫醒 MIDI 线程去处理。
pub fn kick() {
    notify_worker();
}

fn debug_enabled() -> bool {
    static DEBUG: OnceLock<bool> = OnceLock::new();
    *DEBUG.get_or_init(|| std::env::var_os("AMC_DEBUG").is_some())
}

extern "system" fn on_midi(_handle: Hmidiin, msg: u32, _instance: usize, p1: usize, _p2: usize) {
    if msg == MIM_CLOSE || msg == MIM_ERROR {
        DEVICE_CLOSED.store(true, std::sync::atomic::Ordering::SeqCst);
        notify_worker();
        return;
    }
    if msg != MIM_DATA {
        return;
    }
    let status = (p1 & 0xFF) as u8;
    let d1 = ((p1 >> 8) & 0xFF) as u8;
    let d2 = ((p1 >> 16) & 0xFF) as u8;
    if let Ok(mut q) = queue().lock() {
        if q.len() < 256 {
            q.push((status, d1, d2));
        }
    }
    notify_worker();
}

// ---------------------------------------------------------------- 设备枚举

fn caps_name(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

pub fn enumerate_inputs() -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let n = midiInGetNumDevs();
        for i in 0..n {
            let mut caps: MidiInCapsW = std::mem::zeroed();
            let rc = midiInGetDevCapsW(
                i as usize,
                &mut caps,
                std::mem::size_of::<MidiInCapsW>() as u32,
            );
            if rc == 0 {
                out.push(caps_name(&caps.sz_pname));
            }
        }
    }
    out
}

pub fn enumerate_outputs() -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let n = midiOutGetNumDevs();
        for i in 0..n {
            let mut caps: MidiOutCapsW = std::mem::zeroed();
            let rc = midiOutGetDevCapsW(
                i as usize,
                &mut caps,
                std::mem::size_of::<MidiOutCapsW>() as u32,
            );
            if rc == 0 {
                out.push(caps_name(&caps.sz_pname));
            }
        }
    }
    out
}

// ---------------------------------------------------------------- 线程

struct Worker {
    in_h: Option<Hmidiin>,
    out_h: Option<Hmidiout>,
    in_name: Option<String>,
    out_name: Option<String>,
    next_scan: Instant,
    mute_gate: HashMap<String, u8>,
    last_gain_send: HashMap<String, Instant>,
    /// 自己关闭端口时忽略随之而来的 MIM_CLOSE
    ignore_close_until: Instant,
}

pub fn spawn(shared: Shared, tx: mpsc::Sender<Cmd>, repaint: Repaint) {
    *repaint_slot().lock().unwrap() = Some(repaint);
    std::thread::spawn(move || {
        let mut worker = Worker {
            in_h: None,
            out_h: None,
            in_name: None,
            out_name: None,
            next_scan: Instant::now(),
            mute_gate: HashMap::new(),
            last_gain_send: HashMap::new(),
            ignore_close_until: Instant::now(),
        };
        loop {
            let events: Vec<(u8, u8, u8)> = {
                let mut q = queue().lock().unwrap();
                std::mem::take(&mut *q)
            };
            let had_events = !events.is_empty();
            for (status, d1, d2) in events {
                worker.on_message(status, d1, d2, &shared, &tx);
            }
            let (busy, sleep_ms) = worker.tick(&shared, &tx);

            // 有活就短睡继续；否则真正睡着，等 MIDI 消息 / 界面请求叫醒。
            if busy || had_events {
                std::thread::sleep(Duration::from_millis(sleep_ms));
            } else {
                wait_for_work(Duration::from_millis(500));
            }
        }
    });
}

impl Worker {
    /// 处理一轮待办，返回 (是否还有活要干, 建议的睡眠毫秒数)。
    fn tick(&mut self, shared: &Shared, tx: &mpsc::Sender<Cmd>) -> (bool, u64) {
        let mut busy = false;
        let mut sleep_ms = 4u64;

        // 音量下发节流（每通道最快 35ms 一次）
        let (due, next_wait) = {
            let mut st = shared.lock().unwrap();
            let mut keep: Vec<(String, f32, Instant)> = Vec::new();
            let mut send: Vec<(String, f32)> = Vec::new();
            let mut soonest = GAIN_INTERVAL_MS;
            for (id, db, at) in st.pending_gain.drain(..) {
                let elapsed = self
                    .last_gain_send
                    .get(&id)
                    .map(|t| t.elapsed().as_millis())
                    .unwrap_or(u128::MAX);
                if elapsed >= GAIN_INTERVAL_MS {
                    send.push((id, db));
                } else {
                    let wait = GAIN_INTERVAL_MS - elapsed;
                    if wait < soonest {
                        soonest = wait;
                    }
                    keep.push((id, db, at));
                }
            }
            st.pending_gain = keep;
            let has_left = !st.pending_gain.is_empty();
            (send, if has_left { soonest as u64 } else { 0 })
        };
        for (id, db) in due {
            self.last_gain_send.insert(id.clone(), Instant::now());
            let _ = tx.send(Cmd::Gain(id, db));
            busy = true;
        }
        // 还有被节流的音量排队：等节流窗口到期再处理，不要 4ms 空转
        if next_wait > 0 {
            return (true, next_wait.max(2));
        }

        // 掉线：winmm 回调 MIM_CLOSE（设备被拔掉或端口失效）
        if DEVICE_CLOSED.swap(false, std::sync::atomic::Ordering::SeqCst)
            && Instant::now() >= self.ignore_close_until
        {
            if let Some(name) = self.in_name.clone() {
                self.close_input();
                let mut st = shared.lock().unwrap();
                st.open_input = None;
                st.next_scan_in = 0;
                st.log(format!("MIDI 输入已断开：{name}，开始每 10 秒检测它是否回来"));
                drop(st);
                self.next_scan = Instant::now();
                wake_ui();
                busy = true;
            }
        }

        // 界面请求：手动选择 / 断开设备，随时生效
        let (req_open, req_close, req_out) = {
            let mut st = shared.lock().unwrap();
            (
                st.request_open.take(),
                std::mem::take(&mut st.request_close),
                st.request_output.take(),
            )
        };
        if req_close {
            self.close_input();
            let mut st = shared.lock().unwrap();
            st.open_input = None;
            st.settings.last_input = None;
            let dir = st.data_dir.clone();
            let _ = save_settings(&dir, &st.settings);
            st.log("已手动断开 MIDI 输入（不会自动重连，直到你在设备列表里再选一个）");
            drop(st);
            wake_ui();
            busy = true;
        }
        if let Some(name) = req_open {
            let ins = enumerate_inputs();
            if ins.iter().any(|n| n == &name) {
                self.open_input(&name, &ins, shared);
            } else {
                shared.lock().unwrap().midi_note = format!("找不到 MIDI 输入：{name}");
            }
            let mut st = shared.lock().unwrap();
            st.midi_inputs = ins;
            st.open_input = self.in_name.clone();
            drop(st);
            wake_ui();
            busy = true;
        }
        if let Some(name) = req_out {
            let outs = enumerate_outputs();
            if outs.iter().any(|n| n == &name) {
                self.open_output(&name, &outs, shared);
            }
            let mut st = shared.lock().unwrap();
            st.midi_outputs = outs;
            st.open_output = self.out_name.clone();
            drop(st);
            wake_ui();
            busy = true;
        }

        // 只在「未连接」时每 10 秒检测一次用户设定的设备是否可用
        if self.in_h.is_none() {
            let force = { shared.lock().unwrap().next_scan_in == 0 };
            if force || Instant::now() >= self.next_scan {
                self.scan(shared);
                self.next_scan = Instant::now() + SCAN_INTERVAL;
                shared.lock().unwrap().next_scan_in = SCAN_INTERVAL.as_secs() as u32;
                busy = true;
            } else {
                // 仅刷新界面上的倒计时数字，不算「有活要干」，否则线程会空转
                let remain = self
                    .next_scan
                    .saturating_duration_since(Instant::now())
                    .as_secs() as u32;
                let changed = {
                    let mut st = shared.lock().unwrap();
                    if st.next_scan_in != remain {
                        st.next_scan_in = remain;
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    wake_ui();
                }
            }
        } else {
            let mut st = shared.lock().unwrap();
            if st.next_scan_in != 0 {
                st.next_scan_in = 0;
            }
        }

        if busy {
            sleep_ms = 4;
        }
        (busy, sleep_ms)
    }

    /// 未连接时：检测上次选定的设备是否出现，出现就自动连上。
    fn scan(&mut self, shared: &Shared) {
        let ins = enumerate_inputs();
        let outs = enumerate_outputs();

        if let Some(name) = self.out_name.clone() {
            if !outs.iter().any(|n| n == &name) {
                self.close_output();
            }
        }

        let (last_input, last_output) = {
            let st = shared.lock().unwrap();
            (st.settings.last_input.clone(), st.settings.last_output.clone())
        };

        if let Some(name) = last_input {
            if ins.iter().any(|n| n == &name) {
                if self.in_h.is_none() {
                    self.open_input(&name, &ins, shared);
                }
            } else {
                let mut st = shared.lock().unwrap();
                let note = format!("等待 MIDI 设备：{name}");
                if st.midi_note != note {
                    st.midi_note = note;
                }
            }
        }

        // 输出设备（用于 LED 反馈）
        if self.out_h.is_none() {
            let want = last_output
                .filter(|n| outs.iter().any(|x| x == n))
                .or_else(|| {
                    self.in_name
                        .clone()
                        .filter(|n| outs.iter().any(|x| x == n))
                });
            if let Some(name) = want {
                if outs.iter().any(|n| n == &name) {
                    self.open_output(&name, &outs, shared);
                }
            }
        }

        {
            let mut st = shared.lock().unwrap();
            st.midi_inputs = ins;
            st.midi_outputs = outs;
            st.open_input = self.in_name.clone();
            st.open_output = self.out_name.clone();
        }
        wake_ui();
    }

    fn open_input(&mut self, name: &str, list: &[String], shared: &Shared) -> bool {
        self.close_input();
        let Some(index) = list.iter().position(|n| n == name) else {
            shared.lock().unwrap().midi_note = format!("找不到 MIDI 输入：{name}");
            return false;
        };
        let mut handle: Hmidiin = std::ptr::null_mut();
        let rc = unsafe {
            midiInOpen(
                &mut handle,
                index as u32,
                on_midi as *const () as usize,
                0,
                MIDI_CALLBACK_FUNCTION,
            )
        };
        if rc != 0 {
            shared
                .lock()
                .unwrap()
                .log(format!("打开 MIDI 输入失败：{name}（错误码 {rc}）"));
            return false;
        }
        if unsafe { midiInStart(handle) } != 0 {
            unsafe { midiInClose(handle) };
            shared
                .lock()
                .unwrap()
                .log(format!("启动 MIDI 输入失败：{name}"));
            return false;
        }
        self.in_h = Some(handle);
        self.in_name = Some(name.to_string());
        {
            let mut st = shared.lock().unwrap();
            st.midi_note.clear();
            st.settings.last_input = Some(name.to_string());
            let dir = st.data_dir.clone();
            let _ = save_settings(&dir, &st.settings);
            st.log(format!("已连接 MIDI 输入：{name}"));
        }
        wake_ui();
        true
    }

    fn close_input(&mut self) {
        if let Some(h) = self.in_h.take() {
            DEVICE_CLOSED.store(false, std::sync::atomic::Ordering::SeqCst);
            unsafe {
                midiInReset(h);
                midiInClose(h);
            }
            // 自己关闭端口时 winmm 也会回调 MIM_CLOSE，短时间内忽略
            self.ignore_close_until = Instant::now() + Duration::from_millis(400);
        }
        self.in_name = None;
    }

    fn open_output(&mut self, name: &str, list: &[String], shared: &Shared) {
        self.close_output();
        let Some(index) = list.iter().position(|n| n == name) else {
            return;
        };
        let mut handle: Hmidiout = std::ptr::null_mut();
        let rc = unsafe { midiOutOpen(&mut handle, index as u32, 0, 0, 0) };
        if rc != 0 {
            shared
                .lock()
                .unwrap()
                .log(format!("打开 MIDI 输出失败：{name}（错误码 {rc}）"));
            return;
        }
        self.out_h = Some(handle);
        self.out_name = Some(name.to_string());
        {
            let mut st = shared.lock().unwrap();
            st.settings.last_output = Some(name.to_string());
            let dir = st.data_dir.clone();
            let _ = save_settings(&dir, &st.settings);
            st.log(format!("已连接 MIDI 输出（LED 反馈）：{name}"));
        }
    }

    fn close_output(&mut self) {
        if let Some(h) = self.out_h.take() {
            unsafe { midiOutClose(h) };
        }
        self.out_name = None;
    }

    fn send_led(
        &mut self,
        shared: &Shared,
        channel_id: &str,
        param: ParamKind,
        binding: &Binding,
        msg_ch: u8,
    ) {
        if param != ParamKind::Mute || binding.kind != "note" {
            return;
        }
        let Some(h) = self.out_h else { return };
        let muted = shared
            .lock()
            .unwrap()
            .channel(channel_id)
            .map(|c| c.mute)
            .unwrap_or(false);
        let ch = if binding.channel == 0 {
            msg_ch.max(1)
        } else {
            binding.channel
        };
        let status = 0x90u32 | ((ch.saturating_sub(1)) as u32 & 0x0F);
        let velocity = if muted { 127u32 } else { 0 };
        let msg = status | ((binding.number as u32) << 8) | (velocity << 16);
        unsafe {
            midiOutShortMsg(h, msg);
        }
    }

    fn on_message(&mut self, status: u8, d1: u8, d2: u8, shared: &Shared, tx: &mpsc::Sender<Cmd>) {
        let kind = status & 0xF0;
        if d1 >= 128 || d2 >= 128 {
            return;
        }
        if debug_enabled() {
            shared
                .lock()
                .unwrap()
                .log(format!("MIDI 收到：{status:02X}h {d1} {d2}"));
        }
        let msg_ch = (status & 0x0F) + 1;
        let value14: u32 = if kind == 0xE0 {
            (d1 as u32) | ((d2 as u32) << 7)
        } else {
            d2 as u32
        };

        // ---- 学习模式：下一条消息就是绑定信号 ----
        let learning = shared.lock().unwrap().learning.clone();
        if let Some((channel_id, param)) = learning {
            let (bkind, number) = match kind {
                0xE0 => ("pb".to_string(), 0u8),
                0xB0 => ("cc".to_string(), d1),
                0x90 if d2 > 0 => ("note".to_string(), d1),
                _ => return,
            };
            let binding = Binding {
                kind: bkind,
                channel: msg_ch,
                number,
                mode: "switch".to_string(),
            };
            {
                let mut st = shared.lock().unwrap();
                st.settings
                    .bindings
                    .insert(bkey(&channel_id, param), binding.clone());
                st.learning = None;
                let name = st
                    .channel(&channel_id)
                    .map(|c| c.title().to_string())
                    .unwrap_or_default();
                let dir = st.data_dir.clone();
                let _ = save_settings(&dir, &st.settings);
                st.log(format!(
                    "已绑定 {name} · {} → {}",
                    param.label(),
                    binding.label()
                ));
            }
            self.send_led(shared, &channel_id, param, &binding, msg_ch);
            wake_ui();
            return;
        }

        // ---- 匹配已有绑定 ----
        let bindings: Vec<(String, Binding)> = shared
            .lock()
            .unwrap()
            .settings
            .bindings
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();

        for (key, binding) in bindings {
            if !binding.matches(status, d1) {
                continue;
            }
            let Some((channel_id, pname)) = key.split_once('|') else {
                continue;
            };
            let channel_id = channel_id.to_string();
            let param = if pname == "gain" {
                ParamKind::Gain
            } else {
                ParamKind::Mute
            };

            match param {
                ParamKind::Gain => {
                    let t = if binding.kind == "pb" {
                        value14 as f32 / 16383.0
                    } else {
                        d2 as f32 / 127.0
                    };
                    let top = {
                        let st = shared.lock().unwrap();
                        if st.settings.fader_max_0db {
                            0.0
                        } else {
                            GAIN_MAX
                        }
                    };
                    let db = t_to_db(t, top);
                    {
                        let mut st = shared.lock().unwrap();
                        if let Some(c) = st.channel_mut(&channel_id) {
                            c.gain_db = db;
                        }
                        st.pending_gain.push((channel_id.clone(), db, Instant::now()));
                    }
                    wake_ui();
                }
                ParamKind::Mute => {
                    let level = d2;
                    let current = shared
                        .lock()
                        .unwrap()
                        .channel(&channel_id)
                        .map(|c| c.mute)
                        .unwrap_or(false);
                    // switch：值本身就是开/关（自锁型按钮，不会出现「按两下才切换」）
                    // press ：每次按下（上升沿）切换一次（点动型按钮）
                    let target: Option<bool> = if binding.is_press() {
                        let prev = self.mute_gate.get(&key).copied().unwrap_or(0);
                        self.mute_gate.insert(key.clone(), level);
                        if prev < 64 && level >= 64 {
                            Some(!current)
                        } else {
                            None
                        }
                    } else {
                        Some(level >= 64)
                    };
                    if let Some(want) = target {
                        let mut changed = false;
                        {
                            let mut st = shared.lock().unwrap();
                            if let Some(c) = st.channel_mut(&channel_id) {
                                if c.mute != want {
                                    c.mute = want;
                                    changed = true;
                                }
                            }
                        }
                        if changed {
                            let _ = tx.send(Cmd::Mute(channel_id.clone(), want));
                            self.send_led(shared, &channel_id, param, &binding, msg_ch);
                            wake_ui();
                        }
                    }
                }
            }

            let desc = match binding.kind.as_str() {
                "pb" => format!("音高轮 ch{msg_ch} = {value14}"),
                "cc" => format!("CC#{} ch{msg_ch} = {}", d1, d2),
                _ => format!("音符 {} ch{msg_ch} 力度 {}", d1, d2),
            };
            shared.lock().unwrap().activity = desc;
        }
    }
}
