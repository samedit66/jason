//! Allocate medium Base64 results sequentially in a scheduler-local resource.
//! Each call publishes a distinct immutable range. A retained result can pin
//! at most one block, so keep the block small and use normal binaries outside
//! the size range where several results fit and allocation dominates.
use base64_simd::{AsOut, STANDARD};
use rustler::{Env, NewBinary, ResourceArc, Term};
use std::cell::{RefCell, UnsafeCell};
use std::mem::MaybeUninit;

const SIZE: usize = 4096;

struct Block(UnsafeCell<[MaybeUninit<u8>; SIZE]>);

// SAFETY: Only the thread-local writer accesses the unpublished suffix.
// Other threads can only read ranges permanently retired by that writer.
unsafe impl Sync for Block {}

#[rustler::resource_impl]
impl rustler::Resource for Block {}

struct Writer {
    block: ResourceArc<Block>,
    used: usize,
}

thread_local! {
    static WRITER: RefCell<Option<Writer>> = const { RefCell::new(None) };
}

pub(super) fn decode<'a>(env: Env<'a>, text: &[u8]) -> Option<Term<'a>> {
    let len = STANDARD.decoded_length(text).ok()?;
    if !(65..=512).contains(&len) {
        let mut out = NewBinary::new(env, len);
        STANDARD.decode(text, out.as_mut_slice().as_out()).ok()?;
        return Some(out.into());
    }
    // SAFETY: STANDARD returns exactly the bytes initialized by decode.
    unsafe {
        write(env, len, |out| {
            let bytes = STANDARD.decode(text, out.as_out()).ok()?;
            (bytes.len() == len).then_some(())
        })
    }
}

// SAFETY: f must initialize all len bytes before returning Some(()).
// On failure the region remains private and may be reused by the next call.
#[inline(always)]
pub(super) unsafe fn write<'a>(
    env: Env<'a>,
    len: usize,
    f: impl FnOnce(&mut [MaybeUninit<u8>]) -> Option<()>,
) -> Option<Term<'a>> {
    if len > SIZE {
        return None;
    }
    WRITER.with_borrow_mut(|slot| {
        if slot.as_ref().is_none_or(|writer| len > SIZE - writer.used) {
            *slot = Some(Writer {
                block: ResourceArc::new(Block(UnsafeCell::new([MaybeUninit::uninit(); SIZE]))),
                used: 0,
            });
        }
        let writer = slot.as_mut()?;
        let start = writer.used;
        // SAFETY: start + len <= SIZE. Borrow only the unpublished bytes.
        // The exclusive RefCell borrow prevents reentry. A failed decode
        // publishes nothing and leaves the same space available for retry.
        let out = unsafe {
            std::slice::from_raw_parts_mut(
                writer.block.0.get().cast::<MaybeUninit<u8>>().add(start),
                len,
            )
        };
        f(out)?;
        writer.used += len;
        let binary = writer.block.make_binary(env, |block| {
            // SAFETY: This initialized range will never be written again.
            // BEAM keeps the resource alive even after the writer moves on.
            unsafe { std::slice::from_raw_parts(block.0.get().cast::<u8>().add(start), len) }
        });
        Some(binary.to_term(env))
    })
}
