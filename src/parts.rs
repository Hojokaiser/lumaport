//! The parts LumaPort works with on Windows, and where their updates come from: always the page of
//! whoever makes them. UxPlay, GStreamer and FFmpeg come in one package, built to fit each other,
//! so they are updated together. LumaPort asks for the newest versions once a day (a setting turns
//! that off) or when asked to, and gets nothing without a click.
#![cfg_attr(not(windows), allow(dead_code))]

use std::path::Path;

use serde::{Deserialize, Serialize};

/// UxPlay's own project offers no Windows program; this is the build LumaPort uses.
pub const SOURCE: &str = "https://github.com/mbologna/uxplay-windows";
/// The package a first installation gets, and its checksum. tools/make-paf.py reads these lines too.
pub const TESTED: &str = "v1.0.3+up1.73.7";
pub const SHA256: &str = "4ad8d1d772687fcd0cbf0c5ebd0ee04fe7d9f09666545b185750413c440e3e55";
/// The folder it is unpacked to. Also in packaging/windows/portable/installer.ini.
pub const FOLDER: &str = "uxplay";
/// In that folder: which package it is.
pub const TAG_FILE: &str = "lumaport-tag.txt";
pub const LUMAPORT: &str = "https://github.com/Hojokaiser/lumaport";

/// The newest versions, as their pages name them.
#[derive(Clone, Debug, PartialEq)]
pub struct Latest {
    /// "" on Linux, where the system updates it.
    pub uxplay: String,
    pub lumaport: String,
}

/// What was found last, kept in `updates.toml` so that one question a day is enough.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct News {
    /// When it was asked for, in seconds since 1970.
    pub asked: u64,
    pub lumaport: String,
    pub uxplay: String,
    /// The package somebody went back from: no notice about that one.
    pub skipped: String,
}

impl News {
    pub fn load(path: &Path) -> News {
        std::fs::read_to_string(path).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        crate::config::write(path, &toml::to_string(self)?)
    }

    /// A day has passed, or the clock was set back.
    pub fn is_old(&self, now: u64) -> bool {
        now.abs_diff(self.asked) >= 24 * 60 * 60
    }

    pub fn latest(&self) -> Option<Latest> {
        (!self.lumaport.is_empty()).then(|| Latest { uxplay: self.uxplay.clone(), lumaport: self.lumaport.clone() })
    }
}

pub fn zip_url(tag: &str) -> String {
    format!("{SOURCE}/releases/download/{}/uxplay-windows.zip", tag.replace('+', "%2B"))
}

fn numbers(text: &str) -> Option<Vec<u32>> {
    text.split('.').map(|n| n.parse().ok().filter(|_| n.bytes().all(|b| b.is_ascii_digit()))).collect()
}

/// "v1.0.3+up1.73.7": UxPlay's version, then the package's.
fn package(tag: &str) -> Option<(Vec<u32>, Vec<u32>)> {
    let (package, uxplay) = tag.strip_prefix('v')?.split_once("+up")?;
    Some((numbers(uxplay)?, numbers(package)?))
}

/// "1.73.7, package 1.0.3"
pub fn describe(tag: &str) -> String {
    match tag.strip_prefix('v').and_then(|t| t.split_once("+up")) {
        Some((package, uxplay)) => format!("{uxplay}, package {package}"),
        None => tag.to_owned(),
    }
}

/// A package that isn't known counts as older.
pub fn newer_package(new: &str, old: Option<&str>) -> bool {
    package(new).is_some_and(|new| old.and_then(package).is_none_or(|old| new > old))
}

pub fn newer_lumaport(new: &str, old: &str) -> bool {
    match (numbers(new.trim_start_matches('v')), numbers(old.trim())) {
        (Some(new), Some(old)) => new > old,
        _ => false,
    }
}

/// The version in the address that ".../releases/latest" leads to. Anything unexpected is refused,
/// since it becomes part of an address and of what the window shows.
pub fn tag_in(address: &str, source: &str) -> Option<String> {
    let tag = address.trim().strip_prefix(source)?.strip_prefix("/releases/tag/")?.replace("%2B", "+");
    (package(&tag).is_some() || numbers(tag.strip_prefix('v')?).is_some()).then_some(tag)
}

/// The checksum in a ".sha256" file.
pub fn checksum(text: &str) -> Option<String> {
    let sum = text.split_whitespace().next()?;
    (sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit())).then(|| sum.to_ascii_lowercase())
}

/// What else is in the package, from its VERSIONS.txt.
pub fn contents(versions: &str) -> Vec<(&'static str, String)> {
    [("GStreamer", "gstreamer"), ("FFmpeg plugin", "gst-libav"), ("libplist", "libplist"), ("OpenSSL", "openssl")]
        .into_iter()
        .filter_map(|(label, name)| {
            let version = versions.lines().find_map(|l| l.split_once("x86_64-")?.1.strip_prefix(name)?.strip_prefix(' '))?;
            let version = version.trim().rsplit_once('-').map_or(version.trim(), |(v, _)| v);
            version.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.').then(|| (label, version.to_owned()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_compared_by_number() {
        assert!(newer_package("v1.0.4+up1.73.7", Some(TESTED)));
        assert!(newer_package("v1.0.0+up1.74.0", Some(TESTED)));
        assert!(newer_package("v2.0.0+up1.100", Some("v3.0.0+up1.99.9")));
        assert!(!newer_package(TESTED, Some(TESTED)) && !newer_package("v1.0.2+up1.73.7", Some(TESTED)));
        assert!(newer_package(TESTED, None) && !newer_package("nonsense", None));
        assert!(newer_lumaport("v2027.1.2.3.4", "2026.12.27.06.16\n") && !newer_lumaport("v2026.12.26.22.40", "2026.12.27.06.16"));
        assert_eq!(describe(TESTED), "1.73.7, package 1.0.3");
    }

    #[test]
    fn only_expected_addresses_count() {
        let tag = |end: &str| tag_in(&format!("{SOURCE}/releases/tag/{end}"), SOURCE);
        assert_eq!(tag("v1.0.3+up1.73.7").as_deref(), Some(TESTED));
        assert_eq!(tag("v1.0.3%2Bup1.73.7").as_deref(), Some(TESTED));
        assert_eq!(tag("../../evil"), None);
        assert_eq!(tag("v1.0.3+up1.73.7/../x"), None);
        assert_eq!(tag_in("https://example.com/releases/tag/v1", SOURCE), None);
        assert_eq!(tag_in(&format!("{LUMAPORT}/releases/tag/v2026.12.26.22.40"), LUMAPORT).as_deref(), Some("v2026.12.26.22.40"));
        assert_eq!(zip_url(TESTED), "https://github.com/mbologna/uxplay-windows/releases/download/v1.0.3%2Bup1.73.7/uxplay-windows.zip");
    }

    #[test]
    fn reads_checksums_and_contents() {
        assert_eq!(checksum(&format!("{}  uxplay-windows.zip", SHA256.to_uppercase())).as_deref(), Some(SHA256));
        assert_eq!(checksum("<html>"), None);
        let versions = "mingw-w64-ucrt-x86_64-gstreamer 1.28.10-1\r\nmingw-w64-ucrt-x86_64-gst-libav 1.28.10-1\r\n\
            mingw-w64-ucrt-x86_64-openssl 4.1.1-2\r\nUxPlay 1.73.7, dns_sd.h";
        assert_eq!(contents(versions), [("GStreamer", "1.28.10".into()), ("FFmpeg plugin", "1.28.10".into()), ("OpenSSL", "4.1.1".into())]);
    }
}
