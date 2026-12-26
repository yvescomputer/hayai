#!/usr/bin/env python3
"""Stands in for the desktop's portal and notification service, on a private bus only (see platform.sh).
Prints what apps ask for. `org.test.Set space key value` changes a setting."""
import sys
import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib

DBusGMainLoop(set_as_default=True)
bus = dbus.SessionBus()
PORTAL, NOTES = "org.freedesktop.portal", "org.freedesktop.Notifications"
settings = {
    "org.freedesktop.appearance": {"color-scheme": dbus.UInt32(2), "contrast": dbus.UInt32(0), "accent-color": dbus.Struct((1.0, 0.5, 0.0), signature="ddd")},
    "org.gnome.desktop.interface": {"text-scaling-factor": 1.25, "enable-animations": False},
}


def say(*a):
    print(*a, flush=True)


class Request(dbus.service.Object):
    @dbus.service.signal(PORTAL + ".Request", signature="ua{sv}")
    def Response(self, code, results):
        pass


class Portal(dbus.service.Object):
    @dbus.service.method(PORTAL + ".Settings", in_signature="as", out_signature="a{sa{sv}}")
    def ReadAll(self, spaces):
        return dbus.Dictionary({s: dbus.Dictionary(v, signature="sv") for s, v in settings.items() if s in spaces}, signature="sa{sv}")

    @dbus.service.signal(PORTAL + ".Settings", signature="ssv")
    def SettingChanged(self, space, key, value):
        pass

    @dbus.service.method("org.test", in_signature="ssv")
    def Set(self, space, key, value):
        self.SettingChanged(space, key, value)

    def choose(self, what, parent, title, options, sender):
        o = {k: (v if k != "filters" else [(n, [tuple(p) for p in ps]) for n, ps in v]) for k, v in options.items()}
        say(what, "parent" if parent.startswith(("wayland:", "x11:")) and len(parent) > 8 else "no-parent", title, sorted((str(k), str(v)) for k, v in o.items() if k != "handle_token"))
        path = "/org/freedesktop/portal/desktop/request/%s/%s" % (sender[1:].replace(".", "_"), options["handle_token"])
        r = Request(bus, path)
        uris = dbus.Array(["file:///tmp/a%20b.png", "file:///tmp/%C3%BC.png"], signature="s")
        GLib.timeout_add(50, lambda: (r.Response(0, dbus.Dictionary({"uris": uris}, signature="sv")), r.remove_from_connection()) and False)
        return dbus.ObjectPath(path)

    @dbus.service.method(PORTAL + ".FileChooser", in_signature="ssa{sv}", out_signature="o", sender_keyword="sender")
    def OpenFile(self, parent, title, options, sender=None):
        return self.choose("OpenFile", parent, title, options, sender)

    @dbus.service.method(PORTAL + ".FileChooser", in_signature="ssa{sv}", out_signature="o", sender_keyword="sender")
    def SaveFile(self, parent, title, options, sender=None):
        return self.choose("SaveFile", parent, title, options, sender)

    @dbus.service.method(PORTAL + ".OpenURI", in_signature="ssa{sv}", out_signature="o")
    def OpenURI(self, parent, uri, options):
        say("OpenURI", uri, "token" if options.get("activation_token") else "no-token")
        return dbus.ObjectPath("/x")


class Notes(dbus.service.Object):
    @dbus.service.method(NOTES, out_signature="as")
    def GetCapabilities(self):
        return ["body", "body-markup", "actions"]

    @dbus.service.method(NOTES, in_signature="susssasa{sv}i", out_signature="u")
    def Notify(self, app, replaces, icon, title, body, actions, hints, timeout):
        say("Notify", app, "|", title, "|", body, "|", [str(a) for a in actions], int(hints["urgency"]), timeout)
        GLib.timeout_add(100, lambda: (self.ActivationToken(7, "tok"), self.ActionInvoked(7, "0"), self.NotificationClosed(7, 2)) and False)
        return dbus.UInt32(7)

    @dbus.service.signal(NOTES, signature="us")
    def ActivationToken(self, n, token):
        pass

    @dbus.service.signal(NOTES, signature="us")
    def ActionInvoked(self, n, key):
        pass

    @dbus.service.signal(NOTES, signature="uu")
    def NotificationClosed(self, n, why):
        pass


names = [dbus.service.BusName(n, bus) for n in (PORTAL + ".Desktop", NOTES)]
Portal(bus, "/org/freedesktop/portal/desktop")
Notes(bus, "/org/freedesktop/Notifications")
say("ready")
GLib.MainLoop().run()
