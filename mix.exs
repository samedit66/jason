defmodule Jason.Mixfile do
  use Mix.Project

  @source_url "https://github.com/michalmuskala/jason"
  @version "1.4.5"

  def project() do
    [
      app: :jason,
      compilers: [:jason_native] ++ Mix.compilers(),
      version: @version,
      elixir: "~> 1.4",
      start_permanent: Mix.env() == :prod,
      consolidate_protocols: Mix.env() != :test,
      deps: deps(),
      preferred_cli_env: [docs: :docs],
      dialyzer: dialyzer(),
      description: description(),
      package: package(),
      docs: docs()
    ]
  end

  def application() do
    [
      extra_applications: []
    ]
  end

  defp deps() do
    [
      {:decimal, "~> 1.0 or ~> 2.0 or ~> 3.0", optional: true},
      {:dialyxir, "~> 1.0", only: [:dev, :test], runtime: false},
      {:ex_doc, ">= 0.0.0", only: :dev, runtime: false}
    ] ++ maybe_stream_data()
  end

  defp maybe_stream_data() do
    if Version.match?(System.version(), "~> 1.12") do
      [{:stream_data, "~> 1.0", only: :test}]
    else
      []
    end
  end

  defp dialyzer() do
    [
      plt_add_apps: [:decimal]
    ]
  end

  defp description() do
    """
    JSON parser and generator for Elixir with an optional Rust decoder.
    """
  end

  defp package() do
    [
      files:
        ~w(lib mix.exs README.md CHANGELOG.md LICENSE native/Cargo.toml native/Cargo.lock native/build.rs native/src),
      maintainers: ["Michał Muskała"],
      licenses: ["Apache-2.0"],
      links: %{"GitHub" => @source_url}
    ]
  end

  defp docs() do
    [
      main: "readme",
      name: "Jason",
      source_ref: "v#{@version}",
      canonical: "http://hexdocs.pm/jason",
      source_url: @source_url,
      extras: ["README.md", "CHANGELOG.md", "LICENSE"]
    ]
  end
end

defmodule Mix.Tasks.Compile.JasonNative do
  use Mix.Task.Compiler

  def run(_) do
    dest = Path.join(Mix.Project.app_path(), "priv/jason_native")

    {source, ext} =
      case :os.type() do
        {:unix, :darwin} -> {"libjason_native.dylib", ".so"}
        {:win32, _} -> {"jason_native.dll", ".dll"}
        _ -> {"libjason_native.so", ".so"}
      end

    target = dest <> ext
    cargo = System.find_executable("cargo")

    if System.get_env("JASON_NATIVE") == "0" or is_nil(cargo) do
      File.rm(target)
      {:noop, []}
    else
      args =
        ~w(build --locked --release --manifest-path native/Cargo.toml --target-dir native/target)

      {_, status} =
        System.cmd(cargo, args, into: IO.stream(:stdio, :line), stderr_to_stdout: true)

      if status != 0, do: Mix.raise("Rust build failed. Set JASON_NATIVE=0 for pure Elixir.")

      lib = Path.join("native/target/release", source)

      if Mix.Utils.stale?([lib], [target]) do
        File.mkdir_p!(Path.dirname(target))
        File.cp!(lib, target <> ".tmp")
        File.rename!(target <> ".tmp", target)
        {:ok, []}
      else
        {:noop, []}
      end
    end
  end
end
