//! One bounded layout per scheduler thread for repeated two-key Base64 lookups.
//! No VM terms, pointers into inputs, or string values survive a call.
//! A miss always goes back through the validating parser.
use std::cell::RefCell;
use std::ops::Range;

const MAX: usize = 1024;
const KEY: usize = 32;
thread_local! {
    static LAST: RefCell<Layout> = const { RefCell::new(Layout::EMPTY) };
}

struct Layout {
    first: [u8; KEY],
    second: [u8; KEY],
    sizes: (usize, usize),
    min: [u8; MAX],
    width: [u8; MAX],
    len: usize,
    target: Range<usize>,
}

impl Layout {
    #[inline]
    fn check(&self, input: &[u8], offset: usize) -> u8 {
        input
            .iter()
            .zip(&self.min[offset..])
            .zip(&self.width[offset..])
            .fold(0u8, |bad, ((&b, &lo), &span)| {
                bad.max(b.wrapping_sub(lo).saturating_sub(span))
            })
    }

    const EMPTY: Self = Self {
        first: [0; KEY],
        second: [0; KEY],
        sizes: (0, 0),
        min: [0; MAX],
        width: [0; MAX],
        len: 0,
        target: 0..0,
    };
}

// Width zero compares structural bytes and keys exactly. Other bytes must
// stay within their original safe ASCII interval. Only strict Base64 decoding
// can accept the target slice, which has width 255. Fold for vectorization.
pub fn lookup<'a>(
    env: rustler::Env<'a>,
    input: &[u8],
    first: &[u8],
    second: &[u8],
) -> Option<rustler::Term<'a>> {
    LAST.with(|last| {
        let layout = last.borrow();
        if layout.len == 0
            || input.len() > MAX
            || layout.sizes != (first.len(), second.len())
            || !matches_key(&layout.first, first)
            || !matches_key(&layout.second, second)
        {
            return None;
        }
        let start = layout.target.start;
        let suffix = layout.len - layout.target.end;
        let end = input.len().checked_sub(suffix)?;
        let value = input.get(start..end)?;

        // Anchor literals on either side of the token to the corresponding
        // ends of the new input. The Base64 decoder validates the interior.
        // Round toward the token so both checks vectorize without a tail.
        let bad = if layout.target.len() >= 64 && value.len() >= 64 {
            let head = start.next_multiple_of(64);
            let tail = suffix.next_multiple_of(64);
            #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
            // Full quartets in this range decode to 67..=510 bytes.
            if (92..=680).contains(&value.len()) {
                let len = base64_simd::STANDARD.decoded_length(value).ok()?;
                // SAFETY: the fused decoder fills the whole output on success.
                return unsafe {
                    crate::output::write(env, len, |out| {
                        decode_checked(value, out, &layout, input, head, tail)
                    })
                };
            }
            layout.check(&input[..head], 0)
                | layout.check(&input[input.len() - tail..], layout.len - tail)
        } else if layout.len == input.len() {
            layout.check(input, 0)
        } else {
            return None;
        };
        if bad != 0 {
            return None;
        }
        crate::output::decode(env, value)
    })
}

// Spans include the opening and closing quotes, in document order.
pub fn remember(input: &[u8], first: &[u8], second: &[u8], spans: &[(usize, usize, bool)]) {
    if input.len() > MAX || first.len() > KEY || second.len() > KEY {
        return;
    }
    LAST.with(|last| {
        let mut layout = last.borrow_mut();
        // Invalidate before changing any checks, including on early return.
        layout.len = 0;
        layout.width[..input.len()].fill(0);
        let mut pos = 0;
        for &(start, end, selected) in spans {
            let range = start + 1..end - 1;
            layout.min[pos..range.start].copy_from_slice(&input[pos..range.start]);
            pos = range.end;
            if selected {
                layout.width[range.clone()].fill(255);
                layout.target = range;
            } else {
                // Exclude controls, quotes, backslashes and non-ASCII bytes.
                for i in range {
                    (layout.min[i], layout.width[i]) = match input[i] {
                        32..=33 => (32, 1),
                        35..=91 => (35, 56),
                        93..=127 => (93, 34),
                        _ => return,
                    };
                }
            }
        }
        layout.min[pos..input.len()].copy_from_slice(&input[pos..]);
        layout.sizes = (first.len(), second.len());
        layout.first[..first.len()].copy_from_slice(first);
        layout.second[..second.len()].copy_from_slice(second);
        layout.len = input.len();
    })
}

#[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
#[inline(always)]
fn decode_checked(
    input: &[u8],
    out: &mut [std::mem::MaybeUninit<u8>],
    layout: &Layout,
    data: &[u8],
    head: usize,
    tail: usize,
) -> Option<()> {
    use base64_simd::{AsOut, STANDARD};
    use core::arch::aarch64::*;
    const LUT: [u8; 128] = {
        let mut table = [255; 128];
        let abc = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut i = 0;
        while i < 64 {
            table[abc[i] as usize] = i as u8;
            i += 1;
        }
        table
    };
    // Leave the last quartet (including padding and unused bits) to the
    // standard decoder. Process the rest in 64-byte windows. The final
    // window can overlap the previous one, always at a quartet boundary.
    let (a, b) = input.split_at(input.len().checked_sub(4)?);
    if a.len() < 64 || a.len() % 4 != 0 {
        return None;
    }
    let (c, d) = out.split_at_mut(a.len() / 4 * 3);
    // SAFETY: the lookup tables cover bytes 64..128 and 43..59.
    // Every load/store below is bounded by an exact-size slice.
    unsafe {
        let letters = vld1q_u8_x4(LUT.as_ptr().add(64));
        let digits = vld1q_u8(LUT.as_ptr().add(43));
        let map = |x: uint8x16_t| {
            let v = vqtbx4q_u8(vdupq_n_u8(255), letters, vsubq_u8(x, vdupq_n_u8(64)));
            vqtbx1q_u8(v, digits, vsubq_u8(x, vdupq_n_u8(43)))
        };
        let mut bad = vdupq_n_u8(0);
        let mut i = 0;
        loop {
            let src = &a[i..i + 64];
            let offset = i / 4 * 3;
            let dst = &mut c[offset..offset + 48];
            let g = vld4q_u8(src.as_ptr());
            let (r, s, t, u) = (map(g.0), map(g.1), map(g.2), map(g.3));
            bad = vorrq_u8(bad, vorrq_u8(vorrq_u8(r, s), vorrq_u8(t, u)));
            let x = vsriq_n_u8::<6>(vshlq_n_u8::<2>(r), vshlq_n_u8::<2>(s));
            let y = vsriq_n_u8::<4>(vshlq_n_u8::<4>(s), vshlq_n_u8::<2>(t));
            let z = vorrq_u8(vshlq_n_u8::<6>(t), u);
            vst3q_u8(dst.as_mut_ptr().cast(), uint8x16x3_t(x, y, z));
            if i + 64 == a.len() {
                break;
            }
            i = (i + 64).min(a.len() - 64);
        }
        // Invalid Base64 lanes are 255. OR structural mismatches into
        // the same accumulator, then perform a single horizontal reduction.
        for (src, offset) in [
            (&data[..head], 0),
            (&data[data.len() - tail..], layout.len - tail),
        ] {
            for (k, section) in src.chunks_exact(64).enumerate() {
                for i in 0..4 {
                    let chunk = &section[i * 16..i * 16 + 16];
                    let pos = offset + k * 64 + i * 16;
                    let x = vld1q_u8(chunk.as_ptr());
                    let lo = vld1q_u8(layout.min[pos..pos + 16].as_ptr());
                    let span = vld1q_u8(layout.width[pos..pos + 16].as_ptr());
                    bad = vorrq_u8(bad, vcgtq_u8(vsubq_u8(x, lo), span));
                }
            }
        }
        if vmaxvq_u8(bad) > 63 {
            return None;
        }
    }
    let remaining = d.len();
    (STANDARD.decode(b, d.as_out()).ok()?.len() == remaining).then_some(())
}

// Two overlapping word comparisons cover every byte of short keys.
// The caller has already checked the lengths.
#[inline]
fn matches_key(expected: &[u8; KEY], key: &[u8]) -> bool {
    let n = key.len();
    if (4..=8).contains(&n) {
        (expected[..4] == key[..4]) & (expected[n - 4..n] == key[n - 4..])
    } else {
        &expected[..n] == key
    }
}
