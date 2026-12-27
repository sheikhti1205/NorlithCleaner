//! Minimal RFC 8032 Ed25519 signature verification for update manifests.
//!
//! The workspace has no external cryptography dependency, so this module
//! implements the small, fixed part of Ed25519 needed to verify a detached
//! signature with a pinned public key. Signing is only present under `cfg(test)`
//! to build manifest fixtures; production code only verifies.

use std::sync::OnceLock;

const FIELD_MODULUS: [u64; 4] = [
    0xFFFF_FFFF_FFFF_FFED,
    0xFFFF_FFFF_FFFF_FFFF,
    0xFFFF_FFFF_FFFF_FFFF,
    0x7FFF_FFFF_FFFF_FFFF,
];

const SCALAR_L: [u8; 32] = [
    0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Field([u64; 4]);

fn limbs_ge(left: &[u64; 4], right: &[u64; 4]) -> bool {
    for index in (0..4).rev() {
        if left[index] != right[index] {
            return left[index] > right[index];
        }
    }
    true
}

fn limbs_sub(left: &[u64; 4], right: &[u64; 4]) -> [u64; 4] {
    let mut result = [0u64; 4];
    let mut borrow = 0u64;
    for index in 0..4 {
        let (partial, first_borrow) = left[index].overflowing_sub(right[index]);
        let (value, second_borrow) = partial.overflowing_sub(borrow);
        result[index] = value;
        borrow = (first_borrow as u64) | (second_borrow as u64);
    }
    result
}

impl Field {
    const ZERO: Self = Self([0, 0, 0, 0]);
    const ONE: Self = Self([1, 0, 0, 0]);

    fn from_u64(value: u64) -> Self {
        Self([value, 0, 0, 0])
    }

    fn is_zero(&self) -> bool {
        self.0 == [0, 0, 0, 0]
    }

    fn from_canonical_bytes(bytes: &[u8; 32]) -> Option<Self> {
        if bytes[31] & 0x80 != 0 {
            return None;
        }
        let mut limbs = [0u64; 4];
        for (index, chunk) in bytes.chunks_exact(8).enumerate() {
            limbs[index] = u64::from_le_bytes(chunk.try_into().expect("eight bytes"));
        }
        if limbs_ge(&limbs, &FIELD_MODULUS) {
            return None;
        }
        Some(Self(limbs))
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn to_bytes(&self) -> [u8; 32] {
        let mut bytes = [0u8; 32];
        for index in 0..4 {
            bytes[index * 8..index * 8 + 8].copy_from_slice(&self.0[index].to_le_bytes());
        }
        bytes
    }

    fn neg(&self) -> Self {
        if self.is_zero() {
            Self::ZERO
        } else {
            Self(limbs_sub(&FIELD_MODULUS, &self.0))
        }
    }

    fn add(&self, other: &Self) -> Self {
        let mut limbs = [0u64; 4];
        let mut carry = 0u128;
        for index in 0..4 {
            let sum = self.0[index] as u128 + other.0[index] as u128 + carry;
            limbs[index] = sum as u64;
            carry = sum >> 64;
        }
        if limbs_ge(&limbs, &FIELD_MODULUS) {
            limbs = limbs_sub(&limbs, &FIELD_MODULUS);
        }
        Self(limbs)
    }

    fn sub(&self, other: &Self) -> Self {
        self.add(&other.neg())
    }

    fn mul(&self, other: &Self) -> Self {
        let mut wide = [0u64; 8];
        for i in 0..4 {
            let mut carry = 0u128;
            for j in 0..4 {
                let sum = wide[i + j] as u128 + (self.0[i] as u128) * (other.0[j] as u128) + carry;
                wide[i + j] = sum as u64;
                carry = sum >> 64;
            }
            let mut index = i + 4;
            while carry != 0 && index < 8 {
                let sum = wide[index] as u128 + carry;
                wide[index] = sum as u64;
                carry = sum >> 64;
                index += 1;
            }
        }
        // Fold the upper 256 bits using 2^256 == 38 (mod 2^255 - 19).
        let mut acc = [0u64; 6];
        acc[..4].copy_from_slice(&wide[..4]);
        let mut carry = 0u128;
        for index in 0..4 {
            let sum = acc[index] as u128 + (wide[index + 4] as u128) * 38 + carry;
            acc[index] = sum as u64;
            carry = sum >> 64;
        }
        let mut index = 4;
        while carry != 0 && index < 6 {
            let sum = acc[index] as u128 + carry;
            acc[index] = sum as u64;
            carry = sum >> 64;
            index += 1;
        }
        let high = acc[4] as u128 + ((acc[5] as u128) << 64);
        let add = high * 38;
        let mut limbs = [acc[0], acc[1], acc[2], acc[3]];
        let sum = limbs[0] as u128 + add;
        limbs[0] = sum as u64;
        let mut carry = sum >> 64;
        for limb in limbs.iter_mut().skip(1) {
            let sum = *limb as u128 + carry;
            *limb = sum as u64;
            carry = sum >> 64;
        }
        if carry != 0 {
            let sum = limbs[0] as u128 + 38;
            limbs[0] = sum as u64;
            let mut carry = sum >> 64;
            for limb in limbs.iter_mut().skip(1) {
                let sum = *limb as u128 + carry;
                *limb = sum as u64;
                carry = sum >> 64;
            }
        }
        while limbs_ge(&limbs, &FIELD_MODULUS) {
            limbs = limbs_sub(&limbs, &FIELD_MODULUS);
        }
        Self(limbs)
    }

    fn square(&self) -> Self {
        self.mul(self)
    }

    fn pow(&self, exponent: &[u8; 32]) -> Self {
        let mut result = Self::ONE;
        for bit_index in (0..256).rev() {
            result = result.square();
            if (exponent[bit_index / 8] >> (bit_index % 8)) & 1 == 1 {
                result = result.mul(self);
            }
        }
        result
    }
}

fn p_minus_2() -> [u8; 32] {
    let mut exponent = [0xff; 32];
    exponent[0] = 0xeb;
    exponent[31] = 0x7f;
    exponent
}

fn p_plus_3_over_8() -> [u8; 32] {
    let mut exponent = [0xff; 32];
    exponent[0] = 0xfe;
    exponent[31] = 0x0f;
    exponent
}

fn p_minus_1_over_4() -> [u8; 32] {
    let mut exponent = [0xff; 32];
    exponent[0] = 0xfb;
    exponent[31] = 0x1f;
    exponent
}

fn curve_d() -> Field {
    static D: OnceLock<Field> = OnceLock::new();
    *D.get_or_init(|| {
        let numerator = Field::from_u64(121665).neg();
        let denominator = Field::from_u64(121666);
        numerator.mul(&denominator.pow(&p_minus_2()))
    })
}

fn sqrt_minus_one() -> Field {
    static SQRT_M1: OnceLock<Field> = OnceLock::new();
    *SQRT_M1.get_or_init(|| Field::from_u64(2).pow(&p_minus_1_over_4()))
}

#[derive(Clone, Copy, Debug)]
struct Point {
    x: Field,
    y: Field,
    z: Field,
    t: Field,
}

impl Point {
    fn identity() -> Self {
        Self {
            x: Field::ZERO,
            y: Field::ONE,
            z: Field::ONE,
            t: Field::ZERO,
        }
    }

    fn add(&self, other: &Self) -> Self {
        let d = curve_d();
        let a = self.y.sub(&self.x).mul(&other.y.sub(&other.x));
        let b = self.y.add(&self.x).mul(&other.y.add(&other.x));
        let tt = d.mul(&self.t).mul(&other.t);
        let c = tt.add(&tt);
        let zz = self.z.mul(&other.z);
        let dd = zz.add(&zz);
        let e = b.sub(&a);
        let f = dd.sub(&c);
        let g = dd.add(&c);
        let h = b.add(&a);
        Self {
            x: e.mul(&f),
            y: g.mul(&h),
            t: e.mul(&h),
            z: f.mul(&g),
        }
    }

    fn scalar_mul(&self, scalar: &[u8; 32]) -> Self {
        let mut result = Self::identity();
        for byte_index in (0..32).rev() {
            for bit_index in (0..8).rev() {
                result = result.add(&result);
                if (scalar[byte_index] >> bit_index) & 1 == 1 {
                    result = result.add(self);
                }
            }
        }
        result
    }

    fn equals(&self, other: &Self) -> bool {
        self.x.mul(&other.z) == other.x.mul(&self.z) && self.y.mul(&other.z) == other.y.mul(&self.z)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn encode(&self) -> [u8; 32] {
        let inverse = self.z.pow(&p_minus_2());
        let x = self.x.mul(&inverse);
        let y = self.y.mul(&inverse);
        let mut bytes = y.to_bytes();
        if x.0[0] & 1 == 1 {
            bytes[31] |= 0x80;
        }
        bytes
    }

    fn decode(bytes: &[u8; 32]) -> Option<Self> {
        let sign = (bytes[31] >> 7) & 1;
        let mut y_bytes = *bytes;
        y_bytes[31] &= 0x7f;
        let y = Field::from_canonical_bytes(&y_bytes)?;
        let y_squared = y.square();
        let numerator = y_squared.sub(&Field::ONE);
        let denominator = curve_d().mul(&y_squared).add(&Field::ONE);
        let inverse = denominator.pow(&p_minus_2());
        let x_squared = numerator.mul(&inverse);
        let mut x = x_squared.pow(&p_plus_3_over_8());
        if x.square() != x_squared {
            x = x.mul(&sqrt_minus_one());
            if x.square() != x_squared {
                return None;
            }
        }
        if x.is_zero() && sign == 1 {
            return None;
        }
        if (x.0[0] & 1) as u8 != sign {
            x = x.neg();
        }
        Some(Self {
            x,
            y,
            z: Field::ONE,
            t: x.mul(&y),
        })
    }
}

fn base_point() -> Point {
    static BASE: OnceLock<Point> = OnceLock::new();
    *BASE.get_or_init(|| {
        let mut bytes = [0x66u8; 32];
        bytes[0] = 0x58;
        Point::decode(&bytes).expect("the Ed25519 base point decodes")
    })
}

fn scalar_ge(left: &[u8; 32], right: &[u8; 32]) -> bool {
    for index in (0..32).rev() {
        if left[index] != right[index] {
            return left[index] > right[index];
        }
    }
    true
}

fn scalar_sub(left: &mut [u8; 32], right: &[u8; 32]) {
    let mut borrow = 0i32;
    for index in 0..32 {
        let value = left[index] as i32 - right[index] as i32 - borrow;
        if value < 0 {
            left[index] = (value + 256) as u8;
            borrow = 1;
        } else {
            left[index] = value as u8;
            borrow = 0;
        }
    }
}

fn scalar_reduce(input: &[u8; 64]) -> [u8; 32] {
    let mut remainder = [0u8; 32];
    for bit_index in (0..512).rev() {
        let bit = (input[bit_index / 8] >> (bit_index % 8)) & 1;
        let mut carry = bit;
        for byte in &mut remainder {
            let next = *byte >> 7;
            *byte = (*byte << 1) | carry;
            carry = next;
        }
        if scalar_ge(&remainder, &SCALAR_L) {
            scalar_sub(&mut remainder, &SCALAR_L);
        }
    }
    remainder
}

/// Verifies a detached 64-byte Ed25519 signature over `message` with a raw
/// 32-byte public key. Returns false for malformed points or scalars.
pub fn verify(public_key: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> bool {
    let mut s = [0u8; 32];
    s.copy_from_slice(&signature[32..]);
    if scalar_ge(&s, &SCALAR_L) {
        return false;
    }
    let mut r_bytes = [0u8; 32];
    r_bytes.copy_from_slice(&signature[..32]);
    let Some(public) = Point::decode(public_key) else {
        return false;
    };
    let Some(r_point) = Point::decode(&r_bytes) else {
        return false;
    };
    let mut hasher = Sha512::new();
    hasher.update(&r_bytes);
    hasher.update(public_key);
    hasher.update(message);
    let h = scalar_reduce(&hasher.finalize());
    let left = base_point().scalar_mul(&s);
    let right = r_point.add(&public.scalar_mul(&h));
    left.equals(&right)
}

// SHA-512 (FIPS 180-4), used only for Ed25519 message and key hashing.
const SHA512_K: [u64; 80] = [
    0x428a2f98d728ae22,
    0x7137449123ef65cd,
    0xb5c0fbcfec4d3b2f,
    0xe9b5dba58189dbbc,
    0x3956c25bf348b538,
    0x59f111f1b605d019,
    0x923f82a4af194f9b,
    0xab1c5ed5da6d8118,
    0xd807aa98a3030242,
    0x12835b0145706fbe,
    0x243185be4ee4b28c,
    0x550c7dc3d5ffb4e2,
    0x72be5d74f27b896f,
    0x80deb1fe3b1696b1,
    0x9bdc06a725c71235,
    0xc19bf174cf692694,
    0xe49b69c19ef14ad2,
    0xefbe4786384f25e3,
    0x0fc19dc68b8cd5b5,
    0x240ca1cc77ac9c65,
    0x2de92c6f592b0275,
    0x4a7484aa6ea6e483,
    0x5cb0a9dcbd41fbd4,
    0x76f988da831153b5,
    0x983e5152ee66dfab,
    0xa831c66d2db43210,
    0xb00327c898fb213f,
    0xbf597fc7beef0ee4,
    0xc6e00bf33da88fc2,
    0xd5a79147930aa725,
    0x06ca6351e003826f,
    0x142929670a0e6e70,
    0x27b70a8546d22ffc,
    0x2e1b21385c26c926,
    0x4d2c6dfc5ac42aed,
    0x53380d139d95b3df,
    0x650a73548baf63de,
    0x766a0abb3c77b2a8,
    0x81c2c92e47edaee6,
    0x92722c851482353b,
    0xa2bfe8a14cf10364,
    0xa81a664bbc423001,
    0xc24b8b70d0f89791,
    0xc76c51a30654be30,
    0xd192e819d6ef5218,
    0xd69906245565a910,
    0xf40e35855771202a,
    0x106aa07032bbd1b8,
    0x19a4c116b8d2d0c8,
    0x1e376c085141ab53,
    0x2748774cdf8eeb99,
    0x34b0bcb5e19b48a8,
    0x391c0cb3c5c95a63,
    0x4ed8aa4ae3418acb,
    0x5b9cca4f7763e373,
    0x682e6ff3d6b2b8a3,
    0x748f82ee5defb2fc,
    0x78a5636f43172f60,
    0x84c87814a1f0ab72,
    0x8cc702081a6439ec,
    0x90befffa23631e28,
    0xa4506cebde82bde9,
    0xbef9a3f7b2c67915,
    0xc67178f2e372532b,
    0xca273eceea26619c,
    0xd186b8c721c0c207,
    0xeada7dd6cde0eb1e,
    0xf57d4f7fee6ed178,
    0x06f067aa72176fba,
    0x0a637dc5a2c898a6,
    0x113f9804bef90dae,
    0x1b710b35131c471b,
    0x28db77f523047d84,
    0x32caab7b40c72493,
    0x3c9ebe0a15c9bebc,
    0x431d67c49c100d4c,
    0x4cc5d4becb3e42b6,
    0x597f299cfc657e2a,
    0x5fcb6fab3ad6faec,
    0x6c44198c4a475817,
];

const SHA512_INITIAL: [u64; 8] = [
    0x6a09e667f3bcc908,
    0xbb67ae8584caa73b,
    0x3c6ef372fe94f82b,
    0xa54ff53a5f1d36f1,
    0x510e527fade682d1,
    0x9b05688c2b3e6c1f,
    0x1f83d9abfb41bd6b,
    0x5be0cd19137e2179,
];

struct Sha512 {
    state: [u64; 8],
    buffer: [u8; 128],
    buffer_len: usize,
    total_len: u128,
}

impl Sha512 {
    fn new() -> Self {
        Self {
            state: SHA512_INITIAL,
            buffer: [0u8; 128],
            buffer_len: 0,
            total_len: 0,
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_len += data.len() as u128;
        if self.buffer_len > 0 {
            let take = (128 - self.buffer_len).min(data.len());
            self.buffer[self.buffer_len..self.buffer_len + take].copy_from_slice(&data[..take]);
            self.buffer_len += take;
            data = &data[take..];
            if self.buffer_len == 128 {
                let block = self.buffer;
                self.compress(&block);
                self.buffer_len = 0;
            }
        }
        while data.len() >= 128 {
            let block: [u8; 128] = data[..128].try_into().expect("128-byte block");
            self.compress(&block);
            data = &data[128..];
        }
        if !data.is_empty() {
            self.buffer[..data.len()].copy_from_slice(data);
            self.buffer_len = data.len();
        }
    }

    fn finalize(mut self) -> [u8; 64] {
        let bit_len = self.total_len * 8;
        self.buffer[self.buffer_len] = 0x80;
        self.buffer_len += 1;
        if self.buffer_len > 112 {
            for byte in self.buffer[self.buffer_len..].iter_mut() {
                *byte = 0;
            }
            let block = self.buffer;
            self.compress(&block);
            self.buffer = [0u8; 128];
            self.buffer_len = 0;
        }
        for byte in self.buffer[self.buffer_len..112].iter_mut() {
            *byte = 0;
        }
        self.buffer[112..128].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buffer;
        self.compress(&block);
        let mut digest = [0u8; 64];
        for index in 0..8 {
            digest[index * 8..index * 8 + 8].copy_from_slice(&self.state[index].to_be_bytes());
        }
        digest
    }

    fn compress(&mut self, block: &[u8; 128]) {
        let mut schedule = [0u64; 80];
        for index in 0..16 {
            schedule[index] =
                u64::from_be_bytes(block[index * 8..index * 8 + 8].try_into().expect("word"));
        }
        for index in 16..80 {
            let s0 = schedule[index - 15].rotate_right(1)
                ^ schedule[index - 15].rotate_right(8)
                ^ (schedule[index - 15] >> 7);
            let s1 = schedule[index - 2].rotate_right(19)
                ^ schedule[index - 2].rotate_right(61)
                ^ (schedule[index - 2] >> 6);
            schedule[index] = schedule[index - 16]
                .wrapping_add(s0)
                .wrapping_add(schedule[index - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for index in 0..80 {
            let sum1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
            let choice = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(sum1)
                .wrapping_add(choice)
                .wrapping_add(SHA512_K[index])
                .wrapping_add(schedule[index]);
            let sum0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = sum0.wrapping_add(majority);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }
}

#[cfg(test)]
fn scalar_add_mod(left: &[u8; 32], right: &[u8; 32]) -> [u8; 32] {
    let mut result = [0u8; 32];
    let mut carry = 0u16;
    for index in 0..32 {
        let sum = left[index] as u16 + right[index] as u16 + carry;
        result[index] = sum as u8;
        carry = sum >> 8;
    }
    if scalar_ge(&result, &SCALAR_L) {
        scalar_sub(&mut result, &SCALAR_L);
    }
    result
}

#[cfg(test)]
fn scalar_mul_mod(left: &[u8; 32], right: &[u8; 32]) -> [u8; 32] {
    let mut result = [0u8; 32];
    for bit_index in (0..256).rev() {
        result = scalar_add_mod(&result, &result);
        if (right[bit_index / 8] >> (bit_index % 8)) & 1 == 1 {
            result = scalar_add_mod(&result, left);
        }
    }
    result
}

#[cfg(test)]
pub(crate) fn sign_for_test(seed: &[u8; 32], message: &[u8]) -> ([u8; 32], [u8; 64]) {
    let mut hasher = Sha512::new();
    hasher.update(seed);
    let digest = hasher.finalize();
    let mut scalar = [0u8; 32];
    scalar.copy_from_slice(&digest[..32]);
    scalar[0] &= 248;
    scalar[31] &= 127;
    scalar[31] |= 64;
    let prefix = &digest[32..64];
    let public = base_point().scalar_mul(&scalar).encode();
    let mut hasher = Sha512::new();
    hasher.update(prefix);
    hasher.update(message);
    let nonce = scalar_reduce(&hasher.finalize());
    let r = base_point().scalar_mul(&nonce).encode();
    let mut hasher = Sha512::new();
    hasher.update(&r);
    hasher.update(&public);
    hasher.update(message);
    let challenge = scalar_reduce(&hasher.finalize());
    let product = scalar_mul_mod(&challenge, &scalar);
    let s = scalar_add_mod(&nonce, &product);
    let mut signature = [0u8; 64];
    signature[..32].copy_from_slice(&r);
    signature[32..].copy_from_slice(&s);
    (public, signature)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex_bytes<const N: usize>(text: &str) -> [u8; N] {
        let bytes: Vec<u8> = (0..N)
            .map(|index| u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).unwrap())
            .collect();
        bytes.try_into().unwrap()
    }

    fn sha512_hex(data: &[u8]) -> String {
        let mut hasher = Sha512::new();
        hasher.update(data);
        hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    #[test]
    fn sha512_matches_standard_vectors() {
        assert_eq!(
            sha512_hex(b""),
            "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e"
        );
        assert_eq!(
            sha512_hex(b"abc"),
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        );
    }

    #[test]
    fn rfc8032_test_vectors_verify_and_tampering_fails() {
        let public_1: [u8; 32] =
            hex_bytes("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a");
        let signature_1: [u8; 64] = hex_bytes(
            "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b",
        );
        assert!(verify(&public_1, b"", &signature_1));
        assert!(!verify(&public_1, b"x", &signature_1));
        let mut tampered = signature_1;
        tampered[0] ^= 1;
        assert!(!verify(&public_1, b"", &tampered));
        let mut wrong_key = public_1;
        wrong_key[0] ^= 1;
        assert!(!verify(&wrong_key, b"", &signature_1));

        let public_2: [u8; 32] =
            hex_bytes("3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c");
        let signature_2: [u8; 64] = hex_bytes(
            "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00",
        );
        assert!(verify(&public_2, b"\x72", &signature_2));
        assert!(!verify(&public_2, b"\x73", &signature_2));
    }

    #[test]
    fn test_signer_reproduces_rfc8032_and_signs_arbitrary_messages() {
        let seed: [u8; 32] =
            hex_bytes("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60");
        let (public, signature) = sign_for_test(&seed, b"");
        assert_eq!(
            public,
            hex_bytes::<32>("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a")
        );
        assert_eq!(
            signature,
            hex_bytes::<64>("e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b")
        );
        let (public, signature) = sign_for_test(&seed, br#"{"product":"norlith-cleaner"}"#);
        assert!(verify(
            &public,
            br#"{"product":"norlith-cleaner"}"#,
            &signature
        ));
        assert!(!verify(
            &public,
            br#"{"product":"norlith-cleaner"} "#,
            &signature
        ));
    }
}
