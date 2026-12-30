# Jason [![Hex Version](https://img.shields.io/hexpm/v/jason.svg)](https://hex.pm/packages/jason) [![Hex Docs](https://img.shields.io/badge/docs-hexpm-blue.svg)](https://hexdocs.pm/jason/)

This fork adds a Rust decoder to Jason. The public Elixir API, encoding
protocols and formatter stay in Elixir.

Both parser and generator fully conform to
[RFC 8259](https://tools.ietf.org/html/rfc8259) and
[ECMA 404](https://ecma-international.org/publications-and-standards/standards/ecma-404/)
standards. The parser is tested using [JSONTestSuite](https://github.com/nst/JSONTestSuite).

## Installation

Use this checkout as a path dependency to try the fork.

```elixir
def deps do
  [{:jason, path: "../jason"}]
end
```

Mix builds a release NIF with Cargo when available (Rust 1.91 or later,
tested on macOS ARM64). The first build fetches the locked crates. Without
Cargo, or with `JASON_NATIVE=0` at build time, Mix uses the Elixir decoder.
A failed Cargo build stops compilation. Recompile the dependency when
changing modes. Deploy the application's `priv` directory with the BEAM files.

## Decoder and benchmarks

Rustler connects the VM to jiter. The decoder builds BEAM terms while reading
JSON, reuses repeated keys within one document and references long plain
strings unless `strings: :copy` is set. Inputs above 8 KiB run on dirty CPU
schedulers. Inputs below 128 bytes use Elixir to avoid NIF overhead.

The original decoder handles Decimal, custom key functions and unavailable
native libraries. It also retries documents with unsupported numbers, duplicate
map keys, atom creation, non-ASCII atom keys or parse errors. This preserves
Jason's error details but can parse most of an invalid document twice.

Run the comparison from the repository root.

```sh
mix deps.get
MIX_ENV=prod mix run bench/native.exs
```

The script verifies equivalent results before timing the original decoder
and the current public API in one VM. It reports the median of seven
alternating samples of at least 50 ms each, single-process throughput and
the selected path. The existing Benchee suites in `bench/` compare libraries
and measure memory separately.

## Repeated messages

For a fixed wire layout, compile a decoder once. Each `"?"` value captures
a complete JSON string, including escaped characters. The result is the same
`{:ok, value}` or `{:error, error}` tuple as `Jason.decode/1`.

```elixir
require Jason.Template

decode = Jason.Template.decoder(
  ~S({"event":"media","sequenceNumber":"?","media":{"track":"inbound","chunk":"?","timestamp":"?","payload":"?"},"streamSid":"?"})
)

{:ok, message} = decode.(frame)
```

The example targets compact JSON. Match the template to the sender's actual
whitespace and key order. Fields with different names or types, extra keys,
different formatting, invalid strings and frames above 8 KiB use the general
decoder. Templates must be JSON literals up to 8 KiB with unique object keys
and no backslash escapes. Incoming string values can contain escapes.
The payload stays a JSON string. Base64 decoding is a separate operation.

Run `MIX_ENV=prod mix run bench/media.exs` to compare a compact sample and
256 frames with varying counters, timestamps and payloads. The benchmark
checks every output before timing. It excludes network I/O and frame generation.

## Extract a value

Use string keys for object fields and zero-based integers for array indices.
An empty path selects the root. Missing fields are errors. A JSON null
returns `{:ok, nil}`.

```elixir
{:ok, value} = Jason.decode(json, extract: ["items", 0, "name"])
bytes = Jason.decode!(frame, extract: ["media", "payload"], decode: :base64)
```

The same operations are available through `Jason.extract/3` and
`Jason.extract!/3`. Both interfaces validate the entire document. The
`extract:` option works alone or with `decode: :base64`. Other decoder
options cannot be combined with extraction. The bang functions raise
`Jason.DecodeError` for invalid JSON and `ArgumentError` for a missing
path, invalid options or invalid Base64.

Rust validates the entire document and builds BEAM terms only for the selected
value. It can decode Base64 directly into a BEAM binary with `base64-simd`.
Deep paths, duplicate target keys and unsupported inputs use the full
decoder. For repeated Base64 lookups with two string keys, each scheduler
thread keeps up to eight layouts for inputs up to 1024 bytes, using about
17 KiB per thread. Input length selects a slot. Rust checks both keys,
document structure and string contents on every call. The layout stores no
payload bytes. On AArch64 with NEON, cached layouts can combine structural
validation with Base64 decoding for fields of 92–680 encoded bytes. Other
targets use the portable layout check and `base64-simd`.

For decoded Base64 results of 65–512 bytes, each scheduler thread writes
to a 4 KiB resource block. Each call immediately returns a separate immutable
binary. No batching is involved. A long-lived result can keep its entire
block alive. Use `:binary.copy/1` when retaining a small fraction of a stream
for a long time. Other sizes use individually allocated binaries.

Run `sh bench/compare.sh` for the upstream comparison and see the
[benchmark results](bench/RESULTS.md) for measurements and methodology.
Run `MIX_ENV=prod mix run bench/payload.exs` to compare extraction with
`Base.decode64!(Jason.decode!(frame)["media"]["payload"])` in this fork.

## Basic Usage

``` elixir
iex(1)> Jason.encode!(%{"age" => 44, "name" => "Steve Irwin", "nationality" => "Australian"})
"{\"age\":44,\"name\":\"Steve Irwin\",\"nationality\":\"Australian\"}"

iex(2)> Jason.decode!(~s({"age":44,"name":"Steve Irwin","nationality":"Australian"}))
%{"age" => 44, "name" => "Steve Irwin", "nationality" => "Australian"}
```

Full documentation can be found at [https://hexdocs.pm/jason](https://hexdocs.pm/jason).

## Use with other libraries

### Postgrex

Versions starting at 0.14.0 use `Jason` by default. For earlier versions, please refer to
[previous versions of this document](https://github.com/michalmuskala/jason/tree/v1.1.2#postgrex).

### Ecto

Versions starting at 3.0.0 use `Jason` by default. For earlier versions, please refer to
[previous versions of this document](https://github.com/michalmuskala/jason/tree/v1.1.2#ecto).

### Plug (and Phoenix)

Phoenix starting at 1.4.0 uses `Jason` by default. For earlier versions, please refer to
[previous versions of this document](https://github.com/michalmuskala/jason/tree/v1.1.2#plug-and-phoenix).

### Absinthe

You need to pass the `:json_codec` option to `Absinthe.Plug`

```elixir
# When called directly:
plug Absinthe.Plug,
  schema: MyApp.Schema,
  json_codec: Jason

# When used in phoenix router:
forward "/api",
  to: Absinthe.Plug,
  init_opts: [schema: MyApp.Schema, json_codec: Jason]
```

## Benchmarks

Detailed benchmarks (including memory measurements):
https://gist.github.com/michalmuskala/4d64a5a7696ca84ac7c169a0206640d5

HTML reports for the benchmark (only performance measurements):
http://michal.muskala.eu/jason/decode.html and http://michal.muskala.eu/jason/encode.html

### Running

Benchmarks against most popular Elixir & Erlang json libraries can be executed after
going into the `bench/` folder and then executing `mix bench.encode` and `mix bench.decode`.
A HTML report of the benchmarks (after their execution) can be found in
`bench/output/encode.html` and `bench/output/decode.html` respectively.

## Differences to Poison

Jason has a couple feature differences compared to Poison.

  * Jason follows the JSON spec more strictly, for example it does not allow
    unescaped newline characters in JSON strings - e.g. `"\"\n\""` will
    produce a decoding error.
  * no support for decoding into data structures (the `as:` option).
  * no built-in encoders for `MapSet`, `Range` and `Stream`.
  * no support for encoding arbitrary structs - explicit implementation
    of the `Jason.Encoder` protocol is always required.
  * different pretty-printing customisation options (default `pretty: true` works the same)

### Encoders

If you require encoders for any of the unsupported collection types, I suggest
adding the needed implementations directly to your project:

```elixir
defimpl Jason.Encoder, for: [MapSet, Range, Stream] do
  def encode(struct, opts) do
    Jason.Encode.list(Enum.to_list(struct), opts)
  end
end
```

If you need to encode some struct that does not implement the protocol,
if you own the struct, you can derive the implementation specifying
which fields should be encoded to JSON:

```elixir
@derive {Jason.Encoder, only: [....]}
defstruct # ...
```

It is also possible to encode all fields, although this should be
used carefully to avoid accidentally leaking private information
when new fields are added:

```elixir
@derive Jason.Encoder
defstruct # ...
```

Finally, if you don't own the struct you want to encode to JSON,
you may use `Protocol.derive/3` placed outside of any module:

```elixir
Protocol.derive(Jason.Encoder, NameOfTheStruct, only: [...])
Protocol.derive(Jason.Encoder, NameOfTheStruct)
```

## Injecting an already encoded JSON inside a to-be-encoded structure

If parts of the to-be-encoded structure are already JSON-encoded, you can
use `Jason.Fragment` to mark the parts as already encoded, and avoid a
decoding/encoding roundtrip.

```elixir
already_encoded_json = Jason.encode!(%{hello: "world"})
Jason.encode!(%{foo: Jason.Fragment.new(already_encoded_json)})
```

This feature is especially useful if you need to cache a part of the JSON,
or if it is already provided by another system (e.g. `jsonb_agg` with Postgres).

## License

Jason is released under the Apache License 2.0 - see the [LICENSE](LICENSE) file.

Some elements of tests and benchmarks have their origins in the
[Poison library](https://github.com/devinus/poison) and were initially licensed under [CC0-1.0](https://creativecommons.org/publicdomain/zero/1.0/).
