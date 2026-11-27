//! 声核本地 API 客户端线程：连接、授权、订阅 /channels、下发 gain_db / mute。

use crate::state::*;
use crate::ws::{ReadEvent, WebSocket};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub enum Cmd {
    Gain(String, f32),
    Mute(String, bool),
    Refresh,
}

/// 读线程 → 会话线程的消息
enum Incoming {
    Text(String),
    Closed(String),
}

pub fn spawn(shared: Shared, rx: mpsc::Receiver<Cmd>, repaint: Repaint) {
    std::thread::spawn(move || {
        // 重连退避：2s → 4s → 8s → … 上限 60s。
        // 绝不能固定小间隔重试：声核那边每次都会新建一条连接记录，会被刷出一堆连接。
        let mut backoff = 2u64;
        loop {
            let addr = { shared.lock().unwrap().settings.addr.clone() };
            match run_session(&shared, &rx, &repaint, &addr) {
                Ok(()) => {
                    backoff = 2;
                }
                Err(err) => {
                    let mut st = shared.lock().unwrap();
                    st.conn = ConnState::Down;
                    st.log(format!("声核连接中断：{err}"));
                    let fatal = st.needs_authorization;
                    drop(st);
                    repaint();
                    if fatal {
                        // 凭证失效 / 被拒绝：停下来等用户去声核里重新允许，
                        // 不再自动重试（否则会无限新建连接）。
                        st_wait_for_user(&shared, &rx);
                        backoff = 2;
                        continue;
                    }
                    st_wait(&shared, &rx, Duration::from_secs(backoff));
                    backoff = (backoff * 2).min(60);
                }
            }
        }
    });
}

/// 退避等待：期间如果界面改了地址/连接名，就提前醒来重试。
fn st_wait(shared: &Shared, rx: &mpsc::Receiver<Cmd>, dur: Duration) {
    let deadline = Instant::now() + dur;
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(_) | Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {}
        }
        let _ = shared;
    }
}

/// 等待用户处理授权：只有用户在界面点了「重新连接」才继续。
fn st_wait_for_user(shared: &Shared, rx: &mpsc::Receiver<Cmd>) {
    loop {
        match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(Cmd::Refresh) => return,
            Ok(_) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let retry = {
                    let mut st = shared.lock().unwrap();
                    if st.retry_now {
                        st.retry_now = false;
                        st.needs_authorization = false;
                        true
                    } else {
                        false
                    }
                };
                if retry {
                    return;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

struct Session {
    ws: WebSocket,
    seq: u64,
    pending: HashMap<String, String>,
    /// 独立读线程把收到的消息投进来；主线程在两边等，不忙轮询。
    inbound: mpsc::Receiver<Incoming>,
}

impl Session {
    fn open(addr: &str) -> Result<Session, String> {
        let ws = WebSocket::connect(addr, "/api/v1").map_err(|e| format!("{e}"))?;
        let (tx_in, inbound) = mpsc::channel::<Incoming>();
        // 独立读线程：阻塞读 socket，把消息投进通道；JoinHandle 丢弃即脱离，
        // 连接关闭或会话结束时线程自己退出。
        if let Some(mut reader) = ws.try_clone_reader() {
            std::thread::spawn(move || loop {
                match reader.poll() {
                    ReadEvent::Text(text) => {
                        if tx_in.send(Incoming::Text(text)).is_err() {
                            break;
                        }
                    }
                    ReadEvent::Ping => {}
                    ReadEvent::Closed(e) => {
                        let _ = tx_in.send(Incoming::Closed(format!("{e}")));
                        break;
                    }
                }
            });
        }
        Ok(Session { ws, seq: 0, pending: HashMap::new(), inbound })
    }

    fn req(&mut self, method: &str, path: &str, body: Option<Value>, kind: &str) -> Result<String, String> {
        self.seq += 1;
        let id = self.seq.to_string();
        let mut obj = serde_json::Map::new();
        obj.insert("id".into(), Value::String(id.clone()));
        obj.insert("method".into(), Value::String(method.into()));
        obj.insert("path".into(), Value::String(path.into()));
        if let Some(b) = body {
            obj.insert("body".into(), b);
        }
        let text = Value::Object(obj).to_string();
        self.pending.insert(id.clone(), kind.to_string());
        self.ws.send_text(&text).map_err(|e| format!("{e}"))?;
        Ok(id)
    }

    /// 阻塞等一条消息（最多 `timeout`）。
    fn recv(&mut self, timeout: Duration) -> Result<Option<String>, String> {
        match self.inbound.recv_timeout(timeout) {
            Ok(Incoming::Text(t)) => Ok(Some(t)),
            Ok(Incoming::Closed(e)) => Err(e),
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err("连接已关闭".into()),
        }
    }

    /// 非阻塞取一条已到达的消息。
    fn try_recv_now(&mut self) -> Result<Option<String>, String> {
        match self.inbound.try_recv() {
            Ok(Incoming::Text(t)) => Ok(Some(t)),
            Ok(Incoming::Closed(e)) => Err(e),
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => Err("连接已关闭".into()),
        }
    }

    fn kind_of(&mut self, id: &str) -> Option<String> {
        self.pending.remove(id)
    }
}

fn run_session(shared: &Shared, rx: &mpsc::Receiver<Cmd>, repaint: &Repaint, addr: &str) -> Result<(), String> {
    let (app_name, token) = {
        let st = shared.lock().unwrap();
        (st.settings.app_name.clone(), st.token.clone())
    };

    {
        let mut st = shared.lock().unwrap();
        st.conn = ConnState::Connecting;
        st.log(format!("正在连接声核 {addr}"));
    }
    repaint();

    let mut s = Session::open(addr)?;

    let mut body = serde_json::Map::new();
    body.insert("app_name".into(), Value::String(app_name.clone()));
    if let Some(t) = &token {
        body.insert("token".into(), Value::String(t.clone()));
    }
    let hello_id = s.req("POST", "/connections", Some(Value::Object(body)), "hello")?;

    // ---- 握手：等 200 / 202 / authorized ----
    let deadline = Instant::now() + Duration::from_secs(130);
    let mut announced_pending = false;
    let mut new_token: Option<String> = None;
    loop {
        if Instant::now() > deadline {
            return Err("等待声核授权超时".into());
        }
        let text = match s.recv(Duration::from_secs(2))? {
            Some(t) => t,
            None => continue,
        };
        let v: Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if v.get("id").and_then(|x| x.as_str()) == Some(hello_id.as_str()) {
            let status = v.get("status").and_then(|x| x.as_u64()).unwrap_or(0);
            match status {
                200 => break,
                202 => {
                    if !announced_pending {
                        announced_pending = true;
                        let mut st = shared.lock().unwrap();
                        st.conn = ConnState::Pending;
                        st.log("等待在声核「设置 → API 连接管理」里允许本程序");
                        drop(st);
                        repaint();
                    }
                }
                401 => {
                    drop_token(&shared.lock().unwrap().data_dir);
                    let mut st = shared.lock().unwrap();
                    st.token = None;
                    st.needs_authorization = true;
                    return Err("授权凭证已失效，请在声核「设置 → API 连接管理」里允许本程序，然后点「重新连接」".into());
                }
                other => return Err(format!("声核拒绝连接，状态码 {other}")),
            }
            continue;
        }
        match v.get("event").and_then(|x| x.as_str()) {
            Some("authorized") => {
                new_token = v
                    .get("data")
                    .and_then(|d| d.get("token"))
                    .and_then(|t| t.as_str())
                    .map(|t| t.to_string());
                break;
            }
            Some("rejected") => {
                let mut st = shared.lock().unwrap();
                st.token = None;
                st.needs_authorization = true;
                return Err("声核拒绝了本连接，请在声核里允许后点「重新连接」".into());
            }
            Some("revoked") => {
                drop_token(&shared.lock().unwrap().data_dir);
                let mut st = shared.lock().unwrap();
                st.token = None;
                st.needs_authorization = true;
                return Err("授权已被撤销，请在声核里允许后点「重新连接」".into());
            }
            _ => {}
        }
    }

    if let Some(t) = &new_token {
        let dir = shared.lock().unwrap().data_dir.clone();
        save_token(&dir, t);
        shared.lock().unwrap().token = Some(t.clone());
    }
    {
        let mut st = shared.lock().unwrap();
        st.conn = ConnState::Ready;
        st.log("声核已授权");
    }
    repaint();

    s.req("GET", "/channels", None, "channels")?;
    s.req("POST", "/subscriptions", Some(json!({"resource": "/channels", "frequency_hz": 10})), "subscribe")?;

    let mut last_ping = Instant::now();
    loop {
        // 先把积压的命令一次发完（MIDI 推子会连续产生多条）
        let mut acted = false;
        while let Ok(cmd) = rx.try_recv() {
            acted = true;
            apply_cmd(&mut s, cmd);
        }

        // 处理已到达的 socket 消息
        while let Some(text) = s.try_recv_now()? {
            handle_message(shared, repaint, &mut s, &text)?;
            acted = true;
        }

        if last_ping.elapsed() > Duration::from_secs(15) {
            let _ = s.ws.send_ping();
            last_ping = Instant::now();
        }

        // 真正空闲：同时等「MIDI/界面命令」和「声核推送」，谁先来就处理谁。
        // 之前这里先阻塞等 socket 最多 1 秒，导致 MIDI 按下后要排队等，体感明显变慢。
        if !acted {
            match s.inbound.recv_timeout(Duration::from_millis(50)) {
                Ok(Incoming::Text(text)) => {
                    handle_message(shared, repaint, &mut s, &text)?;
                }
                Ok(Incoming::Closed(e)) => return Err(e),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err("连接已关闭".into()),
            }
            // 命令优先级更高：等待期间有命令就立刻处理
            while let Ok(cmd) = rx.try_recv() {
                apply_cmd(&mut s, cmd);
            }
        }
    }
}

fn apply_cmd(s: &mut Session, cmd: Cmd) {
    match cmd {
        Cmd::Gain(id, db) => {
            let db = db.clamp(GAIN_MIN, GAIN_MAX);
            let _ = s.req(
                "PATCH",
                &format!("/channels/{id}"),
                Some(json!({"gain_db": db})),
                "write",
            );
        }
        Cmd::Mute(id, m) => {
            let _ = s.req(
                "PATCH",
                &format!("/channels/{id}"),
                Some(json!({"mute": m})),
                "write",
            );
        }
        Cmd::Refresh => {
            let _ = s.req("GET", "/channels", None, "channels");
        }
    }
}

fn handle_message(shared: &Shared, repaint: &Repaint, s: &mut Session, text: &str) -> Result<(), String> {
    let v: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(_) => return Ok(()),
    };

    // 订阅推送
    if v.get("subscription_id").is_some() {
        let event = v.get("event").and_then(|x| x.as_str()).unwrap_or("");
        let data = v.get("data").cloned().unwrap_or(Value::Null);
        // 只有界面真正要显示的东西变了才重绘：声核 10Hz 推送里绝大多数是重复状态
        let mut changed = false;
        {
            let mut st = shared.lock().unwrap();
            match event {
                "snapshot" => {
                    if let Ok(mut list) = serde_json::from_value::<Vec<Channel>>(data) {
                        list.sort_by(|a, b| {
                            a.visual_index.cmp(&b.visual_index).then(a.index.cmp(&b.index))
                        });
                        if !same_channels(&st.channels, &list) {
                            st.channels = list;
                            changed = true;
                        }
                    }
                }
                "update" => {
                    if let Ok(ch) = serde_json::from_value::<Channel>(data) {
                        changed = st.apply_channel(ch);
                    }
                }
                "removed" => {
                    if let Some(id) = data.get("id").and_then(|x| x.as_str()) {
                        let id = id.to_string();
                        let before = st.channels.len();
                        st.channels.retain(|c| c.id != id);
                        changed = st.channels.len() != before;
                    }
                }
                _ => {}
            }
        }
        if changed {
            repaint();
        }
        return Ok(());
    }

    // 请求响应
    if let Some(id) = v.get("id").and_then(|x| x.as_str()).map(|x| x.to_string()) {
        let kind = s.kind_of(&id).unwrap_or_default();
        let status = v.get("status").and_then(|x| x.as_u64()).unwrap_or(0);
        if status == 401 {
            drop_token(&shared.lock().unwrap().data_dir);
            let mut st = shared.lock().unwrap();
            st.token = None;
            st.needs_authorization = true;
            return Err("授权凭证失效（401），请在声核里允许后点「重新连接」".into());
        }
        if status == 200 && kind == "channels" {
            if let Some(data) = v.get("data") {
                if let Ok(list) = serde_json::from_value::<Vec<Channel>>(data.clone()) {
                    let mut st = shared.lock().unwrap();
                    st.channels = list;
                    st.sort_channels();
                    drop(st);
                    repaint();
                }
            }
        }
        if status >= 400 {
            let msg = v
                .get("data")
                .and_then(|d| d.get("error"))
                .and_then(|e| e.get("message"))
                .and_then(|m| m.as_str())
                .unwrap_or("未知错误")
                .to_string();
            shared.lock().unwrap().log(format!("声核返回 {status}：{msg}"));
            repaint();
        }
        return Ok(());
    }

    if let Some(event) = v.get("event").and_then(|x| x.as_str()) {
        if event == "revoked" || event == "rejected" {
            return Err("声核撤销了授权".into());
        }
    }
    Ok(())
}
