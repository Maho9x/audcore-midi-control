//! 共享状态、配置与绑定模型。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub type Shared = Arc<Mutex<App>>;
pub type Repaint = Arc<dyn Fn() + Send + Sync>;

// ---------------------------------------------------------------- 声核通道

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Channel {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub index: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default)]
    pub mute: bool,
    #[serde(default)]
    pub visual_index: i64,
}

impl Channel {
    pub fn title(&self) -> &str {
        if self.display_name.trim().is_empty() {
            &self.name
        } else {
            &self.display_name
        }
    }
}/// 声核可用音量范围：-60 ~ +12 dB。
/// -60 dB 是推子最底部（有效最小音量）；更低的值已超出声核实际音量范围。
pub const GAIN_MIN: f32 = -60.0;
pub const GAIN_MAX: f32 = 12.0;

/// 推子位置（0 = 最底 -60 dB，1 = 最顶 top dB）→ dB。
/// `top` 是通道上限：默认 +12 dB，开启「通道上限 0dB」时为 0 dB。
/// **线性均分**：整条轨道把 (top - GAIN_MIN) dB 均匀分配，不存在分段曲线，
/// 因此任何 dB 差值在任何窗口高度下都对应成比例的位移。
pub fn t_to_db(t: f32, top: f32) -> f32 {
    let top = top.max(GAIN_MIN + 1.0);
    GAIN_MIN + t.clamp(0.0, 1.0) * (top - GAIN_MIN)
}

/// dB → 推子位置（0 = 最底，1 = 最顶），与 t_to_db 严格互逆。
pub fn db_to_t(db: f32, top: f32) -> f32 {
    let top = top.max(GAIN_MIN + 1.0);
    ((db.clamp(GAIN_MIN, top) - GAIN_MIN) / (top - GAIN_MIN)).clamp(0.0, 1.0)
}

// ---------------------------------------------------------------- 连接状态

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ConnState {
    #[default]
    Down,
    Connecting,
    Pending,
    Ready,
}

// ---------------------------------------------------------------- 绑定

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum ParamKind {
    Gain,
    Mute,
}

impl ParamKind {
    pub fn key(&self) -> &'static str {
        match self {
            ParamKind::Gain => "gain",
            ParamKind::Mute => "mute",
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            ParamKind::Gain => "音量",
            ParamKind::Mute => "静音",
        }
    }
}

/// kind: "cc" / "note" / "pb"（音高轮，14 位）
/// mode: 仅静音用——"switch" 值≥64 即视为静音开（自锁按钮）；
///       "press" 每次按下（上升沿）切换一次（点动按钮）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Binding {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub channel: u8, // 1..=16，0 表示任意
    #[serde(default)]
    pub number: u8,
    #[serde(default = "def_mute_mode")]
    pub mode: String,
}

fn def_mute_mode() -> String {
    "switch".to_string()
}

impl Binding {
    pub fn is_press(&self) -> bool {
        self.mode == "press"
    }

    pub fn label(&self) -> String {
        let ch = if self.channel == 0 {
            "任意通道".to_string()
        } else {
            format!("通道 {}", self.channel)
        };
        match self.kind.as_str() {
            "cc" => format!("CC #{} / {}", self.number, ch),
            "note" => format!("音符 {} / {}", self.number, ch),
            "pb" => format!("推子(音高轮) / {}", ch),
            other => format!("{} #{} / {}", other, self.number, ch),
        }
    }

    pub fn matches(&self, status: u8, data1: u8) -> bool {
        let msg_ch = (status & 0x0F) + 1;
        if self.channel != 0 && self.channel != msg_ch {
            return false;
        }
        match self.kind.as_str() {
            "cc" => status & 0xF0 == 0xB0 && data1 == self.number,
            "note" => status & 0xF0 == 0x90 && data1 == self.number,
            "pb" => status & 0xF0 == 0xE0,
            _ => false,
        }
    }
}

pub fn bkey(channel_id: &str, param: ParamKind) -> String {
    format!("{}|{}", channel_id, param.key())
}

/// 两份通道列表在界面可见范围内是否一致（用来跳过无意义的重绘）。
pub fn same_channels(a: &[Channel], b: &[Channel]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b.iter()).all(|(x, y)| {
        x.id == y.id
            && x.gain_db == y.gain_db
            && x.mute == y.mute
            && x.color == y.color
            && x.title() == y.title()
            && x.visual_index == y.visual_index
            && x.index == y.index
    })
}

// ---------------------------------------------------------------- 配置

fn def_addr() -> String {
    "127.0.0.1:38533".to_string()
}
fn def_app() -> String {
    "audcore-midi-bridge".to_string()
}
fn def_true() -> bool {
    true
}
fn def_one() -> f32 {
    1.0
}
fn def_panel_width() -> i32 {
    408
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settings {
    /// 声核本地 API 地址（不含 ws:// 与 /api/v1）
    #[serde(default = "def_addr")]
    pub addr: String,
    /// 连接名，必须与声核「API 连接管理」里授权的名称一致
    #[serde(default = "def_app")]
    pub app_name: String,
    #[serde(default)]
    pub last_input: Option<String>,
    #[serde(default)]
    pub last_output: Option<String>,
    #[serde(default)]
    pub bindings: BTreeMap<String, Binding>,
    #[serde(default = "def_true")]
    pub unload_on_minimize: bool,
    /// 开机自启（HKCU Run）
    #[serde(default)]
    pub autostart: bool,
    /// 开机自启时最小化到任务栏
    #[serde(default)]
    pub autostart_minimized: bool,
    /// 声核通道上限设为 0 dB 时勾上，推子刻度随之变化
    #[serde(default)]
    pub fader_max_0db: bool,
    /// 关闭窗口时最小化到托盘（否则退出程序）
    #[serde(default, alias = "close_to_taskbar")]
    pub close_to_tray: bool,
    /// 上次窗口位置与尺寸：x, y, w, h
    #[serde(default)]
    pub window: Option<[f32; 4]>,
    /// 界面缩放：1.0 / 1.25 / 1.5 / 2.0
    #[serde(default = "def_one")]
    pub ui_scale: f32,
    /// 右侧栏宽度（逻辑像素，可拖动调整）
    #[serde(default = "def_panel_width")]
    pub panel_width: i32,
    /// 右侧栏是否收起（标题栏按钮切换，收起后通道区占满宽度）
    #[serde(default)]
    pub panel_collapsed: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            addr: def_addr(),
            app_name: def_app(),
            last_input: None,
            last_output: None,
            bindings: BTreeMap::new(),
            unload_on_minimize: true,
            autostart: false,
            autostart_minimized: false,
            fader_max_0db: false,
            close_to_tray: false,
            window: None,
            ui_scale: 1.0,
            panel_width: def_panel_width(),
            panel_collapsed: false,
        }
    }
}

// ---------------------------------------------------------------- 共享状态

pub struct App {
    pub channels: Vec<Channel>,
    pub conn: ConnState,
    pub version: String,
    pub midi_inputs: Vec<String>,
    pub midi_outputs: Vec<String>,
    pub open_input: Option<String>,
    pub open_output: Option<String>,
    pub activity: String,
    pub learning: Option<(String, ParamKind)>,
    /// 上一条日志正文（只用于压制连续重复的输出，日志本体写 data/app.log）
    last_log: String,
    pub settings: Settings,
    /// 待发送的音量（通道 id -> dB），由 MIDI 线程定时冲刷给 API 线程
    pub pending_gain: Vec<(String, f32, Instant)>,
    pub next_scan_in: u32,
    pub autostart: bool,
    pub data_dir: PathBuf,
    pub token: Option<String>,
    /// 扫描/连接失败原因，界面上提示
    pub midi_note: String,
    /// 界面请求打开某个输入设备（按名称）
    pub request_open: Option<String>,
    /// 界面请求打开某个输出设备（LED 反馈用）
    pub request_output: Option<String>,
    /// 界面请求断开当前输入设备
    pub request_close: bool,
    /// 托盘菜单点了退出
    pub quit: bool,
    /// 授权失效 / 被拒绝：暂停自动重连，等用户在界面点「重新连接」
    pub needs_authorization: bool,
    /// 界面请求立即重试连接
    pub retry_now: bool,
}

impl App {
    pub fn new(data_dir: PathBuf) -> App {
        App {
            channels: Vec::new(),
            conn: ConnState::Down,
            version: String::new(),
            midi_inputs: Vec::new(),
            midi_outputs: Vec::new(),
            open_input: None,
            open_output: None,
            activity: String::new(),
            learning: None,
            last_log: String::new(),
            settings: Settings::default(),
            pending_gain: Vec::new(),
            next_scan_in: 0,
            autostart: false,
            data_dir,
            token: None,
            midi_note: String::new(),
            request_open: None,
            request_output: None,
            request_close: false,
            quit: false,
            needs_authorization: false,
            retry_now: false,
        }
    }

    pub fn log(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        if self.last_log == msg {
            return; // 连续重复的日志不刷屏
        }
        self.last_log = msg.clone();
        let line = format!("[{}] {msg}", crate::platform::hms());
        append_log(&self.data_dir.join("app.log"), &line);
    }

    pub fn channel(&self, id: &str) -> Option<&Channel> {
        self.channels.iter().find(|c| c.id == id)
    }

    pub fn channel_mut(&mut self, id: &str) -> Option<&mut Channel> {
        self.channels.iter_mut().find(|c| c.id == id)
    }

    /// 用声核推送的通道覆盖本地（保留正在拖动推子的通道的本地值）。
    /// 返回「界面需要重绘吗」：声核 10Hz 推送里多数是同值重复，不必重绘。
    pub fn apply_channel(&mut self, incoming: Channel) -> bool {
        let busy = self
            .pending_gain
            .iter()
            .any(|(id, _, at)| id == &incoming.id && at.elapsed().as_millis() < 400);
        match self.channel_mut(&incoming.id) {
            Some(existing) => {
                let local_gain = existing.gain_db;
                let differs = existing.gain_db != incoming.gain_db
                    || existing.mute != incoming.mute
                    || existing.title() != incoming.title()
                    || existing.color != incoming.color
                    || existing.visual_index != incoming.visual_index
                    || existing.index != incoming.index;
                *existing = incoming;
                if busy {
                    // 正在拖动的通道保留本地值，避免推子回跳
                    existing.gain_db = local_gain;
                    return false;
                }
                // 重排顺序（visual_index 可能变了）
                self.sort_channels();
                differs
            }
            None => {
                self.channels.push(incoming);
                self.sort_channels();
                true
            }
        }
    }

    pub fn sort_channels(&mut self) {
        self.channels.sort_by(|a, b| {
            a.visual_index
                .cmp(&b.visual_index)
                .then(a.index.cmp(&b.index))
        });
    }
}

// ---------------------------------------------------------------- 存取

pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn data_dir() -> PathBuf {
    exe_dir().join("data")
}

pub fn append_log(path: &PathBuf, line: &str) {
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{line}");
    }
}

pub fn load_settings(dir: &PathBuf) -> Settings {
    let path = dir.join("settings.json");
    match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str::<Settings>(text.trim_start_matches('\u{feff}')).unwrap_or_default(),
        Err(_) => Settings::default(),
    }
}

pub fn save_settings(dir: &PathBuf, settings: &Settings) -> std::io::Result<()> {
    let path = dir.join("settings.json");
    let text = serde_json::to_string_pretty(settings).unwrap_or_else(|_| "{}".into());
    fs::write(path, text)
}

pub fn load_token(dir: &PathBuf) -> Option<String> {
    let own = dir.join("credential.txt");
    if let Ok(t) = fs::read_to_string(&own) {
        let t = t.trim().trim_start_matches('\u{feff}').to_string();
        if !t.is_empty() {
            return Some(t);
        }
    }
    // 首次运行时沿用上一级 .audcore-bridge 里的授权凭证（只读原文件，不改动它）
    let legacy = exe_dir()
        .join("..")
        .join(".audcore-bridge")
        .join("credential.txt");
    if let Ok(t) = fs::read_to_string(&legacy) {
        let t = t.trim().to_string();
        if !t.is_empty() {
            let _ = fs::write(&own, &t);
            return Some(t);
        }
    }
    None
}

pub fn save_token(dir: &PathBuf, token: &str) {
    let _ = fs::write(dir.join("credential.txt"), token);
}

pub fn drop_token(dir: &PathBuf) {
    let _ = fs::remove_file(dir.join("credential.txt"));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-4, "{a} != {b}");
    }

    #[test]
    fn fader_scale_is_linear_and_bottom_is_minus_60() {
        for top in [0.0f32, GAIN_MAX] {
            // 推子最底部恒为 -60 dB（声核有效音量下限），最顶部为通道上限
            approx(t_to_db(0.0, top), -60.0);
            approx(t_to_db(0.0, top), GAIN_MIN);
            approx(t_to_db(1.0, top), top);
            // 线性均分：中点正好是上下限的中点
            approx(t_to_db(0.5, top), (GAIN_MIN + top) / 2.0);
            // 任意位置每 1 dB 的位移都相同（不存在分段曲线 / 顶端平坦区）
            let d1 = db_to_t(0.0, top) - db_to_t(-1.0, top);
            let d2 = db_to_t(-30.0, top) - db_to_t(-31.0, top);
            let d3 = db_to_t(-59.0, top) - db_to_t(-60.0, top);
            approx(d1, d2);
            approx(d2, d3);
            assert!(d1 > 0.0, "top range must not be flat");
            // -4.9 dB 与 0 dB 之间必须有可见位移
            assert!(db_to_t(0.0, top) - db_to_t(-4.9, top) > 0.06);
            // 两个函数严格互逆
            for t in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
                approx(db_to_t(t_to_db(t, top), top), t);
            }
            // 超出声核范围的值被夹到 -60 dB，推子停在最底部
            approx(db_to_t(-90.0, top), 0.0);
        }
    }
}
