defmodule Jason.Template do
  @moduledoc """
  Compile a decoder for a recurring JSON layout with variable string fields.
  """

  @doc ~S"""
  Returns a function with the same result as `Jason.decode/1`. Each `"?"`
  value in the literal template matches one JSON string. Other bytes, including
  whitespace and field order, must match for the fast path. All other inputs
  go through Jason's general decoder.

      iex> require Jason.Template
      iex> decode = Jason.Template.decoder(~S({"id":"?","type":"message"}))
      iex> decode.(~S({"id":"12","type":"message"}))
      {:ok, %{"id" => "12", "type" => "message"}}
  """
  defmacro decoder(template) do
    json = Macro.expand(template, __CALLER__)

    unless is_binary(json) and byte_size(json) <= 8192 and not String.contains?(json, "\\") do
      raise ArgumentError, "expected a literal JSON template up to 8192 bytes without escapes"
    end

    parts = :binary.split(json, ~s("?"), [:global])
    args = Macro.generate_arguments(length(parts) - 1, __MODULE__)
    {result, remaining} = build(Jason.decode!(json, objects: :ordered_objects), args)

    if args == [] or remaining != [] do
      raise ArgumentError, ~s(use "?" as a string value placeholder only)
    end

    pattern = for part <- parts, into: "", do: <<byte_size(part)::16, part::binary>>

    quote do
      fn input ->
        case Jason.Template.match(input, unquote(pattern)) do
          unquote(Enum.reverse(args)) -> {:ok, unquote(result)}
          :fallback -> Jason.decode(input)
        end
      end
    end
  end

  @doc false
  def match(input, pattern) when is_binary(input) do
    Jason.Native.match_strings(input, pattern)
  catch
    :error, :nif_not_loaded -> :fallback
  end

  def match(_, _), do: :fallback

  defp build("?", [arg | args]), do: {arg, args}

  defp build(%Jason.OrderedObject{values: pairs}, args) do
    if length(pairs) != map_size(Map.new(pairs)),
      do: raise(ArgumentError, "duplicate template key")

    {fields, args} =
      Enum.map_reduce(pairs, args, fn {key, value}, rest ->
        {ast, rest} = build(value, rest)
        {{key, ast}, rest}
      end)

    {{:%{}, [], fields}, args}
  end

  defp build(list, args) when is_list(list), do: Enum.map_reduce(list, args, &build/2)
  defp build(value, args), do: {value, args}
end
