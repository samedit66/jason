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

The selection column uses
`Jason.decode!(frame, extract: ["media", "payload"], decode: :base64)`.

| Input | Upstream + Base | Rust full + Base | Direct NIF | decode! selection | extract! | Speedup |
|---|---:|---:|---:|---:|---:|---:|
| Original formatting | 2704.4 | 1565.0 | 52.8 | 58.8 | 58.3 | 46.4× |
| Compact | 2580.5 | 1553.5 | 52.4 | 58.1 | 57.7 | 44.7× |
| 256 changing frames, 160 bytes decoded | 2625.4 | 1563.3 | 49.7 | 56.0 | 56.1 | 46.8× |
| 256 frames, 48–303 bytes decoded | 2842.4 | 1750.8 | 52.2 | 58.4 | 57.9 | 49.1× |

The changing stream would require 52.5 ns for 50×. The gap between the
direct NIF and public extract! medians was 6.4 ns in this run.

Run `mix deps.get` and `RAW=1 sh bench/compare.sh` from the checkout.
The script compiles upstream commit `4ede428` as `OriginalJason` and runs it
alongside the production fork in one VM. Each job runs nine rounds of
102,400 independent calls, reversing order between rounds and collecting
garbage before each sample. No messages are batched.

A separate paired comparison ran both implementations in one VM with
different module names. The new implementation was faster in all 13
alternating rounds on the changing stream. Compiling with
`-C target-cpu=native` yielded 55.81 ns on that stream versus 55.83 ns
with the standard release settings, so no CPU override is required.

| Input | b248f8f extract! (ns) | Current extract! (ns) |
|---|---:|---:|
| Original formatting | 61.80 | 59.29 |
| Compact | 61.64 | 57.72 |
| Changing stream | 66.70 | 55.83 |
| Variable length | 60.54 | 58.17 |

The former specialized Jason.Media measured 145.9 ns on the changing
stream in an earlier run. The old builds are not shipped.

The changing stream varies sequence number, chunk, timestamp and audio.
The variable-length case keeps the rest of the compact frame fixed.
The changing frames span 372–379 bytes. Each scheduler thread holds eight
layout slots indexed by length modulo eight. This costs about 17 KiB per
thread. The length selects a candidate only. Every hit checks the requested
keys, the complete JSON structure, the other values and the Base64 bytes.
A collision or scheduler change can trigger a full validating scan.
The benchmark measures a warmed, repeated stream. One-off formats and
real network traffic can have higher miss rates.

## Full decode (earlier measurements at b248f8f)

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
two overlapping word comparisons. The three-argument NIF handles the default
integer digit limit. Custom limits use the general NIF. On AArch64 with
NEON a single SIMD accumulator collects invalid Base64 lanes and structural
mismatches. A scalar lookup checks the final quartet, including padding and
unused bits. Failures are retried through the regular decoder to preserve
Elixir error and padding behavior. The arm64 NIF remains 401,520 bytes.
