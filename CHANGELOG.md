## [2.0.0] - 18-12-2026

> CreamLinux 2.0.0 is a complete rewrite of the application in Rust and GPUI, replacing Tauri and React. The main goals of this rewrite were to reduce resource usage, improve responsiveness and make managing your games easier. This also removes the dependency on WebKitGTK, along with the NVIDIA workaround some users needed.

### Added

#### Library and navigation
- Redesigned game library with cover art from Steam's local cache, filters for Unlocked, Updates and Problems, and adjustable cover sizes
- A page for each game with its DLCs next to the unlocker details, and a cover rail for switching games without going back to the library
- Search from anywhere with Ctrl K
- Keyboard shortcuts: Esc to go back, Up and Down for the previous and next game, Ctrl B for the cover rail and Ctrl S for settings
- Games left with an unlocker for the wrong build, after switching between native and Proton, are listed under Problems

#### DLC management
- DLC changes are saved as you toggle them, without reinstalling (`cream_api.ini` for CreamLinux, `smoke.config.zon` for Smoke)
- Added the ability to add a DLC by its ID when Steam's list is missing it
- Switches for Smoke's logging and inventory items

#### Unlockers and updates
- Smoke hook mode for native Linux games, loaded through an `LD_PRELOAD` launch option. Game files stay untouched, so it keeps working after game updates
- Choose which DLL Smoke's hook mode uses in Proton games instead of relying on the automatic pick ([#156](https://github.com/Novattz/creamlinux-installer/issues/156), based on [#157](https://github.com/Novattz/creamlinux-installer/pull/157) by @Faris-Faiz). Changing the DLL on an installed game keeps its settings. If the game ships its own copy of that DLL, it's backed up as `<dll>.creamlinux-orig` after you confirm, and restored when you uninstall
- Added the ability to undo unlocker removal. Undo reinstalls the same unlocker with the same DLCs
- Community votes next to every install option, and a "Did it work?" prompt on the game page when reporting is enabled
- "Update all" updates every game with an outdated unlocker, one at a time

#### Desktop integration
- CreamLinux adds itself to your application launcher on first launch and keeps the entry pointing to the binary's current location
- Added three icon styles: solid (default), outline and duotone

### Changed
- SmokeAPI is now Smoke, from [acidicoala/smoke](https://github.com/acidicoala/smoke) (v5). The old SmokeAPI repository is archived. SmokeAPI 4 installs are recognized and moved to Smoke 5 when updated, including their settings
- Unlocker updates are no longer installed automatically. Games with an available update appear under Updates with an "Update to X" button
- Replaced installation dialogs with inline controls and progress indicators. The recommended unlocker is the main button, the others are in the menu next to it
- Settings open in a window over the app instead of taking over the page
- DLC lists are cached per game, so a game page shows its list right away. Lists older than a day are refreshed in the background
- Koaloader is only downloaded when a hook mode install needs it
- Settings and reporting preferences from 1.x carry over, and games set up with 1.x are still recognized

### Removed
- The Overview page
- AppImage, .deb and .rpm packages. Releases are a single binary for now

### Known issues
- Epic games are listed but can't be unlocked while ScreamAPI's GitHub repository is disabled

## [1.8.0] - 30-10-2026

### Added
- SmokeAPI hook mode for Proton games. After the votes dialog you can now pick proxy mode (same as before, still the default) or hook mode. Hook mode leaves `steam_api.dll` alone and loads SmokeAPI next to the game exe, either as `version.dll`, `winhttp.dll` or `winmm.dll` if the game imports one of those, or through Koaloader if it doesn't.
- Hook mode shows the `WINEDLLOVERRIDES` launch option you need to set in Steam, and the one to remove again when you uninstall

### Fixed
- A failed unlocker download stopped all the downloads after it. A failed download now gets logged and the rest carry on.
- Reinstalling or auto updating SmokeAPI after a game update overwrote the game's new `steam_api` file and kept the old backup. The backup is now refreshed whenever the current file is the real one
- Native games with `libsteam_api_o.so` more than 3 folders deep didn't show SmokeAPI as installed

### Changed
- The Steam game scan does a lot less disk work, mainly noticeable on hard drives. Each game folder is walked once instead of up to three times, files don't get checked one by one anymore, and each library scans 2 games at a time
- The same Steam library reached through symlinks (`~/.steam/steam`, `~/.steam/root`) is only counted once

### Known issues
- ScreamAPI can't be downloaded while its repo is disabled, so ScreamAPI and Koaloader + ScreamAPI won't install for Epic games unless you already have it cached

## [1.7.1] - 12-07-2026

### Fixed
- AppImage freezing on any interaction past the Overview page (KDE, GNOME, and others, mainly on Arch, Fedora, PikaOS, Bazzite, and Steam Deck). Caused by the WebKitGTK/GTK/GLib stack bundled into the AppImage drifting out of sync with the host system's own. The AppImage no longer bundles that stack at all and relies on the system's libraries instead

## [1.7.0] - 11-07-2026

> A quick word before the changelog: sorry this update took as long as it did. Life, work, and a few other projects got in the way, but it's finally here. This one was mostly about polish, giving the app some life, cleaning up a lot of rough edges, and generally trying to make it feel nicer to use day to day. Between everything in this release, I'm confident enough in where things stand to move this over to the stable channel.
>
> This isn't the end of it, either there's still plenty I want to overhaul, and performance is next on the list since I know the AppImage build has been running laggy for some people.
>
> Thanks for sticking with this project, for the kind words, and for actually using it. I honestly didn't expect to hit 100 stars given how much I still had (and have) left to learn and fix along the way and somehow we're past 300 now. That means a lot.

### Added
- Custom Steam library paths. Add extra folders to scan for Steam games from Settings, for libraries that aren't auto-detected
- Redesigned the whole UI toward a flatter, more minimal look, reworked sidebar, top bar, dialogs, buttons, and game cards to remove gradients, glow shadows, and heavy drop shadows in favor of flat colors and subtle borders
- New Windows/Fluent-style ring spinner
- Overview page: hero totals for Steam/Epic library size, a Native vs Proton composition bar, compact stat chips, a session Recent Activity feed, and a System card showing host OS/CPU/GPU
- Settings page: a Compatibility Reporting toggle (previously only choosable once via the first-launch prompt) and a Danger Zone (reset all settings, clear cached unlocker downloads, open the config folder)
- Refresh buttons on both the Steam and Epic game list headers, next to each list's heading, instead of one global refresh button in the top bar that only ever refreshed the Steam list
- App version/build/repo link moved into a sidebar footer instead of a top bar pill and an Overview section

### Fixed
- Heroic games installed via Flatpak (e.g. on Steam Deck through Discover) were not being detected, since the Epic scanner only checked the native `~/.config/heroic` path and not Flatpak's sandboxed config location
- ScreamAPI's cache would never repair itself when incomplete due to a copy-paste bug that re-downloaded SmokeAPI instead
- ScreamAPI and Koaloader were never checked for updates after the initial download
- The Steam library was scanned twice on every app launch, doubling startup scan time
- The auto-update screen's progress bar jumped straight to 100% instead of showing real download progress
- Two event listeners (game scan startup, Epic game updates) were torn down and re-subscribed far more often than needed, adding unnecessary overhead and a small window where events could be missed
- Installing SmokeAPI on a Proton game via the community-votes confirmation dialog silently skipped the success toast and activity log entry, since that path called the raw installer directly instead of the wrapper that reports the result
- `clear_caches` was a no-op stub that didn't actually clear anything. It now deletes the cached CreamLinux/SmokeAPI/ScreamAPI/Koaloader downloads (report history and the anonymous vote identity are left alone, since those aren't a "cache")
- The Epic Games page was missing the heading separator/spacing the Steam page had
- Epic game cards weren't getting the hover glow effect Steam game cards got
- A dead ternary in the game card's image-fallback logic where both branches were identical

### Changed
- Removed dead code (including an unused utils module), an unused dependency, duplicated Koaloader install logic, and updated Rust packages.
- Merged the SmokeAPI and ScreamAPI settings dialogs into one generic, config-driven settings dialog
- Merged the Steam and Epic unlocker-choice dialogs into one generic dialog
- Removed the unused ReminderDialog component and other dead CSS left over from the old glow/gradient styling

## [1.5.6] - 06-05-2026

### Added
- DLC fetching now uses steamcmd instead of the Steam store API, which was missing DLCs from many games

## [1.5.5] - 30-04-2026

### Added
- Epic Games library scanning via Heroic/Legendary
- ScreamAPI support (Tested and working with SnowRunner)
- Koaloader support (currently not working, fix coming in a future update)

## [1.5.0] - 28-03-2026

### Added
- Anonymous reporting system. Vote on whether CreamLinux or SmokeAPI works for a game
- Opt-in dialog on first launch explaining what is collected and why
- Rating button on game cards (only visible when opted in and an unlocker is installed)
- Community vote display in the unlocker selection dialog and before installing SmokeAPI on Proton games
- Votes track per-unlocker so CreamLinux and SmokeAPI ratings are independent
- Previously submitted votes are stored locally so already-cast buttons are disabled on re-open
- Config now automatically migrates missing fields on update without overwriting existing values
- API source available at https://github.com/Novattz/Lactose/

## [1.4.2] - 13-03-2026

### Added
- Added a dialog so users can manually add DLC's incase they are missing from the steam api

### Fixed
- Fixed an issue where if the libsteam_api.so file is nested too deeply in a game causing the app to not find it.

## [1.4.1] - 18-01-2026

### Added
- Dramatically reduced the time that bitness detection takes to detect game bitness

## [1.4.0] - 17-01-2026

### Added
- Unlocker selection dialog for native games, allowing users to choose between CreamLinux and SmokeAPI
- Game bitness detection

### Fixed
- Cache now validates if expected files are missing.

## [1.3.5] - 09-01-2026

### Changed
- Redesigned conflict detection dialog to show all conflicts at once
- Integrated Steam launch option reminder directly into the conflict dialog

### Fixed
- Improved UX by allowing users to resolve conflicts in any order or defer to later

## [1.3.4] - 03-01-2026

### Added
- Disclaimer dialog explaining that CreamLinux Installer manages DLC IDs, not actual DLC files
- User config stored in `~/.config/creamlinux/config.json`
- **"Don't show again" option**: Users can permanently dismiss the disclaimer via checkbox

## [1.3.3] - 26-12-2025

### Added
- Platform conflict detection
- Automatic removal of incompatible unlocker files when switching between Native/Proton
- Reminder dialog for steam launch options after creamlinux removal
- Conflict dialog to show which game had the conflict

## [1.3.2] - 23-12-2025

### Added
- New dropdown component
- Settings dialog for SmokeAPI configuration
- Update creamlinux config functionality

### Changed
- Adjusted styling for CreamLinux settings dialog

## [1.3.0] - 22-12-2025

### Added
- New icons
- Unlockers are now cached in `~/.cache/creamlinux/` with automatic version management
- Check for new SmokeAPI/CreamLinux versions on every app startup
- Each game gets a `creamlinux.json` manifest tracking installed versions
- Outdated installations automatically sync with latest cached versions

### Changed
- Polished toast notifications alot
- Complete modular rewrite with clear separation of concerns

### Fixed
- Fixed toast message where uninstall actions incorrectly showed success notifications