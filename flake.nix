{
  description = "Umbra - state-driven plugin daemon for the Umbriel compositor";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs =
    {
      self,
      nixpkgs,
      flake-utils,
      ...
    }:
    {
      homeManagerModules.default = ./nix/home-manager.nix;
    }
    // flake-utils.lib.eachDefaultSystem (
      system:
      let
        pkgs = import nixpkgs { inherit system; };
        umbra = pkgs.rustPlatform.buildRustPackage {
          pname = "umbra";
          version = "0.1.0";
          src = ./.;
          cargoLock.lockFile = ./Cargo.lock;
          nativeBuildInputs = with pkgs; [ pkg-config ];
          buildInputs = with pkgs; [ dbus ];
          meta = {
            description = "State-driven plugin daemon for the Umbriel compositor";
            license = pkgs.lib.licenses.mit;
            mainProgram = "umbra";
          };
        };
      in
      {
        packages.default = umbra;
        devShells.default = pkgs.mkShell {
          inputsFrom = [ umbra ];
        };
      }
    );
}
