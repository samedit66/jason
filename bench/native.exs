defmodule NativeBench do
  @opts %{keys: :strings, strings: :reference, floats: :native, objects: :maps}

  def run(name, input) do
    baseline = fn ->
      Jason.Decoder.parse_elixir(IO.iodata_to_binary(input), Enum.into([], @opts))
    end

    current = fn -> Jason.decode(input) end
    expected = baseline.()

    unless match?({:ok, _}, expected) and current.() === expected,
      do: raise("Mismatch in #{name}")

    path = if Jason.Decoder.parse_native(input, @opts) == :fallback, do: "fallback", else: "rust"

    samples =
      for round <- 1..7 do
        if rem(round, 2) == 1 do
          {sample(baseline), sample(current)}
        else
          b = sample(current)
          {sample(baseline), b}
        end
      end

    {a, b} = Enum.unzip(samples)
    old = Enum.at(Enum.sort(a), 3)
    new = Enum.at(Enum.sort(b), 3)

    :io.format(
      "~-24s ~8B ~10.2f ~10.2f ~6.2fx ~7.1f ~s~n",
      [name, byte_size(input), old, new, old / new, byte_size(input) / new, path]
    )
  end

  defp sample(fun) do
    :erlang.garbage_collect()
    start = System.monotonic_time(:microsecond)
    loop(fun, start, 0)
  end

  defp loop(fun, start, count) do
    fun.()
    elapsed = System.monotonic_time(:microsecond) - start
    if elapsed >= 50_000, do: elapsed / (count + 1), else: loop(fun, start, count + 1)
  end
end

IO.puts("input                       bytes  Elixir µs   Jason µs  ratio    MB/s path")
NativeBench.run("small", ~S({"id":42,"active":true,"tags":["a","b"]}))

for n <- [8, 32, 128, 512] do
  NativeBench.run("objects-#{n}", Jason.encode!(List.duplicate(%{"key" => 1}, n)))
end

for width <- [1, 2, 8, 32, 256] do
  lists = List.duplicate(Enum.to_list(1..width), div(4096, width))
  NativeBench.run("lists-#{width}", Jason.encode!(lists))
end

for width <- [16, 32, 33], order <- [:asc, :desc] do
  fields = for i <- 1..width, do: {"k" <> String.pad_leading(to_string(i), 2, "0"), i}
  fields = if order == :asc, do: fields, else: Enum.reverse(fields)
  maps = List.duplicate(Jason.OrderedObject.new(fields), 100)
  NativeBench.run("maps-#{width}-#{order}", Jason.encode!(maps))
end

NativeBench.run("integers", Jason.encode!(Enum.to_list(1..10_000)))

for file <- Path.wildcard(Path.join(__DIR__, "data/*.json")) do
  NativeBench.run(Path.basename(file, ".json"), File.read!(file))
end
