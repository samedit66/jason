defmodule Jason.ExtractTest do
  use ExUnit.Case, async: true

  @path ["media", "payload"]

  @frame File.read!(Path.expand("../bench/data/media.json", __DIR__))
  @compact String.replace(@frame, ~r/\s+/, "")
  @payload Jason.decode!(@frame)["media"]["payload"]

  test "the standard decoder supports extraction without changing full decoding" do
    expected = Base.decode64!(@payload)
    assert Jason.decode!(@frame, extract: @path, decode: :base64) == expected
    assert {:ok, ^expected} = Jason.decode([@frame], decode: :base64, extract: @path)
    assert Jason.decode!(@frame, extract: @path) == @payload
    assert {:ok, nil} = Jason.decode(~s({"a":[null]}), extract: ["a", 0])
    assert Jason.decode!(@frame, extract: []) == Jason.decode!(@frame)
    assert {:error, %Jason.DecodeError{}} = Jason.decode(@frame <> "!", extract: @path)

    for opts <- [
          [extract: ["missing"]],
          [decode: :base64],
          [extract: @path, decode: :hex],
          [keys: :atoms, extract: @path],
          [extract: @path, keys: :atoms]
        ] do
      assert {:error, %ArgumentError{}} = Jason.decode(@frame, opts)
      assert_raise ArgumentError, fn -> Jason.decode!(@frame, opts) end
    end
  end

  test "interleaved lengths, colliding slots and all last-quartet bytes" do
    for size <- 159..161, pos <- 0..3, byte <- 0..255 do
      bytes = :binary.copy(<<size>>, size)
      text = Base.encode64(bytes)
      {left, <<_, right::binary>>} = :erlang.split_binary(text, byte_size(text) - 4 + pos)
      changed = <<left::binary, byte, right::binary>>
      frame = String.replace(@compact, @payload, text)
      assert Jason.extract!(frame, @path, decode: :base64) == bytes
      candidate = String.replace(frame, text, changed)

      case Jason.decode(candidate) do
        {:ok, %{"media" => %{"payload" => value}}} ->
          case Base.decode64(value) do
            {:ok, decoded} ->
              assert Jason.extract!(candidate, @path, decode: :base64) == decoded

            :error ->
              assert {:error, %ArgumentError{}} = Jason.extract(candidate, @path, decode: :base64)
          end

        {:error, error} ->
          assert {:error, ^error} = Jason.extract(candidate, @path, decode: :base64)
      end
    end

    for n <- 0..23 do
      frame = String.duplicate(" ", n) <> @compact
      assert Jason.extract!(frame, @path, decode: :base64) == Base.decode64!(@payload)
      bad = String.replace(frame, "inbound", "inbo\nud")
      assert {:error, %Jason.DecodeError{}} = Jason.extract(bad, @path, decode: :base64)
    end
  end

  test "matches the two-step decoder for both layouts, iodata and changing payloads" do
    for frame <- [@frame, @compact, [@compact], String.replace(@compact, "inbound", "outbound")] do
      expected = Base.decode64!(Jason.decode!(frame)["media"]["payload"])
      assert byte_size(expected) == 160
      assert {:ok, ^expected} = Jason.extract(frame, @path, decode: :base64)
    end

    for size <- Enum.to_list(0..257) ++ [1024, 6144, 10000] do
      bytes = :binary.copy(<<0, 1, 252, 253, 254, 255>>, div(size, 6) + 1) |> binary_part(0, size)
      frame = String.replace(@compact, @payload, Base.encode64(bytes))
      assert Jason.extract!(frame, @path, decode: :base64) == bytes
    end
  end

  test "decoded binaries survive later calls, process exit and garbage collection" do
    tasks =
      for producer <- 1..8 do
        Task.async(fn ->
          for i <- 1..128 do
            size = Enum.at([64, 65, 66, 159, 160, 161, 511, 512, 513], rem(i, 9))
            bytes = binary_part(:binary.copy(<<producer, i>>, size), 0, size)
            frame = String.replace(@compact, @payload, Base.encode64(bytes))
            result = Jason.extract!(frame, @path, decode: :base64)
            {bytes, result}
          end
        end)
      end

    results = Enum.flat_map(tasks, &Task.await/1)
    :erlang.garbage_collect()

    for {bytes, result} <- results do
      assert result === bytes
      assert Base.encode64(result) == Base.encode64(bytes)
    end
  end

  test "selects the exact path and respects escaping, padding and duplicate keys" do
    for frame <- [
          ~S({"payload":"YWJj","media":{"payload":"ZA=="},"extra":"x"}),
          ~S({"m\u0065dia":{"p\u0061yload":"\u005aA=="}}),
          ~S({"media":{"payload":"\/w=="}}),
          ~S({"media":{"payload":"Zh=="}}),
          ~S({"media":{"payload":"AAB="}}),
          ~S({"media":{"payload":"YQ==","payload":"Yg=="}}),
          ~S({"media":{"payload":"YQ=="},"media":{"payload":"Yg=="}}),
          ~S({"media":{"payload":"YQ==","timestamp":42},"other":[1,true]})
        ] do
      assert Jason.extract!(frame, @path, decode: :base64) ==
               Base.decode64!(Jason.decode!(frame)["media"]["payload"])
    end
  end

  test "invalid metadata or trailing input still causes a JSON error" do
    for frame <- [
          @compact <> "!",
          String.replace(@compact, "MZ", <<255, 255>>),
          String.replace(@compact, "inbound", ~S(\k)),
          ~S({"media":{"payload":"YQ=="},"extra":"\ud800"}),
          ~S({"media":{"payload":"YQ=="},"extra":1e999}),
          ~S({"media":{"payload":"?"},})
        ] do
      assert {:error, %Jason.DecodeError{} = error} = Jason.decode(frame)
      assert {:error, ^error} = Jason.extract(frame, @path, decode: :base64)
    end
  end

  test "invalid Base64 has the same exception as Base.decode64!" do
    for text <- [
          "A",
          "Zg",
          "AA=A",
          "====",
          "AA-_",
          "Z g=",
          "YQ==\n",
          String.duplicate("x", 215) <> "!"
        ] do
      frame = Jason.encode!(%{"media" => %{"payload" => text}})
      error = assert_raise ArgumentError, fn -> Base.decode64!(text) end
      assert {:error, ^error} = Jason.extract(frame, @path, decode: :base64)
      assert_raise ArgumentError, fn -> Jason.extract!(frame, @path, decode: :base64) end
    end
  end

  test "a missing or non-string payload is rejected" do
    for frame <- ["null", "[]", "{}", ~S({"media":{"payload":5}}), ~S({"payload":"YQ=="})] do
      assert {:error, %ArgumentError{}} = Jason.extract(frame, @path, decode: :base64)
    end
  end

  test "handles objects, arrays, root selection and explicit null" do
    input = ~S({"items":[null,{"bytes":"SGk=","value":3.5,"flag":false}],"":[1,2]})
    assert Jason.extract!(input, []) === Jason.decode!(input)
    assert Jason.extract!(input, ["items", 1]) === Enum.at(Jason.decode!(input)["items"], 1)
    assert {:ok, nil} = Jason.extract(input, ["items", 0])
    assert false == Jason.extract!(input, ["items", 1, "flag"])
    assert 3.5 == Jason.extract!(input, ["items", 1, "value"])
    assert [1, 2] = Jason.extract!(input, [""])
    assert "SGk=" = Jason.extract!(input, ["items", 1, "bytes"])
    assert "Hi" = Jason.extract!(input, ["items", 1, "bytes"], decode: :base64)
    assert "Hi" = Jason.extract!(~S("SGk="), [], decode: :base64)
    assert "Hi" = Jason.extract!([~S([["SGk="]])], [0, 0], decode: :base64)
    deep = String.duplicate("[", 100) <> ~S("x") <> String.duplicate("]", 100)
    assert "x" = Jason.extract!(deep, List.duplicate(0, 100))
  end

  test "invalid paths and unsupported options raise or return argument errors" do
    for path <- [
          nil,
          "items",
          [:items],
          ["missing"],
          ["items", -1],
          ["items", 1],
          ["items", "0"],
          ["items", 0, "a"]
        ] do
      input = ~S({"items":[null]})
      assert {:error, %ArgumentError{}} = Jason.extract(input, path)
      assert_raise ArgumentError, fn -> Jason.extract!(input, path) end
    end

    assert {:error, %ArgumentError{}} = Jason.extract("{}", [], decode: :hex)
    assert {:error, %ArgumentError{}} = Jason.extract("{}", [], decode: :base64)
  end

  test "equal-length documents never reuse a previous path or value" do
    a = ~S({"x":{"a":"YQ==","b":"Yg=="},"extra":"ABC"})
    b = ~S({"x":{"b":"ZA==","a":"Yw=="},"extra":"DEF"})

    for _ <- 1..5 do
      assert "a" = Jason.extract!(a, ["x", "a"], decode: :base64)
      assert "c" = Jason.extract!(b, ["x", "a"], decode: :base64)
      assert "d" = Jason.extract!(b, ["x", "b"], decode: :base64)
      assert "b" = Jason.extract!(a, ["x", "b"], decode: :base64)
    end
  end

  test "changing any byte of a previously valid document preserves validation" do
    frame = ~S({"d":{"data":"YWJj"},"v":"AXy","z":"1"})
    path = ["d", "data"]

    for i <- 0..(byte_size(frame) - 1), byte <- [0, 9, 32, 34, 47, 61, 65, 92, 123, 128, 255] do
      assert "abc" = Jason.extract!(frame, path, decode: :base64)
      {left, <<_, right::binary>>} = :erlang.split_binary(frame, i)
      changed = <<left::binary, byte, right::binary>>
      result = Jason.extract(changed, path, decode: :base64)

      case Jason.decode(changed) do
        {:ok, %{"d" => %{"data" => text}}} when is_binary(text) ->
          case Base.decode64(text) do
            {:ok, bytes} -> assert result == {:ok, bytes}
            :error -> assert {:error, %ArgumentError{}} = result
          end

        {:ok, _} ->
          assert {:error, %ArgumentError{}} = result

        {:error, error} ->
          assert result == {:error, error}
      end
    end
  end

  test "cached Base64 validates every vector lane, the last quartet and both JSON boundaries" do
    for size <- [66, 67, 68, 69, 95, 96, 97, 143, 144, 145, 160, 508, 509, 510, 511] do
      bytes = for i <- 1..size, into: <<>>, do: <<i * 73>>
      text = Base.encode64(bytes)
      frame = String.replace(@compact, @payload, text)
      for _ <- 1..2, do: assert(Jason.extract!(frame, @path, decode: :base64) === bytes)

      for index <- [0, 15, 16, 31, 32, 63, 64, byte_size(text) - 5, byte_size(text) - 1] do
        {prefix, <<_, suffix::binary>>} = :erlang.split_binary(text, index)
        invalid = String.replace(frame, text, prefix <> "!" <> suffix)
        assert {:error, %ArgumentError{}} = Jason.extract(invalid, @path, decode: :base64)
      end

      for invalid <- [
            String.replace(frame, "inbound", "inbo\nud"),
            String.replace(frame, "MZ", "M\n")
          ] do
        assert {:error, %Jason.DecodeError{}} = Jason.extract(invalid, @path, decode: :base64)
      end
    end
  end

  test "overlapping short key comparisons keep distinct paths separate" do
    for n <- 3..9, i <- 0..(n - 1) do
      key = String.duplicate("a", n)
      other = String.duplicate("a", i) <> "b" <> String.duplicate("a", n - i - 1)
      frame = Jason.encode!(%{key => %{key => @payload}})
      assert Jason.extract!(frame, [key, key], decode: :base64) == Base.decode64!(@payload)

      for path <- [[other, key], [key, other]] do
        assert {:error, %ArgumentError{}} = Jason.extract(frame, path, decode: :base64)
      end
    end
  end

  test "changing token lengths keep both sides of the document validated" do
    path = ["x", "y"]

    for size <- [48, 49, 160, 50, 128, 64, 0, 500, 700] do
      bytes = :binary.copy(<<255>>, size)
      text = Base.encode64(bytes)
      frame = ~s({"x":{"y":"#{text}"},"tail":"ok"})
      assert ^bytes = Jason.extract!(frame, path, decode: :base64)

      assert {:error, %ArgumentError{}} =
               Jason.extract(String.replace(frame, "x", "z"), path, decode: :base64)

      assert {:error, %Jason.DecodeError{}} =
               Jason.extract(:binary.replace(frame, "ok", <<255, 0>>), path, decode: :base64)

      assert {:error, %Jason.DecodeError{}} =
               Jason.extract(binary_part(frame, 0, byte_size(frame) - 1), path, decode: :base64)

      assert {:error, %ArgumentError{}} =
               Jason.extract(~s({"x":{"y":"!#{text}"},"tail":"ok"}), path, decode: :base64)
    end
  end

  if System.get_env("JASON_NATIVE") != "0" and not is_nil(System.find_executable("cargo")) do
    test "native extraction builds selected subtrees and validates later siblings" do
      for value <- [nil, false, 12, 1.5, [1, %{"a" => "x"}], %{"b" => [true, nil]}] do
        frame = Jason.encode!([0, value, 2])
        assert value === Jason.Native.extract(frame, [1], false, 1024)
      end

      for frame <- [~S({"x":[1],"y":1e999}), ~S({"x":{},"x":1}), ~S({"x":[],"y":})] do
        assert :fallback = Jason.Native.extract(frame, ["x"], false, 1024)
      end
    end

    test "normal scheduler NIFs reject invalid argument types" do
      assert_raise ArgumentError, fn -> Jason.Native.extract_pair(:bad, "a", "b") end
      assert_raise ArgumentError, fn -> Jason.Native.extract("[]", [], true, -1) end
      assert_raise ArgumentError, fn -> Jason.Native.small(:bad, false, :strings, :maps, 1024) end
      assert_raise ArgumentError, fn -> Jason.Native.match_strings("", nil) end
    end

    test "native paths return bytes directly, with no Elixir fallback" do
      for frame <- [@frame, @compact, ~S({"media":{"payload":"\/w=="}})] do
        assert Jason.Native.extract_pair(frame, "media", "payload") ==
                 Base.decode64!(Jason.decode!(frame)["media"]["payload"])
      end

      assert "Hi" = Jason.Native.extract(~S([3,{"x":"SGk="}]), [1, "x"], true, 1024)
      assert "SGk=" = Jason.Native.extract(~S([3,{"x":"SGk="}]), [1, "x"], false, 1024)
      frame = String.duplicate(" ", 8192) <> @compact
      assert :fallback = Jason.Native.extract_pair(frame, "media", "payload")
      assert Jason.Native.extract_large(frame, @path, true, 1024) == Base.decode64!(@payload)
    end
  end
end
