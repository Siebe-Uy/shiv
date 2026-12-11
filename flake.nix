{
  description = "Shiv — a small, native Deadlock mod manager";

  # Binary caches: rust-overlay toolchains come from nix-community and
  # prebuilt Shiv packages come from baxter-society.
  nixConfig = {
    extra-substituters = [
      "https://nix-community.cachix.org"
      "https://baxter-society.cachix.org"
    ];
    extra-trusted-public-keys = [
      "nix-community.cachix.org-1:mB9FSh9qf2dCimDSUo8Zy7bkq5CX+/rkCWyvRCYg3Fs="
      "baxter-society.cachix.org-1:le3uet/jxkgxY3mEnUgG3pr1R9f0UPQ+PmX+jaOsPA4="
    ];
  };

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    { self, nixpkgs, rust-overlay }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "x86_64-darwin"
        "aarch64-darwin"
      ];
      forAllSystems =
        f:
        nixpkgs.lib.genAttrs systems (
          system:
          f (
            import nixpkgs {
              inherit system;
              overlays = [ rust-overlay.overlays.default ];
            }
          )
        );

      toolchain =
        pkgs:
        pkgs.rust-bin.fromRustupToolchainFile "${self}/rust-toolchain.toml";

      rustPlatform =
        pkgs:
        pkgs.makeRustPlatform {
          rustc = toolchain pkgs;
          cargo = toolchain pkgs;
        };

      # What Rune needs to render, and pkg-config so the build scripts
      # find it — on Linux. macOS development needs the toolchain alone.
      # winit dlopens the wayland client library at runtime, so it belongs
      # in buildInputs, not only in the build-time lookup path.
      cargoLock = {
        lockFile = "${self}/Cargo.lock";
        outputHashes = {
          "rune-0.0.1" = "sha256-x2yzdpCGxeV993lMJpLH45u2Z7BQfiQJ/dQSql3fgPc=";
        };
      };
      windowingDeps =
        pkgs:
        nixpkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux (
          with pkgs;
          [
            pkg-config
            fontconfig
            libxkbcommon
            wayland
            vulkan-loader
          ]
        );

      runtimeDeps =
        pkgs:
        nixpkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux (
          with pkgs;
          [
            wayland
            libxkbcommon
            fontconfig.lib
            vulkan-loader
            zstd
            dbus.lib
          ]
        );

      # zstd-sys builds its vendored C in the sandbox and fails there; the
      # crate links the system zstd when told to. zstd.dev carries the
      # libzstd.pc the build script looks up, so it belongs beside
      # pkg-config in the native inputs.
      zstdForPkgConfig =
        pkgs:
        nixpkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux (
          with pkgs;
          [
            pkg-config
            zstd.dev
          ]
        );

      shivPackage =
        pkgs:
        (rustPlatform pkgs).buildRustPackage {
          pname = "shiv";
          version = (pkgs.lib.importTOML "${self}/crates/shiv-rune/Cargo.toml").package.version;

          src = self;
          inherit cargoLock;

          # The install must not hinge on a UI test's environment: the
          # sandbox has no $HOME or runtime dir, and headless/GPU UI tests
          # run on the GitHub CI instead. The workspace tests run in
          # `checks.tests` and on the GitHub CI.
          doCheck = false;

          env = nixpkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
            ZSTD_SYS_USE_PKG_CONFIG = "1";
          };

          # rune-paint's build.rs reads `../rune-render/src/shaders/*.wgsl`, whereas
          # importCargoLock vendors git workspace crates with version suffixes
          # (`rune-render-0.0.1`). Expose the unversioned sibling symlink inside the
          # vendor directory so the sandbox build resolves the WGSL sources.
          postConfigure = ''
            vendor_dir="''${cargoDepsCopy:-cargo-vendor-dir}"
            case "$vendor_dir" in
              /*) ;;
              *) vendor_dir="$NIX_BUILD_TOP/$vendor_dir" ;;
            esac
            if [ -d "$vendor_dir" ] && [ ! -e "$vendor_dir/rune-render" ]; then
              render_dir="$(find "$vendor_dir" -maxdepth 1 \( -type d -o -type l \) -name 'rune-render-*' | head -n 1)"
              test -n "$render_dir" || { echo "missing vendored rune-render dir in $vendor_dir" >&2; exit 1; }
              ln -s "$(basename "$render_dir")" "$vendor_dir/rune-render"
            fi
          '';

          nativeBuildInputs =
            windowingDeps pkgs
            ++ zstdForPkgConfig pkgs
            ++ [
              pkgs.copyDesktopItems
              pkgs.patchelf
            ];
          buildInputs = runtimeDeps pkgs;

          desktopItems = [
            (pkgs.makeDesktopItem {
              name = "io.github.baxter_society.shiv";
              desktopName = "Shiv";
              genericName = "Deadlock Mod Manager";
              comment = "Lean, fast mod manager for Deadlock";
              exec = "shiv";
              icon = "io.github.baxter_society.shiv";
              terminal = false;
              categories = [ "Game" ];
              keywords = [
                "Deadlock"
                "Mods"
                "Valve"
              ];
              startupWMClass = "shiv";
            })
          ];

          postInstall = ''
            install -Dm644 ${self}/packaging/flatpak/io.github.baxter_society.shiv.128.png \
              $out/share/icons/hicolor/128x128/apps/io.github.baxter_society.shiv.png
          '';

          # winit, rune-text, and rfd dlopen libwayland-client, libxkbcommon,
          # libfontconfig, libvulkan, and libdbus-1 at runtime, so nothing links
          # them via DT_NEEDED and automatic RPATH skips them. Use makeLibraryPath
          # (which resolves .lib outputs such as fontconfig.lib) and fail closed
          # if any directory is missing or libfontconfig.so.1 is absent.
          postFixup = ''
            rpaths="${
              pkgs.lib.makeLibraryPath [
                pkgs.wayland
                pkgs.libxkbcommon
                pkgs.fontconfig
                pkgs.vulkan-loader
                pkgs.dbus.lib
              ]
            }"
            found_fontconfig=0
            IFS=: read -ra dirs <<< "$rpaths"
            for d in "''${dirs[@]}"; do
              test -d "$d" || { echo "missing RUNPATH dir: $d" >&2; exit 1; }
              if [ -e "$d/libfontconfig.so.1" ]; then
                found_fontconfig=1
              fi
            done
            test "$found_fontconfig" -eq 1 || { echo "libfontconfig.so.1 missing from RUNPATH: $rpaths" >&2; exit 1; }
            existing="$(patchelf --print-rpath $out/bin/shiv)"
            patchelf --set-rpath "$existing:$rpaths" $out/bin/shiv
          '';

          meta = with pkgs.lib; {
            description = "A small, native mod manager for Deadlock";
            homepage = "https://github.com/baxter-society/shiv";
            license = licenses.gpl3Only;
            mainProgram = "shiv";
            platforms = platforms.linux;
          };
        };
    in
    {
      # The shipped app: Linux only, with a desktop entry and an icon so
      # any desktop that added it lists Shiv in the application menu.
      packages = forAllSystems (
        pkgs:
        nixpkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
          default = shivPackage pkgs;
          shiv = shivPackage pkgs;
        }
      );

      # `nix develop` — the pinned toolchain and the libraries Rune
      # renders with; cargo fetches the rest as usual.
      devShells = forAllSystems (
        pkgs:
        let
          dlopenLibs = pkgs.lib.makeLibraryPath (
            nixpkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [
              pkgs.wayland
              pkgs.libxkbcommon
              pkgs.fontconfig
              pkgs.vulkan-loader
              pkgs.dbus.lib
            ]
          );
        in
        {
          default = pkgs.mkShell {
            packages =
              [
                (toolchain pkgs)
                pkgs.git
                pkgs.just
                pkgs.cargo-nextest
              ]
              ++ windowingDeps pkgs
              ++ zstdForPkgConfig pkgs
              ++ nixpkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [
                pkgs.mold
                pkgs.zstd
                pkgs.dbus.lib
              ];
            env = nixpkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
              ZSTD_SYS_USE_PKG_CONFIG = "1";
            };
            shellHook =
              nixpkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
                export LD_LIBRARY_PATH="${dlopenLibs}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
              ''
              + ''
                echo "shiv $(rustc --version)"
                echo "just ci                         — fmt, clippy, scripts, tests"
                echo "just run                        — launch the app (release)"
              '';
          };
        }
      );

      # `nix flake check` — the package builds, and the workspace tests
      # run beside it as their own derivation.
      checks = forAllSystems (
        pkgs:
        nixpkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
          shiv = shivPackage pkgs;

          # The library, core and API tests: everything that needs no
          # windowing environment. The UI tests run on the GitHub CI,
          # where the environment is a real one.
          tests = (rustPlatform pkgs).buildRustPackage {
            pname = "shiv-tests";
            version = (pkgs.lib.importTOML "${self}/crates/shiv-rune/Cargo.toml").package.version;

            src = self;
            inherit cargoLock;

            env = nixpkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
              ZSTD_SYS_USE_PKG_CONFIG = "1";
            };

            nativeBuildInputs =
              windowingDeps pkgs
              ++ zstdForPkgConfig pkgs
              ++ [ pkgs.python3 ];
            buildInputs = runtimeDeps pkgs;

            doBuild = false;
            doCheck = true;
            cargoTestFlags = [
              "-p"
              "shiv-app"
              "-p"
              "shiv-core"
              "-p"
              "shiv-api"
              "-p"
              "shiv-repair"
              "-p"
              "kv-parser"
              "-p"
              "vpk-parser"
              "-p"
              "vpkmanager"
              "-p"
              "source2-model"
            ];
            installPhase = ''
              touch $out
            '';
          };
        }
      );
    };
}
