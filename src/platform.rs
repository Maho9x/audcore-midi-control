//! Win32 薄封装：本地时间、单实例互斥体、开机自启（HKCU Run）。
//! 窗口与消息相关逻辑已移到 app.rs / tray.rs / win32.rs。

use crate::win32::*;

type Hkey = isize;

const HKEY_CURRENT_USER: Hkey = 0x8000_0001u32 as i32 as isize;
const KEY_QUERY_VALUE: u32 = 0x0001;
const KEY_SET_VALUE: u32 = 0x0002;
const REG_SZ: u32 = 1;
const ERROR_SUCCESS: i32 = 0;
const ERROR_FILE_NOT_FOUND: i32 = 2;

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct SystemTimeW {
    pub year: u16,
    pub month: u16,
    pub day_of_week: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub milliseconds: u16,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLocalTime(t: *mut SystemTimeW);
}

#[link(name = "advapi32")]
extern "system" {
    fn RegOpenKeyExW(key: Hkey, sub: *const u16, options: u32, sam: u32, out: *mut Hkey) -> i32;
    fn RegCreateKeyExW(
        key: Hkey,
        sub: *const u16,
        reserved: u32,
        class: *const u16,
        options: u32,
        sam: u32,
        sec: *const std::ffi::c_void,
        out: *mut Hkey,
        disposition: *mut u32,
    ) -> i32;
    fn RegSetValueExW(key: Hkey, name: *const u16, reserved: u32, typ: u32, data: *const u8, len: u32) -> i32;
    fn RegDeleteValueW(key: Hkey, name: *const u16) -> i32;
    fn RegQueryValueExW(
        key: Hkey,
        name: *const u16,
        reserved: *mut u32,
        typ: *mut u32,
        data: *mut u8,
        len: *mut u32,
    ) -> i32;
    fn RegCloseKey(key: Hkey) -> i32;
}

pub fn hms() -> String {
    let mut t = SystemTimeW::default();
    unsafe { GetLocalTime(&mut t) };
    format!("{:02}:{:02}:{:02}", t.hour, t.minute, t.second)
}

/// 保证只有一个实例在跑
pub fn single_instance(name: &str) -> bool {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(attrs: *const c_void, initial_owner: i32, name: *const u16) -> *mut c_void;
        fn GetLastError() -> u32;
        fn SetLastError(code: u32);
    }
    let w = wide(name);
    unsafe {
        SetLastError(0);
        let handle = CreateMutexW(std::ptr::null(), 0, w.as_ptr());
        if handle.is_null() { return false; }
        GetLastError() != 183 // ERROR_ALREADY_EXISTS
    }
}

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "AudcoreMidiControl";

fn open_run_key(write: bool) -> Option<Hkey> {
    let sub = wide(RUN_KEY);
    let mut key: Hkey = 0;
    let sam = if write { KEY_SET_VALUE } else { KEY_QUERY_VALUE };
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, sam, &mut key) };
    if rc == ERROR_SUCCESS { Some(key) } else { None }
}

fn create_run_key() -> Option<Hkey> {
    let sub = wide(RUN_KEY);
    let mut key: Hkey = 0;
    let mut disp: u32 = 0;
    let rc = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER, sub.as_ptr(), 0, std::ptr::null(), 0,
            KEY_SET_VALUE | KEY_QUERY_VALUE, std::ptr::null(), &mut key, &mut disp,
        )
    };
    if rc == ERROR_SUCCESS { Some(key) } else { None }
}

pub fn autostart_command() -> Option<String> {
    let key = open_run_key(false)?;
    let name = wide(VALUE_NAME);
    let mut typ: u32 = 0;
    let mut len: u32 = 0;
    let rc = unsafe {
        RegQueryValueExW(key, name.as_ptr(), std::ptr::null_mut(), &mut typ, std::ptr::null_mut(), &mut len)
    };
    if rc != ERROR_SUCCESS || len == 0 {
        unsafe { RegCloseKey(key) };
        return None;
    }
    let mut buf = vec![0u8; len as usize + 2];
    let mut got = len;
    let rc = unsafe {
        RegQueryValueExW(key, name.as_ptr(), std::ptr::null_mut(), &mut typ, buf.as_mut_ptr(), &mut got)
    };
    unsafe { RegCloseKey(key) };
    if rc != ERROR_SUCCESS { return None; }
    let u16s: Vec<u16> = buf
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|c| *c != 0)
        .collect();
    Some(String::from_utf16_lossy(&u16s))
}

pub fn set_autostart(enabled: bool, minimized: bool) -> Result<(), String> {
    let key = create_run_key().ok_or_else(|| "无法打开注册表 Run 键".to_string())?;
    let name = wide(VALUE_NAME);
    let res = if enabled {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut cmd = format!("\"{}\"", exe.display());
        if minimized { cmd.push_str(" --minimized"); }
        let mut data = wide(&cmd);
        let bytes = data.len() * 2;
        let rc = unsafe {
            RegSetValueExW(key, name.as_ptr(), 0, REG_SZ, data.as_mut_ptr() as *const u8, bytes as u32)
        };
        if rc == ERROR_SUCCESS { Ok(()) } else { Err(format!("写入开机自启失败（错误码 {rc}）")) }
    } else {
        let rc = unsafe { RegDeleteValueW(key, name.as_ptr()) };
        if rc == ERROR_SUCCESS || rc == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(format!("取消开机自启失败（错误码 {rc}）"))
        }
    };
    unsafe { RegCloseKey(key) };
    res
}

pub fn autostart_enabled() -> bool {
    autostart_command().is_some()
}
