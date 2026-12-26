//! Looks at and moves the windows of an X server for bench/platform.sh.
//! usage: xwin list | place <id> <x> <y> [<w> <h>] | close <id> | dpi <n> | state <id> <add|remove|toggle> <NAME...> | all | panels | area
//!   list: id, class, x y w h, "focused" or "-", title      all: override-redirect windows, too

use x11rb::{
    connection::Connection,
    protocol::xproto::*,
    wrapper::ConnectionExt as _,
    rust_connection::RustConnection,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (c, n) = RustConnection::connect(None)?;
    let root = c.setup().roots[n].root;
    let atom = |name: &str| c.intern_atom(false, name.as_bytes()).unwrap().reply().unwrap().atom;
    let longs = |w: Window, name: &str| -> Vec<u32> {
        let r = c.get_property(false, w, atom(name), AtomEnum::ANY, 0, 1 << 20).unwrap().reply();
        r.ok().and_then(|r| r.value32().map(|v| v.collect())).unwrap_or_default()
    };
    let text = |w: Window, name: &str| {
        let r = c.get_property(false, w, atom(name), AtomEnum::ANY, 0, 1 << 20).unwrap().reply();
        String::from_utf8_lossy(&r.map(|r| r.value).unwrap_or_default()).into_owned()
    };
    let place = |w: Window| -> Option<(i16, i16, u16, u16)> {
        let g = c.get_geometry(w).ok()?.reply().ok()?;
        let t = c.translate_coordinates(w, root, 0, 0).ok()?.reply().ok()?;
        Some((t.dst_x, t.dst_y, g.width, g.height))
    };
    // Of a panel.
    let level = |w: Window| {
        let (kind, state) = (longs(w, "_NET_WM_WINDOW_TYPE"), longs(w, "_NET_WM_STATE"));
        let (kind, state) = (|k: &str| kind.contains(&atom(&format!("_NET_WM_WINDOW_TYPE_{k}"))), |k: &str| state.contains(&atom(&format!("_NET_WM_STATE_{k}"))));
        if kind("DESKTOP") { Some("background") } else if kind("NOTIFICATION") { Some("overlay") } else if !kind("DOCK") { None } else if state("BELOW") { Some("bottom") } else { Some("top") }
    };
    let send = |w: Window, name: &str, d: [u32; 5]| {
        let e = ClientMessageEvent::new(32, w, atom(name), d);
        c.send_event(false, root, EventMask::SUBSTRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_REDIRECT, e).unwrap();
    };
    let id = || args[1].parse::<u32>().unwrap();
    let num = |i: usize| args[i].parse::<f64>().unwrap() as i32 as u32;
    match args[0].as_str() {
        "list" => {
            let active = longs(root, "_NET_ACTIVE_WINDOW");
            for w in longs(root, "_NET_CLIENT_LIST") {
                let Some((x, y, wide, high)) = place(w) else { continue };
                let class = text(w, "WM_CLASS").split('\0').nth(1).unwrap_or("").to_string();
                if class.is_empty() || level(w).is_some() { continue }
                println!("{w} {class} {x} {y} {wide} {high} {} {}", if active.first() == Some(&w) { "focused" } else { "-" }, text(w, "_NET_WM_NAME"));
            }
        }
        "all" => for w in c.query_tree(root)?.reply()?.children {
            let Ok(a) = c.get_window_attributes(w)?.reply() else { continue };
            if a.map_state == MapState::VIEWABLE && a.class == WindowClass::INPUT_OUTPUT && let Some((x, y, wide, high)) = place(w) {
                println!("{w} {} {x} {y} {wide} {high}", if a.override_redirect { "own" } else { "managed" });
            }
        },
        "panels" => for w in c.query_tree(root)?.reply()?.children.into_iter().flat_map(|w| [vec![w], c.query_tree(w).unwrap().reply().map(|r| r.children).unwrap_or_default()].concat()) {
            let shown = c.get_window_attributes(w)?.reply().is_ok_and(|a| a.map_state == MapState::VIEWABLE);
            if shown && let (Some(l), Some((x, y, wide, high))) = (level(w), place(w)) {
                println!("{} {l} {x} {y} {wide} {high}", text(w, "WM_CLASS").split('\0').nth(1).unwrap_or(""));
            }
        },
        // Where windows may be.
        "area" => println!("{}", longs(root, "_NET_WORKAREA").iter().take(4).map(|v| v.to_string()).collect::<Vec<_>>().join(" ")),
        // Of the content, not of the frame around it.
        "place" => {
            let size = args.len() > 5;
            let state = ["_NET_WM_STATE_FULLSCREEN", "_NET_WM_STATE_MAXIMIZED_VERT", "_NET_WM_STATE_MAXIMIZED_HORZ"].map(atom);
            send(id(), "_NET_WM_STATE", [0, state[0], 0, 2, 0]);
            send(id(), "_NET_WM_STATE", [0, state[1], state[2], 2, 0]);
            // StaticGravity
            let flags = 10 | 1 << 8 | 1 << 9 | if size { 1 << 10 | 1 << 11 } else { 0 } | 2 << 12;
            send(id(), "_NET_MOVERESIZE_WINDOW", [flags, num(2), num(3), if size { num(4) } else { 0 }, if size { num(5) } else { 0 }]);
        }
        // As if xrdb had been called. 96 is 1x.
        "dpi" => c.change_property8(PropMode::REPLACE, root, AtomEnum::RESOURCE_MANAGER, AtomEnum::STRING, format!("Xft.dpi:\t{}\n", args[1]).as_bytes())?.check()?,
        "close" => send(id(), "_NET_CLOSE_WINDOW", [0, 2, 0, 0, 0]),
        "state" => for name in &args[3..] {
            let how = ["remove", "add", "toggle"].iter().position(|h| *h == args[2]).unwrap() as u32;
            send(id(), "_NET_WM_STATE", [how, atom(&format!("_NET_WM_STATE_{name}")), 0, 2, 0]);
        },
        other => panic!("what is {other}?"),
    }
    c.flush()?;
    c.get_input_focus()?.reply()?;
    Ok(())
}
