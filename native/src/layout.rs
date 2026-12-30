//! Bounded layouts per scheduler thread for repeated two-key Base64 lookups.
//! No VM terms, pointers into inputs, or string values survive a call.
//! A miss always goes back through the validating parser.
use std::cell::RefCell;
use std::ops::Range;

const MAX: usize = 1024;
const KEY: usize = 32;
// Adjacent lengths (e.g. growing counters) need not evict each other.
// Length only picks a candidate. Collisions still require full validation.
const SLOTS: usize = 8;
thread_local! {
    static LAYOUTS: RefCell<[Layout; SLOTS]> = const { RefCell::new([Layout::EMPTY; SLOTS]) };
}

struct Layout {
    first: [u8; KEY],
    second: [u8; KEY],
    sizes: (usize, usize),
    min: [u8; MAX],
    width: [u8; MAX],
    len: usize,
    target: Range<usize>,
    head: usize,
    tail: usize,
    suffix: usize,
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
        head: 0,
        tail: 0,
        suffix: 0,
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
    LAYOUTS.with(|layouts| {
        let layout = &layouts.borrow()[input.len() % SLOTS];
        if layout.len == 0
            || input.len() > MAX
            || layout.sizes != (first.len(), second.len())
            || !matches_key(&layout.first, first)
            || !matches_key(&layout.second, second)
        {
            return None;
        }
        let start = layout.target.start;
        let suffix = layout.suffix;
        let end = input.len().checked_sub(suffix)?;
        let value = input.get(start..end)?;

        // Anchor literals on either side of the token to the corresponding
        // ends of the new input. The Base64 decoder validates the interior.
        // Round toward the token so both checks vectorize without a tail.
        let bad = if layout.target.len() >= 64 && value.len() >= 64 {
            let head = layout.head;
            let tail = layout.tail;
            #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
            // Full quartets in this range decode to 67..=510 bytes.
            if (92..=680).contains(&value.len()) {
                if value.len() & 3 != 0 {
                    return None;
                }
                let padding = if value[value.len() - 1] == b'=' {
                    1 + usize::from(value[value.len() - 2] == b'=')
                } else {
                    0
                };
                let len = value.len() / 4 * 3 - padding;
                // SAFETY: the fused decoder fills the whole output on success.
                return unsafe {
                    crate::output::write(env, len, |out| {
                        decode_checked(value, out, layout, input, head, tail)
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
    LAYOUTS.with(|layouts| {
        let layout = &mut layouts.borrow_mut()[input.len() % SLOTS];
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
                layout.head = range.start.next_multiple_of(64);
                layout.suffix = input.len() - range.end;
                layout.tail = layout.suffix.next_multiple_of(64);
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
    use core::arch::aarch64::*;
    const LUT: [u8; 256] = {
        let mut table = [255; 256];
        let abc = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut i = 0;
        while i < 64 {
            table[abc[i] as usize] = i as u8;
            i += 1;
        }
        table
    };
    // Decode the last quartet separately. Process the rest in 64-byte windows. The final
    // window can overlap the previous one, always at a quartet boundary.
    let (a, b) = input.split_at(input.len().checked_sub(4)?);
    if a.len() < 64 || a.len() % 4 != 0 {
        return None;
    }
    let (c, d) = out.split_at_mut(a.len() / 4 * 3);
    // SAFETY: the lookup tables cover bytes 64..128 and 43..59.
    // Window slices are exactly 64 input and 48 output bytes. Each mask
    // slice has src.len() bytes, so each 64-byte chunk has matching masks.
    unsafe {
        let letters = vld1q_u8_x4(LUT.as_ptr().add(64));
        let digits = vld1q_u8(LUT.as_ptr().add(43));
        let map = |x: uint8x16_t| {
            let v = vqtbx4q_u8(vdupq_n_u8(255), letters, vsubq_u8(x, vdupq_n_u8(64)));
            vqtbx1q_u8(v, digits, vsubq_u8(x, vdupq_n_u8(43)))
        };
        let mut bad = vdupq_n_u8(0);
        let mut block = |i: usize| {
            let src = &a[i..i + 64];
            let dst = &mut c[i / 4 * 3..i / 4 * 3 + 48];
            let g = vld4q_u8(src.as_ptr());
            let (r, s, t, u) = (map(g.0), map(g.1), map(g.2), map(g.3));
            bad = vorrq_u8(bad, vorrq_u8(vorrq_u8(r, s), vorrq_u8(t, u)));
            let x = vsriq_n_u8::<6>(vshlq_n_u8::<2>(r), vshlq_n_u8::<2>(s));
            let y = vsriq_n_u8::<4>(vshlq_n_u8::<4>(s), vshlq_n_u8::<2>(t));
            let z = vorrq_u8(vshlq_n_u8::<6>(t), u);
            vst3q_u8(dst.as_mut_ptr().cast(), uint8x16x3_t(x, y, z));
        };
        let mut offset = 0;
        while offset + 64 < a.len() {
            block(offset);
            offset += 64;
        }
        block(a.len() - 64);
        // Invalid Base64 lanes are 255. OR structural mismatches into
        // the same accumulator, then perform a single horizontal reduction.
        for (src, offset) in [
            (&data[..head], 0),
            (&data[data.len() - tail..], layout.len - tail),
        ] {
            let end = offset + src.len();
            let lower = &layout.min[offset..end];
            let widths = &layout.width[offset..end];
            for (k, section) in src.chunks_exact(64).enumerate() {
                let x = vld1q_u8_x4(section.as_ptr());
                let lo = vld1q_u8_x4(lower.as_ptr().add(64 * k));
                let span = vld1q_u8_x4(widths.as_ptr().add(64 * k));
                let check = |x, lo, span| vcgtq_u8(vsubq_u8(x, lo), span);
                let a = vorrq_u8(check(x.0, lo.0, span.0), check(x.1, lo.1, span.1));
                let b = vorrq_u8(check(x.2, lo.2, span.2), check(x.3, lo.3, span.3));
                bad = vorrq_u8(bad, vorrq_u8(a, b));
            }
        }
        if vmaxvq_u8(bad) > 63 {
            return None;
        }
    }
    // Output length accounts for up to two trailing '=' bytes. Reject
    // misplaced padding and non-zero unused bits. The normal parser handles
    // any inputs requiring Elixir's more permissive Base.decode64! semantics.
    let r = LUT[b[0] as usize];
    let s = LUT[b[1] as usize];
    let t = if d.len() >= 2 { LUT[b[2] as usize] } else { 0 };
    let u = if d.len() == 3 { LUT[b[3] as usize] } else { 0 };
    if (r | s | t | u) > 63 || (d.len() == 1 && (s & 15) != 0) || (d.len() == 2 && (t & 3) != 0) {
        return None;
    }
    d[0].write(r << 2 | s >> 4);
    if d.len() >= 2 {
        d[1].write(s << 4 | t >> 2);
    }
    if d.len() == 3 {
        d[2].write(t << 6 | u);
    }
    Some(())
}

// Two overlapping word comparisons cover every byte of short keys.
// The caller has already checked the lengths.
#[inline]
fn matches_key(expected: &[u8; KEY], key: &[u8]) -> bool {
    let n = key.len();
    if (4..=8).contains(&n) {
        let word = |x: &[u8]| u32::from_ne_bytes(x[..4].try_into().unwrap());
        (word(expected) == word(key)) & (word(&expected[n - 4..]) == word(&key[n - 4..]))
    } else {
        &expected[..n] == key
    }
}
