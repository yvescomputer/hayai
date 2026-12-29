//! Eight pixels at a time. Plain arrays and loops: inside a function compiled for AVX2 each operation
//! becomes one instruction, elsewhere two. Everything has to be inlined for that.

use std::ops::*;

pub const N: usize = 8;

#[derive(Clone, Copy)]
#[repr(C, align(32))]
pub struct F(pub [f32; N]);

/// A mask: all bits set, or none.
#[derive(Clone, Copy)]
#[repr(C, align(32))]
pub struct M(pub [u32; N]);

#[inline(always)]
fn each(f: impl Fn(usize) -> f32) -> F {
    let mut o = [0.0; N];
    for i in 0..N {
        o[i] = f(i);
    }
    F(o)
}
#[inline(always)]
fn mask(f: impl Fn(usize) -> bool) -> M {
    let mut o = [0; N];
    for i in 0..N {
        o[i] = if f(i) { u32::MAX } else { 0 };
    }
    M(o)
}

macro_rules! op {
    ($t:ident, $f:ident, $o:tt) => {
        impl $t for F {
            type Output = F;
            #[inline(always)]
            fn $f(self, b: F) -> F {
                each(|i| self.0[i] $o b.0[i])
            }
        }
        impl $t<f32> for F {
            type Output = F;
            #[inline(always)]
            fn $f(self, b: f32) -> F {
                each(|i| self.0[i] $o b)
            }
        }
    };
}
op!(Add, add, +);
op!(Sub, sub, -);
op!(Mul, mul, *);
op!(Div, div, /);

impl F {
    #[inline(always)]
    pub fn new(v: f32) -> F {
        F([v; N])
    }
    /// v, v + 1, v + 2, ...
    #[inline(always)]
    pub fn ramp(v: f32) -> F {
        each(|i| v + i as f32)
    }
    #[inline(always)]
    pub fn min(self, b: F) -> F {
        each(|i| if self.0[i] < b.0[i] { self.0[i] } else { b.0[i] })
    }
    #[inline(always)]
    pub fn max(self, b: F) -> F {
        each(|i| if self.0[i] > b.0[i] { self.0[i] } else { b.0[i] })
    }
    #[inline(always)]
    pub fn clamp(self, lo: f32, hi: f32) -> F {
        self.max(F::new(lo)).min(F::new(hi))
    }
    #[inline(always)]
    pub fn sqrt(self) -> F {
        each(|i| self.0[i].sqrt())
    }
    #[inline(always)]
    pub fn abs(self) -> F {
        each(|i| f32::from_bits(self.0[i].to_bits() & 0x7FFF_FFFF))
    }
    /// 1 or -1.
    #[inline(always)]
    pub fn sign(self) -> F {
        each(|i| f32::from_bits(self.0[i].to_bits() & 0x8000_0000 | 0x3F80_0000))
    }
    /// Only for values that fit an i32.
    #[inline(always)]
    pub fn floor(self) -> F {
        each(|i| {
            let t = unsafe { self.0[i].to_int_unchecked::<i32>() } as f32;
            t - if t > self.0[i] { 1.0 } else { 0.0 }
        })
    }
    #[inline(always)]
    pub fn fract(self) -> F {
        self - self.floor()
    }
    #[inline(always)]
    pub fn lt(self, b: F) -> M {
        mask(|i| self.0[i] < b.0[i])
    }
    #[inline(always)]
    pub fn gt(self, b: f32) -> M {
        mask(|i| self.0[i] > b)
    }
    #[inline(always)]
    pub fn le(self, b: f32) -> M {
        mask(|i| self.0[i] <= b)
    }
    #[inline(always)]
    pub fn hypot(self, b: F) -> F {
        (self * self + b * b).sqrt()
    }
    /// Self at 0, `b` at 1.
    #[inline(always)]
    pub fn mix(self, b: F, k: F) -> F {
        self + (b - self) * k
    }
    #[inline(always)]
    pub fn log2(self) -> F {
        each(|i| {
            // Mantissa between sqrt(1/2) and sqrt(2), then the series of atanh.
            let b = self.0[i].to_bits().wrapping_sub(0x3F35_04F3);
            let e = (b as i32 >> 23) as f32;
            let m = f32::from_bits((b & 0x007F_FFFF).wrapping_add(0x3F35_04F3));
            let t = (m - 1.0) / (m + 1.0);
            let s = t * t;
            e + t * (2.885_390_1 + s * (0.961_796_7 + s * (0.577_078 + s * 0.412_198_57)))
        })
    }
    #[inline(always)]
    pub fn exp2(self) -> F {
        let x = self.clamp(-126.0, 126.0);
        let n = (x + 0.5).floor();
        each(|i| {
            let f = x.0[i] - n.0[i];
            let p = 1.0 + f * (0.693_147_2 + f * (0.240_226_5 + f * (0.055_504_11 + f * (0.009_618_129 + f * (0.001_333_355_8 + f * 0.000_154_035_3)))));
            f32::from_bits((((unsafe { n.0[i].to_int_unchecked::<i32>() }) + 127) as u32) << 23) * p
        })
    }
    /// For positive numbers. 0 stays practically 0.
    #[inline(always)]
    pub fn pow(self, e: f32) -> F {
        (self.log2() * e).exp2()
    }
}

impl M {
    #[inline(always)]
    pub fn pick(self, yes: F, no: F) -> F {
        each(|i| f32::from_bits(self.0[i] & yes.0[i].to_bits() | !self.0[i] & no.0[i].to_bits()))
    }
    #[inline(always)]
    pub fn and(self, b: M) -> M {
        let mut o = self.0;
        for i in 0..N {
            o[i] &= b.0[i];
        }
        M(o)
    }
    #[inline(always)]
    pub fn or(self, b: M) -> M {
        let mut o = self.0;
        for i in 0..N {
            o[i] |= b.0[i];
        }
        M(o)
    }
    #[inline(always)]
    pub fn any(self) -> bool {
        self.0.iter().fold(0, |a, b| a | b) != 0
    }
    #[inline(always)]
    pub fn all(self) -> bool {
        self.0.iter().fold(u32::MAX, |a, b| a & b) != 0
    }
}

/// Compiles a function twice, for AVX2 and for whatever the target always has, and picks when called.
macro_rules! fast {
    ($(#[$m:meta])* fn $n:ident($($a:ident: $t:ty),* $(,)?) $body:block) => {
        $(#[$m])*
        fn $n($($a: $t),*) {
            #[inline(always)]
            fn body($($a: $t),*) $body
            #[cfg(target_arch = "x86_64")]
            {
                #[target_feature(enable = "avx2,fma")]
                unsafe fn wide($($a: $t),*) {
                    body($($a),*)
                }
                if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
                    return unsafe { wide($($a),*) };
                }
            }
            body($($a),*)
        }
    };
}
pub(super) use fast;

/// Compiles a drawing function once for the baseline target and, on x86_64, once for AVX2 + FMA.
macro_rules! dual {
    ($vis:vis mod $n:ident ($($a:ident: $t:ty),* $(,)?) $body:block) => {
        $vis mod $n {
            use super::*;
            #[inline(always)]
            fn body($($a: $t),*) $body
            pub fn base($($a: $t),*) {
                body($($a),*)
            }
            #[cfg(target_arch = "x86_64")]
            #[target_feature(enable = "avx2,fma")]
            pub unsafe fn wide($($a: $t),*) {
                body($($a),*)
            }
        }
    };
}
pub(super) use dual;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pow_is_close() {
        for i in 1..400 {
            let x = i as f32 / 100.0;
            for e in [1.0 / 2.4, 2.4, 3.2, 1.0 / 3.0, 0.8] {
                let (a, b) = (F::new(x).pow(e).0[3], x.powf(e));
                assert!((a - b).abs() <= 3e-6 * b.max(1.0), "{x}^{e}: {a} {b}");
            }
        }
        assert!(F::new(0.0).pow(0.8).0[0] < 1e-20);
        assert_eq!(F::ramp(-2.5).floor().0, [-3.0, -2.0, -1.0, 0.0, 1.0, 2.0, 3.0, 4.0]);
    }
}
