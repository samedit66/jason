use rustler::sys::{self, ErlNifTerm};
use rustler::{Encoder, Env, Term};
use std::mem::MaybeUninit;

use crate::{ordered, struct_key, values};

// Keep handles in the format expected by the NIF API. Rustler's slice encoders
// otherwise allocate and populate fresh handle arrays for every map and list.
// Both buffers belong to a single call, and only accept terms in that call's env.
pub(super) struct Terms<'a> {
    env: Env<'a>,
    keys: smallvec::SmallVec<[ErlNifTerm; 16]>,
    vals: smallvec::SmallVec<[ErlNifTerm; 16]>,
    prefixes: smallvec::SmallVec<[u64; 16]>,
    presort: bool,
    ordered: bool,
}

impl<'a> Terms<'a> {
    pub fn new(env: Env<'a>, atom_keys: bool, ordered: bool) -> Self {
        Self {
            env,
            keys: smallvec::SmallVec::new(),
            vals: smallvec::SmallVec::new(),
            prefixes: smallvec::SmallVec::new(),
            presort: !atom_keys && !ordered,
            ordered,
        }
    }

    pub fn key_count(&self) -> usize {
        self.keys.len()
    }
    pub fn value_count(&self) -> usize {
        self.vals.len()
    }

    pub fn push_key(&mut self, name: &str, term: Term<'a>) {
        if self.presort {
            let mut prefix = [0; 8];
            let n = name.len().min(prefix.len());
            prefix[..n].copy_from_slice(&name.as_bytes()[..n]);
            self.prefixes.push(u64::from_be_bytes(prefix));
        }
        self.keys.push(term.in_env(self.env).as_c_arg());
    }

    pub fn push(&mut self, term: Term<'a>) {
        self.vals.push(term.in_env(self.env).as_c_arg());
    }

    fn term(&self, raw: ErlNifTerm) -> Term<'a> {
        // SAFETY: only called with handles from our live input buffers.
        unsafe { Term::new(self.env, raw) }
    }

    pub fn finish_list(&mut self, start: usize) -> Option<Term<'a>> {
        let items = &self.vals[start..];
        let count = items.len().try_into().ok()?;
        // SAFETY: the slice contains count valid handles in env. BEAM copies
        // them into list cells before we truncate the buffer.
        let list = unsafe {
            let raw = sys::enif_make_list_from_array(self.env.as_c_arg(), items.as_ptr(), count);
            Term::new(self.env, raw)
        };
        self.vals.truncate(start);
        Some(list)
    }

    pub fn finish_object(&mut self, start: usize) -> Option<Term<'a>> {
        let base = self.vals.len() - (self.keys.len() - start);
        let object = if self.ordered {
            let mut pairs = Term::list_new_empty(self.env);
            for (&key, &val) in self.keys[start..].iter().zip(&self.vals[base..]).rev() {
                pairs = pairs.list_prepend((self.term(key), self.term(val)));
            }
            Term::map_from_term_arrays(
                self.env,
                &[struct_key().encode(self.env), values().encode(self.env)],
                &[ordered().encode(self.env), pairs],
            )
            .ok()?
        } else {
            self.map(start, base)?
        };
        self.keys.truncate(start);
        self.vals.truncate(base);
        self.prefixes.truncate(start);
        Some(object)
    }

    fn map(&mut self, start: usize, base: usize) -> Option<Term<'a>> {
        let len = self.keys.len() - start;
        match len {
            0 => return Some(Term::map_new(self.env)),
            1 => {
                return Term::map_new(self.env)
                    .map_put(self.term(self.keys[start]), self.term(self.vals[base]))
                    .ok();
            }
            2..=32 if self.presort => {
                // Small BEAM maps are sorted. Reduce expensive binary comparisons
                // with a bounded insertion sort. BEAM still handles prefix ties,
                // embedded zeros and duplicate keys using the full terms.
                let p = &mut self.prefixes[start..];
                for i in 1..len {
                    let mut j = i;
                    while j > 0 && p[j] < p[j - 1] {
                        p.swap(j, j - 1);
                        self.keys.swap(start + j, start + j - 1);
                        self.vals.swap(base + j, base + j - 1);
                        j -= 1;
                    }
                }
            }
            _ => {}
        }
        let keys = &self.keys[start..];
        let vals = &self.vals[base..];
        assert_eq!(keys.len(), vals.len());
        let mut out = MaybeUninit::uninit();
        // SAFETY: both slices have len live handles in env. Only read the
        // output on success. Duplicate keys trigger Jason's Elixir fallback.
        unsafe {
            if sys::enif_make_map_from_arrays(
                self.env.as_c_arg(),
                keys.as_ptr(),
                vals.as_ptr(),
                len,
                out.as_mut_ptr(),
            ) == 0
            {
                return None;
            }
            Some(Term::new(self.env, out.assume_init()))
        }
    }
}
