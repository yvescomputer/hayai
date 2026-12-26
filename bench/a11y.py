import os, subprocess, sys, time, warnings
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi, Gio, GLib

warnings.simplefilter("ignore")
R, S = Atspi.Role, Atspi.StateType
events, failed = [], 0
main = GLib.MainContext.default()


def turn(seconds=0.0):
    end = time.time() + seconds
    while True:
        while main.iteration(False):
            pass
        if time.time() >= end:
            return
        time.sleep(0.005)


def until(what, f, seconds=3):
    """Waits for f() to be true and reports it."""
    global failed
    end, got, err = time.time() + seconds, None, ""
    while time.time() < end:
        turn()
        try:
            got = f()
            if got:
                print(f"ok      {what}")
                return got
        except GLib.Error as e:
            err = e.message
        time.sleep(0.01)
    failed += 1
    print(f"FAILED  {what}: {got} {err}", "" if "app" not in globals() else f"focus is on {focused()}")


def walk(o):
    if not o:
        return
    for i in range(o.get_child_count()):
        c = o.get_child_at_index(i)
        if c:
            yield c
            yield from walk(c)


def app():
    d = Atspi.get_desktop(0)
    d.clear_cache_single()
    apps = [d.get_child_at_index(i) for i in range(d.get_child_count())]
    return next((a for a in apps if a and a.get_name() == "access"), None)


def find(role, name, among=None):
    return next((o for o in walk(among or app()) if o.get_role() == role and (name is None or o.get_name() == name)), None)


def has(o, state):
    return o.get_state_set().contains(state)


def do(o, name):
    for i in range(o.get_n_actions()):
        if o.get_action_name(i) == name:
            return o.do_action(i)
    raise SystemExit(f"{o.get_name()} has no action {name}")


def shot(name):
    subprocess.run(["grim", "-s", "1", f"bench/out/{name}.png"])


def enable(on):
    bus = Gio.bus_get_sync(Gio.BusType.SESSION)
    v = GLib.Variant("(ssv)", ("org.a11y.Status", "IsEnabled", GLib.Variant("b", on)))
    bus.call_sync("org.a11y.Bus", "/org/a11y/bus", "org.freedesktop.DBus.Properties", "Set", v, None, 0, 3000, None)


KEYS = {"Tab": 15, "Escape": 1, "Return": 28, "space": 57, "BackSpace": 14, "Left": 105, "Right": 106, "Up": 103, "Down": 108, "Home": 102, "End": 107, "1": 2, "2": 3, "3": 4, "r": 19}
keyboard = subprocess.Popen(["target/drive/release/drive"], stdin=subprocess.PIPE, text=True)


def press(*keys):
    """Real key presses through the desktop, such as press("Tab") or press("ctrl", "r")."""
    *mods, k = keys
    bits = sum({"shift": 1, "ctrl": 4, "alt": 8}[m] for m in mods)
    keyboard.stdin.write(f"mods {bits}\nkey {KEYS[k]}\nmods 0\n")
    keyboard.stdin.flush()


def focused():
    return next(((o.get_role(), o.get_name()) for o in walk(app()) if has(o, S.FOCUSED)), None)


def heard(kind, text=None):
    return next((e for e in events if e[0].startswith(kind) and (text is None or text in e[2:])), None)


def on_event(e):
    data = e.any_data
    try:
        events.append((e.type, e.detail1, e.source.get_name(), data if isinstance(data, str) else None))
    except GLib.Error:
        events.append((e.type, e.detail1, None, None))


p = subprocess.Popen(sys.argv[1:], env={**os.environ, "HAYAI_TRACE": "1"}, stderr=open("bench/out/access.log", "w"))
time.sleep(1.2)
Atspi.init()
print("before anything is switched on:", "listed" if app() else "not listed")
enable(True)
a = until("the app shows up once accessibility is switched on", app)
until("it says what it is", lambda: (a.get_role(), a.get_toolkit_name()) == (R.APPLICATION, "Hayai"))
listener = Atspi.EventListener.new(on_event)
for e in ["object:state-changed", "object:children-changed", "object:property-change", "object:announcement", "object:text-changed", "object:text-selection-changed", "window:activate"]:
    listener.register(e)
turn(0.1)

w = until("window with its title", lambda: find(R.FRAME, "Access"))
until("window is active", lambda: has(w, S.ACTIVE))
print(f"        {sum(1 for _ in walk(w))} elements")
wifi = until("switch found by role and name", lambda: find(R.SWITCH, "Wireless"))
until("it is on and can be clicked", lambda: has(wifi, S.CHECKED) and has(wifi, S.FOCUSABLE) and has(wifi, S.SHOWING))
do(wifi, "click")
until("a click turns it off", lambda: not has(wifi, S.CHECKED))
until("... and says so", lambda: heard("object:state-changed:checked", "Wireless"))

s = until("slider named by its caption", lambda: find(R.SLIDER, "Brightness"))
until("its value", lambda: (s.get_current_value(), s.get_minimum_value(), s.get_maximum_value()) == (40, 0, 100))
until("a new value is taken", lambda: s.set_current_value(70) and s.get_current_value() == 70)
do(s, "increment")
until("increment", lambda: s.get_current_value() == 75)
until("the change is announced", lambda: heard("object:property-change:accessible-value", "Brightness"))
until("labelled by", lambda: any(r.get_relation_type() == Atspi.RelationType.LABELLED_BY and r.get_target(0).get_name() == "Brightness" for r in s.get_relation_set()))
until("focus from outside", lambda: s.grab_focus() and has(s, S.FOCUSED))
turn(0.15)
shot("a11y-ring-slider")

radio = until("radio button", lambda: find(R.RADIO_BUTTON, "Beautiful"))
do(radio, "click")
until("choosing one", lambda: has(radio, S.CHECKED) and not has(find(R.RADIO_BUTTON, "Balanced"), S.CHECKED))
e = radio.get_extents(Atspi.CoordType.WINDOW)
under = until("the element at a point", lambda: w.get_accessible_at_point(e.x + 30, e.y + 5, Atspi.CoordType.WINDOW))
until("... is the radio button", lambda: under.get_name() == "Beautiful")
label = until("text of a label", lambda: find(R.LABEL, "Brightness"))
until("words of it", lambda: Atspi.Text.get_string_at_offset(label, 2, Atspi.TextGranularity.WORD).content == "Brightness")
until("disabled button", lambda: not has(find(R.BUTTON, "Nothing"), S.ENABLED))
until("its shortcut", lambda: find(R.BUTTON, "Reset").get_attributes().get("keyshortcuts") == "Ctrl+R")

tab = until("tab", lambda: find(R.PAGE_TAB, "People"))
do(tab, "click")
until("tab is selected", lambda: has(tab, S.SELECTED))
rows = until("list", lambda: find(R.LIST, "People"))
row = until("row 1 of 8000", lambda: find(R.LIST_ITEM, "Mika Tanaka 1", rows))
until("... knows its place", lambda: (row.get_attributes().get("posinset"), row.get_attributes().get("setsize")) == ("1", "8000"))
n = rows.get_child_count()
print(f"        {n} rows exist")
do(row, "click")
until("a message is read out", lambda: heard("object:announcement", "Opened Mika Tanaka"))
far = rows.get_child_at_index(n - 1)
name = far.get_name()
print(f"        scrolling to {name}: showing {has(far, S.SHOWING)}")
Atspi.Component.scroll_to(far, Atspi.ScrollType.ANYWHERE)
until("... is in view now", lambda: has(far, S.SHOWING))
until("... and gone from the top", lambda: row.get_name() is None or not has(row, S.SHOWING))
do(far, "focus")
until("... and focused", lambda: has(far, S.FOCUSED))
turn(0.4)
shot("a11y-ring-row")

b = find(R.BUTTON, "Remove all")
do(b, "focus")
do(b, "click")
d = until("dialog named by its heading", lambda: find(R.DIALOG, "Remove everybody?"))
until("focus went into it", lambda: has(find(R.BUTTON, "Cancel", d), S.FOCUSED))
turn(0.15)
shot("a11y-ring-dialog")
do(find(R.BUTTON, "Remove", d), "click")
until("dialog is gone", lambda: not find(R.DIALOG, None))
until("status is read out", lambda: heard("object:announcement", "Nobody here"))
until("focus went back", lambda: has(b, S.FOCUSED))

print("        a text field")
do(find(R.PAGE_TAB, "Settings"), "click")
f = until("field by its name", lambda: find(R.ENTRY, "Device name"))
until("what it says", lambda: Atspi.Text.get_text(f, 0, -1) == "Living room")
until("it can be edited", lambda: has(f, S.EDITABLE) and has(f, S.SINGLE_LINE))
until("selecting", lambda: Atspi.Text.set_selection(f, 0, 0, 6) and (lambda r: (r.start_offset, r.end_offset))(Atspi.Text.get_selection(f, 0)) == (0, 6))
until("... says so", lambda: heard("object:text-selection-changed", "Device name"))
a, b = (Atspi.Text.get_character_extents(f, k, Atspi.CoordType.WINDOW) for k in (0, 1))
until("places of characters", lambda: 5 < a.width < 14 and abs(a.x + a.width - b.x) <= 1 and a.y == b.y and 12 < a.height < 24)
until("the character at a point", lambda: Atspi.Text.get_offset_at_point(f, b.x + 1, b.y + 4, Atspi.CoordType.WINDOW) == 1)
until("inserting", lambda: Atspi.EditableText.insert_text(f, 11, " 2", 2) and Atspi.Text.get_text(f, 0, -1) == "Living room 2")
until("... is announced", lambda: heard("object:text-changed:insert", " 2"))
until("replacing it all", lambda: Atspi.EditableText.set_text_contents(f, "Kitchen") and Atspi.Text.get_text(f, 0, -1) == "Kitchen")
f.grab_focus()
turn(0.2)
press("r")
until("typing", lambda: Atspi.Text.get_text(f, 0, -1) == "Kitchenr" and Atspi.Text.get_caret_offset(f) == 8)
press("shift", "Home")
turn(0.1)
shot("a11y-field")
press("ctrl", "3")
until("a shortcut works while typing", lambda: find(R.TABLE, "Files"))

print("        the keyboard alone")
press("Escape")
until("the window has the keyboard", lambda: has(find(R.FRAME, "Access"), S.ACTIVE))
press("ctrl", "r")
until("a shortcut brings everybody back", lambda: find(R.STATUS_BAR, "8000 people") or find(R.LABEL, "8000 people"))
press("ctrl", "1")
until("a shortcut changes the page", lambda: find(R.SLIDER, "Brightness"))
press("Tab")
press("shift", "Tab")
turn(0.1)
for k in range(12):
    if focused() == (R.PAGE_TAB, "Settings"):
        break
    press("Tab")
    turn(0.08)
until("Tab reaches the tabs, the chosen one first", lambda: focused() == (R.PAGE_TAB, "Settings"))
press("Right")
until("an arrow goes to the next tab", lambda: focused() == (R.PAGE_TAB, "People"))
press("Left")
press("Tab")
until("one Tab leaves the group, to where the next one was left", lambda: focused() == (R.BUTTON, "Remove all"))
press("Right")
until("a disabled button is passed over", lambda: focused() == (R.BUTTON, "Reset"))
press("Tab")
until("and on to the page", lambda: focused() == (R.SWITCH, "Wireless"))
was = has(find(R.SWITCH, "Wireless"), S.CHECKED)
press("space")
until("space presses it", lambda: has(find(R.SWITCH, "Wireless"), S.CHECKED) != was)
press("Tab")
press("Tab")
press("Right")
until("arrows move the slider", lambda: find(R.SLIDER, "Brightness").get_current_value() == 80)
press("ctrl", "shift", "BackSpace")
until("a shortcut opens the dialog", lambda: focused() == (R.BUTTON, "Cancel"))
press("ctrl", "2")
press("Tab")
until("Tab stays in the dialog", lambda: focused() == (R.BUTTON, "Remove"))
press("Tab")
until("... and goes around", lambda: focused() == (R.BUTTON, "Cancel"))
press("Escape")
until("escape closes it, back to the slider", lambda: focused() == (R.SLIDER, "Brightness") and not find(R.DIALOG, None))
press("ctrl", "2")
until("the shortcut works again", lambda: find(R.LIST, "People"))
for k in range(6):
    if focused() and focused()[0] == R.LIST_ITEM:
        break
    press("Tab")
    turn(0.08)
press("End")
until("End goes to row 8000", lambda: focused() == (R.LIST_ITEM, "Hugo Weber 8000"), 5)
press("Up")
until("... up to the one before", lambda: focused() == (R.LIST_ITEM, "Elif Rossi 7999"))
press("Home")
until("Home to the first", lambda: focused() == (R.LIST_ITEM, "Mika Tanaka 1"))
press("Return")
until("Return opens it", lambda: sum(1 for e in events if e[0].startswith("object:announcement") and "Opened Mika Tanaka" in e[2:]) == 2)

press("ctrl", "3")
table = until("table", lambda: find(R.TABLE, "Files"))
until("... with its size", lambda: (table.get_n_rows(), table.get_n_columns()) == (400, 3))
cell = until("a cell by row and column", lambda: table.get_accessible_at(2, 0))
until("... says what is in it", lambda: (cell.get_role(), cell.get_name()) == (R.TABLE_CELL, "Report 3.pdf"))
until("... and where it is", lambda: tuple(Atspi.TableCell.get_position(cell))[-2:] == (2, 0))
until("the title of its column", lambda: [h.get_name() for h in Atspi.TableCell.get_column_header_cells(table.get_accessible_at(2, 1))] == ["Size"])
turn(0.3)
shot("a11y-table")

t = time.time()
Atspi.get_desktop(0).clear_cache()
k = sum(1 for _ in walk(app()))
print(f"        walked {k} elements in {(time.time() - t) * 1000:.0f} ms")
enable(False)
until("switched off, the app leaves the bus", lambda: not app())
enable(True)
until("and comes back", lambda: app() and find(R.PAGE_TAB, "People"))
print(open("bench/out/access.log").read()[-300:] if p.poll() is not None else "        still running")
keyboard.stdin.close()
keyboard.wait()
p.terminate()
p.wait()
print(f"{failed} failed")
sys.exit(failed > 0)
