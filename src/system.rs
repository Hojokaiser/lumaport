//! What receiving needs from this PC: UxPlay, the network, Avahi (on Windows built in) and a decoder.

use std::ffi::OsString;
use std::net::{Ipv4Addr, UdpSocket};
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
use std::process::Stdio;

use crate::uxplay;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Checks {
    /// UxPlay's version; "" if it is there but doesn't say.
    pub uxplay: Option<String>,
    /// Avahi runs, or on Windows: UxPlay has the dnssd.dll it needs.
    pub avahi: bool,
    /// `None`: can't tell (yet, or GStreamer's tools aren't installed).
    pub video: Option<bool>,
    pub sound: Option<bool>,
    pub codecs: Codecs,
    /// "Wi-Fi" or "LAN", and the address.
    pub link: Option<(String, Ipv4Addr)>,
    /// Whether the Install button can work here (Debian, Ubuntu, Fedora and relatives).
    pub can_install: bool,
    /// The UxPlay to start.
    pub program: Option<uxplay::Program>,
    /// Windows: the package UxPlay came in, and the versions of what else is in it.
    pub package: Option<String>,
    pub contents: Vec<(&'static str, String)>,
}

/// Windows: the video decoders, each with its version if it passed its test.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Codecs {
    /// Microsoft's H.264 decoder, and whether it works on the graphics card.
    pub microsoft: Option<(String, bool)>,
    /// Its version, also if it doesn't work.
    pub microsoft_file: Option<String>,
    /// Cisco's, if it was downloaded.
    pub cisco: Option<(String, PathBuf)>,
    /// Microsoft's HEVC extension.
    pub hevc: Option<(String, bool)>,
    /// UxPlay can use them, through LumaPort's plugin.
    pub plugin: bool,
}

/// Whose H.264 decoder is used.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum H264 {
    Microsofts,
    Ciscos,
    /// Whatever UxPlay finds: always so on Linux.
    UxPlays,
}

impl Codecs {
    pub fn h264(&self) -> H264 {
        match self {
            Codecs { plugin: false, .. } => H264::UxPlays,
            Codecs { microsoft: Some(_), .. } => H264::Microsofts,
            Codecs { cisco: Some(_), .. } => H264::Ciscos,
            _ => H264::UxPlays,
        }
    }

    pub fn has_h265(&self) -> bool {
        self.hevc.is_some() && self.h264() != H264::UxPlays
    }

    /// Tells LumaPort's plugin which ones to use (packaging/windows/video).
    pub fn environment(&self, processor_only: bool) -> Vec<(&'static str, OsString)> {
        let how = |card: bool| if card && !processor_only { "card" } else { "processor" }.into();
        let h264 = match (self.h264(), &self.microsoft, &self.cisco) {
            (H264::Microsofts, Some((_, card)), _) => how(*card),
            (H264::Ciscos, _, Some((_, file))) => file.clone().into(),
            _ => return vec![],
        };
        let h265 = self.hevc.as_ref().map(|(_, card)| ("LUMAPORT_H265", how(*card)));
        [("LUMAPORT_H264", h264)].into_iter().chain(h265).collect()
    }
}

/// Whether video and sound can be decoded. Slow the first time on an old PC (GStreamer looks through
/// all its plugins), so it's asked apart from the rest.
pub fn decoders() -> (Option<bool>, Option<bool>) {
    #[cfg(windows)]
    if crate::windows::uses_plugin() {
        return (Some(true), has_element("avdec_aac"));
    }
    (has_element("avdec_h264"), has_element("avdec_aac"))
}

/// Everything but `video` and `sound`, which `decoders` finds out.
pub fn check() -> Checks {
    #[cfg(windows)]
    let (program, codecs) = std::thread::scope(|s| {
        let codecs = s.spawn(crate::windows::codecs);
        (uxplay::Program::find(), codecs.join().unwrap_or_default())
    });
    #[cfg(unix)]
    let (program, codecs) = (uxplay::Program::find(), Codecs::default());
    let (package, contents) = package();
    Checks {
        package,
        contents,
        // Only shown while UxPlay is missing.
        can_install: program.is_none() && can_install(),
        uxplay: program.as_ref().map(|p| p.version().to_owned()),
        program,
        codecs,
        avahi: can_be_found(),
        video: None,
        sound: None,
        link: link(),
    }
}

#[cfg(windows)]
use crate::windows::{can_be_found, can_install};
/// Installs what is missing; only called after a yes.
#[cfg(windows)]
pub use crate::windows::install as install_uxplay;
#[cfg(windows)]
pub use crate::windows::{decoder_failed, finish_update, get_openh264, latest, package, remove_openh264, update};

/// On Linux the system updates UxPlay, so the window offers none of these there.
#[cfg(unix)]
pub fn package() -> (Option<String>, Vec<(&'static str, String)>) {
    Default::default()
}
#[cfg(unix)]
pub fn get_openh264(_version: &str) -> Result<(), String> {
    Err("only for Windows".into())
}
#[cfg(unix)]
pub fn remove_openh264() {}
#[cfg(unix)]
pub fn decoder_failed(_h265: bool) {}
#[cfg(unix)]
pub fn finish_update() -> bool {
    false
}
#[cfg(unix)]
pub fn latest() -> Result<crate::parts::Latest, String> {
    use crate::parts::{tag_in, Latest, LUMAPORT};
    let page = format!("{LUMAPORT}/releases/latest");
    let run = |program: &str, options: &[&str]| std::process::Command::new(program).args(options).arg(&page).stdin(Stdio::null()).output();
    // Only where the page leads to is wanted, not the page.
    let curl = ["-q", "--silent", "--proto", "=https", "--max-time", "40", "--output", "/dev/null", "--write-out", "%{redirect_url}"];
    let wget = ["--no-config", "--server-response", "--spider", "--max-redirect=0", "--tries=1", "--timeout=40"];
    let to = match run("curl", &curl) {
        Ok(out) => String::from_utf8_lossy(&out.stdout).into_owned(),
        Err(_) => {
            let out = run("wget", &wget).map_err(|_| "it needs the program curl or wget")?;
            location(&String::from_utf8_lossy(&out.stderr)).unwrap_or_default()
        }
    };
    if to.trim().is_empty() {
        return Err("the page didn't answer; is the PC online?".into());
    }
    let lumaport = tag_in(&to, LUMAPORT).ok_or("the answer wasn't the expected one")?;
    Ok(Latest { uxplay: String::new(), lumaport, openh264: String::new() })
}
/// The address in the "Location:" line that wget prints.
#[cfg(unix)]
fn location(answer: &str) -> Option<String> {
    answer.lines().find_map(|l| l.trim().strip_prefix("Location: ")?.split_whitespace().next().map(str::to_owned))
}
#[cfg(unix)]
pub fn update(_tag: &str, _decoder: bool) -> Result<(), String> {
    Err("your system updates UxPlay".into())
}

#[cfg(unix)]
fn can_be_found() -> bool {
    uxplay::host("test").args(["-S", "/run/avahi-daemon/socket"]).status().is_ok_and(|s| s.success())
}

#[cfg(unix)]
fn can_install() -> bool {
    installer().is_some() && uxplay::on_path("pkexec").is_some()
}

pub fn has_element(name: &str) -> Option<bool> {
    let tool = uxplay::on_path("gst-inspect-1.0")?;
    let status = uxplay::host(tool).args(["--exists", name]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    Some(status.ok()?.success())
}

/// The connection that carries the default route.
pub fn link() -> Option<(String, Ipv4Addr)> {
    #[cfg(windows)]
    let kind = crate::windows::link_kind();
    #[cfg(unix)]
    let kind = {
        let routes = std::fs::read_to_string("/proc/net/route").ok()?;
        let interface = default_interface(&routes)?;
        if Path::new("/sys/class/net").join(&interface).join("wireless").exists() { "Wi-Fi" } else { "LAN" }
    };
    // Connecting a UDP socket sends nothing; it only picks the local address.
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) => Some((kind.into(), ip)),
        _ => None,
    }
}

/// The interface of the default route with the lowest metric.
#[cfg(unix)]
fn default_interface(routes: &str) -> Option<String> {
    routes
        .lines()
        .skip(1)
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            (f.get(1) == Some(&"00000000") && f.get(7) == Some(&"00000000"))
                .then(|| (f[6].parse::<u32>().unwrap_or(u32::MAX), f[0].to_owned()))
        })
        .min()
        .map(|(_, name)| name)
}

/// The distribution's own installer, with the packages that have UxPlay and the decoders.
/// Only distributions that offer UxPlay themselves (Arch and openSUSE don't).
#[cfg(unix)]
const INSTALLERS: [&[&str]; 2] = [
    &["apt-get", "install", "-y", "uxplay", "gstreamer1.0-libav", "gstreamer1.0-plugins-bad"],
    &["dnf", "install", "-y", "uxplay", "gstreamer1-plugin-libav", "gstreamer1-plugins-bad-free"],
];

#[cfg(unix)]
fn installer() -> Option<&'static [&'static str]> {
    // Read-only systems (Silverblue, Bazzite, ...) have dnf, but it can't install there.
    if uxplay::on_path("rpm-ostree").is_some() {
        return None;
    }
    INSTALLERS.into_iter().find(|i| uxplay::on_path(i[0]).is_some())
}

/// Installs UxPlay from the distribution; the system asks for the password.
#[cfg(unix)]
pub fn install_uxplay() -> Result<(), String> {
    let command = installer().ok_or("no installer found")?;
    let out = uxplay::host("pkexec")
        .args(command)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    match out.status.code() {
        Some(0) => Ok(()),
        Some(126 | 127) => Err("no permission was given".into()),
        _ => {
            let text = String::from_utf8_lossy(&out.stderr).into_owned();
            Err(text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("the installer failed").to_owned())
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    #[test]
    fn picks_the_preferred_default_route() {
        let routes = "Iface Destination Gateway Flags RefCnt Use Metric Mask MTU Window IRTT\n\
            wlan0 00000000 0102A8C0 0003 0 0 600 00000000 0 0 0\n\
            eth0 00000000 0102A8C0 0003 0 0 100 00000000 0 0 0\n\
            eth0 0002A8C0 00000000 0001 0 0 100 00FFFFFF 0 0 0";
        assert_eq!(super::default_interface(routes).as_deref(), Some("eth0"));
    }

    #[test]
    fn reads_where_wget_was_sent() {
        let answer = "  HTTP/1.1 302 Found\n  Location: https://github.com/a/b/releases/tag/v1\nLocation: x [following]";
        assert_eq!(super::location(answer).as_deref(), Some("https://github.com/a/b/releases/tag/v1"));
    }
}
