//! Attack Alert, the part without a browser: reads the game server's replies and finds marches that are on their way to
//! one of your places, and finds the "Show" buttons in a picture of the game's queue. (attack.rs does the rest.)
//!
//! Learned from recording 9 (28 Dec 2026, an attack on a Spring of Life during Verdant Rebirth). The game asks its
//! server every 2 seconds what changed. Replies are MessagePack, except that numbers are stored lowest byte first.
//! Everything on the map is a list of 44 values:
//!   0 its id · 1 what it's on (an army's tree) · 2 whose it is · 3 what it is (1 army, 2 city, 801 Spring of Life…)
//!   4 their clan · 16 an army's state (5 marching, 3 there) · 17 from [K, X, Y] · 18 to [K, X, Y] · 21 left · 22 lands
//! Each change comes after a line [square, number, server time, kind]; kind 100003 is "gone", followed by [[id]].

use std::collections::{HashMap, HashSet};

const ARMY: i64 = 1;
const CITY: i64 = 2;
const MARCHING: i64 = 5;
const THERE: i64 = 3;
const GONE: i64 = 100003;

// ---------- the game's MessagePack ----------

enum V {
    Int(i64),
    List(Vec<V>),
    Other,
}

impl V {
    fn int(&self) -> Option<i64> {
        if let V::Int(n) = self { Some(*n) } else { None }
    }
    fn list(&self) -> &[V] {
        if let V::List(l) = self { l } else { &[] }
    }
    /// Ids come as [4526895530091].
    fn id(&self) -> Option<i64> {
        match self.list() {
            [V::Int(n)] => Some(*n),
            _ => None,
        }
    }
    fn place(&self) -> Option<Place> {
        match self.list() {
            [V::Int(k), V::Int(x), V::Int(y)] => Some(Place { k: *k, x: *x, y: *y }),
            _ => None,
        }
    }
}

/// Reads one value at `i`. None when it isn't one, or is cut off.
fn read(b: &[u8], i: &mut usize, depth: u8) -> Option<V> {
    fn take<'a>(b: &'a [u8], i: &mut usize, n: usize) -> Option<&'a [u8]> {
        let s = b.get(*i..i.checked_add(n)?)?;
        *i += n;
        Some(s)
    }
    fn num(b: &[u8], i: &mut usize, n: usize) -> Option<u64> {
        Some(take(b, i, n)?.iter().rev().fold(0, |a, x| a << 8 | *x as u64))
    }
    if depth > 24 {
        return None;
    }
    let c = *b.get(*i)?;
    *i += 1;
    let (items, map) = match c {
        0x00..=0x7f => return Some(V::Int(c as i64)),
        0xe0..=0xff => return Some(V::Int(c as i8 as i64)),
        0xcc => return Some(V::Int(num(b, i, 1)? as i64)),
        0xcd => return Some(V::Int(num(b, i, 2)? as i64)),
        0xce => return Some(V::Int(num(b, i, 4)? as i64)),
        0xcf | 0xd3 => return Some(V::Int(num(b, i, 8)? as i64)),
        0xd0 => return Some(V::Int(num(b, i, 1)? as u8 as i8 as i64)),
        0xd1 => return Some(V::Int(num(b, i, 2)? as u16 as i16 as i64)),
        0xd2 => return Some(V::Int(num(b, i, 4)? as u32 as i32 as i64)),
        0x90..=0x9f => ((c & 15) as usize, false),
        0xdc => (num(b, i, 2)? as usize, false),
        0xdd => (num(b, i, 4)? as usize, false),
        0x80..=0x8f => ((c & 15) as usize * 2, true),
        0xde => (num(b, i, 2)? as usize * 2, true),
        0xdf => (num(b, i, 4)? as usize * 2, true),
        _ => {
            let skip = match c {
                0xa0..=0xbf => (c & 31) as usize,
                0xc4 | 0xd9 => num(b, i, 1)? as usize,
                0xc5 | 0xda => num(b, i, 2)? as usize,
                0xc6 | 0xdb => num(b, i, 4)? as usize,
                0xca => 4,
                0xcb => 8,
                0xc0 | 0xc2 | 0xc3 => 0,
                0xd4..=0xd8 => 1 + (1usize << (c - 0xd4)),
                _ => return None,
            };
            take(b, i, skip)?;
            return Some(V::Other);
        }
    };
    // Every item takes at least a byte: a wrong length can't ask for a huge list.
    if items > b.len() - *i {
        return None;
    }
    let mut list = Vec::with_capacity(items.min(64));
    for _ in 0..items {
        list.push(read(b, i, depth + 1)?);
    }
    Some(if map { V::Other } else { V::List(list) })
}

/// Whose tab it is: every request starts with [type, number, [[your id], …], …].
pub fn player(request: &[u8]) -> Option<i64> {
    let mut i = 8;
    read(request, &mut i, 0)?.list().get(2)?.list().first()?.id()
}

// ---------- what's going on around this account ----------

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Place {
    pub k: i64,
    pub x: i64,
    pub y: i64,
}

#[derive(Clone, Debug)]
struct Thing {
    id: i64,
    on: i64,
    owner: i64,
    kind: i64,
    clan: i64,
    state: i64,
    to: Place,
    lands: i64,
}

impl Thing {
    fn from(v: &V) -> Option<Thing> {
        let l = v.list();
        if l.len() < 24 {
            return None;
        }
        Some(Thing {
            id: l[0].id()?,
            on: l[1].id()?,
            owner: l[2].id()?,
            kind: l[3].int()?,
            clan: l[4].id()?,
            state: l[16].int()?,
            to: l[18].place()?,
            lands: l[22].int()?,
        })
    }
}

struct Army {
    at: Place,
    /// The tree (or other place) it's on.
    on: i64,
    /// When it's done there.
    done: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attack {
    pub march: i64,
    pub at: Place,
    /// The tree your army is on; None when it's your city.
    pub tree: Option<i64>,
    /// Which of your armies in the game's queue it probably is (it lists the one that's done last first).
    pub row: usize,
    /// Seconds until it lands.
    pub left: i64,
}

#[derive(Default)]
pub struct Board {
    me: Option<i64>,
    clan: i64,
    city: Option<Place>,
    armies: HashMap<i64, Army>,
    enemies: HashMap<i64, Thing>,
    told: HashSet<(i64, Place)>,
    now: i64,
    /// Read before we knew whose tab it is.
    early: Vec<Thing>,
}

impl Board {
    pub fn knows_player(&self) -> bool {
        self.me.is_some()
    }

    pub fn set_player(&mut self, me: i64) -> Vec<Attack> {
        if self.me == Some(me) {
            return vec![];
        }
        let early = std::mem::take(&mut self.early);
        *self = Board { me: Some(me), now: self.now, ..Default::default() };
        early.into_iter().for_each(|t| self.put(t));
        self.attacks()
    }

    /// A reply from the game's server. Its parts are packed differently from one kind of reply to the next, so this looks
    /// for the two things it needs wherever they are. Gives the attacks that are new.
    pub fn reply(&mut self, b: &[u8]) -> Vec<Attack> {
        let mut i = 0;
        while i + 5 < b.len() {
            let mut at = i;
            // [id…]: 44 values that start with an id.
            if b[i] == 0xdc && b[i + 1] >= 24 && b[i + 2] == 0 && b[i + 3] == 0x91 {
                if let Some(t) = read(b, &mut at, 0).as_ref().and_then(Thing::from) {
                    self.put(t);
                    i = at;
                    continue;
                }
            }
            // [square (12 bytes), number, server time, kind]
            if b[i] == 0x94 && b[i + 1] == 0xc4 && b[i + 2] == 12 {
                if let Some(head) = read(b, &mut at, 0) {
                    let l = head.list();
                    self.now = self.now.max(l[2].int().unwrap_or(0));
                    if l[3].int() == Some(GONE) {
                        if let Some(id) = read(b, &mut at, 0).and_then(|v| v.list().first().and_then(V::id)) {
                            self.armies.remove(&id);
                            self.enemies.remove(&id);
                        }
                    }
                    i += 15;
                    continue;
                }
            }
            i += 1;
        }
        self.attacks()
    }

    fn put(&mut self, t: Thing) {
        if t.kind != ARMY && t.kind != CITY {
            return;
        }
        let Some(me) = self.me else {
            if self.early.len() < 20_000 {
                self.early.push(t);
            }
            return;
        };
        if t.owner == me {
            self.clan = t.clan;
            if t.kind == CITY {
                self.city = Some(t.to);
            } else if t.state == THERE {
                self.armies.insert(t.id, Army { at: t.to, on: t.on, done: t.lands });
            } else {
                self.armies.remove(&t.id); // on its way
            }
        } else if t.kind == ARMY {
            if t.state == MARCHING {
                self.enemies.insert(t.id, t);
            } else {
                self.enemies.remove(&t.id); // it landed, or it's going home
            }
        }
    }

    fn attacks(&mut self) -> Vec<Attack> {
        let (now, clan) = (self.now, self.clan);
        self.enemies.retain(|_, t| t.lands > now);
        if self.me.is_none() {
            return vec![];
        }
        let mut found = vec![];
        for t in self.enemies.values().filter(|t| clan == 0 || t.clan != clan) {
            let army = self.armies.values().find(|a| a.at == t.to);
            if (army.is_none() && self.city != Some(t.to)) || !self.told.insert((t.id, t.to)) {
                continue;
            }
            found.push(Attack {
                march: t.id,
                at: t.to,
                tree: army.map(|a| a.on).filter(|on| *on != 0),
                row: army.map_or(0, |a| self.armies.values().filter(|o| o.done > a.done).count()),
                left: t.lands - now,
            });
        }
        found.sort_by_key(|a| a.left);
        found
    }
}

// ---------- the queue at the top of the game ----------

/// The part of the page to take a picture of: the queue starts at the middle of the page.
pub const QUEUE: (f64, f64, f64, f64) = (0.0, 60.0, 340.0, 420.0); // from the middle, from the top, width, height
const BUTTON_X: f64 = 279.0; // the buttons' middle, from the page's middle
const FIRST_Y: f64 = 90.0;
const ROW: f64 = 32.0;

#[derive(Debug, PartialEq, Clone, Copy)]
pub struct Row {
    pub enemy: bool,
    /// The button, from the page's middle and top.
    pub x: f64,
    pub y: f64,
}

/// The rows with a green "Show" button, from the top until something else comes. `rgb` gives the picture's colour at a
/// spot measured like `Row`. Strict on purpose: a "Speed up" button, or a green button in some other window, isn't one.
pub fn rows(rgb: impl Fn(f64, f64) -> Option<[u8; 3]>) -> Vec<Row> {
    let share = |y: f64, xs: &[(i32, i32)], dy: std::ops::RangeInclusive<i32>, test: &dyn Fn([u8; 3]) -> bool| {
        let (mut hits, mut all) = (0, 0);
        for (from, to) in xs {
            for dx in *from..=*to {
                for dy in dy.clone() {
                    all += 1;
                    hits += rgb(dx as f64, y + dy as f64).is_some_and(test) as i32;
                }
            }
        }
        hits as f64 / all as f64
    };
    let b = BUTTON_X as i32;
    let sides = [(b - 36, b - 22), (b + 22, b + 36)];
    let white = |p: [u8; 3]| p.iter().all(|c| *c > 165);
    let green = |p: [u8; 3]| p[1] as i32 > p[0] as i32 + 12 && p[1] as i32 > p[2] as i32 + 12;
    // The row's own colour, averaged between its name and its time: dark red for an enemy march, brown for yours.
    let colour = |y: f64| {
        let (mut sum, mut all) = ([0u32; 3], 0);
        for dx in 120..=158 {
            for dy in -8..=-2 {
                let p = rgb(dx as f64, y + dy as f64).unwrap_or([0; 3]);
                (0..3).for_each(|i| sum[i] += p[i] as u32);
                all += 1;
            }
        }
        sum.map(|c| c / all)
    };
    let mut out = vec![];
    for n in 0..12 {
        let y = FIRST_Y + ROW * n as f64;
        let text = share(y, &[(b - 18, b + 18)], -6..=6, &white);
        if share(y, &sides, -6..=6, &green) < 0.9 || !(0.05..0.4).contains(&text) || share(y, &sides, -6..=6, &white) > 0.03 {
            break;
        }
        let [r, g, b] = colour(y);
        let enemy = r > 80 && r > 2 * g && r > 2 * b;
        let yours = (75..125).contains(&r) && (60..105).contains(&g) && (35..80).contains(&b);
        if !enemy && !yours {
            break;
        }
        out.push(Row { enemy, x: BUTTON_X, y });
    }
    out
}
