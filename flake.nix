{
  description = "Arem Lang Flake";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

    flake-utils.url = "github:numtide/flake-utils";

    fenix = {
      url = "github:nix-community/fenix";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    naersk = {
      url = "github:nix-community/naersk";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      flake-utils,
      fenix,
      naersk,
    }:
    flake-utils.lib.eachDefaultSystem (
      system:
      let
        pkgs = import nixpkgs {
          inherit system;
        };

        toolchain = fenix.packages.${system}.latest.toolchain;

        naersk-lib = pkgs.callPackage naersk {
          cargo = toolchain;
          rustc = toolchain;
        };

        rawTools = naersk-lib.buildPackage {
          pname = "arem";
          src = pkgs.lib.cleanSourceWith {
            src = ./.;
            filter = path: type: pkgs.lib.cleanSourceFilter path type
              && !(type == "directory" && baseNameOf path == "target");
          };
          cargoBuildOptions = opts: opts ++ [ "--workspace" ];
        };

        toolNames = [ "aremc" "aremgo" "aremfmt" "aremlsp" "aremdoc" ];
        tools = pkgs.runCommand "arem-tools" {
          nativeBuildInputs = [ pkgs.makeWrapper ];
          meta.mainProgram = "aremgo";
        } ''
          mkdir -p "$out/bin"
          for name in aremc aremfmt aremdoc; do
            ln -s "${rawTools}/bin/$name" "$out/bin/$name"
          done
          for name in aremgo aremlsp; do
            makeWrapper "${rawTools}/bin/$name" "$out/bin/$name" \
              --prefix PATH : ${pkgs.lib.makeBinPath [ toolchain pkgs.stdenv.cc pkgs.git ]}
          done
        '';

        # Run Aremgo offline. Its embedded Std vendor snapshot covers bundled
        # dependencies; projects can supply more through their Cargo config.
        buildAremPackage =
          args@{
            pname,
            src,
            package ? pname,
            nativeBuildInputs ? [ ],
            ...
          }:
          let
            quotedPackage = pkgs.lib.escapeShellArg package;
          in
          pkgs.stdenv.mkDerivation ({
            inherit pname src;
            strictDeps = true;
            buildPhase = ''
              runHook preBuild
              CARGO_NET_OFFLINE=true aremgo build --release -p ${quotedPackage}
              runHook postBuild
            '';
            installPhase = ''
              runHook preInstall
              install -Dm755 "target/aremgo/build/release/"${quotedPackage} "$out/bin/"${quotedPackage}
              runHook postInstall
            '';
            meta.mainProgram = package;
          } // builtins.removeAttrs args [ "package" "nativeBuildInputs" ] // {
            nativeBuildInputs = [ tools ] ++ nativeBuildInputs;
          });
      in
      {
        packages = pkgs.lib.genAttrs toolNames (name:
          pkgs.runCommand name { meta.mainProgram = name; } ''
            mkdir -p "$out/bin"
            ln -s "${tools}/bin/${name}" "$out/bin/${name}"
          ''
        ) // {
          inherit tools;
          default = tools;
          rustToolchain = toolchain;
        };

        lib = { inherit buildAremPackage; };

        devShells.arem = pkgs.mkShell {
          packages = [ tools toolchain pkgs.git ];
        };

        devShells.default = pkgs.mkShell {
          packages = with pkgs; [
            # Rust
            toolchain
            rust-analyzer

            # Development
            git
            gnumake
            tree-sitter
          ];

          RUST_SRC_PATH = "${toolchain}/lib/rustlib/src/rust/library";
        };
      }
    );
}
