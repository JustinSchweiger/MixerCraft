//! Global keyboard shortcuts of the engine.
//!
//! The engine owns the system-wide hotkey listener because it is the process
//! that keeps running when the GUI is closed or hidden in the tray. The
//! listener thread only forwards key events as
//! [`Request::TriggerHotkey`](mixercraft_ipc::Request::TriggerHotkey) into
//! the supervisor's request queue; the supervisor turns each action into an
//! ordinary request ([`plan`]), runs it through the same path as an IPC
//! request (ramped gains, persisted state) and asks the real-time core for
//! the confirmation tone.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use mixercraft_config::{
    Config, DeviceRef, HotkeyAction, HotkeyBinding, HotkeyMode, HotkeySwitch, HotkeysConfig, Sink, Source,
};
use mixercraft_hotkey::{Binding, Combo, Listener};
use mixercraft_ipc::{self as ipc, DeviceChoice, Request};
use mixercraft_platform::capabilities::{self, Feature};
use tracing::{info, warn};

/// Fader range reachable with gain-step shortcuts (dB).
pub const STEP_MIN_DB: f32 = -60.0;
/// Upper end of the fader range (dB).
pub const STEP_MAX_DB: f32 = 12.0;
/// Volume steps in quick succession (a turned knob) play the confirmation
/// tone at most this often, so each tone is heard in full.
const STEP_TONE_INTERVAL: Duration = Duration::from_millis(250);

/// The listener and the state of the registered shortcuts.
#[derive(Debug)]
pub struct Hotkeys {
    listener: Option<Listener>,
    /// Why shortcuts do not work (empty when they do).
    note: String,
    /// Registration result per binding id.
    registered: HashMap<u32, Result<(), String>>,
    /// Hold-mode shortcuts currently held: id → the actions that restore
    /// what the press changed, in the order to run them.
    held: HashMap<u32, Vec<HotkeyAction>>,
    last_tone: Option<Instant>,
}

impl Hotkeys {
    /// Wraps the listener the engine started (or why it could not).
    #[must_use]
    pub fn new(listener: Result<Listener, mixercraft_hotkey::Error>) -> Self {
        match listener {
            Ok(l) => Self { listener: Some(l), ..Self::without_listener("") },
            Err(mixercraft_hotkey::Error::Unsupported) => {
                Self::without_listener(capabilities::support(Feature::GlobalHotkeys).1)
            }
            Err(e) => {
                warn!("global hotkeys unavailable: {e}");
                Self::without_listener(&e.to_string())
            }
        }
    }

    /// No listener: bindings are stored and can be triggered over IPC, but
    /// keys do nothing.
    #[must_use]
    pub fn without_listener(note: &str) -> Self {
        Self { listener: None, note: note.into(), registered: HashMap::new(), held: HashMap::new(), last_tone: None }
    }

    /// Registers the configured shortcuts with the system (replacing all).
    pub fn apply(&mut self, config: &HotkeysConfig) {
        self.held.retain(|id, _| config.bindings.iter().any(|b| b.id == *id));
        let Some(listener) = &self.listener else { return };
        let bindings: Vec<Binding> = config
            .bindings
            .iter()
            .filter_map(|b| b.keys.parse().ok().map(|c| Binding { id: b.id, combo: c, repeat: repeats(b, &c) }))
            .collect();
        self.registered = listener.register(&bindings).into_iter().collect();
        for b in &config.bindings {
            match self.registered.get(&b.id) {
                Some(Ok(())) => info!(keys = %b.keys, "hotkey registered"),
                Some(Err(e)) => warn!(keys = %b.keys, "hotkey inactive: {e}"),
                None => {}
            }
        }
    }

    /// Whether a hold-mode shortcut is held (a further press is a repeat).
    #[must_use]
    pub fn is_held(&self, id: u32) -> bool {
        self.held.contains_key(&id)
    }

    /// Remembers what a hold-mode shortcut restores on release.
    pub fn hold(&mut self, id: u32, restore: Vec<HotkeyAction>) {
        if !restore.is_empty() {
            self.held.insert(id, restore);
        }
    }

    /// What to restore when a shortcut is released (nothing unless it is a
    /// held one).
    pub fn release(&mut self, id: u32) -> Vec<HotkeyAction> {
        self.held.remove(&id).unwrap_or_default()
    }

    /// Strip `i` was removed: held shortcuts must not restore its state on
    /// the strip that took its place.
    pub fn on_strip_removed(&mut self, i: u16) {
        for restore in self.held.values_mut() {
            restore.retain_mut(|a| !a.on_strip_removed(i));
        }
    }

    /// Bus `id` was removed.
    pub fn on_bus_removed(&mut self, id: &str) {
        for restore in self.held.values_mut() {
            restore.retain(|a| a.bus() != Some(id));
        }
    }

    /// Whether to play the confirmation tone now; `step`: for a volume step.
    pub fn tone_due(&mut self, step: bool, now: Instant) -> bool {
        if step && self.last_tone.is_some_and(|t| now.duration_since(t) < STEP_TONE_INTERVAL) {
            return false;
        }
        self.last_tone = Some(now);
        true
    }

    /// Status for clients.
    #[must_use]
    pub fn status(&self, config: &Config) -> ipc::HotkeysStatus {
        let h = &config.hotkeys;
        ipc::HotkeysStatus {
            available: self.listener.is_some(),
            note: self.note.clone(),
            bindings: h
                .bindings
                .iter()
                .filter_map(|b| {
                    let (active, error) = match self.registered.get(&b.id) {
                        Some(Ok(())) => (true, None),
                        Some(Err(e)) => (false, Some(e.clone())),
                        None if self.listener.is_none() => (false, None),
                        None => (false, Some("not registered".into())),
                    };
                    Some(ipc::HotkeyStatus { hotkey: to_ipc(b, config)?, active, error })
                })
                .collect(),
            feedback: ipc::HotkeyFeedback {
                bus: h.feedback_bus.as_deref().and_then(|id| bus_index(config, id)),
                level_db: h.feedback_level_db,
            },
            multi_action: true,
        }
    }
}

/// Volume keys that only move faders repeat while held, as they do for the
/// Windows volume. Nothing else does: a repeated toggle would flicker, and
/// a held letter combination should not run a fader up to its end.
fn repeats(b: &HotkeyBinding, combo: &Combo) -> bool {
    combo.key.is_volume_step() && b.actions.iter().all(HotkeyAction::is_step)
}

fn bus_index(config: &Config, id: &str) -> Option<u16> {
    config.bus_index(id).and_then(|i| u16::try_from(i).ok())
}

/// The device a strip records from, in IPC form.
#[must_use]
pub fn source_choice(s: &Source) -> DeviceChoice {
    match s {
        Source::None => DeviceChoice::None,
        Source::DefaultInput => DeviceChoice::Default,
        Source::Device(d) => DeviceChoice::Device { id: d.id.clone(), name: d.name.clone() },
    }
}

/// The device a bus plays on, in IPC form.
#[must_use]
pub fn sink_choice(s: &Sink) -> DeviceChoice {
    match s {
        Sink::None => DeviceChoice::None,
        Sink::DefaultOutput => DeviceChoice::Default,
        Sink::Device(d) => DeviceChoice::Device { id: d.id.clone(), name: d.name.clone() },
    }
}

/// Whether two choices mean the same device: by id if both have one, else
/// by name (the command line may only know the name).
fn same_device(a: &DeviceChoice, b: &DeviceChoice) -> bool {
    match (a, b) {
        (DeviceChoice::Device { id: Some(a), .. }, DeviceChoice::Device { id: Some(b), .. })
        | (DeviceChoice::Device { name: Some(a), .. }, DeviceChoice::Device { name: Some(b), .. }) => a == b,
        _ => a == b,
    }
}

/// A strip's device in configuration form.
#[must_use]
pub fn source_from(choice: DeviceChoice) -> Source {
    match choice {
        DeviceChoice::None => Source::None,
        DeviceChoice::Default => Source::DefaultInput,
        DeviceChoice::Device { id, name } => Source::Device(DeviceRef { id, name }),
    }
}

/// A bus's device in configuration form.
#[must_use]
pub fn sink_from(choice: DeviceChoice) -> Sink {
    match choice {
        DeviceChoice::None => Sink::None,
        DeviceChoice::Default => Sink::DefaultOutput,
        DeviceChoice::Device { id, name } => Sink::Device(DeviceRef { id, name }),
    }
}

fn switch_to_ipc(s: HotkeySwitch) -> ipc::HotkeySwitch {
    match s {
        HotkeySwitch::Toggle => ipc::HotkeySwitch::Toggle,
        HotkeySwitch::On => ipc::HotkeySwitch::On,
        HotkeySwitch::Off => ipc::HotkeySwitch::Off,
    }
}

fn switch_from_ipc(s: ipc::HotkeySwitch) -> HotkeySwitch {
    match s {
        ipc::HotkeySwitch::Toggle => HotkeySwitch::Toggle,
        ipc::HotkeySwitch::On => HotkeySwitch::On,
        ipc::HotkeySwitch::Off => HotkeySwitch::Off,
    }
}

fn action_to_ipc(a: &HotkeyAction, config: &Config) -> Option<ipc::HotkeyAction> {
    use HotkeyAction as C;
    use ipc::HotkeyAction as I;
    Some(match a {
        C::StripMute { strip, switch } => I::StripMute { strip: *strip, switch: switch_to_ipc(*switch) },
        C::StripSolo { strip, switch } => I::StripSolo { strip: *strip, switch: switch_to_ipc(*switch) },
        C::StripGain { strip, step_db } => I::StripGain { strip: *strip, step_db: *step_db },
        C::StripLevel { strip, db } => I::StripLevel { strip: *strip, db: *db },
        C::StripDevice { strip, source } => I::StripDevice { strip: *strip, choice: source_choice(source) },
        C::Route { strip, bus, switch } => {
            I::Route { strip: *strip, bus: bus_index(config, bus)?, switch: switch_to_ipc(*switch) }
        }
        C::BusMute { bus, switch } => I::BusMute { bus: bus_index(config, bus)?, switch: switch_to_ipc(*switch) },
        C::BusGain { bus, step_db } => I::BusGain { bus: bus_index(config, bus)?, step_db: *step_db },
        C::BusLevel { bus, db } => I::BusLevel { bus: bus_index(config, bus)?, db: *db },
        C::BusDevice { bus, sink } => I::BusDevice { bus: bus_index(config, bus)?, choice: sink_choice(sink) },
    })
}

fn action_from_ipc(a: &ipc::HotkeyAction, config: &Config) -> Result<HotkeyAction, String> {
    use HotkeyAction as C;
    use ipc::HotkeyAction as I;
    let id = |i: u16| config.buses.get(usize::from(i)).map(|b| b.id.clone()).ok_or_else(|| "no such bus".to_string());
    Ok(match a {
        I::StripMute { strip, switch } => C::StripMute { strip: *strip, switch: switch_from_ipc(*switch) },
        I::StripSolo { strip, switch } => C::StripSolo { strip: *strip, switch: switch_from_ipc(*switch) },
        I::StripGain { strip, step_db } => C::StripGain { strip: *strip, step_db: *step_db },
        I::StripLevel { strip, db } => C::StripLevel { strip: *strip, db: *db },
        I::StripDevice { strip, choice } => C::StripDevice { strip: *strip, source: source_from(choice.clone()) },
        I::Route { strip, bus, switch } => C::Route { strip: *strip, bus: id(*bus)?, switch: switch_from_ipc(*switch) },
        I::BusMute { bus, switch } => C::BusMute { bus: id(*bus)?, switch: switch_from_ipc(*switch) },
        I::BusGain { bus, step_db } => C::BusGain { bus: id(*bus)?, step_db: *step_db },
        I::BusLevel { bus, db } => C::BusLevel { bus: id(*bus)?, db: *db },
        I::BusDevice { bus, choice } => C::BusDevice { bus: id(*bus)?, sink: sink_from(choice.clone()) },
    })
}

/// A configured binding in IPC form (`None` if its bus vanished, which a
/// valid configuration rules out).
#[must_use]
pub fn to_ipc(b: &HotkeyBinding, config: &Config) -> Option<ipc::Hotkey> {
    let actions = b.actions.iter().map(|a| action_to_ipc(a, config)).collect::<Option<Vec<_>>>()?;
    let mode = match b.mode {
        HotkeyMode::Toggle => ipc::HotkeyMode::Toggle,
        HotkeyMode::Hold => ipc::HotkeyMode::Hold,
    };
    ipc::Hotkey::new(b.id, b.keys.clone(), mode, actions)
}

/// An IPC binding in configuration form, with the keys written canonically
/// (`alt+ctrl+m` → `Ctrl+Alt+M`). The id is taken as given.
///
/// # Errors
/// Unknown keys or a bus index that does not exist.
pub fn from_ipc(h: &ipc::Hotkey, config: &Config) -> Result<HotkeyBinding, String> {
    let combo: Combo = h.keys.parse()?;
    let actions = h.actions().map(|a| action_from_ipc(a, config)).collect::<Result<Vec<_>, _>>()?;
    let mode = match h.mode {
        ipc::HotkeyMode::Toggle => HotkeyMode::Toggle,
        ipc::HotkeyMode::Hold => HotkeyMode::Hold,
    };
    Ok(HotkeyBinding { id: h.id, keys: combo.to_string(), mode, actions })
}

/// The fader value after a gain step, kept within the fader range.
#[must_use]
pub fn stepped_gain(current_db: f32, step_db: f32) -> f32 {
    if step_db < 0.0 && current_db <= STEP_MIN_DB {
        return current_db; // already at the bottom (or silent)
    }
    (current_db.max(STEP_MIN_DB) + step_db).clamp(STEP_MIN_DB, STEP_MAX_DB)
}

/// What running one action means in the current state.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// The request to run; `None`: already in the wanted state.
    pub request: Option<Request>,
    /// The action that takes the change back on release (hold mode); `None`
    /// if nothing changes or the change is not taken back.
    pub restore: Option<HotkeyAction>,
    /// Something goes on or up (rising tone) rather than off or down.
    pub up: bool,
}

/// Plans `action` against the current configuration; `None` if its strip or
/// bus does not exist (a valid configuration rules that out).
#[must_use]
pub fn plan(action: &HotkeyAction, config: &Config) -> Option<Plan> {
    use HotkeyAction as A;
    let strip_of = |i: u16| config.strips.get(usize::from(i));
    let bus_of = |id: &str| bus_index(config, id).map(|i| (i, &config.buses[usize::from(i)]));
    let switched = |switch: HotkeySwitch, current: bool| (switch.apply(current), HotkeySwitch::to(current));
    let (request, restore, changed, up) = match action {
        A::StripMute { strip, switch } => {
            let current = strip_of(*strip)?.mute;
            let (mute, back) = switched(*switch, current);
            let restore = A::StripMute { strip: *strip, switch: back };
            (Request::SetStripMute { strip: *strip, mute }, Some(restore), mute != current, !mute)
        }
        A::StripSolo { strip, switch } => {
            let current = strip_of(*strip)?.solo;
            let (solo, back) = switched(*switch, current);
            let restore = A::StripSolo { strip: *strip, switch: back };
            (Request::SetStripSolo { strip: *strip, solo }, Some(restore), solo != current, solo)
        }
        A::StripGain { strip, step_db } => {
            let current = strip_of(*strip)?.gain_db;
            let db = stepped_gain(current, *step_db);
            (Request::SetStripGain { strip: *strip, db }, None, db != current, *step_db > 0.0)
        }
        A::StripLevel { strip, db } => {
            let current = strip_of(*strip)?.gain_db;
            let restore = A::StripLevel { strip: *strip, db: current };
            (Request::SetStripGain { strip: *strip, db: *db }, Some(restore), *db != current, *db >= current)
        }
        A::StripDevice { strip, source } => {
            let choice = source_choice(source);
            let changed = !same_device(&source_choice(&strip_of(*strip)?.source), &choice);
            (Request::SetStripSource { strip: *strip, choice }, None, changed, true)
        }
        A::Route { strip, bus, switch } => {
            let current = strip_of(*strip)?.routes.contains(bus);
            let (enabled, back) = switched(*switch, current);
            let restore = A::Route { strip: *strip, bus: bus.clone(), switch: back };
            let (i, _) = bus_of(bus)?;
            (Request::SetRoute { strip: *strip, bus: i, enabled }, Some(restore), enabled != current, enabled)
        }
        A::BusMute { bus, switch } => {
            let (i, b) = bus_of(bus)?;
            let (mute, back) = switched(*switch, b.mute);
            let restore = A::BusMute { bus: bus.clone(), switch: back };
            (Request::SetBusMute { bus: i, mute }, Some(restore), mute != b.mute, !mute)
        }
        A::BusGain { bus, step_db } => {
            let (i, b) = bus_of(bus)?;
            let db = stepped_gain(b.gain_db, *step_db);
            (Request::SetBusGain { bus: i, db }, None, db != b.gain_db, *step_db > 0.0)
        }
        A::BusLevel { bus, db } => {
            let (i, b) = bus_of(bus)?;
            let restore = A::BusLevel { bus: bus.clone(), db: b.gain_db };
            (Request::SetBusGain { bus: i, db: *db }, Some(restore), *db != b.gain_db, *db >= b.gain_db)
        }
        A::BusDevice { bus, sink } => {
            let (i, b) = bus_of(bus)?;
            let choice = sink_choice(sink);
            let changed = !same_device(&sink_choice(&b.sink), &choice);
            (Request::SetBusSink { bus: i, choice }, None, changed, true)
        }
    };
    Some(Plan { request: changed.then_some(request), restore: restore.filter(|_| changed), up })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gain_steps_stay_in_the_fader_range() {
        assert_eq!(stepped_gain(0.0, 3.0), 3.0);
        assert_eq!(stepped_gain(11.0, 3.0), 12.0);
        assert_eq!(stepped_gain(-200.0, 3.0), -57.0, "from -inf the step starts at the bottom of the range");
        assert_eq!(stepped_gain(-58.0, -6.0), -60.0);
        assert_eq!(stepped_gain(-200.0, -3.0), -200.0, "turning down a silent fader does not raise it");
    }

    #[test]
    fn hold_remembers_until_release_and_follows_removals() {
        let mute = |strip| HotkeyAction::StripMute { strip, switch: HotkeySwitch::On };
        let bus = HotkeyAction::BusLevel { bus: "A1".into(), db: 0.0 };
        let mut h = Hotkeys::without_listener("test");
        h.hold(1, vec![]);
        assert!(!h.is_held(1), "nothing to restore");
        h.hold(1, vec![mute(0), mute(2), bus]);
        assert!(h.is_held(1));
        h.on_strip_removed(0);
        h.on_bus_removed("A1");
        assert_eq!(h.release(1), [mute(1)]);
        assert!(h.release(1).is_empty());
    }

    #[test]
    fn explicit_actions_change_nothing_when_already_there() {
        let c = Config::default();
        let mute = |switch| plan(&HotkeyAction::StripMute { strip: 0, switch }, &c).unwrap();
        assert_eq!(mute(HotkeySwitch::Off), Plan { request: None, restore: None, up: true });
        assert_eq!(
            mute(HotkeySwitch::On),
            Plan {
                request: Some(Request::SetStripMute { strip: 0, mute: true }),
                restore: Some(HotkeyAction::StripMute { strip: 0, switch: HotkeySwitch::Off }),
                up: false,
            }
        );
        assert_eq!(mute(HotkeySwitch::Toggle), mute(HotkeySwitch::On));
        let same = HotkeyAction::BusDevice { bus: "A1".into(), sink: Sink::DefaultOutput };
        assert_eq!(plan(&same, &c).unwrap().request, None, "the open device is not restarted");
        let device =
            |id: Option<&str>, name: &str| DeviceChoice::Device { id: id.map(Into::into), name: Some(name.into()) };
        assert!(same_device(&device(Some("1"), "Phones"), &device(None, "Phones")));
        assert!(!same_device(&device(Some("1"), "Phones"), &device(Some("2"), "Phones")), "two of a kind");
        assert_eq!(plan(&HotkeyAction::StripLevel { strip: 7, db: 0.0 }, &c), None);
    }

    #[test]
    fn only_volume_keys_that_move_faders_repeat() {
        let step = HotkeyAction::BusGain { bus: "A1".into(), step_db: 1.0 };
        let mute = HotkeyAction::BusMute { bus: "A1".into(), switch: HotkeySwitch::Toggle };
        let check = |keys: &str, actions: Vec<HotkeyAction>| {
            let b = HotkeyBinding { id: 1, keys: keys.into(), mode: HotkeyMode::Toggle, actions };
            repeats(&b, &keys.parse().unwrap())
        };
        assert!(check("VolumeUp", vec![step.clone()]));
        assert!(check("Ctrl+VolumeDown", vec![step.clone(), step.clone()]));
        assert!(!check("VolumeUp", vec![step.clone(), mute]));
        assert!(!check("Ctrl+Up", vec![step]));
    }

    #[test]
    fn a_turned_knob_does_not_stutter_the_tone() {
        let mut h = Hotkeys::without_listener("test");
        let t = Instant::now();
        assert!(h.tone_due(true, t));
        assert!(!h.tone_due(true, t + Duration::from_millis(50)));
        assert!(h.tone_due(false, t + Duration::from_millis(60)), "a mute is always confirmed");
        assert!(h.tone_due(true, t + Duration::from_millis(400)));
    }
}
