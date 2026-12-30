#!/bin/sh
# Compile the original decoder under a separate namespace for the same VM.
set -eu
cd "$(dirname "$0")/.."
export MIX_ENV=prod
mix compile
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/ebin" "$tmp/src"
git archive 4ede42858eb19f80ec9e863aab52df466eab8608 lib > "$tmp/upstream.tar"
tar -xf "$tmp/upstream.tar" -C "$tmp"
for file in "$tmp"/lib/*.ex; do
  sed 's/Jason/OriginalJason/g' "$file" > "$tmp/src/$(basename "$file")"
done
elixirc -pa _build/prod/lib/decimal/ebin -o "$tmp/ebin" "$tmp"/src/*.ex
elixir --erl "+S 1:1" -pa _build/prod/lib/jason/ebin -pa "$tmp/ebin" bench/payload.exs
