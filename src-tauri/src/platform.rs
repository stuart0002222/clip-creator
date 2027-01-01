//! Windows-specific pieces: API key encryption, Recycle Bin, Explorer, shortcuts, disk space.

use std::path::Path;

use base64::Engine;

/// A fresh, unguessable secret for this run (used to authenticate the window's requests to
/// the local servers). 256 bits from the operating system's secure random generator.
pub fn random_token() -> String {
    let mut buf = [0u8; 32];
    #[cfg(windows)]
    let ok = unsafe {
        use windows_sys::Win32::Foundation::NTSTATUS;
        use windows_sys::Win32::Security::Cryptography::{
            BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        };
        let status: NTSTATUS = BCryptGenRandom(
            std::ptr::null_mut(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        );
        status >= 0
    };
    #[cfg(not(windows))]
    let ok = {
        use std::io::Read;
        std::fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut buf))
            .is_ok()
    };
    if !ok {
        // The OS generator is unavailable: still never use a fixed or empty secret.
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(std::process::id().to_le_bytes());
        if let Ok(d) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
            h.update(d.as_nanos().to_le_bytes());
        }
        h.update((&buf as *const _ as usize).to_le_bytes());
        buf.copy_from_slice(&h.finalize());
    }
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

/// Puts this process (and so every child it starts from now on: ffmpeg, ffprobe, Whisper,
/// helper PowerShell scripts) in a Windows Job Object that kills whatever is left in it when
/// the job handle closes. The handle stays open for the life of the app, so if Clip Creator
/// crashes or is ended from Task Manager, Windows still closes it and no ffmpeg is left
/// running in the background.
#[cfg(windows)]
pub fn keep_children_in_job() {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    // The handle is kept open until the process ends (stored as an integer because a raw
    // HANDLE isn't Send/Sync for a static).
    static JOB: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    if JOB.get().is_some() {
        return;
    }
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let set = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const std::ffi::c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        let assigned = set != 0 && AssignProcessToJobObject(job, GetCurrentProcess()) != 0;
        if assigned {
            let _ = JOB.set(job as usize);
        } else {
            // e.g. already in a job that doesn't allow another one: keep the old cleanup
            // behaviour (kill_all_children on shutdown) instead.
            CloseHandle(job);
        }
    }
}

#[cfg(not(windows))]
pub fn keep_children_in_job() {}

// ---------------------------------------------------------------------------------------------
// API key: encrypted for the current Windows user (DPAPI), same format as the PowerShell
// version, so its saved key still works.
// ---------------------------------------------------------------------------------------------

#[cfg(windows)]
pub fn protect(text: &str) -> Result<String, String> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CRYPT_INTEGER_BLOB};
    if text.is_empty() {
        return Ok(String::new());
    }
    let mut data = text.as_bytes().to_vec();
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_mut_ptr(),
    };
    let mut out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    // 1 = CRYPTPROTECT_UI_FORBIDDEN
    let ok = unsafe {
        CryptProtectData(
            &input,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            1,
            &mut out,
        )
    };
    if ok == 0 || out.pbData.is_null() {
        return Err(format!(
            "Windows couldn't encrypt the API key ({})",
            std::io::Error::last_os_error()
        ));
    }
    let bytes = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
    unsafe { LocalFree(out.pbData as _) };
    Ok(base64::engine::general_purpose::STANDARD.encode(bytes))
}

#[cfg(windows)]
pub fn unprotect(b64: &str) -> String {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB};
    if b64.is_empty() {
        return String::new();
    }
    let Ok(mut data) = base64::engine::general_purpose::STANDARD.decode(b64.trim()) else {
        return String::new();
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_mut_ptr(),
    };
    let mut out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            1,
            &mut out,
        )
    };
    if ok == 0 || out.pbData.is_null() {
        crate::util::log_error("could not decrypt the saved Immich API key (Windows refused; is it from another user account?)");
        return String::new();
    }
    let bytes = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
    unsafe { LocalFree(out.pbData as _) };
    String::from_utf8(bytes).unwrap_or_default()
}

// Other systems (only used for testing): no encryption available, plain base64.
#[cfg(not(windows))]
pub fn protect(text: &str) -> Result<String, String> {
    if text.is_empty() {
        Ok(String::new())
    } else {
        Ok(format!(
            "plain:{}",
            base64::engine::general_purpose::STANDARD.encode(text)
        ))
    }
}
#[cfg(not(windows))]
pub fn unprotect(b64: &str) -> String {
    b64.strip_prefix("plain:")
        .and_then(|x| base64::engine::general_purpose::STANDARD.decode(x).ok())
        .and_then(|b| String::from_utf8(b).ok())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------

/// Does this folder's drive have a Recycle Bin? Only drives inside the PC do.
pub fn has_recycle_bin(dir: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumePathNameW};
        const FIXED: u32 = 3;
        let path: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
        let mut root = [0u16; 1024];
        unsafe { GetVolumePathNameW(path.as_ptr(), root.as_mut_ptr(), root.len() as u32) != 0 && GetDriveTypeW(root.as_ptr()) == FIXED }
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        true
    }
}

pub fn recycle(path: &Path) -> Result<(), String> {
    trash::delete(path).map_err(|e| e.to_string())
}

/// Opens a file with its default program (e.g. the Windows video player).
pub fn open_default(path: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("explorer.exe")
            .raw_arg(format!("\"{}\"", path))
            .spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    }
}

/// Shows a file selected in Explorer (or opens its folder).
pub fn reveal(path: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let p = Path::new(path);
        let mut c = std::process::Command::new("explorer.exe");
        if p.is_file() {
            c.raw_arg(format!("/select,\"{}\"", path));
        } else if let Some(d) = p.parent().filter(|d| d.is_dir()) {
            c.raw_arg(format!("\"{}\"", d.display()));
        } else {
            return;
        }
        let _ = c.spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = path;
    }
}

/// A shortcut to this app (with its icon) at `lnk`. Made by Windows itself (WScript.Shell),
/// the most reliable way to write one.
pub fn create_shortcut(lnk: &Path) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe
        .parent()
        .map(|d| d.display().to_string())
        .unwrap_or_default();
    let script = "$s = (New-Object -ComObject WScript.Shell).CreateShortcut($env:CC_LNK); \
        $s.TargetPath = $env:CC_EXE; $s.WorkingDirectory = $env:CC_DIR; \
        $s.IconLocation = $env:CC_EXE + ',0'; $s.Description = 'Clip Creator'; $s.Save()";
    let ps = Path::new(&std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()))
        .join("System32\\WindowsPowerShell\\v1.0\\powershell.exe");
    let out = crate::tools::hidden_command(&ps)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ])
        .env("CC_LNK", lnk)
        .env("CC_EXE", &exe)
        .env("CC_DIR", dir)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() && lnk.exists() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr)
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("unknown error")
            .to_string())
    }
}

#[cfg(windows)]
pub fn disk_free(root: &str) -> Option<i64> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let w: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
    let mut free: u64 = 0;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            w.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        None
    } else {
        Some(free as i64)
    }
}

/// A Windows notification ("toast"). The app registers its own name and icon for it under
/// the current user, so it shows as "Clip Creator". Nothing happens if Windows refuses.
#[cfg(windows)]
pub fn notify(title: &str, body: &str) {
    let icon = crate::util::paths().thumb_dir.join("..").join("ClipCreator-icon.png");
    let _ = std::fs::write(&icon, crate::server::ICON_PNG);
    let icon = std::fs::canonicalize(&icon).unwrap_or(icon);
    let icon = icon.display().to_string();
    let icon = icon.strip_prefix(r"\\?\").unwrap_or(&icon).to_string();
    let script = r#"
$ErrorActionPreference = 'Stop'
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] > $null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] > $null
$id = 'ClipCreator.App'
$k = "HKCU:\Software\Classes\AppUserModelId\$id"
if (-not (Test-Path $k)) { New-Item -Path $k -Force > $null }
Set-ItemProperty -Path $k -Name DisplayName -Value 'Clip Creator'
Set-ItemProperty -Path $k -Name IconUri -Value $env:CC_ICON
$t = [System.Security.SecurityElement]::Escape($env:CC_TITLE)
$b = [System.Security.SecurityElement]::Escape($env:CC_BODY)
$x = New-Object Windows.Data.Xml.Dom.XmlDocument
$x.LoadXml("<toast><visual><binding template='ToastGeneric'><text>$t</text><text>$b</text></binding></visual></toast>")
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($id).Show([Windows.UI.Notifications.ToastNotification]::new($x))
"#;
    let ps = Path::new(&std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()))
        .join("System32\\WindowsPowerShell\\v1.0\\powershell.exe");
    let _ = crate::tools::hidden_command(&ps)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ])
        .env("CC_TITLE", title)
        .env("CC_BODY", body)
        .env("CC_ICON", icon)
        .output();
}

#[cfg(not(windows))]
pub fn notify(title: &str, body: &str) {
    eprintln!("notify: {title}: {body}");
}
