// SPDX-License-Identifier: LGPL-3.0-only
// SPDX-FileCopyrightText: rany <rany@riseup.net> and the edge-tts contributors
//
// This file alone is not under the project's MIT licence. It is a Rust
// translation (December 2026) of `src/edge_tts/drm.py` from edge-tts 7.4.3,
// https://github.com/rany2/edge-tts, and stays under that file's licence, the
// GNU Lesser General Public License v3. The licence texts are in
// `public/licenses/`, which also ships inside the app. Keep unrelated code out.

//! Sec-MS-GEC v2, the challenge token Microsoft's Edge read-aloud endpoint has
//! required since October 2026. Microsoft rejects the old v1 token (a plain
//! SHA-256 hex digest) with HTTP 403.
//!
//! A v2 token is `<16 uppercase hex>-<64 uppercase hex>`: a CS64 checksum and
//! an adjusted SHA-256 over the same `Windows ticks + TRUSTED_CLIENT_TOKEN`
//! input as v1. This follows rany2/edge-tts's reference implementation
//! (`drm.py`, edge-tts PR #492, v7.3.0).

use crate::edge_tts::TRUSTED_CLIENT_TOKEN;

const U32_MASK: u64 = 0xFFFF_FFFF;
/// How long one token stays the same.
pub(crate) const WINDOW_SECONDS: u64 = 300;
const WIN_EPOCH_SECONDS: u64 = 11_644_473_600;

const SHA256_INITIAL: [u32; 8] = [
    0x6A09E667, 0xBB67AE85, 0x3C6EF372, 0xA54FF53A, 0x510E527F, 0x9B05688C, 0x1F83D9AB, 0x5BE0CD19,
];
const SHA256_STATE: [u32; 8] = [
    0xFD9FBEA2, 0x91243CE7, 0xBE499094, 0xCD2E1E0A, 0x6C006F49, 0x04BD35AB, 0xFEB0A7E4, 0x03EFFBD2,
];
const SHA256_SCHEDULE: [u32; 14] = [
    0xEB24BF9E, 0x1558691F, 0xA0C09EE2, 0x0CFA32BA, 0xA622EE8C, 0xD1DD9491, 0xC0DD25A0, 0xF9E70AB6,
    0xF0C31573, 0x7058CE4E, 0x7188E606, 0x00E5AB33, 0xD258B060, 0x72766564,
];
const SHA256_ROUND_CONSTANTS: [u32; 64] = [
    0x428A2F98, 0x71374491, 0xB5C0FBCF, 0xE9B5DBA5, 0x3956C25B, 0x59F111F1, 0x923F82A4, 0xAB1C5ED5,
    0xD807AA98, 0x12835B01, 0x243185BE, 0x550C7DC3, 0x72BE5D74, 0x80DEB1FE, 0x9BDC06A7, 0xC19BF174,
    0xE49B69C1, 0xEFBE4786, 0x0FC19DC6, 0x240CA1CC, 0x2DE92C6F, 0x4A7484AA, 0x5CB0A9DC, 0x76F988DA,
    0x983E5152, 0xA831C66D, 0xB00327C8, 0xBF597FC7, 0xC6E00BF3, 0xD5A79147, 0x06CA6351, 0x14292967,
    0x27B70A85, 0x2E1B2138, 0x4D2C6DFC, 0x53380D13, 0x650A7354, 0x766A0ABB, 0x81C2C92E, 0x92722C85,
    0xA2BFE8A1, 0xA81A664B, 0xC24B8B70, 0xC76C51A3, 0xD192E819, 0xD6990624, 0xF40E3585, 0x106AA070,
    0x19A4C116, 0x1E376C08, 0x2748774C, 0x34B0BCB5, 0x391C0CB3, 0x4ED8AA4A, 0x5B9CCA4F, 0x682E6FF3,
    0x748F82EE, 0x78A5636F, 0x84C87814, 0x8CC70208, 0x90BEFFFA, 0xA4506CEB, 0xBEF9A3F7, 0xC67178F2,
];
const SHA256_BLOCK_CONSTANTS: [u32; 64] = [
    0x428A2F98, 0x71374491, 0xB5C0FBCF, 0xE9B5DBA5, 0x3956C25B, 0x59F111F1, 0x923F82A4, 0xAB1C5ED5,
    0xD807AA98, 0x12835B01, 0x243185BE, 0x550C7DC3, 0x72BE5D74, 0x80DEB1FE, 0xC9DC06A7, 0xC19BF174,
    0xE49B69C1, 0xEFBE4786, 0x0FC19DC6, 0x240CA1CC, 0x2DE92C6F, 0x4A7484AA, 0x5CB0A9DC, 0x76F988DA,
    0x983E5152, 0xA831C66D, 0xB00327C8, 0xBF597FC7, 0xC6E00BF3, 0xD5A79147, 0x06CA6351, 0x14292967,
    0x27B70A85, 0x2E1B2138, 0x4D2C6DFC, 0x53380D13, 0x650A7354, 0x766A0ABB, 0x81C2C92E, 0x92722C85,
    0xA2BFE8A1, 0xA81A664B, 0xC24B8B70, 0xC76C51A3, 0xD192E819, 0xD6990624, 0xF40E3585, 0x106AA070,
    0x19A4C116, 0x1E376C08, 0x2748774C, 0x34B0BCB5, 0x391C0CB3, 0x4ED8AA4A, 0x5B9CCA4F, 0x682E6FF3,
    0x748F82EE, 0x78A5636F, 0x84C87814, 0x8CC70208, 0x90BEFFFA, 0xA4506CEB, 0xBEF9A3F7, 0xC67178F2,
];
const CS64_COEFFICIENTS: [(u32, u32); 14] = [
    (0xE82E91B1, 0xB32700D0),
    (0x44DE24C6, 0x88DFF51D),
    (0x3BEB65BC, 0x29514038),
    (0xC89C5933, 0xB328CBDF),
    (0x8D1EC211, 0xD405B4D5),
    (0x314EF5D5, 0x26E55F3C),
    (0xE92491B1, 0x607801C6),
    (0xF0A5B9D5, 0x82B2C1FB),
    (0x06064CF3, 0xFA51A3DA),
    (0xDA79FA60, 0x207CC464),
    (0xBED20560, 0x3C3C74F3),
    (0x89F9C9F8, 0xD2D14B61),
    (0x35FA38C6, 0xBB04A2C1),
    (0xCB49E3C6, 0xC5626167),
];
const SHA256_ADJUSTMENT: u32 = 0xC9DC06A7;
const SHA256_SIGMA0_ADJUSTMENT: u32 = 0x059C0B80;
const SHA256_SIGMA1_ADJUSTMENT: u32 = 0x000B92C0;
const CS64_FACTOR: u32 = 0x82893933;
const CS64_ADJUSTMENT0: u32 = 0xF2F90B1A;
const CS64_ADJUSTMENT1: u32 = 0x0B1A0000;

fn rol16(value: u32) -> u32 {
    value.rotate_left(16)
}

/// Split little-endian data into 32-bit words, zero-padded to an even count.
fn words_le4_even(data: &[u8]) -> Vec<u32> {
    let mut padded = data.to_vec();
    padded.resize(padded.len().div_ceil(4) * 4, 0);
    let mut words: Vec<u32> = padded
        .chunks_exact(4)
        .map(|chunk| u32::from_le_bytes(chunk.try_into().unwrap()))
        .collect();
    if words.len() % 2 != 0 {
        words.push(0);
    }
    words
}

/// SHA-256's small sigma zero with the extra rotation terms used by v2.
fn sigma0(value: u64) -> u64 {
    ((value >> 7) ^ (value << 25) ^ (value >> 18) ^ (value << 14) ^ (value >> 3)) & U32_MASK
}

/// SHA-256's small sigma one with the extra rotation terms used by v2.
fn sigma1(value: u64) -> u64 {
    ((value >> 17) ^ (value << 15) ^ (value >> 19) ^ (value << 13) ^ (value >> 10)) & U32_MASK
}

/// The SHA-256 round function, starting at `first_round`. Starting at 14
/// is how the token's data-derived initial state is produced.
fn sha256_rounds(state: &[u32; 8], words: &[u64], first_round: usize) -> [u32; 8] {
    let constants: &[u32; 64] = if first_round == 14 {
        &SHA256_BLOCK_CONSTANTS
    } else {
        &SHA256_ROUND_CONSTANTS
    };

    let mut v = *state;
    for index in first_round..64 {
        let a = u64::from(v[0]);
        let b = u64::from(v[1]);
        let c = u64::from(v[2]);
        let d = u64::from(v[3]);
        let e = u64::from(v[4]);
        let f = u64::from(v[5]);
        let g = u64::from(v[6]);
        let h = u64::from(v[7]);

        // Multiplying by 2^32 + 1 repeats the word, so a right shift of
        // that product has the rotate on its low 32 bits. v2 keeps the
        // high bits too; they are only masked after the round's additions.
        let rot_e = e.wrapping_mul(0x1_0000_0001);
        let rot_a = a.wrapping_mul(0x1_0000_0001);
        let t1 = h
            + ((rot_e >> 6) ^ (rot_e >> 11) ^ (rot_e >> 25))
            + (g ^ (e & (f ^ g)))
            + u64::from(constants[index])
            + words[index];
        let t2 = ((rot_a >> 2) ^ (rot_a >> 13) ^ (rot_a >> 22)) + ((a & b) | (c & (a | b)));

        v[0] = ((t1 + t2) & U32_MASK) as u32;
        v[1] = a as u32;
        v[2] = b as u32;
        v[3] = c as u32;
        v[4] = ((d + t1) & U32_MASK) as u32;
        v[5] = e as u32;
        v[6] = f as u32;
        v[7] = g as u32;
    }
    v
}

fn expand_sha256_schedule(words: &mut Vec<u64>, first_word: usize) {
    for index in first_word..64 {
        let x = words[index - 2];
        let y = words[index - 15];
        let sig1 = (x >> 17) ^ (x << 15) ^ (x >> 19) ^ (x << 13) ^ (x >> 10);
        let sig0 = (y >> 7) ^ (y << 25) ^ (y >> 18) ^ (y << 14) ^ (y >> 3);
        words.push((sig1 + words[index - 7] + sig0 + words[index - 16]) & U32_MASK);
    }
}

/// Derive the initial state from the first seven bytes of the input, which
/// v2 treats as a salt. It resumes the first block at round 14.
fn sha256_init(salt: [u8; 7]) -> [u32; 8] {
    let mut words: Vec<u64> = vec![0; 14];
    words.push(u64::from(u32::from_be_bytes([
        0, salt[0], salt[1], salt[2],
    ])));
    words.push(u64::from(u32::from_be_bytes([
        salt[3], salt[4], salt[5], salt[6],
    ])));

    for index in 16..30 {
        let mut value = u64::from(SHA256_SCHEDULE[index - 16]);
        if index - 2 >= 14 {
            value += if index == 16 {
                sigma1(words[index - 2]) ^ u64::from(SHA256_SIGMA1_ADJUSTMENT)
            } else {
                sigma1(words[index - 2])
            };
        }
        if index - 7 >= 14 {
            value += words[index - 7];
        }
        if index - 15 >= 14 {
            value += if index == 29 {
                sigma0(words[index - 15]) ^ u64::from(SHA256_SIGMA0_ADJUSTMENT)
            } else {
                sigma0(words[index - 15])
            };
        }
        words.push(value & U32_MASK);
    }

    words.push(
        (sigma1(words[28])
            + words[23]
            + sigma0(words[15])
            + words[14]
            + u64::from(SHA256_ADJUSTMENT)
            - u64::from(SHA256_ROUND_CONSTANTS[14]))
            & U32_MASK,
    );
    expand_sha256_schedule(&mut words, 31);

    let working = sha256_rounds(&SHA256_STATE, &words, 14);
    let mut out = [0u32; 8];
    for (index, item) in out.iter_mut().enumerate() {
        *item = ((u64::from(SHA256_INITIAL[index]) + u64::from(working[index])) & U32_MASK) as u32;
    }
    out
}

/// The adjusted SHA-256 digest used by v2.
fn sha256_digest(data: &[u8]) -> [u8; 32] {
    assert!(
        data.len() >= 7,
        "token salt must contain at least seven bytes"
    );
    let length = 57 + data.len();
    let mut padded = data[7..].to_vec();
    padded.push(0x80);
    padded.extend(std::iter::repeat(0u8).take((55i64 - length as i64).rem_euclid(64) as usize));
    padded.extend_from_slice(&(length as u64 * 8).to_be_bytes());

    let salt: [u8; 7] = data[..7].try_into().unwrap();
    let mut state = sha256_init(salt);
    for offset in (0..padded.len()).step_by(64) {
        let mut words: Vec<u64> = padded[offset..offset + 64]
            .chunks_exact(4)
            .map(|chunk| u64::from(u32::from_be_bytes(chunk.try_into().unwrap())))
            .collect();
        expand_sha256_schedule(&mut words, 16);
        let working = sha256_rounds(&state, &words, 0);
        for (index, item) in state.iter_mut().enumerate() {
            *item = ((u64::from(*item) + u64::from(working[index])) & U32_MASK) as u32;
        }
    }

    let mut out = [0u8; 32];
    for (index, word) in state.iter().enumerate() {
        out[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// The companion CS64 checksum, keyed by the first two little-endian words
/// of the SHA-256 digest.
fn cs64_digest(data: &[u8], digest: &[u8; 32]) -> (u32, u32) {
    let key_a = u64::from(u32::from_le_bytes(digest[0..4].try_into().unwrap()) | 1);
    let key_b = u64::from(u32::from_le_bytes(digest[4..8].try_into().unwrap()) | 1);
    let factors = [
        (key_a * u64::from(CS64_FACTOR)) & U32_MASK,
        (key_b * u64::from(CS64_FACTOR)) & U32_MASK,
    ];

    let mut terms: Vec<u64> = CS64_COEFFICIENTS
        .iter()
        .enumerate()
        .map(|(index, (coefficient, _))| (u64::from(*coefficient) * factors[index % 2]) & U32_MASK)
        .collect();
    let mut offsets: Vec<u64> = CS64_COEFFICIENTS
        .iter()
        .map(|(_, offset)| u64::from(*offset))
        .collect();

    let mut seeded = Vec::with_capacity(data.len() + 1);
    seeded.push(0);
    seeded.extend_from_slice(data);
    for (index, word) in words_le4_even(&seeded).into_iter().enumerate() {
        let word = u64::from(word);
        let mut term = word * if index % 2 == 0 { key_a } else { key_b };
        let mut offset = u64::from(rol16(word as u32))
            * if index % 2 == 0 {
                0xEF05_69FB
            } else {
                0xC317_13DB
            };
        if index == 0 {
            // Only the low 32 bits count, and the two products together can
            // exceed 64.
            term = term.wrapping_add(u64::from(CS64_ADJUSTMENT0) * factors[0]);
            offset += u64::from(CS64_ADJUSTMENT1);
        }
        terms.push(term & U32_MASK);
        offsets.push(offset & U32_MASK);
    }

    let (mut swap_acc, mut swap_last, mut state, mut acc) = (0u64, 0u64, 0u64, 0u64);
    for index in (0..terms.len()).step_by(2) {
        let x = terms[index];
        let y = terms[index + 1];

        let t = u64::from(rol16(((offsets[index] + x) & U32_MASK) as u32));
        let q = (t * 0x76F5_0F34) & U32_MASK;
        swap_acc += (u64::from(rol16(q as u32)) * 0xC3EF_EA97 + q) & U32_MASK;

        let t = u64::from(rol16(((offsets[index + 1] + y) & U32_MASK) as u32));
        let q = (t * 0x1881_CE3C) & U32_MASK;
        swap_last = (u64::from(rol16(q as u32)) * 0x35BD_1EC9 + q) & U32_MASK;
        swap_acc = (swap_acc + swap_last) & U32_MASK;

        state = (state * key_a + x) & U32_MASK;
        state = (u64::from(rol16(state as u32)) * 0xCF98_B111) & U32_MASK;
        state = (u64::from(rol16(state as u32)) * 0x8708_5B9F) & U32_MASK;
        state = (u64::from(rol16(state as u32)) * 0x12CE_B96D) & U32_MASK;
        state = (u64::from(rol16(state as u32)) * 0x257E_1D83) & U32_MASK;
        acc += state;

        let mut t = (state * key_b + y) & U32_MASK;
        t = (u64::from(rol16(t as u32)) * 0xA274_16F5) & U32_MASK;
        t = (u64::from(rol16(t as u32)) * 0xD383_96FF) & U32_MASK;
        let t = u64::from(rol16(
            ((u64::from(rol16(t as u32)) * 0x7C93_2B89) & U32_MASK) as u32,
        ));
        state = (t * 0xBFA4_9F69) & U32_MASK;
        acc = (acc + state) & U32_MASK;
    }

    ((swap_last ^ state) as u32, (swap_acc ^ acc) as u32)
}

/// The v2 token for a Unix timestamp, snapped to its five-minute window.
pub(crate) fn token_at(unix_seconds: u64) -> String {
    let seconds = unix_seconds + WIN_EPOCH_SECONDS;
    let ticks = (seconds - seconds % WINDOW_SECONDS) * 10_000_000;
    let input = format!("{ticks}{TRUSTED_CLIENT_TOKEN}");

    let digest = sha256_digest(input.as_bytes());
    let (cs64_low, cs64_high) = cs64_digest(input.as_bytes(), &digest);

    // CS64 is two little-endian words; the reference hex-encodes those
    // bytes, so print each word with its byte order reversed.
    let cs64 = format!(
        "{:08X}{:08X}",
        cs64_low.swap_bytes(),
        cs64_high.swap_bytes()
    );
    let sha256: String = digest.iter().map(|byte| format!("{byte:02X}")).collect();
    format!("{cs64}-{sha256}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_v2_token_matches_the_edge_tts_reference() {
        // Generated with edge-tts 7.4.3: DRM.generate_sec_ms_gec_v2(timestamp).
        let cases = [
            (
                0,
                "52BC7A17B50DFEC9-28C4394775C8751CD2F6859C030C06DB1489ACAB3B3A7651831FC26895177ED6",
            ),
            (
                1_000_000_000,
                "5E9153719FADA922-14D2A75113EC5862E17303287DCDB197E3A671DF9FCC53C100D6B27928384B98",
            ),
            (
                1_735_689_600,
                "54404AFE67C9B44A-E72E51D8B4F5F75E9A96B7E20D7877227455BC310433BD30C817CD54A1D9313E",
            ),
            (
                1_791_888_000,
                "492D7694A183A45E-56E821F95D4579C5B7C7E33DC7303FF379EC36D510213555BBBB9EB17EF15876",
            ),
            (
                1_792_962_470,
                "14A607087C9A9017-27080AB8A419FB3268E4DEFFF331EDE762553C88F1047CDB236AA79F93A6708D",
            ),
            (
                4_102_444_800,
                "DD230DB44FEE2FD7-DA0D4FA797866E36C992FABB81DD2F9DB37EB74D675D63228277003DCD3F9F8C",
            ),
        ];
        for (timestamp, expected) in cases {
            assert_eq!(token_at(timestamp), expected, "{timestamp}");
        }
    }

    #[test]
    fn the_v2_token_is_snapped_to_a_five_minute_window() {
        let first = token_at(1_791_888_000);
        assert_eq!(first, token_at(1_791_888_299));
        assert_ne!(first, token_at(1_791_888_300));
    }

    /// One of the windows where the first CS64 term needs more than 64 bits,
    /// which used to panic in builds with overflow checks.
    #[test]
    fn the_first_term_may_overflow_64_bits() {
        assert_eq!(
            token_at(1_798_504_418),
            "B5831F7A71E40597-A81133BBF9BAFF9FC7F4FDAB670D602F5480B3E759D52EAEC9FE5E44DA31EA3E"
        );
    }
}
