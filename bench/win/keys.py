"""Types on the private X server, as a keyboard would: keys.py 49 26 108+24 (X key codes, + holds them together)."""
import ctypes, sys, time
x, t = ctypes.CDLL("libX11.so.6"), ctypes.CDLL("libXtst.so.6")
x.XOpenDisplay.restype = ctypes.c_void_p
d = ctypes.c_void_p(x.XOpenDisplay(None))
for press in sys.argv[1:]:
    keys = [int(k) for k in press.split("+")]
    for k, down in [(k, 1) for k in keys] + [(k, 0) for k in reversed(keys)]:
        t.XTestFakeKeyEvent(d, k, down, 0)
        x.XFlush(d)
        time.sleep(0.03)
    time.sleep(0.15)
