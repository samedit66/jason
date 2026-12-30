defmodule Jason.NativeTest do
  use ExUnit.Case, async: true

  @opts %{keys: :strings, strings: :reference, floats: :native, objects: :maps}
  @padding String.duplicate(" ", 128)

  test "matches the original decoder on the full JSONTestSuite above the dispatch threshold" do
    for path <- Path.wildcard("json_test_suite/*.json") do
      input = @padding <> File.read!(path)
      assert Jason.decode(input) === Jason.Decoder.parse_elixir(input, @opts), path
    end
  end

  test "preserves duplicates, numeric boundaries and error details" do
    for json <- [
          ~S({"key":1,"k\u0065y":2}),
          "9223372036854775808",
          "-9223372036854775809",
          String.duplicate("9", 1025),
          "1.7976931348623157e308",
          "1e999",
          "5e-324",
          "-0e1",
          "-0.0",
          "1.e2",
          ~S({"a":[1,2,"\ud800"]}),
          <<?", 255, ?">>,
          "[1,2] trailing"
        ] do
      input = @padding <> json

      assert :erlang.term_to_binary(Jason.decode(input)) ==
               :erlang.term_to_binary(Jason.Decoder.parse_elixir(input, @opts)),
             inspect(json)
    end
  end

  test "custom key conversion runs once and Decimal retains precision" do
    key = fn key -> send(self(), key) end
    input = [@padding, ~S({"k":0.1234567890123456789})]

    assert Jason.decode!(input, keys: key, floats: :decimals) == %{
             "k" => Decimal.new("0.1234567890123456789")
           }

    assert_received "k"
    refute_received "k"
  end

  if System.get_env("JASON_NATIVE") != "0" and not is_nil(System.find_executable("cargo")) do
    test "both NIF entry points decode supported options without fallback" do
      for padding <- [128, 8192],
          keys <- [:strings, :atoms, :atoms!],
          objects <- [:maps, :ordered_objects],
          strings <- [:reference, :copy] do
        opts = %{@opts | keys: keys, objects: objects, strings: strings}

        input =
          String.duplicate(" ", padding) <>
            ~S([{"id":[1,-2.5e3,null,true,false,"\ud834\udd1e",{},[]],"name":{"id":2}},{"id":3}])

        assert {:ok, _} = result = Jason.Decoder.parse_native(input, opts)
        assert result === Jason.Decoder.parse_elixir(input, opts)
      end
    end

    test "nested maps keep key-value associations across sorting and buffer reuse" do
      for width <- [1, 2, 16, 31, 32, 33, 100], objects <- [:maps, :ordered_objects] do
        fields =
          for i <- Enum.reverse(1..width), do: {"key#{i}", [i, %{"z" => i, "a" => -i}, [], %{}]}

        object = Jason.OrderedObject.new(fields)
        input = @padding <> Jason.encode!([0, object, [object, 1], %{"b" => object, "a" => 2}])
        opts = %{@opts | objects: objects}
        assert {:ok, _} = result = Jason.Decoder.parse_native(input, opts)
        assert result === Jason.Decoder.parse_elixir(input, opts)
      end
    end

    test "sort prefixes do not define key equality or change duplicate semantics" do
      json = ~S({"z":1,"abcdefgh2":2,"abcdefgh1":3,"a\u0000":4,"a":5,"":6,"\u03bb":7})
      input = @padding <> json
      assert {:ok, _} = result = Jason.Decoder.parse_native(input, @opts)
      assert result === Jason.Decoder.parse_elixir(input, @opts)

      duplicate = @padding <> ~S({"z":0,"a":1,"b":2,"\u0061":3})
      assert :fallback = Jason.Decoder.parse_native(duplicate, @opts)
      assert Jason.decode!(duplicate) == %{"z" => 0, "a" => 1, "b" => 2}
      opts = %{@opts | objects: :ordered_objects}
      assert {:ok, _} = ordered = Jason.Decoder.parse_native(duplicate, opts)
      assert ordered === Jason.Decoder.parse_elixir(duplicate, opts)
    end

    test "deep nesting uses an explicit stack and large strings honor ownership" do
      deep = String.duplicate("[", 10000) <> "0" <> String.duplicate("]", 10000)
      assert {:ok, _} = Jason.Decoder.parse_native(deep, @opts)
      str = String.duplicate("ü", 100)
      input = Jason.encode!([str, "newline\n" <> str])
      assert {:ok, [borrowed, escaped]} = Jason.Decoder.parse_native(input, @opts)
      assert :binary.referenced_byte_size(borrowed) == byte_size(input)
      assert escaped == "newline\n" <> str
      assert {:ok, [copied, _]} = Jason.Decoder.parse_native(input, %{@opts | strings: :copy})
      assert :binary.referenced_byte_size(copied) == byte_size(str)
    end
  end
end
