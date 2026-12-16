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
      in
      {
        packages.aremc = naersk-lib.buildPackage {
          src = ./.;
          cargoBuildOptions = [ "-p" "aremc" ];
        };
        
        packages.aremgo = naersk-lib.buildPackage {
          src = ./.;
          cargoBuildOptions = [ "-p" "aremgo" ];
        };
        
        packages.aremlsp = naersk-lib.buildPackage {
          src = ./.;
          cargoBuildOptions = [ "-p" "aremlsp" ];
        };

        packages.aremfmt= naersk-lib.buildPackage {
          src = ./.;
          cargoBuildOptions = [ "-p" "aremfmt" ];
        };

        packages.aremdoc = naersk-lib.buildPackage {
          src = ./.;
          cargoBuildOptions = [ "-p" "aremdoc" ];
        };

        devShells.default = pkgs.mkShell {
          packages = with pkgs; [
            # Rust
            toolchain
            rust-analyzer

            # Dependencies
            
            # Development
            git
            gnumake
          ];

          RUST_SRC_PATH = "${toolchain}/lib/rustlib/src/rust/library";
        };
      }
    );
}
