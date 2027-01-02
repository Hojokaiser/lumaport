//! LumaPort: shows an iPhone, iPad or Mac screen on this PC.
//!
//! LumaCast's window on top of UxPlay, which does the receiving as a separate program.
#![cfg_attr(windows, windows_subsystem = "windows")]

/// Writes to the log. If nobody reads it any more (the terminal was closed), that is no reason to
/// stop, as it would be for `eprintln!`.
macro_rules! say {
    ($($text:tt)*) => {{
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), $($text)*);
    }};
}

mod config;
mod credit;
mod parts;
mod sister;
mod state;
mod system;
mod uxplay;
#[cfg(windows)]
mod windows;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::mpsc::{channel, Receiver as Wait};

use anyhow::Result;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use config::{Config, TextSize};
use state::{Effect, Key, Receiver, Row, Screen, Target, UiState};
use uxplay::{Event, Running};

slint::include_modules!();

const VERSION: &str = include_str!("../VERSION");

thread_local! {
    static CONTROLLER: RefCell<Weak<Controller>> = const { RefCell::new(Weak::new()) };
}

/// Runs `f` on the UI thread, from any thread.
fn on_ui(f: impl FnOnce(&Rc<Controller>) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(c) = CONTROLLER.with(|c| c.borrow().upgrade()) {
            f(&c);
        }
    });
}

/// Opens one of the sealed credit's web pages.
fn browse(page: fn(&credit::Credit) -> &str) {
    if let Some(credit) = credit::credit() {
        std::thread::spawn(move || sister::browse(page(credit)));
    }
}

/// In LumaPort's folder: the newest versions found, and when.
const NEWS: &str = "updates.toml";

/// Seconds since 1970.
fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

struct Controller {
    window: AppWindow,
    dir: PathBuf,
    state: RefCell<UiState>,
    running: RefCell<Option<Running>>,
    /// Answers once every UxPlay that was told to end has ended.
    ended: RefCell<Option<Wait<()>>>,
    /// Counts UxPlay's starts, so late messages of an ended one are ignored.
    run: Cell<u64>,
    chips: Rc<VecModel<SharedString>>,
    steps: Rc<VecModel<StepItem>>,
    rows: Rc<VecModel<SettingRow>>,
    overview: Rc<VecModel<SharedString>>,
    ticks: Rc<VecModel<StepItem>>,
    details: Rc<VecModel<SettingRow>>,
    about: Rc<VecModel<SettingRow>>,
    terms: Rc<VecModel<SettingRow>>,
    parts: Rc<VecModel<SettingRow>>,
}

impl Controller {
    fn apply(self: &Rc<Self>, f: impl FnOnce(&mut UiState) -> Vec<Effect>) {
        let effects = f(&mut self.state.borrow_mut());
        for effect in effects {
            match effect {
                Effect::Save => {
                    if let Err(e) = self.state.borrow().cfg.save(&self.dir.join("lumaport.toml")) {
                        say!("couldn't save the settings: {e:#}");
                    }
                }
                Effect::Restart => self.restart(false),
                Effect::Check => self.restart(true),
                Effect::Install => self.install(),
                Effect::FocusMain => self.window.invoke_focus_main(),
                Effect::SetFullscreen(on) => self.window.window().set_fullscreen(on),
                Effect::OpenSister => drop(std::thread::spawn(sister::open)),
                Effect::OpenCoffee => browse(|c| &c.coffee),
                Effect::OpenThanks => browse(|c| &c.thanks),
                Effect::LookForUpdates => self.look_for_updates(false),
                Effect::SaveNews => {
                    if let Err(e) = self.state.borrow().news.save(&self.dir.join(NEWS)) {
                        say!("couldn't keep the versions found: {e:#}");
                    }
                }
                Effect::Update(tag) => {
                    // Not again if somebody removed it.
                    let decoder = !self.state.borrow().news.no_openh264;
                    self.update(Box::new(move || system::update(&tag, decoder)));
                }
                Effect::GetOpenh264(version) => self.update(Box::new(move || system::get_openh264(&version))),
                Effect::RemoveOpenh264 => {
                    system::remove_openh264();
                    self.restart(true);
                }
                Effect::DecoderFailed(h265) => {
                    system::decoder_failed(h265);
                    self.restart(true);
                }
                Effect::OpenDownload => browse(|c| &c.download),
            }
        }
        self.render();
    }

    /// Ends the UxPlay that runs, on another thread as it may take two seconds, and then does the
    /// rest there. Its messages no longer count.
    fn end_uxplay(&self, then: impl FnOnce() + Send + 'static) {
        self.run.set(self.run.get() + 1);
        let running = self.running.borrow_mut().take();
        let (done, ended) = channel::<()>();
        let earlier = self.ended.borrow_mut().replace(ended);
        std::thread::spawn(move || {
            if let Some(earlier) = earlier {
                let _ = earlier.recv();
            }
            drop(running);
            // Nothing uses UxPlay's folder now: the moment for an update that is ready.
            let updated = system::finish_update();
            drop(done);
            if updated {
                on_ui(|c| c.restart(true));
            } else {
                then();
            }
        });
    }

    /// Starts UxPlay with the current settings. `look`: looks at the PC first.
    fn restart(self: &Rc<Self>, look: bool) {
        let look = {
            let mut s = self.state.borrow_mut();
            if s.receiver == Receiver::Installing && !look {
                return; // it starts once it is installed
            }
            let look = look || s.checks.is_none() || s.receiver == Receiver::Checking;
            s.receiver = if look { Receiver::Checking } else { Receiver::Starting };
            s.restart_due = false;
            look
        };
        let run = self.run.get() + 1;
        self.end_uxplay(move || {
            let checks = look.then(system::check);
            on_ui(move |c| {
                if c.run.get() == run {
                    if checks.is_some() {
                        c.state.borrow_mut().checks = checks;
                    }
                    c.launch();
                    c.render();
                }
            });
        });
    }

    /// Fills in "Video" and "Sound" once UxPlay runs, or can't: receiving doesn't wait for it.
    fn look_at_decoders(&self) {
        if self.state.borrow().checks.as_ref().is_none_or(|c| c.video.or(c.sound).is_some()) {
            return;
        }
        std::thread::spawn(|| {
            let (video, sound) = system::decoders();
            on_ui(move |c| {
                if let Some(checks) = &mut c.state.borrow_mut().checks {
                    (checks.video, checks.sound) = (video, sound);
                }
                c.render();
            });
        });
    }

    fn install(self: &Rc<Self>) {
        std::thread::spawn(|| {
            let result = system::install_uxplay();
            on_ui(move |c| {
                if let Err(e) = result {
                    c.state.borrow_mut().notice = format!("Not installed: {e}");
                }
                c.restart(true);
                c.render();
            });
        });
    }

    fn look_for_updates(&self, daily: bool) {
        std::thread::spawn(move || {
            let result = system::latest();
            on_ui(move |c| c.apply(|s| if daily { s.looked_daily(result, now()) } else { s.looked(result, VERSION.trim(), now()) }));
        });
    }

    /// Asks for newer versions if a day has passed since the last time.
    fn look_if_due(&self) {
        if self.state.borrow().look_due(now()) {
            self.look_for_updates(true);
        }
    }

    fn update(&self, get: Box<dyn FnOnce() -> Result<(), String> + Send>) {
        std::thread::spawn(move || {
            let result = get();
            on_ui(move |c| c.apply(|s| s.updated(result)));
        });
    }

    /// Starts UxPlay on this (the main) thread, since UxPlay ends with the thread that started it.
    fn launch(self: &Rc<Self>) {
        let mut s = self.state.borrow_mut();
        let Some(checks) = &s.checks else { return };
        let Some(program) = checks.program.clone() else {
            s.missing();
            drop(s);
            return self.look_at_decoders();
        };
        let codecs = checks.codecs.clone();
        let problem = if cfg!(windows) && !checks.avahi {
            Some("LumaPort's dnssd.dll couldn't be written beside UxPlay, so devices wouldn't find this PC.".to_owned())
        } else if s.cfg.pin && !program.knows("-pin") {
            Some(format!("This UxPlay (version {}) can't ask for a PIN. Update it, or turn \"Ask for a PIN\" off.", program.version()))
        } else {
            None
        };
        if let Some(problem) = problem {
            s.receiver = Receiver::Failed(problem);
            drop(s);
            return self.look_at_decoders();
        }
        s.pin = s.cfg.pin.then(uxplay::new_pin);
        s.receiver = Receiver::Starting;
        if let Err(e) = uxplay::write_options(&s.cfg, &self.dir) {
            say!("couldn't write UxPlay's options file: {e}");
        }
        let args = uxplay::arguments(&s.cfg, s.pin.as_deref(), &self.dir, &program, &codecs);
        let codecs = codecs.environment(s.cfg.software_decoding);
        let run = self.run.get();
        let events = move |event: Event| {
            on_ui(move |c| {
                if c.run.get() == run {
                    if matches!(event, Event::Exited(..)) {
                        c.end_uxplay(|| {}); // clears up what is left of it
                    }
                    let settled = matches!(event, Event::Ready | Event::Exited(..));
                    c.apply(|s| s.event(event));
                    if settled {
                        c.look_at_decoders();
                    }
                }
            })
        };
        match Running::start(&program, &args, &self.dir, codecs, events) {
            Ok(running) => *self.running.borrow_mut() = Some(running),
            Err(e) => s.receiver = Receiver::Failed(format!("{e:#}")),
        }
    }

    fn key(self: &Rc<Self>, name: &str) {
        let key = match name {
            "up" => Key::Up,
            "down" => Key::Down,
            "left" => Key::Left,
            "right" => Key::Right,
            "enter" => Key::Enter,
            "back" => Key::Back,
            "fullscreen" => {
                return self.apply(|s| {
                    let on = !s.cfg.window_fullscreen;
                    s.cfg.window_fullscreen = on;
                    vec![Effect::Save, Effect::SetFullscreen(on)]
                })
            }
            _ => return,
        };
        self.apply(|s| s.key(key, VERSION.trim()));
    }

    fn render(&self) {
        let s = self.state.borrow();
        let w = &self.window;
        w.set_screen(s.screen as i32);
        w.set_receiver_name(s.cfg.name.as_str().into());
        let (status, is_error) = s.status();
        w.set_status_text(status.into());
        w.set_status_error(is_error);
        w.set_error_text(s.error().into());
        w.set_fix_text(s.fix_text().into());
        w.set_page_pin(if s.receiver == Receiver::Ready { s.pin.clone().unwrap_or_default() } else { String::new() }.into());
        sync(&self.chips, (!s.notice.is_empty()).then(|| s.notice.as_str().into()).into_iter().collect());

        w.set_source_name(s.source.as_str().into());
        w.set_pin(if s.pin_wanted { s.pin.clone().unwrap_or_default() } else { String::new() }.into());
        w.set_beam_detail(s.beam_detail().into());
        let step = |label: String, state| StepItem { label: label.into(), state };
        sync(&self.steps, vec![step(format!("Found {}", s.source), 2), step("Starting the picture and sound".into(), 1)]);

        let (share, cap) = match s.cfg.text_size {
            TextSize::Small => (0.75, 13.0),
            TextSize::Medium => (0.85, 16.0),
            TextSize::Large => (1.0, 40.0),
        };
        w.set_text_share(share);
        w.set_text_cap(cap);
        w.set_ready_focus(s.focus as i32);
        w.set_pin_on(s.cfg.pin);
        w.set_sound_on(s.cfg.sound);
        w.set_details_open(s.cfg.details_open);
        w.set_about_open(s.about);
        w.set_asking(s.asking);
        w.set_agree_focused(s.agree_focused);
        w.set_editing_name(s.editing);
        sync(&self.overview, s.overview().into_iter().map(Into::into).collect());
        let ticks = s.ticks().into_iter().map(|(label, known)| step(label, known.map_or(1, |yes| if yes { 2 } else { 0 })));
        sync(&self.ticks, ticks.collect());
        sync_rows(&self.details, s.details().into_iter().map(|r| setting_row(r, false)).collect());
        sync_rows(&self.terms, s.terms().into_iter().map(|r| setting_row(r, false)).collect());
        sync_rows(&self.about, s.about_rows().into_iter().map(|r| setting_row(r, false)).collect());
        w.set_components_open(s.components);
        w.set_can_look(s.can_look());
        w.set_has_update(s.has_update(VERSION.trim()));
        w.set_part_status(s.part_status().into());
        let targets = s.targets(VERSION.trim());
        let target = targets[s.target.min(targets.len() - 1)];
        w.set_look_focused(target == Target::LookForUpdates);
        w.set_close_focused(target == Target::Close);
        let parts = s.parts(VERSION.trim()).into_iter().enumerate().map(|(i, p)| SettingRow {
            tag: p.button.map(|(label, _)| label).unwrap_or_default().into(),
            ..setting_row(p.row, target == Target::Row(i))
        });
        sync_rows(&self.parts, parts.collect());
        let rows = s.rows().into_iter().enumerate();
        sync_rows(&self.rows, rows.map(|(i, r)| setting_row(r, s.screen == Screen::Settings && i == s.row)).collect());
    }
}

/// The network can come up or change while LumaPort waits, so the page looks again now and then.
fn watch_network(c: &Rc<Controller>) {
    if cfg!(feature = "screenshots") {
        return; // example data
    }
    let shown = c.window.window().is_visible() && !c.window.window().is_minimized();
    let mut s = c.state.borrow_mut();
    if !shown || !matches!(s.screen, Screen::Ready | Screen::Settings) {
        return;
    }
    let Some(checks) = &mut s.checks else { return };
    let link = system::link();
    if checks.link != link {
        checks.link = link;
        drop(s);
        c.render();
    }
}

fn setting_row(r: Row, focused: bool) -> SettingRow {
    let options = r.options.iter().enumerate().map(|(i, label)| OptionItem {
        label: (*label).into(),
        selected: i == r.chosen,
    });
    SettingRow {
        kind: r.kind.into(),
        label: r.label.into(),
        hint: r.hint.into(),
        value: r.value.into(),
        options: ModelRc::new(VecModel::from(options.collect::<Vec<_>>())),
        on: r.on,
        focused,
        ..Default::default()
    }
}

/// `sync` for rows. Their options are lists too, which count as changed unless they are the same list.
fn sync_rows(model: &VecModel<SettingRow>, mut rows: Vec<SettingRow>) {
    for (i, row) in rows.iter_mut().enumerate() {
        if let Some(old) = model.row_data(i).filter(|old| old.options.iter().eq(row.options.iter())) {
            row.options = old.options;
        }
    }
    sync(model, rows);
}

/// Updates what has changed in a model, so existing UI items (and their focus) are kept and only
/// those are drawn again.
fn sync<T: Clone + PartialEq + 'static>(model: &VecModel<T>, items: Vec<T>) {
    if model.row_count() != items.len() {
        model.set_vec(items);
        return;
    }
    for (i, item) in items.into_iter().enumerate() {
        if model.row_data(i).as_ref() != Some(&item) {
            model.set_row_data(i, item);
        }
    }
}

fn wire(window: &AppWindow, controller: &Rc<Controller>) {
    /// Connects a callback to a closure that gets the controller first.
    macro_rules! on {
        ($callback:ident, |$c:ident $(, $arg:ident)*| $body:expr) => {
            window.$callback({
                let weak = Rc::downgrade(controller);
                move |$($arg),*| {
                    if let Some($c) = weak.upgrade() {
                        $body
                    }
                }
            })
        };
    }
    let index = |i: i32| i.max(0) as usize;
    on!(on_key, |c, name| c.key(&name));
    on!(on_open_settings, |c| c.apply(|s| s.open_settings()));
    on!(on_close_settings, |c| c.apply(|s| s.close_settings()));
    on!(on_rename, |c| c.apply(|s| s.rename()));
    on!(on_name_edited, |c, text| c.state.borrow_mut().typed = Some(text.into()));
    on!(on_name_accepted, |c| c.apply(|s| s.name_entered()));
    on!(on_toggle_details, |c| c.apply(|s| s.toggle_details()));
    on!(on_disconnect, |c| c.apply(|s| s.disconnect()));
    on!(on_fix, |c| c.apply(|s| s.fix()));
    on!(on_open_sister, |c| c.apply(|_| vec![Effect::OpenSister]));
    on!(on_open_coffee, |c| c.apply(|_| vec![Effect::OpenCoffee]));
    on!(on_open_thanks, |c| c.apply(|_| vec![Effect::OpenThanks]));
    on!(on_open_download, |c| c.apply(|_| vec![Effect::OpenDownload]));
    on!(on_answer, |c, agree| c.apply(|s| s.answer(agree)));
    on!(on_show_about, |c, open| c.apply(|s| {
        s.about = open;
        vec![]
    }));
    on!(on_show_components, |c, open| c.apply(|s| s.show_components(open)));
    on!(on_look_for_updates, |c| c.apply(|s| s.choose(Target::LookForUpdates, VERSION.trim())));
    on!(on_part_clicked, |c, i| c.apply(|s| s.choose(Target::Row(index(i)), VERSION.trim())));
    on!(on_row_clicked, |c, i| c.apply(|s| s.click_row(index(i))));
    on!(on_option_clicked, |c, i, j| c.apply(|s| s.click_option(index(i), index(j))));
}

fn main() -> Result<()> {
    #[cfg(windows)]
    if std::env::args().nth(1).as_deref() == Some(windows::CHECK_VIDEO) {
        std::process::exit(windows::check_video(&std::env::args_os().skip(2).collect::<Vec<_>>()));
    }
    let Some(credit) = credit::credit() else {
        say!("This copy was changed. {} The real app: {}", credit::CHANGED, credit::REAL);
        let window = ChangedCopy::new()?;
        window.set_why(credit::CHANGED.into());
        window.set_real(credit::REAL.into());
        return Ok(window.run()?);
    };
    if std::env::args().any(|a| a == "--version") {
        println!("LumaPort {}", VERSION.trim());
        return Ok(());
    }
    let dir = config::dir()?;
    #[cfg(windows)]
    if let Err(e) = windows::write_licenses(&dir) {
        say!("couldn't write the license texts: {e}");
    }
    let cfg = Config::load(&dir.join("lumaport.toml"));
    let fullscreen = cfg.window_fullscreen;

    let window = AppWindow::new()?;
    // Ties the window to lumaport.desktop (name and icon); needs the window system, so after it.
    #[cfg(unix)]
    slint::set_xdg_app_id(std::env::var("FLATPAK_ID").unwrap_or_else(|_| "lumaport".into()))?;
    window.set_corner_text(VERSION.trim().into());
    window.set_credit(format!("{}\n{}", credit.words.join(" "), credit.page.trim_start_matches("https://").trim_end_matches('/')).into());
    window.set_maker(credit.maker.as_str().into());
    window.set_qr(slint::Image::load_from_svg_data(credit.qr().as_bytes())?);
    let controller = Rc::new(Controller {
        window: window.clone_strong(),
        dir,
        state: RefCell::new(UiState::new(cfg)),
        running: RefCell::default(),
        ended: RefCell::default(),
        run: Cell::new(0),
        chips: Rc::default(),
        steps: Rc::default(),
        rows: Rc::default(),
        overview: Rc::default(),
        ticks: Rc::default(),
        details: Rc::default(),
        about: Rc::default(),
        terms: Rc::default(),
        parts: Rc::default(),
    });
    window.set_chips(controller.chips.clone().into());
    window.set_steps(controller.steps.clone().into());
    window.set_rows(controller.rows.clone().into());
    window.set_overview(controller.overview.clone().into());
    window.set_ticks(controller.ticks.clone().into());
    window.set_details(controller.details.clone().into());
    window.set_about(controller.about.clone().into());
    window.set_terms(controller.terms.clone().into());
    window.set_parts(controller.parts.clone().into());
    CONTROLLER.with(|c| *c.borrow_mut() = Rc::downgrade(&controller));
    wire(&window, &controller);
    controller.state.borrow_mut().remember(parts::News::load(&controller.dir.join(NEWS)));
    controller.render();
    controller.restart(true);
    controller.look_if_due();
    // An app that stays open for days asks again, and so does one that was offline.
    let hourly = slint::Timer::default();
    hourly.start(slint::TimerMode::Repeated, std::time::Duration::from_secs(60 * 60), {
        let weak = Rc::downgrade(&controller);
        move || {
            if let Some(c) = weak.upgrade() {
                c.look_if_due();
            }
        }
    });

    let network = slint::Timer::default();
    network.start(slint::TimerMode::Repeated, std::time::Duration::from_secs(5), {
        let weak = Rc::downgrade(&controller);
        move || {
            if let Some(c) = weak.upgrade() {
                watch_network(&c);
            }
        }
    });

    window.show()?;
    if fullscreen {
        window.window().set_fullscreen(true);
    }
    #[cfg(feature = "screenshots")]
    if let Some(dir) = std::env::var_os("LUMAPORT_SCREENSHOTS") {
        tour::start(controller.clone(), PathBuf::from(dir));
    }
    slint::run_event_loop()?;
    window.hide()?;
    if controller.state.borrow_mut().take_name() {
        controller.apply(|_| vec![Effect::Save]);
    }
    // Ends UxPlay, so the name disappears from the devices' lists.
    controller.running.borrow_mut().take();
    if let Some(ended) = controller.ended.borrow_mut().take() {
        let _ = ended.recv();
    }
    Ok(())
}

/// Developer tool: goes through the screens with example data and saves a PNG of each.
#[cfg(feature = "screenshots")]
mod tour {
    use super::*;
    use std::time::Duration;

    type Step = (&'static str, fn(&Rc<Controller>));

    const STEPS: &[Step] = &[
        ("0-as-started", |_| {}),
        ("1-ready", |c| {
            c.run.set(u64::MAX / 2); // the real UxPlay's messages no longer count
            let mut s = c.state.borrow_mut();
            s.cfg = Config { name: "Living Room".into(), ..Config::default() };
            // Documentation address (RFC 5737), so screenshots show no real one.
            s.checks = Some(system::Checks {
                uxplay: Some("1.73.2".into()),
                avahi: true,
                video: Some(true),
                sound: Some(true),
                link: Some(("Wi-Fi".into(), [192, 0, 2, 10].into())),
                can_install: true,
                program: None,
                package: Some(parts::TESTED.into()),
                codecs: system::Codecs {
                    microsoft: Some(("10.0.26100.1".into(), true)),
                    microsoft_file: Some("10.0.26100.1".into()),
                    hevc: Some(("2.4.43.0".into(), true)),
                    plugin: true,
                    cisco: None,
                },
                contents: vec![("GStreamer", "1.28.10".into()), ("FFmpeg plugin", "1.28.10".into()), ("libplist", "2.7.0".into()), ("OpenSSL", "4.1.1".into())],
            });
            s.receiver = Receiver::Ready;
        }),
        ("2-panel", |c| c.apply(|s| s.open_settings())),
        ("3-details", |c| {
            c.apply(|s| s.close_settings());
            c.state.borrow_mut().cfg.details_open = true;
        }),
        ("4-pin-page", |c| {
            let mut s = c.state.borrow_mut();
            s.cfg.details_open = false;
            s.cfg.pin = true;
            s.pin = Some("4827".into());
        }),
        ("5-pin-wanted", |c| c.apply(|s| s.event(Event::PinWanted))),
        ("6-connecting", |c| c.apply(|s| s.event(Event::Connecting("Sam's iPhone".into())))),
        ("7-beaming", |c| c.apply(|s| s.event(Event::Picture))),
        ("8-ended", |c| c.apply(|s| s.event(Event::Disconnected))),
        ("9-missing", |c| {
            let mut s = c.state.borrow_mut();
            s.notice.clear();
            s.receiver = Receiver::Missing;
            s.checks.as_mut().unwrap().uxplay = None;
        }),
        ("10-about", |c| c.state.borrow_mut().about = true),
        ("11-terms", |c| {
            let mut s = c.state.borrow_mut();
            s.about = false;
            s.missing();
        }),
        ("12-components", |c| {
            let mut s = c.state.borrow_mut();
            s.answer(false);
            s.receiver = Receiver::Ready;
            s.checks.as_mut().unwrap().uxplay = Some("1.73.7".into());
            s.show_components(true);
            s.looked(Ok(parts::Latest { uxplay: "v1.1.0+up1.74.0".into(), lumaport: "v2099.1.1.1.1".into(), openh264: String::new() }), VERSION.trim(), 1);
        }),
        ("13-up-to-date", |c| {
            c.state.borrow_mut().looked(Ok(parts::Latest { uxplay: parts::TESTED.into(), lumaport: "v2026.1.1.1.1".into(), openh264: String::new() }), VERSION.trim(), 1);
        }),
        ("14-update-available", |c| {
            let mut s = c.state.borrow_mut();
            s.show_components(false);
            s.looked_daily(Ok(parts::Latest { uxplay: parts::TESTED.into(), lumaport: "v2099.1.1.1.1".into(), openh264: String::new() }), 1);
        }),
        ("15-update-available-panel", |c| c.apply(|s| s.open_settings())),
        ("16-ciscos-decoder", |c| {
            let mut s = c.state.borrow_mut();
            s.close_settings();
            let codecs = &mut s.checks.as_mut().unwrap().codecs;
            (codecs.microsoft, codecs.hevc) = (None, None);
            codecs.cisco = Some(("2.7.0".into(), "openh264".into()));
            s.show_components(true);
            s.looked(Ok(parts::Latest { uxplay: parts::TESTED.into(), lumaport: "v2026.1.1.1.1".into(), openh264: "2.8.0".into() }), VERSION.trim(), 1);
        }),
        ("17-no-decoder", |c| {
            let mut s = c.state.borrow_mut();
            let codecs = &mut s.checks.as_mut().unwrap().codecs;
            (codecs.cisco, codecs.microsoft_file) = (None, None);
        }),
        ("18-large-text", |c| c.state.borrow_mut().cfg.text_size = TextSize::Large),
    ];

    pub fn start(c: Rc<Controller>, dir: PathBuf) {
        let _ = std::fs::create_dir_all(&dir);
        let next = Cell::new(0);
        let timer = slint::Timer::default();
        timer.start(slint::TimerMode::Repeated, Duration::from_millis(1200), move || {
            let i = next.get();
            if i > 0 {
                match c.window.window().take_snapshot() {
                    Ok(shot) => {
                        let file = std::fs::File::create(dir.join(format!("{}.png", STEPS[i - 1].0))).expect("create PNG");
                        let mut png = png::Encoder::new(std::io::BufWriter::new(file), shot.width(), shot.height());
                        png.set_color(png::ColorType::Rgba);
                        png.write_header().and_then(|mut w| w.write_image_data(shot.as_bytes())).expect("write PNG");
                    }
                    Err(e) => say!("snapshot failed: {e}"),
                }
            }
            let Some((_, step)) = STEPS.get(i) else {
                let _ = slint::quit_event_loop();
                return;
            };
            step(&c);
            c.render();
            next.set(i + 1);
        });
        std::mem::forget(timer);
    }
}
