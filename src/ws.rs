//! 极简 WebSocket 客户端（仅 ws://，无 TLS）——够用于声核本地 API。

use std::io::{self, ErrorKind, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

fn pseudo_random(buf: &mut [u8]) {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x1234_5678);
    let mut x = nanos ^ 0x9E37_79B9_7F4A_7C15;
    for b in buf.iter_mut() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *b = (x & 0xFF) as u8;
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64(data: &[u8]) -> String {
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    out
}

pub struct WebSocket {
    stream: TcpStream,
}

impl WebSocket {
    pub fn connect(addr: &str, path: &str) -> io::Result<WebSocket> {
        let stream = TcpStream::connect(addr)?;
        let _ = stream.set_nodelay(true);
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;

        let mut key_raw = [0u8; 16];
        pseudo_random(&mut key_raw);
        let key = base64(&key_raw);
        let req = format!(
            "GET {path} HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );

        let mut ws = WebSocket { stream };
        ws.stream.write_all(req.as_bytes())?;
        ws.stream.flush()?;

        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            let n = ws.stream.read(&mut byte)?;
            if n == 0 {
                return Err(io::Error::new(ErrorKind::UnexpectedEof, "握手时连接被关闭"));
            }
            head.push(byte[0]);
            if head.len() >= 4 && &head[head.len() - 4..] == b"\r\n\r\n" {
                break;
            }
            if head.len() > 16384 {
                return Err(io::Error::new(ErrorKind::InvalidData, "握手响应过长"));
            }
        }
        let text = String::from_utf8_lossy(&head).to_string();
        let first = text.lines().next().unwrap_or("").to_string();
        if !first.contains(" 101") {
            return Err(io::Error::new(ErrorKind::ConnectionRefused, format!("WebSocket 握手失败: {first}")));
        }
        // 阻塞读：没有消息时线程真正睡眠在 recv 上，不消耗 CPU。
        // 用 15s 超时只是为了能定时发心跳。
        ws.stream.set_read_timeout(Some(Duration::from_secs(15)))?;
        Ok(ws)
    }

    fn write_frame(&mut self, opcode: u8, payload: &[u8]) -> io::Result<()> {
        let mut header = Vec::with_capacity(14);
        header.push(0x80 | opcode);
        let len = payload.len();
        if len < 126 {
            header.push(0x80 | len as u8);
        } else if len <= 0xFFFF {
            header.push(0x80 | 126);
            header.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            header.push(0x80 | 127);
            header.extend_from_slice(&(len as u64).to_be_bytes());
        }
        let mut mask = [0u8; 4];
        pseudo_random(&mut mask);
        header.extend_from_slice(&mask);
        let mut frame = header;
        frame.reserve(len);
        for (i, b) in payload.iter().enumerate() {
            frame.push(b ^ mask[i % 4]);
        }
        self.stream.write_all(&frame)?;
        self.stream.flush()?;
        Ok(())
    }

    pub fn send_text(&mut self, text: &str) -> io::Result<()> {
        self.write_frame(0x1, text.as_bytes())
    }

    pub fn send_ping(&mut self) -> io::Result<()> {
        self.write_frame(0x9, b"")
    }

    /// 拆出一个「只读」句柄，供独立线程阻塞读取（写仍由原对象负责）。
    pub fn try_clone_reader(&self) -> Option<WebSocketReader> {
        let stream = self.stream.try_clone().ok()?;
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .ok()?;
        Some(WebSocketReader { stream, inbuf: Vec::new(), frag: Vec::new() })
    }
}

/// 只读句柄：独立线程里阻塞读，把数据交给会话线程。
pub struct WebSocketReader {
    stream: TcpStream,
    inbuf: Vec<u8>,
    frag: Vec<u8>,
}

/// 读线程读到的东西。
pub enum ReadEvent {
    Text(String),
    Ping,
    Closed(io::Error),
}

impl WebSocketReader {
    pub fn poll(&mut self) -> ReadEvent {
        loop {
            match take_frame(&mut self.inbuf) {
                Ok(Some((fin, opcode, payload))) => match opcode {
                    0x0 => {
                        self.frag.extend_from_slice(&payload);
                        if fin {
                            let data = std::mem::take(&mut self.frag);
                            return ReadEvent::Text(String::from_utf8_lossy(&data).to_string());
                        }
                    }
                    0x1 | 0x2 => {
                        if fin {
                            return ReadEvent::Text(String::from_utf8_lossy(&payload).to_string());
                        }
                        self.frag.clear();
                        self.frag.extend_from_slice(&payload);
                    }
                    0x8 => {
                        return ReadEvent::Closed(io::Error::new(
                            ErrorKind::ConnectionAborted,
                            "声核关闭了连接",
                        ))
                    }
                    0x9 => return ReadEvent::Ping,
                    _ => {}
                },
                Ok(None) => {}
                Err(e) => return ReadEvent::Closed(e),
            }

            let mut buf = [0u8; 4096];
            match self.stream.read(&mut buf) {
                Ok(0) => {
                    return ReadEvent::Closed(io::Error::new(
                        ErrorKind::UnexpectedEof,
                        "连接已关闭",
                    ))
                }
                Ok(n) => self.inbuf.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return ReadEvent::Closed(e),
            }
        }
    }
}

/// 取出一帧；数据不完整返回 None。
fn take_frame(inbuf: &mut Vec<u8>) -> io::Result<Option<(bool, u8, Vec<u8>)>> {
    let buf = &inbuf[..];
    if buf.len() < 2 {
        return Ok(None);
    }
    let fin = buf[0] & 0x80 != 0;
    let opcode = buf[0] & 0x0F;
    let masked = buf[1] & 0x80 != 0;
    let mut len = (buf[1] & 0x7F) as usize;
    let mut pos = 2usize;
    if len == 126 {
        if buf.len() < pos + 2 {
            return Ok(None);
        }
        len = u16::from_be_bytes([buf[pos], buf[pos + 1]]) as usize;
        pos += 2;
    } else if len == 127 {
        if buf.len() < pos + 8 {
            return Ok(None);
        }
        let mut arr = [0u8; 8];
        arr.copy_from_slice(&buf[pos..pos + 8]);
        len = u64::from_be_bytes(arr) as usize;
        pos += 8;
    }
    let mask = if masked {
        if buf.len() < pos + 4 {
            return Ok(None);
        }
        let m = [buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]];
        pos += 4;
        Some(m)
    } else {
        None
    };
    if buf.len() < pos + len {
        return Ok(None);
    }
    let mut payload = buf[pos..pos + len].to_vec();
    if let Some(m) = mask {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= m[i % 4];
        }
    }
    inbuf.drain(..pos + len);
    Ok(Some((fin, opcode, payload)))
}
