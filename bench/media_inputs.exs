defmodule MediaInputs do
  def cases do
    sample = File.read!(Path.join(__DIR__, "data/media.json"))
    compact = String.replace(sample, ~r/\s+/, "")

    payload = Jason.decode!(sample)["media"]["payload"]

    varying =
      for size <- 48..303 do
        String.replace(compact, payload, Base.encode64(:binary.copy(<<255>>, size)))
      end

    [
      {"formatted", [sample]},
      {"sample", [compact]},
      {"stream", frames(payload, compact)},
      {"variable", varying}
    ]
  end

  defp frames(payload, compact) do
    for i <- 1..256 do
      compact
      |> String.replace(~S("sequenceNumber":"2"), ~s("sequenceNumber":"#{i + 1}"))
      |> String.replace(~S("chunk":"1"), ~s("chunk":"#{i}"))
      |> String.replace(~S("timestamp":"5"), ~s("timestamp":"#{20 * i - 15}"))
      |> String.replace(payload, Base.encode64(:binary.copy(<<i::16>>, 80)))
    end
  end
end
