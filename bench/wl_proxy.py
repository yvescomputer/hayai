#!/usr/bin/env python3
"""Sits between an app and a Wayland desktop and makes the desktop look different.
usage: wl_proxy.py <listen path> <real socket> [NAME=VERSION | -NAME | touch=FIFO]...
NAME=VERSION asks the desktop for that version of an interface whatever the app wants; -NAME hides it.
touch=FIFO adds a touch screen and a touchpad to the app's first window. Lines written to FIFO play them:
  down FINGER X Y | move FINGER X Y | up FINGER | cancel | pinch SCALE... | sleep MS"""
import array
import os
import socket
import struct
import sys
import threading
import time

hide, bind, fifo = [], {}, None
for rule in sys.argv[3:]:
    name, _, value = rule.partition("=")
    if rule[0] == "-":
        hide.append(name[1:].encode())
    elif name == "touch":
        fifo = value
    else:
        bind[name.encode()] = int(value)


class Link:
    """One app. Knows just enough of the protocol to find the objects it needs."""

    def __init__(self, app, desk):
        self.app, self.desk, self.lock = app, desk, threading.Lock()
        self.registries, self.ids, self.serial = set(), {}, 1 << 30

    # ---- Messages, one at a time: what the other side gets instead, None for nothing. ----

    def from_app(self, obj, op, body):
        if (obj, op) == (1, 1):
            self.registries.add(struct.unpack("<I", body)[0])
        elif obj in self.registries and op == 0:
            n = struct.unpack_from("<I", body, 4)[0]
            name, at = body[8 : 8 + n - 1], 8 + (n + 3) // 4 * 4
            version, new = struct.unpack_from("<II", body, at)
            self.ids.setdefault(name, new)
            if name in bind:
                return body[:at] + struct.pack("<II", bind[name], new)
        elif fifo and obj == self.ids.get(b"wl_compositor") and op == 0:
            self.ids.setdefault("surface", struct.unpack("<I", body)[0])
        elif fifo and obj == self.ids.get(b"wl_seat") and op == 2:
            self.ids["touch"] = struct.unpack("<I", body)[0]
            threading.Thread(target=self.play, daemon=True).start()
            # The desktop has no touch, but numbers must not be skipped: for it this is a region.
            return struct.pack("<II", self.ids[b"wl_compositor"], (8 + len(body)) << 16 | 1) + body
        elif fifo and obj == self.ids.get(b"zwp_pointer_gestures_v1") and op == 1:
            self.ids["pinch"] = struct.unpack_from("<I", body)[0]
        return body

    def from_desk(self, obj, op, body):
        if (obj, op) == (1, 1):
            self.registries.discard(struct.unpack("<I", body)[0])
        elif obj in self.registries and op == 0:
            n = struct.unpack_from("<I", body, 4)[0]
            if body[8 : 8 + n - 1] in hide:
                return None
        if fifo and obj == self.ids.get(b"wl_seat") and op == 0:
            return struct.pack("<I", struct.unpack("<I", body)[0] | 4)
        return body

    def pump(self, a, b, look):
        rest, fds = b"", array.array("i")
        try:
            while True:
                data, extra, _, _ = a.recvmsg(1 << 16, socket.CMSG_SPACE(28 * 4))
                if not data:
                    break
                for _, _, d in extra:
                    fds.frombytes(d[: len(d) - len(d) % 4])
                rest, out = rest + data, b""
                while len(rest) >= 8:
                    obj, word = struct.unpack_from("<II", rest)
                    size = word >> 16
                    if len(rest) < size:
                        break
                    body = look(obj, word & 0xFFFF, rest[8:size])
                    if body is not None:
                        out += body if len(body) == size else rest[:8] + body
                    rest = rest[size:]
                if out:
                    self.send(b, out, fds)
                    for f in fds:
                        os.close(f)
                    fds = array.array("i")
        except OSError:
            pass
        for s in (a, b):
            try:
                s.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass

    def send(self, to, data, fds=()):
        with self.lock:
            sent = to.sendmsg([data], [(socket.SOL_SOCKET, socket.SCM_RIGHTS, fds)] if fds else [])
            to.sendall(data[sent:])

    # ---- Fingers ----

    def event(self, who, op, form="", *values):
        body = struct.pack("<" + form, *values)
        self.send(self.app, struct.pack("<II", self.ids[who], (8 + len(body)) << 16 | op) + body)

    def play(self):
        fixed = lambda v: int(float(v) * 256)
        while True:
            with open(fifo) as f:
                for cmd, *a in (l.split() for l in f if l.strip()):
                    t = time.monotonic_ns() // 1_000_000 & 0xFFFFFFFF
                    self.serial += 1
                    if cmd == "sleep":
                        time.sleep(float(a[0]) / 1000)
                        continue
                    if cmd == "pinch":
                        self.event("pinch", 0, "IIII", self.serial, t, self.ids["surface"], 2)
                        for i, s in enumerate(a):
                            self.event("pinch", 1, "Iiiii", t + i * 8, 0, 0, fixed(s), 0)
                            time.sleep(0.008)
                        self.event("pinch", 2, "IIi", self.serial, t + len(a) * 8, 0)
                        continue
                    if cmd == "down":
                        self.event("touch", 0, "IIIiii", self.serial, t, self.ids["surface"], int(a[0]), fixed(a[1]), fixed(a[2]))
                    elif cmd == "up":
                        self.event("touch", 1, "IIi", self.serial, t, int(a[0]))
                    elif cmd == "move":
                        self.event("touch", 2, "Iiii", t, int(a[0]), fixed(a[1]), fixed(a[2]))
                    elif cmd == "cancel":
                        self.event("touch", 4)
                    self.event("touch", 3)


server = socket.socket(socket.AF_UNIX)
server.bind(sys.argv[1])
server.listen()
while True:
    app, _ = server.accept()
    desk = socket.socket(socket.AF_UNIX)
    desk.connect(sys.argv[2])
    link = Link(app, desk)
    threading.Thread(target=link.pump, args=(app, desk, link.from_app), daemon=True).start()
    threading.Thread(target=link.pump, args=(desk, app, link.from_desk), daemon=True).start()
