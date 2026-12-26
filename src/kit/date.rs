//! Days and times: a calendar, and fields to type them into.

use super::*;
use crate::{app::Side, input::*, motion::Motion, scene::Cursor};
use std::{cell::Cell, fmt};

/// A day in the calendar. Days can be compared, and written as "2026-12-26".
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Date {
    year: i32,
    month: u8,
    day: u8,
}
impl Date {
    /// `None` if there is no such day. Months and days count from 1, years go from 1 to 9999.
    pub fn new(year: i32, month: u32, day: u32) -> Option<Date> {
        let ok = (1..=9999).contains(&year) && (1..=12).contains(&month) && day >= 1 && day <= days_in(year, month);
        ok.then_some(Date { year, month: month as u8, day: day as u8 })
    }
    /// Where the user is.
    pub fn today() -> Date {
        local(None).0
    }
    #[allow(missing_docs)]
    pub fn year(self) -> i32 {
        self.year
    }
    /// January is 1.
    pub fn month(self) -> u32 {
        self.month as u32
    }
    /// The first is 1.
    pub fn day(self) -> u32 {
        self.day as u32
    }
    /// Monday is 0, Sunday is 6.
    pub fn weekday(self) -> u32 {
        (self.number() + 3).rem_euclid(7) as u32
    }
    /// Days since 1970-01-01, for sums: `b.number() - a.number()` days lie between two of them.
    pub fn number(self) -> i64 {
        // Years start in March here, so the day that is sometimes missing is the last one.
        let y = self.year as i64 - (self.month <= 2) as i64;
        let m = (self.month as i64 + 9) % 12;
        y * 365 + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + (m * 153 + 2) / 5 + self.day as i64 - 1 - 719_468
    }
    /// The day with this [`number`](Date::number). Stays within the years there are.
    pub fn from_number(n: i64) -> Date {
        let (first, last) = (Date { year: 1, month: 1, day: 1 }, Date { year: 9999, month: 12, day: 31 });
        if n <= first.number() {
            return first;
        }
        if n >= last.number() {
            return last;
        }
        // Close by the average length of a year, then to the exact one.
        let mut year = 1970 + (n as f64 / 365.2425).floor() as i32;
        while (Date { year, month: 1, day: 1 }).number() > n {
            year -= 1;
        }
        while year < 9999 && (Date { year: year + 1, month: 1, day: 1 }).number() <= n {
            year += 1;
        }
        let mut left = (n - Date { year, month: 1, day: 1 }.number()) as u32;
        let mut month = 1;
        while left >= days_in(year, month) {
            left -= days_in(year, month);
            month += 1;
        }
        Date { year, month: month as u8, day: left as u8 + 1 }
    }
    /// So many days later, or earlier.
    pub fn plus_days(self, n: i64) -> Date {
        Date::from_number(self.number() + n)
    }
    /// The same day so many months later or earlier, or the last one of that month if it is shorter.
    pub fn plus_months(self, n: i32) -> Date {
        let m = (self.year * 12 + self.month as i32 - 1 + n).clamp(12, 9999 * 12 + 11);
        let (year, month) = (m.div_euclid(12), m.rem_euclid(12) as u32 + 1);
        Date { year, month: month as u8, day: self.day.min(days_in(year, month) as u8) }
    }
    fn first(self) -> Date {
        Date { day: 1, ..self }
    }
}
impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}
fn days_in(year: i32, month: u32) -> u32 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// A time of day, to the minute. Written as "09:30".
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Time {
    hour: u8,
    minute: u8,
}
impl Time {
    /// `None` if there is no such time. Hours go from 0 to 23.
    pub fn new(hour: u32, minute: u32) -> Option<Time> {
        (hour < 24 && minute < 60).then_some(Time { hour: hour as u8, minute: minute as u8 })
    }
    /// Where the user is.
    pub fn now() -> Time {
        local(None).1
    }
    #[allow(missing_docs)]
    pub fn hour(self) -> u32 {
        self.hour as u32
    }
    #[allow(missing_docs)]
    pub fn minute(self) -> u32 {
        self.minute as u32
    }
}
impl fmt::Display for Time {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{:02}:{:02}", self.hour, self.minute)
    }
}

/// Day and time where the user is, such as of a file's `modified()`.
pub fn local_time(t: std::time::SystemTime) -> (Date, Time) {
    use std::time::UNIX_EPOCH;
    let s = t.duration_since(UNIX_EPOCH).map_or_else(|e| -(e.duration().as_secs() as i64) - 1, |d| d.as_secs() as i64);
    local(Some(s))
}
/// `at`: seconds since 1970, or now.
#[cfg(unix)]
fn local(at: Option<i64>) -> (Date, Time) {
    // SAFETY: both only write to what they are given.
    let t = unsafe {
        let (now, mut t) = (at.unwrap_or_else(|| libc::time(std::ptr::null_mut())), std::mem::zeroed::<libc::tm>());
        libc::localtime_r(&now, &mut t);
        t
    };
    put(t.tm_year + 1900, t.tm_mon as u32 + 1, t.tm_mday as u32, t.tm_hour as u32, t.tm_min as u32)
}
#[cfg(windows)]
fn local(at: Option<i64>) -> (Date, Time) {
    use windows_sys::Win32::{Foundation::FILETIME, System::{SystemInformation::GetLocalTime, Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime}}};
    // SAFETY: they only write to what they are given.
    let t = unsafe {
        let mut t = std::mem::zeroed();
        match at {
            Some(s) => {
                // Windows counts tenths of a microsecond from 1601 on.
                let n = (s.saturating_add(11_644_473_600)).max(0).saturating_mul(10_000_000) as u64;
                let mut utc = std::mem::zeroed();
                FileTimeToSystemTime(&FILETIME { dwLowDateTime: n as u32, dwHighDateTime: (n >> 32) as u32 }, &mut utc);
                SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut t);
            }
            None => GetLocalTime(&mut t),
        }
        t
    };
    put(t.wYear as i32, t.wMonth as u32, t.wDay as u32, t.wHour as u32, t.wMinute as u32)
}
fn put(y: i32, m: u32, d: u32, h: u32, min: u32) -> (Date, Time) {
    (Date::new(y, m, d).unwrap_or(Date { year: 1970, month: 1, day: 1 }), Time::new(h, min).unwrap_or(Time { hour: 0, minute: 0 }))
}

// ---- Calendar ----

/// A month to choose a day from. The arrow keys go by days and weeks, Page Up and Page Down by months; a click on the
/// name of the month shows the months of the year.
#[cfg_attr(feature = "dev", track_caller)]
pub fn calendar(day: Signal<Option<Date>>) -> El {
    calendar_where(day, |_| true)
}
/// A calendar in which only some days can be chosen: `calendar_where(day, |d| d >= Date::today() && d.weekday() < 5)`
#[cfg_attr(feature = "dev", track_caller)]
pub fn calendar_where(day: Signal<Option<Date>>, allowed: impl Fn(Date) -> bool + 'static) -> El {
    month(day.peek(), move |d| (day.get() == Some(d), false), allowed, move |d| day.set(Some(d)), move || day.get())
}
/// Two calendars' worth in one: the first click is where it starts, the second where it ends.
#[cfg_attr(feature = "dev", track_caller)]
pub fn range_calendar(days: Signal<Option<(Date, Date)>>, allowed: impl Fn(Date) -> bool + 'static) -> El {
    // Where it starts, until the other end is chosen.
    let from = signal(None::<Date>);
    month(days.peek().map(|d| d.0), move |d| days.get().map_or((false, false), |(a, b)| (d == a || d == b, d >= a && d <= b && a != b)), allowed, move |d| match from.peek() {
        Some(a) => {
            from.set(None);
            days.set(Some((a.min(d), a.max(d))));
        }
        None => {
            from.set(Some(d));
            days.set(Some((d, d)));
        }
    }, move || days.get().map(|d| d.1))
}

/// `state` says whether a day is chosen and whether it is between two that are.
fn month(start: Option<Date>, state: impl Fn(Date) -> (bool, bool) + 'static, allowed: impl Fn(Date) -> bool + 'static, pick: impl Fn(Date) + 'static, chosen: impl Fn() -> Option<Date> + 'static) -> El {
    let today = Date::today();
    let shown = signal(start.unwrap_or(today).first());
    // Where the keyboard is, and which way things move when the month changes.
    let (at, side, months) = (signal(start.unwrap_or(today)), Rc::new(Cell::new(0.0)), signal(false));
    let s = side.clone();
    let go = move |d: Date| {
        s.set((d.first().number() - shown.peek().number()).signum() as f32);
        shown.set(d.first());
    };
    let go = Rc::new(go);
    let g = go.clone();
    effect(move || if let Some(d) = chosen() {
        at.set(d);
        untrack(|| if d.first() != shown.peek() { g(d) });
    });
    let (g, h) = (go.clone(), go.clone());
    // Arrows next to the name go by months, or by years while the months are shown.
    let step = move |by: i32| if months.peek() { shown.peek().plus_months(by * 12) } else { shown.peek().plus_months(by) };
    let names = theme().names;
    let turn = |b: El| b.scale(|| if theme().rtl { -1.0 } else { 1.0 }).small();
    let head = row().align(Align::Center).pad_each(0.0, 0.0, 0.0, 4.0).children([
        button(move || if months.get() { shown.get().year.to_string() } else { format!("{} {}", theme().names.months[shown.get().month as usize - 1], shown.get().year) }, move || months.update(|m| *m = !*m)).quiet().expanded(months),
        col().grow(),
        turn(icon_button(icons::LEFT, names.back, move || g(step(-1)))), turn(icon_button(icons::RIGHT, names.next, move || h(step(1)))),
    ]);
    let (state, allowed, pick): (Rc<dyn Fn(Date) -> (bool, bool)>, Rc<dyn Fn(Date) -> bool>, Rc<dyn Fn(Date)>) = (Rc::new(state), Rc::new(allowed), Rc::new(pick));
    let slide = move |s: &Cell<f32>| Motion::FADE.at(18.0 * s.get(), 0.0).spring(theme().moves.slide.calm());
    let days = col().swap(move || (shown.get(), months.get()), move |(first, whole)| {
        if whole {
            let go = go.clone();
            return grid(3, (0..12).map(|m| {
                let (d, go) = (Date { month: m + 1, ..first }, go.clone());
                let on = move || shown.get().month == m + 1;
                cell(move || theme().names.months[m as usize].chars().take(3).collect(), move || (on(), false), today.first() == d, false).h(44.0).on_click(move || {
                    months.set(false);
                    go(d);
                })
            })).enter(Motion::FADE.scale(0.96));
        }
        let start = first.plus_days(-((first.weekday() as i64 - theme().names.first_weekday as i64).rem_euclid(7)));
        let week = (0..7).map(|i| {
            let name = move || theme().names.weekdays[((theme().names.first_weekday + i) % 7) as usize];
            fit(row().center(), |t| Room { h: (t.size.control[1] - 8.0).into(), ..Default::default() }).child(note(move || name().chars().take(2).collect::<String>())).semantics(|s| s.hidden = true)
        });
        let cells = (0..42).map(|i| {
            let d = start.plus_days(i);
            let (state, allowed, pick, go) = (state.clone(), allowed.clone(), pick.clone(), go.clone());
            let el = cell(move || d.day.to_string(), move || state(d), d == today, d.month != first.month);
            el.label(move || { let n = theme().names; format!("{}, {} {} {}", n.weekdays[d.weekday() as usize], d.day, n.months[d.month as usize - 1], d.year) }).disabled(!allowed(d));
            // The keyboard comes along when the month changes under it.
            if at.peek() == d && d.month == first.month && MOVING.take() {
                el.autofocus();
            }
            el.on_click(move || {
                at.set(d);
                pick(d);
            }).on_key(move |k| {
                let line = if theme().rtl { -1 } else { 1 };
                let to = match k.key {
                    _ if k.mods != Mods::default() => return false,
                    Key::Left => d.plus_days(-line),
                    Key::Right => d.plus_days(line),
                    Key::Up => d.plus_days(-7),
                    Key::Down => d.plus_days(7),
                    Key::PageUp => d.plus_months(-1),
                    Key::PageDown => d.plus_months(1),
                    Key::Home => d.plus_days(-((d.weekday() as i64 - theme().names.first_weekday as i64).rem_euclid(7))),
                    Key::End => d.plus_days(6 - (d.weekday() as i64 - theme().names.first_weekday as i64).rem_euclid(7)),
                    _ => return false,
                };
                if !k.down {
                    return true;
                }
                at.set(to);
                if to.first() == first {
                    // After the names of the weekdays.
                    let n = (to.number() - start.number()) as usize + 7;
                    if let Some(c) = ui(|u| u.n(u.n(el.0).parent).children.get(n).copied()) {
                        El(c).focus();
                    }
                } else {
                    MOVING.set(true);
                    go(to);
                }
                true
            })
        });
        grid(7, week.chain(cells)).transition(slide(&side))
    });
    fit(col().role(Role::Group), |t| Room { w: (t.size.control[1] * 7.0 + 4.0).max(252.0).into(), ..Default::default() }).children([head, days.clip()])
}
thread_local! {
    /// The day the keyboard goes to is in a month that is about to be built.
    static MOVING: Cell<bool> = const { Cell::new(false) };
}
fn grid(columns: usize, cells: impl IntoIterator<Item = El>) -> El {
    crate::ui::grid(columns).arrow_keys(Arrows::Grid).children(cells)
}
fn cell(words: impl Fn() -> String + 'static, state: impl Fn() -> (bool, bool) + 'static, today: bool, pale: bool) -> El {
    let el = row().center().cursor(Cursor::Arrow).role(Role::Button);
    let now = control(el, |t, _| t.ink);
    let is = memo(state);
    fit(el, |t| Room { h: t.size.control[1].into(), ..Default::default() });
    let face = move |t: &Tokens| {
        let s = now.get().state;
        let f = match is.get() {
            (true, _) => Face { shadow: None, ..t.face(Part::Button(Kind::Primary), s) },
            (_, true) => Face { fill: t.accent.soft.into(), ..t.face(Part::Button(Kind::Quiet), s) },
            _ => t.face(Part::Button(Kind::Quiet), s),
        };
        // Days between two others are one band.
        let r = if is.get() == (false, true) { 0.0 } else if t.look == Look::Fluent { ROUND } else { t.radius.control };
        Face { radius: r, scale: 1.0, ..f }
    };
    wear(el, face);
    let words = inked(typed(text(words).tabular(), move |t| Words { weight: if today { 700.0 } else { t.text.body.weight }, ..t.text.control }), move |t| match is.get() {
        (true, _) => face(t).ink,
        _ if today => t.accent.ink,
        _ if pale => t.dim.a(0.6),
        _ => t.ink,
    });
    el.selected(move || is.get() != (false, false)).child(words)
}

// ---- Fields ----

/// A part of a date or time that is typed by itself.
struct Piece {
    name: fn(&Names) -> &'static str,
    /// What stands there while it is empty.
    empty: &'static str,
    limits: (u32, u32),
    value: Signal<Option<u32>>,
    /// Words in place of the numbers.
    words: Option<(&'static str, &'static str)>,
}
fn piece(name: fn(&Names) -> &'static str, empty: &'static str, limits: (u32, u32)) -> Piece {
    Piece { name, empty, limits, value: signal(None), words: None }
}

/// A field for a day: type it, step its parts with the arrow keys, or open the calendar.
#[cfg_attr(feature = "dev", track_caller)]
pub fn date_field(day: Signal<Option<Date>>) -> El {
    let parts = [piece(|n| n.day, "dd", (1, 31)), piece(|n| n.month, "mm", (1, 12)), piece(|n| n.year, "yyyy", (1, 9999))];
    let [d, m, y] = [&parts[0], &parts[1], &parts[2]].map(|p| p.value);
    effect(move || {
        let v = day.get();
        untrack(|| if v != whole(y, m, d) {
            y.set(v.map(|v| v.year as u32));
            m.set(v.map(|v| v.month()));
            d.set(v.map(|v| v.day()));
        });
    });
    fn whole(y: Signal<Option<u32>>, m: Signal<Option<u32>>, d: Signal<Option<u32>>) -> Option<Date> {
        Date::new(y.peek()? as i32, m.peek()?, d.peek()?)
    }
    let changed = move || day.set(whole(y, m, d));
    let (order, between) = theme().names.date;
    let mut parts = parts.map(Some);
    let parts = order.map(|p| parts[match p { DatePart::Day => 0, DatePart::Month => 1, DatePart::Year => 2 }].take().expect("day, month and year, each once"));
    let open = signal(false);
    let show = icon_button(icons::CALENDAR, theme().names.choose_date, move || open.update(|o| *o = !*o)).small();
    let el = pieces(parts, move |_| between.into(), changed, move || {
        let v = day.get();
        v.map_or(String::new(), |v| v.to_string())
    }, move || (d.get(), m.get(), y.get()) != (None, None, None) && day.get().is_none() && [d, m, y].iter().all(|p| p.get().is_some()));
    el.child(show).popup_at(open, Side::Below, Align::Start, move || {
        let picked = signal(day.peek());
        effect(move || {
            let p = picked.get();
            if p != day.peek() {
                day.set(p);
                open.set(false);
            }
        });
        calendar(picked)
    })
}

/// A field for a time of day, with twelve or twenty-four hours: see [`Names::noon`].
#[cfg_attr(feature = "dev", track_caller)]
pub fn time_field(time: Signal<Option<Time>>) -> El {
    let noon = theme().names.noon;
    let hours = piece(|n| n.hour, "--", if noon.is_some() { (1, 12) } else { (0, 23) });
    let mut parts = vec![hours, piece(|n| n.minute, "--", (0, 59))];
    if noon.is_some() {
        let p = piece(|n| n.hour, "--", (0, 1));
        p.value.set(Some(0));
        parts.push(Piece { words: noon, ..p });
    }
    let (h, m, half) = (parts[0].value, parts[1].value, parts.get(2).map(|p| p.value));
    let whole = move || {
        let hour = h.peek()?;
        Time::new(half.map_or(hour, |half| hour % 12 + 12 * half.peek().unwrap_or(0)), m.peek()?)
    };
    effect(move || {
        let v = time.get();
        untrack(|| if v != whole() {
            h.set(v.map(|v| if half.is_some() { (v.hour() + 11) % 12 + 1 } else { v.hour() }));
            m.set(v.map(|v| v.minute()));
            if let (Some(half), Some(v)) = (half, v) {
                half.set(Some(v.hour() / 12));
            }
        });
    });
    pieces(parts, |i| if i == 0 { ":".into() } else { "\u{2009}".into() }, move || time.set(whole()), move || time.get().map_or(String::new(), |v| v.to_string()), || false)
}

/// Several of them in the frame of a field.
fn pieces(parts: impl IntoIterator<Item = Piece>, between: impl Fn(usize) -> String, changed: impl Fn() + 'static, spoken: impl Fn() -> String + 'static, wrong: impl Fn() -> bool + 'static) -> El {
    let el = row().align(Align::Center).hug().role(Role::Group);
    let now = control(el, |t, _| t.ink);
    fit(el, |t| Room { h: t.size.control[1].into(), pad: [t.size.field_pad - 3.0, 0.0, 3.0, 0.0], ..Default::default() });
    wear(el, move |t| t.face(Part::Field, now.get().state));
    effect(move || {
        let wrong = wrong();
        change(now, |n| n.state.bad = wrong);
        el.semantics(|s| s.invalid = wrong);
    });
    el.value(spoken);
    let changed: Rc<dyn Fn()> = Rc::new(changed);
    let parts: Vec<Piece> = parts.into_iter().collect();
    let last = parts.len() - 1;
    let els: Vec<El> = parts.iter().map(|_| row()).collect();
    for (i, p) in parts.into_iter().enumerate() {
        let (next, before) = (els.get(i + 1).copied(), i.checked_sub(1).map(|i| els[i]));
        one(els[i], p, now, next, before, changed.clone());
        el.child(els[i]);
        if i < last {
            el.child(inked(typed(text(between(i)), |t| Words { weight: t.text.body.weight, ..t.text.control }), |t| t.dim));
        }
    }
    el.child(col().grow().min_w(8.0))
}
fn one(el: El, p: Piece, field: Signal<Now>, next: Option<El>, before: Option<El>, changed: Rc<dyn Fn()>) {
    let (value, (min, max), digits) = (p.value, p.limits, p.empty.len());
    let own = control(el.center().focusable().focus_ring(false).cursor(Cursor::Text).role(Role::SpinButton), |t, _| t.ink);
    fit(el, |_| Room { pad: [2.0, 1.0, 2.0, 1.0], ..Default::default() });
    // The one that takes what is typed is marked, as selected text is.
    wear(el, move |t| if own.get().state.focus { Face::new(t.accent.fill, t.accent.on, t.radius.control.min(4.0)) } else { Face { radius: 4.0, ..Face::NONE } });
    let (empty, words) = (p.empty, p.words);
    let shown = move || match (value.get(), words) {
        (Some(v), Some(w)) => if v == 0 { w.0 } else { w.1 }.to_string(),
        (Some(v), _) => format!("{v:0digits$}"),
        _ => empty.to_string(),
    };
    let words_el = typed(text(shown).tabular(), |t| Words { weight: t.text.body.weight, ..t.text.control });
    el.child(inked(words_el, move |t| if own.get().state.focus { t.accent.on } else if value.get().is_none() { t.faint } else { t.ink }));
    let name = p.name;
    el.label(move || name(&theme().names)).value(shown).number(move || (value.get().unwrap_or(min) as f64, min as f64, max as f64));
    // What has been typed since it got the keyboard.
    let typed_ = Rc::new(Cell::new(0));
    let t = typed_.clone();
    el.on_focus(move |on| {
        t.set(0);
        change(field, |n| n.state.focus = on);
    });
    let set = move |v: Option<u32>| {
        value.set(v);
        changed();
    };
    el.on_event(move |e| match e {
        Event::Down(p) if p.button == PointerButton::Left => {
            el.focus();
            true
        }
        Event::Assist(Assist::SetNumber(v)) => {
            set(Some((*v as u32).clamp(min, max)));
            true
        }
        Event::Key(k) => {
            if k.mods.ctrl || k.mods.alt || k.mods.meta {
                return false;
            }
            let round = |by: i64| {
                let n = (max - min + 1) as i64;
                Some(match value.peek() {
                    Some(v) => ((v as i64 - min as i64 + by).rem_euclid(n)) as u32 + min,
                    // From what is likely.
                    None if max == 9999 => Date::today().year as u32,
                    None => if by > 0 { min } else { max },
                })
            };
            let (fwd, back) = if theme().rtl { (Key::Left, Key::Right) } else { (Key::Right, Key::Left) };
            let digit = match k.key { Key::Char(c) => c.to_digit(10), _ => None };
            let go = |to: Option<El>| _ = to.map(El::focus);
            let first = |w: &str| w.chars().next().map(|c| c.to_ascii_lowercase());
            match k.key {
                Key::Up | Key::Down | Key::Backspace | Key::Delete => {}
                k if k == fwd => {}
                k if k == back => {}
                Key::Char(c) if digit.is_some() || words.is_some_and(|w| [first(w.0), first(w.1)].contains(&Some(c))) || !c.is_alphanumeric() => {}
                _ => return false,
            }
            if !k.down {
                return true;
            }
            match k.key {
                Key::Up => set(round(1)),
                Key::Down => set(round(-1)),
                Key::Backspace | Key::Delete => {
                    typed_.set(0);
                    if value.peek().is_none() {
                        go(before)
                    }
                    set(None);
                }
                k if k == back => go(before),
                Key::Char(c) if digit.is_none() => match words {
                    Some(w) if first(w.0) == Some(c) => set(Some(0)),
                    Some(w) if first(w.1) == Some(c) => set(Some(1)),
                    // The dot between them.
                    _ => go(next),
                },
                Key::Char(_) => {
                    let (d, n) = (digit.unwrap(), typed_.get());
                    let v = if n > 0 { value.peek().unwrap_or(0) * 10 + d } else { d };
                    let v = if v > max { d } else { v };
                    typed_.set(n + 1);
                    set(Some(v));
                    // Nothing more can follow.
                    if n + 1 >= digits as u32 || v * 10 > max {
                        typed_.set(0);
                        set(Some(v.clamp(min, max)));
                        go(next)
                    }
                }
                _ => go(next),
            }
            true
        }
        _ => false,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_count_as_the_calendar_does() {
        let d = |y, m, d| Date::new(y, m, d).unwrap();
        assert_eq!((d(1970, 1, 1).number(), d(1970, 1, 1).weekday()), (0, 3));
        assert_eq!((d(2000, 2, 29).number(), d(2026, 12, 26).weekday()), (11_016, 5));
        assert_eq!([Date::new(1900, 2, 29), Date::new(2023, 2, 29), Date::new(2023, 13, 1), Date::new(0, 1, 1), Date::new(2023, 4, 31)], [None; 5]);
        // Every day once, in order.
        let mut last = Date::from_number(i64::MIN);
        assert_eq!(last, d(1, 1, 1));
        while last < d(9999, 12, 31) {
            let next = last.plus_days(1);
            assert!(next > last && next.number() == last.number() + 1 && next.weekday() == (last.weekday() + 1) % 7, "{last} {next}");
            last = next;
        }
        assert_eq!(last.plus_days(5), last);
        assert_eq!((d(2024, 1, 31).plus_months(1), d(2024, 1, 31).plus_months(-11), d(2024, 12, 5).plus_months(1)), (d(2024, 2, 29), d(2023, 2, 28), d(2025, 1, 5)));
        assert_eq!((d(9999, 12, 1).plus_months(5), d(1, 1, 1).plus_months(-5)), (d(9999, 12, 1), d(1, 1, 1)));
        assert_eq!((d(33, 4, 3).to_string().as_str(), Time::new(9, 5).unwrap().to_string().as_str(), Time::new(24, 0)), ("0033-04-03", "09:05", None));
    }
}
