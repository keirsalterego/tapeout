//! The corruption sweep: thousands of small edits to good layouts, each one
//! caught by a check or proven harmless.
//!
//! # Checking the checkers
//!
//! Two checks judge every layout: DRC (design rule checking: no shorts, no
//! breaks, no stray metal) and LVS (layout versus schematic: the drawn wires
//! compute the formula). Both saying "pass" on every layout the router draws
//! proves very little on its own: a checker that looked at nothing would say
//! the same. The negative tests show that a few hand-picked faults are
//! caught. The sweep goes further and asks the question a chip team asks of
//! its own rule decks (the rule files its checkers run): **is there any
//! small edit to this layout that the checks miss?**
//!
//! For one layout it makes every edit of a few simple kinds near the metal
//! (add or remove each link, the piece of wire joining two neighbouring
//! tiles; add or remove each via, the contact between the two metal layers;
//! and push a wire off the edge of the die), plus 64 random edits anywhere
//! on the die. Every edit starts from the clean layout, so each one is a
//! single fault. Then each edited layout goes through the same signoff a
//! real run uses (DRC first, then LVS), and lands in exactly one bucket:
//!
//! - **caught by DRC**, counted under the rule of the first violation;
//! - **caught by LVS only**: the wiring is legal, but the chip no longer
//!   computes the formula. For edits to the metal this bucket stays at 0, by
//!   construction rather than by luck: once DRC passes, every piece of metal
//!   carries exactly one placement label, so the netlist LVS extracts is the
//!   labels read back (`drc_clean_edits_never_fail_lvs` checks this edit by
//!   edit). LVS gets its own sweep instead, [`relabel_sweep`], which lies to
//!   the router about the labels;
//! - **proven harmless**: it passes every check, *and* an independent
//!   extractor ([`crate::oracle::partition`]) confirms that which pins
//!   are connected to which didn't change. A legal stub of wire hanging off a
//!   net, or a via between two wires of the same net, really is harmless.
//! - **missed**: it passes every check, but the pins are connected
//!   differently. That would be a hole in the checkers, so it must be 0.
//!
//! The edits are links, vias and wire ends pushed off the die, never a
//! half link: clearing one half of a link always leaves a bit that no
//! neighbour answers, which DRC's DANGLING rule catches by construction
//! (the argument is in `half_edge_rule_catches_bit_toggles`, which
//! spot-checks it on 20 tiles), so sweeping those would only inflate the
//! count.

use crate::corrupt::{Edit, apply};
use crate::drc::Rule;
use crate::error::Error;
use crate::extract::pins;
use crate::lvs::FUNCTIONAL;
use crate::oracle::partition;
use crate::parse::Design;
use crate::place::{Placement, place};
use crate::rng::{Rng, splitmix64};
use crate::route::{E, Layer, Layout, S};
use crate::synth::{NetId, Netlist};
use crate::{layout_with, signoff};

/// How many random edits anywhere on the die each layout gets, on top of the
/// systematic ones near the metal. They cover the far-away cases the
/// neighbourhood rule skips (an isolated via in an empty corner, a stray
/// wire in the top margin) without multiplying the edit count by the die area.
const FAR_EDITS: usize = 64;

/// Where every edit of a sweep ended up. Every edit lands in exactly one
/// bucket, so the buckets add up to `total`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SweepTally {
    /// Edits DRC refused, counted under the rule of the first violation, in
    /// [`Rule`] order: SHORT, OPEN, OBSTRUCTION, BOUNDS, DANGLING, VIA.
    pub per_rule: [usize; 6],
    /// Edits that passed DRC but LVS refused: legal wiring that no longer
    /// computes the formula.
    pub lvs_only: usize,
    /// Edits that passed every check and that the independent oracle confirms
    /// left every pin connected exactly as before.
    pub harmless: usize,
    /// Edits that passed every check but changed which pins are connected.
    /// A hole in the checkers. Must be 0.
    pub missed: usize,
    /// All edits tried.
    pub total: usize,
}

impl SweepTally {
    /// Adds another tally into this one, for totals over many layouts.
    pub fn add(&mut self, other: &SweepTally) {
        for (mine, theirs) in self.per_rule.iter_mut().zip(other.per_rule) {
            *mine += theirs;
        }
        self.lvs_only += other.lvs_only;
        self.harmless += other.harmless;
        self.missed += other.missed;
        self.total += other.total;
    }

    /// Edits a check caught, DRC or LVS.
    #[must_use]
    pub fn caught(&self) -> usize {
        self.per_rule.iter().sum::<usize>() + self.lvs_only
    }
}

// ANCHOR: sweep
/// Makes every edit of [`sweep_edits`] to a clean layout, one at a time, and
/// tallies where each lands (see the module docs for the four buckets).
///
/// `d` and `n` are the design and netlist the layout was built from, and
/// `index` seeds the random far edits. The layout must be clean (it passed
/// signoff), because "harmless" means "connects the pins exactly as the clean
/// layout does", and the comparison is oracle against oracle, clean against
/// edited, so the extractor under test is never its own judge.
#[must_use]
pub fn sweep(d: &Design, n: &Netlist, l: &Layout, index: u64) -> SweepTally {
    let clean = partition(l);
    let mut t = SweepTally::default();
    for edit in sweep_edits(l, index) {
        let mut edited = l.clone();
        apply(&mut edited, &edit);
        t.count(&signoff(d, n, &edited), || partition(&edited) == clean);
    }
    t
}

// A second block on purpose: `count` sits next to `sweep`, its first
// caller, so the two read together here and in the book's excerpt.
impl SweepTally {
    /// Puts one edit's signoff result in its bucket. `same_pins` answers
    /// "does every pin still connect to the same pins as before?"; it's only
    /// asked when signoff passed, because only then does the answer decide
    /// between harmless and missed.
    ///
    /// It's a function of its own so the referee can be tested on the one
    /// case real checkers never produce: a passing signoff that moved a
    /// connection.
    fn count(&mut self, signed: &Result<Netlist, Error>, same_pins: impl FnOnce() -> bool) {
        self.total += 1;
        match signed {
            Err(Error::Drc(v)) => {
                let rule = v.first().map_or(Rule::Dangling, |v| v.rule);
                self.per_rule[rule as usize] += 1;
            }
            Err(Error::Lvs(_)) => self.lvs_only += 1,
            Ok(_) if same_pins() => self.harmless += 1,
            // An `Ok` that moved a connection is a miss. Signoff returns no
            // other error, but if it ever did, calling it a miss makes the
            // surprise loud instead of quietly uncounted.
            Ok(_) | Err(_) => self.missed += 1,
        }
    }
}
// ANCHOR_END: sweep

// ANCHOR: sweep_edits
/// Every edit the sweep makes to one layout, in a fixed order.
///
/// - For every tile within one tile (in any direction, diagonals included)
///   of a tile with metal or a via: toggle its M1 link to the east, its M2
///   link to the south, and its via. "Toggle" means remove what is there or
///   add what isn't, so every edit changes the layout.
/// - For every such tile on the edge of the die: one wire end pushed off the
///   die (M1 on the west and east edges, M2 on the north and south ones).
/// - 64 random toggles anywhere (`FAR_EDITS`), seeded
///   `splitmix64(0x5EED ^ index)`, so layout `index` always gets the same ones.
///
/// Links that would leave the die (east of the last column, south of the
/// last row) are skipped here rather than made into no-op edits, so every
/// counted edit really changes something.
#[must_use]
pub fn sweep_edits(l: &Layout, index: u64) -> Vec<Edit> {
    let g = &l.grid;
    let (w, h) = (g.width(), g.height());
    let busy = |x: usize, y: usize| g.at(x, y).is_some_and(|t| !t.is_empty());
    let near_metal = |x: usize, y: usize| {
        (y.saturating_sub(1)..=y + 1).any(|ny| (x.saturating_sub(1)..=x + 1).any(|nx| busy(nx, ny)))
    };
    let mut edits = Vec::new();
    for y in 0..h {
        for x in 0..w {
            if near_metal(x, y) {
                edits.extend(toggles(l, x, y));
                if let Some(layer) = edge_layer(w, h, x, y) {
                    edits.push(Edit::OffDie { x, y, layer });
                }
            }
        }
    }
    let mut rng = Rng::new(splitmix64(0x5EED ^ index));
    for _ in 0..FAR_EDITS {
        let x = usize::try_from(rng.below(w as u64)).unwrap_or(0);
        let y = usize::try_from(rng.below(h as u64)).unwrap_or(0);
        let here = toggles(l, x, y);
        // Pick one of the (up to three) toggles at the random tile. `below`
        // keeps `pick` under the length and every on-die tile has its via
        // toggle, so `get` always finds one; it's `get` rather than an index
        // only because a panic is never the answer here.
        let pick = usize::try_from(rng.below(here.len() as u64)).unwrap_or(0);
        if let Some(&edit) = here.get(pick) {
            edits.push(edit);
        }
    }
    edits
}
// ANCHOR_END: sweep_edits

/// The toggles at one tile: its east M1 link and south M2 link (when the
/// neighbour is on the die), and its via. Each removes what's there or adds
/// what isn't.
fn toggles(l: &Layout, x: usize, y: usize) -> Vec<Edit> {
    let g = &l.grid;
    let Some(t) = g.at(x, y) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(3);
    // The sweep only runs on layouts that signed off, and DRC's half-edge
    // rule means every link there is mutual: this tile's E bit is set
    // exactly when its neighbour's W bit is (and S with N below). So this
    // tile's own bit says whether the link is there. I used to read both
    // halves; mutation testing showed the far half could never disagree.
    if g.at(x + 1, y).is_some() {
        let linked = t.m1 & E != 0;
        out.push(Edit::Link {
            x,
            y,
            layer: Layer::M1,
            add: !linked,
        });
    }
    if g.at(x, y + 1).is_some() {
        let linked = t.m2 & S != 0;
        out.push(Edit::Link {
            x,
            y,
            layer: Layer::M2,
            add: !linked,
        });
    }
    out.push(Edit::Via { x, y, add: !t.via });
    out
}

/// The layer whose wire can be pushed off the die at an edge tile: M1 on the
/// west and east edges (it runs east-west), M2 on the north and south edges,
/// `None` away from the edges. A corner counts as west or east.
fn edge_layer(w: usize, h: usize, x: usize, y: usize) -> Option<Layer> {
    if x == 0 || x + 1 == w {
        Some(Layer::M1)
    } else if y == 0 || y + 1 == h {
        Some(Layer::M2)
    } else {
        None
    }
}

// ANCHOR: relabel_sweep
/// LVS's own sweep: every way to give two sink pins each other's net labels
/// before routing, each one signed off and tallied like [`sweep`].
///
/// # Why the metal sweep can't test LVS
///
/// Once DRC passes, every piece of metal touches pins of one label only and
/// every label's pins are in one piece, so the netlist LVS extracts is just
/// the placement's labels read back. A metal edit that gets past DRC can't
/// change what LVS sees, which is why the metal sweep's LVS bucket is always
/// 0. What does reach LVS is metal drawn faithfully to the *wrong* labels: the
/// router believed the placement, and the placement lied. `--break swap`
/// plants one such lie. This plants every one.
///
/// # The edits
///
/// The sinks are the pins a net arrives at: each cell's inputs (A, and B on a
/// two-input cell) and the die's output pins. For every pair of sinks that
/// carry different nets, I swap their labels, route the placement as if it
/// were true, and sign it off against the real design and netlist. The
/// drivers (cell outputs and die inputs) keep their labels; crossed inputs are
/// the mistake that happens in practice, and the one `--break swap` models.
///
/// `--break swap` plants one of these same swaps ([`swap_site`]), so the
/// fault a user sees is one this sweep shows is always caught.
///
/// Every swap must be caught. DRC catching one is fine, since a label moved
/// somewhere the router has no track for can leave metal DRC objects to; a
/// swap that passes every check is a miss. Most land on LVS's structural
/// check, which refuses a chip wired to the wrong labels even when its truth
/// table still matches: swapping a NAND's two inputs computes the same
/// function, and LVS still names the pin and adds that the functional check
/// passes.
///
/// Time is O(s² · signoff) for s sinks. The largest designs have 8 two-input
/// cells and, with one gate each, up to 8 outputs, so at most 24 sinks and
/// 276 pairs.
#[must_use]
pub fn relabel_sweep(d: &Design, n: &Netlist) -> SweepTally {
    let mut t = SweepTally::default();
    for (a, b) in swaps(&place(n), n.inputs.len()) {
        let l = layout_with(n, |p| swap_labels(p, a, b));
        t.count(&signoff(d, n, &l), || false);
    }
    t
}
// ANCHOR_END: relabel_sweep

/// Every pair of sink pins that carry different nets, as checker-order
/// indices `(a, b)` with `a < b`, in the order both [`relabel_sweep`] and
/// [`swap_site`] try them. Each sink pairs with the sinks before it, so
/// every pair comes up once; two sinks of one net are left out, because
/// swapping them changes nothing and would only pad the count.
fn swaps(p: &Placement, inputs: usize) -> Vec<(usize, usize)> {
    let labels: Vec<NetId> = pins(p).map(|pin| pin.net).collect();
    let sinks = sink_pins(p, inputs);
    let mut out = Vec::new();
    for (i, &b) in sinks.iter().enumerate() {
        let earlier = sinks[..i]
            .iter()
            .filter(|&&a| labels.get(a) != labels.get(b));
        out.extend(earlier.map(|&a| (a, b)));
    }
    out
}

// ANCHOR: swap_site
/// The swap `--break swap` plants, as its routed layout and the two pins'
/// checker-order indices: of the swaps [`relabel_sweep`] tries, the most
/// telling one that passes DRC, the first in the sweep's order on a tie.
///
/// Every wire of a swap is legal, so DRC passes, and LVS has to catch it.
/// The most telling swap crosses two of the formula's own inputs and
/// changes what the chip computes, like `a` and `c` in `(a&b)|~c`, so LVS
/// fails twice: the structural check names a pin, the functional check an
/// input row. Next best is a swap the function shrugs off, such as a NAND's
/// own two inputs, which only the structural check sees and its message
/// explains (`NAND is symmetric`), even where a swap with an internal net
/// would change the function. That one is last: it can feed a gate its own
/// output, and then the functional check can say only that the drawn gates
/// form a loop, not name a row. `None` when no swap passes DRC. In a
/// `blind-lvs` build a swap that passes every check can be the site, and
/// then `--break` says, truthfully, that nothing caught it. A `blind-rows`
/// build never names a row, so every swap ranks as one the function shrugs
/// off, the first in the sweep's order wins, and LVS's message says the
/// functional check passes because that build drops its verdict.
#[must_use]
pub fn swap_site(d: &Design, n: &Netlist) -> Option<(Layout, [usize; 2])> {
    let p = place(n);
    let labels: Vec<NetId> = pins(&p).map(|pin| pin.net).collect();
    let input = |i: usize| labels.get(i).is_some_and(|net| net.0 < n.inputs.len());
    let mut best: Option<(u8, Layout, [usize; 2])> = None;
    for (a, b) in swaps(&p, n.inputs.len()) {
        let l = layout_with(n, |p| swap_labels(p, a, b));
        // A row that really differs is named after `lvs::FUNCTIONAL`, in
        // brackets after the structural failure or, in a `blind-lvs` build,
        // on its own; otherwise LVS says `functional check passes`. A swap
        // every check passes can only have got past a blinded LVS, and it
        // changes nothing a row shows, so it ranks with the swaps the
        // function shrugs off, and `--break` reports that nothing caught it.
        // A pass becomes an empty message, which ranks as a pass below.
        let (Ok(m) | Err(Error::Lvs(m))) = signoff(d, n, &l).map(|_| String::new()) else {
            continue;
        };
        let wrong = m.contains(FUNCTIONAL);
        let rank = match (wrong, input(a) && input(b)) {
            (true, true) => 3,
            (false, _) => 2,
            (true, false) => 1,
        };
        if best.as_ref().is_none_or(|(r, ..)| rank > *r) {
            best = Some((rank, l, [a, b]));
        }
    }
    best.map(|(_, l, pins)| (l, pins))
}
// ANCHOR_END: swap_site

/// The sinks among the placement's pins, as indices in checker order (each
/// cell's pins in cell order, then the die's io pins). A cell's output Y is
/// always its last pin, so every cell pin before it is a sink; the die's
/// outputs follow its `inputs` input pins.
fn sink_pins(p: &Placement, inputs: usize) -> Vec<usize> {
    let mut sinks = Vec::new();
    let mut k = 0;
    for c in &p.cells {
        sinks.extend(k..k + c.pins.len().saturating_sub(1));
        k += c.pins.len();
    }
    sinks.extend(k + inputs..k + p.io.len());
    sinks
}

/// Swaps the net labels of pins `a` and `b`, given as checker-order indices
/// with `a < b` (which [`relabel_sweep`]'s loop guarantees).
fn swap_labels(p: &mut Placement, a: usize, b: usize) {
    let mut all = (p.cells.iter_mut().flat_map(|c| c.pins.iter_mut())).chain(p.io.iter_mut());
    // `nth` consumes what it skips, so the second call counts on from just
    // past `a`. Both borrows are of different pins, which is what lets them
    // live side by side.
    if let (Some(x), Some(y)) = (all.nth(a), all.nth(b - a - 1)) {
        std::mem::swap(&mut x.net, &mut y.net);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::place::fixtures;

    /// A tally in the README's words, for the `--nocapture` lines: what each
    /// DRC rule caught, by name, then LVS, the harmless edits and the misses.
    fn plain(t: &SweepTally) -> String {
        let rules = ["SHORT", "OPEN", "OBSTRUCTION", "BOUNDS", "DANGLING", "VIA"];
        let caught: Vec<String> = (rules.iter().zip(t.per_rule))
            .map(|(rule, n)| format!("{rule} {n}"))
            .collect();
        let rest = (t.lvs_only, t.harmless, t.missed);
        format!(
            "{}, LVS {}, harmless {}, missed {}",
            caught.join(", "),
            rest.0,
            rest.1,
            rest.2
        )
    }

    /// Every edit the sweep generates changes the layout: no edit is a no-op
    /// that would pad the count. And the list is the same every time for the
    /// same layout index.
    #[test]
    fn sweep_edits_all_change_the_layout() {
        for (i, n) in fixtures::all().iter().enumerate() {
            let clean = crate::layout(n);
            let index = u64::try_from(i).unwrap();
            let edits = sweep_edits(&clean, index);
            assert!(edits.len() > 100, "only {} edits", edits.len());
            assert_eq!(edits, sweep_edits(&clean, index));
            for e in &edits {
                let mut l = clean.clone();
                apply(&mut l, e);
                assert_ne!(l, clean, "{e:?} changed nothing");
            }
        }
    }

    /// Every edit to 8 small clean layouts (the six examples, `~(a&b)` and the
    /// half adder) is caught by DRC or LVS or proven harmless; none is missed.
    /// The tally is printed (`--nocapture`) because the README quotes it.
    #[test]
    // The tally goes to stderr for the README; the harness shows it only
    // with --nocapture, which is what this lint can't know.
    #[allow(clippy::print_stderr)]
    fn sweep_breakdown_has_no_misses() {
        let mut formulas: Vec<&str> = crate::generate::EXAMPLES.to_vec();
        formulas.extend(["~(a&b)", "s = a^b; co = a&b"]);
        let mut all = SweepTally::default();
        for (i, src) in formulas.iter().enumerate() {
            let r = crate::run(src).unwrap();
            let t = sweep(&r.design, &r.netlist, &r.layout, u64::try_from(i).unwrap());
            assert_eq!(t.missed, 0, "{src}: {t:?}");
            assert_eq!(t.caught() + t.harmless + t.missed, t.total, "{src}");
            all.add(&t);
        }
        // Every DRC rule must actually fire somewhere, or the sweep isn't
        // exercising the checker it claims to test; and some edits must be
        // harmless, or the oracle comparison isn't either.
        let rules = ["SHORT", "OPEN", "OBSTRUCTION", "BOUNDS", "DANGLING", "VIA"];
        for (rule, count) in rules.iter().zip(all.per_rule) {
            assert!(count > 0, "{rule} never fired: {all:?}");
        }
        assert!(all.harmless > 0, "{all:?}");
        // No metal edit that passes DRC can fail LVS (see the module docs),
        // so a nonzero count here would mean DRC's own guarantee broke.
        assert_eq!(all.lvs_only, 0, "{all:?}");
        // The tally for the README; the test harness captures it unless
        // run with --nocapture.
        let n = formulas.len();
        eprintln!("sweep on {n} layouts, {} edits: {}", all.total, plain(&all));
        // The sweep is deterministic, so the README's numbers are pinned
        // here: a change to the router, DRC or the edit list that moves any
        // of them fails this line, and the README gets restamped with it.
        assert_eq!(
            (all.per_rule, all.harmless, all.total),
            ([61, 766, 770, 198, 1861, 1653], 306, 5615),
            "the README quotes this tally"
        );
    }

    /// The 6-gate full adder, two outputs sharing three inputs, has no missed
    /// edit either.
    #[test]
    fn sweep_covers_two_output_design() {
        let r = crate::run("s = a^b^c; co = a&b | c&(a^b)").unwrap();
        let t = sweep(&r.design, &r.netlist, &r.layout, 99);
        assert_eq!(t.missed, 0, "{t:?}");
        assert!(t.total > 1000, "{t:?}");
    }

    /// LVS's sweep: every label swap between two sinks with different nets,
    /// on the six examples, the full adder and 200 generated designs, is
    /// caught, and most by LVS, so the sweep really exercises it. The tally
    /// is printed (`--nocapture`) because the README quotes it.
    #[test]
    #[allow(clippy::print_stderr)]
    fn relabel_sweep_is_always_caught() {
        use crate::generate::{DEFAULT_SEED, EXAMPLES, case_seed, case_size, gen_design};
        let mut formulas: Vec<String> = EXAMPLES.iter().map(|s| (*s).to_owned()).collect();
        formulas.push("s = a^b^c; co = a&b | c&(a^b)".to_owned());
        formulas.extend((0..200).map(|i| {
            let mut rng = Rng::new(case_seed(DEFAULT_SEED, i));
            gen_design(&mut rng, case_size(i, 200))
        }));
        let (mut all, mut designs) = (SweepTally::default(), 0);
        for src in &formulas {
            // Some generated formulas are user errors (a bare wire, a
            // constant); they have no chip to relabel.
            let Ok(r) = crate::run(src) else { continue };
            let t = relabel_sweep(&r.design, &r.netlist);
            assert_eq!(t.missed, 0, "{src}: {t:?}");
            all.add(&t);
            designs += 1;
        }
        assert!(designs > 150, "only {designs} designs ran");
        assert!(all.lvs_only > all.caught() / 2, "{all:?}");
        eprintln!(
            "relabel sweep on {designs} designs, {} swaps: {}",
            all.total,
            plain(&all)
        );
        // Deterministic like the metal sweep above, so the README's numbers
        // are pinned the same way: a change to the generator, the router,
        // DRC or LVS that moves any of them fails here, not silently in the
        // README.
        assert_eq!(
            (designs, all.lvs_only, all.per_rule, all.total),
            (179, 3322, [571, 459, 1797, 0, 0, 0], 6149),
            "the README quotes this tally"
        );
    }

    /// The referee itself: a passing signoff counts as harmless only when
    /// the pins still connect as before, and as missed otherwise. Real
    /// checkers never produce the second case, which is exactly why it
    /// needs a test of its own.
    #[test]
    fn referee_counts_a_moved_connection_as_missed() {
        let n = crate::place::fixtures::hero();
        let mut t = SweepTally::default();
        t.count(&Ok(n.clone()), || true);
        t.count(&Ok(n), || false);
        t.count(&Err(Error::Lvs("structural: ...".to_owned())), || true);
        assert_eq!((t.harmless, t.missed, t.lvs_only, t.total), (1, 1, 1, 3));
    }

    /// Adding tallies sums every field on its own. The real sweep never
    /// misses, so `missed` is 0 in every total the other tests add up, and
    /// `0 - 0` and `0 * 0` pass for `0 + 0`; here every field holds a
    /// different nonzero count, so a wrong operator on any one shows.
    #[test]
    fn add_sums_every_field() {
        let mut t = SweepTally {
            per_rule: [1, 2, 3, 4, 5, 6],
            lvs_only: 7,
            harmless: 8,
            missed: 9,
            total: 45,
        };
        t.add(&t.clone());
        let doubled = SweepTally {
            per_rule: [2, 4, 6, 8, 10, 12],
            lvs_only: 14,
            harmless: 16,
            missed: 18,
            total: 90,
        };
        assert_eq!(t, doubled);
    }

    /// The relabel sweep swaps sinks only: each cell's input pins, then the
    /// die's output pins, in checker order. The hero has two NANDs of three
    /// pins (A, B, then Y) and the die pins a, b, c, out after them, so the
    /// sinks are 0, 1, 3, 4 and 9. Swapping a driver would be a different
    /// fault, one LVS reports differently, and the count would stop meaning
    /// "pairs of sinks".
    #[test]
    fn sink_pins_are_cell_inputs_then_die_outputs() {
        let n = crate::place::fixtures::hero();
        assert_eq!(sink_pins(&place(&n), n.inputs.len()), [0, 1, 3, 4, 9]);
    }
}
