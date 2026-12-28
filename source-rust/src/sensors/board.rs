//! Finds the motherboard's sensor chips and names their sensors for the board. MPL 2.0, see mod.rs.
use super::chips::{self, Chip, Port};
use super::pawnio;
use super::*;

/// Board names, sensor names and more, made from LibreHardwareMonitor's own tables. One letter starts each kind of line:
/// M and B name makers and boards, N chips, K lists of sensors, C which list a chip uses on a board, E boards with an
/// embedded controller and P extra Ryzen readings.
const TABLES: &str = include_str!("../data/boards.txt");

fn rows(kind: char) -> impl Iterator<Item = &'static str> { TABLES.lines().filter_map(move |l| l.strip_prefix(kind)?.strip_prefix(' ')) }

pub struct Board { pub maker: &'static str, pub model: &'static str, product: String }

fn known(kind: char, name: &str) -> &'static str {
    let low = name.to_ascii_lowercase();
    rows(kind).find_map(|r| {
        let mut p = r.splitn(3, ' ');
        let (how, id, text) = (p.next()?, p.next()?, p.next()?.to_ascii_lowercase());
        let hit = match how { "=" => low == text, "^" => low.starts_with(&text), _ => low.contains(&text) };
        if hit { Some(id) } else { None }
    }).unwrap_or("Unknown")
}

impl Board {
    /// Asks the BIOS who made the motherboard and what it is called.
    pub fn find() -> Board {
        use windows_sys::Win32::System::SystemInformation::GetSystemFirmwareTable;
        let rsmb = 0x5253_4D42;
        let mut data = vec![0u8; unsafe { GetSystemFirmwareTable(rsmb, 0, std::ptr::null_mut(), 0) } as usize];
        if !data.is_empty() { unsafe { GetSystemFirmwareTable(rsmb, 0, data.as_mut_ptr() as _, data.len() as u32); } }
        let (maker, product) = Board::parse(data.get(8..).unwrap_or(&[])).unwrap_or_default();
        Board { maker: known('M', &maker), model: known('B', &product), product }
    }

    fn parse(mut d: &[u8]) -> Option<(String, String)> {
        while d.len() >= 4 {
            let (kind, length) = (d[0], d[1] as usize);
            if length < 4 || length > d.len() { return None }
            let mut end = length;
            while end + 1 < d.len() && (d[end] != 0 || d[end + 1] != 0) { end += 1 }
            if kind == 2 && length > 5 {
                let texts: Vec<&[u8]> = d[length..end.min(d.len())].split(|c| *c == 0).collect();
                let text = |i: u8| if i == 0 { String::new() } else { texts.get(i as usize - 1).map(|t| super::from_ascii(t).trim().to_string()).unwrap_or_default() };
                return Some((text(d[4]), text(d[5])));
            }
            if kind == 127 { return None }
            d = d.get(end + 2..)?;
        }
        None
    }
}

pub fn embedded(model: &str) -> Option<&'static str> { rows('E').find_map(|r| r.strip_prefix(model)?.strip_prefix(' ')) }

pub fn pm_table(version: u32) -> Option<Vec<(usize, Kind, f32, &'static str)>> {
    let list = rows('P').find_map(|r| r.strip_prefix(&version.to_string())?.strip_prefix(' '))?;
    Some(list.split('|').filter_map(|s| {
        let mut p = s.splitn(4, ',');
        let index = p.next()?.parse().ok()?;
        let kind = match p.next()? { "Temperature" => Kind::Temperature, "Load" => Kind::Load, "Clock" => Kind::Clock, "Power" => Kind::Power, _ => return None };
        Some((index, kind, p.next()?.parse().ok()?, p.next()?))
    }).collect())
}

pub fn pm_table_size(code: i64, version: u32) -> Option<u32> {
    match (code, version) { (3, 2361603) => Some(1304), (11, 3672069) => Some(1488), (2 | 6 | 7, _) => Some(1708), (16 | 17, 5505028) => Some(2376), _ => None }
}

/// The names of a chip's temperatures and fans on this board, and whether ASRock's shared fan input is used.
fn names(chip: &str, board: &Board, index: usize) -> (Vec<(usize, &'static str)>, Vec<(usize, &'static str)>, bool) {
    let index = index.to_string();
    let find = |maker: &str, model: &str, any: bool| rows('C').find_map(|r| {
        let mut p = r.split(' ');
        let hit = p.next()? == chip && p.next()? == maker && p.next()? == model && { let i = p.next()?; any || i == "-" || i == index };
        if hit { p.next() } else { None }
    });
    let id = find(board.maker, board.model, false).or_else(|| find(board.maker, "*", false)).or_else(|| find("*", "*", false)).or_else(|| find("*", "*", true));
    let list = id.and_then(|id| rows('K').find_map(|r| r.strip_prefix(id)?.strip_prefix(' '))).unwrap_or("");
    let pick = |kind: char| list.split('|').filter_map(|s| { let (i, name) = s.strip_prefix(kind)?.split_once('=')?; Some((i.parse().ok()?, name)) }).collect();
    (pick('T'), pick('F'), list.split('|').any(|s| s == "A"))
}

struct SuperIo {
    hw: Hw, chip: Box<dyn Chip>, temps: Vec<(usize, usize)>, fans: Vec<(usize, usize)>, wanted: Vec<bool>,
    t: Vec<Option<f32>>, f: Vec<Option<f32>>, shared: Option<usize>, probes: bool,
}

impl SuperIo {
    fn new(name: &'static str, chip: Box<dyn Chip>, board: &Board, index: usize) -> SuperIo {
        let title = rows('N').find_map(|r| r.strip_prefix(name)?.strip_prefix(' ')?.split_once(' ').map(|p| p.1)).unwrap_or(name);
        let mut hw = Hw::new(title, HwType::SuperIO);
        let (t, f, shared) = names(name, board, index);
        let (nt, nf) = chip.size();
        let temps: Vec<_> = t.into_iter().filter(|p| p.0 < nt).map(|(i, n)| (i, hw.make(n, Kind::Temperature))).collect();
        let fans: Vec<_> = f.into_iter().filter(|p| p.0 < nf).map(|(i, n)| (i, hw.make(n, Kind::Fan))).collect();
        let mut wanted = vec![false; nf];
        for (i, _) in &fans { wanted[*i] = true }
        SuperIo { hw, chip, temps, fans, wanted, t: vec![None; nt], f: vec![None; nf], shared: if shared { Some(0) } else { None }, probes: board.model == "X570_MS7C35" }
    }
}

impl Device for SuperIo {
    fn hw(&self) -> &Hw { &self.hw }
    fn update(&mut self) {
        self.chip.read(&mut self.t, &mut self.f, &self.wanted);
        for &(i, id) in &self.temps {
            if let Some(v) = self.t[i] { self.hw.put(id, v) }
            else if self.probes {
                // Two plug-in probes on this board show up as voltages.
                let v = match i { 24 => self.chip.volts(6), 25 => self.chip.volts(11), _ => None }.unwrap_or(0.0);
                let ohms = 10000.0 * v as f64 / 1.048;
                self.hw.put(id, (1024145.25 / (298.15 * (ohms / 10000.0).ln() + 3435.0) - 273.15) as f32);
            }
        }
        // Some old ASRock boards read three fans through one input, a different one each time.
        const TURNS: [u8; 3] = [5, 3, 6];
        let now = if self.shared.is_some() { self.chip.gpio(7) } else { None };
        for &(i, id) in &self.fans {
            let v = if self.shared.is_some() && i >= 2 {
                if now.is_some_and(|g| g >> 3 & 7 == TURNS[i - 2]) { self.f[2] } else { None }
            } else { self.f[i] };
            if let Some(v) = v { self.hw.put(id, v) }
        }
        if let (Some(turn), Some(g)) = (&mut self.shared, now) {
            self.chip.set_gpio(7, g & 0xC7 | TURNS[*turn] << 3);
            *turn = (*turn + 1) % 3;
        }
    }
}

pub fn find(out: &mut Vec<Box<dyn Device>>) {
    let board = Board::find();
    let mut found: Vec<(&'static str, Box<dyn Chip>)> = vec![];
    if let Some(_held) = pawnio::isa().wait(100) {
        for register in [46, 78] {
            let port = Port::open(register);
            if !port.ready() { break }
            match winbond(port, &board).or_else(ite) { Ok(c) => found.push(c), Err(port) => { port.write(port.register, 85); port.write(port.register, 170) } }
        }
    }
    // Chips of the same kind are listed together.
    let mut order: Vec<&str> = vec![];
    for (n, _) in &found { if !order.contains(n) { order.push(n) } }
    found.sort_by_key(|(n, _)| order.iter().position(|o| o == n));
    let mut last = ("", 0);
    for (name, chip) in found {
        last = if last.0 == name { (name, last.1 + 1) } else { (name, 0) };
        out.push(Box::new(SuperIo::new(name, chip, &board, last.1)));
    }
    if let Some(list) = embedded(board.model) { out.push(Box::new(ec::Embedded::new(list))) }
}

type Found = Result<(&'static str, Box<dyn Chip>), Port>;

fn winbond(port: Port, board: &Board) -> Found {
    port.enter();
    let (id, rev) = (port.byte(32), port.byte(33));
    let nova = board.model == "X870E_NOVA_WIFI";
    let top = rev & 0xF0;
    let name = match (id, rev) {
        (5, 7) => "F71858", (5, 65) => "F71882", (6, 1) => "F71862", (7, 35) => "F71889F", (8, 20) => "F71869", (9, 1) => "F71808E", (9, 9) => "F71889ED",
        (16, 5) => "F71889AD", (16, 7) | (17, 24) => "F71811", (17, 6) => "F71878AD",
        (82, 23 | 58 | 65) => "W83627HF", (130, _) if top == 128 => "W83627THF", (133, 65) => "W83687THF", (136, _) if top == 80 || top == 96 => "W83627EHF",
        (160, _) if top == 32 => "W83627DHG", (165, _) if top == 16 => "W83667HG", (176, _) if top == 112 => "W83627DHGP", (179, _) if top == 80 => "W83667HGB",
        (180, _) if top == 112 => "NCT6771F", (195, _) if top == 48 => "NCT6776F", (196, _) if top == 80 => "NCT610XD", (197, _) if top == 96 => "NCT6779D",
        (199, 50) => "NCT6683D", (200, 3) => "NCT6791D", (201, 17) => "NCT6792D", (201, 19) => "NCT6792DA", (209, 33) => "NCT6793D", (211, 82) => "NCT6795D",
        (212, 35) => "NCT6796D", (212, 42) => if nova { "NCT5585D" } else { "NCT6796DR" }, (212, 81) => "NCT6797D", (212, 43) => "NCT6798D", (212, 64 | 65) => "NCT6686D",
        (213, 146) => if board.maker == "MSI" && ["B840", "B850", "X870", "Z890"].iter().any(|p| has(&board.product, p)) { "NCT6687DR" } else { "NCT6687D" },
        (216, 2) => if nova { "NCT6796DS" } else { "NCT6799D" }, (216, 6) => "NCT6701D",
        _ => {
            if id != 0 && id != 255 { port.exit() }
            return Err(port);
        }
    };
    port.find_bars();
    port.select(match name { "F71858" => 2, n if n.starts_with('F') => 4, _ => 11 });
    let mut address = port.word(96);
    pawnio::sleep(1);
    let (again, vendor) = (port.word(96), port.word(35));
    let locks = matches!(name, "NCT6791D" | "NCT6792D" | "NCT6792DA" | "NCT6793D" | "NCT6795D" | "NCT6796D" | "NCT6796DR" | "NCT6798D" | "NCT6797D" | "NCT6799D" | "NCT6701D" | "NCT6796DS");
    if address == again && locks { port.unlock() }
    port.exit();
    if address != again { return Err(port) }
    if address & 7 == 5 { address &= 0xFFF8 }
    if address < 256 || address & 0xF007 != 0 || (name.starts_with('F') && vendor != 6452) { return Err(port) }
    Ok((name, chips::build(name, port, address, 0, rev)))
}

fn ite(port: Port) -> Found {
    let mut id = if port.register == 78 { port.word(32) } else { 0xFFFF };
    if id == 0xFFFF {
        port.ite_enter();
        id = port.word(32);
    }
    let name = rows('N').find_map(|r| {
        let mut p = r.split(' ');
        let name = p.next()?;
        if name.starts_with("IT") && p.next()?.parse() == Ok(id) { Some(name) } else { None }
    });
    let Some(name) = name else {
        if id != 0 && id != 0xFFFF { port.ite_exit() }
        return Err(port);
    };
    port.find_bars();
    port.select(4);
    let twice = |r: u8| { let a = port.word(r); pawnio::sleep(1); (a, a == port.word(r)) };
    let (address, same) = twice(96);
    let version = port.byte(34) & 0xF;
    let old = name == "IT8705F";
    port.select(if old { 5 } else { 7 });
    let (gpio, gpio_same) = twice(if old { 96 } else { 98 });
    port.ite_exit();
    let bad = |a: u16| a < 256 || a & 0xF007 != 0;
    if !same || !gpio_same || bad(address) || bad(gpio) { return Err(port) }
    Ok((name, chips::build(name, port, address, gpio, version)))
}
