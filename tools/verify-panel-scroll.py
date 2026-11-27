# -*- coding: utf-8 -*-
"""Verify the bindings-panel scrollbar now matches the settings panel one.

Checks: slim rounded thumb only (no up/down arrow buttons, no track band),
wheel scrolling, track paging above/below the thumb, thumb drag to the bottom
and back to the top, and that the thumb never leaves its track.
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
    user32.PrintWindow(hwnd, mem, 1)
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


def move(hwnd, x, y, wait=0.2):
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


THUMB_IDLE = (74, 98, 120)
THUMB_HOT = (106, 138, 168)


def is_thumb(px):
    r, g, b = px
    return ((abs(r - THUMB_IDLE[0]) < 12 and abs(g - THUMB_IDLE[1]) < 12 and abs(b - THUMB_IDLE[2]) < 14)
            or (abs(r - THUMB_HOT[0]) < 12 and abs(g - THUMB_HOT[1]) < 12 and abs(b - THUMB_HOT[2]) < 14))


def thumb_bbox(img):
    w, h = img.size
    px = img.load()
    xs, ys = [], []
    for x in range(w - 60, w - 4):
        for y in range(60, h - 4):
            if is_thumb(px[x, y]):
                xs.append(x)
                ys.append(y)
    if not xs:
        return None
    return min(xs), min(ys), max(xs), max(ys)


def count_color(img, box, color, tol=8):
    """How many pixels inside box match color (used to detect arrow buttons)."""
    sub = img.crop(box)
    px = sub.load()
    n = 0
    for y in range(sub.size[1]):
        for x in range(sub.size[0]):
            r, g, b = px[x, y]
            if abs(r - color[0]) < tol and abs(g - color[1]) < tol and abs(b - color[2]) < tol:
                n += 1
    return n


def main():
    with open(CFG, "rb") as f:
        raw = f.read()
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

        top = capture(hwnd)
        top.save(os.path.join(TOOLS, "capture-bind-top.png"))
        bb = thumb_bbox(top)
        if not bb:
            raise RuntimeError("thumb not found")
        sx = (bb[0] + bb[2]) // 2
        print("thumb bbox:", bb, "width px:", bb[2] - bb[0] + 1,
              "logical width:", round((bb[2] - bb[0] + 1) / scale, 1))

        # old arrow buttons sat at the very top / bottom of the list and were
        # filled with rgb(0x38,0x3c,0x46); the new design must have none of that.
        band = (bb[0] - 2, 100, bb[2] + 3, ch - 10)
        arrows = count_color(top, band, (0x38, 0x3C, 0x46))
        print("arrow-button pixels in band:", arrows, "(expect 0)")

        # 1) wheel down
        wheel(hwnd, int(cw * 0.86), int(ch * 0.5), 3, up=False)
        w1 = capture(hwnd)
        w1.save(os.path.join(TOOLS, "capture-bind-wheel.png"))
        b1 = thumb_bbox(w1)
        print("thumb after wheel:", b1, "(should move down)", "moved:", b1[1] - bb[1] if b1 else None)

        # 2) wheel back to the top
        wheel(hwnd, int(cw * 0.86), int(ch * 0.5), 30, up=True)
        back = capture(hwnd)
        b2 = thumb_bbox(back)
        print("thumb back at top:", b2)

        # 3) click the track well below the thumb -> page down
        click(hwnd, sx, bb[3] + 60)
        page = capture(hwnd)
        page.save(os.path.join(TOOLS, "capture-bind-page.png"))
        b3 = thumb_bbox(page)
        print("thumb after track click below:", b3)

        # 4) the thumb is now at the bottom; click the empty track above it -> page up
        click(hwnd, sx, (bb[1] + b3[1]) // 2)
        pup = capture(hwnd)
        b4 = thumb_bbox(pup)
        print("thumb after track click above:", b4)

        # 5) drag the thumb to the bottom, then to the very top
        wheel(hwnd, int(cw * 0.86), int(ch * 0.5), 30, up=True)
        start = capture(hwnd)
        sbb = thumb_bbox(start)
        y0 = (sbb[1] + sbb[3]) // 2
        move(hwnd, sx, y0, 0.15)
        post(hwnd, 0x0201, 1, lp(sx, y0))
        time.sleep(0.12)
        for step in range(1, 9):
            yy = y0 + (ch - 40 - y0) * step // 8
            post(hwnd, 0x0200, 0, lp(sx, yy))
            time.sleep(0.05)
        post(hwnd, 0x0202, 0, lp(sx, ch - 40))
        time.sleep(0.35)
        bottom = capture(hwnd)
        bottom.save(os.path.join(TOOLS, "capture-bind-bottom.png"))
        b5 = thumb_bbox(bottom)
        print("thumb after drag down:", b5, "(expect flush with list bottom)")

        # 6) drag far past the end: must clamp, not overshoot
        yb = (b5[1] + b5[3]) // 2
        move(hwnd, sx, yb, 0.12)
        post(hwnd, 0x0201, 1, lp(sx, yb))
        time.sleep(0.1)
        post(hwnd, 0x0200, 0, lp(sx, ch + 200))
        time.sleep(0.2)
        post(hwnd, 0x0202, 0, lp(sx, ch + 200))
        time.sleep(0.3)
        over = capture(hwnd)
        b6 = thumb_bbox(over)
        print("thumb after over-drag:", b6, "(must equal previous)")

        # 7) hover the thumb: it must light up (no arrows anywhere near it)
        wheel(hwnd, int(cw * 0.86), int(ch * 0.5), 30, up=True)
        base = capture(hwnd)
        hb = thumb_bbox(base)
        move(hwnd, sx, (hb[1] + hb[3]) // 2, 0.35)
        hot = capture(hwnd)
        hot.save(os.path.join(TOOLS, "capture-bind-hover.png"))
        hot_px = count_color(hot, hb, THUMB_HOT, tol=10)
        print("hovered thumb pixels:", hot_px, "(expect > 100, thumb turns lighter)")
        why = []
        px = top.load()
        for y in range(band[1], band[3], 1):
            for x in range(band[0], band[2], 1):
                r, g, b = px[x, y]
                if abs(r - 0x38) < 8 and abs(g - 0x3C) < 8 and abs(b - 0x46) < 8:
                    why.append((x, y))
        if why:
            print("grey 0x383c46 pixels in band:", len(why), "x range:", min(p[0] for p in why),
                  max(p[0] for p in why), "y range:", min(p[1] for p in why), max(p[1] for p in why))

        content = (int(cw * 0.70), 120, bb[0] - 6, ch - 10)
        print("content diff top->wheel  : %.2f (expect > 1)" % diff(top, w1, content))
        print("content diff wheel->top  : %.2f (expect > 1, back to top)" % diff(w1, back, content))
        print("content diff top->page   : %.2f (expect > 1)" % diff(back, page, content))
        print("content diff page->pageup: %.2f (expect > 1)" % diff(page, pup, content))
        print("content diff top->bottom : %.2f (expect > 1)" % diff(back, bottom, content))
        print("content diff bottom->over: %.2f (expect ~0, clamped)" % diff(bottom, over, content))
    finally:
        with open(CFG, "wb") as f:
            f.write(raw)
        subprocess.run(["taskkill", "/F", "/IM", "audcore-midi-control.exe"], capture_output=True)
    print("done")


if __name__ == "__main__":
    main()
