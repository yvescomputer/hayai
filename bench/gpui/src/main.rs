// The demo screen in GPUI 0.3. It has no element blur, so the glass panels are plain translucent
// boxes here, and no conic gradient, so the spinner is a pulsing dot: both make GPUI's work easier.
use gpui::{prelude::FluentBuilder as _, *};
use gpui_platform::application;
use std::time::Duration;
mod apps;
mod scenes;

const FIRST: [&str; 16] = ["Mika", "Noah", "Aiko", "Lena", "Omar", "Yuna", "Elif", "Hugo", "Sora", "Ines", "Kai", "Nora", "Ravi", "Zoe", "Theo", "Mei"];
const LAST: [&str; 16] = ["Tanaka", "Keller", "Moreau", "Silva", "Novak", "Haddad", "Lindqvist", "Okafor", "Rossi", "Weber", "Sato", "Dubois", "Costa", "Meyer", "Ito", "Brandt"];
const KIND: [&str; 6] = ["Card payment", "Bank transfer", "Subscription", "Refund", "Payout", "Invoice"];
const STATUS: [(&str, u32); 3] = [("Paid", 0x5BD6A2), ("Pending", 0xF2B661), ("Failed", 0xF27A7A)];
const TINTS: [(u32, u32); 6] = [(0xFF8A6B, 0xE2476B), (0xFFC46B, 0xF07B3F), (0x6BE3C1, 0x2C9FB5), (0x7DB8FF, 0x4C6FE8), (0xF59BC4, 0xC9508F), (0xB7E36B, 0x4FA85B)];

struct Demo { still: bool }

fn a(c: u32, alpha: u32) -> Rgba { rgba(c << 8 | alpha) }

fn payment(i: usize) -> impl IntoElement {
    let h = (i as u32 + 1).wrapping_mul(2654435761);
    let h = (h ^ (h >> 15)).wrapping_mul(2246822519);
    let h = h ^ (h >> 13);
    let (f, l) = (FIRST[h as usize % 16], LAST[(h >> 4) as usize % 16]);
    let (status, color) = STATUS[[0, 0, 0, 1, 0, 2][(h >> 8) as usize % 6]];
    let (c0, c1) = TINTS[(h >> 12) as usize % 6];
    let m = h % 900_000;
    let (w, c) = (m / 100, m % 100);
    let money = if w >= 1000 { format!("${},{:03}.{c:02}", w / 1000, w % 1000) } else { format!("${w}.{c:02}") };
    div().id(i).w_full().h(px(64.)).mx(px(24.)).px(px(14.)).rounded(px(14.)).flex().items_center().gap(px(14.)).hover(|s| s.bg(a(0xFFFFFF, 0x0D)))
        .child(div().size(px(40.)).rounded(px(20.)).flex().items_center().justify_center().bg(linear_gradient(135., linear_color_stop(rgb(c0), 0.), linear_color_stop(rgb(c1), 1.)))
            .font_weight(FontWeight(650.)).text_color(rgb(0xFFFFFF)).child(format!("{}{}", &f[..1], &l[..1])))
        .child(div().flex_1().min_w_0().flex().flex_col()
            .child(div().text_size(px(15.)).font_weight(FontWeight(560.)).truncate().child(format!("{f} {l}")))
            .child(div().text_size(px(13.)).text_color(rgb(0x8E939E)).truncate().child(format!("{} #{}", KIND[(h >> 16) as usize % 6], i + 1))))
        .child(div().px(px(10.)).py(px(3.)).rounded(px(11.)).bg(a(color, 0x24)).text_size(px(12.)).font_weight(FontWeight(560.)).text_color(rgb(color)).child(status))
        .child(div().w(px(120.)).flex().justify_end().text_size(px(15.)).font_weight(FontWeight(560.)).child(money))
}

fn nav(label: &'static str, on: bool) -> impl IntoElement {
    div().id(label).h(px(38.)).px(px(12.)).rounded(px(11.)).flex().items_center().font_weight(FontWeight(540.))
        .text_color(if on { rgb(0xF3F4F6) } else { rgb(0x8E939E) }).when(on, |d| d.bg(a(0xFFFFFF, 0x17))).hover(|s| s.bg(a(0xFFFFFF, 0x0F))).child(label)
}

fn panel() -> Div {
    div().absolute().bg(a(0x1B1D23, 0xD0)).border_1().border_color(a(0xFFFFFF, 0x22))
        .shadow(vec![BoxShadow { color: hsla(0., 0., 0., 0.45), offset: point(px(0.), px(10.)), blur_radius: px(36.), spread_radius: px(0.), inset: false }])
}

impl Render for Demo {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().flex().bg(rgb(0x0D0E11)).font_family("Inter Variable").text_size(px(14.)).text_color(rgb(0xF3F4F6))
            .child(div().w(px(236.)).h_full().px(px(14.)).py(px(18.)).bg(rgb(0x121317)).flex().flex_col().gap(px(4.))
                .child(div().h(px(44.)).mb(px(10.)).px(px(10.)).flex().items_center().gap(px(10.)).text_size(px(17.)).font_weight(FontWeight(680.))
                    .child(div().size(px(22.)).rounded(px(7.)).bg(linear_gradient(135., linear_color_stop(rgb(0xFFC46B), 0.), linear_color_stop(rgb(0xE9546B), 1.)))).child("Hayai"))
                .child(nav("All payments", true)).child(nav("This month", false)).child(nav("Flagged", false)).child(nav("Drafts", false))
                .child(div().flex_1())
                .child(div().id("freeze").h(px(40.)).rounded(px(13.)).flex().items_center().justify_center().font_weight(FontWeight(620.))
                    .bg(linear_gradient(180., linear_color_stop(rgb(0xFF8F6E), 0.), linear_color_stop(rgb(0xE9546B), 1.))).text_color(rgb(0xFFFFFF)).child("Freeze app 1 s")
                    .on_click(|_, _, _| std::thread::sleep(Duration::from_secs(1)))))
            .child(div().flex_1().h_full().relative()
                .child(uniform_list("rows", 100_000, cx.processor(|_, range: std::ops::Range<usize>, _, _| range.map(payment).collect::<Vec<_>>())).size_full().pt(px(104.)).pb(px(104.)))
                .child(panel().left(px(20.)).right(px(20.)).top(px(16.)).h(px(72.)).px(px(22.)).rounded(px(24.)).flex().items_center().justify_between()
                    .child(div().flex().flex_col().child(div().text_size(px(20.)).font_weight(FontWeight(680.)).child("Payments")).child(div().text_size(px(13.)).text_color(rgb(0xB9BDC7)).child("100,000 rows")))
                    .when(!self.still, |d| d.child(div().size(px(26.)).rounded(px(13.)).bg(rgb(0xFF8F6E)).with_animation("spin", Animation::new(Duration::from_millis(1400)).repeat(), |d, t| d.opacity(t)))))
                .child(div().absolute().left_0().right_0().bottom(px(24.)).flex().justify_center()
                    .child(panel().relative().h(px(52.)).px(px(22.)).rounded(px(26.)).flex().items_center().font_weight(FontWeight(580.)).child("Scroll as hard as you like"))))
    }
}

fn main() {
    let still = std::env::var_os("STILL").is_some();
    application().run(move |cx: &mut App| {
        cx.text_system().add_fonts(vec![std::borrow::Cow::Borrowed(include_bytes!("../../../assets/InterVariable.ttf"))]).unwrap();
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let bounds = Bounds::centered(None, size(px(1280.), px(860.)), cx);
        if let Some(s) = std::env::args().nth(1) {
            return scenes::open(&s, WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), app_id: Some("gpui-bench".into()), ..Default::default() }, cx);
        }
        cx.open_window(WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), app_id: Some("gpui-demo".into()), ..Default::default() }, move |_, cx| cx.new(|_| Demo { still })).detach_and_log_err(cx);
    });
}
