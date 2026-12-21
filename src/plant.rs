//! `--break`: plant a fault on purpose and watch a check catch it.
//!
//! # A demonstration you can run
//!
//! tapeout checks every layout twice: DRC (design rule checking) reads the
//! metal for shorts, breaks and stray wire, and LVS (layout versus schematic)
//! checks that the drawn wires compute the formula. "DRC and LVS found
//! nothing" sounds the same whether the checkers work or never look. The
//! test suite shows they work by breaking thousands of layouts; `--break`
//! puts one of those experiments in the user's hands.
//! `tapeout '(a&b)|~c' --break short` builds the chip, damages it in a known
//! way, draws the damage with an `X` on the tile where it was planted, and
//! shows which check found it. There are four kinds of damage: DRC catches
//! two of them, LVS one and the factory test one:
//!
//! - **short**: two input wires bridged by a strip of metal, a classic
//!   manufacturing defect. DRC sees one piece of metal touching two nets.
//! - **open**: one wire cut in two. DRC sees a net broken into pieces.
//! - **swap**: two wires crossed *before* routing, so the router draws
//!   perfectly legal metal to the wrong pins: on `(a&b)|~c`, inputs `a` and
//!   `c` trade places between the two NANDs, and the chip computes a
//!   different function. DRC can't object (every wire is well formed); only
//!   LVS, which compares the drawing with the netlist and the formula, can,
//!   and it names both the wrong pin and an input row the chip gets wrong.
//!   It's the one fault that needs both checks to exist. An `X` marks each
//!   of the two pins.
//! - **stuck**: no layout damage at all. One wire is held at 0 or 1, the
//!   factory defect the test set is built to catch, and every row of the
//!   minimal test set runs against the faulty chip; the first row that gives
//!   the wrong answer is the one the ATPG (factory test) line reports.
//!
//! The sites are fixed, not random, so the same formula always shows the
//! same fault in the same place: the injector picks the first eligible site
//! in a fixed order (see [`crate::corrupt`] for short and open, and
//! [`crate::sweep::swap_site`] for swap). When a
//! formula has no eligible site (one input can't be shorted to another), the
//! user gets a clean error with a formula that does work.

use crate::atpg::{Fault, FaultSite, atpg, simulate_with_fault};
use crate::corrupt::{apply, open_edit, short_edits};
use crate::error::Error;
use crate::extract::{extract, node, pins};
use crate::lvs::FUNCTIONAL;
use crate::parse::parse;
use crate::place::{Pin, Placement};
use crate::render::{DRC_PASS, bits, lvs_pass, status_line, tests_line, violation};
use crate::route::{Layer, Layout};
use crate::sweep::swap_site;
use crate::synth::{NetId, Netlist, simulate, synth};
use crate::{layout, signoff};

/// A kind of fault `--break` can plant. The CLI turns the word after
/// `--break` into one of these, so past the argument parser no code holds a
/// kind that doesn't exist, and no `match` on a kind needs a fallback arm
/// for one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Two input wires bridged by a strip of metal; DRC catches it.
    Short,
    /// One wire cut in two; DRC catches it.
    Open,
    /// Two wires crossed before routing; LVS catches it.
    Swap,
    /// One wire held at 0 or 1; the factory test catches it.
    Stuck,
}

/// Every kind, in the order the help lists them. The argument parser reads
/// a kind through this list; the help text and the per-kind error messages
/// in `error.rs` are literals, and the test `break_kinds_in_help` fails if
/// the help stops listing these kinds in this order.
pub const KINDS: [Kind; 4] = [Kind::Short, Kind::Open, Kind::Swap, Kind::Stuck];

/// A kind prints as the word the user types after `--break`, so error
/// messages and repro lines can put it straight into a command.
impl std::fmt::Display for Kind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.pad(match self {
            Kind::Short => "short",
            Kind::Open => "open",
            Kind::Swap => "swap",
            Kind::Stuck => "stuck",
        })
    }
}

/// The kinds as a sentence, `short, open, swap or stuck`, for error
/// messages.
#[must_use]
pub fn kinds_list() -> String {
    let [a, b, c, d] = KINDS;
    format!("{a}, {b}, {c} or {d}")
}

/// The result of `--break`: the chip to draw, where to put the `X`, and the
/// lines that go under the drawing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planted {
    /// The netlist, for the cell labels and pin names in the drawing.
    pub netlist: Netlist,
    /// The layout as damaged (for `stuck`, the clean layout).
    pub layout: Layout,
    /// The tiles an `X` replaces: where the fault was planted. One tile for
    /// every kind but `swap`, which marks both of the pins it crossed.
    pub marks: Vec<(usize, usize)>,
    /// The lines under the drawing's key: the `planted:` line (for `stuck`,
    /// then the `tests` line and the test rows), the check lines (DRC, LVS
    /// and ATPG; only DRC and LVS if nothing caught the fault) and the
    /// `caught:` line. A swap's `LVS FAIL` entry prints as two lines: its
    /// remark goes under the message. Entries can still be wider than 80
    /// columns with long names; [`crate::render::render_break`] folds them.
    pub lines: Vec<String>,
    /// Whether a check caught the fault. If not, it's a bug in tapeout.
    pub caught: bool,
}

// ANCHOR: plant
/// Builds the chip for `src`, plants a fault of `kind`, and runs the checks
/// on the damaged chip.
///
/// # Errors
///
/// Any error the formula itself gets without `--break` (exit 1), and
/// [`Error::BreakNotApplicable`] when the formula has no site for this
/// kind of fault (exit 1). Exit 2 if the clean chip already fails its
/// checks ([`Error::Drc`], [`Error::Lvs`]), or if a site was found and
/// then lost ([`Error::BreakSiteLost`]). A fault that no check catches is
/// *not* an error here: it comes back with `caught: false`, and the CLI
/// reports it.
pub fn plant(src: &str, kind: Kind) -> Result<Planted, Error> {
    let design = parse(src)?;
    let netlist = synth(&design)?;
    // Only the site searches may say "no site": that's a fact about the
    // formula. Once a site is found, every lookup after it must succeed, and
    // one that doesn't is my bug, so it gets the exit-2 error instead.
    let none = || Error::BreakNotApplicable { kind };
    let lost = || Error::BreakSiteLost { kind };
    // The clean chip has to pass before I damage it. Without this, a layout
    // I had already got wrong would fail its checks here too, and the report
    // would credit the planted fault with a catch it didn't cause.
    let clean = layout(&netlist);
    let extracted = signoff(&design, &netlist, &clean)?;
    let (l, marks, planted) = match kind {
        Kind::Short => {
            let mut l = clean;
            let (edits, mark, [a, b]) = short_edits(&l).ok_or_else(none)?;
            let text = planted_short(&netlist.net_name(a), &netlist.net_name(b), mark);
            edits.iter().for_each(|e| apply(&mut l, e));
            (l, vec![mark], text)
        }
        Kind::Open => {
            let mut l = clean;
            let (edit, mark) = open_edit(&l).ok_or_else(none)?;
            let net = net_at(&l, mark).ok_or_else(lost)?;
            apply(&mut l, &edit);
            (l, vec![mark], planted_open(&netlist.net_name(net), mark))
        }
        Kind::Swap => {
            let (l, [a, b]) = swap_site(&design, &netlist).ok_or_else(none)?;
            let pin = |i| sink_pin(&netlist, &l.placement, i).ok_or_else(lost);
            let ((at_a, pin_a), (at_b, pin_b)) = (pin(a)?, pin(b)?);
            // The labels were exchanged, so each pin now carries the net the
            // other one should have: pin a's own net is the one at pin b.
            let (net_a, net_b) = (netlist.net_name(pin_b.net), netlist.net_name(pin_a.net));
            let text = planted_swap(&net_a, &net_b, &at_a, &at_b);
            (l, vec![(pin_a.x, pin_a.y), (pin_b.x, pin_b.y)], text)
        }
        Kind::Stuck => return plant_stuck(netlist, clean, &extracted),
    };
    checked(&design, netlist, l, marks, planted, kind)
}
// ANCHOR_END: plant

/// Runs signoff on a damaged layout and writes the `--break` lines:
/// `planted:`, then DRC, LVS and ATPG in order, with every check after the
/// failing one `not run`, then `caught:`. If signoff passes, there is no
/// ATPG line: only the DRC and LVS pass lines, then `caught: NO`.
///
/// # Errors
///
/// Any error signoff returns other than [`Error::Drc`] and [`Error::Lvs`],
/// unchanged. There is none today; if one appeared, printing "DRC pass, LVS
/// pass" over it would be a lie, so it goes up to the CLI instead.
fn checked(
    d: &crate::parse::Design,
    n: Netlist,
    l: Layout,
    marks: Vec<(usize, usize)>,
    planted: String,
    kind: Kind,
) -> Result<Planted, Error> {
    let mut lines = vec![planted];
    let caught_by = match signoff(d, &n, &l) {
        Err(Error::Drc(found)) => {
            let first = found.first().map_or_else(String::new, violation);
            lines.push(status_line("DRC", "FAIL", &first));
            lines.push(status_line("LVS", "not run", "the layout failed DRC"));
            lines.push(status_line("ATPG", "not run", "the layout failed DRC"));
            Some("DRC".to_owned())
        }
        Err(Error::Lvs(msg)) => {
            // Only a swap gets this far: DRC stops a short or an open first,
            // unless a `blind-drc` build lets them through to LVS too.
            // The message opens with the half that failed first: structural,
            // since two pins now carry each other's nets, unless the build
            // is blind to it (`lvs`'s docs). One that also changes the answer
            // fails the functional half, which follows in brackets.
            let first = msg.split(':').next().unwrap_or_default();
            let also = msg
                .contains(&format!("({FUNCTIONAL}"))
                .then_some(" and functional");
            lines.push(status_line("DRC", "pass", DRC_PASS));
            // The remark after the message goes on a line of its own, under
            // the message, so a swap's block with short names fits 80
            // columns; `render_break` folds any line long names push wider.
            let msg = msg.replacen(" (functional", &format!("\n{:15}(functional", ""), 1);
            lines.push(status_line("LVS", "FAIL", &msg));
            lines.push(status_line("ATPG", "not run", "the layout failed LVS"));
            Some(format!("LVS ({first}{})", also.unwrap_or_default()))
        }
        // Passing every check is the one outcome `--break` must never see;
        // the CLI turns it into a bug report.
        Ok(_) => {
            lines.push(status_line("DRC", "pass", DRC_PASS));
            lines.push(status_line("LVS", "pass", &lvs_pass(&n)));
            None
        }
        Err(e) => return Err(e),
    };
    lines.push(caught_by.as_ref().map_or_else(
        || not_caught(&kind.to_string()),
        |by| caught(&kind.to_string(), by),
    ));
    Ok(Planted {
        netlist: n,
        layout: l,
        marks,
        lines,
        caught: caught_by.is_some(),
    })
}

/// The net whose wire runs through tile `(x, y)` of a clean layout, found
/// the way the checkers find nets: from the metal's component and the pins
/// it touches. `None` if the tile holds no metal reaching any pin.
fn net_at(l: &Layout, (x, y): (usize, usize)) -> Option<NetId> {
    let e = extract(l);
    let w = l.grid.width();
    // M1 first, the same order `open_edit` searches its cuts in. I number
    // the nodes with extraction's own `node`, not a copy of its formula.
    let comp = [Layer::M1, Layer::M2]
        .into_iter()
        .find_map(|layer| e.component.get(node(w, x, y, layer)).copied().flatten())?;
    let at = e.pin_component.iter().position(|&c| c == Some(comp))?;
    pins(&l.placement).nth(at).map(|p| p.net)
}

// ANCHOR: plant_stuck
/// `--break stuck`: hold one wire at a fixed value and run the factory test
/// against the faulty chip.
///
/// The fault is the first stem fault on a gate's output (not a primary
/// input: the point is a defect *inside* the chip) that any row can detect,
/// in the fault list's fixed order. Each row of the minimal test set is
/// applied to the good chip and to the faulty one; a row where an output
/// differs is a FAIL, and the first FAIL is what the factory would see.
///
/// `l` is the clean layout and `extracted` the netlist its signoff rebuilt;
/// [`plant`] has already checked both.
fn plant_stuck(n: Netlist, l: Layout, extracted: &Netlist) -> Result<Planted, Error> {
    let none = || Error::BreakNotApplicable { kind: Kind::Stuck };
    let lost = || Error::BreakSiteLost { kind: Kind::Stuck };
    let a = atpg(extracted);
    let inputs = extracted.inputs.len();
    let (fault, net) = a
        .faults
        .iter()
        .zip(&a.detect)
        .find_map(|(f, &rows)| match f.site {
            FaultSite::Stem(net) if net.0 >= inputs && rows != 0 => Some((f, net)),
            _ => None,
        })
        .ok_or_else(none)?;
    let cell = l.placement.cells.get(net.0 - inputs).ok_or_else(lost)?;
    let mark = cell.output().map(|p| (p.x, p.y)).ok_or_else(lost)?;
    // `planted:` first, as for every other kind, then the input order the
    // rows' bits are in (the same `tests` line a normal run prints), then
    // the rows themselves.
    let (rows, first_fail) = stuck_rows(extracted, fault, &a.tests);
    let label = fault.name(extracted);
    let mut lines = vec![
        planted_stuck(&extracted.net_name(net), mark, u8::from(fault.stuck_at)),
        tests_line(extracted, &a.tests),
    ];
    lines.extend(rows);
    lines.push(status_line("DRC", "pass", DRC_PASS));
    lines.push(status_line("LVS", "pass", &lvs_pass(extracted)));
    let caught_it = first_fail.is_some();
    match first_fail {
        Some(line) => {
            lines.push(status_line("ATPG", "FAIL", &line));
            lines.push(caught(&format!("stuck wire {label}"), "the factory test"));
        }
        None => lines.push(not_caught("stuck wire")),
    }
    Ok(Planted {
        netlist: n,
        layout: l,
        marks: vec![mark],
        lines,
        caught: caught_it,
    })
}
// ANCHOR_END: plant_stuck

/// The test rows of `--break stuck`: each row of the minimal test set,
/// applied to the good chip and the faulty one, `ok` where every output
/// agrees and `FAIL` where one differs. Each line names the first output
/// that differs, or the first output if none does. Also returns the first
/// FAIL line without its verdict word, which the ATPG line repeats.
fn stuck_rows(n: &Netlist, fault: &Fault, tests: &[u32]) -> (Vec<String>, Option<String>) {
    let mut lines = Vec::new();
    let mut first_fail = None;
    for (i, &row) in tests.iter().enumerate() {
        let (good, bad) = (simulate(n, row), simulate_with_fault(n, fault, row));
        let out = (0..n.outputs.len())
            .find(|o| (good ^ bad) >> o & 1 == 1)
            .unwrap_or(0);
        let name = n.outputs.get(out).map_or("out", |(s, _)| s.as_str());
        let line = format!(
            "test {} of {} ({}): {name} should be {}, chip gives {}",
            i + 1,
            tests.len(),
            bits(row, n.inputs.len()),
            good >> out & 1,
            bad >> out & 1
        );
        let failed = good != bad;
        lines.push(format!("{line}  {}", if failed { "FAIL" } else { "ok" }));
        if failed && first_fail.is_none() {
            first_fail = Some(line);
        }
    }
    (lines, first_fail)
}

// ANCHOR: planted
/// The `planted:` line for `--break short`: which two nets were tied, and
/// the tile the `X` marks (the middle of the bridge).
fn planted_short(a: &str, b: &str, (x, y): (usize, usize)) -> String {
    format!("planted: a short between nets {a} and {b} at x={x} y={y}")
}

/// The `planted:` line for `--break open`: the net that was cut, and the
/// tile the `X` marks (the west or north end of the cut link).
fn planted_open(net: &str, (x, y): (usize, usize)) -> String {
    format!("planted: a cut in net {net} at x={x} y={y}")
}

/// The `planted:` line for `--break swap`: the two nets whose labels were
/// exchanged, and the two pins they were exchanged at, each named as LVS
/// names a pin. An `X` marks each pin, so no coordinates are needed.
fn planted_swap(a: &str, b: &str, at_a: &str, at_b: &str) -> String {
    format!("planted: nets {a} and {b} swapped at {at_a} and {at_b}")
}

/// A sink pin, by its index in checker order (each cell's pins in cell
/// order, then the die's), named the way LVS names a pin: `cell 1 (ND2)
/// pin A`, or `output co` for one of the die's outputs. A sink is a
/// cell input or a die output, so a cell pin here is A or B, never Y.
fn sink_pin(n: &Netlist, p: &Placement, i: usize) -> Option<(String, Pin)> {
    let mut k = i;
    for (c, cell) in p.cells.iter().enumerate() {
        if let Some(&pin) = cell.pins.get(k) {
            let letter = if k == 0 { 'A' } else { 'B' };
            return Some((
                format!("cell {c} ({}) pin {letter}", cell.kind.label()),
                pin,
            ));
        }
        k -= cell.pins.len();
    }
    let (name, _) = n.outputs.get(k.checked_sub(n.inputs.len())?)?;
    Some((format!("output {name}"), *p.io.get(k)?))
}

/// The `planted:` line for `--break stuck`: the net, the tile the `X` marks
/// (the output pin of the gate that drives it), and the value it is stuck
/// at, 0 or 1. An internal net like `n3` is drawn nowhere by name, so the
/// tile is the only way to find it on the die.
fn planted_stuck(net: &str, (x, y): (usize, usize), value: u8) -> String {
    format!("planted: net {net} (x={x} y={y}) stuck at {value}")
}

/// The last line of a `--break` run whose fault was found: `what` is the
/// fault as the line names it (`short`, or `stuck wire n3/0`), `by` the
/// check that found it (`DRC`, `LVS (structural)`, `the factory test`).
fn caught(what: &str, by: &str) -> String {
    format!("caught: the planted {what} was found by {by}")
}

/// The last line of a `--break` run whose fault slipped past every check.
/// The CLI follows it with an exit-2 error, because a planted fault that
/// passes is a bug in a checker.
fn not_caught(kind: &str) -> String {
    format!("caught: NO, the planted {kind} passed every check")
}
// ANCHOR_END: planted

#[cfg(test)]
mod tests;
