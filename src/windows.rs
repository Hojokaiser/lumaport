//! What is different on Windows: where UxPlay comes from, and how its process is tied to ours.
//!
//! UxPlay's own project offers no Windows program. After a yes, LumaPort downloads a build of it
//! made by someone else, straight from their page, and checks that the file is the one they made.

/// Microsoft's and Cisco's decoders, which also run inside UxPlay (packaging/windows/video).
#[path = "../packaging/windows/video/src/decoder.rs"]
#[allow(dead_code)]
mod decoder;

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use crate::parts::{self, Latest, FOLDER, TAG_FILE};
use crate::system::{has_element, Codecs, H264};
use decoder::Codec;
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

// ------------------------------------------------------------ video decoders

/// `lumaport.exe --check-video <h264|h265> <decoder>`: tries one out and prints its version.
pub const CHECK_VIDEO: &str = "--check-video";

/// The other side of `try_out`. Returns the exit code.
pub fn check_video(args: &[OsString]) -> i32 {
    let [codec, how] = args else { return 2 };
    match decoder::try_out(if codec == "h265" { Codec::H265 } else { Codec::H264 }, how) {
        Ok(version) => {
            println!("{version}");
            0
        }
        Err(e) => {
            say!("{e}");
            1
        }
    }
}

/// Decodes a test picture in a process of its own, so a driver that crashes or hangs takes only
/// that one with it. The decoder's version, if the picture came out right.
fn try_out(codec: &str, how: &OsStr) -> Option<String> {
    let mut child = command(std::env::current_exe().ok()?)
        .args([CHECK_VIDEO, codec])
        .arg(how)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .ok()?;
    let _job = Job::with(&child);
    let started = Instant::now();
    let good = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if started.elapsed() < Duration::from_secs(10) => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let mut version = String::new();
    child.stdout.take()?.read_to_string(&mut version).ok()?;
    say!("{codec}, {}: {}", how.to_string_lossy(), if good { version.trim() } else { "doesn't work" });
    good.then(|| version.trim().to_owned())
}

/// The graphics card first, then the processor.
fn try_microsofts(codec: &str) -> Option<(String, bool)> {
    [true, false].into_iter().find_map(|card| Some((try_out(codec, if card { "card" } else { "processor" }.as_ref())?, card)))
}

/// Decoders that gave up while they showed a picture aren't used again until LumaPort starts anew.
static MICROSOFT_FAILED: AtomicBool = AtomicBool::new(false);
static CISCO_FAILED: AtomicBool = AtomicBool::new(false);
static HEVC_FAILED: AtomicBool = AtomicBool::new(false);
static REMOVE_CISCO: AtomicBool = AtomicBool::new(false);
static USES_PLUGIN: AtomicBool = AtomicBool::new(false);

pub fn decoder_failed(h265: bool) {
    let which = match h265 {
        true => &HEVC_FAILED,
        false if MICROSOFT_FAILED.load(Relaxed) => &CISCO_FAILED,
        false => &MICROSOFT_FAILED,
    };
    which.store(true, Relaxed);
}

pub fn uses_plugin() -> bool {
    USES_PLUGIN.load(Relaxed)
}

/// Which decoders work here. UxPlay must not be running.
pub fn codecs() -> Codecs {
    if REMOVE_CISCO.swap(false, Relaxed) {
        let _ = openh264_dir().map(std::fs::remove_dir_all);
    }
    std::thread::scope(|s| {
        let h264 = s.spawn(|| {
            let microsoft = if MICROSOFT_FAILED.load(Relaxed) { None } else { try_microsofts("h264") };
            // Cisco's isn't even looked at while Microsoft's works.
            let cisco = if microsoft.is_some() || CISCO_FAILED.load(Relaxed) { None } else { openh264() };
            (microsoft, cisco)
        });
        let hevc = s.spawn(|| if HEVC_FAILED.load(Relaxed) { None } else { try_microsofts("h265") });
        let plugin = put_plugin() && has_element("lumaporth264dec") == Some(true);
        let (microsoft, cisco) = h264.join().unwrap_or_default();
        let file = system32("msmpeg2vdec.dll");
        let codecs = Codecs { microsoft, microsoft_file: decoder::file_version(&file.as_os_str().into()), cisco, hevc: hevc.join().unwrap_or_default(), plugin };
        USES_PLUGIN.store(codecs.h264() != H264::UxPlays, Relaxed);
        codecs
    })
}

/// Puts LumaPort's plugin beside the others of UxPlay's GStreamer. False if there is no UxPlay, or
/// its folder can't be written.
fn put_plugin() -> bool {
    let Some(dir) = uxplay("uxplay").and_then(|p| Some(p.parent()?.parent()?.join("lib").join("gstreamer-1.0"))) else { return false };
    let plugin: &[u8] = include_bytes!(env!("LUMAPORT_VIDEO"));
    let file = dir.join("libgstlumaport.dll");
    std::fs::read(&file).is_ok_and(|old| old == plugin) || std::fs::write(&file, plugin).is_ok()
}

fn openh264_dir() -> anyhow::Result<PathBuf> {
    Ok(programs()?.join("openh264"))
}

/// Cisco's library files that are here, the newest first.
fn openh264_files() -> Vec<(String, PathBuf)> {
    let files = openh264_dir().ok().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten();
    let mut files: Vec<_> = files.filter_map(|f| Some((parts::openh264_version(f.file_name().to_str()?)?.to_owned(), f.path()))).collect();
    files.sort_by(|a, b| if parts::newer(&b.0, &a.0) { std::cmp::Ordering::Greater } else { std::cmp::Ordering::Less });
    files
}

/// The newest one that works; the older ones it replaced go.
fn openh264() -> Option<(String, PathBuf)> {
    let files = openh264_files();
    let used = files.iter().position(|(_, file)| try_out("h264", file.as_os_str()).is_some())?;
    for (_, file) in &files[used + 1..] {
        let _ = std::fs::remove_file(file);
    }
    files.into_iter().nth(used)
}

/// Takes effect when UxPlay starts the next time.
pub fn remove_openh264() {
    REMOVE_CISCO.store(true, Relaxed);
}

/// The newest stable OpenH264 that Cisco offers. A version counts once its file is there.
fn newest_openh264() -> Result<String, String> {
    let version = newest(parts::OPENH264)?.trim_start_matches('v').to_owned();
    text(&[&parts::openh264_sum_url(&version)]).map(|_| version)
}

/// Gets a version of OpenH264; "" stands for the newest.
pub fn get_openh264(version: &str) -> Result<(), String> {
    if version.is_empty() {
        return parts::newest_or(newest_openh264(), parts::OPENH264_TESTED, fetch_openh264);
    }
    fetch_openh264(version)
}

/// Downloads OpenH264 from Cisco, compares it with the checksum Cisco publishes and tries it out.
fn fetch_openh264(version: &str) -> Result<(), String> {
    let sum = match version == parts::OPENH264_TESTED {
        true => parts::OPENH264_SHA256.to_owned(),
        false => parts::openh264_checksum(&text(&[&parts::openh264_sum_url(version)])?, version).ok_or("Cisco has no checksum for it")?,
    };
    let dir = openh264_dir().map_err(|e| format!("{e:#}"))?;
    let (packed, new) = (dir.join("download.bz2"), dir.join("download.dll"));
    let get = || {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let status = curl().args(["--max-filesize", "20000000", "--output"]).arg(&packed).arg(parts::openh264_url(version)).status().map_err(|e| e.to_string())?;
        if !status.success() {
            return Err("the download from Cisco failed; is the PC online?".into());
        }
        let mut library = vec![];
        let file = std::fs::File::open(&packed).map_err(|e| e.to_string())?;
        // The real one has about 1 MB.
        bzip2_rs::DecoderReader::new(file).take(50_000_000).read_to_end(&mut library).map_err(|_| "the download from Cisco was damaged; please try again")?;
        if sha256(&library).as_deref() != Some(&sum) {
            return Err("the downloaded file isn't the one from Cisco, so it was deleted".into());
        }
        std::fs::write(&new, &library).map_err(|e| e.to_string())?;
        try_out("h264", new.as_os_str()).ok_or("OpenH264 doesn't work on this PC")?;
        std::fs::rename(&new, dir.join(parts::openh264_file(version))).map_err(|e| e.to_string())
    };
    let done = get();
    let _ = std::fs::remove_file(&packed);
    let _ = std::fs::remove_file(&new);
    done
}

// ------------------------------------------------------------ UxPlay's package

pub fn can_install() -> bool {
    cfg!(target_arch = "x86_64") && system32("curl.exe").is_file() && system32("tar.exe").is_file()
}

/// The first installation: the newest stable package. Only called after a yes.
pub fn install() -> Result<(), String> {
    if uxplay("uxplay").is_some() {
        return Ok(());
    }
    with_decoder(true, || parts::newest_or(newest(parts::SOURCE), parts::TESTED, fetch_package))?;
    if finish_update() { Ok(()) } else { Err("the folder for UxPlay couldn't be written".into()) }
}

/// Gets a package ready beside the one in use, which goes on working until `finish_update`.
/// `decoder`: also Cisco's decoder, if it is needed.
pub fn update(tag: &str, decoder: bool) -> Result<(), String> {
    with_decoder(decoder, || fetch_package(tag))
}

/// Beside UxPlay's download: looks whether Windows has an H.264 decoder that works, and gets
/// Cisco's only if it doesn't. If that fails, UxPlay uses its own.
fn with_decoder(wanted: bool, get: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    std::thread::scope(|s| {
        let decoder = s.spawn(move || if wanted && openh264_files().is_empty() && try_microsofts("h264").is_none() { get_openh264("") } else { Ok(()) });
        let done = get();
        if let Ok(Err(e)) = decoder.join() {
            say!("OpenH264: {e}");
        }
        done
    })
}

fn fetch_package(tag: &str) -> Result<(), String> {
    if tag == parts::TESTED {
        return fetch(tag, parts::SHA256);
    }
    let sum = text(&["--location", &format!("{}.sha256", parts::zip_url(tag))])?;
    fetch(tag, &parts::checksum(&sum).ok_or("the page has no checksum for it")?)
}

/// The newest stable version on a project's page; GitHub leaves previews out.
fn newest(source: &str) -> Result<String, String> {
    let to = text(&["--output", "NUL", "--write-out", "%{redirect_url}", &format!("{source}/releases/latest")])?;
    parts::tag_in(&to, source).ok_or_else(|| "the answer wasn't the expected one".to_owned())
}

/// The newest versions, from their pages.
pub fn latest() -> Result<Latest, String> {
    // Cisco is only asked if its decoder is used.
    let openh264 = if openh264_files().is_empty() { String::new() } else { newest_openh264().unwrap_or_default() };
    Ok(Latest { uxplay: newest(parts::SOURCE)?, lumaport: newest(parts::LUMAPORT)?, openh264 })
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
