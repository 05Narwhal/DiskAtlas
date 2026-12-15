// Disk Atlas - A cross-platform filesystem explorer.
//
// Copyright (C) 2026 Julian A. Loy.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
//
// See the LICENSE file for the full license text.

//! Hop in the app (Y5 H3): the one [`Hop`] entity of the process owns the `atlas-hop` service,
//! the list of devices nearby, the pairing window and the questions the service asks the user
//! (a pairing request, the code, an offer of files). The questions are the app's modal; the
//! service's threads wait for the answer on a channel, so no engine call runs on the UI thread.
//! Transfers go through the one copy queue ([`Transfers`], `hop_job.rs`).

use std::collections::HashMap;
use std::future::Future;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use atlas_hop::interrupted::{self, Interrupted};
use atlas_hop::net::NetConfig;
use atlas_hop::pair::{PairError, PairPeer, PairPrompt, PairUi};
use atlas_hop::recv::{Offer, ReceiveOutcome};
use atlas_hop::service::{Decision, NearbyDevice, Service, ServiceConfig, ServiceUi};
use atlas_hop::session::{CancelToken, HopError, Progress as HopProgress};
use atlas_hop::tls::{Fingerprint, Identity};
use atlas_hop::trust::{TrustStore, TrustedDevice, Visibility};
use gpui::{App, AppContext as _, Context, Entity, Global, PathPromptOptions, PromptLevel};

use super::hop_job::{HistoryEntry, HopLog, HopWork, ReceiveWork, SendWork};
use super::settings::{Os, SettingValue, Settings, config_dir};
use super::transfers::{Spec, Transfers, Work};
use crate::components::modal::{self, Extras, Fact};
use crate::format;

/// How often the list of nearby devices is read again.
const POLL: Duration = Duration::from_secs(2);
/// How long "Pair a new device" keeps this device visible to everyone.
pub const PAIRING_WINDOW: Duration = Duration::from_secs(600);
/// How long an offer waits for the user before it counts as declined.
const OFFER_WAIT: Duration = Duration::from_secs(120);
/// How often a waiting service thread looks whether its question is still wanted.
const ASK_POLL: Duration = Duration::from_millis(250);
/// The longest the network profile question may take.
const PROFILE_WAIT: Duration = Duration::from_secs(8);

/// The one Hop of the process.
pub struct SharedHop(pub Entity<Hop>);

impl Global for SharedHop {}

/// What Hop is doing, for the sidebar and Settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// The setting is Off: nothing listens.
    Off,
    Starting,
    Running,
    /// It could not start; the words.
    Failed(String),
}

/// A question the service asks, carried to the UI thread.
enum Request {
    Offer {
        from: TrustedDevice,
        offer: Offer,
        reply: mpsc::Sender<Decision>,
    },
    PairRequest {
        peer: PairPeer,
        reply: mpsc::Sender<bool>,
    },
    PairConfirm {
        prompt: PairPrompt,
        reply: mpsc::Sender<bool>,
    },
    Paired(TrustedDevice),
    ReceiveStarted {
        from: TrustedDevice,
        progress: Arc<HopProgress>,
        cancel: CancelToken,
        ended: mpsc::Receiver<Result<ReceiveOutcome, HopError>>,
    },
}

type Ended = mpsc::Sender<Result<ReceiveOutcome, HopError>>;

/// What the service calls. Every method blocks its own thread until the UI answers.
struct HopUi {
    tx: async_channel::Sender<Request>,
    ended: Mutex<HashMap<Fingerprint, Ended>>,
}

impl HopUi {
    /// Waits for the answer to `request`, as long as `wanted` says the question stands.
    fn ask<T>(
        &self,
        request: Request,
        replies: &mpsc::Receiver<T>,
        wait: Duration,
        wanted: impl Fn() -> bool,
    ) -> Option<T> {
        self.tx.send_blocking(request).ok()?;
        let until = Instant::now() + wait;
        while Instant::now() < until && wanted() {
            match replies.recv_timeout(ASK_POLL) {
                Ok(answer) => return Some(answer),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        }
        None
    }
}

impl PairUi for HopUi {
    fn request(&self, peer: &PairPeer, cancel: &CancelToken) -> bool {
        let (reply, replies) = mpsc::channel();
        let request = Request::PairRequest {
            peer: peer.clone(),
            reply,
        };
        self.ask(request, &replies, OFFER_WAIT, || !cancel.is_cancelled())
            .unwrap_or(false)
    }

    fn confirm(&self, prompt: &PairPrompt) -> bool {
        let (reply, replies) = mpsc::channel();
        let cancel = prompt.cancel.clone();
        let request = Request::PairConfirm {
            prompt: prompt.clone(),
            reply,
        };
        self.ask(request, &replies, OFFER_WAIT, || !cancel.is_cancelled())
            .unwrap_or(false)
    }
}

impl ServiceUi for HopUi {
    fn offer(&self, from: &TrustedDevice, offer: &Offer) -> Decision {
        let (reply, replies) = mpsc::channel();
        let request = Request::Offer {
            from: from.clone(),
            offer: offer.clone(),
            reply,
        };
        self.ask(request, &replies, OFFER_WAIT, || true)
            .unwrap_or(Decision::Decline)
    }

    fn paired(&self, device: &TrustedDevice) {
        self.tx.send_blocking(Request::Paired(device.clone())).ok();
    }

    fn receive_started(
        &self,
        from: &TrustedDevice,
        progress: Arc<HopProgress>,
        cancel: CancelToken,
    ) {
        let (tx, ended) = mpsc::channel();
        self.ended
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(from.fingerprint, tx);
        self.tx
            .send_blocking(Request::ReceiveStarted {
                from: from.clone(),
                progress,
                cancel,
                ended,
            })
            .ok();
    }

    fn receive_ended(&self, from: &TrustedDevice, result: &Result<ReceiveOutcome, HopError>) {
        let sender = self
            .ended
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&from.fingerprint);
        if let Some(sender) = sender {
            // `HopError` is not `Clone`: the queue gets the same words as the same kind.
            let copy = match result {
                Ok(done) => Ok(ReceiveOutcome {
                    files: done.files,
                    bytes: done.bytes,
                    renamed: done.renamed,
                    resumed_bytes: done.resumed_bytes,
                }),
                Err(error) => Err(clone_error(error)),
            };
            sender.send(copy).ok();
        }
    }
}

/// The error again, for the queue's job thread.
fn clone_error(error: &HopError) -> HopError {
    match error {
        HopError::Connection(text) => HopError::Connection(text.clone()),
        HopError::Cancelled => HopError::Cancelled,
        HopError::PeerCancelled => HopError::PeerCancelled,
        HopError::NotPaired => HopError::NotPaired,
        HopError::Declined => HopError::Declined,
        HopError::Busy => HopError::Busy,
        other => HopError::Destination(other.to_string()),
    }
}

/// What the settings ask for.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Wanted {
    visibility: Option<Visibility>,
    name: String,
    dest: PathBuf,
}

/// The name this computer goes by, until the user picks one.
pub fn default_name() -> String {
    ["COMPUTERNAME", "HOSTNAME", "HOST"]
        .iter()
        .find_map(|key| {
            std::env::var(key)
                .ok()
                .filter(|name| !name.trim().is_empty())
        })
        .unwrap_or_else(|| "Disk Atlas".to_owned())
}

/// Where received files go until the user picks a folder: `Downloads/Hop`.
pub fn default_dest() -> PathBuf {
    let home = ["USERPROFILE", "HOME"]
        .iter()
        .find_map(|key| std::env::var_os(key).filter(|value| !value.is_empty()))
        .map_or_else(std::env::temp_dir, PathBuf::from);
    home.join("Downloads").join("Hop")
}

/// A device name as typed, made storable: control characters dropped, trimmed, 40 characters.
pub fn clean_name(typed: &str) -> Option<String> {
    let name: String = typed.chars().filter(|c| !c.is_control()).take(40).collect();
    let name = name.trim().to_owned();
    (!name.is_empty()).then_some(name)
}

/// The visibility word the setting stores.
fn visibility_of(word: &str) -> Option<Visibility> {
    match word {
        "trusted" => Some(Visibility::TrustedOnly),
        "everyone" => Some(Visibility::Everyone),
        _ => None,
    }
}

/// "483 920".
pub fn code_text(code: &str) -> String {
    let (head, tail) = code.split_at(code.len().min(3));
    format!("{head} {tail}")
}

/// "12 files", "3 files and 2 folders".
fn offer_text(offer: &Offer) -> String {
    let files = |n: u64| {
        if n == 1 {
            "1 file".to_owned()
        } else {
            format!("{} files", format::grouped(n))
        }
    };
    match offer.dirs {
        0 => files(offer.files),
        1 => format!("{} and 1 folder", files(offer.files)),
        dirs => format!(
            "{} and {} folders",
            files(offer.files),
            format::grouped(dirs)
        ),
    }
}

type Answer = Pin<Box<dyn Future<Output = Option<usize>>>>;

/// Opens the app's modal on a window and hands back its answer; `None` without a window.
fn ask(
    cx: &mut App,
    level: PromptLevel,
    message: &str,
    detail: &str,
    buttons: &[&str],
    extras: Extras,
) -> Option<Answer> {
    let handle = cx
        .active_window()
        .or_else(|| cx.windows().into_iter().next())?;
    let answer = handle
        .update(cx, |_, window, cx| {
            modal::ask(window, cx, level, message, Some(detail), buttons, extras)
        })
        .ok()?;
    Some(Box::pin(answer))
}

/// Hop.
pub struct Hop {
    transfers: Entity<Transfers>,
    log: Arc<HopLog>,
    ui: Arc<HopUi>,
    dir: Option<PathBuf>,
    service: Option<Arc<Service>>,
    starting: bool,
    error: Option<String>,
    /// What the running service was last told.
    applied: Option<Wanted>,
    nearby: Vec<NearbyDevice>,
    trusted: Vec<TrustedDevice>,
    flagged: Vec<Fingerprint>,
    pairing_until: Option<Instant>,
    pairing: bool,
    public_network: bool,
    unfinished: Vec<Interrupted>,
}

impl Hop {
    /// Makes the process's Hop and starts it when the setting says so. Call once at app start.
    pub fn init(transfers: Entity<Transfers>, cx: &mut App) -> Entity<Self> {
        let dir =
            config_dir(Os::current(), |name| std::env::var_os(name)).map(|dir| dir.join("hop"));
        let (tx, rx) = async_channel::bounded(16);
        let ui = Arc::new(HopUi {
            tx,
            ended: Mutex::new(HashMap::new()),
        });
        let log = Arc::new(HopLog::load(dir.as_ref().map(|dir| dir.join("history"))));
        let entity = cx.new(|cx: &mut Context<Self>| {
            cx.observe_global::<Settings>(|this, cx| this.apply(cx))
                .detach();
            cx.spawn(async move |this, cx| {
                while let Ok(request) = rx.recv().await {
                    if this
                        .update(cx, |this, cx| this.handle(request, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(POLL).await;
                    if this.update(cx, |this, cx| this.tick(cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
            Self {
                transfers,
                log,
                ui,
                dir,
                service: None,
                starting: false,
                error: None,
                applied: None,
                nearby: Vec::new(),
                trusted: Vec::new(),
                flagged: Vec::new(),
                pairing_until: None,
                pairing: false,
                public_network: false,
                unfinished: Vec::new(),
            }
        });
        cx.set_global(SharedHop(entity.clone()));
        entity.update(cx, |this, cx| this.apply(cx));
        entity
    }

    /// The process's Hop, once [`Hop::init`] ran.
    pub fn shared(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<SharedHop>().map(|shared| shared.0.clone())
    }

    // ---- what the views read -----------------------------------------------------------------

    pub fn status(&self) -> Status {
        if let Some(error) = &self.error {
            Status::Failed(error.clone())
        } else if self.service.is_some() {
            Status::Running
        } else if self.starting {
            Status::Starting
        } else {
            Status::Off
        }
    }

    /// Devices on the network now (trusted ones by the user's name for them).
    pub fn nearby(&self) -> &[NearbyDevice] {
        &self.nearby
    }

    /// Every paired device, nearby or not.
    pub fn trusted(&self) -> &[TrustedDevice] {
        &self.trusted
    }

    /// The other device forgot this one: sending to it needs a new pairing.
    pub fn needs_pairing_again(&self, fingerprint: &Fingerprint) -> bool {
        self.flagged.contains(fingerprint)
    }

    /// How long this device stays visible to everyone for a pairing.
    pub fn pairing_left(&self) -> Option<Duration> {
        self.pairing_until
            .map(|until| until.saturating_duration_since(Instant::now()))
    }

    /// Windows calls this network Public, so other devices cannot reach this one.
    pub fn public_network(&self) -> bool {
        self.public_network
    }

    pub fn history(&self) -> Vec<HistoryEntry> {
        self.log.entries()
    }

    pub fn clear_history(&mut self, cx: &mut Context<Self>) {
        self.log.clear();
        cx.notify();
    }

    pub fn unfinished(&self) -> &[Interrupted] {
        &self.unfinished
    }

    pub fn name(cx: &App) -> String {
        Settings::get(cx)
            .text_of("hop.name")
            .and_then(clean_name)
            .unwrap_or_else(default_name)
    }

    pub fn dest(cx: &App) -> PathBuf {
        Settings::get(cx)
            .text_of("hop.dest")
            .filter(|dest| !dest.trim().is_empty())
            .map_or_else(default_dest, PathBuf::from)
    }

    fn wanted(cx: &App) -> Wanted {
        Wanted {
            visibility: visibility_of(Settings::get(cx).choice_of("hop.visibility")),
            name: Self::name(cx),
            dest: Self::dest(cx),
        }
    }

    // ---- the service -------------------------------------------------------------------------

    /// Brings the service in line with the settings: starts it, stops it, renames it.
    fn apply(&mut self, cx: &mut Context<Self>) {
        let wanted = Self::wanted(cx);
        match (&wanted.visibility, &self.service) {
            (None, Some(_)) => {
                // Dropping the service closes the listener and the announcement.
                self.service = None;
                self.applied = None;
                self.nearby.clear();
                self.pairing_until = None;
                cx.notify();
            }
            (None, None) => {
                self.error = None;
            }
            (Some(_), None) => self.start(wanted, cx),
            (Some(_), Some(service)) => {
                if self.applied.as_ref() == Some(&wanted) {
                    return;
                }
                let before = self.applied.replace(wanted.clone());
                if before.as_ref().map(|w| &w.name) != Some(&wanted.name) {
                    service.set_name(&wanted.name).ok();
                }
                if before.as_ref().map(|w| &w.dest) != Some(&wanted.dest) {
                    service.set_dest(wanted.dest.clone());
                    self.refresh_unfinished(cx);
                }
                self.set_effective_visibility(cx);
                cx.notify();
            }
        }
    }

    /// What the service shows: the setting, or everyone while a pairing window is open.
    fn set_effective_visibility(&self, cx: &App) {
        let (Some(service), Some(setting)) = (&self.service, Self::wanted(cx).visibility) else {
            return;
        };
        let shown = if self.pairing_until.is_some() {
            Visibility::Everyone
        } else {
            setting
        };
        service.set_visibility(shown).ok();
    }

    fn start(&mut self, wanted: Wanted, cx: &mut Context<Self>) {
        if self.starting {
            return;
        }
        let Some(dir) = self.dir.clone() else {
            self.error = Some("There is no config folder to keep Hop's keys in.".to_owned());
            cx.notify();
            return;
        };
        self.starting = true;
        self.error = None;
        let ui = Arc::clone(&self.ui);
        let shown = wanted.visibility.unwrap_or(Visibility::TrustedOnly);
        let config = wanted.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let started = cx
                .background_spawn(async move { start_service(&dir, ui, shown, &config) })
                .await;
            let public = if started.is_ok() {
                cx.background_spawn(async { network_is_public() }).await
            } else {
                false
            };
            this.update(cx, |this, cx| {
                this.starting = false;
                match started {
                    Ok(service) => {
                        this.service = Some(service);
                        this.applied = Some(wanted);
                        this.public_network = public;
                        this.refresh_unfinished(cx);
                        this.tick(cx);
                        // The setting may have changed while it started.
                        this.apply(cx);
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        if self
            .pairing_until
            .is_some_and(|until| Instant::now() >= until)
        {
            self.pairing_until = None;
            self.set_effective_visibility(cx);
            changed = true;
        }
        if self.pairing_until.is_some() {
            // The countdown on the sidebar row.
            changed = true;
        }
        let (nearby, trusted) = match &self.service {
            Some(service) => (service.nearby(), service.store().list()),
            None => (Vec::new(), Vec::new()),
        };
        let flagged: Vec<Fingerprint> = trusted
            .iter()
            .map(|device| device.fingerprint)
            .filter(|fingerprint| self.log.is_not_paired(fingerprint))
            .collect();
        if nearby != self.nearby || trusted != self.trusted || flagged != self.flagged {
            self.nearby = nearby;
            self.trusted = trusted;
            self.flagged = flagged;
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    /// Starts or ends the pairing window: this device shows its name to everyone for ten minutes
    /// so that another device can pair with it. Turns Hop on first when it is off.
    pub fn open_pairing(&mut self, cx: &mut Context<Self>) {
        if Settings::get(cx).choice_of("hop.visibility") == "off" {
            Settings::set(cx, "hop.visibility", SettingValue::Choice("trusted"));
        }
        self.pairing_until = Some(Instant::now() + PAIRING_WINDOW);
        self.set_effective_visibility(cx);
        cx.notify();
    }

    pub fn close_pairing(&mut self, cx: &mut Context<Self>) {
        self.pairing_until = None;
        self.set_effective_visibility(cx);
        cx.notify();
    }

    /// Turns Hop on, visible to paired devices only.
    pub fn turn_on(cx: &mut App) {
        Settings::set(cx, "hop.visibility", SettingValue::Choice("trusted"));
    }

    // ---- what Settings changes ---------------------------------------------------------------

    /// The name other devices see; `None` goes back to the computer's own name.
    pub fn set_name(typed: Option<&str>, cx: &mut App) {
        let name = typed.and_then(clean_name).unwrap_or_default();
        Settings::set(cx, "hop.name", SettingValue::Text(name));
    }

    /// The folder received files go into; `None` goes back to Downloads/Hop.
    pub fn set_dest(folder: Option<&std::path::Path>, cx: &mut App) {
        let text = folder
            .map(|folder| folder.display().to_string())
            .unwrap_or_default();
        Settings::set(cx, "hop.dest", SettingValue::Text(text));
    }

    /// Makes the firewall rule for this program (Private and Domain networks), after Windows'
    /// own elevation question. For a just-me install, which could not make it.
    pub fn allow_through_firewall(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let done = cx.background_spawn(async { run_firewall_elevated() }).await;
            this.update(cx, |this, cx| match done {
                Ok(()) => this.say(
                    "Hop is allowed through the Windows firewall on private networks.",
                    false,
                    cx,
                ),
                Err(why) => this.say(&format!("The firewall rule was not made: {why}"), true, cx),
            })
            .ok();
        })
        .detach();
    }

    // ---- paired devices ----------------------------------------------------------------------

    pub fn forget(&mut self, fingerprint: &Fingerprint, cx: &mut Context<Self>) {
        if let Some(service) = &self.service {
            service.store().forget(fingerprint).ok();
        }
        self.log.clear_not_paired(fingerprint);
        self.tick(cx);
        cx.notify();
    }

    pub fn rename_device(&mut self, fingerprint: &Fingerprint, name: &str, cx: &mut Context<Self>) {
        let (Some(service), Some(name)) = (&self.service, clean_name(name)) else {
            return;
        };
        service.store().rename(fingerprint, &name).ok();
        self.tick(cx);
    }

    pub fn set_always_accept(
        &mut self,
        fingerprint: &Fingerprint,
        on: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(service) = &self.service {
            service.store().set_always_accept(fingerprint, on).ok();
        }
        self.tick(cx);
    }

    /// Starts pairing with an unpaired device on the network. The dialogs are the modal.
    pub fn pair(&mut self, device: &NearbyDevice, cx: &mut Context<Self>) {
        let (Some(service), Some(addr)) = (&self.service, device.addrs.first()) else {
            self.say("That device cannot be reached right now.", true, cx);
            return;
        };
        if self.pairing {
            return;
        }
        self.pairing = true;
        let handle = service.pair(*addr);
        let name = device.name.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { handle.wait() }).await;
            this.update(cx, |this, cx| {
                this.pairing = false;
                match result {
                    Ok(device) => {
                        this.log.clear_not_paired(&device.fingerprint);
                        this.say(&format!("Paired with {}.", device.name), false, cx);
                    }
                    Err(PairError::Declined) => {}
                    Err(PairError::PeerDeclined) => {
                        this.say(&format!("{name} declined to pair."), true, cx);
                    }
                    Err(error) => {
                        this.say(&format!("Could not pair with {name}: {error}."), true, cx);
                    }
                }
                this.tick(cx);
            })
            .ok();
        })
        .detach();
    }

    /// The other device forgot this one: forgets it here too and pairs again. The other device
    /// has to be showing itself to everyone (its "Pair a new device").
    pub fn pair_again(&mut self, device: &NearbyDevice, cx: &mut Context<Self>) {
        if let Some(trusted) = &device.trusted {
            self.forget(&trusted.fingerprint, cx);
        }
        let mut fresh = device.clone();
        fresh.trusted = None;
        self.pair(&fresh, cx);
    }

    /// A line in the footer.
    fn say(&self, text: &str, failed: bool, cx: &mut Context<Self>) {
        let text = text.to_owned();
        self.transfers.update(cx, |transfers, cx| {
            transfers.post_device_notice(text, failed, cx)
        });
    }

    // ---- sending -----------------------------------------------------------------------------

    /// Queues a send of `paths` to the paired device `fingerprint`.
    pub fn send(&mut self, fingerprint: Fingerprint, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let Some(service) = self.service.clone() else {
            self.say(
                "Hop is off. Turn it on under Nearby in the sidebar.",
                true,
                cx,
            );
            return;
        };
        let Some(device) = self.nearby.iter().find(|device| {
            device
                .trusted
                .as_ref()
                .is_some_and(|trusted| trusted.fingerprint == fingerprint)
        }) else {
            self.say("That device is not on this network right now.", true, cx);
            return;
        };
        let work = SendWork {
            service,
            to: fingerprint,
            addrs: device.addrs.clone(),
            roots: paths,
            device: device.name.clone(),
            log: Arc::clone(&self.log),
        };
        let spec = Spec {
            work: Work::Hop(HopWork::Send(work.clone())),
            dest: PathBuf::from(sanitise_label(&work.device)),
            total_bytes: None,
            resource_forks: false,
            origin: None,
            place: None,
        };
        self.transfers
            .update(cx, |transfers, cx| transfers.enqueue_spec(spec, cx));
    }

    /// Asks which nearby paired device gets `paths`, then sends.
    pub fn choose_and_send(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        if self.service.is_none() {
            self.offer_to_turn_on(paths, cx);
            return;
        }
        let devices: Vec<(Fingerprint, String)> = self
            .nearby
            .iter()
            .filter_map(|device| {
                device
                    .trusted
                    .as_ref()
                    .map(|trusted| (trusted.fingerprint, device.name.clone()))
            })
            .collect();
        if devices.is_empty() {
            let text = if self.trusted.is_empty() {
                "No paired device yet. Under Nearby, choose Pair a new device on both devices."
            } else {
                "None of your paired devices is on this network right now."
            };
            self.say(text, true, cx);
            return;
        }
        let what = if paths.len() == 1 {
            paths
                .first()
                .and_then(|path| path.file_name())
                .map_or_else(String::new, |name| {
                    format!("\u{201c}{}\u{201d}", name.to_string_lossy())
                })
        } else {
            format!("{} items", paths.len())
        };
        cx.spawn(async move |this, cx| {
            let mut buttons: Vec<String> = devices.iter().map(|(_, name)| name.clone()).collect();
            buttons.push("Cancel".to_owned());
            let options = devices
                .iter()
                .map(|(_, name)| (name.clone().into(), "Paired device on this network".into()))
                .collect();
            let message = format!("Send {what} with Hop");
            let answer = cx
                .update(|cx| {
                    let labels: Vec<&str> = buttons.iter().map(String::as_str).collect();
                    ask(
                        cx,
                        PromptLevel::Info,
                        &message,
                        "Choose the device to send to. It asks its user before anything arrives.",
                        &labels,
                        Extras {
                            options,
                            ..Extras::default()
                        },
                    )
                })
                .ok()
                .flatten();
            let Some(answer) = answer else { return };
            let Some(index) = answer.await else { return };
            if let Some((fingerprint, _)) = devices.get(index) {
                let fingerprint = *fingerprint;
                this.update(cx, |this, cx| this.send(fingerprint, paths, cx))
                    .ok();
            }
        })
        .detach();
    }

    fn offer_to_turn_on(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let answer = cx
                .update(|cx| {
                    ask(
                        cx,
                        PromptLevel::Info,
                        "Hop is off",
                        "Hop sends files to your other devices over the network, encrypted. Turn it on to choose a device. It stays visible to paired devices only.",
                        &["Cancel", "Turn on Hop"],
                        Extras::default(),
                    )
                })
                .ok()
                .flatten();
            let Some(answer) = answer else { return };
            if answer.await == Some(1) {
                cx.update(|cx| Self::turn_on(cx)).ok();
                this.update(cx, |this, cx| {
                    this.say("Hop is starting. Send again in a moment.", false, cx);
                })
                .ok();
            }
            drop(paths);
        })
        .detach();
    }

    /// Opens the file chooser and sends what is picked to `fingerprint`.
    pub fn pick_and_send(&mut self, fingerprint: Fingerprint, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: Some("Send".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await {
                this.update(cx, |this, cx| this.send(fingerprint, paths, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// What a right-click on a paired device offers.
    pub fn device_menu(&mut self, fingerprint: Fingerprint, name: String, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let answer = cx
                .update(|cx| {
                    ask(
                        cx,
                        PromptLevel::Info,
                        &name,
                        "A paired device. Files you send ask its user first, unless they chose always accept.",
                        &["Send files\u{2026}", "Forget this device", "Cancel"],
                        Extras {
                            options: vec![
                                ("Send files\u{2026}".into(), "Choose files and folders to send".into()),
                                (
                                    "Forget this device".into(),
                                    "It has to be paired again before it can send or receive".into(),
                                ),
                            ],
                            ..Extras::default()
                        },
                    )
                })
                .ok()
                .flatten();
            let Some(answer) = answer else { return };
            match answer.await {
                Some(0) => {
                    this.update(cx, |this, cx| this.pick_and_send(fingerprint, cx)).ok();
                }
                Some(1) => {
                    this.update(cx, |this, cx| this.forget(&fingerprint, cx)).ok();
                }
                _ => {}
            }
        })
        .detach();
    }

    // ---- questions from the service ----------------------------------------------------------

    fn handle(&mut self, request: Request, cx: &mut Context<Self>) {
        match request {
            Request::Offer { from, offer, reply } => {
                let folder = self
                    .applied
                    .as_ref()
                    .map_or_else(default_dest, |w| w.dest.clone());
                cx.spawn(async move |_, cx| {
                    let message = format!("{} wants to send you {}", from.name, offer_text(&offer));
                    let mut detail = format!(
                        "{} will be saved in {}.",
                        format::size(offer.bytes),
                        folder.display()
                    );
                    if offer.resumable {
                        detail.push_str(
                            " An earlier try is on this disk and picks up where it stopped.",
                        );
                    }
                    if offer.renamed > 0 {
                        detail.push_str(&format!(
                            " {} will be renamed because this disk cannot hold their names.",
                            offer.renamed
                        ));
                    }
                    let always = format!("Always accept from {}", from.name);
                    let answer = cx
                        .update(|cx| {
                            ask(
                                cx,
                                PromptLevel::Info,
                                &message,
                                &detail,
                                &["Cancel", "Accept", &always],
                                Extras {
                                    facts: vec![
                                        Fact::new("From", from.name.clone()),
                                        Fact::new("Size", format::size(offer.bytes)),
                                    ],
                                    ..Extras::default()
                                },
                            )
                        })
                        .ok()
                        .flatten();
                    let decision = match answer {
                        Some(answer) => match answer.await {
                            Some(1) => Decision::Accept,
                            Some(2) => Decision::AcceptAlways,
                            _ => Decision::Decline,
                        },
                        None => Decision::Decline,
                    };
                    reply.send(decision).ok();
                })
                .detach();
            }
            Request::PairRequest { peer, reply } => {
                cx.spawn(async move |_, cx| {
                    let message = format!("{} wants to pair with this device", peer.name);
                    let answer = cx
                        .update(|cx| {
                            ask(
                                cx,
                                PromptLevel::Info,
                                &message,
                                "Paired devices can send each other files without setting anything up again. You compare a code next; nothing is saved before you both agree.",
                                &["Cancel", "Pair"],
                                Extras::default(),
                            )
                        })
                        .ok()
                        .flatten();
                    let yes = match answer {
                        Some(answer) => answer.await == Some(1),
                        None => false,
                    };
                    reply.send(yes).ok();
                })
                .detach();
            }
            Request::PairConfirm { prompt, reply } => {
                cx.spawn(async move |_, cx| {
                    let message = format!("Is the code {} on {}?", code_text(&prompt.code), prompt.peer.name);
                    let answer = cx
                        .update(|cx| {
                            ask(
                                cx,
                                PromptLevel::Info,
                                &message,
                                "Look at the other screen. If the codes differ, someone else may be on the network: choose Cancel.",
                                &["Cancel", "The codes match"],
                                Extras {
                                    facts: vec![
                                        Fact::new("Code", code_text(&prompt.code)),
                                        Fact::new("Device", prompt.peer.name.clone()),
                                    ],
                                    ..Extras::default()
                                },
                            )
                        })
                        .ok()
                        .flatten();
                    let yes = match answer {
                        Some(answer) => answer.await == Some(1),
                        None => false,
                    };
                    reply.send(yes).ok();
                })
                .detach();
            }
            Request::Paired(device) => {
                self.log.clear_not_paired(&device.fingerprint);
                self.say(&format!("Paired with {}.", device.name), false, cx);
                self.tick(cx);
            }
            Request::ReceiveStarted {
                from,
                progress,
                cancel,
                ended,
            } => {
                let folder = self
                    .applied
                    .as_ref()
                    .map_or_else(default_dest, |w| w.dest.clone());
                let work = ReceiveWork {
                    device: from.name.clone(),
                    fingerprint: from.fingerprint,
                    folder: folder.clone(),
                    progress,
                    cancel,
                    ended: Arc::new(Mutex::new(Some(ended))),
                    log: Arc::clone(&self.log),
                };
                let spec = Spec {
                    work: Work::Hop(HopWork::Receive(work)),
                    dest: folder,
                    total_bytes: None,
                    resource_forks: false,
                    origin: None,
                    place: None,
                };
                self.transfers
                    .update(cx, |transfers, cx| transfers.enqueue_spec(spec, cx));
            }
        }
    }

    // ---- unfinished transfers ----------------------------------------------------------------

    /// Reads the download folder for transfers that were cut and never resumed.
    pub fn refresh_unfinished(&mut self, cx: &mut Context<Self>) {
        let dest = Self::dest(cx);
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move { interrupted::list(&dest).unwrap_or_default() })
                .await;
            this.update(cx, |this, cx| {
                if this.unfinished != found {
                    this.unfinished = found;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Asks, then removes what the cut transfers left.
    pub fn confirm_discard(&mut self, cx: &mut Context<Self>) {
        let count = self.unfinished.len();
        if count == 0 {
            return;
        }
        cx.spawn(async move |this, cx| {
            let what = if count == 1 {
                "1 unfinished transfer".to_owned()
            } else {
                format!("{count} unfinished transfers")
            };
            let answer = cx
                .update(|cx| {
                    ask(
                        cx,
                        PromptLevel::Warning,
                        &format!("Discard {what}?"),
                        "Their partly received files are deleted, so a cut transfer cannot pick up where it stopped. Files that arrived whole stay.",
                        &["Cancel", "Discard"],
                        Extras::default(),
                    )
                })
                .ok()
                .flatten();
            let Some(answer) = answer else { return };
            if answer.await == Some(1) {
                this.update(cx, |this, cx| this.discard_unfinished(cx)).ok();
            }
        })
        .detach();
    }

    /// Removes what the cut transfers left (their journals and partial files; finished files
    /// stay), after the user said yes.
    pub fn discard_unfinished(&mut self, cx: &mut Context<Self>) {
        let dest = Self::dest(cx);
        let ids: Vec<String> = self
            .unfinished
            .iter()
            .map(|found| found.id.clone())
            .collect();
        cx.spawn(async move |this, cx| {
            let (removed, failed) = cx
                .background_spawn(async move {
                    let mut removed = 0usize;
                    let mut failed = 0usize;
                    for id in &ids {
                        match interrupted::discard(&dest, id) {
                            Ok(_) => removed += 1,
                            Err(_) => failed += 1,
                        }
                    }
                    (removed, failed)
                })
                .await;
            this.update(cx, |this, cx| {
                let text = if failed == 0 {
                    format!("Discarded {removed} unfinished transfers.")
                } else {
                    format!("Discarded {removed}; {failed} could not be removed (one may still be running).")
                };
                this.say(&text, failed > 0, cx);
                this.refresh_unfinished(cx);
            })
            .ok();
        })
        .detach();
    }
}

/// A device name as the one path part the queue's row names its destination by.
fn sanitise_label(name: &str) -> String {
    let label: String = name
        .chars()
        .filter(|c| !matches!(c, '/' | '\\') && !c.is_control())
        .collect();
    if label.is_empty() {
        "device".to_owned()
    } else {
        label
    }
}

/// Opens the identity and trust files and starts the service. Blocking: the background executor.
fn start_service(
    dir: &std::path::Path,
    ui: Arc<HopUi>,
    visibility: Visibility,
    wanted: &Wanted,
) -> Result<Arc<Service>, String> {
    std::fs::create_dir_all(dir)
        .map_err(|error| format!("Hop's folder could not be made: {error}"))?;
    // Best effort: the folder is also made when the first file arrives.
    std::fs::create_dir_all(&wanted.dest).ok();
    let identity =
        Identity::load_or_create(&dir.join("identity")).map_err(|error| error.to_string())?;
    let store = Arc::new(
        TrustStore::open(&dir.join("trusted"), visibility).map_err(|error| error.to_string())?,
    );
    let bind: SocketAddr = SocketAddr::from(([0, 0, 0, 0], 0));
    let config = ServiceConfig {
        name: wanted.name.clone(),
        dest: wanted.dest.clone(),
        bind,
        net: NetConfig::default(),
        discovery: true,
        verify_finished: true,
    };
    Service::start(identity, store, ui, config)
        .map(Arc::new)
        .map_err(|error| format!("Hop could not start: {error}"))
}

/// Makes the Hop rule for this program through an elevated PowerShell (Windows asks once).
/// The same rule as `tools/y5/hop-firewall.ps1` and the installer make.
#[cfg(windows)]
fn run_firewall_elevated() -> Result<(), String> {
    use std::os::windows::process::CommandExt as _;
    use std::process::{Command, Stdio};
    const NO_WINDOW: u32 = 0x0800_0000;
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let program = program.display().to_string().replace('\'', "''");
    let inner = format!(
        "$p='{program}';\
         Get-NetFirewallRule -Group 'Disk Atlas Hop' -ErrorAction SilentlyContinue|\
         Where-Object{{(Get-NetFirewallApplicationFilter -AssociatedNetFirewallRule $_).Program -ieq $p}}|\
         Remove-NetFirewallRule;\
         New-NetFirewallRule -DisplayName 'Disk Atlas Hop' -Group 'Disk Atlas Hop' -Direction Inbound -Action Allow \
         -Protocol UDP -Program $p -Profile Private,Domain | Out-Null"
    );
    let encoded = base64_utf16(&inner);
    let outer = format!(
        "$r=Start-Process powershell.exe -Verb RunAs -WindowStyle Hidden -Wait -PassThru \
         -ArgumentList '-NoProfile','-NonInteractive','-EncodedCommand','{encoded}'; exit $r.ExitCode"
    );
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let output = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &outer])
            .creation_flags(NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        tx.send(output).ok();
    });
    match rx.recv_timeout(Duration::from_secs(120)) {
        Ok(Ok(status)) if status.success() => Ok(()),
        Ok(Ok(_)) => Err("it was declined or the system refused it.".to_owned()),
        Ok(Err(error)) => Err(error.to_string()),
        Err(_) => Err("nothing answered in two minutes.".to_owned()),
    }
}

#[cfg(not(windows))]
fn run_firewall_elevated() -> Result<(), String> {
    Err("this system has no Windows firewall.".to_owned())
}

/// `text` as UTF-16 little endian in base64, the form PowerShell's `-EncodedCommand` takes.
#[cfg(any(windows, test))]
fn base64_utf16(text: &str) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut out = String::with_capacity(bytes.len() / 3 * 4 + 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | (u32::from(b) << (16 - 8 * i as u32)));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(TABLE[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Whether this computer's network is one Windows calls Public (Hop's firewall rule covers
/// Private and Domain networks only). Asked of PowerShell with a time limit; anything unclear
/// says no.
#[cfg(windows)]
fn network_is_public() -> bool {
    use std::os::windows::process::CommandExt as _;
    use std::process::{Command, Stdio};
    const NO_WINDOW: u32 = 0x0800_0000;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let output = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "@(Get-NetConnectionProfile | Where-Object { $_.NetworkCategory -eq 'Public' }).Count",
            ])
            .creation_flags(NO_WINDOW)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        tx.send(output).ok();
    });
    match rx.recv_timeout(PROFILE_WAIT) {
        Ok(Ok(output)) => String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse::<u32>()
            .is_ok_and(|count| count > 0),
        _ => false,
    }
}

#[cfg(not(windows))]
fn network_is_public() -> bool {
    let _ = PROFILE_WAIT;
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cleaned_and_codes_are_spaced() {
        assert_eq!(
            clean_name("  Julian\u{7}'s PC \n"),
            Some("Julian's PC".to_owned())
        );
        assert_eq!(clean_name("  \t "), None);
        assert_eq!(
            clean_name(&"x".repeat(100)).map(|name| name.len()),
            Some(40)
        );
        assert_eq!(code_text("483920"), "483 920");
        assert_eq!(code_text("48"), "48 ");
        assert_eq!(sanitise_label("a/b\\c"), "abc");
        assert_eq!(sanitise_label("//"), "device");
    }

    #[test]
    fn the_encoded_command_is_utf16_base64() {
        // PowerShell's own encoding of "A" is QQA=; "Hi" is SABpAA==.
        assert_eq!(base64_utf16("A"), "QQA=");
        assert_eq!(base64_utf16("Hi"), "SABpAA==");
        assert_eq!(base64_utf16(""), "");
    }

    #[test]
    fn the_setting_words_map_to_visibility() {
        assert_eq!(visibility_of("off"), None);
        assert_eq!(visibility_of("trusted"), Some(Visibility::TrustedOnly));
        assert_eq!(visibility_of("everyone"), Some(Visibility::Everyone));
        assert_eq!(visibility_of("anything else"), None);
    }
}
