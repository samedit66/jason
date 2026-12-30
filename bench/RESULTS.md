# Jason decoder measurements

Apple M4, macOS arm64, Elixir 1.20.2, OTP 29.0.3, release Rust build, one BEAM
scheduler (`+S 1:1`). These are warm single-process medians. Network I/O, frame
generation and time between frames are excluded.

## Extract media.payload and decode standard Base64

Both full decoders use `Base.decode64!` after looking up the field. The
public API is `Jason.extract!(frame, ["media", "payload"], decode: :base64)`.
Direct NIF calls include path lookup, validation, Base64 and binary creation,
but skip the public wrapper. Every result is checked before timing.
Times are ns/frame. Speedup compares the public API to upstream.

| Input | Upstream + Base | Rust full + Base | Direct NIF | extract! | Speedup |
|---|---:|---:|---:|---:|---:|
| Original formatting | 2801.9 | 1720.7 | 58.0 | 63.3 | 44.3× |
| Compact | 2621.5 | 1701.3 | 56.6 | 62.1 | 42.2× |
| 256 changing frames, 160 bytes decoded | 2688.9 | 1713.8 | 60.6 | 67.5 | 39.8× |
| 256 frames, 48–303 bytes decoded | 2917.5 | 1823.5 | 54.9 | 61.0 | 47.8× |

The changing stream would require 53.8 ns for 50×. The direct NIF alone
took 60.6 ns, leaving a further 6.9 ns for the public wrapper in this run.

Run `mix deps.get` and `RAW=1 sh bench/compare.sh` from the checkout.
The script compiles upstream commit `4ede428` as `OriginalJason` and runs it
alongside the production fork in one VM. Each job runs nine rounds of
102,400 independent calls, reversing order between rounds and collecting
garbage before each sample. No messages are batched.

A separate paired test compared the previous 2 KiB resource writer and
the prototype with separate option guards, short-key comparisons, NEON and
a 4 KiB writer. The native module was renamed to load both versions in one VM.
The prototype was faster in each of 13 alternating rounds on every input.

| Input | Previous extract! (ns) | Prototype extract! (ns) |
|---|---:|---:|
| Original formatting | 77.99 | 62.47 |
| Compact | 77.71 | 62.03 |
| Changing stream | 87.18 | 68.19 |
| Variable length | 92.71 | 65.29 |

The former specialized Jason.Media measured 145.9 ns on the changing
stream in an earlier run. The old builds are not shipped.

The changing stream varies sequence number, chunk, timestamp and audio.
The variable-length case keeps the rest of the compact frame fixed.
Interleaved layouts or scheduler changes can miss the one-entry layout cache.
A miss still parses and validates the input.

## Full decode

Median µs/document for `decode!` with default options, without Base64.
Nine alternating rounds with max(5, floor(4,000,000 / input bytes)) calls
per sample. Each result was checked against upstream.

| Input | Upstream | Rust | Speedup |
|---|---:|---:|---:|
| media | 1.691 | 0.572 | 2.96× |
| pokedex | 432.16 | 181.41 | 2.38× |
| github | 266.69 | 67.00 | 3.98× |
| json-generator | 722.64 | 213.28 | 3.39× |
| canada | 22185.20 | 3925.40 | 5.65× |

Extracting just `["pokemon", 0]` took 68.09 µs. This validates the entire
document but builds only the selected object. For a wider suite including
map sizes, key order and lists, run `MIX_ENV=prod mix run bench/native.exs`.
That suite uses the retained Elixir decoder and time-based samples.

## Where the time went

In separate controls, returning a copied 160-byte binary took 95.7 ns with
one input and 108.6 ns with both keys and the digit limit added. Rustler 0.39
collects arguments into a Vec. Using a fixed-size stack array in the short
NIFs brought those controls down to 73.3 and 79.9 ns respectively.
These controls include the call, argument handling and binary creation.
They are neither a bare NIF timing nor additive costs.

With the stack wrapper a no-op returning its input took 7.7 ns and
inspecting one binary took 10.6 ns. Allocating and filling a 64-byte
NewBinary took 17.2 ns. For 160 bytes this took 73.3 ns, compared with
75.4 ns for OwnedBinary. Each control includes the call and benchmark loop.

For 65–512 decoded bytes the new path shares allocation costs across
independent calls. A 4 KiB resource holds 25 separate 160-byte results.
Only the unused suffix is writable. Each returned binary keeps the block
alive, so sparse retention may increase memory use. The per-thread writer
also holds its current block. The arm64 NIF grew from 401,504 to 401,520 bytes.

The wrapper checks option atoms separately. Short keys of 4–8 bytes use
two overlapping word comparisons. The four-argument NIF keeps the configured
integer digit limit. Removing that argument did not yield a consistent
stream improvement. On AArch64 with NEON, a single SIMD accumulator collects
invalid Base64 lanes and structural mismatches. The standard decoder checks
the last quartet, including padding. The writer publishes only initialized
bytes after successful validation.
