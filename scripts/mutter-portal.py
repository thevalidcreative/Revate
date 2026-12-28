#!/usr/bin/env python3
"""A stand-in for the desktop portal, for tests with GNOME's compositor.

It answers like the real one but shares the first screen without asking, and
moves the pointer around so there is something to follow.
"""
import math
import os
import signal
import socket

from gi.repository import Gio, GLib

PORTAL = "org.freedesktop.portal"
INTERFACES = f"""<node>
<interface name="{PORTAL}.ScreenCast">
  <method name="CreateSession"><arg type="a{{sv}}" direction="in"/><arg type="o" direction="out"/></method>
  <method name="SelectSources"><arg type="o" direction="in"/><arg type="a{{sv}}" direction="in"/><arg type="o" direction="out"/></method>
  <method name="Start"><arg type="o" direction="in"/><arg type="s" direction="in"/><arg type="a{{sv}}" direction="in"/><arg type="o" direction="out"/></method>
  <method name="OpenPipeWireRemote"><arg type="o" direction="in"/><arg type="a{{sv}}" direction="in"/><arg type="h" direction="out"/></method>
  <property name="AvailableSourceTypes" type="u" access="read"/>
  <property name="AvailableCursorModes" type="u" access="read"/>
  <property name="version" type="u" access="read"/>
</interface>
<interface name="{PORTAL}.Session"><method name="Close"/><signal name="Closed"><arg type="a{{sv}}"/></signal></interface>
</node>"""
info = Gio.DBusNodeInfo.new_for_xml(INTERFACES)
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
remote = {}


def mutter(service, path, method, args=None, interface=None):
    name = f"org.gnome.Mutter.{service}"
    return bus.call_sync(name, path, f"{name}{interface or ''}", method, args, None, 0, -1, None)


def begin(cursor_mode):
    """Share the first screen, together with a pointer that can be moved."""
    desk = mutter("RemoteDesktop", "/org/gnome/Mutter/RemoteDesktop", "CreateSession")[0]
    session_id = bus.call_sync(
        "org.gnome.Mutter.RemoteDesktop", desk, "org.freedesktop.DBus.Properties", "Get",
        GLib.Variant("(ss)", ("org.gnome.Mutter.RemoteDesktop.Session", "SessionId")), None, 0, -1, None)[0]
    cast = mutter("ScreenCast", "/org/gnome/Mutter/ScreenCast", "CreateSession",
                  GLib.Variant("(a{sv})", ({"remote-desktop-session-id": GLib.Variant("s", session_id)},)))[0]
    modes = {1: 0, 2: 1, 4: 2}
    stream = mutter("ScreenCast", cast, "RecordMonitor",
                    GLib.Variant("(sa{sv})", ("", {"cursor-mode": GLib.Variant("u", modes[cursor_mode])})), ".Session")[0]
    remote.update(desk=desk, stream=stream)
    return desk, stream


def move(state=[0.0]):
    if "desk" in remote:
        state[0] += 0.033
        # Go somewhere, stay a while, go somewhere else.
        turn = min(state[0] % 1.5, 0.7) / 0.7
        angle = 2.1 * (int(state[0] / 1.5) + (1 - math.cos(turn * math.pi)) / 2)
        x, y = 640 + 420 * math.cos(angle), 360 + 230 * math.sin(angle)
        try:
            mutter("RemoteDesktop", remote["desk"], "NotifyPointerMotionAbsolute",
                   GLib.Variant("(sdd)", (remote["stream"], x, y)), ".Session")
        except GLib.Error as error:
            print("the pointer stopped:", error, flush=True)
            remote.clear()
    return True


def stop_sharing():
    """What the desktop's own menu does. Sent by `pkill -USR1`."""
    if "session" in remote:
        bus.emit_signal(None, remote["session"], f"{PORTAL}.Session", "Closed", GLib.Variant("(a{sv})", ({},)))
        mutter("RemoteDesktop", remote["desk"], "Stop", None, ".Session")
        remote.clear()
    return True


def answer(sender, options, results):
    path = f"/org/freedesktop/portal/desktop/request/{sender[1:].replace('.', '_')}/{options['handle_token']}"
    GLib.timeout_add(20, lambda: bus.emit_signal(
        sender, path, f"{PORTAL}.Request", "Response", GLib.Variant("(ua{sv})", (0, results))) and False)
    return GLib.Variant("(o)", (path,))


cursor = {"mode": 4}


def called(_bus, sender, _path, _interface, method, args, call):
    args = args.unpack()
    if method == "CreateSession":
        path = f"/org/freedesktop/portal/desktop/session/{args[0]['session_handle_token']}"
        bus.register_object(path, info.interfaces[1], called, None, None)
        call.return_value(answer(sender, args[0], {"session_handle": GLib.Variant("s", path)}))
    elif method == "SelectSources":
        cursor["mode"] = args[1].get("cursor_mode", 1)
        call.return_value(answer(sender, args[1], {}))
    elif method == "Start":
        desk, stream = begin(cursor["mode"])
        remote["session"] = args[0]

        def added(_b, _s, _p, _i, _n, params):
            streams = GLib.Variant("a(ua{sv})", [(params[0], {})])
            answer(sender, args[2], {"streams": streams})
        bus.signal_subscribe("org.gnome.Mutter.ScreenCast", "org.gnome.Mutter.ScreenCast.Stream",
                             "PipeWireStreamAdded", stream, None, 0, added)
        mutter("RemoteDesktop", desk, "Start", None, ".Session")
        path = f"/org/freedesktop/portal/desktop/request/{sender[1:].replace('.', '_')}/{args[2]['handle_token']}"
        call.return_value(GLib.Variant("(o)", (path,)))
    elif method == "OpenPipeWireRemote":
        link = socket.socket(socket.AF_UNIX)
        link.connect(os.path.join(os.environ["XDG_RUNTIME_DIR"], "pipewire-0"))
        fds = Gio.UnixFDList.new()
        call.return_value_with_unix_fd_list(GLib.Variant("(h)", (fds.append(link.fileno()),)), fds)
    elif method == "Close":
        if "desk" in remote:
            mutter("RemoteDesktop", remote.pop("desk"), "Stop", None, ".Session")
        call.return_value(None)


def prop(_bus, _sender, _path, _interface, name):
    return GLib.Variant("u", {"AvailableSourceTypes": 1, "AvailableCursorModes": 3 if os.environ.get("POINTER") == "drawn" else 7, "version": 5}[name])


bus.register_object("/org/freedesktop/portal/desktop", info.interfaces[0], called, prop, None)
Gio.bus_own_name_on_connection(bus, f"{PORTAL}.Desktop", 0, None, None)
GLib.timeout_add(33, move)
GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signal.SIGUSR1, stop_sharing)
GLib.MainLoop().run()
