#!/usr/bin/env python3
# created: 2026-12-18 | branch: feat/063-docs-screenshots-e2e | author: Larry Klosowski (Claude Opus 5.5, SHOTS lane)
# status: active
"""Screenshot a region of the run's private X display to PNG (standard library only).

    xshot.py OUT.png X Y WIDTH HEIGHT

Used by capture.py when the webview's own snapshot (WebDriver "Take Screenshot") does not answer,
and for native windows the webview cannot see. Reads the display's pixels with XGetImage (ctypes
over libX11, as scripts/ci/linux-native-acceptance/x11_windows.py does) and writes an RGB PNG with
zlib. Refuses to run without DISPLAY.
"""
import ctypes
import ctypes.util
import os
import struct
import sys
import zlib


class XImage(ctypes.Structure):
    _fields_ = [
        ("width", ctypes.c_int), ("height", ctypes.c_int), ("xoffset", ctypes.c_int),
        ("format", ctypes.c_int), ("data", ctypes.POINTER(ctypes.c_ubyte)),
        ("byte_order", ctypes.c_int), ("bitmap_unit", ctypes.c_int),
        ("bitmap_bit_order", ctypes.c_int), ("bitmap_pad", ctypes.c_int), ("depth", ctypes.c_int),
        ("bytes_per_line", ctypes.c_int), ("bits_per_pixel", ctypes.c_int),
        ("red_mask", ctypes.c_ulong), ("green_mask", ctypes.c_ulong), ("blue_mask", ctypes.c_ulong),
    ]


Z_PIXMAP = 2
ALL_PLANES = ctypes.c_ulong(-1).value


def png(width, height, rows):
    def chunk(kind, data):
        c = kind + data
        return struct.pack(">I", len(data)) + c + struct.pack(">I", zlib.crc32(c) & 0xFFFFFFFF)
    raw = b"".join(b"\x00" + r for r in rows)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def grab(x0, y0, w, h):
    if not os.environ.get("DISPLAY"):
        raise SystemExit("xshot: DISPLAY is not set")
    x = ctypes.CDLL(ctypes.util.find_library("X11") or "libX11.so.6")
    x.XOpenDisplay.restype = ctypes.c_void_p
    x.XOpenDisplay.argtypes = [ctypes.c_char_p]
    x.XDefaultRootWindow.restype = ctypes.c_ulong
    x.XDefaultRootWindow.argtypes = [ctypes.c_void_p]
    x.XGetImage.restype = ctypes.POINTER(XImage)
    x.XGetImage.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_int, ctypes.c_uint,
                            ctypes.c_uint, ctypes.c_ulong, ctypes.c_int]
    x.XDestroyImage = None  # a macro in Xlib; the image is freed with the process
    x.XCloseDisplay.argtypes = [ctypes.c_void_p]
    dpy = x.XOpenDisplay(None)
    if not dpy:
        raise SystemExit("xshot: cannot open the display")
    try:
        img = x.XGetImage(dpy, x.XDefaultRootWindow(dpy), x0, y0, w, h, ALL_PLANES, Z_PIXMAP)
        if not img:
            raise SystemExit("xshot: XGetImage failed")
        im = img.contents
        if im.bits_per_pixel != 32:
            raise SystemExit(f"xshot: {im.bits_per_pixel} bits per pixel is not handled")
        buf = ctypes.string_at(im.data, im.bytes_per_line * im.height)
        rows = []
        for r in range(im.height):
            line = buf[r * im.bytes_per_line: r * im.bytes_per_line + im.width * 4]
            # ZPixmap 32 bpp little-endian: B, G, R, X per pixel.
            rgb = bytearray(im.width * 3)
            rgb[0::3] = line[2::4]
            rgb[1::3] = line[1::4]
            rgb[2::3] = line[0::4]
            rows.append(bytes(rgb))
        return png(im.width, im.height, rows)
    finally:
        x.XCloseDisplay(dpy)


if __name__ == "__main__":
    if len(sys.argv) != 6:
        raise SystemExit("usage: xshot.py OUT.png X Y WIDTH HEIGHT")
    out = sys.argv[1]
    data = grab(*(int(v) for v in sys.argv[2:]))
    open(out, "wb").write(data)
