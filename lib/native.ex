defmodule Jason.Native do
  @moduledoc false
  @on_load :load

  def load do
    path = :filename.join(:code.priv_dir(:jason), ~c"jason_native")

    case :erlang.load_nif(path, 0) do
      :ok -> :ok
      {:error, _} -> :ok
    end
  end

  def extract_pair(_input, _first, _second, _limit), do: :erlang.nif_error(:nif_not_loaded)
  def extract_large(_input, _path, _base64, _limit), do: :erlang.nif_error(:nif_not_loaded)
  def extract(_input, _path, _base64, _limit), do: :erlang.nif_error(:nif_not_loaded)
  def match_strings(_input, _pattern), do: :erlang.nif_error(:nif_not_loaded)
  def small(_input, _copy, _keys, _objects, _limit), do: :erlang.nif_error(:nif_not_loaded)
  def large(_input, _copy, _keys, _objects, _limit), do: :erlang.nif_error(:nif_not_loaded)
end
