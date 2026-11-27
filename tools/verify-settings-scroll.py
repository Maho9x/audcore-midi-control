# -*- coding: utf-8 -*-
"""Verify the settings panel scrollbar (thumb only, no arrows).

Launches the built exe, opens the settings panel, locates the thumb by pixel
scanning, then exercises track paging / thumb drag / wheel and prints image diffs.
"""
import ctypes
import ctypes.wintypes as wt
import json
import os
import subprocess
import time

from PIL import Image

ROOT = r"C:\Tools\audcore-midi-bridge\new"
EXE = os.path.join(ROOT, "dist", "audcore-midi-control.exe")
DIST = os.path.join(ROOT, "dist")
CFG = os.path.join(DIST, "data", "settings.json")
TOOLS = os.path.join(ROOT, "tools")

user32 = ctypes.WinDLL("user32", use_last_error=True)
gdi32 = ctypes.WinDLL("gdi32", use_last_error=True)


class RECT(ctypes.Structure):
    _fields_ = [("left", ctypes.c_long), ("top", ctypes.c_long),
                ("right", ctypes.c_long), ("bottom", ctypes.c_long)]


class BITMAPINFOHEADER(ctypes.Structure):
    _fields_ = [("biSize", wt.DWORD), ("biWidth", ctypes.c_long), ("biHeight", ctypes.c_long),
                ("biPlanes", wt.WORD), ("biBitCount", wt.WORD), ("biCompression", wt.DWORD),
                ("biSizeImage", wt.DWORD), ("biXPelsPerMeter", ctypes.c_long),
                ("biYPelsPerMeter", ctypes.c_long), ("biClrUsed", wt.DWORD),
                ("biClrImportant", wt.DWORD)]


class BITMAPINFO(ctypes.Structure):
    _fields_ = [("bmiHeader", BITMAPINFOHEADER), ("bmiColors", wt.DWORD * 3)]


try:
    ctypes.windll.shcore.SetProcessDpiAwareness(2)
except Exception:
    user32.SetProcessDPIAware()


def find_window(cls="AudcoreMidiMainWindow"):
    return user32.FindWindowW(cls, None) or None


def client_size(hwnd):
    r = RECT()
    user32.GetClientRect(hwnd, ctypes.byref(r))
    return r.right - r.left, r.bottom - r.top


def capture(hwnd):
    w, h = client_size(hwnd)
    hdc = user32.GetDC(hwnd)
    mem = gdi32.CreateCompatibleDC(hdc)
    bmp = gdi32.CreateCompatibleBitmap(hdc, w, h)
    gdi32.SelectObject(mem, bmp)
    user32.PrintWindow(hwnd, mem, 1)  # PW_CLIENTONLY
    bi = BITMAPINFO()
    bi.bmiHeader.biSize = ctypes.sizeof(BITMAPINFOHEADER)
    bi.bmiHeader.biWidth = w
    bi.bmiHeader.biHeight = -h
    bi.bmiHeader.biPlanes = 1
    bi.bmiHeader.biBitCount = 32
    bi.bmiHeader.biCompression = 0
    buf = ctypes.create_string_buffer(w * h * 4)
    gdi32.GetDIBits(mem, bmp, 0, h, buf, ctypes.byref(bi), 0)
    img = Image.frombuffer("RGB", (w, h), buf, "raw", "BGRX", 0, 1).copy()
    gdi32.DeleteObject(bmp)
    gdi32.DeleteDC(mem)
    user32.ReleaseDC(hwnd, hdc)
    return img


def lp(x, y):
    return (int(y) << 16) | (int(x) & 0xFFFF)


def post(hwnd, msg, wp, lparam):
    user32.PostMessageW(hwnd, msg, ctypes.c_size_t(wp), ctypes.c_size_t(lparam))


def move(hwnd, x, y, wait=0.25):
    post(hwnd, 0x0200, 0, lp(x, y))
    time.sleep(wait)


def click(hwnd, x, y, wait=0.35):
    move(hwnd, x, y, 0.12)
    post(hwnd, 0x0201, 1, lp(x, y))
    time.sleep(0.08)
    post(hwnd, 0x0202, 0, lp(x, y))
    time.sleep(wait)


def wheel(hwnd, x, y, notches, up=False):
    delta = 120 * notches * (1 if up else -1)
    post(hwnd, 0x020A, (delta << 16) & 0xFFFF0000, lp(x, y))
    time.sleep(0.3)


def diff(a, b, box):
    ca, cb = a.crop(box), b.crop(box)
    pa, pb = ca.load(), cb.load()
    total = n = 0
    for yy in range(0, ca.size[1], 2):
        for xx in range(0, ca.size[0], 2):
            ra, rb = pa[xx, yy], pb[xx, yy]
            total += abs(ra[0] - rb[0]) + abs(ra[1] - rb[1]) + abs(ra[2] - rb[2])
            n += 1
    return total / max(n, 1)


def thumb_bbox(img):
    """Thumb colours: rgb(74,98,120) idle / rgb(106,138,168) hovered."""
    w, h = img.size
    px = img.load()
    xs, ys = [], []
    for x in range(w - 60, w - 4):
        for y in range(60, h - 4):
            r, g, b = px[x, y]
            if ((abs(r - 74) < 12 and abs(g - 98) < 12 and abs(b - 120) < 14)
                    or (abs(r - 106) < 12 and abs(g - 138) < 12 and abs(b - 168) < 14)):
                xs.append(x)
                ys.append(y)
    if not xs:
        return None
    return min(xs), min(ys), max(xs), max(ys)


def main():
    with open(CFG, "rb") as f:
        raw = f.read()          # keep BOM / CRLF exactly as stored
    scale = json.loads(raw.decode("utf-8-sig"))["ui_scale"]
    try:
        subprocess.run(["taskkill", "/F", "/IM", "audcore-midi-control.exe"], capture_output=True)
        time.sleep(0.4)
        subprocess.Popen([EXE], cwd=DIST)
        hwnd = None
        for _ in range(40):
            hwnd = find_window()
            if hwnd:
                break
            time.sleep(0.25)
        if not hwnd:
            raise RuntimeError("window not found")
        time.sleep(5.5)

        cw, ch = client_size(hwnd)
        print("client:", cw, ch, "scale:", scale)
        click(hwnd, cw - 100, int(62 * scale))  # 设置 button

        top = capture(hwnd)
        top.save(os.path.join(TOOLS, "capture-sb-top.png"))
        bb = thumb_bbox(top)
        if not bb:
            raise RuntimeError("thumb not found")
        sx = (bb[0] + bb[2]) // 2
        print("thumb bbox top:", bb, "logical:", tuple(round(v / scale) for v in bb))

        # 1) click the track well below the thumb -> page down
        click(hwnd, sx, bb[3] + 40)
        page = capture(hwnd)
        page.save(os.path.join(TOOLS, "capture-sb-page.png"))

        # 2) back to the top via wheel, then drag the thumb to the bottom
        wheel(hwnd, int(cw * 0.72), int(ch * 0.5), 20, up=True)
        back = capture(hwnd)
        b2 = thumb_bbox(back)
        if b2:
            y0 = (b2[1] + b2[3]) // 2
            move(hwnd, sx, y0, 0.15)
            post(hwnd, 0x0201, 1, lp(sx, y0))
            time.sleep(0.12)
            for step in range(1, 7):
                yy = y0 + (ch - 60 - y0) * step // 6
                post(hwnd, 0x0200, 0, lp(sx, yy))
                time.sleep(0.06)
            post(hwnd, 0x0202, 0, lp(sx, ch - 60))
            time.sleep(0.35)
        drag = capture(hwnd)
        drag.save(os.path.join(TOOLS, "capture-sb-drag.png"))

        # 3) wheel up to the top, then down to the bottom
        wheel(hwnd, int(cw * 0.72), int(ch * 0.5), 20, up=True)
        top2 = capture(hwnd)
        wheel(hwnd, int(cw * 0.72), int(ch * 0.5), 20, up=False)
        bottom = capture(hwnd)
        bottom.save(os.path.join(TOOLS, "capture-sb-bottom.png"))

        content = (int(cw * 0.55), 120, min(bb[0] - 6, cw - 40), ch - 10)
        print("content diff top->page    : %.2f (expect > 1)" % diff(top, page, content))
        print("content diff page->back   : %.2f (expect > 1, back to top)" % diff(page, back, content))
        print("content diff back->drag   : %.2f (expect > 1)" % diff(back, drag, content))
        print("content diff top2->top    : %.2f (expect ~0)" % diff(top2, top, content))
        print("content diff drag->bottom : %.2f (expect ~0, both at max)" % diff(drag, bottom, content))
        print("thumb bbox bottom:", thumb_bbox(bottom))
    finally:
        subprocess.run(["taskkill", "/F", "/IM", "audcore-midi-control.exe"], capture_output=True)
        time.sleep(0.4)
        with open(CFG, "wb") as f:
            f.write(raw)
        print("settings restored")


if __name__ == "__main__":
    main()
