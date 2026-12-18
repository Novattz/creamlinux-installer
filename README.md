# CreamLinux

CreamLinux is a desktop app for managing DLC unlockers for Steam games on Linux. It scans your Steam libraries and lets you install, configure, update and remove unlockers for each game.

It supports [CreamLinux](https://github.com/anticitizn/creamlinux) for native Linux games and [Smoke](https://github.com/acidicoala/smoke) (formerly SmokeAPI) for both native games and games running through Proton.

CreamLinux doesn't download DLC files. They need to be present in the game's installation.

![Screenshot](./docs/library.png)

[Download the latest release](https://github.com/Novattz/creamlinux-installer/releases/latest) · [Changelog](CHANGELOG.md) · [Report an issue](https://github.com/Novattz/creamlinux-installer/issues)

## Installation

### Binary

1. Download `creamlinux-x86_64-linux` from the [latest release](https://github.com/Novattz/creamlinux-installer/releases/latest).
2. Make it executable and run it:

   ```sh
   chmod +x creamlinux-x86_64-linux
   ./creamlinux-x86_64-linux
   ```

On first launch, CreamLinux adds itself to your application launcher. It checks for updates at startup. You can install them from **Settings**.

<details>
<summary>NixOS</summary>

Add the package to your NixOS configuration. Both examples build from source with the free icon set.

Without flakes, `builtins.fetchGit` fetches the repository without a hash:

```nix
{ pkgs, ... }:
let
  src = builtins.fetchGit {
    url = "https://github.com/Novattz/creamlinux-installer";
    ref = "main";
    # rev = "...";  # Pin a commit for reproducible builds.
  };
in
{
  environment.systemPackages = [ (import src { inherit pkgs; }) ];
}
```

With flakes, add the repository as an input. `flake.lock` keeps track of the revision for you:

```nix
# flake.nix
inputs.creamlinux = {
  url = "github:Novattz/creamlinux-installer";
  flake = false;
};

# configuration.nix, with inputs passed through specialArgs
environment.systemPackages = [ (import inputs.creamlinux { inherit pkgs; }) ];
```

To use the prebuilt release with the full icon set, import `bin.nix` instead: `import (src + "/bin.nix") { inherit pkgs; }`, or `import "${inputs.creamlinux}/bin.nix" { inherit pkgs; }` with flakes.

CreamLinux doesn't update itself when installed through Nix. Update the input (`nix flake update creamlinux`) or the pinned revision instead.

</details>

<details>
<summary>Build from source</summary>

Install Rust through rustup, along with `pkg-config` and the development packages for Fontconfig, FreeType, xkbcommon, XCB, Wayland and Vulkan. The repository pins the Rust toolchain in `rust-toolchain.toml`.

The commands below check out the same [piece-native](https://github.com/smol-org/piece-native) revision as the release build and disable the private icon set in your local copy of `Cargo.toml`.

```sh
mkdir creamlinux-build && cd creamlinux-build
git clone https://github.com/Novattz/creamlinux-installer.git
git clone https://github.com/smol-org/piece-native.git placeholder/piece-native
cd creamlinux-installer
git -C ../placeholder/piece-native checkout --detach "$(cat packaging/piece-native.rev)"
sed -i '/^piece-native = /s/, features = \["pro-icons"\]//' Cargo.toml
cargo build --release --locked
```

The executable is `target/release/creamlinux`.

</details>

## Troubleshooting

If a game stops working after an update, check its launch options in Steam against the instructions on the game page. If you recently switched between native Linux and Proton, check **Problems** for a mismatched installation.

CreamLinux clears the log each time it starts. **Save a copy before reopening the app** if you need to report a crash. For more detailed logging, start it from a terminal with `RUST_LOG=debug`, for example `RUST_LOG=debug ./creamlinux-x86_64-linux`.

| Default path | Contents |
| --- | --- |
| `~/.config/creamlinux/config.json` | Settings and reporting preferences |
| `~/.cache/creamlinux/` | Downloaded unlockers, cached DLC lists and local reports |
| `~/.cache/creamlinux/creamlinux.log` | Log from the most recent session |
| `creamlinux.json` in a game directory | Installation details for that game |

When [reporting a bug](https://github.com/Novattz/creamlinux-installer/issues), include your CreamLinux version, Linux distribution, the affected game and whether it runs natively or through Proton.

## Credits

- [CreamLinux](https://github.com/anticitizn/creamlinux) by anticitizn, the native unlocker
- [Smoke](https://github.com/acidicoala/smoke) and [Koaloader](https://github.com/acidicoala/Koaloader) by acidicoala
- [GPUI](https://github.com/sonorahq/gpui), the UI framework

## License

MIT, see [LICENSE](LICENSE.md).