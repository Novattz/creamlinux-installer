{
  pkgs ? import <nixpkgs> { },
}:
pkgs.callPackage ./package-bin.nix { }
