//! Finds the system's fonts on a thread of its own, so nobody waits for the disk.

#[cfg(target_os = "linux")]
use super::SubpixelOrder;
#[cfg(not(windows))]
use super::fonts::Lang;
use super::{
    Smoothing,
    fonts::{FaceData, Reply, Want},
};
use std::{collections::HashMap, sync::mpsc};

pub(super) fn start(out: mpsc::Sender<Reply>) -> mpsc::Sender<Want> {
    let (to, wants) = mpsc::channel::<Want>();
    std::thread::Builder::new().name("fonts".into()).spawn(move || {
        let mut finder = Finder::new();
        // What was found for characters, by script and style. A text asks for each of its letters, and one font mostly has them all.
        let mut found: HashMap<_, Vec<FaceData>> = HashMap::new();
        while let Ok(mut want) = wants.recv() {
            let mut replies = vec![];
            loop {
                let (face, look) = match &want {
                    Want::Look => (None, finder.look()),
                    Want::Char { c, lang, weight, italic, mono } => {
                        let known = found.entry((super::unicode::props(*c).script, *lang, *weight, *italic, *mono)).or_default();
                        let face = known.iter().find(|f| f.covers(*c)).cloned().or_else(|| {
                            let f = finder.find(&want)?;
                            known.push(f.clone());
                            Some(f)
                        });
                        (face, None)
                    }
                    w => (finder.find(w), None),
                };
                replies.push(Reply { want, face, look });
                // All that is asked for now is answered at once, so that text is laid out again only once.
                match wants.try_recv() {
                    Ok(w) => want = w,
                    Err(_) => break,
                }
            }
            if replies.into_iter().any(|r| out.send(r).is_err()) {
                return;
            }
            crate::app::post(crate::ui::fonts_changed);
        }
    }).expect("could not start a thread");
    to
}

#[cfg(target_os = "linux")]
use linux::Finder;
#[cfg(target_os = "macos")]
use mac::Finder;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
use other::Finder;

/// Asks fontconfig, which knows the user's choices. Loaded only when needed: starting it takes a while.
#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use crate::text::fonts::Mapped;
    use harfrust::font::Font as Face;
    use std::{collections::HashMap, ffi::*, path::PathBuf, ptr::null_mut, sync::Arc};

    type Pat = *mut c_void;
    #[repr(C)]
    struct FontSet {
        n: c_int,
        _size: c_int,
        fonts: *mut Pat,
    }
    macro_rules! api {
        ($($name:ident($($t:ty),*) $(-> $r:ty)?;)*) => {
            #[allow(non_snake_case)]
            struct Api { $($name: unsafe extern "C" fn($($t),*) $(-> $r)?,)* }
            impl Api {
                fn load() -> Option<Api> {
                    // SAFETY: the signatures are those of fontconfig.h, which have been stable for twenty years.
                    unsafe {
                        let lib = libc::dlopen(c"libfontconfig.so.1".as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL);
                        if lib.is_null() {
                            return None;
                        }
                        Some(Api { $($name: {
                            let f = libc::dlsym(lib, concat!(stringify!($name), "\0").as_ptr() as *const c_char);
                            if f.is_null() {
                                return None;
                            }
                            std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($t),*) $(-> $r)?>(f)
                        },)* })
                    }
                }
            }
        };
    }
    api! {
        FcInit() -> c_int;
        FcPatternCreate() -> Pat;
        FcPatternDestroy(Pat);
        FcPatternAddString(Pat, *const c_char, *const c_char) -> c_int;
        FcPatternAddInteger(Pat, *const c_char, c_int) -> c_int;
        FcPatternAddBool(Pat, *const c_char, c_int) -> c_int;
        FcPatternGetString(Pat, *const c_char, c_int, *mut *mut c_char) -> c_int;
        FcPatternGetInteger(Pat, *const c_char, c_int, *mut c_int) -> c_int;
        FcPatternGetBool(Pat, *const c_char, c_int, *mut c_int) -> c_int;
        FcPatternGetCharSet(Pat, *const c_char, c_int, *mut *mut c_void) -> c_int;
        FcCharSetHasChar(*mut c_void, u32) -> c_int;
        FcConfigSubstitute(*mut c_void, Pat, c_int) -> c_int;
        FcDefaultSubstitute(Pat);
        FcFontMatch(*mut c_void, Pat, *mut c_int) -> Pat;
        FcFontSort(*mut c_void, Pat, c_int, *mut *mut c_void, *mut c_int) -> *mut FontSet;
        FcWeightFromOpenType(c_int) -> c_int;
    }

    type Sorted = (String, u16, bool);

    pub struct Finder {
        fc: Option<Api>,
        files: HashMap<PathBuf, Arc<dyn AsRef<[u8]> + Send + Sync>>,
        /// Sorting all fonts takes milliseconds, so each order is kept.
        sorted: HashMap<(Sorted, Lang), *mut FontSet>,
    }

    impl Finder {
        pub fn new() -> Finder {
            let fc = Api::load().filter(|f| unsafe { (f.FcInit)() } != 0);
            Finder { fc, files: HashMap::new(), sorted: HashMap::new() }
        }

        fn pattern(&self, family: &str, weight: u16, italic: bool, lang: Lang) -> Pat {
            let fc = self.fc.as_ref().unwrap();
            unsafe {
                let p = (fc.FcPatternCreate)();
                let family = CString::new(family.replace('\0', "")).unwrap();
                (fc.FcPatternAddString)(p, c"family".as_ptr(), family.as_ptr());
                if !lang.as_str().is_empty() {
                    let l = CString::new(match lang.as_str() { "zh-hans" => "zh-cn", "zh-hant" => "zh-tw", l => l }).unwrap();
                    (fc.FcPatternAddString)(p, c"lang".as_ptr(), l.as_ptr());
                }
                (fc.FcPatternAddInteger)(p, c"weight".as_ptr(), (fc.FcWeightFromOpenType)(weight as c_int));
                (fc.FcPatternAddInteger)(p, c"slant".as_ptr(), if italic { 100 } else { 0 });
                (fc.FcPatternAddBool)(p, c"scalable".as_ptr(), 1);
                (fc.FcConfigSubstitute)(null_mut(), p, 0);
                (fc.FcDefaultSubstitute)(p);
                p
            }
        }

        fn string(&self, p: Pat, key: &CStr, n: c_int) -> Option<String> {
            let mut s = null_mut();
            let ok = unsafe { (self.fc.as_ref().unwrap().FcPatternGetString)(p, key.as_ptr(), n, &mut s) } == 0;
            ok.then(|| unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned())
        }

        fn open(&mut self, p: Pat) -> Option<FaceData> {
            let path = PathBuf::from(self.string(p, c"file", 0)?);
            let mut index = 0;
            unsafe { (self.fc.as_ref()?.FcPatternGetInteger)(p, c"index".as_ptr(), 0, &mut index) };
            let data = match self.files.get(&path) {
                Some(d) => d.clone(),
                None => {
                    let d = Mapped::open(&path)?;
                    self.files.insert(path, d.clone());
                    d
                }
            };
            // The upper half names an instance of a variable font; we set the axes ourselves.
            FaceData::new(Face::new(data, index as u32 & 0xFFFF)?)
        }

        pub fn find(&mut self, w: &Want) -> Option<FaceData> {
            self.fc.as_ref()?;
            match w {
                Want::Named { names, weight, italic, .. } => names.split(',').map(str::trim).find_map(|n| self.named(n, *weight, *italic)),
                Want::Emoji => self.sorted(("emoji".into(), 400, false), Lang::from("und-zsye"), '😀'),
                Want::Char { c, lang, weight, italic, mono } => {
                    let family = if *mono { "monospace" } else { "sans-serif" };
                    self.sorted((family.into(), *weight, *italic), *lang, *c)
                }
                Want::Look => None,
            }
        }

        fn named(&mut self, name: &str, weight: u16, italic: bool) -> Option<FaceData> {
            let p = self.pattern(name, weight, italic, Lang::NONE);
            let fc = self.fc.as_ref()?;
            let mut r = 0;
            let m = unsafe { (fc.FcFontMatch)(null_mut(), p, &mut r) };
            unsafe { (fc.FcPatternDestroy)(p) };
            if m.is_null() {
                return None;
            }
            // Fontconfig always answers something; for a real name only that family counts.
            let generic = matches!(name, "monospace" | "serif" | "sans-serif" | "system-ui" | "ui-monospace" | "emoji");
            let same = generic || (0..32).map_while(|i| self.string(m, c"family", i)).any(|f| f.eq_ignore_ascii_case(name));
            let face = if same { self.open(m) } else { None };
            unsafe { (self.fc.as_ref()?.FcPatternDestroy)(m) };
            face
        }

        fn sorted(&mut self, key: Sorted, lang: Lang, c: char) -> Option<FaceData> {
            let set = match self.sorted.get(&(key.clone(), lang)) {
                Some(s) => *s,
                None => {
                    let p = self.pattern(&key.0, key.1, key.2, lang);
                    let fc = self.fc.as_ref()?;
                    let mut r = 0;
                    let s = unsafe { (fc.FcFontSort)(null_mut(), p, 0, null_mut(), &mut r) };
                    unsafe { (fc.FcPatternDestroy)(p) };
                    self.sorted.insert((key, lang), s);
                    s
                }
            };
            // Without any font the list is null too.
            if set.is_null() || unsafe { (*set).fonts.is_null() } {
                return None;
            }
            let fc = self.fc.as_ref()?;
            let fonts = unsafe { std::slice::from_raw_parts((*set).fonts, (*set).n as usize) };
            let hit = fonts.iter().copied().find(|f| unsafe {
                let mut set = null_mut();
                (fc.FcPatternGetCharSet)(*f, c"charset".as_ptr(), 0, &mut set) == 0 && (fc.FcCharSetHasChar)(set, c as u32) != 0
            })?;
            self.open(hit)
        }

        /// How the user wants edges smoothed. None: no wish.
        pub fn look(&mut self) -> Option<(Smoothing, bool)> {
            self.fc.as_ref()?;
            let p = self.pattern("sans-serif", 400, false, Lang::NONE);
            let fc = self.fc.as_ref()?;
            let (mut r, mut rgba, mut aa, mut hint, mut style) = (0, 0, 1, 1, 1);
            let m = unsafe { (fc.FcFontMatch)(null_mut(), p, &mut r) };
            unsafe { (fc.FcPatternDestroy)(p) };
            if m.is_null() {
                return None;
            }
            unsafe {
                (fc.FcPatternGetInteger)(m, c"rgba".as_ptr(), 0, &mut rgba);
                (fc.FcPatternGetBool)(m, c"antialias".as_ptr(), 0, &mut aa);
                (fc.FcPatternGetBool)(m, c"hinting".as_ptr(), 0, &mut hint);
                (fc.FcPatternGetInteger)(m, c"hintstyle".as_ptr(), 0, &mut style);
                (fc.FcPatternDestroy)(m);
            }
            let smoothing = match (aa, rgba) {
                (0, _) => Smoothing::Off,
                (_, 1) => Smoothing::Subpixel(SubpixelOrder::Rgb),
                (_, 2) => Smoothing::Subpixel(SubpixelOrder::Bgr),
                (_, 3) => Smoothing::Subpixel(SubpixelOrder::VRgb),
                (_, 4) => Smoothing::Subpixel(SubpixelOrder::VBgr),
                (_, 5) => Smoothing::Gray,
                _ => return None,
            };
            Some((smoothing, hint != 0 && style != 0))
        }
    }
}

/// Asks Core Text, which knows the system's own fonts and what follows on them.
#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use crate::text::fonts::Mapped;
    use harfrust::font::{Blob, Font as Face, name::NameId};
    use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSRange, NSString, NSURL};
    use objc2::{rc::Retained, runtime::AnyObject};
    use std::{collections::HashMap, ffi::c_void, path::PathBuf, sync::Arc};

    // SAFETY: as in CTFont.h and CTFontDescriptor.h. Core Foundation's strings, arrays and dictionaries are Foundation's.
    #[link(name = "CoreText", kind = "framework")]
    unsafe extern "C" {
        static kCTFontFamilyNameAttribute: &'static NSString;
        static kCTFontNameAttribute: &'static NSString;
        static kCTFontURLAttribute: &'static NSString;
        static kCTFontTraitsAttribute: &'static NSString;
        static kCTFontWeightTrait: &'static NSString;
        static kCTFontSlantTrait: &'static NSString;
        fn CTFontDescriptorCreateWithAttributes(attributes: &NSDictionary<NSString, AnyObject>) -> *mut AnyObject;
        fn CTFontDescriptorCreateMatchingFontDescriptors(d: &AnyObject, mandatory: *const c_void) -> *mut NSArray<AnyObject>;
        fn CTFontDescriptorCopyAttribute(d: &AnyObject, name: &NSString) -> *mut AnyObject;
        fn CTFontCreateUIFontForLanguage(kind: u32, size: f64, lang: *const NSString) -> *mut AnyObject;
        fn CTFontCreateCopyWithAttributes(f: &AnyObject, size: f64, matrix: *const c_void, d: &AnyObject) -> *mut AnyObject;
        fn CTFontCreateForStringWithLanguage(f: &AnyObject, s: &NSString, r: NSRange, lang: *const NSString) -> *mut AnyObject;
        fn CTFontManagerCopyAvailableFontFamilyNames() -> *mut NSArray<NSString>;
        fn CTFontCopyFontDescriptor(f: &AnyObject) -> *mut AnyObject;
    }

    /// Takes over what a Create or Copy function returned.
    fn own<T: objc2::Message>(p: *mut T) -> Option<Retained<T>> {
        // SAFETY: such functions hand out one reference.
        unsafe { Retained::from_raw(p) }
    }

    /// Core Text counts weights from -1 to 1.
    fn trait_weight(w: u16) -> f64 {
        [-0.8, -0.6, -0.4, 0.0, 0.23, 0.3, 0.4, 0.56, 0.62][(w / 100).clamp(1, 9) as usize - 1]
    }

    pub struct Finder {
        files: HashMap<PathBuf, Arc<dyn AsRef<[u8]> + Send + Sync>>,
    }

    impl Finder {
        pub fn new() -> Finder {
            Finder { files: HashMap::new() }
        }

        pub fn look(&mut self) -> Option<(Smoothing, bool)> {
            None
        }

        fn faces(&mut self, path: PathBuf) -> Vec<Face> {
            let data = match self.files.get(&path) {
                Some(d) => d.clone(),
                None => {
                    let Some(d) = Mapped::open(&path) else { return vec![] };
                    self.files.insert(path, d.clone());
                    d
                }
            };
            let blob = Blob::from(data);
            (0..64).map_while(|i| Face::new(blob.clone(), i)).collect()
        }

        /// One of the system's own files, if it is there.
        fn file(&mut self, name: &str) -> Option<FaceData> {
            self.faces(format!("/System/Library/Fonts/{name}.ttf").into()).into_iter().find_map(FaceData::new)
        }

        fn open(&mut self, d: &AnyObject) -> Option<FaceData> {
            let get = |key: &NSString| own(unsafe { CTFontDescriptorCopyAttribute(d, key) });
            let (url, name) = unsafe { (get(kCTFontURLAttribute)?, get(kCTFontNameAttribute)?) };
            let path = url.downcast::<NSURL>().ok()?.path()?.to_string();
            let name = name.downcast::<NSString>().ok()?.to_string();
            let mut all = self.faces(path.into());
            let called = |f: &Face| f.names().get(NameId::POSTSCRIPT_NAME).and_then(|n| n.english_or_first()).map(|l| l.name().chars().collect::<String>());
            // Weights of a variable font have names of their own that start like the font's.
            let stem = |n: &str| n.split('-').next().unwrap_or("").to_owned();
            let names: Vec<String> = all.iter().map(|f| called(f).unwrap_or_default()).collect();
            let i = names.iter().position(|n| *n == name).or_else(|| names.iter().position(|n| stem(n) == stem(&name))).unwrap_or(0);
            (i < all.len()).then(|| all.swap_remove(i)).and_then(FaceData::new)
        }

        pub fn find(&mut self, w: &Want) -> Option<FaceData> {
            objc2::rc::autoreleasepool(|_| match w {
                Want::Named { names, weight, italic, .. } => names.split(',').map(str::trim).find_map(|n| self.named(n, *weight, *italic)),
                Want::Emoji => self.showing('😀', Lang::NONE, 400, false, false),
                Want::Char { c, lang, weight, italic, mono } => self.showing(*c, *lang, *weight, *italic, *mono),
                Want::Look => None,
            })
        }

        fn named(&mut self, name: &str, weight: u16, italic: bool) -> Option<FaceData> {
            let (file, other) = match (name, italic) {
                ("system-ui" | "sans-serif" | "ui-sans-serif", false) => ("SFNS", "Helvetica Neue"),
                ("system-ui" | "sans-serif" | "ui-sans-serif", true) => ("SFNSItalic", "Helvetica Neue"),
                ("ui-rounded", _) => ("SFNSRounded", "Helvetica Neue"),
                ("monospace" | "ui-monospace", false) => ("SFNSMono", "Menlo"),
                ("monospace" | "ui-monospace", true) => ("SFNSMonoItalic", "Menlo"),
                ("serif" | "ui-serif", false) => ("NewYork", "Times New Roman"),
                ("serif" | "ui-serif", true) => ("NewYorkItalic", "Times New Roman"),
                ("emoji", _) => return self.showing('😀', Lang::NONE, 400, false, false),
                _ => ("", name),
            };
            if let Some(f) = Some(file).filter(|f| !f.is_empty()).and_then(|f| self.file(f)) {
                return Some(f);
            }
            if let Some(f) = self.exactly(other, weight as f32, italic) {
                return Some(f);
            }
            // Core Text minds capital letters.
            let known = own(unsafe { CTFontManagerCopyAvailableFontFamilyNames() })?;
            let known = known.iter().map(|n| n.to_string()).find(|n| n != other && n.eq_ignore_ascii_case(other))?;
            self.exactly(&known, weight as f32, italic)
        }

        /// A family, or one font by its full PostScript name.
        fn exactly(&mut self, name: &str, weight: f32, italic: bool) -> Option<FaceData> {
            let text = NSString::from_str(name);
            [unsafe { kCTFontFamilyNameAttribute }, unsafe { kCTFontNameAttribute }].into_iter().find_map(|key| {
                let wish = dictionary(key, &text);
                let all = own(unsafe { CTFontDescriptorCreateMatchingFontDescriptors(&*descriptor(&wish)?, std::ptr::null()) })?;
                let same = |d: &Retained<AnyObject>| {
                    own(unsafe { CTFontDescriptorCopyAttribute(d, key) }).and_then(|v| v.downcast::<NSString>().ok()).is_some_and(|v| *v == *text)
                };
                all.to_vec().iter().filter(|d| same(d)).filter_map(|d| self.open(d)).min_by(|a, b| a.distance(weight, italic).total_cmp(&b.distance(weight, italic)))
            })
        }

        /// A font that has this character, the one the system itself would take if we can draw it.
        fn showing(&mut self, c: char, lang: Lang, weight: u16, italic: bool, mono: bool) -> Option<FaceData> {
            let traits: Retained<NSDictionary<NSString, AnyObject>> = unsafe {
                NSDictionary::from_retained_objects(&[kCTFontWeightTrait, kCTFontSlantTrait], &[
                    NSNumber::new_f64(trait_weight(weight)).into(), NSNumber::new_f64(if italic { 0.07 } else { 0.0 }).into(),
                ])
            };
            let s = NSString::from_str(c.encode_utf8(&mut [0; 4]));
            let lang = (!lang.as_str().is_empty()).then(|| NSString::from_str(lang.as_str()));
            let lang_ptr = lang.as_deref().map_or(std::ptr::null(), |l| l as *const NSString);
            // 1: the user's own monospace font, 2: the system's font.
            let base = own(unsafe { CTFontCreateUIFontForLanguage(if mono { 1 } else { 2 }, 16.0, lang_ptr) })?;
            let base = descriptor(&dictionary(unsafe { kCTFontTraitsAttribute }, &traits))
                .and_then(|d| own(unsafe { CTFontCreateCopyWithAttributes(&base, 16.0, std::ptr::null(), &d) })).unwrap_or(base);
            let f = own(unsafe { CTFontCreateForStringWithLanguage(&base, &s, NSRange::new(0, s.length()), lang_ptr) })?;
            let d = own(unsafe { CTFontCopyFontDescriptor(&f) })?;
            // The new PingFang keeps its shapes in a format that only Core Text reads.
            let drawn = |f: &Face| f.charmap().map_unicode(c).is_some_and(|g| f.outline_glyphs().get(g).is_some() || !f.bitmap_strikes().is_empty());
            if let Some(f) = self.open(&d).filter(|f| drawn(&f.font) && !f.family.contains("LastResort")) {
                return Some(f);
            }
            let traditional = lang.is_some_and(|l| ["hant", "tw", "hk", "mo"].iter().any(|t| l.to_string().contains(t)));
            let names: &[&str] = if traditional { &["Heiti TC", "Hiragino Sans"] } else { &["Hiragino Sans GB", "Heiti SC", "Hiragino Sans"] };
            names.iter().chain(&["Arial Unicode MS", "Apple Symbols"]).find_map(|n| self.named(n, weight, italic).filter(|f| f.covers(c)))
        }
    }

    fn dictionary(key: &NSString, v: &AnyObject) -> Retained<NSDictionary<NSString, AnyObject>> {
        NSDictionary::from_slices(&[key], &[v])
    }
    fn descriptor(attributes: &NSDictionary<NSString, AnyObject>) -> Option<Retained<AnyObject>> {
        own(unsafe { CTFontDescriptorCreateWithAttributes(attributes) })
    }

    #[test]
    fn finds_what_the_system_would() {
        let mut f = Finder::new();
        for (name, family) in [
            ("system-ui", "System Font"), ("ui-monospace", ".SF NS Mono"), ("serif", ".New York"), ("helvetica neue", "Helvetica Neue"), ("Menlo-Bold", "Menlo"),
        ] {
            assert_eq!(f.named(name, 400, false).map(|f| f.family).as_deref(), Some(family));
        }
        assert!(f.named("No Such Font", 400, false).is_none());
        let bold = f.named("Helvetica Neue", 700, true).unwrap();
        assert!(bold.weight == 700.0 && bold.italic);
        for (c, lang) in [('漢', "zh-hans"), ('漢', "zh-hant"), ('漢', "ja"), ('漢', ""), ('あ', "ja"), ('한', ""), ('ع', ""), ('א', ""), ('ก', ""), ('अ', ""), ('த', ""), ('ខ', ""), ('😀', "")] {
            for weight in [400, 700] {
                let t = std::time::Instant::now();
                let d = f.showing(c, lang.into(), weight, false, false).unwrap_or_else(|| panic!("no font for {c}"));
                eprintln!("{c} {lang} {weight}: {} {:?} {} in {:.1?}", d.family, d.font.names().get(NameId::POSTSCRIPT_NAME).and_then(|n| n.english_or_first()).map(|l| l.name().to_string()), d.weight, t.elapsed());
                assert!(d.covers(c));
            }
        }
        assert!(f.showing('\u{1FB00}', Lang::NONE, 400, false, false).is_none_or(|f| !f.family.contains("LastResort")));
    }
}

/// The first of the languages the user wants to read, where the system has a list of them.
#[cfg(target_os = "macos")]
pub(super) fn language() -> Option<String> {
    let l = objc2_foundation::NSUserDefaults::standardUserDefaults().stringArrayForKey(&objc2_foundation::NSString::from_str("AppleLanguages"))?;
    Some(l.firstObject()?.to_string())
}
#[cfg(windows)]
pub(super) fn language() -> Option<String> {
    use windows_sys::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
    let (mut n, mut b, mut len) = (0, [0u16; 512], 512);
    // One name after the other, each with a 0 at its end.
    let ok = unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut n, b.as_mut_ptr(), &mut len) };
    (ok != 0 && n > 0).then(|| String::from_utf16_lossy(b.split(|c| *c == 0).next().unwrap()))
}
#[cfg(not(any(target_os = "macos", windows)))]
pub(super) fn language() -> Option<String> {
    None
}

/// Reads the font folders itself.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod other {
    use super::*;
    use harfrust::font::Font as Face;
    use std::sync::Arc;

    pub struct Finder {
        db: fontdb::Database,
    }

    impl Finder {
        pub fn new() -> Finder {
            let mut db = fontdb::Database::new();
            db.load_system_fonts();
            Finder { db }
        }
        fn open(&mut self, id: fontdb::ID) -> Option<FaceData> {
            // SAFETY: the system's font files are not written to while the app runs.
            let (data, index) = unsafe { self.db.make_shared_face_data(id) }?;
            let data: Arc<dyn AsRef<[u8]> + Send + Sync> = data;
            FaceData::new(Face::new(data, index)?)
        }
        #[cfg(not(windows))]
        pub fn look(&mut self) -> Option<(Smoothing, bool)> {
            None
        }
        /// What the user chose with the ClearType tuner.
        #[cfg(windows)]
        pub fn look(&mut self) -> Option<(Smoothing, bool)> {
            let smoothing = match crate::platform::smoothing() {
                (false, ..) => Smoothing::Off,
                (true, false, _) => Smoothing::Gray,
                (true, true, rgb) => Smoothing::Subpixel(if rgb { crate::text::SubpixelOrder::Rgb } else { crate::text::SubpixelOrder::Bgr }),
            };
            Some((smoothing, true))
        }
        pub fn find(&mut self, w: &Want) -> Option<FaceData> {
            let style = |i: bool| if i { fontdb::Style::Italic } else { fontdb::Style::Normal };
            let names: &[&str] = &["Segoe UI", "Microsoft YaHei UI", "Yu Gothic UI", "Malgun Gothic", "Nirmala UI", "Leelawadee UI", "Segoe UI Symbol"];
            let (c, weight, italic, first): (char, u16, bool, &[&str]) = match w {
                Want::Named { names, weight, italic, .. } => {
                    // Windows 11 has newer fonts for its own programs.
                    let names = if cfg!(windows) {
                        names.replace("system-ui", "Segoe UI Variable, sans-serif").replace("ui-monospace", "Cascadia Mono, monospace")
                    } else {
                        names.to_string()
                    };
                    let id = names.split(',').map(str::trim).find_map(|n| {
                        let n = match n {
                            "monospace" => "Consolas",
                            "serif" => "Georgia",
                            "sans-serif" => "Segoe UI",
                            n => n,
                        };
                        self.db.query(&fontdb::Query { families: &[fontdb::Family::Name(n)], weight: fontdb::Weight(*weight), style: style(*italic), ..Default::default() })
                    })?;
                    return self.open(id);
                }
                Want::Emoji => ('😀', 400, false, &["Segoe UI Emoji"]),
                Want::Char { c, lang, weight, italic, .. } => (*c, *weight, *italic, match lang.as_str().get(..2) {
                    Some("ja") => &["Yu Gothic UI"],
                    Some("ko") => &["Malgun Gothic"],
                    _ if lang.as_str().contains("hant") || ["-tw", "-hk", "-mo"].iter().any(|e| lang.as_str().ends_with(e)) => &["Microsoft JhengHei UI"],
                    // Chinese fonts have kana too, but not ones that go with Japanese text.
                    _ if matches!(c, '\u{3040}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' | '\u{FF66}'..='\u{FF9F}') => &["Yu Gothic UI"],
                    _ => &[],
                }),
                Want::Look => return None,
            };
            let score = |i: &fontdb::FaceInfo| {
                let name = i.families.first().map_or("", |f| f.0.as_str());
                let at = first.iter().chain(names).position(|n| *n == name).unwrap_or(50) as i32;
                at * 1000 + (i.weight.0 as i32 - weight as i32).abs() + if (i.style == fontdb::Style::Normal) == italic { 900 } else { 0 }
            };
            let mut all: Vec<(i32, fontdb::ID)> = self.db.faces().map(|i| (score(i), i.id)).collect();
            all.sort_unstable_by_key(|s| s.0);
            let id = all.into_iter().find(|(_, id)| {
                self.db.with_face_data(*id, |d, i| {
                    // SAFETY: the face does not leave this closure.
                    let d: &'static [u8] = unsafe { std::mem::transmute(d) };
                    Face::new(d, i).is_some_and(|f| f.charmap().map_unicode(c).is_some())
                }) == Some(true)
            })?.1;
            self.open(id)
        }
    }
    #[cfg(windows)]
    #[test]
    fn finds_what_windows_would() {
        let mut f = Finder::new();
        assert!(!language().unwrap().is_empty());
        for (c, lang, weight, family) in [
            ('あ', "", 400, "Yu Gothic UI"), ('語', "ja", 600, "Yu Gothic UI"), ('你', "zh-cn", 400, "Microsoft YaHei UI"), ('你', "zh-hk", 400, "Microsoft JhengHei UI"),
            ('한', "", 400, "Malgun Gothic"),
        ] {
            // Not every Windows has every font, and Wine has none of them.
            if f.db.faces().any(|i| i.families[0].0 == family) {
                let d = f.find(&Want::Char { c, lang: lang.into(), weight, italic: false, mono: false }).unwrap();
                assert_eq!((d.family.as_str(), d.weight), (family, weight as f32), "{c}");
            }
        }
    }
}
