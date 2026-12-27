//! Is a game running? Transcribing waits for it, because both need the graphics card.
//!
//! There's no sure way to tell a game from another program, so this looks at where running
//! programs live (the game folders of Steam, Epic and so on) and at the list Windows keeps of
//! games it has recognised. Programs can be added or ruled out by name in Settings.

use crate::app::*;

/// Folders the game launchers install games into.
const GAME_FOLDERS: &[&str] = &[
    "\\steamapps\\common\\",
    "\\epic games\\",
    "\\riot games\\",
    "\\gog galaxy\\games\\",
    "\\gog games\\",
    "\\xboxgames\\",
    "\\ubisoft game launcher\\games\\",
    "\\ea games\\",
    "\\origin games\\",
    "\\rockstar games\\",
];

/// Programs found in those folders that aren't games.
const NOT_GAMES: &[&str] = &[
    "wallpaper32.exe",
    "wallpaper64.exe",
    "wallpaperservice32.exe",
    "ui32.exe",
    "obs64.exe",
    "obs32.exe",
    "blender.exe",
    "aseprite.exe",
    "soundpad.exe",
    "soundpadservice.exe",
    "lossless scaling.exe",
    "losslessscaling.exe",
    "vrserver.exe",
    "vrmonitor.exe",
    "epicgameslauncher.exe",
    "epicwebhelper.exe",
    "epiconlineservicesuserhelper.exe",
    "eosoverlayrenderer-win64-shipping.exe",
    "riotclientservices.exe",
    "riotclientux.exe",
    "riotclientuxrender.exe",
    "riot client.exe",
    "riotclientcrashhandler.exe",
    "rockstarservice.exe",
    "socialclubhelper.exe",
    "launcherpatcher.exe",
    "launcher.exe",
    "unitycrashhandler64.exe",
    "unitycrashhandler32.exe",
    "crashreportclient.exe",
    "crashpad_handler.exe",
    "easyanticheat.exe",
    "easyanticheat_eos.exe",
    "beservice.exe",
];

pub fn exe_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_lowercase()
}

/// Lower case, with ".exe" added if it was left out.
pub fn clean_name(name: &str) -> String {
    let n = exe_name(name.trim().trim_matches('"'));
    if n.is_empty() || n.ends_with(".exe") {
        n
    } else {
        format!("{n}.exe")
    }
}

/// Is this program a game? `known`: full paths Windows has recognised as games. `added` and
/// `ruled_out`: names from Settings, which win over everything else.
pub fn is_game(path: &str, known: &[String], added: &[String], ruled_out: &[String]) -> bool {
    let p = path.to_lowercase().replace('/', "\\");
    let name = exe_name(&p);
    if ruled_out.iter().any(|x| clean_name(x) == name) {
        return false;
    }
    if added.iter().any(|x| clean_name(x) == name) {
        return true;
    }
    if NOT_GAMES.contains(&name.as_str()) {
        return false;
    }
    known.iter().any(|k| k.to_lowercase() == p) || GAME_FOLDERS.iter().any(|f| p.contains(f))
}

/// The program name of a running game, if there is one.
pub fn running() -> Option<String> {
    let (added, ruled_out) = {
        let c = lock(&st().cfg);
        (c.tr_games.clone(), c.tr_not_games.clone())
    };
    let known = known_games();
    running_programs()
        .into_iter()
        .find(|p| is_game(p, &known, &added, &ruled_out))
        .map(|p| p.rsplit(['\\', '/']).next().unwrap_or(&p).to_string())
}

#[cfg(windows)]
fn running_programs() -> Vec<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let mut out = vec![];
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snap, &mut e);
        while more != 0 {
            let end = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            // just the name, for programs Windows won't tell the path of (some anti-cheats)
            let mut name = String::from_utf16_lossy(&e.szExeFile[..end]);
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, e.th32ProcessID);
            if !h.is_null() {
                let mut buf = [0u16; 1024];
                let mut n = buf.len() as u32;
                if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut n) != 0 {
                    name = String::from_utf16_lossy(&buf[..n as usize]);
                }
                CloseHandle(h);
            }
            out.push(name);
            more = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    out
}

/// Games Windows has recognised (the list behind Game Mode and the Game Bar).
#[cfg(windows)]
fn known_games() -> Vec<String> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
        RRF_RT_REG_SZ,
    };
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let mut out = vec![];
    unsafe {
        let mut key: HKEY = std::ptr::null_mut();
        let path = wide("System\\GameConfigStore\\Children");
        if RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_READ, &mut key) != 0 {
            return out;
        }
        let value = wide("MatchedExeFullPath");
        for i in 0.. {
            let mut name = [0u16; 256];
            let mut n = name.len() as u32;
            if RegEnumKeyExW(
                key,
                i,
                name.as_mut_ptr(),
                &mut n,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ) != 0
            {
                break;
            }
            let mut buf = [0u16; 1024];
            let mut size = (buf.len() * 2) as u32;
            if RegGetValueW(
                key,
                name.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr() as *mut _,
                &mut size,
            ) == 0
            {
                let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
                out.push(String::from_utf16_lossy(&buf[..end]));
            }
        }
        RegCloseKey(key);
    }
    out
}

// Other systems (only used for testing): the file named by CLIPCREATOR_FAKE_PROGRAMS lists
// the "running" programs.
#[cfg(not(windows))]
fn running_programs() -> Vec<String> {
    std::env::var_os("CLIPCREATOR_FAKE_PROGRAMS")
        .and_then(|f| std::fs::read_to_string(f).ok())
        .map(|t| t.lines().map(|l| l.to_string()).collect())
        .unwrap_or_default()
}
#[cfg(not(windows))]
fn known_games() -> Vec<String> {
    vec![]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_games_from_other_programs() {
        let known = vec!["D:\\Stuff\\Odd Game\\odd.exe".to_string()];
        let g = |p: &str| is_game(p, &known, &["mygame".into()], &["cs2.exe".into()]);
        assert!(g("C:\\Program Files (x86)\\Steam\\steamapps\\common\\Rust\\RustClient.exe"));
        assert!(g("d:\\stuff\\odd game\\ODD.exe"));
        assert!(g("E:\\Anywhere\\MyGame.exe"));
        assert!(!g("C:\\Steam\\steamapps\\common\\CS2\\cs2.exe")); // ruled out in Settings
        assert!(!g("C:\\Steam\\steamapps\\common\\wallpaper_engine\\wallpaper64.exe"));
        assert!(!g("C:\\Program Files\\obs-studio\\bin\\64bit\\obs64.exe"));
        assert!(!g("C:\\Windows\\explorer.exe"));
    }
}
