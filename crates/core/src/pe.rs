//! Just enough of the Windows PE format to pick a game's exe and the DLL names it imports.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use walkdir::WalkDir;

const MAX_DEPTH: usize = 8;

pub fn is_pe(path: &Path) -> bool {
    let mut magic = [0u8; 2];
    fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut magic))
        .is_ok()
        && &magic == b"MZ"
}

/// False only for a readable 32-bit exe. Most games are 64-bit, so that's the guess otherwise.
pub fn is_64bit(path: &Path) -> bool {
    let Ok(data) = fs::read(path) else {
        return true;
    };
    let Some(pe) = header(&data) else {
        return true;
    };
    // 0x014C is i386.
    u16_at(&data, pe + 4) != Some(0x014C)
}

/// The DLLs `path` imports, lowercased. Empty when it isn't a PE file or can't be read.
pub fn imports(path: &Path) -> Vec<String> {
    fs::read(path)
        .ok()
        .and_then(|data| parse_imports(&data))
        .unwrap_or_default()
}

fn header(data: &[u8]) -> Option<usize> {
    if data.get(..2)? != b"MZ" {
        return None;
    }
    let pe = u32_at(data, 0x3C)? as usize;
    (data.get(pe..pe.checked_add(4)?)? == b"PE\0\0").then_some(pe)
}

fn parse_imports(data: &[u8]) -> Option<Vec<String>> {
    let coff = header(data)? + 4;
    let sections_count = u16_at(data, coff + 2)? as usize;
    let optional_size = u16_at(data, coff + 16)? as usize;
    let optional = coff + 20;
    // PE32+ has wider fields before the data directories.
    let directories = match u16_at(data, optional)? {
        0x20B => optional + 112,
        _ => optional + 96,
    };
    let import_rva = u32_at(data, directories)? as usize;
    if import_rva == 0 {
        return Some(Vec::new());
    }
    let sections = optional + optional_size;
    let to_offset = |rva: usize| -> Option<usize> {
        (0..sections_count).find_map(|ix| {
            let section = sections + ix * 40;
            let virtual_address = u32_at(data, section + 12)? as usize;
            let raw_size = u32_at(data, section + 16)? as usize;
            let raw_offset = u32_at(data, section + 20)? as usize;
            (rva >= virtual_address && rva < virtual_address + raw_size)
                .then(|| raw_offset + (rva - virtual_address))
        })
    };

    let mut names = Vec::new();
    let mut entry = to_offset(import_rva)?;
    // Each import descriptor is 20 bytes, the list ends with an all-zero one.
    while let Some(name_rva) = u32_at(data, entry + 12) {
        if name_rva == 0 {
            break;
        }
        if let Some(start) = to_offset(name_rva as usize)
            && let Some(rest) = data.get(start..)
        {
            let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
            if let Ok(name) = std::str::from_utf8(&rest[..end])
                && !name.trim().is_empty()
            {
                names.push(name.trim().to_lowercase());
            }
        }
        entry += 20;
    }
    Some(names)
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

/// Best guess at the exe that really runs the game, in this order: one that imports steam_api,
/// an Unreal `-Shipping.exe`, the one Steam launches (`launch_exe`, relative to `game_dir`), the
/// biggest. Launchers, installers and crash reporters are skipped.
pub fn game_exe(game_dir: &Path, launch_exe: Option<&str>) -> Option<PathBuf> {
    const SKIP: &[&str] = &[
        "unins",
        "crash",
        "redist",
        "vc_",
        "dxsetup",
        "dotnet",
        "prereq",
        "setup",
        "easyanticheat",
        "battleye",
        "report",
    ];
    let exes: Vec<(PathBuf, u64)> = WalkDir::new(game_dir)
        .max_depth(MAX_DEPTH)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            name.ends_with(".exe") && !SKIP.iter().any(|skip| name.contains(skip))
        })
        .filter(|entry| is_pe(entry.path()))
        .map(|entry| {
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            (entry.into_path(), size)
        })
        .collect();

    let biggest = |matches: &dyn Fn(&Path) -> bool| {
        exes.iter()
            .filter(|(path, _)| matches(path))
            .max_by_key(|(_, size)| *size)
            .map(|(path, _)| path.clone())
    };
    let name_of = |path: &Path| {
        path.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase()
    };

    biggest(&|path| {
        imports(path)
            .iter()
            .any(|i| i == "steam_api64.dll" || i == "steam_api.dll")
    })
    .or_else(|| biggest(&|path| name_of(path).ends_with("-shipping.exe")))
    .or_else(|| {
        let wanted = launch_exe?.replace('\\', "/").to_lowercase();
        biggest(&|path| {
            path.strip_prefix(game_dir)
                .is_ok_and(|rel| rel.to_string_lossy().to_lowercase() == wanted)
        })
    })
    .or_else(|| biggest(&|_| true))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A minimal PE32+ file with one section holding an import table for `dlls`.
    pub(crate) fn fake_exe(dlls: &[&str], machine: u16) -> Vec<u8> {
        let mut data = vec![0u8; 0x400];
        data[..2].copy_from_slice(b"MZ");
        data[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        data[0x80..0x84].copy_from_slice(b"PE\0\0");
        let coff = 0x84;
        data[coff..coff + 2].copy_from_slice(&machine.to_le_bytes());
        data[coff + 2..coff + 4].copy_from_slice(&1u16.to_le_bytes());
        let optional_size = 240u16;
        data[coff + 16..coff + 18].copy_from_slice(&optional_size.to_le_bytes());
        let optional = coff + 20;
        data[optional..optional + 2].copy_from_slice(&0x20Bu16.to_le_bytes());
        // The section maps RVA 0x1000 to file offset 0x200.
        let section = optional + optional_size as usize;
        data[section + 12..section + 16].copy_from_slice(&0x1000u32.to_le_bytes());
        data[section + 16..section + 20].copy_from_slice(&0x200u32.to_le_bytes());
        data[section + 20..section + 24].copy_from_slice(&0x200u32.to_le_bytes());
        data[optional + 112..optional + 116].copy_from_slice(&0x1000u32.to_le_bytes());
        let mut name_at = 0x200 + (dlls.len() + 1) * 20;
        for (ix, dll) in dlls.iter().enumerate() {
            let descriptor = 0x200 + ix * 20;
            let rva = (0x1000 + name_at - 0x200) as u32;
            data[descriptor + 12..descriptor + 16].copy_from_slice(&rva.to_le_bytes());
            data[name_at..name_at + dll.len()].copy_from_slice(dll.as_bytes());
            name_at += dll.len() + 1;
        }
        data
    }

    #[test]
    fn reads_imports_and_bitness() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("Game.exe");
        fs::write(&exe, fake_exe(&["KERNEL32.dll", "version.dll"], 0x8664)).unwrap();
        assert_eq!(imports(&exe), ["kernel32.dll", "version.dll"]);
        assert!(is_64bit(&exe));

        fs::write(&exe, fake_exe(&[], 0x014C)).unwrap();
        assert!(imports(&exe).is_empty());
        assert!(!is_64bit(&exe));

        fs::write(&exe, b"MZ but cut short").unwrap();
        assert!(imports(&exe).is_empty());
    }

    #[test]
    fn prefers_the_exe_that_imports_steam_api() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("bin")).unwrap();
        let mut big = fake_exe(&["kernel32.dll"], 0x8664);
        big.resize(0x2000, 0);
        fs::write(dir.path().join("Launcher.exe"), big).unwrap();
        fs::write(
            dir.path().join("bin/Game.exe"),
            fake_exe(&["steam_api64.dll"], 0x8664),
        )
        .unwrap();
        fs::write(
            dir.path().join("UnityCrashHandler64.exe"),
            fake_exe(&[], 0x8664),
        )
        .unwrap();
        assert_eq!(
            game_exe(dir.path(), None).unwrap(),
            dir.path().join("bin/Game.exe")
        );
    }
}
