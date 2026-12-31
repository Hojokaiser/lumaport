//! What is different on Windows: where UxPlay comes from, and how its process is tied to ours.
//!
//! UxPlay's own project offers no Windows program. After a yes, LumaPort downloads a build of it
//! made by someone else, straight from their page, and checks that the file is the one they made.

use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use crate::parts::{self, Latest, FOLDER, TAG_FILE};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::NetworkManagement::IpHelper::{GetBestInterface, GetIfEntry2, MIB_IF_ROW2};
use windows_sys::Win32::Security::Cryptography::{BCryptGenRandom, BCryptHash, BCRYPT_SHA256_ALG_HANDLE, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The license texts travel inside the .exe; Info names the file they are written to.
pub fn write_licenses(dir: &Path) -> std::io::Result<()> {
    let text = concat!(
        "LumaPort is free software under the GNU GPL, version 3 with credit terms. No warranty.\n",
        "Its source code: https://github.com/Hojokaiser/lumaport\n\n",
        include_str!("../NOTICE"),
        "\n\n",
        include_str!("../LICENSE"),
        "\n\n==============================================================================\n\n",
        include_str!("../packaging/windows/THIRD-PARTY.txt"),
        "\n\n==============================================================================\nThe Inter font\n\n",
        include_str!("../ui/fonts/LICENSE-Inter.txt"),
    );
    let file = dir.join("licenses.txt");
    if std::fs::metadata(&file).is_ok_and(|m| m.len() == text.len() as u64) {
        return Ok(());
    }
    std::fs::write(file, text)
}

/// A program that doesn't open a console window.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut cmd = Command::new(program);
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

/// UxPlay and the tools beside it. They use only their own GStreamer, also if the PC has another
/// one, and the PortableApps.com version keeps whatever they write inside its Data folder.
pub fn receiver(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut cmd = command(program);
    for name in ["GST_PLUGIN_PATH", "GST_PLUGIN_SYSTEM_PATH", "GST_PLUGIN_SCANNER", "GST_REGISTRY"] {
        cmd.env_remove(name).env_remove(format!("{name}_1_0"));
    }
    if crate::config::portable().is_some() {
        if let Ok(dir) = crate::config::dir() {
            for name in ["HOME", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME"] {
                cmd.env(name, &dir);
            }
            cmd.env("GST_REGISTRY", dir.join("gstreamer-registry.bin"));
        }
    }
    cmd
}

/// A program that comes with Windows, by its full path so no other one can take its place.
fn system32(name: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    Path::new(&root).join("System32").join(name)
}

/// Where UxPlay's folder goes: LumaPort's own, or beside the program in the PortableApps.com
/// version, whose rules keep programs out of its Data folder.
fn programs() -> anyhow::Result<PathBuf> {
    match crate::config::portable() {
        Some(root) => Ok(root.join("App").join("LumaPort")),
        None => crate::config::dir(),
    }
}

pub fn uxplay(program: &str) -> Option<PathBuf> {
    let path = programs().ok()?.join(FOLDER).join("bin").join(format!("{program}.exe"));
    path.is_file().then_some(path)
}

/// UxPlay announces this PC through a dnssd.dll. Bonjour's is used if somebody installed it;
/// otherwise ours goes beside uxplay.exe, which uses what Windows has built in (packaging/windows/dnssd).
/// The PortableApps.com version always uses ours: it depends on nothing that is installed.
/// False only if it couldn't be written.
pub fn can_be_found() -> bool {
    let Some(bin) = uxplay("uxplay").and_then(|p| p.parent().map(Path::to_owned)) else { return true };
    let ours = bin.join("dnssd.dll");
    if crate::config::portable().is_none() && system32("dnssd.dll").is_file() {
        // Beside uxplay.exe it would be found first.
        let _ = std::fs::remove_file(&ours);
        return true;
    }
    let dll: &[u8] = include_bytes!(env!("LUMAPORT_DNSSD"));
    std::fs::read(&ours).is_ok_and(|old| old == dll) || std::fs::write(&ours, dll).is_ok()
}

pub fn can_install() -> bool {
    cfg!(target_arch = "x86_64") && system32("curl.exe").is_file() && system32("tar.exe").is_file()
}

/// The first installation: the package LumaPort was made for. Only called after a yes.
pub fn install() -> Result<(), String> {
    if uxplay("uxplay").is_some() {
        return Ok(());
    }
    fetch(parts::TESTED, parts::SHA256)?;
    if finish_update() { Ok(()) } else { Err("the folder for UxPlay couldn't be written".into()) }
}

/// Gets a package ready beside the one in use, which goes on working until `finish_update`.
pub fn update(tag: &str) -> Result<(), String> {
    if tag == parts::TESTED {
        return fetch(tag, parts::SHA256);
    }
    let sum = text(&["--location", &format!("{}.sha256", parts::zip_url(tag))])?;
    fetch(tag, &parts::checksum(&sum).ok_or("the page has no checksum for it")?)
}

/// The newest versions, from their pages.
pub fn latest() -> Result<Latest, String> {
    let newest = |source: &str| {
        let to = text(&["--output", "NUL", "--write-out", "%{redirect_url}", &format!("{source}/releases/latest")])?;
        parts::tag_in(&to, source).ok_or_else(|| "the answer wasn't the expected one".to_owned())
    };
    Ok(Latest { uxplay: newest(parts::SOURCE)?, lumaport: newest(parts::LUMAPORT)? })
}

/// Which package is in use, and what is in it.
pub fn package() -> (Option<String>, Vec<(&'static str, String)>) {
    let Ok(dir) = programs().map(|p| p.join(FOLDER)) else { return Default::default() };
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).ok();
    (read(TAG_FILE).map(|t| t.trim().to_owned()), read("VERSIONS.txt").map(|t| parts::contents(&t)).unwrap_or_default())
}

fn curl() -> Command {
    let mut cmd = command(system32("curl.exe"));
    // -q: without the user's own curl settings.
    cmd.args(["-q", "--fail", "--silent", "--proto", "=https", "--proto-redir", "=https", "--retry", "2", "--connect-timeout", "20"]);
    cmd.stdin(Stdio::null());
    cmd
}

fn text(args: &[&str]) -> Result<String, String> {
    let out = curl().args(["--max-time", "40"]).args(args).output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("the page didn't answer; is the PC online?".into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Downloads, checks, unpacks and tries out a package. The tag file is written last, so a
/// package that is only half there is never used.
fn fetch(tag: &str, sum: &str) -> Result<(), String> {
    let dir = programs().map_err(|e| format!("{e:#}"))?;
    let zip = dir.join("uxplay-download.zip");
    let new = dir.join("uxplay-new");
    let done = download(tag, sum, &zip).and_then(|()| unpack(&zip, &new)).and_then(|()| {
        let program = new.join("bin").join("uxplay.exe");
        if crate::uxplay::Program::at(program).version().is_empty() {
            return Err("the new UxPlay doesn't start on this PC".into());
        }
        std::fs::write(new.join(TAG_FILE), tag).map_err(|e| e.to_string())
    });
    let _ = std::fs::remove_file(&zip);
    if done.is_err() {
        let _ = std::fs::remove_dir_all(&new);
    }
    done
}

fn download(tag: &str, sum: &str, zip: &Path) -> Result<(), String> {
    let status = curl().args(["--location", "--output"]).arg(zip).arg(parts::zip_url(tag)).status().map_err(|e| e.to_string())?;
    if !status.success() {
        return Err("the download failed; is the PC online?".into());
    }
    let data = std::fs::read(zip).map_err(|e| e.to_string())?;
    if sha256(&data).as_deref() != Some(sum) {
        return Err("the downloaded file isn't the expected one, so it was deleted".into());
    }
    Ok(())
}

fn unpack(zip: &Path, new: &Path) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(new);
    std::fs::create_dir_all(new).map_err(|e| e.to_string())?;
    let status = command(system32("tar.exe")).arg("-xf").arg(zip).arg("-C").arg(new).stdin(Stdio::null()).status().map_err(|e| e.to_string())?;
    if !status.success() || !new.join("bin").join("uxplay.exe").is_file() {
        return Err("the download couldn't be unpacked".into());
    }
    Ok(())
}

/// Puts a package that is ready in the place of the old one; UxPlay must not be running.
/// True if there was one. If it doesn't work, the old one stays.
pub fn finish_update() -> bool {
    let Ok(dir) = programs() else { return false };
    let (now, new, old) = (dir.join(FOLDER), dir.join("uxplay-new"), dir.join("uxplay-old"));
    if !new.join(TAG_FILE).is_file() {
        return false;
    }
    let _ = std::fs::remove_dir_all(&old);
    // A virus scanner may still hold a file for a moment.
    let rename = |from: &Path, to: &Path| {
        (0..10).any(|i| {
            if i > 0 {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            std::fs::rename(from, to).is_ok()
        })
    };
    if now.exists() && !rename(&now, &old) {
        return false;
    }
    if !rename(&new, &now) {
        let _ = std::fs::rename(&old, &now);
        return false;
    }
    let _ = std::fs::remove_dir_all(&old);
    // Where LumaPort kept it until December 2026.
    let _ = std::fs::remove_dir_all(dir.join("uxplay-1.73.7"));
    true
}

fn sha256(data: &[u8]) -> Option<String> {
    let mut hash = [0u8; 32];
    // SAFETY: the pointers and lengths are those of the two slices.
    let status = unsafe {
        BCryptHash(BCRYPT_SHA256_ALG_HANDLE, std::ptr::null(), 0, data.as_ptr(), data.len().try_into().ok()?, hash.as_mut_ptr(), 32)
    };
    (status == 0).then(|| hash.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn random(bytes: &mut [u8]) {
    // SAFETY: the pointer and length are those of the slice.
    let status = unsafe { BCryptGenRandom(std::ptr::null_mut(), bytes.as_mut_ptr(), bytes.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    assert!(status == 0, "Windows has no random numbers");
}

/// "Wi-Fi" or "LAN": the kind of the connection that leads out.
pub fn link_kind() -> &'static str {
    let mut index = 0;
    // 192.0.2.1, an address for documentation; nothing is sent.
    let to = u32::from_ne_bytes([192, 0, 2, 1]);
    // SAFETY: a plain structure that Windows fills in; zero is valid for all its fields.
    let wireless = unsafe {
        let mut row: MIB_IF_ROW2 = std::mem::zeroed();
        GetBestInterface(to, &mut index) == 0 && {
            row.InterfaceIndex = index;
            GetIfEntry2(&mut row) == 0 && row.Type == 71 // IF_TYPE_IEEE80211
        }
    };
    if wireless { "Wi-Fi" } else { "LAN" }
}

/// Ends its program when it is dropped, or when LumaPort ends in any way.
pub struct Job(HANDLE);

// SAFETY: Windows' handles may be used from any thread.
unsafe impl Send for Job {}

impl Job {
    pub fn with(child: &Child) -> Option<Job> {
        // SAFETY: documented use; the handle is owned by `Job` from the start.
        unsafe {
            let job = Job(CreateJobObjectW(std::ptr::null(), std::ptr::null()));
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let size = std::mem::size_of_val(&info) as u32;
            (!job.0.is_null()
                && SetInformationJobObject(job.0, JobObjectExtendedLimitInformation, (&raw const info).cast(), size) != 0
                && AssignProcessToJobObject(job.0, child.as_raw_handle() as HANDLE) != 0)
                .then_some(job)
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: our own handle, closed once.
            unsafe { CloseHandle(self.0) };
        }
    }
}
