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
mod tests {
    use super::*;

    /// The `planted:` and `caught:` lines, one per kind, and the line for a
    /// fault no check caught.
    #[test]
    fn planted_and_caught_lines_word_for_word() {
        assert_eq!(
            [
                planted_short("a", "b", (0, 5)),
                planted_open("a", (3, 1)),
                planted_swap("a", "c", "cell 0 (ND2) pin A", "cell 1 (ND2) pin B"),
                planted_stuck("n3", (11, 6), 0),
                caught("short", "DRC"),
                caught("swap", "LVS (structural and functional)"),
                caught("stuck wire n3/0", "the factory test"),
                not_caught("open"),
            ],
            [
                "planted: a short between nets a and b at x=0 y=5",
                "planted: a cut in net a at x=3 y=1",
                "planted: nets a and c swapped at cell 0 (ND2) pin A and cell 1 (ND2) pin B",
                "planted: net n3 (x=11 y=6) stuck at 0",
                "caught: the planted short was found by DRC",
                "caught: the planted swap was found by LVS (structural and functional)",
                "caught: the planted stuck wire n3/0 was found by the factory test",
                "caught: NO, the planted open passed every check",
            ]
        );
    }

    /// The full adder's swap crosses pins in two different cells: the first
    /// XOR's B input and the A input of cell 2, the carry's first NAND. That
    /// second pin is index 6 in checker order, past two cells of three pins
    /// each, so naming it means counting down across whole cells; on the
    /// hero both pins sit in the first two cells, where a slip in that count
    /// can land on the right pin by luck. An `X` sits on each pin.
    #[test]
    fn full_adder_swap_names_pins_across_cells() {
        let p = plant("s = a^b^c; co = a&b | c&(a^b)", Kind::Swap).unwrap();
        assert_eq!(
            p.lines[0],
            "planted: nets b and a swapped at cell 0 (XR2) pin B and cell 2 (ND2) pin A"
        );
        assert_eq!(p.marks, [(7, 10), (7, 16)]);
        assert!(p.caught);
    }

    /// Crossing the inputs of two identical gates' inverters changes nothing
    /// the chip computes: on `y=a&a; z=a&a` each INV now reads the other
    /// NAND, and both NANDs compute `~a`. The planted swap must say so. It
    /// used to print `(functional: output y is 1 at a=0, should be 0)`,
    /// because the simulator ran the drawn gates in cell order and cell 1
    /// read cell 2's output before cell 2 had been evaluated; and `found no
    /// connection to it`, because cell 2's output pin, which drives that
    /// metal, comes later in the structural walk than cell 1's pin A.
    #[test]
    fn swap_of_equal_gates_reports_no_false_functional_row() {
        let p = plant("y=a&a; z=a&a", Kind::Swap).unwrap();
        assert_eq!(
            p.lines[0],
            "planted: nets n1 and n3 swapped at cell 1 (INV) pin A and cell 3 (INV) pin A"
        );
        assert_eq!(
            p.lines[2],
            "LVS   FAIL     structural: cell 1 (INV) pin A: expected net n1, found net n3\n               (functional check passes)"
        );
        assert_eq!(
            p.lines.last().map(String::as_str),
            Some("caught: the planted swap was found by LVS (structural)")
        );
    }

    /// The ranking's last two tiers, pinned. On `(a&~c)&(a&~b)` the best
    /// swap the sweep finds is one the function shrugs off: cell 1's own two
    /// inputs, `a` and the inverter's `n3`, which only the structural half
    /// sees. It must beat a swap through an internal net that changes the
    /// answer. Tie the two, the H50 code review's mutation, and `--break`
    /// plants the loop instead, here and on 53 of 722 generated formulas.
    #[test]
    fn a_swap_the_function_survives_beats_one_through_an_internal_net() {
        let p = plant("(a&~c)&(a&~b)", Kind::Swap).unwrap();
        assert_eq!(
            p.lines[0],
            "planted: nets a and n3 swapped at cell 1 (ND2) pin A and cell 1 (ND2) pin B"
        );
        let symmetric = "(functional check passes: NAND is symmetric)";
        assert!(p.lines[2].ends_with(symmetric), "{}", p.lines[2]);
    }

    /// The `caught:` line names the LVS half the message opens with. A real
    /// swap always opens with the structural half, so here I hand `checked`
    /// a layout drawn exactly as its netlist says, for a formula that
    /// netlist doesn't compute: the structural half passes, the functional
    /// half fails, and the line must say functional. That's also what a
    /// `blind-lvs` build prints for every swap that changes the answer.
    #[test]
    fn caught_line_names_the_half_that_failed() {
        let n = synth(&parse("a&b").unwrap()).unwrap();
        let l = layout(&n);
        let p = checked(
            &parse("a|b").unwrap(),
            n,
            l,
            vec![],
            String::new(),
            Kind::Swap,
        );
        let p = p.unwrap();
        assert_eq!(
            p.lines[2],
            "LVS   FAIL     functional: output out is 0 at a=1 b=0, should be 1"
        );
        assert_eq!(
            p.lines.last().map(String::as_str),
            Some("caught: the planted swap was found by LVS (functional)")
        );
    }

    /// A die output is a sink too, after every cell pin in checker order:
    /// the half adder's last pin is the output `co`. `swap_site` prefers a
    /// swap of two inputs, so a plant rarely if ever crosses an output pin,
    /// and this is the test that walks the die's pins. An input pin is a
    /// source, never a sink, so it names nothing, and neither does an index
    /// past the last pin.
    #[test]
    fn sink_pin_names_a_die_output() {
        let n = synth(&parse("s = a^b; co = a&b").unwrap()).unwrap();
        let p = crate::place::place(&n);
        let cell_pins: usize = p.cells.iter().map(|c| c.pins.len()).sum();
        let last = cell_pins + p.io.len() - 1;
        let co = ("output co".to_owned(), p.io[p.io.len() - 1]);
        assert_eq!(sink_pin(&n, &p, last), Some(co));
        assert_eq!(sink_pin(&n, &p, cell_pins), None);
        assert_eq!(sink_pin(&n, &p, last + 1), None);
    }

    /// The block for a planted fault that every check passes. No real plant
    /// gets here (`prop_every_planted_fault_caught` shows each kind is caught
    /// on every random design that has a site for it), so I hand [`checked`]
    /// the clean layout, as if the plant had changed nothing. DRC and LVS
    /// pass, `caught` is false, and the last line says so; the CLI turns
    /// that into a bug report.
    #[test]
    fn a_plant_that_passes_every_check_says_so() {
        let d = parse("(a&b)|~c").unwrap();
        let n = crate::synth::synth(&d).unwrap();
        let l = crate::layout(&n);
        let planted = "planted: nothing".to_owned();
        let p = checked(&d, n, l, vec![(0, 0)], planted, Kind::Short).unwrap();
        assert!(!p.caught);
        assert_eq!(
            p.lines,
            [
                "planted: nothing",
                "DRC   pass     wiring rules: 0 violations",
                "LVS   pass     the drawn chip computes your formula (pins + 8/8 rows)",
                "caught: NO, the planted short passed every check",
            ]
        );
    }

    /// The `--break` blocks, character for character on the hero (coordinates
    /// included, since the layout is fixed): each kind is caught by its
    /// check, the `planted:` line sits right before the check lines, and
    /// the last line says who caught it.
    #[test]
    fn hero_break_blocks_word_for_word() {
        let hero = "(a&b)|~c";
        let short = plant(hero, Kind::Short).unwrap();
        assert!(short.caught);
        assert_eq!(
            short.lines,
            [
                "planted: a short between nets a and b at x=0 y=6",
                "DRC   FAIL     SHORT at x=0 y=6: one piece of metal touches nets a and b",
                "LVS   not run  the layout failed DRC",
                "ATPG  not run  the layout failed DRC",
                "caught: the planted short was found by DRC",
            ]
        );

        let open = plant(hero, Kind::Open).unwrap();
        assert!(open.caught);
        assert_eq!(
            open.lines,
            [
                "planted: a cut in net a at x=3 y=0",
                "DRC   FAIL     OPEN at x=3 y=0: net a is broken into separate pieces",
                "LVS   not run  the layout failed DRC",
                "ATPG  not run  the layout failed DRC",
                "caught: the planted open was found by DRC",
            ]
        );

        // Two of the formula's inputs crossed between the two NANDs: every
        // wire is legal, and the chip computes `(c&b)|~a`, wrong on row 100.
        // An `X` goes on each crossed pin.
        let swap = plant(hero, Kind::Swap).unwrap();
        assert_eq!(
            swap.lines,
            [
                "planted: nets a and c swapped at cell 0 (ND2) pin A and cell 1 (ND2) pin B",
                "DRC   pass     wiring rules: 0 violations",
                "LVS   FAIL     structural: cell 0 (ND2) pin A: expected net a, found net c\n               (functional: output out is 0 at a=1 b=0 c=0, should be 1)",
                "ATPG  not run  the layout failed LVS",
                "caught: the planted swap was found by LVS (structural and functional)",
            ]
        );
        assert_eq!(swap.marks, [(7, 5), (16, 7)]);

        let stuck = plant(hero, Kind::Stuck).unwrap();
        assert_eq!(
            stuck.lines,
            [
                "planted: net n3 (x=11 y=6) stuck at 0",
                "tests (a b c): 000 101 011 111",
                "test 1 of 4 (000): out should be 1, chip gives 1  ok",
                "test 2 of 4 (101): out should be 0, chip gives 1  FAIL",
                "test 3 of 4 (011): out should be 0, chip gives 1  FAIL",
                "test 4 of 4 (111): out should be 1, chip gives 1  ok",
                "DRC   pass     wiring rules: 0 violations",
                "LVS   pass     the drawn chip computes your formula (pins + 8/8 rows)",
                "ATPG  FAIL     test 2 of 4 (101): out should be 0, chip gives 1",
                "caught: the planted stuck wire n3/0 was found by the factory test",
            ]
        );
    }

    /// Every kind is caught on every example and on the full adder: no
    /// planted fault ever slips past the checks. Each of the 28 pairs has a
    /// site, so none is skipped; `no_site_is_a_clean_error` covers the
    /// formulas that have none.
    #[test]
    fn every_kind_is_caught_on_the_examples() {
        let mut formulas = crate::generate::EXAMPLES.to_vec();
        formulas.push("s = a^b^c; co = a&b | c&(a^b)");
        for src in formulas {
            for kind in KINDS {
                let p = plant(src, kind).unwrap_or_else(|e| panic!("{src} --break {kind}: {e}"));
                assert!(p.caught, "{src} --break {kind}: {:?}", p.lines);
            }
        }
    }

    /// The stuck line's tile is the stuck net's own, on each of 300 random
    /// draws that builds and has a stuck site (at least 150 do): the net the
    /// extractor finds under the `X` is the net the `planted:` line names.
    /// (The hero's tile is pinned as text by
    /// `hero_break_blocks_word_for_word`.) Without this, a tile computed from
    /// the wrong cell would still draw an `X` and print a plausible line.
    #[test]
    fn stuck_tile_is_on_the_stuck_net() {
        use crate::generate::{DEFAULT_SEED, case_seed, gen_design};
        let mut checked = 0;
        for i in 0..300u32 {
            let mut rng = crate::rng::Rng::new(case_seed(DEFAULT_SEED, u64::from(i)));
            let src = gen_design(&mut rng, 1 + i % 8);
            let p = match plant(&src, Kind::Stuck) {
                Ok(p) => p,
                // No site, or nothing to build: fine. A bug is not.
                Err(e) if e.exit_code() == 1 => continue,
                Err(e) => panic!("{src}: {e}"),
            };
            let under_x = net_at(&p.layout, p.marks[0]).map(|n| p.netlist.net_name(n));
            let named = p.lines[0].split(' ').nth(2).map(str::to_owned);
            assert_eq!(under_x, named, "{src}: {}", p.lines[0]);
            checked += 1;
        }
        assert!(checked >= 150, "only {checked} designs had a stuck site");
    }

    /// A formula with no site for a kind gets the clean error, not a panic
    /// or a fake fault.
    #[test]
    fn no_site_is_a_clean_error() {
        for (src, kind) in [("~a", Kind::Swap), ("a&a", Kind::Swap), ("~a", Kind::Short)] {
            assert_eq!(
                plant(src, kind),
                Err(Error::BreakNotApplicable { kind }),
                "{src} --break {kind}"
            );
        }
    }

    /// On a chip with two outputs, a `stuck` test row names the first output
    /// that differs, not just the first output. Every other `stuck` test is
    /// on one output, where both read the same, which is how mutation testing
    /// found this unpinned. On the half adder (`s` is bit 0, `co` bit 1):
    /// `co` stuck at 1 on row `a=1 b=0` changes only `co`, while `s` is 1 in
    /// both chips, so a line that confused "is 1" with "differs" would name
    /// `s`; `a` stuck at 0 on row `11` changes both, and the first is `s`.
    #[test]
    fn stuck_rows_name_the_first_output_that_differs() {
        let n = synth(&parse("s = a^b; co = a&b").unwrap()).unwrap();
        let co = n.outputs.iter().find(|(name, _)| name == "co").unwrap().1;
        let a = n.inputs.first().unwrap().1;
        let stuck = |net, stuck_at| Fault {
            site: FaultSite::Stem(net),
            stuck_at,
        };
        let (rows, first_fail) = stuck_rows(&n, &stuck(co, true), &[0b01]);
        assert_eq!(
            rows,
            ["test 1 of 1 (10): co should be 0, chip gives 1  FAIL"]
        );
        assert_eq!(
            first_fail.as_deref(),
            Some("test 1 of 1 (10): co should be 0, chip gives 1")
        );
        let (rows, _) = stuck_rows(&n, &stuck(a, false), &[0b11]);
        assert_eq!(
            rows,
            ["test 1 of 1 (11): s should be 0, chip gives 1  FAIL"]
        );
    }
}
