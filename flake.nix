{
  description = "Zino development environment";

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
        lib,
        pkgs,
        ...
      }: let
        # The first Cargo that reports unused dependencies. The compiler stays the cached default.
        inherit (pkgs.rustPackages_1_100) cargo;
      in {
        treefmt = {
          projectRootFile = "flake.nix";
          programs = {
            # keep-sorted start block=yes
            actionlint.enable = true;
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
            zizmor.enable = true;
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
              "crates/web/static/vendor/**"
              "target/**"
            ];
          };
        };

        devShells.default = pkgs.mkShell {
          # Linked by the PAM binding (ADR 0014).
          buildInputs = [pkgs.pam];
          # cargo-llvm-cov needs the LLVM that rustc was built with.
          env = {
            LLVM_COV = lib.getExe' pkgs.rustc.llvmPackages.llvm "llvm-cov";
            LLVM_PROFDATA = lib.getExe' pkgs.rustc.llvmPackages.llvm "llvm-profdata";
            # `just notices` reads the licences of the standard library there.
            RUST_SRC_PATH = pkgs.rustPlatform.rustLibSrc;
          };
          packages = [
            config.treefmt.build.wrapper
            # keep-sorted start
            cargo
            pkgs.cargo-deny
            pkgs.cargo-fuzz
            pkgs.cargo-llvm-cov
            pkgs.cargo-mutants
            pkgs.cargo-nextest
            pkgs.clippy
            pkgs.git
            pkgs.git-cliff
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
            # Only for the sign-in through a provider in tests/oidc.
            pkgs.authelia
            pkgs.keycloak
            pkgs.nodejs
            pkgs.openssl
            pkgs.playwright-test
            pkgs.qemu_kvm
            pkgs.xorriso
          ];
          # One font and none of the host, so that screenshots match on every machine.
          FONTCONFIG_FILE = pkgs.makeFontsConf {
            fontDirectories = [pkgs.dejavu_fonts];
            impureFontDirectories = [];
            includes = [
              # Without the file that reads the settings of the user.
              (pkgs.runCommand "fonts-conf.d" {} ''
                mkdir $out
                cp ${pkgs.fontconfig.out}/etc/fonts/conf.d/*.conf $out
                rm $out/50-user.conf
              '')
            ];
          };
          # Accessibility rules that the browser tests run inside each page (MPL-2.0).
          ZINO_AXE = "${pkgs.fetchzip {
            url = "https://registry.npmjs.org/axe-core/-/axe-core-4.11.0.tgz";
            hash = "sha256-T9XZsrwRmLdMYp2TNhjlxH52uxmU4azrbv6jJDhHPO8=";
          }}/axe.min.js";
        };
      };
    };
}
