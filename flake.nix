{
  description = "Fast, lightweight clipboard manager for Wayland";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      lib = nixpkgs.lib;
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = f: lib.genAttrs systems (system: f system nixpkgs.legacyPackages.${system});
      clipargoPackages = pkgs: rec {
        clipargo = pkgs.callPackage ./dist/nix/package.nix { };
        clipargo-cli = clipargo.override { cliOnly = true; };
      };
    in
    {
      packages = forAllSystems (
        system: pkgs: clipargoPackages pkgs // { default = self.packages.${system}.clipargo; }
      );

      overlays.default = final: _prev: clipargoPackages final;

      checks = forAllSystems (
        system: pkgs: {
          vm-test = import ./dist/nix/tests/vm-test.nix {
            inherit pkgs;
            inherit (self.packages.${system}) clipargo;
          };
        }
      );

      devShells = forAllSystems (
        system: pkgs: {
          default = pkgs.mkShell {
            # cargo, rustc, pkg-config and the GTK libraries from the package's own inputs
            inputsFrom = [ self.packages.${system}.clipargo ];
            packages = with pkgs; [
              clippy
              rustfmt
              rust-analyzer
            ];
          };
        }
      );

      formatter = forAllSystems (_system: pkgs: pkgs.nixfmt-tree);
    };
}
