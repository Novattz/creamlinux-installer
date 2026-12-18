# The release binary, which has the Pro icons. The release workflow updates version and hash.
{
  lib,
  stdenv,
  fetchurl,
  autoPatchelfHook,
  fontconfig,
  freetype,
  expat,
  zlib,
  libxkbcommon,
  xorg,
  wayland,
  vulkan-loader,
  libGL,
}:
let
  version = "2.0.0";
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
stdenv.mkDerivation {
  pname = "creamlinux-bin";
  inherit version;

  src = fetchurl {
    url = "https://github.com/Novattz/creamlinux-installer/releases/download/v${version}/creamlinux-x86_64-linux";
    hash = "sha256-wy7192zxubOnJr41qLVwGwBDO7NXRN7Uv/5vvNL350I=";
  };

  dontUnpack = true;

  nativeBuildInputs = [ autoPatchelfHook ];
  buildInputs = [
    stdenv.cc.cc.lib
    fontconfig
    freetype
    expat
    zlib
    libxkbcommon
    xorg.libxcb
  ];

  installPhase = ''
    runHook preInstall
    install -Dm755 $src $out/bin/creamlinux
    install -Dm644 ${./packaging/dev.tickbase.creamlinux.desktop} -t $out/share/applications
    install -Dm644 ${./packaging/creamlinux.png} $out/share/icons/hicolor/256x256/apps/creamlinux.png
    runHook postInstall
  '';

  postFixup = ''
    patchelf --add-rpath ${lib.makeLibraryPath runtimeLibs} $out/bin/creamlinux
  '';

  meta = {
    description = "Installs DLC unlockers into Steam games on Linux";
    homepage = "https://github.com/Novattz/creamlinux-installer";
    license = lib.licenses.mit;
    platforms = [ "x86_64-linux" ];
    sourceProvenance = [ lib.sourceTypes.binaryNativeCode ];
    mainProgram = "creamlinux";
  };
}
