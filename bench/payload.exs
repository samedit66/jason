Code.require_file("media_inputs.exs", __DIR__)

defmodule PayloadBench do
  def baseline(frame) do
    Base.decode64!(Jason.decode!(frame)["media"]["payload"])
  end

  def run do
    jobs = [
      {"Jason.decode! + Base.decode64!", &baseline/1},
      {"Jason.decode! with extract",
       fn frame -> Jason.decode!(frame, extract: ["media", "payload"], decode: :base64) end},
      {"Jason.extract!",
       fn frame -> Jason.extract!(frame, ["media", "payload"], decode: :base64) end}
    ]

    jobs =
      if Code.ensure_loaded?(OriginalJason) do
        decode = Function.capture(OriginalJason, :decode!, 1)

        [
          {"Upstream Jason + Base.decode64!",
           fn frame -> Base.decode64!(decode.(frame)["media"]["payload"]) end}
          | jobs
        ]
      else
        jobs
      end

    jobs =
      if Code.ensure_loaded?(Jason.Media) do
        jobs ++ [{"Jason.Media", Function.capture(Jason.Media, :decode_payload!, 1)}]
      else
        jobs
      end

    jobs =
      if System.get_env("RAW") == "1" do
        jobs ++
          [
            {"Direct NIF", fn frame -> Jason.Native.extract_pair(frame, "media", "payload") end}
          ]
      else
        jobs
      end

    for {name, frames} <- MediaInputs.cases() do
      for frame <- frames do
        expected = baseline(frame)
        for {_, f} <- jobs, do: ^expected = f.(frame)
      end

      IO.puts("#{name} (#{length(frames)} frames)")

      samples =
        for round <- 1..9 do
          for {label, f} <- if(rem(round, 2) == 0, do: jobs, else: Enum.reverse(jobs)),
              into: %{} do
            :erlang.garbage_collect()
            loops = div(102_400, length(frames))
            {us, _} = :timer.tc(fn -> repeat(frames, f, loops) end)
            {label, us * 1000 / (loops * length(frames))}
          end
        end

      for {label, _} <- jobs do
        median = samples |> Enum.map(&Map.fetch!(&1, label)) |> Enum.sort() |> Enum.at(4)
        IO.puts("#{label} #{Float.round(median, 1)} ns/frame")
      end
    end
  end

  defp repeat(_, _, 0), do: :ok

  defp repeat(frames, f, count) do
    Enum.each(frames, f)
    repeat(frames, f, count - 1)
  end
end

PayloadBench.run()
