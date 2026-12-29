#!/usr/bin/env python3
"""Deep GUI click-through QA harness for ApiForge.

Launches the release binary under a private Xvfb display with a fresh
APIFORGE_HOME, drives real X11 input events (XTest via ctypes), captures
screenshots (XGetImage via ctypes), OCRs them with tesseract and asserts the
expected UI text at every step.

Stdlib only for X11/OCR plumbing; Pillow is used when present for PNG
encoding / OCR preprocessing, otherwise a tiny pure-stdlib PNG writer is used.

Usage:
    python3 scripts/gui-clickthrough.py [--bin target/release/apiforge]
        [--display :95] [--artifacts-dir DIR] [--skip-build] [--keep-open]

Exit status is 0 only when no step FAILed (SKIPs are reported honestly and
do not fail the run). Evidence (PNG + OCR text/TSV) is written under
~/.hermes/cache/qa-artifacts/<timestamp>/ (outside the repo).
"""

import argparse
import ctypes
import csv
import datetime as _dt
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import threading
import time
import zlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from gui_readiness import stable_frame, wait_for_text

# ---------------------------------------------------------------------------
# X11 / XTest bindings (ctypes)
# ---------------------------------------------------------------------------

X11 = ctypes.CDLL("libX11.so.6")
XTST = ctypes.CDLL("libXtst.so.6")

c_void_p = ctypes.c_void_p
c_ulong = ctypes.c_ulong
c_int = ctypes.c_int
c_uint = ctypes.c_uint

X11.XOpenDisplay.restype = c_void_p
X11.XOpenDisplay.argtypes = [ctypes.c_char_p]
X11.XCloseDisplay.argtypes = [c_void_p]
X11.XDefaultRootWindow.restype = c_ulong
X11.XDefaultRootWindow.argtypes = [c_void_p]
X11.XDefaultScreen.argtypes = [c_void_p]
X11.XDisplayWidth.argtypes = [c_void_p, c_int]
X11.XDisplayWidth.restype = c_int
X11.XDisplayHeight.argtypes = [c_void_p, c_int]
X11.XDisplayHeight.restype = c_int
X11.XStringToKeysym.restype = c_ulong
X11.XStringToKeysym.argtypes = [ctypes.c_char_p]
X11.XKeysymToKeycode.restype = c_uint
X11.XKeysymToKeycode.argtypes = [c_void_p, c_ulong]
X11.XFlush.argtypes = [c_void_p]
X11.XSync.argtypes = [c_void_p, c_int]
X11.XSetInputFocus.argtypes = [c_void_p, c_ulong, c_int, c_ulong]
X11.XRaiseWindow.argtypes = [c_void_p, c_ulong]
X11.XSetErrorHandler.argtypes = [ctypes.c_void_p]
X11.XSetErrorHandler.restype = c_void_p
X11.XFetchName.argtypes = [c_void_p, c_ulong, ctypes.POINTER(ctypes.c_char_p)]
X11.XFree.argtypes = [c_void_p]
X11.XQueryTree.argtypes = [
    c_void_p, c_ulong,
    ctypes.POINTER(c_ulong), ctypes.POINTER(c_ulong),
    ctypes.POINTER(ctypes.POINTER(c_ulong)), ctypes.POINTER(c_uint),
]
X11.XGetGeometry.argtypes = [
    c_void_p, c_ulong,
    ctypes.POINTER(c_ulong), ctypes.POINTER(c_int), ctypes.POINTER(c_int),
    ctypes.POINTER(c_uint), ctypes.POINTER(c_uint),
    ctypes.POINTER(c_uint), ctypes.POINTER(c_uint),
]
X11.XTranslateCoordinates.argtypes = [
    c_void_p, c_ulong, c_ulong, c_int, c_int,
    ctypes.POINTER(c_int), ctypes.POINTER(c_int), ctypes.POINTER(c_ulong),
]
X11.XGetImage.restype = c_void_p
X11.XGetImage.argtypes = [c_void_p, c_ulong, c_int, c_int, c_uint, c_uint, c_ulong, c_int]
X11.XDestroyImage.argtypes = [c_void_p]

XTST.XTestFakeMotionEvent.argtypes = [c_void_p, c_int, c_int, c_int, c_ulong]
XTST.XTestFakeButtonEvent.argtypes = [c_void_p, c_uint, c_int, c_ulong]
XTST.XTestFakeKeyEvent.argtypes = [c_void_p, c_uint, c_int, c_ulong]


class XImage(ctypes.Structure):
    _fields_ = [
        ("width", c_int), ("height", c_int), ("xoffset", c_int), ("format", c_int),
        ("data", ctypes.POINTER(ctypes.c_ubyte)), ("byte_order", c_int),
        ("bitmap_unit", c_int), ("bitmap_bit_order", c_int), ("bitmap_pad", c_int),
        ("depth", c_int), ("bytes_per_line", c_int), ("bits_per_pixel", c_int),
        ("red_mask", c_ulong), ("green_mask", c_ulong), ("blue_mask", c_ulong),
    ]


ALIASES = {
    "ctrl": "Control_L", "shift": "Shift_L", "alt": "Alt_L", "enter": "Return",
    "esc": "Escape", "del": "Delete", "bs": "BackSpace", "tab": "Tab",
    "space": "space",
}


class X:
    def __init__(self, display):
        self.display = display
        self.dpy = X11.XOpenDisplay(display.encode())
        if not self.dpy:
            raise RuntimeError(f"cannot open X display {display}")
        # Ignore non-fatal X protocol errors (e.g. focus on a just-mapped window).
        self._errhandler = ctypes.CFUNCTYPE(c_int, c_void_p, c_void_p)(
            lambda d, e: 0
        )
        X11.XSetErrorHandler(ctypes.cast(self._errhandler, c_void_p))
        self.screen = X11.XDefaultScreen(self.dpy)
        self.root = X11.XDefaultRootWindow(self.dpy)
        self.win = None
        self.offset = (0, 0)

    def close(self):
        if self.dpy:
            X11.XCloseDisplay(self.dpy)
            self.dpy = None

    # -- window discovery ---------------------------------------------------
    def _children(self, win):
        root_ret, parent_ret = c_ulong(), c_ulong()
        kids = ctypes.POINTER(c_ulong)()
        n = c_uint()
        if not X11.XQueryTree(self.dpy, win, ctypes.byref(root_ret), ctypes.byref(parent_ret),
                              ctypes.byref(kids), ctypes.byref(n)):
            return []
        out = [kids[i] for i in range(n.value)]
        if kids:
            X11.XFree(kids)
        return out

    def _name(self, win):
        name = ctypes.c_char_p()
        if X11.XFetchName(self.dpy, win, ctypes.byref(name)) and name.value:
            s = name.value.decode("utf-8", "replace")
            X11.XFree(name)
            return s
        return ""

    def find_window(self, title="ApiForge", timeout=10.0):
        # Xvfb has no window manager, so the first mapped top-level with the
        # title is the app. Use xwininfo to wait for IsViewable and get root
        # geometry (XSetInputFocus fails with BadMatch on unmapped windows).
        deadline = time.time() + timeout
        while time.time() < deadline:
            r = subprocess.run(
                ["xwininfo", "-display", self.display, "-name", title],
                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True,
            )
            if r.returncode == 0 and "IsViewable" in r.stdout:
                wid = re.search(r"Window id:\s*(0x[0-9a-fA-F]+)", r.stdout)
                ax = re.search(r"Absolute upper-left X:\s*(-?\d+)", r.stdout)
                ay = re.search(r"Absolute upper-left Y:\s*(-?\d+)", r.stdout)
                w = re.search(r"Width:\s*(\d+)", r.stdout)
                h = re.search(r"Height:\s*(\d+)", r.stdout)
                if wid and ax and ay and w and h:
                    self.win = int(wid.group(1), 16)
                    self.offset = (int(ax.group(1)), int(ay.group(1)))
                    self.size = (int(w.group(1)), int(h.group(1)))
                    return self.win
            time.sleep(0.05)
        return None

    def _locate(self, win):
        # Geometry + translate to root coordinates.
        root_ret, x, y, w, h, bw, depth = (c_ulong(), c_int(), c_int(), c_uint(),
                                           c_uint(), c_uint(), c_uint())
        X11.XGetGeometry(self.dpy, win, ctypes.byref(root_ret), ctypes.byref(x),
                         ctypes.byref(y), ctypes.byref(w), ctypes.byref(h),
                         ctypes.byref(bw), ctypes.byref(depth))
        rx, ry, child = c_int(), c_int(), c_ulong()
        X11.XTranslateCoordinates(self.dpy, win, self.root, 0, 0,
                                  ctypes.byref(rx), ctypes.byref(ry), ctypes.byref(child))
        self.offset = (rx.value, ry.value)
        self.size = (w.value, h.value)

    def focus(self):
        if self.win:
            X11.XRaiseWindow(self.dpy, self.win)
            X11.XSetInputFocus(self.dpy, self.win, 1, 0)  # RevertToPointerRoot
            X11.XSync(self.dpy, 0)
            time.sleep(0.15)

    # -- input --------------------------------------------------------------
    def move(self, x, y, dt=0.05):
        XTST.XTestFakeMotionEvent(self.dpy, -1, int(x), int(y), 0)
        X11.XSync(self.dpy, 0)
        time.sleep(dt)

    def click(self, x, y, button=1, settle=0.25):
        self.move(x, y, 0.08)
        XTST.XTestFakeButtonEvent(self.dpy, button, 1, 0)
        X11.XSync(self.dpy, 0)
        time.sleep(0.05)
        XTST.XTestFakeButtonEvent(self.dpy, button, 0, 0)
        X11.XSync(self.dpy, 0)
        time.sleep(settle)

    def scroll(self, x, y, notches, settle=0.3):
        """Wheel scroll at (x, y): positive = down, negative = up."""
        self.move(x, y, 0.08)
        btn = 5 if notches > 0 else 4
        for _ in range(abs(notches)):
            XTST.XTestFakeButtonEvent(self.dpy, btn, 1, 0)
            XTST.XTestFakeButtonEvent(self.dpy, btn, 0, 0)
            X11.XSync(self.dpy, 0)
            time.sleep(0.04)
        time.sleep(settle)

    def _keycode(self, name):
        name = ALIASES.get(name.lower(), name)
        ks = X11.XStringToKeysym(name.encode())
        if ks == 0:
            raise RuntimeError(f"unknown keysym {name}")
        return X11.XKeysymToKeycode(self.dpy, ks)

    def key(self, name, mods=(), settle=0.2):
        for m in mods:
            XTST.XTestFakeKeyEvent(self.dpy, self._keycode(m), 1, 0)
        XTST.XTestFakeKeyEvent(self.dpy, self._keycode(name), 1, 0)
        X11.XSync(self.dpy, 0)
        time.sleep(0.04)
        XTST.XTestFakeKeyEvent(self.dpy, self._keycode(name), 0, 0)
        for m in reversed(mods):
            XTST.XTestFakeKeyEvent(self.dpy, self._keycode(m), 0, 0)
        X11.XSync(self.dpy, 0)
        time.sleep(settle)

    def type_local_url(self, url):
        symbols = {":": ("semicolon", ("shift",)), "/": ("slash", ()),
                   ".": ("period", ())}
        for char in url:
            name, mods = symbols.get(char, (char, ()))
            self.key(name, mods, settle=0)

    # -- screenshot ---------------------------------------------------------
    def grab(self):
        """Return (width, height, rgb_bytes) for the whole root window."""
        w = X11.XDisplayWidth(self.dpy, self.screen)
        h = X11.XDisplayHeight(self.dpy, self.screen)
        ZPIXMAP = 2
        AllPlanes = ~0 & 0xFFFFFFFFFFFFFFFF
        ptr = X11.XGetImage(self.dpy, self.root, 0, 0, w, h, AllPlanes, ZPIXMAP)
        if not ptr:
            raise RuntimeError("XGetImage failed")
        try:
            img = ctypes.cast(ptr, ctypes.POINTER(XImage)).contents
            bpl = img.bytes_per_line
            raw = ctypes.string_at(img.data, bpl * h)
            bpp = img.bits_per_pixel
            rm, gm, bm = img.red_mask, img.green_mask, img.blue_mask
            rgb = bytearray(w * h * 3)
            # Typical 32bpp little-endian Xvfb layout: B,G,R,X
            if bpp == 32 and img.byte_order == 0 and rm == 0xFF0000 and gm == 0xFF00 and bm == 0xFF:
                for channel in range(3):
                    rgb[channel::3] = raw[2 - channel::4]
            else:
                # Generic fallback: honour masks per pixel.
                def shift(mask):
                    s = 0
                    while mask and not (mask & 1):
                        mask >>= 1
                        s += 1
                    return s
                sr, sg, sb = shift(rm), shift(gm), shift(bm)
                step = bpp // 8
                for row in range(h):
                    base = row * bpl
                    for x in range(w):
                        p = base + x * step
                        px = int.from_bytes(raw[p:p + step], "little")
                        o = (row * w + x) * 3
                        rgb[o] = (px & rm) >> sr
                        rgb[o + 1] = (px & gm) >> sg
                        rgb[o + 2] = (px & bm) >> sb
            return w, h, bytes(rgb)
        finally:
            X11.XDestroyImage(ptr)


# ---------------------------------------------------------------------------
# PNG + OCR helpers
# ---------------------------------------------------------------------------

try:
    from PIL import Image, ImageOps  # type: ignore
    HAVE_PIL = True
except Exception:  # pragma: no cover
    HAVE_PIL = False


def write_png_stdlib(path, w, h, rgb):
    def chunk(tag, data):
        c = struct.pack(">I", len(data)) + tag + data
        return c + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
    raw = bytearray()
    stride = w * 3
    for y in range(h):
        raw.append(0)
        raw.extend(rgb[y * stride:(y + 1) * stride])
    ihdr = struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n")
        f.write(chunk(b"IHDR", ihdr))
        f.write(chunk(b"IDAT", zlib.compress(bytes(raw), 6)))
        f.write(chunk(b"IEND", b""))


class OCR:
    """One OCR snapshot: words with root-window coordinates + normalized text."""

    def __init__(self, words, text, png_path, tsv_path, fallback=None):
        self.words = words
        self.text = text
        self.png_path = png_path
        self.tsv_path = tsv_path
        self.norm = normalize(text)
        self.compact = compact(text)
        self.fallback = fallback

    def retry(self, deadline=None):
        if callable(self.fallback):
            self.fallback = self.fallback(deadline)
        return self.fallback

    def find(self, needle, exact=False, ymin=None, ymax=None, xmin=None, xmax=None, nth=0):
        n = normalize(needle)
        hits = []
        for w in self.words:
            wn = normalize(w["text"])
            if not wn:
                continue
            if exact:
                ok = (wn == n) or (compact(w["text"]) == compact(needle))
            else:
                ok = (n in wn) or (compact(needle) in compact(w["text"]))
            if not ok:
                continue
            if ymin is not None and w["y"] < ymin:
                continue
            if ymax is not None and w["y"] > ymax:
                continue
            if xmin is not None and w["x"] < xmin:
                continue
            if xmax is not None and w["x"] > xmax:
                continue
            hits.append(w)
        if len(hits) <= nth:
            other = self.retry()
            return other.find(needle, exact, ymin, ymax, xmin, xmax, nth) if other else None
        return hits[nth]

    def has(self, phrase, deadline=None):
        if normalize(phrase) in self.norm or compact(phrase) in self.compact:
            return True
        other = self.retry(deadline)
        return other is not None and other.has(phrase, deadline)

    def missing(self, phrases, deadline=None):
        return [p for p in phrases if not self.has(p, deadline)]


def normalize(s):
    s = s.lower()
    s = re.sub(r"[^a-z0-9]+", " ", s)
    return " ".join(s.split())


def compact(s):
    return re.sub(r"[^a-z0-9]+", "", s.lower())


def parse_tsv(path, scale=1.0):
    words = []
    with open(path, newline="", encoding="utf-8") as f:
        reader = csv.DictReader(f, delimiter="\t", quoting=csv.QUOTE_NONE)
        for r in reader:
            t = (r.get("text") or "").strip()
            if not t:
                continue
            try:
                conf = float(r.get("conf") or -1)
            except ValueError:
                conf = -1
            if conf < 0:
                continue
            left = int(r["left"]) / scale
            top = int(r["top"]) / scale
            width = int(r["width"]) / scale
            height = int(r["height"]) / scale
            words.append({
                "text": t,
                "x": int(left + width / 2),
                "y": int(top + height / 2),
                "conf": conf,
            })
    return words


def ocr_image(png_path, tsv_base, scale=2.0, psm=11, threshold=False, deadline=None):
    """Run tesseract on png_path; returns OCR snapshot."""
    if HAVE_PIL:
        im = Image.open(png_path).convert("RGB")
        # The blue channel separates white text from orange buttons.
        gray = im.getchannel("B") if threshold else ImageOps.grayscale(im)
        inv = ImageOps.autocontrast(ImageOps.invert(gray))
        if scale != 1.0:
            inv = inv.resize((int(inv.width * scale), int(inv.height * scale)), Image.LANCZOS)
        if threshold:
            inv = inv.point(lambda p: 255 if p >= 160 else 0)
        prep = f"{tsv_base}.ocr.png"
        inv.save(prep)
        src = prep
    else:
        src = png_path
        scale = 1.0
    tsv = f"{tsv_base}.tsv"
    txt = f"{tsv_base}.txt"
    timeout = 15 if deadline is None else min(15, deadline - time.monotonic())
    if timeout <= 0:
        raise TimeoutError("OCR readiness deadline exceeded")
    try:
        subprocess.run(
            ["tesseract", src, tsv_base, "--psm", str(psm), "tsv", "txt"],
            check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            env={**os.environ, "OMP_THREAD_LIMIT": "1"}, timeout=timeout,
        )
    except subprocess.TimeoutExpired as exc:
        if deadline is None:
            raise
        raise TimeoutError("OCR readiness deadline exceeded") from exc
    words = parse_tsv(tsv, scale=scale)
    text = Path(txt).read_text(encoding="utf-8", errors="replace") if Path(txt).exists() else ""
    fallback = None
    if psm == 11:
        fallback = lambda deadline=None: ocr_image(
            png_path, f"{tsv_base}-fallback", scale, 6, True, deadline)
    return OCR(words, text, png_path, tsv, fallback)


class LocalResponse(BaseHTTPRequestHandler):
    def do_GET(self):
        body = b'{"ok":true}'
        content_type = "application/json"
        if self.path == "/wsdl":
            port = self.server.server_port
            body = f"""<definitions xmlns="http://schemas.xmlsoap.org/wsdl/"
                xmlns:soap="http://schemas.xmlsoap.org/wsdl/soap/" targetNamespace="urn:qa">
              <portType name="QA"><operation name="Ping"><input message="PingIn"/></operation></portType>
              <service name="QA"><port name="QA"><soap:address location="http://127.0.0.1:{port}/"/>
              </port></service>
            </definitions>""".encode()
            content_type = "text/xml"
        else:
            self.server.requests_seen += 1
        self.send_response(200)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


# ---------------------------------------------------------------------------
# Harness
# ---------------------------------------------------------------------------

class StepResult:
    def __init__(self, name, status, detail="", artifacts=()):
        self.name = name
        self.status = status  # PASS / FAIL / SKIP
        self.detail = detail
        self.artifacts = list(artifacts)


class Harness:
    def __init__(self, args):
        self.args = args
        self.repo = Path(__file__).resolve().parent.parent
        self.bin = Path(args.bin) if args.bin else self.repo / "target" / "release" / "apiforge"
        if not self.bin.is_absolute():
            self.bin = (self.repo / self.bin).resolve()
        self.display = args.display
        self.art_root = Path(args.artifacts_dir).expanduser() if args.artifacts_dir else (
            Path.home() / ".hermes" / "cache" / "qa-artifacts" /
            _dt.datetime.now().strftime("%Y%m%d-%H%M%S")
        )
        self.art_root.mkdir(parents=True, exist_ok=True)
        self.home_dir = tempfile.mkdtemp(prefix="apiforge-qa-home-")
        self.app_log = self.art_root / "app.log"
        self.xvfb = None
        self.app = None
        self.x = None
        self.results = []
        self.step_no = 0
        self.ocr_cache = {}
        self._last = None  # last (png_path, ocr)
        self._last_capture = None
        self.live = None  # most recent OCR for the current screen state
        self.server = None

    # -- process management -------------------------------------------------
    def start_display(self):
        # If the requested display is already taken (stale lock), pick the next
        # free numeric display so we never disturb another X server.
        base = self.display
        chosen = base
        if re.fullmatch(r":\d+", base):
            n = int(base[1:])
            for off in range(0, 20):
                cand = f":{n + off}"
                if not os.path.exists(f"/tmp/.X{n + off}-lock"):
                    chosen = cand
                    break
        self.display = chosen
        self.xvfb = subprocess.Popen(
            ["Xvfb", self.display, "-screen", "0", "1400x900x24", "-nolisten", "tcp",
             "+extension", "GLX", "+extension", "RANDR", "+render", "+extension", "XTEST"],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        time.sleep(0.8)
        if self.xvfb.poll() is not None:
            raise RuntimeError(f"Xvfb failed to start on {self.display}")

    def start_app(self):
        # Keep runner QA offline and independent of the shipped sample endpoints.
        self.server = ThreadingHTTPServer(("127.0.0.1", 0), LocalResponse)
        self.server.requests_seen = 0
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        url = f"http://127.0.0.1:{self.server.server_port}/"
        store = {
            "version": 3,
            "collections": [{"id": "qa", "name": "Getting started", "items": [
                {"kind": "request", "data": {
                    "id": "qa-get", "name": "Get a post", "url": url,
                    "auth": {"type": "none"},
                }},
            ]}],
            "environments": [{"id": "qa-env", "name": "Local"}],
            "active_env": "Local",
        }
        Path(self.home_dir, "store.json").write_text(json.dumps(store), encoding="utf-8")
        env = dict(os.environ)
        env.pop("WAYLAND_DISPLAY", None)
        env["DISPLAY"] = self.display
        env["APIFORGE_HOME"] = self.home_dir
        env["LIBGL_ALWAYS_SOFTWARE"] = "1"
        logf = open(self.app_log, "wb")
        self.app = subprocess.Popen([str(self.bin)], stdout=logf, stderr=logf, env=env)
        self.x = X(self.display)
        win = self.x.find_window("ApiForge", timeout=15.0)
        if not win:
            raise RuntimeError("ApiForge window did not appear within 15s")
        self.x.focus()
        # wait for first real frame
        time.sleep(1.2)
        if self.app.poll() is not None:
            raise RuntimeError("ApiForge exited after opening its window")

    def cleanup(self):
        # Terminate the app first, close our X connection, and only then stop
        # Xvfb (otherwise XCloseDisplay/XSync raises a fatal XIO error).
        if self.app and self.app.poll() is None:
            try:
                self.app.terminate()
            except Exception:
                pass
            try:
                self.app.wait(timeout=3)
            except Exception:
                try:
                    self.app.kill()
                    self.app.wait(timeout=2)
                except Exception:
                    pass
        if self.x:
            try:
                self.x.close()
            except Exception:
                pass
            self.x = None
        if self.xvfb and self.xvfb.poll() is None:
            try:
                self.xvfb.terminate()
            except Exception:
                pass
            try:
                self.xvfb.wait(timeout=3)
            except Exception:
                try:
                    self.xvfb.kill()
                    self.xvfb.wait(timeout=2)
                except Exception:
                    pass
        if self.server:
            self.server.shutdown()
            self.server.server_close()
            self.server = None
        shutil.rmtree(self.home_dir, ignore_errors=True)

    # -- screenshot / OCR ---------------------------------------------------
    def snap(self, tag, fresh=True, deadline=None):
        """Capture a screenshot + OCR. Caches by tag unless fresh."""
        if not fresh and tag in self.ocr_cache:
            return self.ocr_cache[tag]
        self.step_no += 1
        safe = re.sub(r"[^A-Za-z0-9._-]+", "_", tag)[:60]
        png = self.art_root / f"{self.step_no:02d}-{safe}.png"
        base = self.art_root / f"{self.step_no:02d}-{safe}"
        timeout = 5.0 if deadline is None else deadline - time.monotonic()
        if timeout <= 0:
            raise TimeoutError("Screenshot readiness deadline exceeded")
        w, h, rgb = stable_frame(self.x.grab, timeout=timeout)
        if HAVE_PIL:
            Image.frombytes("RGB", (w, h), rgb).save(png)
        else:
            write_png_stdlib(png, w, h, rgb)
        self._last_capture = png
        ocr = ocr_image(str(png), str(base), deadline=deadline)
        self.ocr_cache[tag] = ocr
        self._last = (png, ocr)
        self.live = ocr
        return ocr

    def wait_for_text(self, tag, expect, timeout=10.0):
        """Use fresh screenshots, not the cached or merely stable prior UI."""
        return wait_for_text(
            lambda deadline: self.snap(tag, fresh=True, deadline=deadline),
            expect, timeout=timeout,
        )

    def invalidate(self):
        self.live = None

    def click_xy(self, x, y):
        self.x.click(x, y)
        self.invalidate()

    def click_word(self, needle, exact=False, ymin=None, ymax=None, xmin=None, xmax=None,
                   nth=0, settle=0.35):
        ocr = self.live if self.live is not None else self.snap("probe")
        w = ocr.find(needle, exact=exact, ymin=ymin, ymax=ymax, xmin=xmin, xmax=xmax, nth=nth)
        if not w:
            ocr = self.snap("probe", fresh=True)
            w = ocr.find(needle, exact=exact, ymin=ymin, ymax=ymax, xmin=xmin, xmax=xmax, nth=nth)
        if not w:
            raise RuntimeError(f"OCR could not find {needle!r} to click")
        self.click_xy(w["x"], w["y"])
        time.sleep(settle)
        return w

    def close_modal(self):
        # egui modals close on a press outside the modal rect. Keyboard events
        # are not delivered reliably under bare Xvfb (no window manager), so
        # click the empty bottom-left corner of the sidebar as a safe backdrop
        # target; it never overlaps an interactive control.
        ox, oy = self.x.offset
        self.x.click(ox + 6, oy + self.x.size[1] - 6, settle=0.35)
        self.invalidate()

    # -- step recording -----------------------------------------------------
    def record(self, name, status, detail="", artifacts=()):
        if not artifacts and self._last_capture:
            artifacts = (self._last_capture,)
            if self._last and self._last[0] == self._last_capture:
                artifacts += (self._last[1].tsv_path,)
        self.results.append(StepResult(name, status, detail, artifacts))
        icon = {"PASS": "PASS", "FAIL": "FAIL", "SKIP": "SKIP"}[status]
        print(f"[{icon}] {name}" + (f" — {detail}" if detail else ""))
        return status == "PASS"

    def check(self, name, ocr, expect=(), forbid=()):
        missing = ocr.missing(expect)
        present_forbidden = [p for p in forbid if ocr.has(p)]
        arts = [ocr.png_path, ocr.tsv_path, Path(ocr.tsv_path).with_suffix(".txt")]
        if isinstance(ocr.fallback, OCR):
            arts.extend([ocr.fallback.tsv_path, Path(ocr.fallback.tsv_path).with_suffix(".txt")])
        if missing or present_forbidden:
            bits = []
            if missing:
                bits.append("missing OCR text: " + ", ".join(repr(m) for m in missing))
            if present_forbidden:
                bits.append("unexpected OCR text: " + ", ".join(repr(m) for m in present_forbidden))
            return self.record(name, "FAIL", "; ".join(bits), arts)
        return self.record(name, "PASS", f"verified {len(expect)} label(s)", arts)

    def assert_open_modal(self, name, button, title, expect, region=None, attempts=2):
        """Click a topbar button (via OCR) and assert the modal's text."""
        region = region or {}
        for attempt in range(1, attempts + 1):
            try:
                ocr = self.snap("probe", fresh=True)
                w = ocr.find(button, exact=True, **region)
                if not w:
                    w = ocr.find(button, **region)
                if not w:
                    raise RuntimeError(f"button {button!r} not visible in OCR")
                self.click_xy(w["x"], w["y"])
                time.sleep(0.5)
                ocr = self.wait_for_text(f"modal-{name}", expect)
                self.last_modal_ocr = ocr
                return self.record(name, "PASS", f"modal {title!r} opened with {len(expect)} labels",
                                   [ocr.png_path, ocr.tsv_path])
            except Exception as e:  # noqa: BLE001
                if attempt == attempts:
                    return self.record(name, "FAIL", f"exception: {e}")
            self.close_modal()
        return False

    # -- flows --------------------------------------------------------------
    def flow_startup(self):
        ocr = self.snap("startup")
        expect = [
            "ApiForge", "Default", "Local", "Collections", "Getting started",
            "Get a post", "Params", "Auth", "Headers", "Body",
            "Settings", "Proxy", "SOAP", "Runner", "Send",
        ]
        self.check("startup: main window labels visible", ocr, expect)

    def _open_auth_selector(self, ocr):
        """Click the AUTH TYPE combo on the current Auth tab screen."""
        # Prefer the current value word next to the AUTH TYPE label.
        w = ocr.find("No", exact=True, ymin=240, ymax=340) or ocr.find("EdgeGrid", ymin=240, ymax=340)
        if w:
            self.click_xy(w["x"] + 14, w["y"])
        else:
            lab = ocr.find("AUTH", exact=True, ymin=240, ymax=340)
            if not lab:
                raise RuntimeError("AUTH TYPE label not found")
            self.click_xy(lab["x"] + 100, lab["y"])
        time.sleep(0.5)

    def flow_auth_dropdown(self):
        # Switch the request editor to the Auth tab.
        try:
            self.click_word("Auth", exact=True, ymin=95, ymax=240)
        except Exception as e:  # noqa: BLE001
            self.record("auth: open Auth tab", "FAIL", str(e))
            return
        ocr = self.snap("auth-tab")
        if ocr.missing(["AUTH TYPE", "No auth"]):
            self.record("auth: Auth tab shows AUTH TYPE selector", "FAIL",
                        "missing: " + ", ".join(ocr.missing(["AUTH TYPE", "No auth"])))
            return
        self.record("auth: Auth tab shows AUTH TYPE selector", "PASS")

        # Open the auth type dropdown. It has a fixed-height scrollable list,
        # so verify the upper half, wheel-scroll, then verify the lower half.
        try:
            self._open_auth_selector(ocr)
            ocr = self.snap("auth-dropdown-top")
        except Exception as e:  # noqa: BLE001
            self.record("auth: dropdown shows standard auth types", "FAIL", str(e))
            return
        top_expect = ["Inherit auth from parent", "No auth", "Bearer token", "Basic auth",
                      "API key", "OAuth 2.0"]
        self.check("auth: dropdown shows standard auth types", ocr, top_expect)

        # Scroll a little: OAuth 1.0 / AWS / Digest / JWT.
        self.x.scroll(440, 430, 2)
        ocr = self.snap("auth-dropdown-mid")
        mid_expect = ["OAuth 1.0 auth", "AWS Signature v4", "Digest auth", "JWT bearer"]
        self.check("auth: dropdown includes OAuth 1.0 / AWS v4 / Digest / JWT", ocr, mid_expect)

        # Scroll further: Hawk / NTLM / EdgeGrid / ASAP.
        self.x.scroll(440, 430, 6)
        ocr = self.snap("auth-dropdown-bottom")
        bottom_expect = ["Hawk auth", "NTLM auth", "Akamai EdgeGrid", "Atlassian ASAP"]
        self.check("auth: dropdown includes Hawk / NTLM / EdgeGrid / ASAP", ocr, bottom_expect)

        # Select Akamai EdgeGrid and verify its fields render.
        try:
            w = ocr.find("EdgeGrid") or ocr.find("Akamai")
            if not w:
                raise RuntimeError("EdgeGrid option not found in OCR")
            self.click_xy(w["x"], w["y"])
            time.sleep(0.5)
            ocr = self.snap("auth-edgegrid")
            self.check("auth: selecting Akamai EdgeGrid shows its fields", ocr,
                       ["AUTH TYPE", "Akamai EdgeGrid", "CLIENT TOKEN", "ACCESS TOKEN"])
        except Exception as e:  # noqa: BLE001
            self.record("auth: selecting Akamai EdgeGrid shows its fields", "FAIL", str(e))

        # Switch to Atlassian ASAP via the selector and verify fields.
        try:
            ocr = self.snap("probe", fresh=True)
            self._open_auth_selector(ocr)
            ocr = self.snap("auth-dropdown-2")
            # Scroll to the bottom of the list for ASAP.
            self.x.scroll(440, 430, 10)
            ocr = self.snap("auth-dropdown-2-bottom")
            w = ocr.find("ASAP") or ocr.find("Atlassian")
            if not w:
                raise RuntimeError("Atlassian ASAP option not found in dropdown")
            self.click_xy(w["x"], w["y"])
            time.sleep(0.5)
            ocr = self.snap("auth-asap")
            self.check("auth: selecting Atlassian ASAP shows its fields", ocr,
                       ["Atlassian ASAP", "ISSUER", "KEY ID", "AUDIENCE"])
            self.x.scroll(1100, 420, 5)
            ocr = self.snap("auth-asap-private-key")
            self.check("auth: ASAP private key field visible after scrolling", ocr,
                       ["PRIVATE KEY", "PKCS"])
        except Exception as e:  # noqa: BLE001
            self.record("auth: selecting Atlassian ASAP shows its fields", "FAIL", str(e))

    def flow_proxy(self):
        opened = self.assert_open_modal(
            "proxy: modal opens from topbar",
            "Proxy", "Proxy interceptor",
            ["Proxy interceptor", "PORT", "CAPTURED REQUESTS", "No requests captured yet", "Start"],
            region={"ymin": 0, "ymax": 60},
        )
        if not opened:
            self.close_modal()
            return
        # Start proxy
        try:
            port = self.last_modal_ocr.find("8888", exact=True, ymin=350, xmin=300, xmax=700)
            if not port:
                raise RuntimeError("proxy port input not found")
            self.click_xy(port["x"], port["y"])
            self.x.key("a", ("ctrl",))
            self.x.key("0")
            ocr = self.snap("probe", fresh=True)
            start = ocr.find("Start", exact=True)
            if not start:
                raise RuntimeError("Start button not found")
            self.click_xy(start["x"], start["y"])
            time.sleep(1.2)
            ocr = self.snap("proxy-running")
            ok = self.check("proxy: Start shows RUNNING chip and listening URL", ocr,
                            ["RUNNING", "127.0.0.1", "Stop", "PROXY"])
            if ok:
                # Stop proxy
                stop = ocr.find("Stop", exact=True)
                if not stop:
                    self.record("proxy: Stop returns to idle and removes chip", "FAIL", "Stop button not found")
                    return
                self.click_xy(stop["x"], stop["y"])
                time.sleep(1.0)
                ocr = self.snap("proxy-stopped")
                self.check("proxy: Stop returns to idle and removes chip", ocr,
                           ["Proxy interceptor", "Start"], forbid=["RUNNING"])
        except Exception as e:  # noqa: BLE001
            self.record("proxy: Start/Stop lifecycle", "FAIL", str(e))
        # Close modal
        self.close_modal()
        ocr = self.snap("proxy-closed")
        if ocr.has("Proxy interceptor"):
            self.record("proxy: modal closes via backdrop click", "FAIL", "modal still visible")
        else:
            self.record("proxy: modal closes via backdrop click", "PASS")

    def flow_share(self):
        # Open the workspace dropdown in the topbar and pick Share / Import.
        try:
            ocr = self.snap("probe", fresh=True)
            ws = ocr.find("Default", exact=True, ymin=0, ymax=60) or ocr.find("Default", ymin=0, ymax=60)
            if not ws:
                raise RuntimeError("workspace selector 'Default' not found in topbar")
            self.click_xy(ws["x"], ws["y"])
            time.sleep(0.5)
            ocr = self.snap("workspace-menu")
            item = ocr.find("Share") or ocr.find("Import workspace")
            if not item:
                raise RuntimeError("'Share / Import workspace…' item not found in menu")
            self.click_xy(item["x"], item["y"])
            time.sleep(0.6)
            expect = [
                "Share / Import workspace", "SHARE LINK", "ENCRYPT TO", "RELAYS",
                "Publish to Nostr", "Import as new workspace", "Copy share link",
                "Copy bundle JSON",
            ]
            ocr = self.wait_for_text("share-modal", expect)
            self.check("share: modal opens with export/share + import controls", ocr, expect)
        except Exception as e:  # noqa: BLE001
            self.record("share: modal opens with export/share + import controls", "FAIL", str(e))
            return
        self.close_modal()
        ocr = self.snap("share-closed")
        if ocr.has("Share / Import workspace"):
            self.record("share: modal closes via backdrop click", "FAIL", "modal still visible")
        else:
            self.record("share: modal closes via backdrop click", "PASS")

    def flow_settings(self):
        opened = self.assert_open_modal(
            "settings: modal shows stream threshold field",
            "Settings", "Settings",
            ["Settings", "Timeout", "Stream response body to disk above", "Done"],
            region={"ymin": 0, "ymax": 60},
        )
        if opened:
            ocr = getattr(self, "last_modal_ocr", None)
            # extra assertion on the stream threshold wording
            if ocr and not ocr.has("0 = never"):
                self.record("settings: stream threshold range hint visible", "FAIL",
                            "missing '0 = never' hint")
            elif ocr:
                self.record("settings: stream threshold range hint visible", "PASS")
            self.close_modal()
            ocr = self.snap("settings-closed")
            if ocr.has("Stream response body to disk above"):
                self.record("settings: modal closes via backdrop click", "FAIL", "modal still visible")
            else:
                self.record("settings: modal closes via backdrop click", "PASS")

    def flow_soap(self):
        opened = self.assert_open_modal(
            "soap: modal opens from topbar",
            "SOAP", "SOAP / WSDL",
            ["SOAP / WSDL", "WSDL URL", "Load WSDL"],
            region={"ymin": 0, "ymax": 60},
        )
        if opened:
            # Load a local WSDL to expose the security controls.
            try:
                ocr = self.last_modal_ocr
                url = ocr.find("URL", exact=True, ymin=400, ymax=450, xmax=500)
                if not url:
                    raise RuntimeError("WSDL URL label not found")
                self.click_xy(url["x"] + 55, url["y"])
                self.x.key("a", ("ctrl",))
                self.x.type_local_url(f"http://127.0.0.1:{self.server.server_port}/wsdl")
                self.click_word("Load", exact=True, ymin=400, ymax=450, xmin=850)
                ocr = self.snap("soap-wsdl")
                self.check("soap: local WSDL exposes security controls", ocr,
                           ["OPERATIONS", "Ping", "WS-Security UsernameToken"])
            except Exception as e:
                self.record("soap: local WSDL exposes security controls", "FAIL", str(e))
            self.close_modal()
            ocr = self.snap("soap-closed")
            self.check("soap: modal closes via backdrop click", ocr, forbid=["SOAP / WSDL"])
        else:
            self.close_modal()

    def flow_runner(self):
        opened = self.assert_open_modal(
            "runner: modal opens from topbar",
            "Runner", "Collection runner",
            ["Collection runner", "COLLECTION"],
            region={"ymin": 0, "ymax": 60},
        )
        if not opened:
            self.close_modal()
            return
        try:
            self.x.scroll(700, 455, 1)
            ocr = self.snap("runner-options")
            self.check("runner: iterations visible after scrolling", ocr, ["Iterations"])
            self.x.scroll(700, 455, 5)
            ocr = self.snap("runner-controls")
            run = ocr.find("Run", exact=True, ymin=350, ymax=680, xmin=350, xmax=550)
            if not run:
                raise RuntimeError("Run button not found")
            self.click_xy(run["x"], run["y"])
            deadline = time.time() + 30.0
            ocr = None
            while time.time() < deadline:
                time.sleep(0.8)
                ocr = self.snap("runner-results", fresh=True)
                if ocr.has("Copy JSON report") and ocr.has("Copy CSV report"):
                    break
                if self.app.poll() is not None:
                    raise RuntimeError("app exited during runner run")
            self.check("runner: results report buttons visible after a run", ocr,
                       ["RESULTS", "Copy JSON report", "Copy CSV report", "requests"])
            self.record("runner: request reached the local test server",
                        "PASS" if self.server.requests_seen == 1 else "FAIL",
                        f"{self.server.requests_seen} request(s) received")
        except Exception as e:  # noqa: BLE001
            self.record("runner: results report buttons visible after a run", "FAIL", str(e))
            return
        self.close_modal()
        ocr = self.snap("runner-closed")
        if ocr.has("Collection runner"):
            self.record("runner: modal closes via backdrop click", "FAIL", "modal still visible")
        else:
            self.record("runner: modal closes via backdrop click", "PASS")

    # -- main ---------------------------------------------------------------
    def run(self):
        if not self.args.skip_build:
            print("Building release binary…")
            r = subprocess.run(["cargo", "build", "--release"], cwd=str(self.repo),
                               stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
            if r.returncode != 0:
                print(r.stdout[-4000:])
                raise SystemExit("cargo build --release failed")
        if not self.bin.exists():
            raise SystemExit(f"binary not found: {self.bin}")
        print(f"Binary:   {self.bin}")
        print(f"Display:  {self.display}")
        print(f"Artifacts:{self.art_root}")
        try:
            self.start_display()
            self.start_app()
            flows = [
                ("startup", self.flow_startup),
                ("auth", self.flow_auth_dropdown),
                ("proxy", self.flow_proxy),
                ("share", self.flow_share),
                ("settings", self.flow_settings),
                ("soap", self.flow_soap),
                ("runner", self.flow_runner),
            ]
            for name, fn in flows:
                try:
                    fn()
                except Exception as e:  # noqa: BLE001
                    self.record(f"flow {name} crashed", "FAIL", f"{type(e).__name__}: {e}")
                    # best-effort recovery so later flows can still run
                    try:
                        self.close_modal()
                    except Exception:
                        pass
        finally:
            self.cleanup()
        # summary
        counts = {"PASS": 0, "FAIL": 0, "SKIP": 0}
        for r in self.results:
            counts[r.status] += 1
        print("\n=== SUMMARY ===")
        print(f"PASS={counts['PASS']} SKIP={counts['SKIP']} FAIL={counts['FAIL']}")
        print(f"Artifacts: {self.art_root}")
        # write machine-readable report
        report = self.art_root / "report.txt"
        with open(report, "w", encoding="utf-8") as f:
            for r in self.results:
                evidence = ", ".join(Path(path).name for path in r.artifacts)
                f.write(f"{r.status}\t{r.name}\t{r.detail}\t{evidence}\n")
            f.write(f"PASS={counts['PASS']} SKIP={counts['SKIP']} FAIL={counts['FAIL']}\n")
        return 0 if counts["FAIL"] == 0 else 1


def main():
    try:
        sys.stdout.reconfigure(line_buffering=True)
    except Exception:
        pass
    ap = argparse.ArgumentParser(description="ApiForge deep GUI click-through QA")
    ap.add_argument("--bin", default=None, help="path to ApiForge binary (default target/release/apiforge)")
    ap.add_argument("--display", default=os.environ.get("APIFORGE_QA_DISPLAY", ":95"))
    ap.add_argument("--artifacts-dir", default=None)
    ap.add_argument("--skip-build", action="store_true", help="reuse existing target/release/apiforge")
    ap.add_argument("--keep-open", action="store_true", help="unused; kept for CLI compat")
    args = ap.parse_args()
    if not shutil.which("Xvfb"):
        raise SystemExit("Xvfb not found")
    if not shutil.which("tesseract"):
        raise SystemExit("tesseract not found")
    if not shutil.which("xwininfo"):
        raise SystemExit("xwininfo not found")
    h = Harness(args)
    try:
        code = h.run()
    except KeyboardInterrupt:
        h.cleanup()
        raise SystemExit(130)
    except SystemExit:
        h.cleanup()
        raise
    sys.exit(code)


if __name__ == "__main__":
    main()
