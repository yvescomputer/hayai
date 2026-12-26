//! Pictures read from files are shown again when the file changes.

use crate::{app::post, ui::image};
use std::{collections::BTreeMap, path::PathBuf, sync::Mutex, time::{Duration, SystemTime}};

/// When each file was last changed. None before the thread that looks after them is there.
static FILES: Mutex<Option<BTreeMap<PathBuf, Option<SystemTime>>>> = Mutex::new(None);

fn age(f: &PathBuf) -> Option<SystemTime> {
    std::fs::metadata(f).and_then(|m| m.modified()).ok()
}

/// Keeps the list up to date. Runs before every painting.
pub fn follow() {
    let now = image::files();
    let mut known = FILES.lock().unwrap();
    if known.as_ref().map_or(0, |k| k.len()) == now.len() && now.iter().all(|f| known.as_ref().is_some_and(|k| k.contains_key(f))) {
        return;
    }
    let first = known.is_none();
    let old = known.take().unwrap_or_default();
    *known = Some(now.into_iter().map(|f| (f.clone(), old.get(&f).copied().unwrap_or_else(|| age(&f)))).collect());
    if first {
        _ = std::thread::Builder::new().name("files".into()).spawn(look);
    }
}

/// Asking for a few dates now and then costs next to nothing and works everywhere.
fn look() {
    loop {
        std::thread::sleep(Duration::from_millis(200));
        for (f, t) in FILES.lock().unwrap().iter_mut().flatten() {
            let now = age(f);
            if now != *t {
                *t = now;
                let f = f.clone();
                // Whoever writes it may not be done with it yet.
                post(move || _ = crate::task::after(Duration::from_millis(30), move || image::reload(f)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{base::rgb, testing::{Picture, TestApp}, ui::*};

    #[test]
    fn a_changed_picture_shows_up() {
        let path = std::env::temp_dir().join(format!("hayai-test-{}.png", std::process::id()));
        let fill = |c: [u8; 4]| Picture { w: 8, h: 8, rgba: c.repeat(64) }.save(&path).unwrap();
        fill([255, 0, 0, 255]);
        let from = path.clone();
        let mut app = TestApp::new(60.0, 60.0, move || col().bg(rgb(0x000000)).child(image(from).size(40.0, 40.0)));
        let wait = |app: &mut TestApp, want: [u8; 3]| {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while app.picture().pixel(20, 20)[..3] != want {
                assert!(std::time::Instant::now() < until, "still {:?}", app.picture().pixel(20, 20));
                std::thread::sleep(std::time::Duration::from_millis(20));
                app.advance_ms(20);
            }
        };
        wait(&mut app, [255, 0, 0]);
        fill([0, 0, 255, 255]);
        crate::dev::as_tool(|| image::reload(path.clone()));
        assert_ne!(app.picture().pixel(20, 20)[..3], [0, 0, 0], "the old one stays until the new one is there, which may be right away");
        wait(&mut app, [0, 0, 255]);
        _ = std::fs::remove_file(&path);
    }
}
