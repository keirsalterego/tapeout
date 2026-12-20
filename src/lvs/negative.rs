//! The negative tests: layouts that are wrong in a known way, and the exact
//! line LVS gives for each.
//!
//! Two kinds of damage reach LVS. A relabelled placement (`--break swap`,
//! through [`layout_with`]) is drawn perfectly by the router, passes DRC, and
//! is LVS's to catch: that's the path a user can see. Damage to the metal
//! (through [`apply`]) never gets past DRC to LVS inside `signoff`; the
//! module docs explain why, and `drc_clean_edits_never_fail_lvs` checks it.
//! So the metal-edit cases here call [`lvs`] on its own, to pin down what
//! each of its error lines says when it does run on a broken layout.

use super::tests::built;
use super::*;
use crate::corrupt::fixtures::wire;
use crate::corrupt::{Edit, apply, open_edit, swap_edit};
use crate::drc::drc;
use crate::extract::extract;
use crate::parse::parse;
use crate::place::Placement;
use crate::route::Layer;
use crate::{layout, layout_with, signoff};

/// LVS's line for `src` laid out after `edit` changed the placement, through
/// `signoff`, so DRC has passed first whenever this returns an LVS line.
fn relabelled(src: &str, edit: impl Fn(&mut Placement)) -> Result<Netlist, Error> {
    let (d, n) = built(src);
    let l = layout_with(&n, edit);
    signoff(&d, &n, &l)
}

/// The symmetric swap on the hero (`swap_edit`, what `--break swap` planted
/// before it crossed wires between cells) exchanges the nets of cell 0's
/// pins A and B before routing. The geometry is legal, so DRC passes, and LVS
/// names the first pin that is wrong, in the user's names, with the exact
/// line. A NAND doesn't care which input is which, so the chip still
/// computes the formula, and the message says so.
#[test]
fn swapped_pins_caught() {
    let (_, n) = built("(a&b)|~c");
    let (cell, swap) = swap_edit(&n).unwrap();
    assert_eq!(cell, 0);
    let l = layout_with(&n, &swap);
    assert_eq!(drc(&l, &n, &extract(&l)), []);
    assert_eq!(
        relabelled("(a&b)|~c", swap),
        Err(Error::Lvs(
            "structural: cell 0 (ND2) pin A: expected net a, found net b \
             (functional check passes: NAND is symmetric)"
                .into()
        ))
    );
}

/// The hero's layout checked against a different formula,
/// `(a|b)|~c`. Every pin is where the netlist puts it, so the structural
/// check passes, and only the functional check can see that the netlist
/// doesn't compute this formula: on row a=1 b=0 c=1 the chip gives 0 and
/// the formula 1. That's LVS's functional line, word for word.
#[test]
fn functional_mismatch_caught() {
    let (_, n) = built("(a&b)|~c");
    let other = parse("(a|b)|~c").unwrap();
    assert_eq!(
        signoff(&other, &n, &layout(&n)),
        Err(Error::Lvs(
            "functional: output out is 0 at a=1 b=0 c=1, should be 1".into()
        ))
    );
}

/// A netlist that lost a live input: `~a & (b^c)` built as a lone
/// `XR2(b, c)`, laid out and checked against the formula. The chip has no
/// pin for `a`, and on every row where `a` is 0 it agrees with the formula,
/// so a check whose rows ran over the chip's own inputs (reading `a` as 0)
/// would pass it. The rows run over the formula's inputs, so the first row
/// with `a` = 1 where the XOR is 1 catches it. Every pin is where this
/// netlist puts it, so it's the functional check that fires.
#[test]
fn missing_live_input_caught() {
    let d = parse("~a & (b^c)").unwrap();
    let n = crate::place::fixtures::netlist("b c", "XR2 0 1", "out 2");
    assert_eq!(
        signoff(&d, &n, &layout(&n)),
        Err(Error::Lvs(
            "functional: output out is 1 at a=1 b=1 c=0, should be 0".into()
        ))
    );
}

/// A loop through more than one gate is found too, not just a gate that
/// reads its own output. `a^d|b` is built as `XR2(a, d)` into `n3`,
/// `NR2(n3, b)` into `n4`, and `INV(n4)` into `out`. Trading cell 0's pin A
/// (`a`) for cell 2's (`n4`) makes the XOR read the NOR's output while the
/// NOR still reads the XOR's: a loop through two gates, neither ready
/// first. A check that looked only for a gate reading itself would miss it
/// (code panel H35, C35-2).
#[test]
fn a_loop_through_several_gates_is_found() {
    let swap = |p: &mut Placement| {
        let (a, n4) = (p.cells[0].pins[0].net, p.cells[2].pins[0].net);
        p.cells[0].pins[0].net = n4;
        p.cells[2].pins[0].net = a;
    };
    assert_eq!(
        relabelled("a^d|b", swap),
        Err(Error::Lvs(
            "structural: cell 0 (XR2) pin A: expected net a, found net n4 \
             (functional: the drawn gates form a loop)"
                .into()
        ))
    );
}

/// A loop no output depends on is still reported, and that is all the
/// message claims. In `a|(a^b)`, trading the XOR's pin B (`b`) for the
/// NOR's pin B (`n2`, the XOR's output) makes the XOR read itself and drive
/// nothing, while the NOR now reads `b`: the outputs compute `a|b`, which
/// is the formula on every row. The loop is reported anyway, because a gate
/// that reads its own output has no value of its own, and the structural
/// half fails the chip regardless. The second half checks that the outputs
/// really are right without the loop, so no comment here can drift back to
/// claiming a loop leaves every row without an answer. Found by the H35
/// hostile review, which saw every loop a swap makes turn out like this one.
#[test]
fn a_dead_loop_is_reported_though_the_outputs_are_right() {
    let swap = |p: &mut Placement| {
        let (b, n2) = (p.cells[0].pins[1].net, p.cells[1].pins[1].net);
        p.cells[0].pins[1].net = n2;
        p.cells[1].pins[1].net = b;
    };
    assert_eq!(
        relabelled("a|(a^b)", swap),
        Err(Error::Lvs(
            "structural: cell 0 (XR2) pin B: expected net b, found net n2 \
             (functional: the drawn gates form a loop)"
                .into()
        ))
    );
    let (d, mut n) = built("a|(a^b)");
    n.gates[1].inputs[1] = n.inputs[1].1;
    n.gates.remove(0);
    assert_eq!(functional(&d, &n), Ok(()));
}

/// A row names the die's inputs and any input that matters to the failing
/// output there, but not one folding removed: `c` in `a&b | c&0` has no pin
/// and changes nothing, so printing `c=0` would name a pin the die lacks.
/// An input the chip lost by mistake does matter, so its row keeps it, in
/// any position: `missing_live_input_caught` above loses the first input,
/// and the second case here loses the last. Found by the H31 hostile review
/// on `--break swap` of `y = a&b | c&0; z = a|b`.
#[test]
fn a_folded_input_stays_out_of_the_row() {
    let n = crate::place::fixtures::netlist("a b", "XR2 0 1", "out 2");
    for (src, row) in [("a&b | c&0", "a=1 b=0"), ("(a^b) & ~c", "a=1 b=0 c=1")] {
        assert_eq!(
            signoff(&parse(src).unwrap(), &n, &layout(&n)),
            Err(Error::Lvs(format!(
                "functional: output out is 1 at {row}, should be 0"
            )))
        );
    }
}

/// The suffix names the swapped cell's kind for every two-input kind, not
/// just NAND: NOR on `~(a|b)` and XOR on `a^b`.
#[test]
fn swap_names_the_symmetric_gate() {
    for (src, label, word) in [("~(a|b)", "NR2", "NOR"), ("a^b", "XR2", "XOR")] {
        let (_, n) = built(src);
        let (_, swap) = swap_edit(&n).unwrap();
        assert_eq!(
            relabelled(src, swap),
            Err(Error::Lvs(format!(
                "structural: cell 0 ({label}) pin A: expected net a, found net b \
                 (functional check passes: {word} is symmetric)"
            )))
        );
    }
}

/// Two swaps at once on the mux, on cells 0 and 2 (both NANDs). The chip
/// still computes the formula, but no single swap explains the difference,
/// so the suffix says only that the functional check passes. Cell 0 is
/// `ND2(s, a)`, so its pin A expects `s` and now sits on `a`.
#[test]
fn two_swaps_still_compute_the_formula() {
    let swap_both = |p: &mut Placement| {
        for c in [0, 2] {
            let [a, b, _] = &mut p.cells[c].pins[..] else {
                panic!("cell {c} is not a two-input cell");
            };
            std::mem::swap(&mut a.net, &mut b.net);
        }
    };
    assert_eq!(
        relabelled("y = s&a | ~s&b", swap_both),
        Err(Error::Lvs(
            "structural: cell 0 (ND2) pin A: expected net s, found net a \
             (functional check passes)"
                .into()
        ))
    );
}

/// The `--break open` cut on the hero, given to LVS alone: cell 0's pin A
/// now sits on a piece of metal that no die pin and no earlier cell pin
/// reaches, so it is on no net at all. The A input floats, the NAND reads
/// it as 0, and the chip computes `~c` alone, so there is no suffix.
#[test]
fn lvs_alone_catches_an_open() {
    let (d, n) = built("(a&b)|~c");
    let mut l = layout(&n);
    let (cut, _) = open_edit(&l).unwrap();
    apply(&mut l, &cut);
    assert_eq!(
        lvs(&d, &n, &l, &extract(&l)),
        Err(Error::Lvs(
            "structural: cell 0 (ND2) pin A: expected net a, found no connection to it (functional: output out is 0 at a=1 b=1 c=1, should be 1)".into()
        ))
    );
}

/// The two die outputs of the half adder bridged on the east edge (M2 down
/// the last column, a via on each output pin: the `--break short` bridge,
/// mirrored), given to LVS alone. The outputs are seeded before any cell, so
/// the second one is caught at the die pin, in the output's own name.
#[test]
fn shorted_outputs_name_the_output_pin() {
    let (d, n) = built("s = a^b; co = a&b");
    let mut l = layout(&n);
    let [s, co] = [l.placement.io[2], l.placement.io[3]];
    let x = s.x;
    wire(&mut l, &[(x, s.y), (x, co.y)]);
    for y in [s.y, co.y] {
        apply(&mut l, &Edit::Via { x, y, add: true });
    }
    assert_eq!(
        lvs(&d, &n, &l, &extract(&l)),
        Err(Error::Lvs(
            "structural: output co: expected net co, found net s (functional: output s is 0 at a=1 b=0, should be 1)".into()
        ))
    );
}

/// Two pins with no metal under them are two separate one-pin nets, apart
/// from each other and from every real piece of metal. The first pin in
/// pin order (cell 0's `A`) is the one that matters: a key built as
/// `component_count * i` instead of `component_count + i` would give it
/// key 0, the id of the first piece of metal in scan order, which on the
/// hero is net `a`'s wire, so LVS would call the pin connected to the very
/// net it was cut off from. The other bare pin is input `c`'s, on a
/// different net, so `a`'s wire still reaches its die pin.
#[test]
fn bare_pins_are_separate_nets() {
    let (_, n) = built("(a&b)|~c");
    let mut l = layout(&n);
    // Each pin is entered on M1 from one side: cell 0's `A` from the west,
    // the die input `c` from the east. Cutting that one link, through
    // `apply` like every other test edit, leaves the pin tile bare.
    let (pin, die) = (l.placement.cells[0].pins[0], l.placement.io[2]);
    for (x, y) in [(pin.x - 1, pin.y), (die.x, die.y)] {
        let cut = Edit::Link {
            x,
            y,
            layer: Layer::M1,
            add: false,
        };
        apply(&mut l, &cut);
    }
    for p in [pin, die] {
        let t = l.grid.at(p.x, p.y).unwrap();
        assert_eq!(
            (t.m1, t.m2, t.via),
            (0, 0, false),
            "pin at x={} y={}",
            p.x,
            p.y
        );
    }
    let ext = extracted(&n, &l, &extract(&l));
    // The extracted netlist renumbers its nets, so I check connectivity, not
    // ids: each bare pin's net turns up exactly once in the whole netlist,
    // which means no other pin, cell or die, is on it.
    let uses = |net: NetId| {
        let cells = ext
            .gates
            .iter()
            .flat_map(|g| g.inputs.iter().chain([&g.output]));
        let die = ext.inputs.iter().chain(&ext.outputs).map(|(_, id)| id);
        cells.chain(die).filter(|&&id| id == net).count()
    };
    let (pin_a, input_c) = (ext.gates[0].inputs[0], ext.inputs[2].1);
    assert_ne!(pin_a, input_c);
    assert_eq!((uses(pin_a), uses(input_c)), (1, 1));
}

/// The functional check compares every output, not just the first. The half
/// adder's layout is a faithful drawing of its netlist, so the structural
/// half passes; checked against a design whose carry is `a|b` instead of
/// `a&b`, the sum still agrees on every row and the carry is wrong at
/// `a=1 b=0`. A check that looked only at the first output would pass it:
/// every other two-output case here fails on `s`, the first.
#[test]
fn functional_checks_every_output() {
    let (_, n) = built("s = a^b; co = a&b");
    let wrong = parse("s = a^b; co = a|b").unwrap();
    assert_eq!(
        signoff(&wrong, &n, &layout(&n)),
        Err(Error::Lvs(
            "functional: output co is 0 at a=1 b=0, should be 1".into()
        ))
    );
}

/// The functional check starts at row 0, all inputs low. `a&~a&b` is a
/// chip that is always 0, and `~(a|b)` is 1 only at row 0, so that's the
/// one row where they differ. Every other functional failure here is on a
/// later row, so a walk that began at row 1 would pass them all and pass
/// this chip as well.
#[test]
fn functional_checks_row_zero() {
    let (_, n) = built("a&~a&b");
    let wrong = parse("~(a|b)").unwrap();
    assert_eq!(
        signoff(&wrong, &n, &layout(&n)),
        Err(Error::Lvs(
            "functional: output out is 0 at a=0 b=0, should be 1".into()
        ))
    );
}

/// A swap can wire a gate's output back into its own input. On the hero,
/// cell 0's pin A trades its `a` for cell 1's `n3`, which is cell 0's own
/// output, so cell 0 now reads itself: a loop, which no order of the gates
/// evaluates. The functional half says so rather than simulate the loop
/// once and report whatever value fell out. The structural half names the net the pin landed on, `n3`,
/// even though cell 0's output pin, the driver of that metal, comes later
/// in the walk than pin A.
#[test]
fn a_loop_is_its_own_functional_failure() {
    let swap = |p: &mut Placement| {
        let (a, n3) = (p.cells[0].pins[0].net, p.cells[1].pins[0].net);
        p.cells[0].pins[0].net = n3;
        p.cells[1].pins[0].net = a;
    };
    assert_eq!(
        relabelled("(a&b)|~c", swap),
        Err(Error::Lvs(
            "structural: cell 0 (ND2) pin A: expected net a, found net n3 \
             (functional: the drawn gates form a loop)"
                .into()
        ))
    );
}
