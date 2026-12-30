//! Everything inside the window: the gauges, the cards, the page for one reading, scrolling and animations.
//! Only the parts that changed are drawn again, into a picture that is kept between redraws.
use crate::apps::{self, App, Use};
use crate::gfx::*;
use crate::sensors::{HwType, Kind};
use crate::specs::{Part, Spec};
use crate::worker::Update;
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Instant;

const BACK: Color = rgb(13, 15, 23);
const CARD: Color = rgb(23, 27, 40);
const EDGE: Color = rgb(38, 44, 63);
const TRACK: Color = rgb(40, 46, 65);
const INK: Color = rgb(241, 243, 250);
const SOFT: Color = rgb(146, 154, 178);
const BLUE: Color = rgb(96, 165, 250);
const VIOLET: Color = rgb(167, 139, 250);
const TEAL: Color = rgb(45, 212, 191);
const AMBER: Color = rgb(251, 191, 36);
const RED: Color = rgb(248, 113, 113);

const DIALS: [&str; 4] = ["CPU temperature", "GPU temperature", "CPU usage", "Memory usage"];
const COAST: f32 = 0.32;

/// Every number that can move has a name.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum M { Slide, Pulse, Page, Scrollbar, Dial(usize), Chevron(usize), Bar(u32), Hover(Card), Arrive(Card), Choice(u32), X(u64), Y(u64), H(u64), Span, Ceiling(u32), Apps, App(u64), Spot(u64), Pill(usize), Grow(usize), Check }
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Card { Dial(usize), Group(u64), Graph, Fact(usize), Apps, Others, Spec(usize) }

/// One moving number: it glides from where it is to where it should be. `area` is the part of the page it changes, or None for all of it.
struct Motion { now: f32, goal: f32, speed: f32, close: f32, area: Option<Rect>, small: bool, drawn: f32 }

#[derive(Clone, Copy, PartialEq)]
pub enum Click { Open(u32, Option<usize>), Specs, Back, Minutes(u32), More(u64), Pill(usize), Check, Copy }
#[derive(Clone, Copy)]
struct Link { area: Rect, click: Click }

struct Reading { key: u32, group: usize, name: String, kind: Kind, value: f32, text: String }
impl Reading {
    fn label(&self) -> String {
        let kind = match self.kind { Kind::Fan => "fan", Kind::Clock => "clock", Kind::Power => "power", _ => return self.name.clone() };
        if self.name.to_lowercase().contains(kind) { self.name.clone() } else { format!("{} {kind}", self.name) }
    }
}
struct Group { id: u64, name: String, ty: HwType, items: Vec<usize> }

pub struct Pill { pub text: String, pub on: bool, pub shown: bool, color: Color }

fn format(kind: Kind, v: f32) -> String {
    let whole = v.round() + 0.0;
    match kind {
        Kind::Temperature => format!("{whole:.0} \u{b0}C"),
        Kind::Load => format!("{whole:.0} %"),
        Kind::Fan => format!("{whole:.0} RPM"),
        Kind::Clock => format!("{whole:.0} MHz"),
        Kind::Power => format!("{v:.1} W"),
        Kind::Data => format!("{v:.1} GB"),
    }
}
fn rank(k: Kind) -> u8 { match k { Kind::Temperature => 0, Kind::Load => 1, _ => 2 } }
fn hash(s: &str) -> u64 { s.bytes().fold(0xcbf29ce484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3)) }
// Green, then amber around 60, then red around 80, fading from one to the next.
fn heat(c: f32) -> Color { if c < 70.0 { blend(TEAL, AMBER, (c - 57.0) / 6.0) } else { blend(AMBER, RED, (c - 77.0) / 6.0) } }
/// The next round number above the highest value, for the top of the graph.
fn nice(high: f32) -> f32 {
    if high <= 0.0 { return 1.0 }
    let size = 10f64.powf((high as f64).log10().floor());
    [1.0, 2.0, 4.0, 6.0, 8.0, 10.0].into_iter().find(|s| high as f64 * 1.05 <= s * size).unwrap_or(20.0) as f32 * size as f32
}
fn tag(ty: HwType) -> (&'static str, Color) {
    match ty {
        t if t.is_gpu() => ("GPU", TEAL),
        HwType::Cpu => ("CPU", BLUE),
        HwType::Memory => ("MEMORY", VIOLET),
        HwType::Storage => ("DRIVE", AMBER),
        HwType::SuperIO => ("BOARD", SOFT),
        _ => ("OTHER", SOFT),
    }
}
fn part_tag(p: Part) -> (&'static str, Color) {
    match p {
        Part::Cpu => ("CPU", BLUE),
        Part::Gpu => ("GPU", TEAL),
        Part::Memory => ("MEMORY", VIOLET),
        Part::Board => ("BOARD", SOFT),
        Part::Drives => ("STORAGE", AMBER),
        Part::Screens => ("DISPLAY", TEAL),
        Part::Windows => ("SYSTEM", BLUE),
        Part::Network => ("NETWORK", VIOLET),
        Part::Sound => ("SOUND", AMBER),
    }
}
fn app_kind(ty: HwType) -> Option<Use> { match ty { HwType::Cpu => Some(Use::Cpu), HwType::Memory => Some(Use::Memory), t if t.is_gpu() => Some(Use::Gpu), _ => None } }

pub struct View {
    pub s: f32, w: f32, h: f32, full_h: f32,
    data: Vec<Reading>, groups: Vec<Group>, dials: [Option<usize>; 4], history: [VecDeque<f32>; 4],
    past: HashMap<u32, VecDeque<(u32, f32)>>, last_point: u32, start: Instant,
    open: HashSet<u64>, links: Vec<Link>, cards: Vec<(Rect, Card)>, rows: HashMap<u32, Rect>,
    motions: HashMap<M, Motion>, pub running: bool, clock: Instant, paint_ms: f32,
    offset: i32, content: i32, scroll: f32, speed: f32, drawn: i32, grab: Option<i32>, over_bar: bool,
    snap: bool, resting: bool, hovered: Option<Card>, hot: Option<Click>, mouse: (f32, f32), down: Option<Click>,
    detail: Option<u32>, detail_title: String, home_offset: i32, minutes: u32, on_specs: bool, specs: Option<Vec<Spec>>, copied: Option<bool>,
    pub app_kind: Option<Use>, apps: Option<Vec<App>>, app_problem: Option<&'static str>,
    pub pills: [Pill; 2], status: String, check: String, checking: bool, check_box: Rect,
    damage: Vec<Rect>, all: bool, bottom: bool, trends: [Rect; 4],
}

/// What the window has to do after something happened here.
pub enum Then { Nothing, Pill(usize), ReadApps, ReadSpecs, Check, Copy(String) }

struct Paint<'a, 'b> { g: &'a Gfx<'b>, damage: &'a [Rect], all: bool }
impl Paint<'_, '_> { fn sees(&self, r: Rect) -> bool { self.all || self.damage.iter().any(|d| d.meets(&r)) } }

impl View {
    pub fn new(s: f32) -> View {
        let pill = |text: &str, color| Pill { text: text.into(), on: true, shown: false, color };
        View { s, w: 0.0, h: 0.0, full_h: 0.0, data: vec![], groups: vec![], dials: [None; 4], history: Default::default(), past: HashMap::new(), last_point: 0, start: Instant::now(),
            open: HashSet::new(), links: vec![], cards: vec![], rows: HashMap::new(), motions: HashMap::new(), running: false, clock: Instant::now(), paint_ms: 5.0,
            offset: 0, content: 0, scroll: 0.0, speed: 0.0, drawn: 0, grab: None, over_bar: false, snap: true, resting: false, hovered: None, hot: None, mouse: (-1.0, -1.0), down: None,
            detail: None, detail_title: String::new(), home_offset: 0, minutes: 1, on_specs: false, specs: None, copied: None, app_kind: None, apps: None, app_problem: None,
            pills: [pill("Missing temperatures? Click to install the free PawnIO sensor driver", BLUE), pill("", TEAL)], status: String::new(), check: "Check for updates".into(), checking: false, check_box: Rect::default(), damage: vec![], all: true, bottom: true, trends: [Rect::default(); 4] }
    }

    fn now(&self) -> u32 { self.start.elapsed().as_millis() as u32 }
    fn at_home(&self) -> bool { self.detail.is_none() && !self.on_specs }
    fn max_offset(&self) -> i32 { (self.content - self.h as i32).max(0) }
    pub fn dirty(&self) -> bool { self.all || self.bottom || !self.damage.is_empty() || self.scroll.round() as i32 != self.drawn }
    pub fn redraw(&mut self) { self.all = true }
    pub fn rest(&mut self, resting: bool) { self.resting = resting }

    // ---- Movement ----

    /// Gives the current value of a named number and keeps it moving towards the goal.
    fn glide(&mut self, name: M, goal: f32, start: f32, seconds: f32, close: f32, area: Option<Rect>) -> f32 {
        let m = self.motions.entry(name).or_insert(Motion { now: start, goal, speed: seconds, close, area, small: false, drawn: start });
        m.goal = goal;
        m.speed = seconds;
        m.close = close;
        m.area = area;
        m.small = matches!(name, M::Slide | M::Pulse | M::Dial(_));
        // These jump straight there when another window is in use.
        if m.small && self.resting { m.now = goal }
        let now = m.now;
        if now != goal { self.run() }
        now
    }
    fn run(&mut self) { if !self.running { self.clock = Instant::now(); self.running = true } }
    /// Same, for positions and sizes. They jump instead of gliding while the window is being resized.
    fn place(&mut self, name: M, goal: f32) -> f32 {
        let now = self.glide(name, goal, goal, 0.09, 0.5, None);
        if !self.snap { return now }
        self.motions.get_mut(&name).unwrap().now = goal;
        goal
    }
    fn kick(&mut self, name: M) {
        let area = self.motions.get(&name).and_then(|m| m.area);
        self.motions.insert(name, Motion { now: 1.0, goal: 0.0, speed: 0.12, close: 0.02, area, small: name != M::Page, drawn: 1.0 });
        self.run();
    }
    /// Bars only animate changes big enough to see, so tiny ones cost nothing.
    fn bar(&mut self, key: u32, value: f32, area: Rect) -> f32 {
        if let Some(m) = self.motions.get_mut(&M::Bar(key)) { if m.now == m.goal && (self.resting || (m.now - value).abs() < 3.0) { m.now = value } }
        self.glide(M::Bar(key), value, 0.0, 0.12, 0.5, Some(area))
    }

    /// Moves everything one step. Gives how long to wait for the next one.
    pub fn frame(&mut self) -> u32 {
        let passed = self.clock.elapsed().as_secs_f32().min(0.1);
        self.clock = Instant::now();
        let (mut moving, mut large) = (false, self.snap);
        for (name, m) in &mut self.motions {
            if m.now == m.goal { continue }
            m.now += (m.goal - m.now) * (1.0 - (-passed / m.speed).exp());
            if (m.goal - m.now).abs() <= m.close { m.now = m.goal } else { moving = true }
            if !m.small { large = true }
            // Steps too small to see are not drawn.
            let step = match name { M::Slide => 0.34 * 59.0 / self.trends[0].w.max(1.0), M::Pulse => 0.08, M::Dial(_) => 0.35, M::Bar(_) => 0.3, _ => 0.0 };
            if m.now != m.goal && (m.now - m.drawn).abs() < step { continue }
            m.drawn = m.now;
            match (name, m.area) {
                (M::Slide, None) => self.damage.extend(self.trends.iter().map(|t| rect(t.x, t.y - 2.0, t.w, t.h + 4.0))),
                (M::Pill(_) | M::Check, _) => self.bottom = true,
                (M::Grow(_), _) => { self.bottom = true; self.all = true; large = true }
                (_, Some(a)) => self.damage.push(a),
                _ => { self.all = true; large = true }
            }
        }
        if self.speed != 0.0 {
            // Coasts after the wheel stops, slowing down a little more each frame.
            let keep = (-passed / COAST).exp();
            self.scroll += self.speed * COAST * (1.0 - keep);
            self.speed *= keep;
            let max = self.max_offset() as f32;
            if self.scroll <= 0.0 || self.scroll >= max || self.speed.abs() < 12.0 * self.s { self.speed = 0.0 }
            self.scroll = self.scroll.clamp(0.0, max);
            self.offset = self.scroll.round() as i32;
            moving = true;
            large = true;
        } else if self.scroll != self.offset as f32 {
            self.scroll += (self.offset as f32 - self.scroll) * (1.0 - (-passed / 0.07).exp());
            if (self.offset as f32 - self.scroll).abs() < 0.5 { self.scroll = self.offset as f32 } else { moving = true }
            large = true;
        }
        if self.motions.contains_key(&M::Grow(0)) || self.motions.contains_key(&M::Grow(1)) { self.layout() }
        self.running = moving;
        // Small changes get 25 frames a second. Drawing is also kept to about a quarter of one core, except while scrolling.
        let share = if self.speed != 0.0 || self.scroll != self.offset as f32 { 1.3 } else { 4.0 };
        ((self.paint_ms * share).min(100.0) as u32).max(if large { 15 } else { 40 })
    }

    pub fn resize(&mut self, w: f32, h: f32) {
        self.w = w;
        self.full_h = h;
        self.snap = true;
        self.all = true;
        self.bottom = true;
        self.layout();
    }
    fn layout(&mut self) {
        let mut h = self.full_h - (36.0 * self.s).floor();
        for i in 0..2 { if self.pills[i].shown { h -= self.motions.get(&M::Grow(i)).map_or((54.0 * self.s).floor(), |m| m.now.round()) } }
        self.h = h.max(0.0);
    }
    /// Shows one of the big buttons. It slides up into view.
    pub fn reveal(&mut self, i: usize, slide: bool) {
        self.pills[i].shown = true;
        if slide { let full = (54.0 * self.s).floor(); self.glide(M::Grow(i), full, 1.0, 0.07, 0.5, None); }
        self.layout();
        self.all = true;
        self.bottom = true;
    }
    pub fn pill(&mut self, i: usize, on: bool, text: &str) { self.pills[i].on = on; self.pills[i].text = text.into(); self.bottom = true }

    /// Shows what came out of looking for an update.
    pub fn checked(&mut self, text: String) { self.check = text; self.checking = false; self.bottom = true }

    // ---- Readings ----

    pub fn update(&mut self, u: Update, minimised: bool) {
        if let Some(s) = u.status { self.status = s; self.bottom = true }
        if let Some((parts, infos)) = u.layout {
            self.groups.clear();
            let mut place = Vec::new();
            for (name, ty) in &parts {
                // Two parts with the same name share a card.
                place.push(self.groups.iter().position(|g| g.name == *name).unwrap_or_else(|| {
                    self.groups.push(Group { id: hash(name), name: name.clone(), ty: *ty, items: vec![] });
                    self.groups.len() - 1
                }));
            }
            self.data = infos.into_iter().map(|i| Reading { key: i.key, group: place[i.hardware], name: i.name, kind: i.kind, value: f32::NAN, text: String::new() }).collect();
            for (i, r) in self.data.iter().enumerate() { self.groups[r.group].items.push(i) }
            for g in &mut self.groups { g.items.sort_by_key(|i| rank(self.data[*i].kind)) }
            // Cards for parts that have nothing to show are left out.
            let mut kept = vec![usize::MAX; self.groups.len()];
            let mut n = 0;
            for (i, g) in self.groups.iter().enumerate() { if !g.items.is_empty() { kept[i] = n; n += 1 } }
            self.groups.retain(|g| !g.items.is_empty());
            for r in &mut self.data { r.group = kept[r.group] }
            let cpu = |t: HwType| t == HwType::Cpu;
            self.dials = [self.pick(cpu, Kind::Temperature, &["Package", "Tctl", "Average"]), self.pick(HwType::is_gpu, Kind::Temperature, &["Core"]),
                self.pick(cpu, Kind::Load, &["Total"]), self.pick(|t| t == HwType::Memory, Kind::Load, &["Memory"])];
            self.all = true;
        }
        for (r, v) in self.data.iter_mut().zip(&u.values) {
            r.value = *v;
            let text = format(r.kind, *v);
            if text != r.text { r.text = text; if let Some(a) = self.rows.get(&r.key) { self.damage.push(*a) } }
        }
        let now = self.now();
        if self.last_point == 0 || now - self.last_point > 900 {
            self.last_point = now.max(1);
            for r in &self.data {
                let p = self.past.entry(r.key).or_default();
                if p.len() >= 960 { p.pop_front(); }
                p.push_back((now, r.value));
            }
            for i in 0..4 {
                let Some(d) = self.dials[i] else { continue };
                if self.history[i].len() > 60 { self.history[i].pop_front(); }
                self.history[i].push_back(self.data[d].value);
            }
            if !self.resting && !minimised && !self.on_specs { self.kick(M::Slide); self.kick(M::Pulse) }
        }
        // The gauges and the graph change every time.
        for (r, c) in &self.cards { if matches!(c, Card::Dial(_) | Card::Graph | Card::Fact(_)) { self.damage.push(r.whole()) } }
    }

    fn pick(&self, ty: fn(HwType) -> bool, kind: Kind, preferred: &[&str]) -> Option<usize> {
        let found: Vec<usize> = (0..self.data.len()).filter(|i| { let r = &self.data[*i]; let g = &self.groups[r.group]; ty(g.ty) && r.kind == kind && !r.name.contains("Virtual") && !g.name.contains("Virtual") }).collect();
        preferred.iter().find_map(|w| found.iter().copied().find(|i| self.data[*i].name.contains(w))).or(found.first().copied())
    }

    pub fn set_apps(&mut self, kind: Use, list: Result<Option<Vec<App>>, String>) -> bool {
        if self.app_kind != Some(kind) { return true }
        match list {
            Ok(None) => return true,
            Ok(Some(l)) => { self.apps = Some(l); self.app_problem = None }
            Err(_) => { self.app_problem = Some(if kind == Use::Gpu { "Couldn't read which apps are using graphics." } else { "Couldn't read the list of apps." }); self.all = true; return false }
        }
        // The card may change size, which moves nothing else unless its height differs.
        for (r, c) in &self.cards { if *c == Card::Apps { self.damage.push(r.whole()) } }
        true
    }
    pub fn measured(&self) -> bool { self.apps.is_some() }

    /// Shows for a moment whether copying worked.
    pub fn copied(&mut self, worked: Option<bool>) { self.copied = worked; if self.on_specs { self.all = true } }
    pub fn set_specs(&mut self, list: Vec<Spec>) { if self.specs.as_ref() != Some(&list) { self.specs = Some(list); if self.on_specs { self.all = true } } }

    // ---- Pages ----

    fn go(&mut self, click: Click) -> Then {
        match click {
            Click::Open(key, dial) => {
                let Some(r) = self.data.iter().find(|r| r.key == key) else { return Then::Nothing };
                let (title, kind) = (dial.map_or_else(|| r.label(), |d| DIALS[d].into()), app_kind(self.groups[r.group].ty));
                if self.detail.is_none() { self.home_offset = self.offset }
                self.detail = Some(key);
                self.detail_title = title;
                if kind != self.app_kind { self.apps = None; self.app_problem = None; apps::rest() }
                self.app_kind = kind;
                self.turn(0);
                if kind.is_some() { return Then::ReadApps }
            }
            Click::Back => {
                if self.at_home() { return Then::Nothing }
                self.detail = None;
                self.on_specs = false;
                self.app_kind = None;
                self.apps = None;
                apps::rest();
                self.motions.retain(|m, _| !matches!(m, M::App(_) | M::Spot(_) | M::Ceiling(_)));
                self.turn(self.home_offset);
            }
            Click::Specs => {
                self.home_offset = self.offset;
                self.on_specs = true;
                self.turn(0);
                // What was read before shows right away, and is replaced when something changed.
                return Then::ReadSpecs
            }
            Click::Minutes(m) => { self.minutes = m; self.all = true }
            Click::More(g) => { if !self.open.remove(&g) { self.open.insert(g); } self.all = true }
            Click::Pill(i) => return Then::Pill(i),
            Click::Copy => if let Some(l) = &self.specs { return Then::Copy(crate::specs::as_text(l)) },
            Click::Check => { self.check = "Checking...".into(); self.checking = true; self.bottom = true; return Then::Check }
        }
        Then::Nothing
    }

    fn turn(&mut self, place: i32) {
        self.offset = place;
        self.scroll = place as f32;
        self.speed = 0.0;
        self.snap = true;
        self.hot = None;
        self.hovered = None;
        self.rows.clear();
        self.kick(M::Page);
        self.all = true;
    }

    // ---- Mouse, wheel and keys ----

    fn thumb(&self) -> Option<Rect> {
        let max = self.max_offset();
        if max == 0 { return None }
        let room = self.h as i32 - 8;
        let h = room.min((room as i64 * self.h as i64 / self.content as i64).max(40) as i32);
        let w = (6.0 * self.s).floor();
        Some(rect(self.w - w - 5.0, 4.0 + ((room - h) as f32 * self.scroll.min(max as f32) / max as f32).floor(), w, h as f32))
    }
    fn on_bar(&self, x: f32) -> bool { self.max_offset() > 0 && x >= self.w - 16.0 * self.s }

    fn scroll_to(&mut self, value: i32) {
        let value = value.clamp(0, self.max_offset());
        self.speed = 0.0;
        if value == self.offset { return }
        self.offset = value;
        if self.grab.is_some() { self.scroll = value as f32 } else { self.run() }
    }

    // Each step of the wheel adds speed, so quick flicks travel further and glide to a stop.
    pub fn wheel(&mut self, steps: f32) {
        if self.max_offset() == 0 { return }
        let (limit, boost) = (9000.0 * self.s, 1.0 + 0.8 * (self.speed.abs() / (2500.0 * self.s)).min(1.0));
        if self.speed * steps < 0.0 { self.speed = 0.0 }
        self.speed = (self.speed + steps * boost * 85.0 * self.s / COAST).clamp(-limit, limit);
        self.run();
    }

    pub fn key(&mut self, code: u32) {
        let (page, line) = (self.h as i32 * 9 / 10, (40.0 * self.s) as i32);
        match code {
            0x28 => self.scroll_to(self.offset + line),
            0x26 => self.scroll_to(self.offset - line),
            0x22 => self.scroll_to(self.offset + page),
            0x21 => self.scroll_to(self.offset - page),
            0x24 => self.scroll_to(0),
            0x23 => self.scroll_to(self.max_offset()),
            0x1B | 0x08 => self.back(),
            _ => {}
        }
    }
    pub fn back(&mut self) { self.go(Click::Back); }

    fn drag(&mut self, y: f32) {
        let (Some(t), Some(grab)) = (self.thumb(), self.grab) else { return };
        let room = self.h as i32 - 8 - t.h as i32;
        if room > 0 { self.scroll_to(((y as i64 - grab as i64 - 4) * self.max_offset() as i64 / room as i64) as i32) }
    }

    fn pill_box(&self, i: usize) -> Rect {
        let s = self.s;
        // The first button sits lower, and both sit above the status line.
        let height = |i: usize| if self.pills[i].shown { self.motions.get(&M::Grow(i)).map_or((54.0 * s).floor(), |m| m.now.round()) } else { 0.0 };
        let bottom = self.full_h - (36.0 * s).floor() - if i == 1 { height(0) } else { 0.0 };
        rect(0.0, bottom - height(i), self.w, height(i))
    }

    fn link_at(&self, x: f32, y: f32) -> Option<Click> {
        if y >= self.h && !self.checking && !self.pills[1].shown && self.check_box.has(x, y) { return Some(Click::Check) }
        if y >= self.h { return (0..2).find(|i| self.pills[*i].shown && self.pills[*i].on && self.pill_box(*i).has(x, y)).map(Click::Pill) }
        if self.on_bar(x) { return None }
        self.links.iter().rev().find(|l| l.area.has(x, y + self.drawn as f32)).map(|l| l.click)
    }

    pub fn moved(&mut self, x: f32, y: f32) {
        if self.grab.is_some() { self.drag(y); return }
        let over = y < self.h && self.on_bar(x);
        let card = if over || y >= self.h { None } else { self.cards.iter().find(|c| c.0.has(x, y + self.drawn as f32)).map(|c| c.1) };
        let link = self.link_at(x, y);
        let old = self.mouse;
        self.mouse = (x, y);
        if over != self.over_bar || card != self.hovered || link != self.hot { self.hover(over, card, link) }
        if self.detail.is_some() && old != self.mouse { self.touch(Card::Graph) }
    }
    fn touch(&mut self, card: Card) { for (r, c) in &self.cards { if *c == card { self.damage.push(r.whole()) } } }
    fn hover(&mut self, over: bool, card: Option<Card>, link: Option<Click>) {
        // Only what the mouse left and what it reached need drawing.
        for c in [self.hovered, card].into_iter().flatten() { self.touch(c) }
        for l in [self.hot, link].into_iter().flatten() {
            if let Click::Pill(_) | Click::Check = l { self.bottom = true }
            for k in &self.links { if k.click == l { self.damage.push(k.area.whole()) } }
        }
        if over != self.over_bar { if let Some(t) = self.thumb() { self.damage.push(rect(t.x, t.y + self.drawn as f32, t.w, t.h).whole()) } }
        self.over_bar = over;
        self.hovered = card;
        self.hot = link;
    }
    pub fn left(&mut self) { if self.grab.is_none() { self.hover(false, None, None); self.mouse = (-1.0, -1.0); self.touch(Card::Graph) } }
    pub fn hand(&self) -> bool { self.hot.is_some() }

    pub fn pressed(&mut self, x: f32, y: f32) -> bool {
        self.speed = 0.0;
        self.offset = self.scroll.round() as i32;
        self.down = self.link_at(x, y);
        if y >= self.h || !self.on_bar(x) { return false }
        let t = self.thumb().unwrap();
        self.grab = Some(if y >= t.y && y < t.bottom() { (y - t.y) as i32 } else { t.h as i32 / 2 });
        self.drag(y);
        true
    }
    pub fn released(&mut self, x: f32, y: f32) -> Then {
        if self.grab.take().is_some() { self.over_bar = !self.on_bar(x); self.moved(x, y); return Then::Nothing }
        let (was, now) = (self.down.take(), self.link_at(x, y));
        if let (true, Some(c)) = (was == now, now) { let t = self.go(c); return t }
        Then::Nothing
    }

    // ---- Drawing ----

    /// Draws what changed into the kept picture. `shift` moves what is already there, for scrolling. Gives the boxes that changed on screen.
    pub fn paint(&mut self, kit: &Kit, to: Picture, shift: impl Fn(i32, i32, i32), icon: impl Fn(i32, i32)) -> Vec<Rect> {
        let started = Instant::now();
        let mut screen = Vec::new();
        if self.w < 200.0 { self.all = false; self.damage.clear(); self.bottom = false; self.drawn = self.scroll.round() as i32; return screen }
        for _ in 0..3 {
            if self.all || !self.damage.is_empty() || self.scroll.round() as i32 != self.drawn {
                let full = self.all;
                self.paint_page(kit, to, &shift, &icon, &mut screen);
                if full { self.paint_ms = self.paint_ms * 0.8 + started.elapsed().as_secs_f32() * 200.0 }
            }
            #[cfg(feature = "demo")]
            { use std::sync::atomic::*; static T: AtomicU64 = AtomicU64::new(0); static N: AtomicU64 = AtomicU64::new(0);
              let t = T.fetch_add(started.elapsed().as_micros() as u64, Ordering::Relaxed); let n = N.fetch_add(1, Ordering::Relaxed);
              if n % 40 == 39 { crate::log("paints", &format!("{n} in {} ms at {} ms", t / 1000, self.now())) } }
            if self.offset <= self.max_offset() { break }
            // The page became shorter than where we were.
            self.offset = self.max_offset();
            if self.snap { self.scroll = self.offset as f32 } else { self.run(); break }
        }
        self.snap = false;
        if self.bottom { self.paint_bottom(kit, to, &mut screen) }
        screen
    }

    fn paint_page(&mut self, kit: &Kit, to: Picture, shift: &impl Fn(i32, i32, i32), icon: &impl Fn(i32, i32), screen: &mut Vec<Rect>) {
        let (s, at) = (self.s, self.scroll.round() as i32);
        let turn = self.glide(M::Page, 0.0, 0.0, 0.07, 0.01, None);
        let mut all = std::mem::take(&mut self.all) || turn > 0.0;
        let mut damage = std::mem::take(&mut self.damage);
        let moved = at - self.drawn;
        let view = rect(0.0, at as f32, self.w, self.h);
        if moved != 0 && !all {
            if moved.abs() as f32 > self.h * 0.7 { all = true } else {
                // The part that is still on screen is moved, and only the new strip and the scrollbar are drawn.
                shift(moved, self.w as i32, self.h as i32);
                let (n, bar) = (moved.abs() as f32, 5.0 + 6.0 * s + 2.0);
                damage.push(rect(0.0, if moved > 0 { view.bottom() - n - 1.0 } else { view.y }, self.w, n + 1.0));
                damage.push(rect(self.w - bar - 2.0, view.y, bar + 2.0, self.h));
                screen.push(rect(0.0, 0.0, self.w, self.h));
            }
        }
        self.drawn = at;
        if all { damage = vec![view] }
        damage.retain(|d| d.meets(&view));
        let logo = rect(20.0 * s, 14.0 * s, 32.0 * s, 32.0 * s).whole();
        if self.at_home() && damage.iter().any(|d| d.meets(&logo)) { damage.push(logo) }
        if damage.is_empty() { return }
        // Clipped to the page, in whole pixels, so parts drawn at different times line up.
        let clip: Vec<Rect> = damage.iter().filter_map(|d| {
            let (x, y) = (d.x.floor().max(0.0), (d.y - at as f32).floor().max(0.0));
            let r = rect(x, y, d.right().ceil().min(self.w) - x, (d.bottom() - at as f32).ceil().min(self.h) - y);
            if r.w > 0.0 && r.h > 0.0 { Some(r) } else { None }
        }).collect();
        if clip.is_empty() { return }
        let g = Gfx::new(to, kit, &clip);
        g.fill(BACK, rect(0.0, 0.0, self.w, self.h));
        self.links.clear();
        self.cards.clear();
        let p = Paint { g: &g, damage: &damage, all };
        // A newly opened page slides in from the side while it fades in.
        let side = (if self.at_home() { -30.0 } else { 30.0 }) * s * turn;
        g.place(side, -(at as f32));
        let slide = self.glide(M::Slide, 0.0, 0.0, 0.12, 0.02, None);
        match self.detail { None if self.on_specs => self.specs_page(&p), None => self.home(&p, slide), Some(key) => self.page(&p, slide, key) }
        g.place(0.0, 0.0);
        if self.at_home() && p.sees(logo) {
            g.flush();
            icon((20.0 * s + side) as i32, (14.0 * s) as i32 - at);
        }
        if turn > 0.0 { g.fill(alpha((255.0 * turn) as i32, BACK), rect(-1.0, -1.0, self.w + 2.0, self.h + 2.0)) }
        if let Some(t) = self.thumb() {
            let area = rect(t.x, t.y + at as f32, t.w, t.h).whole();
            let light = self.glide(M::Scrollbar, if self.over_bar || self.grab.is_some() { 1.0 } else { 0.0 }, 0.0, 0.08, 0.02, Some(area));
            g.round(blend(rgb(58, 66, 92), rgb(104, 114, 146), light), t, t.w);
        }
        screen.extend(clip);
    }

    fn paint_bottom(&mut self, kit: &Kit, to: Picture, screen: &mut Vec<Rect>) {
        self.bottom = false;
        let s = self.s;
        let area = rect(0.0, self.h, self.w, self.full_h - self.h);
        let g = Gfx::new(to, kit, &[area]);
        g.fill(BACK, area);
        let line = (36.0 * s).floor();
        let mut room = self.w - 32.0 * s;
        // Once an update is found, its big button takes over from this small one.
        if !self.pills[1].shown {
            let w = g.width(&self.check, Font::Normal) + 20.0 * s;
            let r = rect(self.w - 20.0 * s - w, self.full_h - line + 3.0 * s, w, 26.0 * s);
            self.check_box = r;
            let light = self.glide(M::Check, if self.checking { 0.0 } else if self.hot == Some(Click::Check) { 1.0 } else { 0.5 }, 0.5, 0.08, 0.02, None);
            g.round(blend(CARD, rgb(62, 74, 112), light), r, 13.0 * s);
            g.text(&self.check, Font::Normal, blend(SOFT, INK, light), r, Align::Middle);
            room = r.x - 24.0 * s;
        }
        g.text(&self.status, Font::Normal, rgb(139, 147, 170), rect(16.0 * s, self.full_h - line, room, line), Align::Left);
        for i in 0..2 {
            if !self.pills[i].shown { continue }
            let b = self.pill_box(i);
            let light = self.glide(M::Pill(i), if self.hot == Some(Click::Pill(i)) { 1.0 } else { 0.0 }, 0.0, 0.07, 0.02, None);
            let p = &self.pills[i];
            g.clip(b);
            let r = rect(20.0 * s, b.y + 6.0 * s, self.w - 40.0 * s, 42.0 * s);
            g.round(if p.on { blend(p.color, rgb(255, 255, 255), 0.35 * light) } else { EDGE }, r, 12.0);
            g.text(&p.text, Font::Button, if p.on { BACK } else { rgb(200, 206, 224) }, r, Align::Middle);
            g.unclip();
        }
        screen.push(area);
    }

    /// Draws an empty card. It lights up a little while the mouse is over it.
    fn tile(&mut self, p: &Paint, name: Card, r: Rect, radius: f32) {
        self.cards.push((r, name));
        let glow = self.glide(M::Hover(name), if self.hovered == Some(name) { 1.0 } else { 0.0 }, 0.0, 0.08, 0.02, Some(r.whole()));
        let color = blend(CARD, rgb(29, 34, 50), glow);
        
        p.g.round(color, r, radius);
        p.g.outline(blend(EDGE, rgb(78, 90, 128), glow), rect(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0), radius);
    }
    // Cards fade in and rise into place the first time they show. Later cards start a little later.
    fn arrive(&mut self, name: Card, order: usize) -> f32 { self.glide(M::Arrive(name), 1.0, -0.35 * order.min(8) as f32, 0.2, 0.005, None).max(0.0) }
    fn veil(p: &Paint, arrived: f32, r: Rect) { if arrived < 1.0 { p.g.fill(alpha((255.0 * (1.0 - arrived)) as i32, BACK), rect(r.x - 1.0, r.y - 1.0, r.w + 2.0, r.h + 2.0)) } }

    /// A small coloured label. Gives its width.
    fn badge(&self, p: &Paint, text: &str, color: Color, right: f32, y: f32) -> f32 {
        let s = self.s;
        let w = p.g.width(text, Font::Tiny) + 12.0 * s;
        let r = rect(right - w, y, w, 20.0 * s);
        p.g.round(alpha(38, color), r, 10.0 * s);
        p.g.text(text, Font::Tiny, color, r, Align::Middle);
        w
    }

    /// One line in a card: a name, a value and a bar.
    fn line(&self, p: &Paint, label: &str, bright: bool, text: &str, value: Option<f32>, color: Color, x: f32, y: f32, w: f32, room: f32) {
        let s = self.s;
        p.g.text(label, Font::Normal, if bright { INK } else { SOFT }, rect(x - 2.0 * s, y, w - room * s, 22.0 * s), Align::Left);
        p.g.text(text, Font::Normal, INK, rect(x + w - room * s, y, (room + 2.0) * s, 22.0 * s), Align::Right);
        let Some(value) = value else { return };
        let part = value.clamp(0.0, 100.0) / 100.0;
        p.g.round(TRACK, rect(x, y + 23.0 * s, w, 4.0 * s), 2.0 * s);
        if part > 0.01 { p.g.round(color, rect(x, y + 23.0 * s, w * part, 4.0 * s), 2.0 * s) }
    }

    fn sensor_line(&mut self, p: &Paint, i: usize, x: f32, y: f32, w: f32, clickable: bool) {
        let s = self.s;
        let (key, kind, value) = (self.data[i].key, self.data[i].kind, self.data[i].value);
        let area = rect(x - 8.0 * s, y - 2.0 * s, w + 16.0 * s, 31.0 * s);
        if clickable { self.links.push(Link { area, click: Click::Open(key, None) }) }
        self.rows.insert(key, area);
        if !p.sees(area) { return }
        let bar = if rank(kind) < 2 { Some(self.bar(key, value, area)) } else { None };
        let r = &self.data[i];
        self.line(p, &r.label(), self.hot == Some(Click::Open(key, None)), &r.text, bar, if kind == Kind::Load { BLUE } else { heat(bar.unwrap_or(0.0)) }, x, y, w, 90.0);
    }

    fn choice(&mut self, p: &Paint, text: &str, click: Click, on: bool, right: f32, y: f32) -> f32 {
        let s = self.s;
        let w = p.g.width(text, Font::Normal) + 20.0 * s;
        let r = rect(right - w, y, w, 28.0 * s);
        let id = match click { Click::Minutes(m) => m, Click::Specs => u32::MAX, Click::Copy => u32::MAX - 1, _ => 0 };
        let light = self.glide(M::Choice(id), if on { 1.0 } else if self.hot == Some(click) { if matches!(click, Click::Specs | Click::Copy) { 1.0 } else { 0.4 } } else if matches!(click, Click::Specs | Click::Copy) { 0.5 } else { 0.0 }, if on { 1.0 } else { 0.0 }, 0.08, 0.02, Some(r.whole()));
        p.g.round(blend(CARD, rgb(62, 74, 112), light), r, 14.0 * s);
        p.g.text(text, Font::Normal, blend(SOFT, INK, light), r, Align::Middle);
        self.links.push(Link { area: r, click });
        w
    }

    /// The last minute of a gauge, along the bottom of its card.
    fn trend(&self, p: &Paint, i: usize, slide: f32, color: Color, r: Rect) {
        let (points, s) = (&self.history[i], self.s);
        if points.len() < 2 { return }
        p.g.clip(rect(r.x, r.y - 2.0, r.w, r.h + 4.0));
        let line: Vec<Point> = points.iter().enumerate().map(|(k, v)| Point {
            x: r.right() - ((points.len() - 1 - k) as f32 - slide) * r.w / 59.0, y: r.bottom() - 3.0 * s - v.clamp(0.0, 100.0) / 100.0 * (r.h - 6.0 * s) }).collect();
        p.g.under(&line, r.bottom(), (r.y - 1.0, r.bottom() + 1.0), color, 70.0, 0.0);
        p.g.lines(alpha(190, color), 1.6 * s, &line);
        p.g.unclip();
    }

    fn home(&mut self, p: &Paint, slide: f32) {
        let (g, s) = (p.g, self.s);
        let (pad, gap) = (20.0 * s, 14.0 * s);
        let width = self.w - pad * 2.0;
        let live = !self.data.is_empty();
        g.text("PC Stats", Font::Title, INK, rect(pad + 40.0 * s, 8.0 * s, width - 40.0 * s, 44.0 * s), Align::Left);
        let badge = self.badge(p, if live { "LIVE" } else if width < 560.0 * s { "LOADING" } else { "LOOKING FOR YOUR HARDWARE" }, if live { TEAL } else { SOFT }, pad + width, 20.0 * s);
        let (dx, dy) = (pad + width - badge - 12.0 * s, 30.0 * s);
        let pulse = self.glide(M::Pulse, 0.0, 0.0, 0.14, 0.03, Some(rect(dx - 11.0 * s, dy - 11.0 * s, 22.0 * s, 22.0 * s).whole()));
        if live {
            // A dot that sends out a soft ring each time new readings arrive.
            g.dot(alpha((90.0 * pulse) as i32, TEAL), dx, dy, (4.0 + 7.0 * (1.0 - pulse)) * s);
            g.dot(TEAL, dx, dy, 3.5 * s);
        }

        self.choice(p, "PC specs", Click::Specs, false, if live { dx - 14.0 * s } else { dx }, 16.0 * s);

        let across = if width > 560.0 * s { 4 } else { 2 };
        let mut y = 62.0 * s;
        let (dw, dh) = ((width - gap * (across - 1) as f32) / across as f32, 200.0 * s);
        let shown = rect(0.0, self.drawn as f32, self.w, self.h);
        for i in 0..4 {
            let (x, mut top) = (pad + (i % across) as f32 * (dw + gap), y + (i / across) as f32 * (dh + gap));
            let r = self.dials[i];
            let arrived = self.arrive(Card::Dial(i), i);
            top += (1.0 - arrived) * 18.0 * s;
            let card = rect(x, top, dw, dh);
            let size = (dw - 30.0 * s).min(112.0 * s);
            let (cx, cy) = (x + (dw - size) / 2.0, top + 18.0 * s);
            // Only the gauge itself moves, so only that part is drawn again.
            let goal = r.map_or(0.0, |r| self.data[r].value);
            if let Some(m) = self.motions.get_mut(&M::Dial(i)) { if m.now == m.goal && (m.now - goal).abs() < 1.0 { m.now = goal; m.drawn = goal } }
            let value = self.glide(M::Dial(i), goal, 0.0, 0.15, 0.3, Some(rect(x + 2.0, cy - 9.0 * s, dw - 4.0, size + 18.0 * s).whole()));
            let color = match i { 0 | 1 => heat(value), 2 => BLUE, _ => VIOLET };
            let small = rect(x + 14.0 * s, top + dh - 46.0 * s, dw - 28.0 * s, 36.0 * s);
            self.trends[i] = small;
            if !shown.meets(&card) { continue }
            if let Some(r) = r { self.links.push(Link { area: card, click: Click::Open(self.data[r].key, Some(i)) }) }
            if !p.sees(card) { self.cards.push((card, Card::Dial(i))); continue }
            self.tile(p, Card::Dial(i), card, 16.0 * s);
            let dial = rect(cx, cy, size, size);
            if p.sees(dial.whole()) {
                g.arc(TRACK, TRACK, 9.0 * s, dial, 0.0, 270.0);
                if r.is_some() && value > 0.5 {
                    let sweep = 270.0 * value.min(100.0) / 100.0;
                    g.arc(alpha(28, color), alpha(28, color), 17.0 * s, dial, 0.0, sweep);
                    g.arc(color, lighter(color), 9.0 * s, dial, 10.0 * s, sweep);
                }
                let text = if r.is_none() { "--".into() } else { format(if i < 2 { Kind::Temperature } else { Kind::Load }, value) };
                g.text(&text, Font::Big, if r.is_none() { SOFT } else { INK }, rect(x, cy, dw, size), Align::Middle);
            }
            let name = rect(x + 2.0, top + 130.0 * s, dw - 4.0, 18.0 * s);
            if p.sees(name) { g.text(DIALS[i], Font::Normal, SOFT, rect(x, top + 126.0 * s, dw, 24.0 * s), Align::Middle) }
            if p.sees(rect(small.x, small.y - 2.0, small.w, small.h + 4.0)) { self.trend(p, i, slide, color, small) }
            if let Some(r) = r {
                let hot = self.hot == Some(Click::Open(self.data[r].key, Some(i)));
                let c = self.glide(M::Chevron(i), if hot { 1.0 } else { 0.0 }, 0.0, 0.08, 0.02, Some(rect(x + dw - 26.0 * s, top + 11.0 * s, 20.0 * s, 18.0 * s).whole()));
                let (px, py) = (x + dw - 18.0 * s + 2.0 * s * c, top + 20.0 * s);
                g.lines(blend(rgb(70, 79, 108), INK, c), 1.8 * s, &[Point { x: px - 4.0 * s, y: py - 5.0 * s }, Point { x: px + s, y: py }, Point { x: px - 4.0 * s, y: py + 5.0 * s }]);
            }
            Self::veil(p, arrived, card);
        }
        y += (dh + gap) * (4 / across) as f32;

        let columns = if width > 620.0 * s { 2 } else { 1 };
        let (cw, row) = ((width - gap * (columns - 1) as f32) / columns as f32, 32.0 * s);
        let mut bottoms = [y; 2];
        for k in 0..self.groups.len() {
            let (id, count) = (self.groups[k].id, self.groups[k].items.len());
            let (expanded, more) = (self.open.contains(&id), count > 6);
            let col = if columns == 2 && bottoms[1] < bottoms[0] { 1 } else { 0 };
            let foot = if more { 34.0 * s } else { 8.0 * s };
            let goal = 54.0 * s + (if expanded { count } else { count.min(6) }) as f32 * row + foot;
            // Cards glide to their new place and size when one is opened or closed.
            let x = self.place(M::X(id), pad + col as f32 * (cw + gap));
            let mut top = self.place(M::Y(id), bottoms[col]);
            let h = self.place(M::H(id), goal);
            bottoms[col] += goal + gap;
            let arrived = self.arrive(Card::Group(id), k + 4);
            top += (1.0 - arrived) * 18.0 * s;
            let card = rect(x, top, cw, h);
            if !shown.meets(&card) { for i in &self.groups[k].items { self.rows.remove(&self.data[*i].key); } continue }
            let drawn = p.sees(card.whole());
            if drawn { self.tile(p, Card::Group(id), card, 16.0 * s) } else { self.cards.push((card, Card::Group(id))) }
            let (inner, iw) = (x + 18.0 * s, cw - 36.0 * s);
            if p.sees(rect(x, top, cw, 48.0 * s)) {
                let (kind, tint) = tag(self.groups[k].ty);
                let tag = self.badge(p, kind, tint, inner + iw, top + 16.0 * s);
                g.text(&self.groups[k].name, Font::Bold, INK, rect(inner - 2.0 * s, top + 12.0 * s, iw - tag - 6.0 * s, 28.0 * s), Align::Left);
            }
            if drawn { g.clip(rect(x, top, cw, h - foot - 6.0 * s)) }
            let mut ry = top + 48.0 * s;
            for n in 0..count {
                let i = self.groups[k].items[n];
                if ry >= top + h - foot - 7.0 * s { self.rows.remove(&self.data[i].key); continue }
                if ry < shown.bottom() && ry + row > shown.y { self.sensor_line(p, i, inner, ry, iw, ry + 28.0 * s < top + h - foot) } else { self.rows.remove(&self.data[i].key); }
                ry += row;
            }
            if drawn { g.unclip() }
            if more {
                let area = rect(inner - 2.0 * s, top + h - foot, iw, 24.0 * s);
                if p.sees(area) { g.text(&if expanded { "Show less".to_string() } else { format!("Show {} more", count - 6) }, Font::Normal, BLUE, area, Align::Left) }
                self.links.push(Link { area, click: Click::More(id) });
            }
            if drawn { Self::veil(p, arrived, card) }
        }
        self.content = (bottoms[0].max(if columns == 2 { bottoms[1] } else { 0.0 }) + pad - gap) as i32;
    }

    /// Everything that is in this PC, one card for each kind of part.
    fn specs_page(&mut self, p: &Paint) {
        let (g, s) = (p.g, self.s);
        let (pad, gap) = (20.0 * s, 14.0 * s);
        let width = self.w - pad * 2.0;
        let back = "\u{2039}  Back";
        let w = self.choice(p, back, Click::Back, false, pad + g.width(back, Font::Normal) + 20.0 * s, 16.0 * s);
        g.text("PC specs", Font::Title, INK, rect(pad + w + 12.0 * s, 8.0 * s, width - w - 12.0 * s, 44.0 * s), Align::Left);
        let y = 62.0 * s;
        let Some(list) = self.specs.take() else {
            g.text("Looking at your PC...", Font::Normal, SOFT, rect(pad, y, width, 60.0 * s), Align::Middle);
            self.content = (y + 60.0 * s) as i32;
            return
        };
        self.choice(p, match self.copied { None => "Copy", Some(true) => "Copied", Some(false) => "Couldn't copy" }, Click::Copy, false, pad + width, 16.0 * s);
        let columns = if width > 620.0 * s { 2 } else { 1 };
        let (cw, row) = ((width - gap * (columns - 1) as f32) / columns as f32, 28.0 * s);
        let mut bottoms = [y; 2];
        for (k, part) in list.iter().enumerate() {
            let col = if columns == 2 && bottoms[1] < bottoms[0] { 1 } else { 0 };
            let card = rect(pad + col as f32 * (cw + gap), bottoms[col], cw, 58.0 * s + part.rows.len() as f32 * row);
            bottoms[col] += card.h + gap;
            if !p.sees(card.whole()) { self.cards.push((card, Card::Spec(k))); continue }
            self.tile(p, Card::Spec(k), card, 16.0 * s);
            let (x, iw) = (card.x + 18.0 * s, cw - 36.0 * s);
            let (name, tint) = part_tag(part.part);
            let tag = self.badge(p, name, tint, x + iw, card.y + 16.0 * s);
            g.text(&part.title, Font::Bold, INK, rect(x - 2.0 * s, card.y + 12.0 * s, iw - tag - 6.0 * s, 28.0 * s), Align::Left);
            for (i, (name, value)) in part.rows.iter().enumerate() {
                let ry = card.y + 48.0 * s + i as f32 * row;
                // The value gets the room it needs, and a long name is cut short.
                let room = if value.is_empty() { 0.0 } else { (g.width(value, Font::Normal) + 8.0 * s).min(iw * 0.7) };
                g.text(name, Font::Normal, SOFT, rect(x - 2.0 * s, ry, iw - room, 22.0 * s), Align::Left);
                if room > 0.0 { g.text(value, Font::Normal, INK, rect(x + iw - room, ry, room + 2.0 * s, 22.0 * s), Align::Right) }
            }
        }
        self.specs = Some(list);
        self.content = (bottoms[0].max(bottoms[1]) + pad - gap) as i32;
    }

    fn page(&mut self, p: &Paint, slide: f32, key: u32) {
        let (g, s) = (p.g, self.s);
        let (pad, gap) = (20.0 * s, 14.0 * s);
        let width = self.w - pad * 2.0;
        let r = self.data.iter().position(|d| d.key == key);
        let points = self.past.remove(&key).unwrap_or_default();
        let kind = r.map_or(Kind::Load, |r| self.data[r].kind);
        let ty = r.map(|r| self.groups[self.data[r].group].ty);
        let color = match (kind, r) { (Kind::Temperature, Some(r)) => heat(self.data[r].value), _ if ty == Some(HwType::Memory) => VIOLET, (Kind::Load, _) => BLUE, _ => TEAL };

        let back = "\u{2039}  Back";
        let w = self.choice(p, back, Click::Back, false, pad + g.width(back, Font::Normal) + 20.0 * s, 16.0 * s);
        let (left, mut right) = (pad + w + 12.0 * s, pad + width);
        for m in [15, 5, 1] { right -= self.choice(p, &format!("{m} min"), Click::Minutes(m), self.minutes == m, right, 16.0 * s) + 6.0 * s }
        g.text(&self.detail_title, Font::Title, INK, rect(left, 8.0 * s, right - left, 44.0 * s), Align::Left);

        // The big graph.
        let (mut y, h) = (62.0 * s, 300.0 * s);
        let graph = rect(pad, y, width, h);
        let span = self.glide(M::Span, self.minutes as f32 * 60.0, self.minutes as f32 * 60.0, 0.12, 0.3, Some(graph.whole()));
        if let Some(m) = self.motions.get_mut(&M::Slide) { m.area = Some(graph.whole()) }
        let last = points.back().map_or(self.now(), |x| x.0) as f64;
        let mut end = last;
        if points.len() > 1 { end -= slide as f64 * (last - points[points.len() - 2].0 as f64).min(2000.0) }
        let ago = |t: u32| ((end - t as f64) / 1000.0) as f32;
        let (mut n, mut sum, mut low, mut high) = (0, 0.0, f32::MAX, f32::MIN);
        for (t, v) in &points { if ago(*t) <= self.minutes as f32 * 60.0 { n += 1; sum += *v as f64; low = low.min(*v); high = high.max(*v) } }
        if n == 0 { low = 0.0; high = 0.0 }
        let goal = if rank(kind) < 2 && high <= 100.0 { 100.0 } else { nice(high) };
        let ceiling = self.glide(M::Ceiling(key), goal, goal, 0.15, 0.01, Some(graph.whole()));
        if p.sees(graph) {
            self.tile(p, Card::Graph, graph, 16.0 * s);
            if let Some(r) = r { g.text(&self.groups[self.data[r].group].name, Font::Normal, SOFT, rect(pad + 18.0 * s, y + 12.0 * s, width - 36.0 * s, 22.0 * s), Align::Left) }
            let plot = rect(pad + 74.0 * s, y + 46.0 * s, width - 94.0 * s, h - 82.0 * s);
            for i in 0..=4 {
                let gy = plot.bottom() - plot.h * i as f32 / 4.0;
                g.fill(rgb(34, 40, 58), rect(plot.x, gy, plot.w, 1.0));
                g.text(&format(kind, ceiling * i as f32 / 4.0), Font::Normal, SOFT, rect(pad, gy - 11.0 * s, 68.0 * s, 22.0 * s), Align::Right);
            }
            g.text(&if self.minutes == 1 { "1 minute ago".to_string() } else { format!("{} minutes ago", self.minutes) }, Font::Normal, SOFT, rect(plot.x - 4.0 * s, plot.bottom() + 6.0 * s, 160.0 * s, 22.0 * s), Align::Left);
            g.text("Now", Font::Normal, SOFT, rect(plot.right() - 96.0 * s, plot.bottom() + 6.0 * s, 100.0 * s, 22.0 * s), Align::Right);
            let seen: Vec<(u32, f32, Point)> = points.iter().filter(|x| ago(x.0) <= span + 10.0)
                .map(|x| (x.0, x.1, Point { x: plot.right() - ago(x.0) / span * plot.w, y: plot.bottom() - (x.1 / ceiling).clamp(0.0, 1.02) * plot.h })).collect();
            if seen.len() > 1 {
                let line: Vec<Point> = seen.iter().map(|x| x.2).collect();
                g.clip(rect(plot.x, plot.y - 4.0 * s, plot.w + 2.0 * s, plot.h + 4.0 * s));
                g.under(&line, plot.bottom(), (plot.y - 5.0 * s, plot.bottom() + 5.0 * s), color, 90.0, 4.0);
                g.lines(color, 2.0 * s, &line);
                g.unclip();
                // Shows the exact value under the mouse.
                let (mx, my) = (self.mouse.0, self.mouse.1 + self.drawn as f32);
                if self.mouse.1 >= 0.0 && plot.has(mx, my) {
                    let near = seen.iter().min_by(|a, b| (a.2.x - mx).abs().total_cmp(&(b.2.x - mx).abs())).unwrap();
                    let dot = near.2;
                    if dot.x >= plot.x - 1.0 {
                        for d in 0..(plot.h / 4.0) as i32 { g.fill(alpha(120, SOFT), rect(dot.x, plot.y + d as f32 * 4.0, 1.0, 3.0)) }
                        g.dot(INK, dot.x, dot.y, 4.0 * s);
                        let ago = ((last - near.0 as f64) / 1000.0).round() as i32;
                        let when = if ago < 1 { "now".into() } else if ago < 60 { format!("{ago} s ago") } else { format!("{} min {} s ago", ago / 60, ago % 60) };
                        let note = format!("{}   {when}", format(kind, near.1));
                        let nw = g.width(&note, Font::Normal) + 20.0 * s;
                        let ny = if dot.y - 40.0 * s < plot.y { dot.y + 14.0 * s } else { dot.y - 40.0 * s };
                        let b = rect((dot.x - nw / 2.0).min(plot.right() - nw).max(plot.x), ny, nw, 28.0 * s);
                        g.round(rgb(52, 60, 86), b, 8.0 * s);
                        g.text(&note, Font::Normal, INK, b, Align::Middle);
                    }
                }
            } else { g.text("Collecting readings...", Font::Normal, SOFT, plot, Align::Middle) }
        } else { self.cards.push((graph, Card::Graph)) }
        if !points.is_empty() { self.past.insert(key, points); }
        y += h + gap;

        // Now, lowest, average and highest in the time shown.
        let value = |v: f32| if n == 0 { "--".to_string() } else { format(kind, v) };
        let facts = [("Now", r.map_or("--".into(), |r| self.data[r].text.clone())), ("Lowest", value(low)), ("Average", value((sum / n.max(1) as f64) as f32)), ("Highest", value(high))];
        let across = if width > 560.0 * s { 4 } else { 2 };
        let (fw, fh) = ((width - gap * (across - 1) as f32) / across as f32, 76.0 * s);
        for (i, (name, text)) in facts.iter().enumerate() {
            let c = rect(pad + (i % across) as f32 * (fw + gap), y + (i / across) as f32 * (fh + gap), fw, fh);
            if !p.sees(c) { self.cards.push((c, Card::Fact(i))); continue }
            self.tile(p, Card::Fact(i), c, 16.0 * s);
            g.text(name, Font::Normal, SOFT, rect(c.x + 16.0 * s, c.y + 10.0 * s, fw - 32.0 * s, 22.0 * s), Align::Left);
            g.text(text, Font::Big, if i == 0 { color } else { INK }, rect(c.x + 14.0 * s, c.y + 32.0 * s, fw - 24.0 * s, 34.0 * s), Align::Left);
        }
        y += (fh + gap) * (4 / across) as f32;

        let others: Vec<usize> = r.map_or(vec![], |r| self.groups[self.data[r].group].items.iter().copied().filter(|i| *i != r).collect());
        let two = self.app_kind.is_some() && !others.is_empty() && width > 620.0 * s;
        let (cw, row) = (if two { (width - gap) / 2.0 } else { width }, 32.0 * s);
        let (mut left_end, mut right_end) = (y, y);
        if let Some(kind) = self.app_kind {
            let count = self.apps.as_ref().map_or(1, |a| a.len().max(1));
            let ah = self.place(M::Apps, 62.0 * s + count as f32 * row);
            let card = rect(pad, y, cw, ah);
            if p.sees(card) {
                self.tile(p, Card::Apps, card, 16.0 * s);
                let (inner, iw) = (pad + 18.0 * s, cw - 36.0 * s);
                g.text(match kind { Use::Cpu => "Apps using the most processor", Use::Gpu => "Apps using the most graphics", Use::Memory => "Apps using the most memory" }, Font::Bold, INK, rect(inner - 2.0 * s, y + 12.0 * s, iw, 28.0 * s), Align::Left);
                g.clip(rect(pad, y, cw, ah - 4.0 * s));
                let list = self.apps.take();
                match &list {
                    Some(l) if !l.is_empty() => for (i, a) in l.iter().enumerate() {
                        // Bars are relative to the top app. Rows glide when the order changes.
                        let id = hash(&a.name) ^ kind as u64;
                        let bar = self.glide(M::App(id), 100.0 * a.value / l[0].value.max(0.01), 0.0, 0.18, 0.2, Some(card.whole()));
                        let place = 48.0 * s + i as f32 * row;
                        let ay = y + self.glide(M::Spot(id), place, place, 0.12, 0.5, Some(card.whole()));
                        self.line(p, &a.name, false, &a.text, Some(bar), match kind { Use::Memory => VIOLET, Use::Gpu => TEAL, Use::Cpu => BLUE }, inner, ay, iw, 80.0);
                    },
                    _ => g.text(self.app_problem.unwrap_or(if list.is_none() { "Measuring..." } else { "Nothing is using much right now." }), Font::Normal, SOFT, rect(inner - 2.0 * s, y + 48.0 * s, iw, 22.0 * s), Align::Left),
                }
                self.apps = list;
                g.unclip();
            } else { self.cards.push((card, Card::Apps)) }
            left_end = y + ah + gap;
        }
        if !others.is_empty() {
            let (x, top, oh) = (if two { pad + cw + gap } else { pad }, if two { y } else { left_end }, 62.0 * s + others.len() as f32 * row);
            let (inner, iw, card) = (x + 18.0 * s, cw - 36.0 * s, rect(x, top, cw, oh));
            if p.sees(card) { self.tile(p, Card::Others, card, 16.0 * s) } else { self.cards.push((card, Card::Others)) }
            if p.sees(rect(x, top, cw, 48.0 * s)) { g.text(&format!("More from {}", self.groups[self.data[r.unwrap()].group].name), Font::Bold, INK, rect(inner - 2.0 * s, top + 12.0 * s, iw, 28.0 * s), Align::Left) }
            for (k, i) in others.iter().enumerate() {
                let ry = top + 48.0 * s + k as f32 * row;
                if ry < (self.drawn as f32 + self.h) && ry + row > self.drawn as f32 { self.sensor_line(p, *i, inner, ry, iw, true) } else { self.rows.remove(&self.data[*i].key); }
            }
            right_end = top + oh + gap;
        }
        self.content = (left_end.max(right_end) + pad - gap) as i32;
    }
}
