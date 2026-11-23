//! Integer hash of schema §10.2, exactly. WorldForger ports this with 16-bit-split
//! multiplication in doubles; here `u32::wrapping_mul` gives the same results.

/// Stream ids (§10.2).
pub const S_X: u32 = 1;
pub const S_Z: u32 = 2;
pub const S_KEEP: u32 = 3;
pub const S_PRIORITY: u32 = 4;
pub const S_SPECIES: u32 = 5;
pub const S_SCALE: u32 = 6;
pub const S_YAW: u32 = 7;
pub const S_LEAN_DIR: u32 = 8;
pub const S_LEAN: u32 = 9;
pub const S_COLOR: u32 = 10;
pub const S_SIDE: u32 = 11;
pub const S_OFFSET: u32 = 12;
pub const S_ALONG: u32 = 13;

#[inline]
pub fn mul32(a: u32, b: u32) -> u32 {
    a.wrapping_mul(b)
}

/// "lowbias32" finalizer.
#[inline]
pub fn fmix(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = mul32(x, 0x7FEB_352D);
    x ^= x >> 15;
    x = mul32(x, 0x846C_A68B);
    x ^ (x >> 16)
}

#[inline]
pub fn mix(h: u32, v: u32) -> u32 {
    fmix(h ^ fmix(v ^ 0x9E37_79B9))
}

/// FNV-1a 32 over the UTF-8 bytes.
pub fn str_hash(s: &str) -> u32 {
    s.bytes().fold(0x811C_9DC5, |h, b| mul32(h ^ b as u32, 0x0100_0193))
}

/// [0, 1).
#[inline]
pub fn u01(h: u32) -> f64 {
    h as f64 / 4_294_967_296.0
}

/// `i mod 2^32`, two's complement for negative integers.
#[inline]
pub fn u32_of(i: i64) -> u32 {
    i as u32
}

pub fn layer_seed(seed: u32, uuid: &str) -> u32 {
    mix(mix(0x4153_5452, seed), str_hash(uuid))
}

pub fn cell_seed(layer_seed: u32, cx: i64, cz: i64) -> u32 {
    mix(mix(layer_seed, u32_of(cx)), u32_of(cz))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// §10.2 anchor vectors; WorldForger's suite asserts the same table.
    #[test]
    fn anchor_vectors() {
        assert_eq!(mul32(0xFFFF_FFFF, 0xFFFF_FFFF), 0x0000_0001);
        assert_eq!(mul32(0x1234_5678, 0x9ABC_DEF0), 0x242D_2080);
        assert_eq!(fmix(0), 0);
        assert_eq!(fmix(1), 0x6889_90C0);
        assert_eq!(fmix(0xDEAD_BEEF), 0xE628_C683);
        assert_eq!(mix(0, 0), 0xAE6F_80F1);
        assert_eq!(mix(1, 2), 0x2300_69CE);
        assert_eq!(mix(0x4153_5452, 1234), 0x7340_0963);
        assert_eq!(str_hash(""), 0x811C_9DC5);
        assert_eq!(str_hash("a"), 0xE40C_292C);
        let uuid = "00000000-0000-4000-8000-000000000001";
        assert_eq!(str_hash(uuid), 0xCF70_3DA2);
        let ls = layer_seed(1234, uuid);
        assert_eq!(ls, 0x5DC8_B360);
        assert_eq!(cell_seed(ls, 3, -1), 0xCA94_09BD);
    }

    /// The 16-bit-split form in doubles (the Luau algorithm) agrees with wrapping_mul.
    #[test]
    fn split_mul_matches() {
        let split = |a: u32, b: u32| -> u32 {
            let (a, b) = (a as f64, b as f64);
            let lo = a % 65536.0;
            let hi = (a / 65536.0).floor();
            ((lo * b + ((hi * b) % 65536.0) * 65536.0) % 4_294_967_296.0) as u32
        };
        let mut h = 1u32;
        for _ in 0..100_000 {
            h = fmix(h.wrapping_add(0x9E37_79B9));
            let g = fmix(h);
            assert_eq!(split(h, g), mul32(h, g));
        }
        assert_eq!(u32_of(-1), 0xFFFF_FFFF);
        assert!(u01(u32::MAX) < 1.0);
    }
}
