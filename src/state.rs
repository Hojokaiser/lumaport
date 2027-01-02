//! What the window shows, without the window: screens, settings rows and keys.

use std::time::Duration;

use crate::config::{clean_name, Config, Output, Resolution, TextSize};
use crate::parts;
use crate::system::{Checks, H264};
use crate::uxplay::Event;

/// Whether to show Windows' texts. For screenshots of them on Linux: LUMAPORT_AS_WINDOWS.
fn on_windows() -> bool {
    cfg!(windows) || cfg!(feature = "screenshots") && std::env::var_os("LUMAPORT_AS_WINDOWS").is_some()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Ready = 0,
    Connecting = 1,
    Beaming = 2,
    Settings = 3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Bar = 0,
    Name = 1,
    Panel = 2,
    Fix = 3,
    /// The line that opens LumaCast.
    Sister,
    Coffee,
    Download,
    Components,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Back,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    Save,
    /// Start UxPlay again (also ends a beam).
    Restart,
    Install,
    /// Look at the PC again, then start.
    Check,
    FocusMain,
    SetFullscreen(bool),
    /// Open LumaCast.
    OpenSister,
    /// Open the coffee link.
    OpenCoffee,
    /// Open the web page's part with the coffee, as the QR code does.
    OpenThanks,
    /// Open the web page's downloads.
    OpenDownload,
    /// Ask the makers' pages for newer versions.
    LookForUpdates,
    /// Keep what they answered.
    SaveNews,
    /// Get this package of UxPlay.
    Update(String),
    /// Get this version of Cisco's decoder from Cisco.
    GetOpenh264(String),
    RemoveOpenh264,
    /// A video decoder gave up (true: the one for H.265): go on with the next one.
    DecoderFailed(bool),
}

/// What is known about newer versions.
#[derive(Clone, Debug, PartialEq)]
pub enum Updates {
    Unknown,
    Checking,
    Known(parts::Latest),
    /// Getting this package of UxPlay.
    Loading(String),
    /// Getting this version of OpenH264; "" is the newest.
    LoadingOpenh264(String),
}

/// What a button on the Components page does.
#[derive(Clone, Debug, PartialEq)]
pub enum PartAction {
    OpenDownload,
    Install,
    Update(String),
    GetOpenh264(String),
    RemoveOpenh264,
}

/// What can be chosen on the Components page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    LookForUpdates,
    Row(usize),
    Close,
}

/// A line of the Components page, with its button.
pub struct Part {
    pub row: Row,
    pub button: Option<(String, PartAction)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowId {
    None,
    Pin,
    Sound,
    FixedPorts,
    LookDaily,
    Resolution,
    Fps,
    PictureFullscreen,
    InStep,
    Software,
    Output,
    TextSize,
}

pub struct Row {
    pub id: RowId,
    pub kind: &'static str,
    pub label: &'static str,
    pub hint: String,
    pub value: String,
    /// Choices, and which one is chosen.
    pub options: &'static [&'static str],
    pub chosen: usize,
    pub on: bool,
}

impl Row {
    fn new(id: RowId, kind: &'static str, label: &'static str) -> Row {
        Row { id, kind, label, hint: String::new(), value: String::new(), options: &[], chosen: 0, on: false }
    }
    fn heading(label: &'static str) -> Row {
        Row::new(RowId::None, "heading", label)
    }
    fn kv(label: &'static str, value: impl Into<String>) -> Row {
        Row { value: value.into(), ..Row::new(RowId::None, "kv", label) }
    }
    fn note(value: &str) -> Row {
        Row { value: value.into(), ..Row::new(RowId::None, "note", "") }
    }
    fn toggle(id: RowId, label: &'static str, on: bool, hint: &str) -> Row {
        Row { on, hint: hint.into(), ..Row::new(id, "toggle", label) }
    }
    fn choice(id: RowId, label: &'static str, options: &'static [&'static str], chosen: usize) -> Row {
        Row { options, chosen, value: options[chosen].into(), ..Row::new(id, "choice", label) }
    }
}

/// How far UxPlay is.
#[derive(Clone, Debug, PartialEq)]
pub enum Receiver {
    Checking,
    Installing,
    Missing,
    Starting,
    Ready,
    Failed(String),
}

pub struct UiState {
    pub cfg: Config,
    pub checks: Option<Checks>,
    pub receiver: Receiver,
    pub screen: Screen,
    pub focus: Focus,
    pub row: usize,
    pub editing: bool,
    /// What has been typed as the new name so far.
    pub typed: Option<String>,
    pub about: bool,
    /// The Components page is open, and which of its buttons the keys are on.
    pub components: bool,
    pub target: usize,
    pub updates: Updates,
    pub news: parts::News,
    pub part_note: String,
    /// The page that asks before anything is downloaded is open.
    pub asking: bool,
    /// On that page the remote or keyboard is on "Agree".
    pub agree_focused: bool,
    /// It opened by itself already (once per start is enough).
    asked: bool,
    /// The PIN of the running UxPlay.
    pub pin: Option<String>,
    pub pin_wanted: bool,
    pub source: String,
    pub picture: bool,
    pub sound: bool,
    pub notice: String,
    /// The settings when the panel was opened.
    before: Option<Config>,
    /// Settings changed while a device connected: start again once it leaves.
    pub restart_due: bool,
    /// And then look at the decoders again.
    recheck: bool,
}

impl UiState {
    pub fn new(cfg: Config) -> Self {
        Self {
            cfg,
            checks: None,
            receiver: Receiver::Checking,
            screen: Screen::Ready,
            focus: Focus::Panel,
            row: 0,
            editing: false,
            typed: None,
            about: false,
            components: false,
            target: 0,
            updates: Updates::Unknown,
            news: parts::News::default(),
            part_note: String::new(),
            asking: false,
            agree_focused: false,
            asked: false,
            pin: None,
            pin_wanted: false,
            source: String::new(),
            picture: false,
            sound: false,
            notice: String::new(),
            before: None,
            restart_due: false,
            recheck: false,
        }
    }

    pub fn event(&mut self, event: Event) -> Vec<Effect> {
        match event {
            Event::Ready => {
                self.receiver = Receiver::Ready;
                self.end_beam("");
            }
            Event::PinWanted => {
                self.pin_wanted = true;
                self.source = "your device".into();
                return self.leave_page(Screen::Connecting);
            }
            Event::Connecting(name) => {
                self.pin_wanted = false;
                self.source = name;
                // A second request from the beaming device changes nothing on screen.
                if self.screen != Screen::Beaming {
                    return self.leave_page(Screen::Connecting);
                }
            }
            Event::Picture => {
                self.picture = true;
                return self.leave_page(Screen::Beaming);
            }
            Event::Sound => {
                self.sound = true;
                return self.leave_page(Screen::Beaming);
            }
            Event::PictureEnded => self.picture = false,
            Event::Disconnected => {
                self.end_beam("Disconnected");
                return self.restart_if_due();
            }
            Event::Lost => {
                self.end_beam("The connection to the device was lost");
                return self.restart_if_due();
            }
            Event::DecoderFailed(h265) => {
                self.end_beam("The video decoder failed. Please connect again: another one is used now.");
                return vec![Effect::DecoderFailed(h265)];
            }
            Event::Exited(error, ran) => {
                self.end_beam("");
                // Closing the picture's window ends UxPlay; be ready for the next beam.
                if self.receiver == Receiver::Ready && ran > Duration::from_secs(5) {
                    return vec![Effect::Restart];
                }
                self.receiver = Receiver::Failed(error.unwrap_or_else(|| "UxPlay stopped unexpectedly".into()));
            }
        }
        vec![]
    }

    fn restart_if_due(&mut self) -> Vec<Effect> {
        let effect = if std::mem::take(&mut self.recheck) { Effect::Check } else { Effect::Restart };
        std::mem::take(&mut self.restart_due).then_some(effect).into_iter().collect()
    }

    fn end_beam(&mut self, notice: &str) {
        if matches!(self.screen, Screen::Connecting | Screen::Beaming) {
            self.screen = Screen::Ready;
            self.notice = notice.into();
        }
        self.source.clear();
        self.pin_wanted = false;
        self.picture = false;
        self.sound = false;
    }

    /// Goes from the page to a device's screen. Changed settings are kept, and used from the
    /// next start on: starting again now would end the beam.
    fn leave_page(&mut self, to: Screen) -> Vec<Effect> {
        let renamed = self.take_name();
        self.restart_due |= renamed || self.before.take().is_some_and(|old| self.cfg.needs_restart(&old));
        if self.source.is_empty() {
            self.source = "Your device".into(); // older versions of UxPlay don't say its name
        }
        self.about = false;
        self.components = false;
        self.notice.clear();
        self.screen = to;
        if renamed { vec![Effect::Save, Effect::FocusMain] } else { vec![Effect::FocusMain] }
    }

    pub fn disconnect(&mut self) -> Vec<Effect> {
        self.end_beam("");
        vec![Effect::Restart]
    }

    // ------------------------------------------------------------ the page

    pub fn status(&self) -> (String, bool) {
        let on = match self.checks.as_ref().and_then(|c| c.link.as_ref()) {
            Some((kind, ip)) => format!(" on {kind} · {ip}"),
            None => String::new(),
        };
        match &self.receiver {
            Receiver::Checking | Receiver::Starting => ("Starting…".into(), false),
            Receiver::Installing => ("Installing UxPlay…".into(), false),
            Receiver::Missing => ("UxPlay is needed to receive, and isn't installed yet".into(), true),
            Receiver::Ready if on.is_empty() => ("Not connected to a network".into(), true),
            Receiver::Ready => (format!("Ready to receive{on}"), false),
            Receiver::Failed(_) => ("Can't receive right now".into(), true),
        }
    }

    pub fn error(&self) -> String {
        match &self.receiver {
            Receiver::Failed(why) => why.clone(),
            Receiver::Missing if !self.can_install() && on_windows() => "LumaPort can't install UxPlay on this PC. It needs 64-bit Windows 10 (2018) or newer.".into(),
            Receiver::Missing if !self.can_install() => "Your Linux distribution doesn't offer UxPlay for automatic installation. Install UxPlay yourself (github.com/FDH2/UxPlay), then press Try again.".into(),
            _ => String::new(),
        }
    }

    fn can_install(&self) -> bool {
        self.checks.as_ref().is_some_and(|c| c.can_install)
    }

    pub fn fix_text(&self) -> &'static str {
        match self.receiver {
            Receiver::Missing if self.can_install() => "Install UxPlay",
            Receiver::Missing | Receiver::Failed(_) => "Try again",
            _ => "",
        }
    }

    pub fn fix(&mut self) -> Vec<Effect> {
        match self.fix_text() {
            "" => vec![],
            "Install UxPlay" => {
                self.ask();
                vec![]
            }
            _ => {
                self.receiver = Receiver::Checking;
                self.notice.clear();
                vec![Effect::Check]
            }
        }
    }

    /// UxPlay isn't on this PC: explain and ask, by itself only once.
    pub fn missing(&mut self) {
        self.receiver = Receiver::Missing;
        if self.can_install() && !self.asked {
            self.ask();
        }
    }

    fn ask(&mut self) {
        self.asked = true;
        self.asking = true;
        self.agree_focused = false;
    }

    /// The answer. Nothing is downloaded without a yes.
    pub fn answer(&mut self, agree: bool) -> Vec<Effect> {
        if !std::mem::take(&mut self.asking) || !agree {
            return vec![];
        }
        self.receiver = Receiver::Installing;
        self.notice.clear();
        vec![Effect::Install]
    }

    /// Shown once, before the first installation.
    pub fn terms(&self) -> Vec<Row> {
        let intro = if on_windows() {
            "LumaPort is only the window. These programs do the rest. They are not part of LumaPort; if you agree, it downloads them (about 80 MB)."
        } else {
            "LumaPort is only the window. These programs do the rest. They are not part of LumaPort; if you agree, your system installs them and asks for your password."
        };
        let mut rows = vec![Row::note(intro)];
        rows.extend(legal_rows(on_windows()));
        rows
    }

    pub fn beam_detail(&self) -> &'static str {
        match (self.picture, self.sound) {
            (true, _) if on_windows() => "The picture is in its own window. Alt + Enter there switches full screen on or off.",
            (true, _) => "The picture is in its own window. F11 there switches full screen on or off.",
            (false, true) => "Playing sound.",
            (false, false) => "Waiting for the picture…",
        }
    }

    pub fn ticks(&self) -> Vec<(String, Option<bool>)> {
        let c = self.checks.as_ref();
        let link = c.and_then(|c| c.link.as_ref());
        vec![
            ("UxPlay".into(), c.map(|c| c.uxplay.is_some())),
            (link.map_or("Network".into(), |(kind, _)| kind.clone()), c.map(|_| link.is_some())),
            ("Can be found".into(), c.map(|c| c.avahi)),
            ("Video".into(), c.and_then(|c| c.video)),
            ("Sound".into(), c.and_then(|c| c.sound)),
        ]
    }

    pub fn details(&self) -> Vec<Row> {
        let Some(c) = &self.checks else { return vec![] };
        let decoder = |known, what: &str| match known {
            Some(true) => format!("{what} can be decoded"),
            Some(false) => "Missing: GStreamer's FFmpeg plugin (libav)".into(),
            None => "Can't tell (gst-inspect-1.0 isn't installed)".into(),
        };
        vec![
            Row::kv(
                "UxPlay",
                match c.uxplay.as_deref() {
                    Some("") => "Installed".into(),
                    Some(v) => format!("Version {v}, does the receiving"),
                    None => "Not installed".to_owned(),
                },
            ),
            Row::kv(
                "Network",
                match &c.link {
                    Some((kind, ip)) => format!("{kind} · {ip}. Your device must be on the same network"),
                    None => "Not connected".into(),
                },
            ),
            Row::kv(
                "Can be found",
                match (on_windows(), c.avahi) {
                    (true, true) => "Windows announces this PC",
                    (true, false) => "LumaPort's dnssd.dll couldn't be written beside UxPlay",
                    (false, true) => "Avahi is running and announces this PC",
                    (false, false) => "Avahi isn't running: start avahi-daemon",
                },
            ),
            Row::kv("Video", decoder(c.video, "H.264 video")),
            Row::kv("Sound", decoder(c.sound, "AAC sound")),
        ]
    }

    pub fn about_rows(&self) -> Vec<Row> {
        let mut rows = vec![
            Row::kv("What it is", "Shows the screen of an iPhone, iPad or Mac on this PC. The sister app of LumaCast."),
            Row::kv("Made with", "Slint, and the Inter font (SIL Open Font License)."),
            Row::kv(
                "License",
                if crate::config::portable().is_some() {
                    r"GNU GPL version 3 with credit terms. No warranty. All license texts: Data\settings\licenses.txt in the LumaPortPortable folder"
                } else if on_windows() {
                    r"GNU GPL version 3 with credit terms. No warranty. All license texts: %LOCALAPPDATA%\LumaPort\licenses.txt"
                } else {
                    "GNU GPL version 3 with credit terms. No warranty."
                },
            ),
            Row::kv("Trademarks", "Compatible with AirPlay. AirPlay, iPhone, iPad and Mac are trademarks of Apple Inc. LumaPort is not affiliated with or endorsed by Apple."),
        ];
        rows.extend(legal_rows(on_windows()));
        rows
    }

    // ------------------------------------------------------------ settings

    pub fn rows(&self) -> Vec<Row> {
        let c = &self.cfg;
        let ports = if c.fixed_ports { "TCP 7000, 7001, 7100 · UDP 5353, 6000, 6001, 7011" } else { "For a firewall that needs known ports" };
        let resolution_hint = if c.resolution == Resolution::Uhd { "Uses H.265; needs a fast PC" } else { "" };
        let no_hevc = on_windows() && self.checks.as_ref().is_some_and(|c| !c.codecs.has_h265());
        let resolution_hint = if no_hevc && !resolution_hint.is_empty() { "Needs Microsoft's HEVC extension; 1080p without it" } else { resolution_hint };
        vec![
            Row { on: c.pin, ..Row::new(RowId::Pin, "quick", "Ask for a PIN") },
            Row { on: c.sound, ..Row::new(RowId::Sound, "quick", "Sound") },
            Row::heading("PICTURE"),
            Row {
                hint: resolution_hint.into(),
                ..Row::choice(RowId::Resolution, "Resolution", &["720p", "1080p", "4K"], c.resolution as usize)
            },
            Row::choice(RowId::Fps, "Frame rate", &["30 fps", "60 fps"], (c.fps > 30) as usize),
            Row::toggle(RowId::PictureFullscreen, "Start in full screen", c.picture_fullscreen, if on_windows() { "Alt + Enter in the picture switches it" } else { "F11 in the picture switches it" }),
            Row::toggle(RowId::InStep, "Sound in step", c.in_step, "Off: less delay, sound may drift"),
            Row {
                hint: "Try another if no picture appears".into(),
                ..Row::choice(RowId::Output, "Picture window", if on_windows() { &["Direct3D 11", "Direct3D 12", "Automatic"] } else { &["Standard", "OpenGL", "Automatic"] }, c.output as usize)
            },
            Row::toggle(RowId::Software, "Software decoding", c.software_decoding, "If the picture is broken or green"),
            Row::heading("NETWORK"),
            Row::toggle(RowId::FixedPorts, "Fixed ports", c.fixed_ports, ports),
            Row::heading("UPDATES"),
            Row::toggle(RowId::LookDaily, "Tell me about updates", c.look_daily, "Asks GitHub once a day"),
            Row::heading("DISPLAY"),
            Row { kind: "slider", ..Row::choice(RowId::TextSize, "Text size", &["Small", "Medium", "Large"], c.text_size as usize) },
        ]
    }

    pub fn overview(&self) -> Vec<String> {
        let c = &self.cfg;
        let pick = |id| self.rows().into_iter().find(|r| r.id == id).map(|r| r.value).unwrap_or_default();
        vec![
            pick(RowId::Resolution),
            pick(RowId::Fps),
            if c.picture_fullscreen { "Full screen" } else { "Window" }.into(),
            if c.fixed_ports { "Fixed ports" } else { "Any ports" }.into(),
        ]
    }

    pub fn open_settings(&mut self) -> Vec<Effect> {
        self.before = Some(self.cfg.clone());
        let renamed = self.take_name();
        self.row = 0;
        self.screen = Screen::Settings;
        if renamed { vec![Effect::Save, Effect::FocusMain] } else { vec![Effect::FocusMain] }
    }

    /// UxPlay starts again if it needs to know what was changed.
    pub fn close_settings(&mut self) -> Vec<Effect> {
        self.screen = Screen::Ready;
        self.focus = Focus::Panel;
        let renamed = self.take_name();
        let restart = self.before.take().is_some_and(|old| self.cfg.needs_restart(&old));
        renamed.then_some(Effect::Save).into_iter().chain(restart.then_some(Effect::Restart)).collect()
    }

    /// Every change is saved at once, so none is lost however the app ends.
    pub fn click_row(&mut self, index: usize) -> Vec<Effect> {
        let Some(id) = self.rows().get(index).map(|r| r.id) else { return vec![] };
        let c = &mut self.cfg;
        match id {
            RowId::Pin => c.pin = !c.pin,
            RowId::Sound => c.sound = !c.sound,
            RowId::FixedPorts => c.fixed_ports = !c.fixed_ports,
            RowId::LookDaily => c.look_daily = !c.look_daily,
            RowId::PictureFullscreen => c.picture_fullscreen = !c.picture_fullscreen,
            RowId::InStep => c.in_step = !c.in_step,
            RowId::Software => c.software_decoding = !c.software_decoding,
            _ => return vec![],
        }
        self.row = index;
        vec![Effect::Save]
    }

    pub fn click_option(&mut self, index: usize, option: usize) -> Vec<Effect> {
        let Some(id) = self.rows().get(index).map(|r| r.id) else { return vec![] };
        let old = self.cfg.clone();
        let c = &mut self.cfg;
        match id {
            RowId::Resolution => c.resolution = [Resolution::Hd, Resolution::FullHd, Resolution::Uhd][option.min(2)],
            RowId::Fps => c.fps = [30, 60][option.min(1)],
            RowId::Output => c.output = [Output::Standard, Output::OpenGl, Output::Automatic][option.min(2)],
            RowId::TextSize => c.text_size = [TextSize::Small, TextSize::Medium, TextSize::Large][option.min(2)],
            _ => return vec![],
        }
        self.row = index;
        if self.cfg == old { vec![] } else { vec![Effect::Save] }
    }

    // ------------------------------------------------------------ components

    pub fn show_components(&mut self, open: bool) -> Vec<Effect> {
        self.components = open;
        self.target = 0;
        self.part_note.clear();
        vec![]
    }

    pub fn parts(&self, version: &str) -> Vec<Part> {
        let c = self.checks.as_ref();
        let known = match &self.updates {
            Updates::Known(latest) => Some(latest),
            _ => None,
        };
        let part = |label, version: String, from: &str, button| Part { row: Row { hint: from.into(), ..Row::kv(label, version) }, button };
        let new_lumaport = known.filter(|l| parts::newer(&l.lumaport, version));
        let mut parts = vec![part(
            "LumaPort",
            match new_lumaport {
                Some(l) => format!("{version} · new: {}", l.lumaport.trim_start_matches('v')),
                None => version.into(),
            },
            "github.com/Hojokaiser/lumaport",
            (new_lumaport.is_some() || !on_windows()).then(|| ("Open downloads".into(), PartAction::OpenDownload)),
        )];
        let installed = c.and_then(|c| c.uxplay.clone());
        if !on_windows() {
            let state = match installed.as_deref() {
                Some("") => "Installed".into(),
                Some(v) => v.into(),
                None => "Not installed".into(),
            };
            parts.push(part("UxPlay", state, "Your Linux system installs and updates it", None));
            parts.push(part("GStreamer, FFmpeg", "With your system".into(), "Your Linux system installs and updates them", None));
            return parts;
        }
        let tag = c.and_then(|c| c.package.as_deref());
        let new = known.filter(|l| parts::newer_package(&l.uxplay, tag));
        let busy = matches!(self.updates, Updates::Loading(_) | Updates::LoadingOpenh264(_)) || self.receiver == Receiver::Installing;
        let button = match (&installed, new) {
            _ if busy => None,
            (None, _) if self.can_install() => Some(("Download".into(), PartAction::Install)),
            (None, _) => None,
            (_, Some(l)) => Some(("Update".into(), PartAction::Update(l.uxplay.clone()))),
            _ if tag.is_some_and(|t| t != parts::TESTED) => {
                Some((format!("Back to {}", parts::describe(parts::TESTED).split(',').next().unwrap_or_default()), PartAction::Update(parts::TESTED.into())))
            }
            _ => None,
        };
        let state = match (&installed, tag) {
            (None, _) => "Not installed".into(),
            (Some(_), Some(tag)) => parts::describe(tag),
            (Some(v), None) => v.clone(),
        };
        let state = match new {
            Some(l) if installed.is_some() => format!("{state} · new: {}", parts::describe(&l.uxplay)),
            _ => state,
        };
        parts.push(part("UxPlay", state, "github.com/mbologna/uxplay-windows", button));
        // Two in a row, so the page fits small windows.
        for (label, names) in [("GStreamer, FFmpeg", ["GStreamer", "FFmpeg plugin"]), ("libplist, OpenSSL", ["libplist", "OpenSSL"])] {
            let versions: Vec<_> = c.iter().flat_map(|c| &c.contents).filter(|(n, _)| names.contains(n)).map(|(n, v)| format!("{n} {v}")).collect();
            if !versions.is_empty() {
                parts.push(part(label, versions.join(" · "), "Comes with UxPlay and is updated with it", None));
            }
        }
        if let Some(c) = c {
            parts.extend(self.decoder_parts(c, known, busy).map(|(label, version, from, button)| part(label, version, from, button)));
        }
        parts.push(part("Being found", "Built into Windows".into(), "LumaPort's own dnssd.dll lets UxPlay use it", None));
        parts
    }

    /// Windows: the video decoders, and which one is in use. Microsoft's get no button: Windows updates them.
    #[allow(clippy::type_complexity)]
    fn decoder_parts(&self, c: &Checks, known: Option<&parts::Latest>, busy: bool) -> [(&'static str, String, &'static str, Option<(String, PartAction)>); 3] {
        let v = &c.codecs;
        let used = v.h264();
        let card = |card: bool| if card && !self.cfg.software_decoding { "in use, on the graphics card" } else { "in use" };
        let microsoft = match (&v.microsoft, &v.microsoft_file) {
            (Some((version, on_card)), _) if used == H264::Microsofts => format!("{version} · {}", card(*on_card)),
            (Some((version, _)), _) => format!("{version} · works"),
            (None, Some(version)) => format!("{version} · doesn't work on this PC"),
            (None, None) => "Not in this Windows".into(),
        };
        let new = |version: &str| known.filter(|l| parts::newer(&l.openh264, version)).map(|l| l.openh264.clone());
        let (cisco, button) = match &v.cisco {
            _ if v.microsoft.is_some() => ("Not needed: Microsoft's works".into(), None),
            Some((version, _)) => match new(version) {
                Some(new) => (format!("{version} · in use · new: {new}"), Some(("Update".into(), PartAction::GetOpenh264(new)))),
                None => (format!("{version} · in use"), Some(("Remove".into(), PartAction::RemoveOpenh264))),
            },
            None if c.uxplay.is_none() => ("Comes with UxPlay's download".into(), None),
            None => ("Not downloaded: UxPlay uses its own decoder".into(), Some(("Download".into(), PartAction::GetOpenh264(String::new())))),
        };
        let hevc = match &v.hevc {
            Some((version, on_card)) if self.cfg.resolution == Resolution::Uhd && v.has_h265() => format!("{version} · {}", card(*on_card)),
            Some((version, _)) => format!("{version} · for 4K"),
            None => "Not installed: 4K is shown as 1080p".into(),
        };
        [
            ("Microsoft H.264", microsoft, "Part of Windows, updated by Windows Update", None),
            ("Cisco OpenH264", cisco, "OpenH264 Video Codec provided by Cisco Systems, Inc. · openh264.org", button.filter(|_| !busy)),
            ("Microsoft H.265", hevc, "HEVC extension from the Microsoft Store, updated there", None),
        ]
    }

    /// Windows: no decoder but UxPlay's own, although Cisco's could be downloaded.
    fn lacks_decoder(&self) -> bool {
        self.checks.as_ref().is_some_and(|c| on_windows() && c.uxplay.is_some() && c.codecs.plugin && c.codecs.h264() == H264::UxPlays)
    }

    /// Whether the page can look for updates now.
    pub fn can_look(&self) -> bool {
        !matches!(self.updates, Updates::Checking | Updates::Loading(_) | Updates::LoadingOpenh264(_))
    }

    /// Whether it is time for the daily question.
    pub fn look_due(&self, now: u64) -> bool {
        self.cfg.look_daily && self.can_look() && self.news.is_old(now)
    }

    /// Whether the corner says that there is something new.
    pub fn has_update(&self, version: &str) -> bool {
        if self.lacks_decoder() && !self.news.no_openh264 {
            return true;
        }
        let Updates::Known(latest) = &self.updates else { return false };
        let checks = self.checks.as_ref();
        let uxplay = on_windows()
            && checks.is_some_and(|c| c.uxplay.is_some() && parts::newer_package(&latest.uxplay, c.package.as_deref()))
            && latest.uxplay != self.news.skipped;
        let cisco = checks.and_then(|c| c.codecs.cisco.as_ref()).is_some_and(|(v, _)| parts::newer(&latest.openh264, v));
        self.cfg.look_daily && (uxplay || cisco || parts::newer(&latest.lumaport, version))
    }

    /// What was found on another day still counts.
    pub fn remember(&mut self, news: parts::News) {
        self.updates = news.latest().map_or(Updates::Unknown, Updates::Known);
        self.news = news;
    }

    pub fn part_status(&self) -> String {
        match &self.updates {
            Updates::Checking => "Looking for updates…".into(),
            Updates::Loading(tag) => format!("Downloading UxPlay {} (about 80 MB). You can go on using LumaPort.", parts::describe(tag)),
            Updates::LoadingOpenh264(version) if version.is_empty() => "Downloading the newest OpenH264 from Cisco…".into(),
            Updates::LoadingOpenh264(version) => format!("Downloading OpenH264 {version} from Cisco…"),
            _ => self.part_note.clone(),
        }
    }

    pub fn targets(&self, version: &str) -> Vec<Target> {
        let rows = self.parts(version).into_iter().enumerate().filter(|(_, p)| p.button.is_some()).map(|(i, _)| Target::Row(i));
        self.can_look().then_some(Target::LookForUpdates).into_iter().chain(rows).chain([Target::Close]).collect()
    }

    pub fn choose(&mut self, target: Target, version: &str) -> Vec<Effect> {
        match target {
            Target::Close => return self.show_components(false),
            Target::LookForUpdates if self.can_look() => {
                self.updates = Updates::Checking;
                self.part_note.clear();
                return vec![Effect::LookForUpdates];
            }
            Target::LookForUpdates => {}
            Target::Row(i) => match self.parts(version).into_iter().nth(i).and_then(|p| p.button) {
                Some((_, PartAction::OpenDownload)) => return vec![Effect::OpenDownload],
                Some((_, PartAction::Install)) => {
                    self.components = false;
                    self.ask();
                }
                Some((_, PartAction::Update(tag))) => {
                    self.updates = Updates::Loading(tag.clone());
                    self.part_note.clear();
                    let installed = self.checks.as_ref().and_then(|c| c.package.as_deref());
                    if !parts::newer_package(&tag, installed) {
                        // Going back: the newer one needn't be announced again.
                        self.news.skipped = self.news.uxplay.clone();
                        return vec![Effect::SaveNews, Effect::Update(tag)];
                    }
                    return vec![Effect::Update(tag)];
                }
                Some((_, PartAction::GetOpenh264(version))) => {
                    self.updates = Updates::LoadingOpenh264(version.clone());
                    self.part_note.clear();
                    self.news.no_openh264 = false;
                    return vec![Effect::SaveNews, Effect::GetOpenh264(version)];
                }
                Some((_, PartAction::RemoveOpenh264)) => {
                    self.part_note = "OpenH264 was removed.".into();
                    self.news.no_openh264 = true;
                    return vec![Effect::SaveNews, Effect::RemoveOpenh264];
                }
                None => {}
            },
        }
        vec![]
    }

    /// The answer to the daily question: no messages, whatever it is.
    pub fn looked_daily(&mut self, result: Result<parts::Latest, String>, now: u64) -> Vec<Effect> {
        let Ok(latest) = result else { return vec![] }; // asked again in an hour
        self.keep(&latest, now);
        if self.can_look() {
            self.updates = Updates::Known(latest);
        }
        vec![Effect::SaveNews]
    }

    fn keep(&mut self, latest: &parts::Latest, now: u64) {
        self.news = parts::News { asked: now, lumaport: latest.lumaport.clone(), uxplay: latest.uxplay.clone(), openh264: latest.openh264.clone(), ..std::mem::take(&mut self.news) };
    }

    pub fn looked(&mut self, result: Result<parts::Latest, String>, version: &str, now: u64) -> Vec<Effect> {
        let mut effects = vec![];
        match result {
            Ok(latest) => {
                self.keep(&latest, now);
                effects.push(Effect::SaveNews);
                let tag = self.checks.as_ref().and_then(|c| c.package.as_deref());
                let new = parts::newer_package(&latest.uxplay, tag)
                    || parts::newer(&latest.lumaport, version)
                    || self.checks.as_ref().and_then(|c| c.codecs.cisco.as_ref()).is_some_and(|(v, _)| parts::newer(&latest.openh264, v));
                self.part_note = if new { "" } else { "Everything is up to date." }.into();
                self.updates = Updates::Known(latest);
            }
            Err(e) => {
                self.part_note = format!("Couldn't look for updates: {e}");
                self.updates = self.news.latest().map_or(Updates::Unknown, Updates::Known);
            }
        }
        self.target = 0;
        effects
    }

    /// The new package is ready; it is used from UxPlay's next start on. A running beam isn't ended.
    pub fn updated(&mut self, result: Result<(), String>) -> Vec<Effect> {
        let decoder = matches!(self.updates, Updates::LoadingOpenh264(_));
        self.updates = self.news.latest().map_or(Updates::Unknown, Updates::Known);
        self.target = 0;
        let beaming = matches!(self.screen, Screen::Connecting | Screen::Beaming);
        match result {
            Err(e) => self.part_note = format!("{}: {e}", if decoder { "Not downloaded" } else { "Not updated, the old version stays" }),
            Ok(()) if beaming => {
                self.restart_due = true;
                self.recheck |= decoder;
            }
            Ok(()) if decoder => {
                self.part_note = "OpenH264 is ready.".into();
                return vec![Effect::Check];
            }
            Ok(()) => {
                self.part_note = "The new UxPlay is ready and starts now.".into();
                return vec![Effect::Restart];
            }
        }
        vec![]
    }

    // ------------------------------------------------------------ name

    pub fn rename(&mut self) -> Vec<Effect> {
        self.focus = Focus::Name;
        self.editing = true;
        self.typed = None;
        vec![]
    }

    /// Ends the typing and takes the name; true if it is a new one.
    pub fn take_name(&mut self) -> bool {
        let typed = self.typed.take().filter(|_| std::mem::take(&mut self.editing));
        self.editing = false;
        match typed.and_then(|t| clean_name(&t)) {
            Some(name) if name != self.cfg.name => {
                self.cfg.name = name;
                true
            }
            _ => false,
        }
    }

    /// Enter was pressed, or something else was clicked.
    pub fn name_entered(&mut self) -> Vec<Effect> {
        if !self.editing {
            return vec![];
        }
        match (self.take_name(), &self.before) {
            (false, _) => vec![Effect::FocusMain],
            // With the panel open, closing it starts UxPlay again.
            (true, Some(_)) => vec![Effect::FocusMain, Effect::Save],
            (true, None) => vec![Effect::FocusMain, Effect::Save, Effect::Restart],
        }
    }

    pub fn toggle_details(&mut self) -> Vec<Effect> {
        self.cfg.details_open = !self.cfg.details_open;
        // While the panel is open its own copy must follow, or closing would look like a change.
        if let Some(before) = &mut self.before {
            before.details_open = self.cfg.details_open;
        }
        vec![Effect::Save]
    }

    // ------------------------------------------------------------ keys

    pub fn key(&mut self, key: Key, version: &str) -> Vec<Effect> {
        if self.components && !self.asking {
            let targets = self.targets(version);
            self.target = self.target.min(targets.len() - 1);
            match key {
                Key::Up | Key::Left => self.target = self.target.saturating_sub(1),
                Key::Down | Key::Right => self.target = (self.target + 1).min(targets.len() - 1),
                Key::Enter => return self.choose(targets[self.target], version),
                Key::Back => return self.show_components(false),
            }
            return vec![];
        }
        if self.asking {
            match key {
                Key::Left | Key::Right => self.agree_focused = !self.agree_focused,
                Key::Enter => return self.answer(self.agree_focused),
                Key::Back => return self.answer(false),
                _ => {}
            }
            return vec![];
        }
        if self.about {
            self.about = false;
            return vec![];
        }
        if self.editing {
            if key == Key::Back {
                self.editing = false;
                return vec![Effect::FocusMain];
            }
            return vec![];
        }
        match self.screen {
            Screen::Connecting | Screen::Beaming if key == Key::Enter => self.disconnect(),
            Screen::Connecting if key == Key::Back => self.disconnect(),
            Screen::Connecting | Screen::Beaming => vec![],
            Screen::Ready => self.page_key(key),
            Screen::Settings => self.settings_key(key),
        }
    }

    fn page_key(&mut self, key: Key) -> Vec<Effect> {
        let fix = !self.fix_text().is_empty();
        match (key, self.focus) {
            (Key::Up, Focus::Components) => self.focus = Focus::Download,
            (Key::Up, Focus::Download) => self.focus = Focus::Coffee,
            (Key::Up, Focus::Coffee) => self.focus = Focus::Sister,
            (Key::Up, Focus::Sister) if fix => self.focus = Focus::Fix,
            (Key::Up, Focus::Fix | Focus::Sister) => self.focus = Focus::Name,
            (Key::Up, Focus::Name | Focus::Bar) => self.focus = Focus::Bar,
            (Key::Up, Focus::Panel) => self.focus = Focus::Name,
            (Key::Down, Focus::Bar) => self.focus = Focus::Name,
            (Key::Down, Focus::Name) if fix => self.focus = Focus::Fix,
            (Key::Down, Focus::Name | Focus::Fix) => self.focus = Focus::Sister,
            (Key::Down, Focus::Sister) => self.focus = Focus::Coffee,
            (Key::Down, Focus::Coffee) => self.focus = Focus::Download,
            (Key::Down, Focus::Download) => self.focus = Focus::Components,
            (Key::Right, Focus::Panel) => return self.open_settings(),
            (Key::Right, _) => self.focus = Focus::Panel,
            (Key::Left, Focus::Panel) => self.focus = Focus::Name,
            (Key::Enter, Focus::Bar) => return self.toggle_details(),
            (Key::Enter, Focus::Name) => return self.rename(),
            (Key::Enter, Focus::Panel) => return self.open_settings(),
            (Key::Enter, Focus::Fix) => return self.fix(),
            (Key::Enter, Focus::Sister) => return vec![Effect::OpenSister],
            (Key::Enter, Focus::Coffee) => return vec![Effect::OpenCoffee],
            (Key::Enter, Focus::Download) => return vec![Effect::OpenDownload],
            (Key::Enter, Focus::Components) => return self.show_components(true),
            (Key::Back, _) if self.cfg.window_fullscreen => {
                self.cfg.window_fullscreen = false;
                return vec![Effect::Save, Effect::SetFullscreen(false)];
            }
            _ => {}
        }
        vec![]
    }

    fn settings_key(&mut self, key: Key) -> Vec<Effect> {
        let rows = self.rows();
        let current = &rows[self.row];
        match key {
            Key::Back => return self.close_settings(),
            Key::Up => self.row = (0..self.row).rev().find(|&i| rows[i].id != RowId::None).unwrap_or(self.row),
            Key::Down => self.row = (self.row + 1..rows.len()).find(|&i| rows[i].id != RowId::None).unwrap_or(self.row),
            Key::Left | Key::Right if current.kind == "quick" => self.row = (key == Key::Right) as usize,
            Key::Enter if !current.options.is_empty() => return self.click_option(self.row, (current.chosen + 1) % current.options.len()),
            Key::Left if !current.options.is_empty() => return self.click_option(self.row, current.chosen.saturating_sub(1)),
            Key::Right if !current.options.is_empty() => {
                return self.click_option(self.row, (current.chosen + 1).min(current.options.len() - 1));
            }
            _ => return self.click_row(self.row),
        }
        vec![]
    }
}

/// The other programs, their licenses and what to know about them; also under Info.
fn legal_rows(windows: bool) -> Vec<Row> {
    let mut rows = if windows {
        vec![
            Row::kv("UxPlay", "Receives. GPL 3 or later; parts LGPL 2.1 or later, MIT. Windows build by a third party: github.com/mbologna/uxplay-windows"),
            Row::kv("GStreamer", "Plays. LGPL 2 or later; some plugins GPL 2 or later, MIT, MPL 1.1."),
            Row::kv("FFmpeg", "Decodes sound. GPL 3 or later."),
            Row::kv("H.264 video", "Windows' own decoder. Only if it doesn't work: OpenH264 (BSD 2-Clause), downloaded from Cisco. OpenH264 Video Codec provided by Cisco Systems, Inc."),
            Row::kv("Libraries", "libplist: LGPL 2.1 or later. OpenSSL: Apache 2.0. Others under their own licenses."),
        ]
    } else {
        vec![
            Row::kv("UxPlay", "Receives. GPL 3 or later; parts LGPL 2.1 or later, MIT."),
            Row::kv("GStreamer", "Plays. LGPL 2 or later; some plugins GPL 2 or later, MIT, MPL 1.1."),
            Row::kv("FFmpeg", "Decodes. LGPL 2.1 or later; mostly built as GPL 2 or later."),
            Row::kv("Libraries", "libplist: LGPL 2.1 or later. Avahi: LGPL 2 or later. OpenSSL: Apache 2.0. Others under their own licenses."),
        ]
    };
    rows.push(Row::kv("Good to know", "UxPlay's FairPlay code was reverse engineered, without Apple's approval. In 2004 Apple had a different program, PlayFair, taken offline; that was about iTunes music. Video and sound formats may be patented in your country or region."));
    rows.push(Row::kv("Your responsibility", "Laws differ by country and region. Please check that you're allowed to use these programs where you live. They come without warranty, and the makers of LumaPort accept no liability for them."));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready() -> UiState {
        let mut s = UiState::new(Config::default());
        s.event(Event::Ready);
        s
    }

    #[test]
    fn a_beam_from_start_to_end() {
        let mut s = ready();
        s.event(Event::Connecting("iPhone".into()));
        assert_eq!((s.screen, s.source.as_str()), (Screen::Connecting, "iPhone"));
        s.event(Event::Picture);
        assert_eq!(s.screen, Screen::Beaming);
        s.event(Event::Disconnected);
        assert_eq!((s.screen, s.notice.as_str()), (Screen::Ready, "Disconnected"));
    }

    #[test]
    fn closing_the_picture_starts_again_but_a_failure_does_not_loop() {
        let mut s = ready();
        assert_eq!(s.event(Event::Exited(None, Duration::from_secs(60))), [Effect::Restart]);
        let mut s = ready();
        assert!(s.event(Event::Exited(Some("no".into()), Duration::from_secs(1))).is_empty());
        assert_eq!(s.receiver, Receiver::Failed("no".into()));
        assert_eq!(s.fix_text(), "Try again");
    }

    #[test]
    fn nothing_is_installed_without_a_yes() {
        let mut s = UiState::new(Config::default());
        s.checks = Some(Checks { can_install: true, ..Checks::default() });
        s.missing();
        assert!(s.asking);
        assert!(s.key(Key::Enter, "2026.1.1.1.1").is_empty(), "Enter alone must not agree");
        assert!(!s.asking);
        s.missing();
        assert!(!s.asking, "asks by itself only once");
        assert!(s.fix().is_empty());
        assert!(s.asking);
        assert!(s.answer(false).is_empty());
        assert_eq!(s.receiver, Receiver::Missing);
        s.fix();
        s.key(Key::Right, "2026.1.1.1.1");
        assert_eq!(s.key(Key::Enter, "2026.1.1.1.1"), [Effect::Install]);
        assert_eq!(s.receiver, Receiver::Installing);
        assert!(s.answer(true).is_empty(), "a second click does nothing");
    }

    #[test]
    fn settings_are_saved_at_once_and_apply_when_the_panel_closes() {
        let mut s = ready();
        s.open_settings();
        assert_eq!(s.key(Key::Enter, "2026.1.1.1.1"), [Effect::Save]); // PIN
        assert_eq!(s.key(Key::Back, "2026.1.1.1.1"), [Effect::Restart]);
        assert!(s.cfg.pin);
        s.open_settings();
        assert_eq!(s.click_option(s.rows().len() - 1, 2), [Effect::Save]); // text size
        assert!(s.click_option(s.rows().len() - 1, 2).is_empty(), "nothing new");
        assert!(s.close_settings().is_empty(), "UxPlay needn't know");
        s.open_settings();
        assert!(s.close_settings().is_empty());
    }

    #[test]
    fn a_beam_during_settings_saves_without_ending_it() {
        let mut s = ready();
        s.open_settings();
        assert_eq!(s.click_row(1), [Effect::Save]); // Sound
        assert!(!s.cfg.sound);
        assert!(!s.event(Event::Connecting("Mac".into())).contains(&Effect::Restart));
        assert_eq!(s.screen, Screen::Connecting);
        // Also when the connection breaks off.
        assert_eq!(s.event(Event::Lost), [Effect::Restart]);
        assert!(s.event(Event::Disconnected).is_empty());
    }

    #[test]
    fn a_typed_name_is_kept_unless_escape_is_pressed() {
        let typing = |text: &str| {
            let mut s = ready();
            s.rename();
            s.typed = Some(text.into());
            s
        };
        let mut s = typing("Den");
        assert_eq!(s.name_entered(), [Effect::FocusMain, Effect::Save, Effect::Restart]);
        assert_eq!((s.cfg.name.as_str(), s.editing), ("Den", false));
        assert!(s.name_entered().is_empty(), "leaving the field after Enter changes nothing");
        // Opening the settings keeps it; closing them makes it known.
        let mut s = typing("Den");
        assert!(s.open_settings().contains(&Effect::Save));
        assert_eq!(s.close_settings(), [Effect::Restart]);
        // So does a device that connects meanwhile.
        let mut s = typing("Den");
        assert!(s.event(Event::Connecting("Mac".into())).contains(&Effect::Save));
        assert_eq!(s.event(Event::Disconnected), [Effect::Restart]);
        let mut s = typing("Den");
        s.key(Key::Back, "2026.1.1.1.1");
        assert!(!s.take_name() && s.cfg.name != "Den");
    }

    #[test]
    fn a_device_without_a_name_and_the_way_out() {
        let mut s = ready();
        s.event(Event::Sound); // UxPlay 1.46 doesn't say who connects
        assert_eq!((s.screen, s.source.as_str()), (Screen::Beaming, "Your device"));
        s.event(Event::Disconnected);
        s.event(Event::Connecting("Mac".into()));
        assert_eq!(s.source, "Mac");
        assert_eq!(s.key(Key::Back, "2026.1.1.1.1"), [Effect::Restart], "Escape cancels");
        s.focus = Focus::Bar;
        s.key(Key::Up, "2026.1.1.1.1");
        assert_eq!(s.focus, Focus::Bar);
    }

    #[test]
    fn every_setting_is_reachable_by_keyboard() {
        let mut s = ready();
        s.open_settings();
        let mut seen = vec![s.row];
        for _ in 0..20 {
            s.key(Key::Down, "2026.1.1.1.1");
            if !seen.contains(&s.row) {
                seen.push(s.row);
            }
        }
        assert_eq!(seen.len(), s.rows().iter().filter(|r| r.id != RowId::None).count());
        s.key(Key::Right, "2026.1.1.1.1"); // text size, the last row
        assert_eq!(s.cfg.text_size, TextSize::Large);
    }

    #[test]
    fn the_keyboard_reaches_the_links_in_the_corner() {
        let mut s = UiState::new(Config::default());
        s.receiver = Receiver::Ready;
        s.focus = Focus::Sister;
        s.key(Key::Down, "2026.1.1.1.1");
        assert_eq!(s.key(Key::Enter, "2026.1.1.1.1"), vec![Effect::OpenCoffee]);
        s.key(Key::Down, "2026.1.1.1.1");
        assert_eq!(s.key(Key::Enter, "2026.1.1.1.1"), vec![Effect::OpenDownload]);
        s.key(Key::Up, "2026.1.1.1.1");
        assert_eq!(s.focus, Focus::Coffee);
        s.key(Key::Up, "2026.1.1.1.1");
        assert_eq!(s.focus, Focus::Sister);
    }

    #[test]
    fn the_keyboard_reaches_the_line_that_opens_lumacast() {
        let mut s = UiState::new(Config::default());
        s.receiver = Receiver::Ready;
        s.focus = Focus::Name;
        assert!(s.key(Key::Down, "2026.1.1.1.1").is_empty());
        assert_eq!(s.focus, Focus::Sister);
        assert_eq!(s.key(Key::Enter, "2026.1.1.1.1"), vec![Effect::OpenSister]);
        s.key(Key::Up, "2026.1.1.1.1");
        assert_eq!(s.focus, Focus::Name);
        // With a button for a problem in between.
        s.receiver = Receiver::Failed("x".into());
        s.key(Key::Down, "2026.1.1.1.1");
        assert_eq!(s.focus, Focus::Fix);
        s.key(Key::Down, "2026.1.1.1.1");
        assert_eq!(s.focus, Focus::Sister);
        s.key(Key::Up, "2026.1.1.1.1");
        assert_eq!(s.focus, Focus::Fix);
    }

    #[test]
    fn updates_come_only_when_asked_for_and_never_end_a_beam() {
        let v = "2026.1.1.1.1";
        let mut s = ready();
        s.show_components(true);
        s.looked(Err("no answer".into()), v, 5);
        assert!(s.part_status().contains("no answer"));
        s.looked(Ok(parts::Latest { uxplay: parts::TESTED.into(), lumaport: "v2026.1.1.1.1".into(), openh264: String::new() }), v, 5);
        s.checks = Some(Checks { uxplay: Some("1.73.7".into()), package: Some(parts::TESTED.into()), ..Checks::default() });
        // With a device connected, the new UxPlay waits until it leaves.
        s.event(Event::Connecting("iPhone".into()));
        s.event(Event::Picture);
        assert!(!s.components);
        assert!(s.updated(Ok(())).is_empty());
        assert_eq!(s.event(Event::Disconnected), [Effect::Restart]);
        assert_eq!(s.updated(Ok(())), [Effect::Restart]);
        assert!(s.updated(Err("x".into())).is_empty());
        s.show_components(true);
        s.key(Key::Back, v);
        assert!(!s.components);
    }

    #[test]
    fn a_failed_decoder_ends_the_beam_and_the_next_one_is_used() {
        let mut s = ready();
        s.event(Event::Connecting("iPhone".into()));
        s.event(Event::Picture);
        assert_eq!(s.event(Event::DecoderFailed(false)), [Effect::DecoderFailed(false)]);
        assert!(s.screen == Screen::Ready && !s.notice.is_empty());
    }

    #[test]
    fn each_system_has_its_own_components() {
        let mut s = ready();
        s.checks = Some(Checks { uxplay: Some("1.73.7".into()), ..Checks::default() });
        let parts = s.parts("2026.1.1.1.1");
        let all = parts.iter().map(|p| format!("{} {} {}", p.row.label, p.row.value, p.row.hint)).collect::<String>();
        let windows = ["Microsoft", "Cisco", "Windows", "uxplay-windows"].map(|w| all.contains(w));
        assert_eq!(windows, [cfg!(windows); 4], "{all}");
        assert_eq!(all.contains("Linux"), cfg!(target_os = "linux"));
    }

    /// Microsoft's decoder never gets a button; Cisco's only where it is needed.
    #[test]
    fn the_components_name_the_decoder_in_use() {
        use crate::system::Codecs;
        let mut s = ready();
        let cisco = || Some(("2.7.0".to_owned(), "x.dll".into()));
        let look = |s: &mut UiState, codecs: Codecs, new: &str| {
            let latest = parts::Latest { uxplay: String::new(), lumaport: String::new(), openh264: new.into() };
            let c = Checks { uxplay: Some("1.73.7".into()), codecs, ..Checks::default() };
            s.decoder_parts(&c, Some(&latest), false).map(|(_, text, _, button)| (text, button.map(|b| b.1)))
        };
        let both = Codecs { microsoft: Some(("10.0".into(), true)), cisco: cisco(), plugin: true, ..Codecs::default() };
        assert_eq!(both.h264(), H264::Microsofts);
        assert_eq!(both.environment(false), [("LUMAPORT_H264", "card".into())]);
        assert_eq!(both.environment(true), [("LUMAPORT_H264", "processor".into())]);
        let [ms, c, hevc] = look(&mut s, both, "2.8.0");
        assert_eq!((ms.0.as_str(), ms.1), ("10.0 · in use, on the graphics card", None));
        assert!(c.0.starts_with("Not needed") && c.1.is_none() && hevc.1.is_none());

        let only = Codecs { cisco: cisco(), plugin: true, ..Codecs::default() };
        assert_eq!((only.h264(), only.environment(false)), (H264::Ciscos, vec![("LUMAPORT_H264", "x.dll".into())]));
        let [ms, c, _] = look(&mut s, only.clone(), "2.8.0");
        assert_eq!(ms, ("Not in this Windows".into(), None));
        assert_eq!(c, ("2.7.0 · in use · new: 2.8.0".into(), Some(PartAction::GetOpenh264("2.8.0".into()))));
        assert_eq!(look(&mut s, only.clone(), "2.7.0")[1].1, Some(PartAction::RemoveOpenh264));

        let neither = Codecs { plugin: true, hevc: Some(("2.0".into(), true)), ..Codecs::default() };
        assert!(neither.h264() == H264::UxPlays && !neither.has_h265() && neither.environment(false).is_empty());
        assert_eq!(look(&mut s, neither, "")[1].1, Some(PartAction::GetOpenh264(String::new())));
        // Without the plugin, UxPlay can't use any of them.
        assert_eq!(Codecs { plugin: false, ..only }.h264(), H264::UxPlays);
    }

    #[test]
    fn the_daily_question_is_quiet_and_can_be_turned_off() {
        let (v, day) = ("2026.1.1.1.1", 24 * 60 * 60);
        let mut s = ready();
        assert!(s.look_due(20_000 * day));
        // Offline: no message, and it stays due.
        assert!(s.looked_daily(Err("offline".into()), 20_000 * day).is_empty());
        assert!(s.look_due(20_000 * day) && s.part_status().is_empty() && !s.has_update(v));
        let new = parts::Latest { uxplay: String::new(), lumaport: "v2026.2.1.1.1".into(), openh264: String::new() };
        assert_eq!(s.looked_daily(Ok(new), 20_000 * day), [Effect::SaveNews]);
        assert!(s.has_update(v) && !s.has_update("2026.2.1.1.1") && s.notice.is_empty() && !s.components);
        assert!(!s.look_due(20_000 * day + 3600) && s.look_due(20_001 * day));
        // The next start knows it without asking.
        let mut next = ready();
        next.remember(s.news.clone());
        assert!(next.has_update(v) && !next.look_due(20_000 * day + 7200));
        next.cfg.look_daily = false;
        assert!(!next.has_update(v) && !next.look_due(30_000 * day));
    }
}
