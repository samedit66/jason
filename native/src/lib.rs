#[macro_use]
mod stack_nif;
mod extract;
mod layout;
mod output;
mod terms;

use jiter::{Jiter, NumberAny, NumberInt, Peek};
use rustler::{Atom, Binary, Encoder, Env, NewBinary, Term};

rustler::atoms! {
    ok, fallback, atoms, existing = "atoms!", ordered_objects,
    struct_key = "__struct__", ordered = "Elixir.Jason.OrderedObject", values
}

struct Decoder<'a> {
    env: Env<'a>,
    input: Binary<'a>,
    copy: bool,
    atom_keys: bool,
    key_cache: [Option<(&'a [u8], Term<'a>)>; 128],
    ordered: bool,
    limit: usize,
}

// Each open container remembers its start in the shared buffers. No native
// recursion or per-object allocation of parser state, even on hostile input.
enum Frame {
    Array(usize),
    Object(usize),
}

fn string_term<'a>(env: Env<'a>, input: &Binary<'a>, copy: bool, s: &str) -> Term<'a> {
    // jiter borrows plain strings from input and unescapes others into scratch space.
    if !copy && s.len() > 64 {
        let offset = (s.as_ptr() as usize).wrapping_sub(input.as_ptr() as usize);
        if let Ok(part) = input.make_subbinary(offset, s.len()) {
            return part.to_term(env);
        }
    }
    NewBinary::from_slice(env, s.as_bytes()).into()
}

impl<'a> Decoder<'a> {
    fn key(&mut self, s: &str) -> Option<Term<'a>> {
        if self.atom_keys {
            // Let Elixir handle creation, Unicode and exception semantics.
            if !s.is_ascii() {
                return None;
            }
            return Some(Atom::existing_from_str(self.env, s).ok()?.encode(self.env));
        }
        if self.input.len() < 1024 {
            return Some(string_term(self.env, &self.input, self.copy, s));
        }
        // Cache only input-backed keys. The scratch buffer changes after each escape.
        let bytes = s.as_bytes();
        let offset = (bytes.as_ptr() as usize).wrapping_sub(self.input.as_ptr() as usize);
        if let Some(key) = self
            .input
            .as_slice()
            .get(offset..offset.saturating_add(bytes.len()))
        {
            let hash = bytes.len() * 31 + usize::from(bytes.first().copied().unwrap_or(0));
            let slot = hash % self.key_cache.len();
            if let Some((cached, term)) = self.key_cache[slot]
                && cached == key
            {
                return Some(term);
            }
            let term = string_term(self.env, &self.input, self.copy, s);
            self.key_cache[slot] = Some((key, term));
            return Some(term);
        }
        Some(string_term(self.env, &self.input, self.copy, s))
    }

    fn parse(&mut self) -> Option<Term<'a>> {
        let mut json = Jiter::new(self.input.as_slice());
        let value = self.parse_value(&mut json)?;
        json.finish().ok()?;
        Some(value)
    }

    fn parse_value(&mut self, json: &mut Jiter) -> Option<Term<'a>> {
        let env = self.env;
        let mut stack = smallvec::SmallVec::<[Frame; 8]>::new();
        let mut terms = terms::Terms::new(env, self.atom_keys, self.ordered);
        let mut peek = json.peek().ok()?;
        loop {
            let mut value = match peek {
                Peek::Array => {
                    if let Some(first) = json.known_array().ok()? {
                        stack.push(Frame::Array(terms.value_count()));
                        peek = first;
                        continue;
                    }
                    Term::list_new_empty(env)
                }
                Peek::Object => {
                    if let Some(first) = json.known_object().ok()? {
                        stack.push(Frame::Object(terms.key_count()));
                        terms.push_key(first, self.key(first)?);
                        peek = json.peek().ok()?;
                        continue;
                    }
                    terms.finish_object(terms.key_count())?
                }
                Peek::Null => {
                    json.known_null().ok()?;
                    rustler::types::atom::nil().encode(env)
                }
                Peek::True | Peek::False => json.known_bool(peek).ok()?.encode(env),
                Peek::String => {
                    string_term(self.env, &self.input, self.copy, json.known_str().ok()?)
                }
                p if p.is_num() => {
                    let start = json.current_index();
                    match json.known_number(p).ok()? {
                        NumberAny::Int(NumberInt::Int(i))
                            if json.current_index() - start <= self.limit =>
                        {
                            i.encode(env)
                        }
                        // Jason normalizes the integer prefix of -0eN to positive zero.
                        NumberAny::Float(f)
                            if f == 0.0
                                && matches!(
                                    json.slice_to_current(start),
                                    [b'-', b'0', b'e' | b'E', ..]
                                ) =>
                        {
                            0.0_f64.encode(env)
                        }
                        NumberAny::Float(f) if f.is_finite() => f.encode(env),
                        _ => return None,
                    }
                }
                _ => return None,
            };
            loop {
                match stack.last() {
                    None => return Some(value),
                    Some(&Frame::Array(start)) => {
                        terms.push(value);
                        if let Some(next) = json.array_step().ok()? {
                            peek = next;
                            break;
                        }
                        value = terms.finish_list(start)?;
                    }
                    Some(&Frame::Object(start)) => {
                        terms.push(value);
                        if let Some(key) = json.next_key().ok()? {
                            terms.push_key(key, self.key(key)?);
                            peek = json.peek().ok()?;
                            break;
                        }
                        value = terms.finish_object(start)?;
                    }
                }
                stack.pop();
            }
        }
    }
}

fn decode<'a>(
    env: Env<'a>,
    input: Binary<'a>,
    copy: bool,
    keys: Atom,
    objects: Atom,
    limit: usize,
) -> Term<'a> {
    let mut decoder = Decoder {
        env,
        input,
        copy,
        atom_keys: keys == atoms() || keys == existing(),
        key_cache: [None; 128],
        ordered: objects == ordered_objects(),
        limit,
    };
    match decoder.parse() {
        Some(term) => (ok(), term).encode(env),
        None => fallback().encode(env),
    }
}

stack_nif!(small, input, copy, keys, objects, limit);
fn small<'a>(
    env: Env<'a>,
    input: Binary<'a>,
    copy: bool,
    keys: Atom,
    objects: Atom,
    limit: usize,
) -> Term<'a> {
    if input.len() > 8192 {
        return fallback().encode(env);
    }
    decode(env, input, copy, keys, objects, limit)
}

#[rustler::nif(schedule = "DirtyCpu")]
fn large<'a>(
    env: Env<'a>,
    input: Binary<'a>,
    copy: bool,
    keys: Atom,
    objects: Atom,
    limit: usize,
) -> Term<'a> {
    decode(env, input, copy, keys, objects, limit)
}

rustler::init!("Elixir.Jason.Native");

// A compiled template alternates length-prefixed literals and JSON strings.
// Match every byte, including the final suffix. Keep the work on a normal
// scheduler bounded even when called directly instead of through the macro.
stack_nif!(match_strings, input, pattern);
fn match_strings<'a>(env: Env<'a>, input: Binary<'a>, pattern: Binary<'a>) -> Term<'a> {
    let miss = fallback().encode(env);
    if input.len() > 8192 || pattern.len() > 8192 {
        return miss;
    }
    let mut parts = pattern.as_slice();
    let mut data = input.as_slice();
    let mut result = Term::list_new_empty(env);
    while let [hi, lo, rest @ ..] = parts {
        let n = u16::from_be_bytes([*hi, *lo]) as usize;
        let Some((literal, tail)) = rest.split_at_checked(n) else {
            return miss;
        };
        let Some(next) = data.strip_prefix(literal) else {
            return miss;
        };
        if tail.is_empty() {
            return if next.is_empty() { result } else { miss };
        }
        if next.first() != Some(&b'"') {
            return miss;
        }
        let mut json = Jiter::new(next);
        let Ok(s) = json.known_str() else { return miss };
        let value = string_term(env, &input, false, s);
        result = result.list_prepend(value);
        data = &next[json.current_index()..];
        parts = tail;
    }
    miss
}
