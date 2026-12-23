{
  description = "zfsui development environment";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # keep-sorted start block=yes
    flake-parts = {
      url = "github:hercules-ci/flake-parts";
      inputs.nixpkgs-lib.follows = "nixpkgs";
    };
    treefmt-nix = {
      url = "github:numtide/treefmt-nix";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    # keep-sorted end
  };

  outputs = inputs:
    inputs.flake-parts.lib.mkFlake {inherit inputs;} {
      imports = [inputs.treefmt-nix.flakeModule];
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];

      perSystem = {
        config,
        pkgs,
        ...
      }: {
        treefmt = {
          projectRootFile = "flake.nix";
          programs = {
            # keep-sorted start block=yes
            alejandra.enable = true;
            deadnix.enable = true;
            just.enable = true;
            keep-sorted.enable = true;
            prettier.enable = true;
            ruff-check.enable = true;
            ruff-format.enable = true;
            rustfmt.enable = true;
            shellcheck.enable = true;
            shfmt = {
              enable = true;
              indent_size = 4;
            };
            statix.enable = true;
            # keep-sorted end
          };
          settings = {
            # Fixes first, then their formatting.
            formatter = {
              ruff-check.priority = 1;
              ruff-format.priority = 2;
            };
            global.excludes = [
              "*.lock"
              ".envrc"
              # Kept byte for byte; see the README there.
              "crates/zfsui/static/vendor/**"
              "target/**"
            ];
          };
        };

        devShells.default = pkgs.mkShell {
          # Linked by the PAM binding (ADR 0014).
          buildInputs = [pkgs.pam];
          # cargo-llvm-cov needs the LLVM that rustc was built with.
          env = {
            LLVM_COV = "${pkgs.rustc.llvmPackages.llvm}/bin/llvm-cov";
            LLVM_PROFDATA = "${pkgs.rustc.llvmPackages.llvm}/bin/llvm-profdata";
          };
          packages = [
            config.treefmt.build.wrapper
            # keep-sorted start
            pkgs.cargo
            pkgs.cargo-audit
            pkgs.cargo-deny
            pkgs.cargo-llvm-cov
            pkgs.cargo-mutants
            pkgs.cargo-nextest
            pkgs.clippy
            pkgs.git
            pkgs.jq
            pkgs.just
            pkgs.mold
            pkgs.openspec
            pkgs.python3
            pkgs.ruff
            pkgs.rust-analyzer
            pkgs.rustc
            pkgs.rustfmt
            # keep-sorted end
          ];
        };

        # Keep VM and browser downloads out of the default direnv shell.
        devShells.lab = pkgs.mkShell {
          inputsFrom = [config.devShells.default];
          packages = [
            # Only for the isolated OIDC trial in tests/oidc.
            pkgs.keycloak
            pkgs.playwright-test
            pkgs.qemu_kvm
            pkgs.xorriso
          ];
          # One font, so that screenshots match on every machine.
          FONTCONFIG_FILE = pkgs.makeFontsConf {fontDirectories = [pkgs.dejavu_fonts];};
          # Accessibility rules that the browser tests run inside each page (MPL-2.0).
          ZFSUI_AXE = "${pkgs.fetchzip {
            url = "https://registry.npmjs.org/axe-core/-/axe-core-4.11.0.tgz";
            hash = "sha256-T9XZsrwRmLdMYp2TNhjlxH52uxmU4azrbv6jJDhHPO8=";
          }}/axe.min.js";
        };
      };
    };
}
