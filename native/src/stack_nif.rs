// Rustler 0.39's #[nif] collects argv into a Vec on every call. For short,
// fixed-arity jobs keep the arguments on the stack, still using Rustler for
// decoding and the normal NIF registration mechanism.
macro_rules! stack_nif {
    ($name:ident, $($arg:ident),+) => {
        const _: () = {
            const ARITY: usize = [$(stringify!($arg)),+].len();
            inventory::submit! {
                rustler::Nif {
                    name: concat!(stringify!($name), "\0").as_ptr().cast(),
                    arity: ARITY as u32,
                    flags: rustler::SchedulerFlags::Normal as u32,
                    raw_func: call,
                }
            }

            unsafe extern "C" fn call(
                raw: *mut rustler::sys::ErlNifEnv,
                argc: i32,
                argv: *const rustler::sys::ErlNifTerm,
            ) -> rustler::sys::ErlNifTerm {
                use rustler::sys::{enif_make_badarg, enif_raise_exception, ErlNifTerm};
                // SAFETY: BEAM supplies a process-bound env and argc live terms.
                // Neither the borrow nor any decoded arguments escape this call.
                if argc != ARITY as i32 {
                    return unsafe { enif_make_badarg(raw) };
                }
                let scope = ();
                let env = unsafe { rustler::Env::new(&scope, raw) };
                let args = unsafe { &*argv.cast::<[ErlNifTerm; ARITY]>() };
                let result = std::panic::catch_unwind(|| -> rustler::NifResult<_> {
                    let [$($arg),+] = args.map(|arg| unsafe { rustler::Term::new(env, arg) });
                    Ok($name(env, $($arg.decode()?),+).as_c_arg())
                });
                match result {
                    Ok(Ok(term)) => term,
                    Ok(Err(_)) => unsafe { enif_make_badarg(raw) },
                    Err(_) => unsafe {
                        enif_raise_exception(raw, rustler::types::atom::nif_panicked().as_c_arg())
                    },
                }
            }
        };
    };
}
