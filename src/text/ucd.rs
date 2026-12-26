// Written by tools/ucd.py from Unicode 17. Do not edit.
#[allow(clippy::upper_case_acronyms, non_camel_case_types, dead_code)]
mod classes {
    #[repr(u8)]
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum Lb { AL, BK, CR, LF, NL, SP, ZW, WJ, GL, CM, ZWJ, OP, OPe, CL, CP, CPe, EX, SY, IS, QU, QUi, QUf, BA, HH, HY, NS, BB, B2, CB, HL, NU, PR, PO, IN, ID, EB, EM, JL, JV, JT, H2, H3, RI, AK, AP, AS, VF, VI, DC }
    #[repr(u8)]
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum Gcb { Other, CR, LF, Control, Extend, ZWJ, RegionalIndicator, Prepend, SpacingMark, L, V, T, LV, LVT }
    #[repr(u8)]
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum Wb { Other, CR, LF, Newline, Extend, ZWJ, Format, Katakana, HebrewLetter, ALetter, SingleQuote, DoubleQuote, MidNumLet, MidLetter, MidNum, Numeric, ExtendNumLet, RegionalIndicator, WSegSpace }
    #[repr(u8)]
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum Bidi { L, R, AL, EN, ES, ET, AN, CS, NSM, BN, B, S, WS, ON, LRE, LRO, RLE, RLO, PDF, LRI, RLI, FSI, PDI }
}
pub use classes::*;
pub const STAGE2: usize = 1088;
pub const STAGE3: usize = 3648;
pub const RECORDS: usize = 67904;
/// ISO 15924 names; the first three are common, inherited and unknown.
pub static SCRIPTS: [[u8; 4]; 175] = [*b"Zyyy", *b"Zinh", *b"Zzzz", *b"Adlm", *b"Ahom", *b"Hluw", *b"Arab", *b"Armn", *b"Avst", *b"Bali", *b"Bamu", *b"Bass", *b"Batk", *b"Beng", *b"Berf", *b"Bhks", *b"Bopo", *b"Brah", *b"Brai", *b"Bugi", *b"Buhd", *b"Cans", *b"Cari", *b"Aghb", *b"Cakm", *b"Cham", *b"Cher", *b"Chrs", *b"Copt", *b"Xsux", *b"Cprt", *b"Cpmn", *b"Cyrl", *b"Dsrt", *b"Deva", *b"Diak", *b"Dogr", *b"Dupl", *b"Egyp", *b"Elba", *b"Elym", *b"Ethi", *b"Gara", *b"Geor", *b"Glag", *b"Goth", *b"Gran", *b"Grek", *b"Gujr", *b"Gong", *b"Guru", *b"Gukh", *b"Hani", *b"Hang", *b"Rohg", *b"Hano", *b"Hatr", *b"Hebr", *b"Hira", *b"Armi", *b"Phli", *b"Prti", *b"Java", *b"Kthi", *b"Knda", *b"Kana", *b"Kawi", *b"Kali", *b"Khar", *b"Kits", *b"Khmr", *b"Khoj", *b"Sind", *b"Krai", *b"Laoo", *b"Latn", *b"Lepc", *b"Limb", *b"Lina", *b"Linb", *b"Lisu", *b"Lyci", *b"Lydi", *b"Mahj", *b"Maka", *b"Mlym", *b"Mand", *b"Mani", *b"Marc", *b"Gonm", *b"Medf", *b"Mtei", *b"Mend", *b"Merc", *b"Mero", *b"Plrd", *b"Modi", *b"Mong", *b"Mroo", *b"Mult", *b"Mymr", *b"Nbat", *b"Nagm", *b"Nand", *b"Talu", *b"Newa", *b"Nkoo", *b"Nshu", *b"Hmnp", *b"Ogam", *b"Olck", *b"Onao", *b"Hung", *b"Ital", *b"Narb", *b"Perm", *b"Xpeo", *b"Sogo", *b"Sarb", *b"Orkh", *b"Ougr", *b"Orya", *b"Osge", *b"Osma", *b"Hmng", *b"Palm", *b"Pauc", *b"Phag", *b"Phnx", *b"Phlp", *b"Rjng", *b"Runr", *b"Samr", *b"Saur", *b"Shrd", *b"Shaw", *b"Sidd", *b"Sidt", *b"Sgnw", *b"Sinh", *b"Sogd", *b"Sora", *b"Soyo", *b"Sund", *b"Sunu", *b"Sylo", *b"Syrc", *b"Tglg", *b"Tagb", *b"Tale", *b"Lana", *b"Tavt", *b"Tayo", *b"Takr", *b"Taml", *b"Tnsa", *b"Tang", *b"Telu", *b"Thaa", *b"Thai", *b"Tibt", *b"Tfng", *b"Tirh", *b"Todr", *b"Tols", *b"Toto", *b"Tutg", *b"Ugar", *b"Vaii", *b"Vith", *b"Wcho", *b"Wara", *b"Yezi", *b"Yiii", *b"Zanb"];
/// Opening bracket, closing bracket.
pub static BRACKETS: [(u16, u16); 64] = [(0x28, 0x29), (0x5b, 0x5d), (0x7b, 0x7d), (0xf3a, 0xf3b), (0xf3c, 0xf3d), (0x169b, 0x169c), (0x2045, 0x2046), (0x207d, 0x207e), (0x208d, 0x208e), (0x2308, 0x2309), (0x230a, 0x230b), (0x2329, 0x232a), (0x2768, 0x2769), (0x276a, 0x276b), (0x276c, 0x276d), (0x276e, 0x276f), (0x2770, 0x2771), (0x2772, 0x2773), (0x2774, 0x2775), (0x27c5, 0x27c6), (0x27e6, 0x27e7), (0x27e8, 0x27e9), (0x27ea, 0x27eb), (0x27ec, 0x27ed), (0x27ee, 0x27ef), (0x2983, 0x2984), (0x2985, 0x2986), (0x2987, 0x2988), (0x2989, 0x298a), (0x298b, 0x298c), (0x298d, 0x2990), (0x298f, 0x298e), (0x2991, 0x2992), (0x2993, 0x2994), (0x2995, 0x2996), (0x2997, 0x2998), (0x29d8, 0x29d9), (0x29da, 0x29db), (0x29fc, 0x29fd), (0x2e22, 0x2e23), (0x2e24, 0x2e25), (0x2e26, 0x2e27), (0x2e28, 0x2e29), (0x2e55, 0x2e56), (0x2e57, 0x2e58), (0x2e59, 0x2e5a), (0x2e5b, 0x2e5c), (0x3008, 0x3009), (0x300a, 0x300b), (0x300c, 0x300d), (0x300e, 0x300f), (0x3010, 0x3011), (0x3014, 0x3015), (0x3016, 0x3017), (0x3018, 0x3019), (0x301a, 0x301b), (0xfe59, 0xfe5a), (0xfe5b, 0xfe5c), (0xfe5d, 0xfe5e), (0xff08, 0xff09), (0xff3b, 0xff3d), (0xff5b, 0xff5d), (0xff5f, 0xff60), (0xff62, 0xff63)];
