//! Horizon's controller radial menu: a page of eight slots, opened by holding a
//! button and aimed with a stick. Ported from Horizon's
//! `crates/horizon-client-input/src/radial.rs`, with the timing state machine kept
//! in seconds so it can be tested without a gamepad.

use bevy::math::Vec2;
use serde_json::{Value, json};

use crate::gui::keybinds::Action;
use crate::gui::painter::Painter;
use crate::lang::Key;

pub(crate) const SLOTS: usize = 8;
pub(crate) const MAX_PAGES: usize = 6;
pub(crate) const DRAW_DELAY: f32 = 0.120;
pub(crate) const NEUTRAL_RETENTION: f32 = 0.250;
pub(crate) const A_SETTLE: f32 = 0.090;
pub(crate) const LEAN_BEFORE_OPEN: f32 = 0.090;
const SELECT_TILT: f32 = 0.5;
const SELECT_TILT_MAX: f32 = 0.93;
const KEEP_TILT: f32 = 0.7;
const KEEP_MARGIN: f32 = 0.12;
const REST_TILT: f32 = 0.25;
const TUNED_DEADZONE: f32 = 0.12;
const KEEP_OVER_DEADZONE: f32 = 0.03;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RadialMode {
    Hold,
    Toggle,
}

impl RadialMode {
    const ALL: [Self; 2] = [Self::Hold, Self::Toggle];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Hold => "hold",
            Self::Toggle => "toggle",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.id() == id)
    }

    pub(crate) fn next(self) -> Self {
        Self::ALL[(self as usize + 1) % Self::ALL.len()]
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Hold => crate::lang::tr!("gamepad.radial_mode.hold"),
            Self::Toggle => crate::lang::tr!("gamepad.radial_mode.toggle"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RadialStick {
    Right,
    Left,
    Either,
}

impl RadialStick {
    const ALL: [Self; 3] = [Self::Right, Self::Left, Self::Either];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Right => "right",
            Self::Left => "left",
            Self::Either => "either",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|stick| stick.id() == id)
    }

    pub(crate) fn next(self) -> Self {
        Self::ALL[(self as usize + 1) % Self::ALL.len()]
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Right => crate::lang::tr!("gamepad.radial_stick.right"),
            Self::Left => crate::lang::tr!("gamepad.radial_stick.left"),
            Self::Either => crate::lang::tr!("gamepad.radial_stick.either"),
        }
    }
}

/// A single action a radial slot can run. Names are Horizon's save ids so a
/// copied `gamepad.json` keeps working.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum RadialAction {
    Inventory,
    Chat,
    Command,
    Advancements,
    TogglePerspective,
    SwapOffhand,
    Drop,
    PickItem,
    Screenshot,
    ToggleGui,
    SmoothCamera,
    SocialInteractions,
    HotbarPrevious,
    HotbarNext,
    Fullscreen,
    DebugOverlay,
}

/// What a slot does in Torch. `None` for the two actions that only exist with
/// Horizon's own subsystems (the emote wheel and server quick actions); those
/// ids are still preserved as `Missing` slots so they do not silently become
/// some other action.
impl RadialAction {
    pub(crate) const ALL: [Self; 16] = [
        Self::Inventory,
        Self::Chat,
        Self::Command,
        Self::Advancements,
        Self::TogglePerspective,
        Self::SwapOffhand,
        Self::Drop,
        Self::PickItem,
        Self::Screenshot,
        Self::ToggleGui,
        Self::SmoothCamera,
        Self::SocialInteractions,
        Self::HotbarPrevious,
        Self::HotbarNext,
        Self::Fullscreen,
        Self::DebugOverlay,
    ];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Inventory => "key.inventory",
            Self::Chat => "key.chat",
            Self::Command => "key.command",
            Self::Advancements => "key.advancements",
            Self::TogglePerspective => "key.togglePerspective",
            Self::SwapOffhand => "key.swapOffhand",
            Self::Drop => "key.drop",
            Self::PickItem => "key.pickItem",
            Self::Screenshot => "key.screenshot",
            Self::ToggleGui => "key.toggleGui",
            Self::SmoothCamera => "key.smoothCamera",
            Self::SocialInteractions => "key.socialInteractions",
            Self::HotbarPrevious => "horizon:hotbar_previous",
            Self::HotbarNext => "horizon:hotbar_next",
            Self::Fullscreen => "key.fullscreen",
            Self::DebugOverlay => "key.debug.overlay",
        }
    }

    pub(crate) fn from_id(id: &str) -> Option<Self> {
        match id {
            "key.emote" => None,
            other => Self::ALL.into_iter().find(|action| action.id() == other),
        }
    }

    pub(crate) fn caption(self) -> &'static str {
        let key = match self {
            Self::Inventory => "radial.action.inventory",
            Self::Chat => "radial.action.chat",
            Self::Command => "radial.action.command",
            Self::Advancements => "radial.action.advancements",
            Self::TogglePerspective => "radial.action.perspective",
            Self::SwapOffhand => "radial.action.swap_offhand",
            Self::Drop => "radial.action.drop",
            Self::PickItem => "radial.action.pick_item",
            Self::Screenshot => "radial.action.screenshot",
            Self::ToggleGui => "radial.action.toggle_gui",
            Self::SmoothCamera => "radial.action.smooth_camera",
            Self::SocialInteractions => "radial.action.social",
            Self::HotbarPrevious => "radial.action.hotbar_previous",
            Self::HotbarNext => "radial.action.hotbar_next",
            Self::Fullscreen => "radial.action.fullscreen",
            Self::DebugOverlay => "radial.action.debug_overlay",
        };
        Key::lookup(key).map_or(self.id(), Key::get)
    }

    /// The action to feed through the normal key-bind path when a slot commits.
    pub(crate) fn key_action(self) -> Option<Action> {
        Some(match self {
            Self::Inventory => Action::Inventory,
            Self::Chat => Action::Chat,
            Self::Command => Action::Command,
            Self::Advancements => Action::Advancements,
            Self::TogglePerspective => Action::TogglePerspective,
            Self::SwapOffhand => Action::SwapOffhand,
            Self::Drop => Action::Drop,
            Self::PickItem => Action::PickItem,
            Self::Screenshot => Action::Screenshot,
            Self::ToggleGui => Action::ToggleGui,
            Self::SmoothCamera => Action::Freecam,
            Self::SocialInteractions => Action::PlayerList,
            Self::HotbarPrevious | Self::HotbarNext => return None,
            Self::Fullscreen => Action::Fullscreen,
            Self::DebugOverlay => Action::DebugModifier,
        })
    }

    pub(crate) fn hotbar_step(self) -> i32 {
        match self {
            Self::HotbarPrevious => -1,
            Self::HotbarNext => 1,
            _ => 0,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Slot {
    #[default]
    Empty,
    Action(RadialAction),
    Missing(String),
}

impl Slot {
    pub(crate) fn read(id: &str) -> Self {
        match id.trim() {
            "" => Self::Empty,
            id => RadialAction::from_id(id).map_or_else(|| Self::Missing(id.to_owned()), Self::Action),
        }
    }

    pub(crate) fn id(&self) -> &str {
        match self {
            Self::Empty => "",
            Self::Action(action) => action.id(),
            Self::Missing(id) => id,
        }
    }

    pub(crate) fn action(&self) -> Option<RadialAction> {
        match self {
            Self::Action(action) => Some(*action),
            _ => None,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        *self == Self::Empty
    }

    pub(crate) fn caption(&self) -> &str {
        match self {
            Self::Empty => "",
            Self::Action(action) => action.caption(),
            Self::Missing(id) => id,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Preset {
    General,
    Camera,
}

impl Preset {
    pub(crate) const ALL: [Self; 2] = [Self::General, Self::Camera];

    fn id(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Camera => "camera",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|preset| preset.id() == id)
    }

    pub(crate) fn page(self) -> RadialPage {
        use RadialAction as A;
        let (name, [up, right, down]) = match self {
            Self::General => (
                "horizon.radial.page.general",
                [A::Advancements, A::Command, A::SocialInteractions],
            ),
            Self::Camera => (
                "horizon.radial.page.camera",
                [A::Screenshot, A::ToggleGui, A::SmoothCamera],
            ),
        };
        let mut slots: [Slot; SLOTS] = Default::default();
        for (at, action) in [(0, up), (2, right), (4, down)] {
            slots[at] = Slot::Action(action);
        }
        RadialPage {
            name: name.to_owned(),
            preset: Some(self),
            slots,
        }
    }

}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RadialPage {
    pub name: String,
    pub preset: Option<Preset>,
    pub slots: [Slot; SLOTS],
}

impl RadialPage {
    pub(crate) fn slot(&self, slot: usize) -> &Slot {
        self.slots.get(slot).unwrap_or(&Slot::Empty)
    }

    pub(crate) fn label(&self) -> String {
        match Key::lookup(&self.name) {
            Some(key) => key.get().to_owned(),
            None => self.name.clone(),
        }
    }

    fn to_json(&self) -> Value {
        let slots: Vec<&str> = self.slots.iter().map(Slot::id).collect();
        json!({
            "name": self.name,
            "preset": self.preset.map(Preset::id),
            "slots": slots,
        })
    }

    fn from_json(json: &Value) -> Option<RadialPage> {
        let name = json
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("horizon.radial.page.new")
            .chars()
            .filter(|c| !c.is_control())
            .take(32)
            .collect::<String>();
        let preset = json
            .get("preset")
            .and_then(Value::as_str)
            .and_then(Preset::from_id);
        let mut slots: [Slot; SLOTS] = Default::default();
        if let Some(saved) = json.get("slots").and_then(Value::as_array) {
            for (slot, id) in slots.iter_mut().zip(saved) {
                *slot = id.as_str().map_or(Slot::Empty, Slot::read);
            }
        }
        Some(RadialPage {
            name: if name.trim().is_empty() {
                "horizon.radial.page.new".to_owned()
            } else {
                name
            },
            preset,
            slots,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RadialSettings {
    pub mode: RadialMode,
    pub stick: RadialStick,
    pub pages: Vec<RadialPage>,
}

impl Default for RadialSettings {
    fn default() -> Self {
        RadialSettings {
            mode: RadialMode::Hold,
            stick: RadialStick::Right,
            pages: Preset::ALL.iter().map(|preset| preset.page()).collect(),
        }
    }
}

impl RadialSettings {
    pub(crate) fn page(&self, index: usize) -> &RadialPage {
        &self.pages[index.min(self.pages.len().saturating_sub(1))]
    }

    pub(crate) fn page_mut(&mut self, index: usize) -> &mut RadialPage {
        let at = index.min(self.pages.len().saturating_sub(1));
        &mut self.pages[at]
    }

    pub(crate) fn to_json(&self) -> Value {
        let pages: Vec<Value> = self.pages.iter().map(RadialPage::to_json).collect();
        json!({
            "mode": self.mode.id(),
            "stick": self.stick.id(),
            "pages": pages,
        })
    }

    pub(crate) fn from_json(json: &Value) -> RadialSettings {
        let mut settings = RadialSettings::default();
        settings.mode = json
            .get("mode")
            .and_then(Value::as_str)
            .and_then(RadialMode::from_id)
            .unwrap_or(settings.mode);
        settings.stick = json
            .get("stick")
            .and_then(Value::as_str)
            .and_then(RadialStick::from_id)
            .unwrap_or(settings.stick);
        if let Some(saved) = json.get("pages").and_then(Value::as_array) {
            let pages: Vec<RadialPage> = saved.iter().filter_map(RadialPage::from_json).collect();
            if !pages.is_empty() {
                settings.pages = pages;
            }
        }
        settings
    }

    pub(crate) fn next_page(&mut self, page: usize, forward: bool) -> usize {
        let len = self.pages.len();
        if len <= 1 {
            return 0;
        }
        if forward {
            (page + 1) % len
        } else {
            (page + len - 1) % len
        }
    }

    pub(crate) fn add_page(&mut self) -> usize {
        if self.pages.len() >= MAX_PAGES {
            return self.pages.len() - 1;
        }
        let number = self.pages.len() + 1;
        let name = format!("{} {number}", crate::lang::tr!("radial.page.new"));
        self.pages.push(RadialPage {
            name,
            preset: None,
            slots: Default::default(),
        });
        self.pages.len() - 1
    }

    pub(crate) fn delete_page(&mut self, page: usize) -> usize {
        if self.pages.len() <= 1 {
            return 0;
        }
        let at = page.min(self.pages.len() - 1);
        self.pages.remove(at);
        at.min(self.pages.len() - 1)
    }

    pub(crate) fn reset_page(&mut self, page: usize) {
        let at = page.min(self.pages.len() - 1);
        if let Some(preset) = self.pages[at].preset {
            self.pages[at] = preset.page();
        } else {
            self.pages[at].slots = Default::default();
        }
    }
}

/// The stick's lengths that select, keep a selection and are at rest. Mirrors
/// Horizon's rescaling around the tuned 12% look deadzone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tilt {
    pub select: f32,
    pub keep: f32,
    pub rest: f32,
}

impl Tilt {
    pub(crate) fn for_deadzone(deadzone: f32) -> Self {
        let deadzone = if deadzone.is_finite() {
            deadzone.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let travel = (1.0 - deadzone) / (1.0 - TUNED_DEADZONE);
        let at = |tuned: f32| deadzone + (tuned - TUNED_DEADZONE) * travel;
        let select = at(SELECT_TILT).min(SELECT_TILT_MAX);
        let keep = at(SELECT_TILT * KEEP_TILT)
            .max(deadzone + KEEP_OVER_DEADZONE)
            .min(select);
        Tilt {
            select,
            keep,
            rest: REST_TILT.max(deadzone),
        }
    }
}

/// The slot a stick points at: 0 is up, then clockwise. `stick` uses screen
/// coordinates (x right, y down).
pub(crate) fn slot_at(stick: Vec2, tilt: f32) -> Option<usize> {
    let length = stick.length();
    if !length.is_finite() || length < tilt {
        return None;
    }
    let turns = stick.x.atan2(-stick.y) / std::f32::consts::TAU;
    Some((turns * SLOTS as f32).round().rem_euclid(SLOTS as f32) as usize % SLOTS)
}

fn keeps_slot(stick: Vec2, keep: f32, slot: usize) -> bool {
    let length = stick.length();
    if !length.is_finite() || length < keep {
        return false;
    }
    let tau = std::f32::consts::TAU;
    let wedge = tau / SLOTS as f32;
    let off = (stick.x.atan2(-stick.y) - slot as f32 * wedge).rem_euclid(tau);
    off.min(tau - off) <= wedge / 2.0 + KEEP_MARGIN
}

#[derive(Clone, Debug, Default)]
struct StickHistory(Vec<(f32, f32)>);

impl StickHistory {
    fn push(&mut self, now: f32, length: f32) {
        self.0.push((now, length));
        while self.0.get(1).is_some_and(|(at, _)| *at + LEAN_BEFORE_OPEN <= now) {
            self.0.remove(0);
        }
    }

    fn leant(&self, now: f32, rest: f32) -> bool {
        self.0
            .first()
            .is_some_and(|(oldest, _)| *oldest + LEAN_BEFORE_OPEN <= now)
            && self.0.iter().all(|(_, length)| *length >= rest)
    }
}

#[derive(Clone, Debug)]
struct Held {
    since: f32,
    stick: [f32; 2],
    selected: Option<usize>,
    neutral_since: Option<f32>,
    leaning: bool,
    ignored: Option<usize>,
    aimed: bool,
    latched: bool,
    selected_at: f32,
    settled: Option<usize>,
}

impl Held {
    fn new(since: f32, stick: [f32; 2]) -> Self {
        Held {
            since,
            stick,
            selected: None,
            neutral_since: None,
            leaning: false,
            ignored: None,
            aimed: false,
            latched: false,
            selected_at: since,
            settled: None,
        }
    }

    fn expire(&mut self, now: f32) {
        if self
            .neutral_since
            .is_some_and(|since| now - since >= NEUTRAL_RETENTION)
        {
            self.selected = None;
            self.neutral_since = None;
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct RadialMenu {
    page: usize,
    held: Option<Held>,
    history: [StickHistory; 2],
}

impl RadialMenu {
    pub(crate) fn is_open(&self) -> bool {
        self.held.is_some()
    }

    pub(crate) fn page(&self) -> usize {
        self.page
    }

    pub(crate) fn selected(&self) -> Option<usize> {
        self.held.as_ref().and_then(|held| held.selected)
    }

    pub(crate) fn latched(&self) -> bool {
        self.held.as_ref().is_some_and(|held| held.latched)
    }

    pub(crate) fn waiting(&self) -> bool {
        self.held
            .as_ref()
            .is_some_and(|held| held.leaning || held.ignored.is_some())
    }

    pub(crate) fn stick(&self) -> [f32; 2] {
        let [x, y] = self.held.as_ref().map_or([0.0; 2], |held| held.stick);
        let length = (x * x + y * y).sqrt();
        if !length.is_finite() {
            [0.0; 2]
        } else if length > 1.0 {
            [x / length, y / length]
        } else {
            [x, y]
        }
    }

    pub(crate) fn shown(&self, now: f32) -> bool {
        self.held
            .as_ref()
            .is_some_and(|held| held.latched || now - held.since >= DRAW_DELAY)
    }

    pub(crate) fn sample(&mut self, sticks: [Vec2; 2], now: f32) {
        for (history, stick) in self.history.iter_mut().zip(sticks) {
            let length = stick.length();
            let length = if length.is_finite() { length } else { 0.0 };
            history.push(now, length);
        }
    }

    pub(crate) fn open(&mut self, stick: usize, at: Vec2, tilt: Tilt, now: f32) {
        self.page = 0;
        let stick = stick.min(1);
        let leant = self.history[stick].leant(now, tilt.rest);
        self.held = Some(Held {
            leaning: slot_at(at, tilt.rest).is_some() && leant,
            ..Held::new(now, [at.x, at.y])
        });
    }

    pub(crate) fn took_over(&mut self) {
        if let Some(held) = &mut self.held {
            held.leaning = false;
            held.ignored = None;
        }
    }

    pub(crate) fn latch(&mut self) {
        if let Some(held) = &mut self.held {
            held.latched = true;
            held.neutral_since = None;
        }
    }

    pub(crate) fn update(&mut self, stick: Vec2, tilt: Tilt, now: f32) {
        let Some(held) = &mut self.held else {
            return;
        };
        held.stick = [stick.x, stick.y];
        if held.leaning {
            held.leaning = slot_at(stick, tilt.rest).is_some();
            return;
        }
        let kept = held
            .selected
            .filter(|slot| keeps_slot(stick, tilt.keep, *slot));
        let at = kept.or_else(|| slot_at(stick, tilt.select));
        if held.ignored.is_some() {
            if held.ignored == at {
                return;
            }
            held.ignored = None;
        }
        match at {
            Some(slot) => {
                if held.selected != Some(slot) {
                    if now - held.selected_at >= A_SETTLE {
                        held.settled = held.selected;
                    }
                    held.selected_at = now;
                }
                held.selected = Some(slot);
                held.aimed = true;
                held.neutral_since = None;
            }
            None if held.latched => {}
            None => {
                if held.selected.is_some() {
                    held.neutral_since.get_or_insert(now);
                }
                held.expire(now);
            }
        }
    }

    pub(crate) fn turn_page(
        &mut self,
        forward: bool,
        stick: Vec2,
        tilt: Tilt,
        pages: usize,
    ) -> Option<bool> {
        let held = self.held.as_ref().filter(|_| pages > 1)?;
        let next = (self.page + if forward { 1 } else { pages - 1 }) % pages;
        let wrapped = if forward {
            next < self.page
        } else {
            next > self.page
        };
        self.page = next;
        self.held = Some(Held {
            ignored: slot_at(stick, tilt.select),
            leaning: held.leaning,
            aimed: held.aimed,
            latched: held.latched,
            ..Held::new(held.since, [stick.x, stick.y])
        });
        Some(wrapped)
    }

    pub(crate) fn commit(&mut self, now: f32) -> Option<usize> {
        let mut held = self.held.take()?;
        if !held.latched {
            held.expire(now);
        }
        held.selected
    }

    pub(crate) fn commit_settled(&mut self, now: f32) -> Option<usize> {
        let (sliding, settled) = {
            let held = self.held.as_ref()?;
            (now - held.selected_at < A_SETTLE, held.settled)
        };
        let slot = self.commit(now)?;
        Some(if sliding { settled.unwrap_or(slot) } else { slot })
    }

    pub(crate) fn cancel(&mut self) {
        self.held = None;
    }
}


/// Draws the open radial page over the world. The menu itself owns the timing
/// and selection; this only paints what [`RadialMenu`] exposes.
pub(crate) fn draw(
    p: &mut Painter,
    cfg: &RadialSettings,
    menu: &RadialMenu,
    vw: f32,
    vh: f32,
) {
    use crate::lang::tr;
    const PANEL: u32 = 0xE0101318;
    const PANEL_EMPTY: u32 = 0x88101318;
    const PANEL_MISSING: u32 = 0xD0521717;
    const PANEL_SELECTED: u32 = 0xF0C9A227;
    const OUTLINE: u32 = 0x80FFFFFF;
    const OUTLINE_SELECTED: u32 = 0xFFFFE066;
    const INK: u32 = 0xFFFFFF;
    const INK_SELECTED: u32 = 0x101010;

    let center = Vec2::new(vw / 2.0, vh / 2.0);
    let shortest = vw.min(vh);
    let radius = (shortest * 0.27).clamp(78.0, 150.0);
    let tile_w = (shortest * 0.25).clamp(74.0, 126.0);
    let tile_h = 22.0;
    let page_index = menu.page();
    let page = cfg.page(page_index);
    let selected = menu.selected();

    let hub_w = (shortest * 0.32).clamp(118.0, 180.0);
    let hub_h = 46.0;
    p.rounded_rect(
        center.x - hub_w / 2.0,
        center.y - hub_h / 2.0,
        hub_w,
        hub_h,
        7.0,
        0xD00A0D12,
    );
    p.outline(
        center.x - hub_w / 2.0,
        center.y - hub_h / 2.0,
        hub_w,
        hub_h,
        0x99FFFFFF,
    );
    let page_caption = if cfg.pages.len() > 1 {
        format!("‹ {} ›", page.label())
    } else {
        page.label()
    };
    let page_caption = p.fit(&page_caption, hub_w - 12.0).into_owned();
    p.text_centered(&page_caption, center.x, center.y - 17.0, INK, true);
    let selected_caption = selected
        .map(|slot| page.slot(slot).caption())
        .filter(|caption| !caption.is_empty())
        .unwrap_or(tr!("radial.none_selected"));
    let selected_caption = p.fit(selected_caption, hub_w - 12.0).into_owned();
    let color = if selected.is_some() { 0xFFE066 } else { 0xA0A0A0 };
    p.text_centered(&selected_caption, center.x, center.y - 2.0, color, true);

    let [sx, sy] = menu.stick();
    let mark = center + Vec2::new(sx, sy) * (radius * 0.60);
    let mark_color = if menu.waiting() { 0x70909090 } else { 0xFFFFE066 };
    p.rounded_rect(mark.x - 3.0, mark.y - 3.0, 6.0, 6.0, 3.0, mark_color);

    let tau = std::f32::consts::TAU;
    for slot in 0..SLOTS {
        let angle = slot as f32 * tau / SLOTS as f32;
        let dir = Vec2::new(angle.sin(), -angle.cos());
        let at = center + dir * radius;
        let x = at.x - tile_w / 2.0;
        let y = at.y - tile_h / 2.0;
        let held = page.slot(slot);
        let (fill, edge, ink) = if selected == Some(slot) {
            (PANEL_SELECTED, OUTLINE_SELECTED, INK_SELECTED)
        } else if let Slot::Missing(_) = held {
            (PANEL_MISSING, 0xB0FF9090, INK)
        } else if held.is_empty() {
            (PANEL_EMPTY, 0x40FFFFFF, 0x8A8A8A)
        } else {
            (PANEL, OUTLINE, INK)
        };
        p.rounded_rect(x, y, tile_w, tile_h, 5.0, fill);
        p.outline(x, y, tile_w, tile_h, edge);
        if !held.is_empty() {
            let caption = p.fit(held.caption(), tile_w - 8.0).into_owned();
            p.text_centered(&caption, at.x, at.y - 4.5, ink, true);
        }
    }

    let hint = if cfg.mode == RadialMode::Toggle {
        tr!("radial.hint.toggle")
    } else {
        tr!("radial.hint.hold")
    };
    let hint_y = (center.y + radius + tile_h + 6.0).min(vh - 12.0);
    p.text_centered(hint, center.x, hint_y, INK, true);
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOWN: Vec2 = Vec2::new(0.0, 1.0);

    fn menu() -> (RadialMenu, Tilt) {
        (RadialMenu::default(), Tilt::for_deadzone(0.12))
    }

    #[test]
    fn slots_follow_screen_coordinates_clockwise_from_the_top() {
        let tilt = 0.5;
        assert_eq!(slot_at(Vec2::new(0.0, -1.0), tilt), Some(0));
        assert_eq!(slot_at(Vec2::new(1.0, -1.0), tilt), Some(1));
        assert_eq!(slot_at(Vec2::new(1.0, 0.0), tilt), Some(2));
        assert_eq!(slot_at(Vec2::new(1.0, 1.0), tilt), Some(3));
        assert_eq!(slot_at(Vec2::new(0.0, 1.0), tilt), Some(4));
        assert_eq!(slot_at(Vec2::new(-1.0, 1.0), tilt), Some(5));
        assert_eq!(slot_at(Vec2::new(-1.0, 0.0), tilt), Some(6));
        assert_eq!(slot_at(Vec2::new(-1.0, -1.0), tilt), Some(7));
        assert_eq!(slot_at(Vec2::new(0.2, 0.0), tilt), None);
    }

    #[test]
    fn tilt_rescales_with_the_deadzone_and_stays_inside_the_stick() {
        for deadzone in [0.0, 0.05, 0.12, 0.3, 0.5, 1.0] {
            let tilt = Tilt::for_deadzone(deadzone);
            assert!(tilt.keep <= tilt.select + 1e-6);
            assert!(tilt.select <= 0.93 + 1e-6);
            assert!(tilt.rest >= deadzone - 1e-6);
        }
        assert_eq!(Tilt::for_deadzone(0.12), Tilt { select: 0.5, keep: 0.35, rest: 0.25 });
    }

    #[test]
    fn overlay_waits_120ms() {
        let (mut menu, tilt) = menu();
        menu.open(1, DOWN, tilt, 0.0);
        assert!(menu.is_open());
        assert!(!menu.shown(0.119));
        assert!(menu.shown(0.120));
    }

    #[test]
    fn release_after_the_draw_delay_commits_the_slot_under_the_stick() {
        let (mut menu, tilt) = menu();
        menu.open(1, Vec2::ZERO, tilt, 0.0);
        menu.update(DOWN, tilt, 0.05);
        assert_eq!(menu.selected(), Some(4));
        assert_eq!(menu.commit(0.15), Some(4));
        assert!(!menu.is_open());
    }

    #[test]
    fn a_quick_tap_draws_nothing_and_runs_nothing() {
        let (mut menu, tilt) = menu();
        menu.open(1, Vec2::ZERO, tilt, 0.0);
        menu.update(Vec2::ZERO, tilt, 0.03);
        assert!(!menu.shown(0.05));
        assert_eq!(menu.commit(0.05), None);
    }

    #[test]
    fn neutral_retains_selection_for_250ms_then_expires_it() {
        let (mut menu, tilt) = menu();
        menu.open(1, Vec2::ZERO, tilt, 0.0);
        menu.update(DOWN, tilt, 0.1);
        assert_eq!(menu.selected(), Some(4));
        menu.update(Vec2::ZERO, tilt, 0.2);
        menu.update(Vec2::ZERO, tilt, 0.449);
        assert_eq!(menu.selected(), Some(4));
        menu.update(Vec2::ZERO, tilt, 0.451);
        assert_eq!(menu.selected(), None);
    }

    #[test]
    fn latched_toggle_keeps_selection_while_the_stick_rests() {
        let (mut menu, tilt) = menu();
        menu.open(1, Vec2::ZERO, tilt, 0.0);
        menu.latch();
        assert!(menu.latched());
        assert!(menu.shown(0.0));
        menu.update(DOWN, tilt, 0.05);
        menu.update(Vec2::ZERO, tilt, 0.3);
        assert_eq!(menu.selected(), Some(4));
        assert_eq!(menu.commit(10.0), Some(4));
    }

    #[test]
    fn a_stick_held_before_opening_waits_until_rest() {
        let (mut menu, tilt) = menu();
        for i in 0..10 {
            menu.sample([Vec2::ZERO, DOWN], i as f32 * 0.02);
        }
        menu.open(1, DOWN, tilt, 0.18);
        assert!(menu.waiting());
        menu.update(DOWN, tilt, 0.20);
        assert_eq!(menu.selected(), None);
        menu.update(Vec2::ZERO, tilt, 0.25);
        assert!(!menu.waiting());
        menu.update(DOWN, tilt, 0.30);
        assert_eq!(menu.selected(), Some(4));
    }

    #[test]
    fn a_quick_flick_out_and_back_still_selects_before_the_tap_ends() {
        let (mut menu, tilt) = menu();
        menu.open(1, Vec2::ZERO, tilt, 0.0);
        menu.update(DOWN, tilt, 0.05);
        menu.update(Vec2::ZERO, tilt, 0.10);
        assert_eq!(menu.commit(0.13), Some(4));
    }

    #[test]
    fn keep_hysteresis_holds_a_slot_just_past_its_wedge() {
        let (mut menu, tilt) = menu();
        menu.open(1, Vec2::ZERO, tilt, 0.0);
        menu.update(DOWN, tilt, 0.05);
        let oblique = Vec2::new(0.35, 0.9).normalize() * 0.5;
        menu.update(oblique, tilt, 0.10);
        assert_eq!(menu.selected(), Some(4));
    }

    #[test]
    fn turning_a_page_clears_the_selection_until_the_stick_moves() {
        let (mut menu, tilt) = menu();
        menu.open(1, Vec2::ZERO, tilt, 0.0);
        menu.update(DOWN, tilt, 0.05);
        assert_eq!(menu.turn_page(true, DOWN, tilt, 2), Some(false));
        assert_eq!(menu.page(), 1);
        assert_eq!(menu.selected(), None);
        menu.update(DOWN, tilt, 0.10);
        assert_eq!(menu.selected(), None, "the held slot is ignored after a page turn");
        menu.update(Vec2::ZERO, tilt, 0.15);
        menu.update(Vec2::new(0.0, -1.0), tilt, 0.20);
        assert_eq!(menu.selected(), Some(0));
        assert_eq!(menu.turn_page(true, Vec2::ZERO, tilt, 2), Some(true));
        assert_eq!(menu.page(), 0);
        assert_eq!(menu.turn_page(true, Vec2::ZERO, tilt, 1), None);
    }

    #[test]
    fn toggle_commit_settles_from_a_sliding_thumb() {
        let (mut menu, tilt) = menu();
        menu.open(1, Vec2::ZERO, tilt, 0.0);
        menu.latch();
        menu.update(DOWN, tilt, 0.20);
        menu.update(DOWN, tilt, 0.40);
        menu.update(Vec2::new(1.0, 0.0), tilt, 0.41);
        assert_eq!(menu.selected(), Some(2));
        assert_eq!(menu.commit_settled(0.45), Some(4), "runs the settled slot, not the thumb slide");
    }

    #[test]
    fn radial_settings_round_trip_and_keep_unknown_slots() {
        let mut settings = RadialSettings::default();
        settings.mode = RadialMode::Toggle;
        settings.stick = RadialStick::Either;
        settings.pages[0].slots[1] = Slot::Missing("mod:custom".to_owned());
        let json = settings.to_json();
        let loaded = RadialSettings::from_json(&json);
        assert_eq!(loaded, settings);
        assert_eq!(loaded.pages[0].slot(1), &Slot::Missing("mod:custom".to_owned()));
        assert_eq!(loaded.page(0).slot(0).action(), Some(RadialAction::Advancements));
        assert_eq!(loaded.page(1).slot(2).action(), Some(RadialAction::ToggleGui));
    }

    #[test]
    fn pages_can_be_added_capped_deleted_and_reset_to_their_preset() {
        let mut settings = RadialSettings::default();
        let added = settings.add_page();
        assert_eq!(added, 2);
        assert!(settings.page(2).slots.iter().all(Slot::is_empty));
        settings.page_mut(2).slots[0] = Slot::Action(RadialAction::Chat);
        settings.reset_page(2);
        assert!(settings.page(2).slot(0).is_empty());
        while settings.pages.len() < MAX_PAGES {
            settings.add_page();
        }
        assert_eq!(settings.pages.len(), MAX_PAGES);
        assert_eq!(settings.add_page(), MAX_PAGES - 1);
        assert_eq!(settings.next_page(MAX_PAGES - 1, true), 0);
        assert_eq!(settings.next_page(0, false), MAX_PAGES - 1);

        let preset = settings.pages[0].clone();
        settings.page_mut(0).slots[0] = Slot::Action(RadialAction::Chat);
        settings.reset_page(0);
        assert_eq!(settings.pages[0], preset);

        let last = settings.delete_page(MAX_PAGES - 1);
        assert_eq!(last, MAX_PAGES - 2);
        while settings.pages.len() > 1 {
            settings.delete_page(1);
        }
        assert_eq!(settings.delete_page(0), 0);
        assert_eq!(settings.pages.len(), 1);
        assert_eq!(settings.next_page(0, true), 0);
    }

    #[test]
    fn unsupported_and_unknown_action_ids_stay_preserved() {
        assert_eq!(RadialAction::from_id("key.emote"), None);
        assert_eq!(Slot::read("key.emote"), Slot::Missing("key.emote".to_owned()));
        assert_eq!(Slot::read(" key.chat ").action(), Some(RadialAction::Chat));
        assert_eq!(Slot::read(""), Slot::Empty);
        assert_eq!(RadialAction::Chat.key_action(), Some(Action::Chat));
        assert_eq!(RadialAction::HotbarNext.hotbar_step(), 1);
        assert_eq!(RadialAction::HotbarPrevious.hotbar_step(), -1);
    }

    #[test]
    fn ctrl_cancel_leaves_nothing_to_commit() {
        let (mut menu, tilt) = menu();
        menu.open(1, Vec2::ZERO, tilt, 0.0);
        menu.update(DOWN, tilt, 0.10);
        menu.cancel();
        assert!(!menu.is_open());
        assert_eq!(menu.commit(0.20), None);
    }
}
