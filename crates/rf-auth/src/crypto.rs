//! Low-level hashing helpers mirroring PHP's `hash()`, `hash_hmac()`, `md5()` and
//! `hash_equals()`, plus `sodium_crypto_generichash()` (keyed BLAKE2b).

use hmac::{Hmac, Mac};

/// Algorithms supported by [`hash_hmac`] (the subset of PHP's `hash_hmac_algos()` WordPress uses).
pub const HMAC_ALGOS: [&str; 6] = ["md5", "sha1", "sha224", "sha256", "sha384", "sha512"];

macro_rules! hmac_bytes {
    ($ty:ty, $key:expr, $data:expr) => {{
        let mut m = <Hmac<$ty> as Mac>::new_from_slice($key).expect("HMAC accepts any key length");
        m.update($data);
        m.finalize().into_bytes().to_vec()
    }};
}

/// PHP `hash_hmac( $algo, $data, $key, true )` (raw bytes). `None` for unsupported algorithms.
pub fn hash_hmac_raw(algo: &str, data: &[u8], key: &[u8]) -> Option<Vec<u8>> {
    Some(match algo {
        "md5" => hmac_bytes!(md5::Md5, key, data),
        "sha1" => hmac_bytes!(sha1::Sha1, key, data),
        "sha224" => hmac_bytes!(sha2::Sha224, key, data),
        "sha256" => hmac_bytes!(sha2::Sha256, key, data),
        "sha384" => hmac_bytes!(sha2::Sha384, key, data),
        "sha512" => hmac_bytes!(sha2::Sha512, key, data),
        _ => return None,
    })
}

/// PHP `hash_hmac( $algo, $data, $key )` (lowercase hex). `None` for unsupported algorithms.
pub fn hash_hmac(algo: &str, data: &str, key: &str) -> Option<String> {
    hash_hmac_raw(algo, data.as_bytes(), key.as_bytes()).map(hex::encode)
}

/// PHP `hash_hmac( 'md5', ... )`.
pub fn hmac_md5(data: &str, key: &str) -> String {
    hex::encode(hmac_bytes!(md5::Md5, key.as_bytes(), data.as_bytes()))
}

/// PHP `hash_hmac( 'sha256', ... )`.
pub fn hmac_sha256(data: &str, key: &str) -> String {
    hex::encode(hmac_bytes!(sha2::Sha256, key.as_bytes(), data.as_bytes()))
}

/// PHP `hash( 'sha256', $data )`.
pub fn sha256_hex(data: &str) -> String {
    use sha2::Digest;
    hex::encode(sha2::Sha256::digest(data.as_bytes()))
}

/// PHP `md5( $data )`.
pub fn md5_hex(data: &[u8]) -> String {
    use md5::Digest;
    hex::encode(md5::Md5::digest(data))
}

/// PHP `md5( $data, true )`.
pub fn md5_raw(data: &[u8]) -> [u8; 16] {
    use md5::Digest;
    md5::Md5::digest(data).into()
}

/// PHP `hash_equals()` — timing-safe string comparison.
pub fn hash_equals(known: &str, user: &str) -> bool {
    let (a, b) = (known.as_bytes(), user.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

/// PHP `base64_decode( $data )` (non-strict): characters outside the base64 alphabet
/// (including `=`) are skipped and incomplete trailing bits are dropped.
pub fn php_base64_decode(data: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut bits = 0;
    for b in data.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xff) as u8);
        }
    }
    out
}

/// PHP `sodium_crypto_generichash( $message, $key, $length )` — keyed BLAKE2b.
/// `length` must be 16..=64 (sodium's limits); `key` at most 64 bytes.
pub fn sodium_crypto_generichash(message: &[u8], key: &[u8], length: usize) -> Option<Vec<u8>> {
    if !(16..=64).contains(&length) || key.len() > 64 {
        return None;
    }
    Some(blake2b_ref(message, key, length))
}

const BLAKE2B_IV: [u64; 8] = [
    0x6a09e667f3bcc908,
    0xbb67ae8584caa73b,
    0x3c6ef372fe94f82b,
    0xa54ff53a5f1d36f1,
    0x510e527fade682d1,
    0x9b05688c2b3e6c1f,
    0x1f83d9abfb41bd6b,
    0x5be0cd19137e2179,
];

const SIGMA: [[usize; 16]; 12] = [
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
    [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
    [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
    [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
    [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
    [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
    [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
    [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
    [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
];

fn compress(h: &mut [u64; 8], block: &[u8; 128], t: u128, last: bool) {
    let mut m = [0u64; 16];
    for (i, w) in m.iter_mut().enumerate() {
        *w = u64::from_le_bytes(block[i * 8..i * 8 + 8].try_into().unwrap_or([0; 8]));
    }
    let mut v = [0u64; 16];
    v[..8].copy_from_slice(h);
    v[8..].copy_from_slice(&BLAKE2B_IV);
    v[12] ^= t as u64;
    v[13] ^= (t >> 64) as u64;
    if last {
        v[14] = !v[14];
    }
    #[inline(always)]
    fn g(v: &mut [u64; 16], a: usize, b: usize, c: usize, d: usize, x: u64, y: u64) {
        v[a] = v[a].wrapping_add(v[b]).wrapping_add(x);
        v[d] = (v[d] ^ v[a]).rotate_right(32);
        v[c] = v[c].wrapping_add(v[d]);
        v[b] = (v[b] ^ v[c]).rotate_right(24);
        v[a] = v[a].wrapping_add(v[b]).wrapping_add(y);
        v[d] = (v[d] ^ v[a]).rotate_right(16);
        v[c] = v[c].wrapping_add(v[d]);
        v[b] = (v[b] ^ v[c]).rotate_right(63);
    }
    for s in SIGMA.iter() {
        g(&mut v, 0, 4, 8, 12, m[s[0]], m[s[1]]);
        g(&mut v, 1, 5, 9, 13, m[s[2]], m[s[3]]);
        g(&mut v, 2, 6, 10, 14, m[s[4]], m[s[5]]);
        g(&mut v, 3, 7, 11, 15, m[s[6]], m[s[7]]);
        g(&mut v, 0, 5, 10, 15, m[s[8]], m[s[9]]);
        g(&mut v, 1, 6, 11, 12, m[s[10]], m[s[11]]);
        g(&mut v, 2, 7, 8, 13, m[s[12]], m[s[13]]);
        g(&mut v, 3, 4, 9, 14, m[s[14]], m[s[15]]);
    }
    for i in 0..8 {
        h[i] ^= v[i] ^ v[i + 8];
    }
}

/// Reference BLAKE2b (RFC 7693) with key and output length `outlen` (1..=64).
fn blake2b_ref(message: &[u8], key: &[u8], outlen: usize) -> Vec<u8> {
    let mut h = BLAKE2B_IV;
    h[0] ^= 0x0101_0000 ^ ((key.len() as u64) << 8) ^ outlen as u64;
    let mut data: Vec<u8> = Vec::with_capacity(message.len() + 128);
    if !key.is_empty() {
        let mut kb = [0u8; 128];
        kb[..key.len()].copy_from_slice(key);
        data.extend_from_slice(&kb);
    }
    data.extend_from_slice(message);
    let mut t: u128 = 0;
    if data.is_empty() {
        compress(&mut h, &[0u8; 128], 0, true);
    } else {
        let n = data.len();
        let mut off = 0;
        while off < n {
            let remaining = n - off;
            let take = remaining.min(128);
            let mut block = [0u8; 128];
            block[..take].copy_from_slice(&data[off..off + take]);
            t += take as u128;
            off += take;
            compress(&mut h, &block, t, off >= n);
        }
    }
    let mut out = Vec::with_capacity(64);
    for w in h {
        out.extend_from_slice(&w.to_le_bytes());
    }
    out.truncate(outlen);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blake2b_matches_crate() {
        use blake2::digest::{Update, VariableOutput};
        for len in [16usize, 30, 32, 64] {
            for msg in [
                &b""[..],
                b"abc",
                &[7u8; 300][..],
                &[1u8; 128][..],
                &[2u8; 256][..],
            ] {
                let mut h = blake2::Blake2bVar::new(len).unwrap();
                h.update(msg);
                let mut out = vec![0u8; len];
                h.finalize_variable(&mut out).unwrap();
                assert_eq!(blake2b_ref(msg, b"", len), out);
            }
        }
    }

    #[test]
    fn keyed_blake2b_matches_crate_mac() {
        use blake2::digest::{Mac as _, consts::U30};
        let mut m = <blake2::Blake2bMac<U30> as hmac::digest::KeyInit>::new_from_slice(
            b"wp_fast_hash_6.8+",
        )
        .unwrap();
        hmac::digest::Update::update(&mut m, b"hello");
        let out = m.finalize().into_bytes().to_vec();
        assert_eq!(blake2b_ref(b"hello", b"wp_fast_hash_6.8+", 30), out);
    }

    #[test]
    fn hmac_and_equals() {
        assert_eq!(
            hmac_md5("hello", "k"),
            hash_hmac("md5", "hello", "k").unwrap()
        );
        assert!(hash_equals("abc", "abc"));
        assert!(!hash_equals("abc", "abd"));
        assert!(!hash_equals("abc", "ab"));
        assert_eq!(md5_hex(b"secret"), "5ebe2294ecd0e0f08eab7690d2a6ee69");
    }

    #[test]
    fn lenient_base64_like_php() {
        // wp-php: base64_decode( "QUJDR" ), ( "QUJ DRA==" ), ( "QUJDRA" ), ( "QU*JDRA=x" )
        assert_eq!(php_base64_decode("QUJDR"), b"ABC");
        assert_eq!(php_base64_decode("QUJ DRA=="), b"ABCD");
        assert_eq!(php_base64_decode("QUJDRA"), b"ABCD");
        assert_eq!(php_base64_decode("QU*JDRA=x"), b"ABCD\x0c");
    }
}
