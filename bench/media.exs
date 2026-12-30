Code.require_file("media_inputs.exs", __DIR__)

defmodule MediaBench do
  require Jason.Template

  def decoder do
    Jason.Template.decoder(
      ~S({"event":"media","sequenceNumber":"?","media":{"track":"inbound","chunk":"?","timestamp":"?","payload":"?"},"streamSid":"?"})
    )
  end

  def formatted_decoder do
    Jason.Template.decoder(~S"""
    {
      "event": "media",
      "sequenceNumber": "?",
      "media": {
        "track": "inbound",
        "chunk": "?",
        "timestamp": "?",
        "payload": "?"
      },
      "streamSid": "?"
    }
    """)
  end

  def run do
    opts = %{keys: :strings, strings: :reference, floats: :native, objects: :maps}

    for {name, frames} <- MediaInputs.cases() do
      fast = if name == "formatted", do: formatted_decoder(), else: decoder()
      IO.puts(name)
      time(frames, opts, fast)
    end
  end

  defp time(frames, opts, fast) do
    original = fn input -> Jason.Decoder.parse_elixir(input, opts) end
    jobs = [{"Elixir", original}, {"Jason", &Jason.decode/1}, {"Template", fast}]

    for frame <- frames do
      {:ok, _} = expected = original.(frame)
      ^expected = Jason.decode(frame)
      ^expected = fast.(frame)
    end

    samples =
      for round <- 1..9 do
        for {name, fun} <- if(rem(round, 2) == 0, do: jobs, else: Enum.reverse(jobs)),
            into: %{} do
          :erlang.garbage_collect()
          {us, _} = :timer.tc(fn -> repeat(frames, fun, div(102_400, length(frames))) end)
          {name, us * 1000 / 102_400}
        end
      end

    for {name, _} <- jobs do
      median = samples |> Enum.map(&Map.fetch!(&1, name)) |> Enum.sort() |> Enum.at(4)
      IO.puts("#{name} #{Float.round(median, 1)} ns/frame")
    end
  end

  defp repeat(_, _, 0), do: :ok

  defp repeat(frames, f, n) do
    Enum.each(frames, f)
    repeat(frames, f, n - 1)
  end
end

MediaBench.run()
