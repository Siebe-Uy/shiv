{ pkgs, lib, ... }:
let
  isLinux = pkgs.stdenv.hostPlatform.isLinux;
  dlopenLibs = lib.makeLibraryPath (
    lib.optionals isLinux [
      pkgs.wayland
      pkgs.libxkbcommon
      pkgs.fontconfig
      pkgs.vulkan-loader
      pkgs.dbus.lib
    ]
  );
in
{
  cachix.pull = [
    "devenv"
    "nix-community"
    "baxter-society"
  ];

  languages.rust = {
    enable = true;
    toolchainFile = ./rust-toolchain.toml;
  };

  packages =
    [
      pkgs.git
      pkgs.just
      pkgs.cargo-nextest
      pkgs.python3
    ]
    ++ lib.optionals isLinux [
      pkgs.mold
      pkgs.pkg-config
      pkgs.fontconfig
      pkgs.libxkbcommon
      pkgs.wayland
      pkgs.vulkan-loader
      pkgs.zstd
      pkgs.zstd.dev
      pkgs.dbus.lib
    ];

  env = lib.optionalAttrs isLinux {
    ZSTD_SYS_USE_PKG_CONFIG = "1";
    CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS = "-C link-arg=-fuse-ld=mold";
    CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS = "-C link-arg=-fuse-ld=mold";
  };

  enterShell =
    lib.optionalString isLinux ''
      export LD_LIBRARY_PATH="${dlopenLibs}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    ''
    + ''
      echo "shiv $(rustc --version)"
      echo "just ci                         — fmt, clippy, scripts, tests"
      echo "just run                        — launch the app (release)"
    '';

  enterTest = ''
    rustc --version
    just scripts
  '';
}
