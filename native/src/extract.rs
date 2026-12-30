use crate::output::decode;
use jiter::{Jiter, NumberAny, Peek};
use rustler::{Binary, Encoder, Env, Term};
use smallvec::SmallVec;

#[derive(Clone, Copy)]
enum Step<'a> {
    Key(&'a [u8]),
    Index(usize),
}

struct Search<'a> {
    env: Env<'a>,
    input: Binary<'a>,
    base64: bool,
    limit: usize,
    result: Option<Term<'a>>,
    spans: Option<SmallVec<[(usize, usize, bool); 16]>>,
}

impl<'a> Search<'a> {
    fn record(&mut self, start: usize, end: usize, selected: bool) {
        if let Some(spans) = self.spans.as_mut() {
            if spans.len() == spans.capacity() {
                self.spans = None;
            } else {
                spans.push((start, end, selected));
            }
        }
    }

    // Keep the full decoder's key cache off recursive visitor frames.
    #[inline(never)]
    fn selected_value(&self, json: &mut Jiter) -> Option<Term<'a>> {
        crate::Decoder {
            env: self.env,
            input: self.input,
            copy: false,
            atom_keys: false,
            key_cache: [None; 128],
            ordered: false,
            limit: self.limit,
        }
        .parse_value(json)
    }

    fn run(&mut self, path: &[Step]) -> Option<Term<'a>> {
        let mut json = Jiter::new(self.input.as_slice());
        self.visit(&mut json, Some(path), 0)?;
        json.finish().ok()?;
        self.result
    }

    // None means validate only. Protect the scheduler stack by falling back
    // to the iterative decoder for deeply nested paths and siblings.
    fn visit(&mut self, json: &mut Jiter, path: Option<&[Step]>, depth: usize) -> Option<()> {
        if depth > 32 {
            return None;
        }
        let peek = json.peek().ok()?;
        if let Some([]) = path {
            if peek != Peek::String {
                if self.base64 {
                    return None;
                }
                // Materialize only the selected subtree. Resume validation of
                // the enclosing document at the end of that value.
                self.result = Some(self.selected_value(json)?);
                return Some(());
            }
            let start = json.current_index();
            let s = json.known_str().ok()?;
            self.result = Some(if self.base64 {
                decode(self.env, s.as_bytes())?
            } else {
                crate::string_term(self.env, &self.input, false, s)
            });
            self.record(start, json.current_index(), true);
            return Some(());
        }
        match peek {
            Peek::Object => {
                let mut key = json.known_object().ok()?;
                let mut found = false;
                while let Some(name) = key {
                    let child = match path {
                        Some([Step::Key(k), rest @ ..]) if *k == name.as_bytes() => {
                            if found {
                                return None;
                            }
                            found = true;
                            Some(rest)
                        }
                        _ => None,
                    };
                    self.visit(json, child, depth + 1)?;
                    key = json.next_key().ok()?;
                }
            }
            Peek::Array => {
                let mut item = json.known_array().ok()?;
                let mut index = 0;
                while item.is_some() {
                    let child = match path {
                        Some([Step::Index(i), rest @ ..]) if *i == index => Some(rest),
                        _ => None,
                    };
                    self.visit(json, child, depth + 1)?;
                    index += 1;
                    item = json.array_step().ok()?;
                }
            }
            Peek::String => {
                let start = json.current_index();
                json.known_str().ok()?;
                self.record(start, json.current_index(), false);
            }
            Peek::True | Peek::False => {
                json.known_bool(peek).ok()?;
            }
            Peek::Null => json.known_null().ok()?,
            p if p.is_num() => {
                self.spans = None;
                let start = json.current_index();
                match json.known_number(p).ok()? {
                    NumberAny::Int(_) if json.current_index() - start <= self.limit => (),
                    NumberAny::Float(n) if n.is_finite() => (),
                    _ => return None,
                }
            }
            _ => return None,
        }
        Some(())
    }
}

fn search<'a>(
    env: Env<'a>,
    input: Binary<'a>,
    mut path: Term<'a>,
    base64: bool,
    limit: usize,
) -> Option<Term<'a>> {
    let mut steps = SmallVec::<[Step; 8]>::new();
    while !path.is_empty_list() {
        if steps.len() == 32 {
            return None;
        }
        let (head, tail) = path.list_get_cell().ok()?;
        steps.push(if let Ok(key) = head.decode::<Binary>() {
            Step::Key(key.as_slice())
        } else {
            Step::Index(head.decode().ok()?)
        });
        path = tail;
    }
    Search {
        env,
        input,
        base64,
        limit,
        result: None,
        spans: None,
    }
    .run(&steps)
}

stack_nif!(extract_pair, input, first, second);
fn extract_pair<'a>(
    env: Env<'a>,
    input: Binary<'a>,
    first: Binary<'a>,
    second: Binary<'a>,
) -> Term<'a> {
    if input.len() > 8192 {
        return crate::fallback().encode(env);
    }
    if let Some(value) =
        crate::layout::lookup(env, input.as_slice(), first.as_slice(), second.as_slice())
    {
        return value;
    }
    pair_miss(env, input, first, second)
}

#[cold]
#[inline(never)]
fn pair_miss<'a>(
    env: Env<'a>,
    input: Binary<'a>,
    first: Binary<'a>,
    second: Binary<'a>,
) -> Term<'a> {
    let path = [Step::Key(first.as_slice()), Step::Key(second.as_slice())];
    let mut search = Search {
        env,
        input,
        base64: true,
        limit: 1024,
        result: None,
        spans: Some(SmallVec::new()),
    };
    if let Some(result) = search.run(&path) {
        if let Some(spans) = search.spans {
            crate::layout::remember(
                input.as_slice(),
                first.as_slice(),
                second.as_slice(),
                &spans,
            );
        }
        return result;
    }
    crate::fallback().encode(env)
}

stack_nif!(extract, input, path, base64, limit);
fn extract<'a>(
    env: Env<'a>,
    input: Binary<'a>,
    path: Term<'a>,
    base64: bool,
    limit: usize,
) -> Term<'a> {
    if input.len() > 8192 {
        return crate::fallback().encode(env);
    }
    search(env, input, path, base64, limit).unwrap_or_else(|| crate::fallback().encode(env))
}

#[rustler::nif(schedule = "DirtyCpu")]
fn extract_large<'a>(
    env: Env<'a>,
    input: Binary<'a>,
    path: Term<'a>,
    base64: bool,
    limit: usize,
) -> Term<'a> {
    search(env, input, path, base64, limit).unwrap_or_else(|| crate::fallback().encode(env))
}
