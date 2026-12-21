//! The Hotkeys tab: list, record and edit the engine's global keyboard
//! shortcuts and choose their confirmation tone.
//!
//! The engine listens for the keys (it keeps running when this window is
//! closed); this page only edits the bindings over IPC. Recording uses
//! [`mixercraft_hotkey::capture`], which reads the key layout-independently
//! (Ctrl+Alt+M on a German layout would otherwise arrive as "µ"). It runs in
//! a short-lived copy of this program ([`RECORD_ARG`]): a keyboard hook in
//! the process whose window has the focus did not see the keys (observed on
//! Windows 11), and this window has the focus while the user records.

use std::cell::RefCell;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use mixercraft_ipc::{DeviceChoice, EngineStatus, Hotkey, HotkeyAction, HotkeyFeedback, HotkeyMode, HotkeySwitch};
use slint::{ComponentHandle, Model as _, ModelRc, SharedString, VecModel};

use crate::engine::Cmd;
use crate::ui::{HotkeyEditor, HotkeyEvent, HotkeyRow, HotkeysState, MainWindow};

/// Fader steps offered for volume shortcuts (dB).
const STEPS: [f32; 10] = [6.0, 3.0, 2.0, 1.0, 0.5, -0.5, -1.0, -2.0, -3.0, -6.0];
/// Fader levels offered for "Set to" (dB).
const FADER_LEVELS: [f32; 16] =
    [12.0, 6.0, 3.0, 0.0, -3.0, -6.0, -9.0, -12.0, -15.0, -18.0, -21.0, -24.0, -30.0, -40.0, -50.0, -60.0];
/// The engine accepts this many actions per shortcut.
const MAX_ACTIONS: usize = 16;
/// The kinds of action, in the order of the picker (see [`kind_of`]).
const KINDS: [&str; 8] = [
    "Mute input",
    "Solo input",
    "Input volume",
    "Send input to output",
    "Input device",
    "Mute output",
    "Output volume",
    "Output device",
];
/// Confirmation tone levels: quiet, medium, loud (dBFS peak).
const LEVELS: [f32; 3] = [-32.0, -20.0, -10.0];
/// How long the recorder waits for a key.
const RECORD_TIMEOUT: Duration = Duration::from_secs(10);
/// Command-line argument that makes this program record one key
/// combination, print it and exit (no window).
pub const RECORD_ARG: &str = "--record-hotkey";

/// What the recorder process prints: `keys <combo>`, `none` or
/// `error <message>`.
pub fn record_child() {
    match mixercraft_hotkey::capture(RECORD_TIMEOUT) {
        Ok(Some(combo)) => println!("keys {combo}"),
        Ok(None) => println!("none"),
        Err(e) => println!("error {e}"),
    }
}

/// Runs the recorder process and reads its answer.
fn record_in_child() -> Result<Option<mixercraft_hotkey::Combo>, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = Command::new(exe);
    cmd.arg(RECORD_ARG).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output().map_err(|e| format!("cannot start recording: {e}"))?;
    parse_record_output(&String::from_utf8_lossy(&out.stdout))
}

fn parse_record_output(text: &str) -> Result<Option<mixercraft_hotkey::Combo>, String> {
    let line = text.lines().next().unwrap_or("").trim();
    if let Some(keys) = line.strip_prefix("keys ") {
        keys.parse().map(Some)
    } else if line == "none" {
        Ok(None)
    } else if let Some(e) = line.strip_prefix("error ") {
        Err(e.to_owned())
    } else {
        Err("recording failed".into())
    }
}

/// What the last status said, for building the editor and requests.
#[derive(Debug, Default)]
struct Known {
    strips: Vec<String>,
    /// Bus labels ("A1 · Main").
    buses: Vec<String>,
    hotkeys: Vec<Hotkey>,
    feedback: HotkeyFeedback,
    /// The engine runs several and the newer kinds of actions.
    multi_action: bool,
    /// Devices to choose from: inputs, outputs.
    devices: (Vec<DeviceChoice>, Vec<DeviceChoice>),
}

/// The shortcut being added or edited.
#[derive(Debug, Default)]
struct Draft {
    open: bool,
    /// 0: a new shortcut.
    id: u32,
    keys: String,
    recording: bool,
    error: String,
    hold: bool,
    /// Never empty while open.
    actions: Vec<HotkeyAction>,
    /// The action shown in the fields.
    current: usize,
}

thread_local! {
    static KNOWN: RefCell<Known> = RefCell::new(Known::default());
    static DRAFT: RefCell<Draft> = RefCell::new(Draft::default());
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

/// `new` as a model, or `old` if it already has that content: replacing a
/// model rebuilds its elements, which would swallow a click in progress.
fn updated<T: Clone + PartialEq + 'static>(old: &ModelRc<T>, new: Vec<T>) -> ModelRc<T> {
    if old.iter().eq(new.iter().cloned()) { old.clone() } else { model(new) }
}

fn texts(v: impl IntoIterator<Item = impl Into<SharedString>>) -> Vec<SharedString> {
    v.into_iter().map(Into::into).collect()
}

/// Sets up the tab and its callback.
pub fn install(ui: &MainWindow, tx: mpsc::Sender<Cmd>) {
    ui.set_hotkeys(HotkeysState {
        level: 1,
        feedback_text: "Off".into(),
        feedback_options: model(texts(["Off"])),
        rows: model(Vec::new()),
        ..HotkeysState::default()
    });
    let w = ui.as_weak();
    ui.on_hotkey_event(move |kind, value| {
        if let Some(ui) = w.upgrade() {
            on_event(&ui, &tx, kind, value);
        }
    });
}

/// Position of an action in [`KINDS`].
fn kind_of(a: &HotkeyAction) -> usize {
    match a {
        HotkeyAction::StripMute { .. } => 0,
        HotkeyAction::StripSolo { .. } => 1,
        HotkeyAction::StripGain { .. } | HotkeyAction::StripLevel { .. } => 2,
        HotkeyAction::Route { .. } => 3,
        HotkeyAction::StripDevice { .. } => 4,
        HotkeyAction::BusMute { .. } => 5,
        HotkeyAction::BusGain { .. } | HotkeyAction::BusLevel { .. } => 6,
        HotkeyAction::BusDevice { .. } => 7,
    }
}

/// Whether actions of this kind work on an input (else on an output).
fn on_input(kind: usize) -> bool {
    kind <= 4
}

/// An action of this kind with its default settings. A volume knob starts
/// with small steps in its own direction.
fn new_action(kind: usize, target: u16, keys: &str) -> HotkeyAction {
    let switch = HotkeySwitch::Toggle;
    let step_db = match keys.parse::<mixercraft_hotkey::Combo>() {
        Ok(c) if c.key.name() == "VolumeDown" => -1.0,
        Ok(c) if c.key.name() == "VolumeUp" => 1.0,
        _ => 3.0,
    };
    match kind {
        0 => HotkeyAction::StripMute { strip: target, switch },
        1 => HotkeyAction::StripSolo { strip: target, switch },
        2 => HotkeyAction::StripGain { strip: target, step_db },
        3 => HotkeyAction::Route { strip: target, bus: 0, switch },
        4 => HotkeyAction::StripDevice { strip: target, choice: DeviceChoice::Default },
        5 => HotkeyAction::BusMute { bus: target, switch },
        6 => HotkeyAction::BusGain { bus: target, step_db },
        _ => HotkeyAction::BusDevice { bus: target, choice: DeviceChoice::Default },
    }
}

/// The input or output an action works on.
fn target_mut(a: &mut HotkeyAction) -> &mut u16 {
    match a {
        HotkeyAction::StripMute { strip: t, .. }
        | HotkeyAction::StripSolo { strip: t, .. }
        | HotkeyAction::StripGain { strip: t, .. }
        | HotkeyAction::StripLevel { strip: t, .. }
        | HotkeyAction::StripDevice { strip: t, .. }
        | HotkeyAction::Route { strip: t, .. }
        | HotkeyAction::BusMute { bus: t, .. }
        | HotkeyAction::BusGain { bus: t, .. }
        | HotkeyAction::BusLevel { bus: t, .. }
        | HotkeyAction::BusDevice { bus: t, .. } => t,
    }
}

/// "While held" makes a difference: something is taken back on release.
fn can_hold(actions: &[HotkeyAction]) -> bool {
    actions.iter().any(|a| {
        !matches!(
            a,
            HotkeyAction::StripGain { .. }
                | HotkeyAction::BusGain { .. }
                | HotkeyAction::StripDevice { .. }
                | HotkeyAction::BusDevice { .. }
        )
    })
}

fn describe(a: &HotkeyAction, k: &Known) -> String {
    let strip = |i: u16| k.strips.get(usize::from(i)).cloned().unwrap_or_else(|| format!("Input {}", i + 1));
    let bus = |i: u16| k.buses.get(usize::from(i)).cloned().unwrap_or_else(|| format!("Output {}", i + 1));
    let verb = |s: HotkeySwitch, toggle: &'static str, on: &'static str, off: &'static str| match s {
        HotkeySwitch::Toggle => toggle,
        HotkeySwitch::On => on,
        HotkeySwitch::Off => off,
    };
    let mute = |s| verb(s, "Mute/unmute", "Mute", "Unmute");
    match a {
        HotkeyAction::StripMute { strip: i, switch } => format!("{} {}", mute(*switch), strip(*i)),
        HotkeyAction::StripSolo { strip: i, switch } => {
            format!("{} {}", verb(*switch, "Solo/unsolo", "Solo", "Unsolo"), strip(*i))
        }
        HotkeyAction::StripGain { strip: i, step_db } => format!("{}  {step_db:+} dB", strip(*i)),
        HotkeyAction::StripLevel { strip: i, db } => format!("Set {} to {db} dB", strip(*i)),
        HotkeyAction::StripDevice { strip: i, choice } => {
            format!("Switch {} to {}", strip(*i), crate::choice_text(choice, true))
        }
        HotkeyAction::Route { strip: i, bus: b, switch } => {
            let verb = verb(*switch, "Connect/disconnect", "Connect", "Disconnect");
            format!("{verb} {} → {}", strip(*i), bus(*b))
        }
        HotkeyAction::BusMute { bus: i, switch } => format!("{} {}", mute(*switch), bus(*i)),
        HotkeyAction::BusGain { bus: i, step_db } => format!("{}  {step_db:+} dB", bus(*i)),
        HotkeyAction::BusLevel { bus: i, db } => format!("Set {} to {db} dB", bus(*i)),
        HotkeyAction::BusDevice { bus: i, choice } => {
            format!("Switch {} to {}", bus(*i), crate::choice_text(choice, false))
        }
    }
}

/// The offered numbers, highest first, with the current one if it is not
/// among them (set on the command line or in the file).
fn offered(list: &[f32], current: f32) -> Vec<f32> {
    let mut v = list.to_vec();
    if !v.contains(&current) {
        v.push(current);
        v.sort_by(|a, b| b.total_cmp(a));
    }
    v
}

/// The offered devices, with the current one if it is not connected.
fn offered_devices(list: &[DeviceChoice], current: &DeviceChoice) -> Vec<DeviceChoice> {
    let mut v = list.to_vec();
    if !v.contains(current) {
        v.push(current.clone());
    }
    v
}

/// What an action's value picker is called and offers, and the text of the
/// picked entry.
fn values(a: &HotkeyAction, k: &Known) -> (&'static str, Vec<String>, String) {
    let step = |db: &f32| format!("{db:+} dB");
    let level = |db: &f32| format!("{db} dB");
    match a {
        HotkeyAction::StripGain { step_db: d, .. } | HotkeyAction::BusGain { step_db: d, .. } => {
            ("Step", offered(&STEPS, *d).iter().map(step).collect(), step(d))
        }
        HotkeyAction::StripLevel { db, .. } | HotkeyAction::BusLevel { db, .. } => {
            ("Level", offered(&FADER_LEVELS, *db).iter().map(level).collect(), level(db))
        }
        HotkeyAction::StripDevice { choice, .. } | HotkeyAction::BusDevice { choice, .. } => {
            let input = matches!(a, HotkeyAction::StripDevice { .. });
            let list = offered_devices(if input { &k.devices.0 } else { &k.devices.1 }, choice);
            let text = |c: &DeviceChoice| crate::choice_text(c, input);
            ("Device", list.iter().map(text).collect(), text(choice))
        }
        _ => ("", Vec::new(), String::new()),
    }
}

/// Entry `i` of the value picker was chosen.
fn choose_value(a: &mut HotkeyAction, i: usize, k: &Known) {
    match a {
        HotkeyAction::StripGain { step_db: d, .. } | HotkeyAction::BusGain { step_db: d, .. } => {
            *d = offered(&STEPS, *d).get(i).copied().unwrap_or(*d);
        }
        HotkeyAction::StripLevel { db, .. } | HotkeyAction::BusLevel { db, .. } => {
            *db = offered(&FADER_LEVELS, *db).get(i).copied().unwrap_or(*db);
        }
        HotkeyAction::StripDevice { choice, .. } => {
            if let Some(c) = offered_devices(&k.devices.0, choice).get(i) {
                *choice = c.clone();
            }
        }
        HotkeyAction::BusDevice { choice, .. } => {
            if let Some(c) = offered_devices(&k.devices.1, choice).get(i) {
                *choice = c.clone();
            }
        }
        _ => {}
    }
}

/// The "Change" options of an action, the chosen one and its explanation.
fn changes(a: &HotkeyAction) -> (&'static [&'static str], usize, &'static str) {
    let index = |s: HotkeySwitch| match s {
        HotkeySwitch::Toggle => 0,
        HotkeySwitch::On => 1,
        HotkeySwitch::Off => 2,
    };
    let detail = |s: HotkeySwitch| match s {
        HotkeySwitch::Toggle => "Switches to the other state each time.",
        _ => "Always ends in this state, whatever it was before.",
    };
    match a {
        HotkeyAction::StripMute { switch: s, .. } | HotkeyAction::BusMute { switch: s, .. } => {
            (&["Toggle", "Mute", "Unmute"], index(*s), detail(*s))
        }
        HotkeyAction::StripSolo { switch: s, .. } => (&["Toggle", "Solo", "Unsolo"], index(*s), detail(*s)),
        HotkeyAction::Route { switch: s, .. } => (&["Toggle", "Connect", "Disconnect"], index(*s), detail(*s)),
        HotkeyAction::StripGain { .. } | HotkeyAction::BusGain { .. } => {
            (&["Step", "Set to"], 0, "Each press or knob step moves the fader.")
        }
        HotkeyAction::StripLevel { .. } | HotkeyAction::BusLevel { .. } => {
            (&["Step", "Set to"], 1, "Moves the fader to a fixed level.")
        }
        HotkeyAction::StripDevice { .. } | HotkeyAction::BusDevice { .. } => (&[], 0, ""),
    }
}

/// "Change" option `i` was chosen.
fn choose_change(a: &mut HotkeyAction, i: usize, keys: &str) {
    match a {
        HotkeyAction::StripMute { switch, .. }
        | HotkeyAction::BusMute { switch, .. }
        | HotkeyAction::StripSolo { switch, .. }
        | HotkeyAction::Route { switch, .. } => {
            *switch = [HotkeySwitch::Toggle, HotkeySwitch::On, HotkeySwitch::Off][i.min(2)];
        }
        HotkeyAction::StripGain { strip, .. } if i == 1 => *a = HotkeyAction::StripLevel { strip: *strip, db: 0.0 },
        HotkeyAction::BusGain { bus, .. } if i == 1 => *a = HotkeyAction::BusLevel { bus: *bus, db: 0.0 },
        HotkeyAction::StripLevel { strip, .. } if i == 0 => *a = new_action(2, *strip, keys),
        HotkeyAction::BusLevel { bus, .. } if i == 0 => *a = new_action(6, *bus, keys),
        _ => {}
    }
}

/// Explains what binding this key means, if it is not obvious.
fn keys_note(keys: &str) -> &'static str {
    match keys.parse::<mixercraft_hotkey::Combo>() {
        Ok(c) if c.key.is_media() && !c.has_modifier() => {
            if c.key.name().starts_with("Volume") {
                "While the engine runs, this key or knob controls only MixerCraft, not the Windows volume. \
                 Add Ctrl, Alt or Win to keep both."
            } else {
                "While the engine runs, this key controls only MixerCraft, not your media player. \
                 Add Ctrl, Alt or Win to keep both."
            }
        }
        _ => "",
    }
}

/// The draft as the window shows it; unchanged lists are taken from `old`.
fn editor(d: &Draft, k: &Known, old: &HotkeyEditor) -> HotkeyEditor {
    let int = |i: usize| i32::try_from(i).unwrap_or(0);
    let Some(a) = d.actions.get(d.current).filter(|_| d.open) else { return HotkeyEditor::default() };
    let kind = kind_of(a);
    let targets = if on_input(kind) { &k.strips } else { &k.buses };
    let target = usize::from(*target_mut(&mut a.clone()));
    let (routes, route_text) = match a {
        HotkeyAction::Route { bus, .. } => {
            (texts(&k.buses), k.buses.get(usize::from(*bus)).cloned().unwrap_or_default())
        }
        _ => (Vec::new(), String::new()),
    };
    let (change_options, change, change_detail) = changes(a);
    let (value_title, value_options, value_text) = values(a, k);
    HotkeyEditor {
        open: true,
        id: i32::try_from(d.id).unwrap_or(0),
        keys: d.keys.as_str().into(),
        keys_note: keys_note(&d.keys).into(),
        recording: d.recording,
        error: d.error.as_str().into(),
        actions: updated(&old.actions, texts(d.actions.iter().map(|a| describe(a, k)))),
        current: int(d.current),
        can_add: k.multi_action && d.actions.len() < MAX_ACTIONS,
        kinds: updated(&old.kinds, texts(KINDS)),
        kind_text: KINDS[kind].into(),
        target_title: if on_input(kind) { "Input" } else { "Output" }.into(),
        targets: updated(&old.targets, texts(targets)),
        target_text: targets.get(target).cloned().unwrap_or_default().into(),
        routes: updated(&old.routes, routes),
        route_text: route_text.into(),
        changes: updated(&old.changes, texts(change_options.iter().copied())),
        change: int(change),
        change_detail: change_detail.into(),
        value_title: value_title.into(),
        values: updated(&old.values, texts(value_options)),
        value_text: value_text.into(),
        can_hold: can_hold(&d.actions),
        hold: d.hold,
    }
}

/// Shows a fresh engine status on the tab.
pub fn apply_status(ui: &MainWindow, s: &EngineStatus) {
    let mut st = ui.get_hotkeys();
    st.engine_outdated = s.hotkeys.is_none();
    let Some(h) = &s.hotkeys else {
        ui.set_hotkeys(st);
        return;
    };
    KNOWN.with(|k| {
        let mut k = k.borrow_mut();
        k.strips = s.strips.iter().map(|x| x.name.clone()).collect();
        k.buses = s.buses.iter().map(|b| crate::bus_label(&b.id, &b.name)).collect();
        k.hotkeys = h.bindings.iter().map(|b| b.hotkey.clone()).collect();
        k.feedback = h.feedback;
        k.multi_action = h.multi_action;
        k.devices = crate::DEVICE_CHOICES.with(|c| {
            // "New virtual device" (no name) is not something for a shortcut.
            let existing = |v: &[DeviceChoice]| {
                v.iter().filter(|c| !matches!(c, DeviceChoice::Device { name: None, .. })).cloned().collect()
            };
            let c = c.borrow();
            (existing(&c.0), existing(&c.1))
        });
        st.available = h.available;
        st.note = h.note.as_str().into();
        let rows = h
            .bindings
            .iter()
            .map(|b| HotkeyRow {
                id: i32::try_from(b.hotkey.id).unwrap_or(0),
                keys: b.hotkey.keys.as_str().into(),
                action: b.hotkey.actions().map(|a| describe(a, &k)).collect::<Vec<_>>().join("  +  ").into(),
                mode: if b.hotkey.mode == HotkeyMode::Hold { "While held".into() } else { SharedString::new() },
                error: b.error.clone().unwrap_or_default().into(),
            })
            .collect();
        st.rows = updated(&st.rows, rows);
        let mut options = vec!["Off".to_string()];
        options.extend(k.buses.iter().cloned());
        st.feedback_text =
            h.feedback.bus.and_then(|b| k.buses.get(usize::from(b)).cloned()).unwrap_or_else(|| "Off".into()).into();
        st.feedback_options = updated(&st.feedback_options, texts(&options));
        st.level = LEVELS.iter().position(|l| (l - h.feedback.level_db).abs() < 0.5).map_or(-1, |i| i as i32);
        DRAFT.with(|d| {
            let mut d = d.borrow_mut();
            d.fit(&k);
            st.editor = editor(&d, &k, &st.editor);
        });
    });
    ui.set_hotkeys(st);
}

impl Draft {
    fn new() -> Self {
        Self { open: true, actions: vec![new_action(0, 0, "")], ..Self::default() }
    }

    fn of(h: &Hotkey) -> Self {
        Self {
            open: true,
            id: h.id,
            keys: h.keys.clone(),
            hold: h.mode == HotkeyMode::Hold,
            actions: h.actions().cloned().collect(),
            ..Self::default()
        }
    }

    /// Inputs and outputs removed while editing: back to the first.
    fn fit(&mut self, k: &Known) {
        for a in &mut self.actions {
            let count = if on_input(kind_of(a)) { k.strips.len() } else { k.buses.len() };
            let target = target_mut(a);
            if usize::from(*target) >= count {
                *target = 0;
            }
            if let HotkeyAction::Route { bus, .. } = a
                && usize::from(*bus) >= k.buses.len()
            {
                *bus = 0;
            }
        }
    }

    /// The shortcut to save, or why it cannot be saved.
    fn hotkey(&self, k: &Known) -> Result<Hotkey, String> {
        let combo: mixercraft_hotkey::Combo =
            self.keys.parse().map_err(|_| "Record a key combination first.".to_string())?;
        combo.check_bindable()?;
        let missing = |a: &HotkeyAction| {
            let input = on_input(kind_of(a));
            (input && k.strips.is_empty())
                || ((!input || matches!(a, HotkeyAction::Route { .. })) && k.buses.is_empty())
        };
        if self.actions.iter().any(missing) {
            return Err("There is nothing to control yet.".into());
        }
        let mode = if self.hold && can_hold(&self.actions) { HotkeyMode::Hold } else { HotkeyMode::Toggle };
        let h = Hotkey::new(self.id, combo.to_string(), mode, self.actions.clone())
            .ok_or_else(|| "Add an action first.".to_string())?;
        if !k.multi_action && (h.needs_multi_action() || combo.key.is_media()) {
            return Err("The running engine is an older version. Stop and start it (tray menu) to use this.".into());
        }
        Ok(h)
    }
}

/// Changes the draft and shows it.
fn edit(ui: &MainWindow, f: impl FnOnce(&mut Draft)) {
    let mut st = ui.get_hotkeys();
    st.editor = DRAFT.with(|d| {
        let mut d = d.borrow_mut();
        f(&mut d);
        KNOWN.with(|k| editor(&d, &k.borrow(), &st.editor))
    });
    ui.set_hotkeys(st);
}

/// Changes the action shown in the fields.
fn edit_action(ui: &MainWindow, f: impl FnOnce(&mut HotkeyAction, &str)) {
    edit(ui, |d| {
        let Draft { keys, actions, current, .. } = d;
        if let Some(a) = actions.get_mut(*current) {
            f(a, keys);
        }
    });
}

fn record(ui: &MainWindow) {
    if DRAFT.with(|d| d.borrow().recording) {
        return;
    }
    edit(ui, |d| {
        d.recording = true;
        d.error.clear();
    });
    let w = ui.as_weak();
    let spawned = std::thread::Builder::new().name("mixercraft-gui-record".into()).spawn(move || {
        let result = record_in_child();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = w.upgrade() else { return };
            edit(&ui, |d| {
                d.recording = false;
                match result {
                    Ok(Some(combo)) => {
                        d.keys = combo.to_string();
                        d.error = combo.check_bindable().err().unwrap_or_default();
                    }
                    Ok(None) => {}
                    Err(err) => d.error = err,
                }
            });
        });
    });
    if spawned.is_err() {
        edit(ui, |d| {
            d.recording = false;
            d.error = "Cannot start recording.".into();
        });
    }
}

fn on_event(ui: &MainWindow, tx: &mpsc::Sender<Cmd>, kind: HotkeyEvent, value: i32) {
    let id = u32::try_from(value).unwrap_or(0);
    let index = usize::try_from(value).unwrap_or(0);
    let position = u16::try_from(value).unwrap_or(0);
    match kind {
        // The recorder of an earlier draft may still run; it then fills this one.
        HotkeyEvent::Add => edit(ui, |d| *d = Draft { recording: d.recording, ..Draft::new() }),
        HotkeyEvent::Edit => {
            if let Some(h) = KNOWN.with(|k| k.borrow().hotkeys.iter().find(|h| h.id == id).cloned()) {
                edit(ui, |d| *d = Draft { recording: d.recording, ..Draft::of(&h) });
            }
        }
        HotkeyEvent::Remove => {
            let _ = tx.send(Cmd::RemoveHotkey(id));
            edit(ui, |d| {
                if d.id == id {
                    d.open = false;
                }
            });
        }
        HotkeyEvent::Test => {
            let _ = tx.send(Cmd::TriggerHotkey(id, true));
            let _ = tx.send(Cmd::TriggerHotkey(id, false));
        }
        HotkeyEvent::Record => record(ui),
        HotkeyEvent::Cancel => edit(ui, |d| d.open = false),
        HotkeyEvent::Save => edit(ui, |d| {
            if d.recording {
                return;
            }
            match KNOWN.with(|k| d.hotkey(&k.borrow())) {
                Ok(h) => {
                    let _ = tx.send(Cmd::SetHotkey(h));
                    d.open = false;
                }
                Err(why) => d.error = why,
            }
        }),
        HotkeyEvent::AddAction => edit(ui, |d| {
            if d.actions.len() < MAX_ACTIONS {
                d.actions.push(new_action(0, 0, &d.keys));
                d.current = d.actions.len() - 1;
            }
        }),
        HotkeyEvent::RemoveAction => edit(ui, |d| {
            if d.actions.len() > 1 && index < d.actions.len() {
                d.actions.remove(index);
                if d.current > index || d.current == d.actions.len() {
                    d.current -= 1;
                }
            }
        }),
        HotkeyEvent::SelectAction => edit(ui, |d| d.current = index.min(d.actions.len().saturating_sub(1))),
        HotkeyEvent::Kind => edit_action(ui, |a, keys| {
            let old = kind_of(a);
            if old != index {
                // Keep the input or output if the new kind works on the same.
                let target = if on_input(old) == on_input(index) { *target_mut(a) } else { 0 };
                *a = new_action(index, target, keys);
            }
        }),
        HotkeyEvent::Target => edit_action(ui, |a, _| *target_mut(a) = position),
        HotkeyEvent::Route => edit_action(ui, |a, _| {
            if let HotkeyAction::Route { bus, .. } = a {
                *bus = position;
            }
        }),
        HotkeyEvent::Change => edit_action(ui, |a, keys| {
            if changes(a).1 != index {
                choose_change(a, index, keys);
            }
        }),
        HotkeyEvent::Value => edit_action(ui, |a, _| KNOWN.with(|k| choose_value(a, index, &k.borrow()))),
        HotkeyEvent::Hold => edit(ui, |d| d.hold = value == 1),
        HotkeyEvent::FeedbackBus | HotkeyEvent::FeedbackLevel => {
            let mut feedback = KNOWN.with(|k| k.borrow().feedback);
            if kind == HotkeyEvent::FeedbackBus {
                feedback.bus = value.checked_sub(1).and_then(|b| u16::try_from(b).ok());
            } else if let Some(l) = usize::try_from(value).ok().and_then(|i| LEVELS.get(i)) {
                feedback.level_db = *l;
            }
            KNOWN.with(|k| k.borrow_mut().feedback = feedback);
            let mut st = ui.get_hotkeys();
            st.level = LEVELS.iter().position(|l| (l - feedback.level_db).abs() < 0.5).map_or(-1, |i| i as i32);
            ui.set_hotkeys(st);
            let _ = tx.send(Cmd::HotkeyFeedback(feedback));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(name: &str) -> DeviceChoice {
        DeviceChoice::Device { id: Some(format!("wasapi:{name}")), name: Some(name.into()) }
    }

    fn known() -> Known {
        Known {
            strips: vec!["Desktop".into(), "Mikro".into()],
            buses: vec!["A1 · Main".into(), "A3 · Discord".into()],
            multi_action: true,
            devices: (
                vec![DeviceChoice::None, DeviceChoice::Default, device("Mic")],
                vec![DeviceChoice::None, DeviceChoice::Default, device("Phones")],
            ),
            ..Known::default()
        }
    }

    /// One action of every kind.
    fn every_action() -> Vec<HotkeyAction> {
        vec![
            HotkeyAction::StripMute { strip: 1, switch: HotkeySwitch::On },
            HotkeyAction::StripSolo { strip: 0, switch: HotkeySwitch::Toggle },
            HotkeyAction::StripGain { strip: 1, step_db: 1.7 },
            HotkeyAction::StripLevel { strip: 1, db: -7.5 },
            HotkeyAction::Route { strip: 1, bus: 1, switch: HotkeySwitch::Off },
            HotkeyAction::StripDevice { strip: 0, choice: device("Unplugged") },
            HotkeyAction::BusMute { bus: 0, switch: HotkeySwitch::Off },
            HotkeyAction::BusGain { bus: 1, step_db: -3.0 },
            HotkeyAction::BusLevel { bus: 0, db: 0.0 },
            HotkeyAction::BusDevice { bus: 1, choice: device("Phones") },
        ]
    }

    #[test]
    fn editing_without_changes_keeps_a_hotkey_as_it_is() {
        let k = known();
        for mode in [HotkeyMode::Hold, HotkeyMode::Toggle] {
            let h = Hotkey::new(7, "Ctrl+Alt+M".into(), mode, every_action()).unwrap();
            let mut d = Draft::of(&h);
            d.fit(&k);
            assert_eq!(d.hotkey(&k).unwrap(), h);
        }
        // Choosing the entry that is shown changes nothing either, also for
        // values that are not offered by default.
        for a in every_action() {
            let (_, options, text) = values(&a, &k);
            let mut b = a.clone();
            if let Some(i) = options.iter().position(|o| *o == text) {
                choose_value(&mut b, i, &k);
            } else {
                assert!(options.is_empty(), "{a:?}: '{text}' is not offered");
            }
            choose_change(&mut b, changes(&a).1, "");
            assert_eq!(b, a);
        }
    }

    #[test]
    fn new_actions_match_their_kind() {
        for kind in 0..KINDS.len() {
            assert_eq!(kind_of(&new_action(kind, 0, "")), kind);
        }
        assert_eq!(new_action(6, 1, "Ctrl+VolumeDown"), HotkeyAction::BusGain { bus: 1, step_db: -1.0 });
        let mut a = new_action(2, 1, "");
        choose_change(&mut a, 1, "");
        assert_eq!(a, HotkeyAction::StripLevel { strip: 1, db: 0.0 });
        choose_change(&mut a, 0, "VolumeUp");
        assert_eq!(a, HotkeyAction::StripGain { strip: 1, step_db: 1.0 });
    }

    #[test]
    fn recorder_output_is_parsed() {
        assert_eq!(parse_record_output("keys Ctrl+Alt+M\n").unwrap().unwrap().to_string(), "Ctrl+Alt+M");
        assert_eq!(parse_record_output("none\r\n"), Ok(None));
        assert_eq!(parse_record_output("error nope\n"), Err("nope".into()));
        assert!(parse_record_output("").is_err());
    }

    #[test]
    fn drafts_reject_missing_or_typing_keys_and_old_engines() {
        let mut k = known();
        let mut d = Draft::new();
        assert!(d.hotkey(&k).is_err(), "no keys yet");
        d.keys = "M".into();
        assert!(d.hotkey(&k).is_err(), "would take M away from typing");
        d.keys = "F13".into();
        k.multi_action = false;
        let plain = HotkeyAction::StripMute { strip: 0, switch: HotkeySwitch::Toggle };
        assert_eq!(d.hotkey(&k).unwrap().action, plain, "older engines can do this");
        d.actions.push(plain);
        assert!(d.hotkey(&k).is_err(), "they would drop the second action");
        d.actions.pop();
        d.keys = "VolumeUp".into();
        assert!(d.hotkey(&k).is_err(), "they do not know the key");
        k.multi_action = true;
        assert!(d.hotkey(&k).is_ok());
        assert!(keys_note("VolumeUp").contains("Windows volume"));
        assert_eq!(keys_note("Ctrl+VolumeUp"), "");
    }

    #[test]
    fn hold_is_dropped_when_nothing_is_taken_back() {
        let k = known();
        let mut d = Draft { keys: "F13".into(), hold: true, ..Draft::new() };
        d.actions = vec![HotkeyAction::BusGain { bus: 1, step_db: -3.0 }];
        assert_eq!(describe(&d.actions[0], &k), "A3 · Discord  -3 dB");
        assert_eq!(d.hotkey(&k).unwrap().mode, HotkeyMode::Toggle);
        d.actions.push(HotkeyAction::BusMute { bus: 9, switch: HotkeySwitch::On });
        d.fit(&k);
        assert_eq!(d.actions[1], HotkeyAction::BusMute { bus: 0, switch: HotkeySwitch::On });
        assert_eq!(d.hotkey(&k).unwrap().mode, HotkeyMode::Hold);
    }
}
