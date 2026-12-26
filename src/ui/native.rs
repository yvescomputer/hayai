//! Elements the system draws itself where it can.

use super::*;

/// Windows' acrylic inside of a window (`AcrylicInAppFillColorDefault`): strong blur, nearly covered. Windows also
/// evens out the brightness of what is behind; a stronger tint comes close to that.
#[cfg(any(windows, test))]
fn acrylic(tint: Option<Color>, dark: bool, see_through: bool) -> Material {
    let t = tint.filter(|t| t.0 >> 24 > 0).unwrap_or(if dark { rgb(0x2C2C2C) } else { rgb(0xFCFCFC) });
    Material { blur: 30.0, tint: t.a(if see_through { 0.84 } else { 1.0 }), saturation: 1.25, refraction: 0.0, rim: 0.0 }
}

/// A material as the system would show it: acrylic on Windows, as it is elsewhere.
pub(crate) fn system_material(m: Material, _dark: bool) -> Material {
    #[cfg(windows)]
    return acrylic(Some(m.tint), _dark, crate::platform::transparency());
    #[cfg(not(windows))]
    m
}

impl El {
    /// Uses the system's own glass where there is one: Liquid Glass on macOS 26 and later, the older frosted
    /// look before. On Windows it is acrylic, tinted like the element's `material`, and solid for users who turned
    /// transparency off. Elsewhere Hayai draws its own, with the element's `material` or a plain default.
    pub fn native(self) -> El {
        self.native_glass(NativeGlass::default())
    }

    /// `native` with settings. Whether the glass is dark or light follows the material's tint, if it has one.
    pub fn native_glass(self, g: NativeGlass) -> El {
        #[cfg(windows)]
        let dark = ui(|u| u.windows.first().map(|w| crate::platform::is_dark(w.background))).unwrap_or(true);
        self.props(|p| {
            #[cfg(windows)]
            if !g.clear {
                p.material = Some(acrylic(g.tint.or(p.material.map(|m| m.tint)), dark, crate::platform::transparency()));
            }
            p.system = Some(System::Glass(g));
            p.material.get_or_insert(Material { blur: 24.0, tint: g.tint.map_or(Color::CLEAR, |t| t.a(0.4)), saturation: 1.6, refraction: 12.0, rim: 0.14 });
        })
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn system(self) -> Option<System> {
        ui(|u| u.nodes.get(self.0 as usize)?.layer.as_ref()?.1.system)
    }

    /// The size of a system view, unless the element was given one.
    #[cfg(target_os = "macos")]
    pub(crate) fn own_size(self, w: f32, h: f32) {
        self.layout(|n| {
            for (len, v) in [(&mut n.st.w, w), (&mut n.st.h, h)] {
                if *len == Len::Auto && v > 0.0 {
                    *len = Len::Px(v);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn acrylic_keeps_the_tint_and_can_be_solid() {
        let m = acrylic(Some(rgb(0x204060).a(0.3)), true, true);
        assert_eq!((m.tint, m.refraction, m.rim), (rgb(0x204060).a(0.84), 0.0, 0.0));
        assert_eq!(acrylic(None, false, false).tint, rgb(0xFCFCFC));
        assert_eq!(acrylic(Some(Color::CLEAR), true, false).tint, rgb(0x2C2C2C), "no colour is no tint");
    }
}
