//! GDI 绘制辅助：双缓冲画布、文字、按钮、推子、圆角矩形等。
//! 画布以「逻辑坐标」绘制，内部按 scale 换算到物理像素，实现界面缩放。

use crate::win32::*;
use std::cell::RefCell;
use std::ffi::c_void;

/// 字体按 scale 缓存。scale 变化时才重建，避免每帧 CreateFontW。
struct Fonts {
    normal: Hfont,
    bold: Hfont,
    small: Hfont,
    value: Hfont,
    tiny: Hfont,
}
thread_local! {
    static FONTS: RefCell<Option<(u32, Fonts)>> = const { RefCell::new(None) };
}
fn drop_fonts(f: &Fonts) {
    unsafe {
        DeleteObject(f.normal as *mut c_void);
        DeleteObject(f.bold as *mut c_void);
        DeleteObject(f.small as *mut c_void);
        DeleteObject(f.value as *mut c_void);
        DeleteObject(f.tiny as *mut c_void);
    }
}
/// 字号口径：下面的数值是 GDI 字体高度（lfHeight，逻辑像素），不是可见字形高度。
/// 可见字形约为 lfHeight 的 75~85%，再乘以 ui_scale 才是屏幕物理像素；
/// 之前用 12 做最小档，在 125% 缩放下实测只有 8~10px 就是这两个系数叠加所致。
/// **硬性限制：所有界面文字档位不得小于 14px；布局不够时不得靠缩小字号腾空间。**
const MIN_FONT_PX: f32 = 14.0;

fn with_fonts<R>(scale: f32, f: impl FnOnce(&Fonts) -> R) -> R {
    FONTS.with(|cell| {
        let key = (scale * 1000.0).round() as u32;
        let mut c = cell.borrow_mut();
        let rebuild = c.as_ref().map(|(k, _)| *k != key).unwrap_or(true);
        if rebuild {
            if let Some((_, old)) = c.take() { drop_fonts(&old); }
            let s = scale;
            // 档位（逻辑 px）：normal/bold 17、small 16、value 20（dB 数字主体）、
            // tiny 14（最小档，db 单位 / 绑定值 / 小数）。全部 >= MIN_FONT_PX。
            *c = Some((key, Fonts {
                normal: make_font((17.0 * s).round() as i32, FW_NORMAL),
                bold: make_font((17.0 * s).round() as i32, FW_BOLD),
                small: make_font((16.0 * s).round() as i32, FW_NORMAL),
                value: make_font((20.0 * s).round() as i32, FW_NORMAL),
                tiny: make_font((MIN_FONT_PX * s).round() as i32, FW_NORMAL),
            }));
        }
        let fonts = &c.as_ref().unwrap().1;
        f(fonts)
    })
}

/// 双缓冲画布的 DC/位图缓存：尺寸不变时复用，避免每次 WM_PAINT 都创建
/// 一张大位图。尺寸变化时才重建。
struct BufCache {
    dc: Hdc,
    bitmap: Hbitmap,
    old_obj: *mut c_void,
    w: i32,
    h: i32,
}
thread_local! {
    static BUF: RefCell<Option<BufCache>> = const { RefCell::new(None) };
}

/// 双缓冲画布：所有绘制先在内存 DC 上完成，再一次性 BitBlt 到屏幕，避免闪烁。
/// 对外用逻辑坐标；内部按 scale 换算到物理像素。
pub struct Canvas {
    pub dc: Hdc,
    mem_dc: Hdc,
    pub w: i32,      // 逻辑宽
    pub h: i32,      // 逻辑高
    phys_w: i32,
    phys_h: i32,
    scale: f32,
}

impl Canvas {
    /// hdc 目标 DC；phys_w/phys_h 客户区物理像素；scale 界面缩放倍率。
    pub fn begin(hdc: Hdc, phys_w: i32, phys_h: i32, scale: f32) -> Canvas {
        let scale = if scale > 0.1 { scale } else { 1.0 };
        let mem_dc = BUF.with(|cell| unsafe {
            let mut cache = cell.borrow_mut();
            if let Some(b) = cache.as_mut() {
                if b.w == phys_w && b.h == phys_h {
                    return b.dc;
                }
                SelectObject(b.dc, b.old_obj);
                DeleteObject(b.bitmap as *mut c_void);
                b.bitmap = std::ptr::null_mut();
            }
            let dc = match cache.as_ref() {
                Some(b) => b.dc,
                None => CreateCompatibleDC(hdc),
            };
            let bitmap = CreateCompatibleBitmap(hdc, phys_w, phys_h);
            let old_obj = SelectObject(dc, bitmap as *mut c_void);
            *cache = Some(BufCache { dc, bitmap, old_obj, w: phys_w, h: phys_h });
            dc
        });
        // 背景先填深色（物理尺寸）
        unsafe {
            let bg = CreateSolidBrush(rgb(28, 30, 36));
            let r = Rect { left: 0, top: 0, right: phys_w, bottom: phys_h };
            FillRect(mem_dc, &r, bg);
            DeleteObject(bg as *mut c_void);
        }
        let logical_w = (phys_w as f32 / scale).round() as i32;
        let logical_h = (phys_h as f32 / scale).round() as i32;
        Canvas { dc: mem_dc, mem_dc, w: logical_w, h: logical_h, phys_w, phys_h, scale }
    }

    #[inline]
    fn px(&self, v: i32) -> i32 { (v as f32 * self.scale).round() as i32 }

    /// 在指定逻辑矩形内裁剪后续绘制（滚动区遮罩），结束后恢复 DC 状态。
    /// 半行内容会被裁掉而不是漏到相邻分组，隔断高度可以无级变化。
    pub fn with_clip<R>(&self, x: i32, y: i32, w: i32, h: i32, f: impl FnOnce() -> R) -> R {
        unsafe {
            let saved = SaveDC(self.mem_dc);
            IntersectClipRect(self.mem_dc, self.px(x), self.px(y), self.px(x + w), self.px(y + h));
            let out = f();
            RestoreDC(self.mem_dc, saved);
            out
        }
    }

    pub fn finish(&self, target: Hdc) {
        unsafe {
            BitBlt(target, 0, 0, self.phys_w, self.phys_h, self.mem_dc, 0, 0, SRCCOPY);
        }
    }

    /// 填充矩形（逻辑坐标）
    pub fn fill(&self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        if w <= 0 || h <= 0 { return; }
        unsafe {
            let brush = CreateSolidBrush(color);
            let r = Rect { left: self.px(x), top: self.px(y), right: self.px(x + w), bottom: self.px(y + h) };
            FillRect(self.dc, &r, brush);
            DeleteObject(brush as *mut c_void);
        }
    }

    /// 描边矩形（只画线，内部透明；用 stock 空画刷，不创建/泄漏 GDI 对象）
    pub fn rect_outline(&self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        unsafe {
            let pen = CreatePen(0, self.px(1).max(1), color);
            let old_pen = SelectObject(self.dc, pen as *mut c_void);
            let hollow = GetStockObject(HOLLOW_BRUSH);
            let old_brush = SelectObject(self.dc, hollow);
            Rectangle(self.dc, self.px(x), self.px(y), self.px(x + w), self.px(y + h));
            SelectObject(self.dc, old_brush);
            SelectObject(self.dc, old_pen);
            DeleteObject(pen as *mut c_void);
        }
    }

    /// 圆角矩形（填充 + 可选描边）
    pub fn round_rect(&self, x: i32, y: i32, w: i32, h: i32, fill: u32, border: Option<u32>, radius: i32) {
        if w <= 0 || h <= 0 { return; }
        unsafe {
            let brush = CreateSolidBrush(fill);
            let old_brush = SelectObject(self.dc, brush as *mut c_void);
            let r = radius.min(w / 2).min(h / 2).max(1);
            let dia = self.px(r * 2);
            if let Some(c) = border {
                let pen = CreatePen(0, self.px(1).max(1), c);
                let old_pen = SelectObject(self.dc, pen as *mut c_void);
                RoundRect(self.dc, self.px(x), self.px(y), self.px(x + w), self.px(y + h), dia, dia);
                SelectObject(self.dc, old_pen);
                DeleteObject(pen as *mut c_void);
            } else {
                let pen = GetStockObject(DC_PEN);
                SetDCPenColor(self.dc, fill);
                let old_pen = SelectObject(self.dc, pen);
                RoundRect(self.dc, self.px(x), self.px(y), self.px(x + w), self.px(y + h), dia, dia);
                SelectObject(self.dc, old_pen);
            }
            SelectObject(self.dc, old_brush);
            DeleteObject(brush as *mut c_void);
        }
    }

    /// 圆点
    pub fn circle(&self, cx: i32, cy: i32, r: i32, color: u32) {
        unsafe {
            let brush = CreateSolidBrush(color);
            let old = SelectObject(self.dc, brush as *mut c_void);
            let pen = GetStockObject(DC_PEN);
            SetDCPenColor(self.dc, color);
            let old_pen = SelectObject(self.dc, pen);
            Ellipse(self.dc, self.px(cx - r), self.px(cy - r), self.px(cx + r), self.px(cy + r));
            SelectObject(self.dc, old_pen);
            SelectObject(self.dc, old);
            DeleteObject(brush as *mut c_void);
        }
    }

    /// 水平/任意线
    pub fn line(&self, x1: i32, y1: i32, x2: i32, y2: i32, color: u32) {
        unsafe {
            let pen = CreatePen(0, self.px(1).max(1), color);
            let old = SelectObject(self.dc, pen as *mut c_void);
            MoveToEx(self.dc, self.px(x1), self.px(y1), std::ptr::null_mut());
            LineTo(self.dc, self.px(x2), self.px(y2));
            SelectObject(self.dc, old);
            DeleteObject(pen as *mut c_void);
        }
    }

    fn text_font(&self, kind: FontKind) -> Hfont {
        with_fonts(self.scale, |f| match kind {
            FontKind::Normal => f.normal,
            FontKind::Bold => f.bold,
            FontKind::Small => f.small,
            FontKind::Value => f.value,
            FontKind::Tiny => f.tiny,
        })
    }

    /// 绘制文字（左对齐，垂直居中）
    pub fn text(&self, s: &str, x: i32, y: i32, w: i32, h: i32, color: u32, kind: FontKind) {
        self.text_align(s, x, y, w, h, color, kind, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    }

    pub fn text_center(&self, s: &str, x: i32, y: i32, w: i32, h: i32, color: u32, kind: FontKind) {
        self.text_align(s, x, y, w, h, color, kind, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    }

    /// 右对齐（通道卡片的 dB 数值、绑定信息共用同一条右边缘）
    pub fn text_right(&self, s: &str, x: i32, y: i32, w: i32, h: i32, color: u32, kind: FontKind) {
        self.text_align(s, x, y, w, h, color, kind, DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    }

    /// 左对齐、超宽时以省略号截断（设备名等不定长文本用）
    pub fn text_fit(&self, s: &str, x: i32, y: i32, w: i32, h: i32, color: u32, kind: FontKind) {
        self.text_align(s, x, y, w, h, color, kind,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_ELLIPSIS);
    }

    pub fn text_align(&self, s: &str, x: i32, y: i32, w: i32, h: i32, color: u32, kind: FontKind, flags: u32) {
        if w <= 0 || h <= 0 { return; }
        unsafe {
            let font = self.text_font(kind);
            let old_font = SelectObject(self.dc, font as *mut c_void);
            let old_color = SetTextColor(self.dc, color);
            let old_bk = SetBkMode(self.dc, TRANSPARENT);
            let mut r = Rect {
                left: self.px(x), top: self.px(y), right: self.px(x + w), bottom: self.px(y + h),
            };
            let wstr = wide(s);
            DrawTextW(self.dc, wstr.as_ptr(), -1, &mut r, flags);
            SetBkMode(self.dc, old_bk);
            SetTextColor(self.dc, old_color);
            SelectObject(self.dc, old_font as *mut c_void);
        }
    }

    /// 测量文字宽度（返回逻辑像素）
    pub fn text_width(&self, s: &str, kind: FontKind) -> i32 {
        unsafe {
            let font = self.text_font(kind);
            let old_font = SelectObject(self.dc, font as *mut c_void);
            let wstr = wide(s);
            let mut size = Point { x: 0, y: 0 };
            GetTextExtentPoint32W(self.dc, wstr.as_ptr(), wstr.len() as i32 - 1, &mut size);
            SelectObject(self.dc, old_font as *mut c_void);
            ((size.x as f32) / self.scale).round() as i32
        }
    }
}

#[derive(Clone, Copy)]
pub enum FontKind {
    Normal,
    Bold,
    Small,
    Value,  // 大号等宽 dB 数值 / M
    Tiny,   // 紧凑标签（14px，字号硬下限）
}

/// 界面统一使用微软雅黑：中文在不同 DPI 下都比默认 UI 字体清晰。
const FONT_FACE: &str = "Microsoft YaHei";

fn make_font(height: i32, weight: i32) -> Hfont {
    unsafe {
        let face = wide(FONT_FACE);
        CreateFontW(
            height, 0, 0, 0, weight, 0, 0, 0,
            DEFAULT_CHARSET, OUT_TT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY,
            DEFAULT_PITCH | FF_DONTCARE, face.as_ptr(),
        )
    }
}

/// 通用按钮绘制
pub fn button(c: &Canvas, rect: &Rect, label: &str, hover: bool, active: bool, primary: bool) {
    let (fill, border, text_color) = if active {
        (rgb(0x5a, 0x3a, 0x3a), rgb(0xb4, 0x3c, 0x3c), rgb(0xff, 0xdd, 0xdd))
    } else if primary {
        (if hover { rgb(0x45, 0x7a, 0x6a) } else { rgb(0x35, 0x6a, 0x5a) }, rgb(0x50, 0x9a, 0x82), rgb(0xff, 0xff, 0xff))
    } else {
        (if hover { rgb(0x55, 0x59, 0x66) } else { rgb(0x44, 0x48, 0x55) }, rgb(0x66, 0x6b, 0x7a), rgb(0xe0, 0xe4, 0xec))
    };
    c.round_rect(rect.left, rect.top, rect.w(), rect.h(), fill, Some(border), 5);
    c.text_center(label, rect.left, rect.top, rect.w(), rect.h(), text_color, FontKind::Normal);
}

/// 关闭按钮（红底白 ✕，hover 更亮）
pub fn close_button(c: &Canvas, rect: &Rect, hover: bool) {
    let fill = if hover { rgb(0xc0, 0x42, 0x42) } else { rgb(0x2a, 0x2d, 0x34) };
    c.round_rect(rect.left, rect.top, rect.w(), rect.h(), fill, None, 4);
    c.text_center("✕", rect.left, rect.top, rect.w(), rect.h(),
        if hover { rgb(0xff, 0xff, 0xff) } else { rgb(0xb8, 0xbc, 0xc6) }, FontKind::Normal);
}

/// 复选框绘制
pub fn checkbox(c: &Canvas, x: i32, y: i32, size: i32, checked: bool) {
    c.round_rect(x, y, size, size, rgb(0x33, 0x37, 0x42), Some(rgb(0x66, 0x6b, 0x7a)), 3);
    if checked {
        c.fill(x + 4, y + 4, size - 8, size - 8, rgb(0x4a, 0xb8, 0x9a));
        c.line(x + 4, y + size / 2, x + size / 2 - 1, y + size - 4, rgb(0xff, 0xff, 0xff));
        c.line(x + size / 2 - 1, y + size - 4, x + size - 3, y + 3, rgb(0xff, 0xff, 0xff));
    }
}
