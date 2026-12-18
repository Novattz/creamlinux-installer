{
  lib,
  pkgs,
  makeRustPlatform,
  runCommand,
  pkg-config,
  fontconfig,
  freetype,
  expat,
  aws-lc,
  zlib,
  libxkbcommon,
  xorg,
  wayland,
  vulkan-loader,
  libGL,
}:
let
  # gpui needs the Rust pinned in rust-toolchain.toml, usually newer than nixpkgs' own.
  rustOverlay = builtins.fetchGit {
    url = "https://github.com/oxalica/rust-overlay";
    rev = lib.fileContents ./packaging/rust-overlay.rev;
  };
  rust = (pkgs.extend (import rustOverlay)).rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
  rustPlatform = makeRustPlatform {
    cargo = rust;
    rustc = rust;
  };
  # The app uses piece-native by path from ../placeholder/piece-native, so the source tree is
  # laid out the same way. The Pro icons are private, this build uses the free ones.
  pieceNative = builtins.fetchGit {
    url = "https://github.com/smol-org/piece-native";
    rev = lib.fileContents ./packaging/piece-native.rev;
  };
  app = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [
      ./Cargo.toml
      ./Cargo.lock
      ./app
      ./crates
      ./packaging
    ];
  };
  src = runCommand "creamlinux-src" { } ''
    mkdir -p $out/placeholder
    cp -r ${app} $out/creamlinux
    cp -r ${pieceNative} $out/placeholder/piece-native
    chmod -R u+w $out
  '';
  # gpui loads these at runtime instead of linking them.
  runtimeLibs = [
    vulkan-loader
    wayland
    libGL
    libxkbcommon
    xorg.libX11
    xorg.libxcb
  ];
in
rustPlatform.buildRustPackage {
  pname = "creamlinux";
  version = (lib.importTOML ./Cargo.toml).workspace.package.version;
  inherit src;
  sourceRoot = "creamlinux-src/creamlinux";

  cargoLock = {
    lockFile = ./Cargo.lock;
    # gpui comes from git, pinned by rev in Cargo.lock.
    allowBuiltinFetchGit = true;
  };

  postPatch = ''
    substituteInPlace Cargo.toml --replace-fail ', features = ["pro-icons"]' ""
  '';

  cargoBuildFlags = [
    "-p"
    "creamlinux"
  ];

  nativeBuildInputs = [ pkg-config ];
  buildInputs = [
    # rustls' crypto. nixpkgs builds aws-lc-sys against the system library.
    aws-lc
    fontconfig
    freetype
    expat
    zlib
  ]
  ++ runtimeLibs;

  postInstall = ''
    install -Dm644 packaging/dev.tickbase.creamlinux.desktop -t $out/share/applications
    install -Dm644 packaging/creamlinux.png $out/share/icons/hicolor/256x256/apps/creamlinux.png
  '';

  postFixup = ''
    patchelf --add-rpath ${lib.makeLibraryPath runtimeLibs} $out/bin/creamlinux
  '';

  meta = {
    description = "Installs DLC unlockers into Steam games on Linux";
    homepage = "https://github.com/Novattz/creamlinux-installer";
    license = lib.licenses.mit;
    platforms = lib.platforms.linux;
    mainProgram = "creamlinux";
  };
}
