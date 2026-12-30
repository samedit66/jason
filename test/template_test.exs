defmodule Jason.TemplateTest do
  use ExUnit.Case, async: true
  require Jason.Template
  doctest Jason.Template

  test "media frames preserve all fields, including a referenced payload" do
    decoder =
      Jason.Template.decoder(
        ~S({"event":"media","sequenceNumber":"?","media":{"track":"inbound","chunk":"?","timestamp":"?","payload":"?"},"streamSid":"?"})
      )

    sample = File.read!(Path.expand("../bench/data/media.json", __DIR__))
    compact = String.replace(sample, ~r/\s+/, "")

    for input <- [sample, compact, String.replace(compact, "inbound", "outbound"), [compact]] do
      assert decoder.(input) === Jason.decode(input)
    end

    {:ok, %{"media" => %{"payload" => payload}}} = decoder.(compact)
    assert byte_size(payload) == 216
    assert :binary.referenced_byte_size(payload) == byte_size(compact)
  end

  test "captures variable lengths and escapes, including strings inside arrays" do
    decode = Jason.Template.decoder(~S(["?",{"field":"?","fixed":1},true,"?"]))

    for s <- ["", "x", "\n", ~S(\u0000), String.duplicate("💡", 256), String.duplicate("a", 9000)] do
      input = Jason.encode!([s, %{"field" => s <> "x", "fixed" => 1}, true, "end"])
      assert decode.(input) === Jason.decode(input)
    end

    input = ~S(["\ud834\udd1e",{"field":"\"","fixed":1},true,"\u0000"])
    assert decode.(input) === Jason.decode(input)
  end

  test "shape changes and invalid bytes preserve general decoder results" do
    decode = Jason.Template.decoder(~S({"x":"?"}))

    for input <- [
          ~S({"x":"a","x":"b"}),
          ~S({"x":null}),
          ~S({"x":"a"}x),
          ~S({"x":"\ud800"}),
          ~S({"x":"\k"}),
          ~S({"x":"a),
          <<(~S({"x":"))::binary, 255, ~S("})::binary>>
        ] do
      assert decode.(input) === Jason.decode(input)
    end
  end

  if System.get_env("JASON_NATIVE") != "0" and not is_nil(System.find_executable("cargo")) do
    test "native matcher rejects malformed patterns and validates all captured strings" do
      pattern = <<1::16, ?[, 1::16, ?,, 1::16, ?]>>
      assert ["β", "a"] = Jason.Template.match(~S(["a","β"]), pattern)
      assert :fallback = Jason.Template.match(~S(["a","β"]x), pattern)
      assert :fallback = Jason.Template.match(~S(["a","\k"]), pattern)
      assert :fallback = Jason.Template.match("[]", <<100::16, ?[>>)
    end
  end
end
