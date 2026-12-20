//! LVS: checking that the drawn chip computes the formula.
//!
//! # What layout versus schematic is
//!
//! A layout can pass every wiring rule and still be the wrong circuit. DRC
//! (the design rules: no shorts, no breaks, no stray metal) only asks whether
//! the metal is well formed. It has no idea what the metal is for. A NAND
//! whose two inputs were wired to the wrong signals, with every wire clean
//! and every via covered, passes DRC without a murmur.
//!
//! So a chip team runs a second check before anything goes to the factory.
//! The **schematic** is the netlist the designers agreed on: these gates,
//! wired this way. The **layout** is the drawing the factory will build.
//! LVS (layout versus schematic) re-reads the drawing, rebuilds a netlist
//! from the drawn shapes alone, and compares that netlist with the
//! schematic. If the two match, the masks build the circuit that was meant.
//! If they don't, the report says which pin landed on the wrong wire.
//!
//! tapeout's schematic is the netlist synthesis built, and behind it the
//! formula itself. So my LVS compares the drawing with both, and says
//! whether the drawn chip computes the formula the user typed.
//!
//! # Why I rebuild the netlist from the metal
//!
//! The router was handed a netlist and drew wires for it. The easy check
//! would be to ask the router what it connected, and that check could never
//! fail: it would be the router vouching for itself. So [`lvs`] reads exactly
//! two things from the layout:
//!
//! - **The cells.** Each placed cell says which gate it is (`ND2`, `INV`,
//!   ...) and where its pins sit. A commercial extractor does the same thing
//!   when it recognises cell instances by their shapes.
//! - **The extraction.** [`crate::extract`] has already flood-filled the
//!   metal and told me which piece of metal (which **component**) every pin
//!   landed on. Every pin on one component is on one net, whatever anyone
//!   meant.
//!
//! From those two I build a fresh netlist: one gate per cell, with the cell's
//! kind, reading and driving the components its pins sit on. What I never
//! read are the net labels on the placement's pins, the nets the router was
//! told to connect. That is the line between the two checkers. DRC judges the
//! metal against those labels, so it answers "did the router draw what it
//! was asked to draw?". LVS ignores them, so it answers "is what got drawn
//! the formula?". `--break swap` lives in the gap between the two questions:
//! it exchanges two pin labels before routing, the router faithfully draws
//! the wrong circuit, DRC passes it, and only LVS objects.
//!
//! # Canonical renumbering
//!
//! Extraction numbers components in scan order, top to bottom and left to
//! right, which has nothing to do with the net numbers synthesis chose. To
//! compare the two netlists, and to name nets the same way in every message,
//! I renumber the components in the order synthesis numbers nets:
//!
//! 1. the component of each die input pin, in die-pin order (synthesis gives
//!    the inputs nets `0..k` in sorted name order, and placement puts the die
//!    input pins in that same order);
//! 2. the component of each cell's output pin `Y`, in cell order (synthesis
//!    gives gate `g` net `k + g`, and cell `g` implements gate `g`);
//! 3. anything left over, which only a broken layout has: a cell input on a
//!    piece of metal no input and no gate output reaches, or a die output cut
//!    off from its gate. These come after every real net, so they can never
//!    take a real net's number.
//!
//! A component that is already numbered keeps its number. On a correct
//! layout, step 1 and step 2 meet every component exactly once, and the
//! extracted netlist comes out **equal** to the synthesized one, field for
//! field: the same net ids, so the same display names, so the hero's first
//! NAND drives `n3` in both. The tests check exactly that equality on every
//! example, every fixture and 300 random netlists. It's the strongest form
//! of "LVS passes" I can state, and it's what lets ATPG (the next stage,
//! which works out the factory test) run on the extracted netlist without
//! anyone noticing the switch.
//!
//! # Two checks, because each one misses something
//!
//! **Structural** walks the pins and checks that the drawing connects them
//! the way the netlist does. I keep a map from netlist net to component and
//! fill it as I go: a pin whose net isn't in the map yet claims its
//! component; a pin whose net is already there must sit on that same
//! component. The map must also stay one-to-one, so two different nets can
//! never claim one piece of metal. I seed the map from **every die pin
//! first** (inputs, then outputs) and only then walk the cell pins in cell
//! order. Seeding from the die pins means the inputs and outputs, the nets
//! the user named, are pinned to their own metal before any cell is looked
//! at, so a mistake is always reported at the cell pin that is wrong, in
//! the user's names: `cell 0 (ND2) pin A: expected net a, found net b`. Had
//! I walked the cells first, cell 0's pin A would have claimed `b`'s metal
//! for `a`, and the report would land somewhere downstream, naming the
//! wrong pin.
//!
//! **Functional** runs the extracted netlist through [`simulate`] on every
//! row of the formula's truth table and compares each output with [`eval`]
//! of the formula. The rows run over every input the formula names,
//! including any the chip has no pin for, so an input that synthesis
//! dropped by mistake can't hide behind "a missing input reads as 0"
//! (`functional` explains how). With at most 4 inputs that's at most 16
//! rows, so this is a proof that the drawing computes the formula, not a
//! sample.
//!
//! Neither check is enough alone:
//!
//! - Swap the two inputs of a NAND and the function is unchanged, because a
//!   NAND doesn't care which input is which. The functional check passes. But
//!   the drawing is not the netlist that was asked for, and the same swap on
//!   a gate that does care would change the answer. Only the structural
//!   check sees it.
//! - The structural check compares the drawing with the netlist, and the
//!   netlist could itself be wrong for the formula (a synthesis bug). Only
//!   the functional check compares with the formula itself.
//!
//! When the structural check fails but the functional one passes, I say so
//! at the end of the message, because it changes what the failure means: the
//! chip still computes the formula, it just isn't wired the way the netlist
//! says. If the whole difference is one swapped pair of inputs on a symmetric
//! gate, the message names the gate kind (`NAND is symmetric`), which is the
//! entire explanation. When both fail, the functional failure follows the
//! structural one in brackets: the pin says where to look, the row says the
//! chip really computes something else. That's the pair `--break swap`
//! shows, with two inputs crossed between two gates.
//!
//! # Why DRC comes before LVS
//!
//! `signoff` in `lib.rs` runs DRC first and only then LVS, and that order is
//! not a matter of taste. A short makes two nets one piece of metal; LVS
//! would report it as `expected net b, found net a`, or as a wrong output on
//! some row, which is true and useless. DRC says which nets touch, and a
//! tile on the metal where they meet. An open is the same story.
//!
//! The order has a stronger consequence too. Once DRC passes, it has proved
//! that pins with the same placement label share a component and pins with
//! different labels never do. So the components are exactly the labels, and
//! the netlist LVS rebuilds is exactly the netlist the labels describe. No
//! edit to the metal can then make LVS fail: if the labels came from the
//! netlist, LVS passes. Through `signoff`, an LVS failure always means one of
//! two things, the labels themselves were wrong (the swap), or the netlist
//! doesn't compute the formula (a synthesis bug). A test enumerates every
//! single-link and single-via edit on two layouts to check that claim.
//!
//! # Where it sits
//!
//! LVS comes after DRC and before ATPG in the pipeline. It takes the design,
//! the synthesized netlist, the layout and its extraction, and hands the
//! extracted netlist to ATPG, so the factory test is computed on what was
//! drawn, not on what was meant. The two are equal whenever LVS passes, and
//! that is why the hand-off is safe.

use crate::error::Error;
use crate::extract::Extraction;
use crate::parse::{Design, bit, eval, row_count};
use crate::route::Layout;
use crate::synth::{Gate, GateKind, NetId, Netlist, project_row, simulate};

// ANCHOR: blind
/// True only in a tapeout built with `--features blind-lvs`: a checker
/// broken on purpose, whose structural half lets every pin through.
///
/// A self-check that has only ever been seen passing proves little, so this
/// is how anyone can break LVS and watch `tapeout verify` fail (README, "How
/// it is tested"). It's a compile-time switch rather than a flag because a
/// flag would ship a way to turn the checker off in every binary; no release
/// is built with the feature. The binary names itself in `--version` and in
/// its bug reports when it's set, so a copied blind binary can't pass for a
/// real one.
pub const BLIND: bool = cfg!(feature = "blind-lvs");

/// How every functional failure opens, on its own or in brackets after a
/// structural one. `--break` and the swap ranking read a verdict by it, so
/// the words that write the message are the words they look for. (`--break`
/// also starts a new line at ` (functional`, for any remark in brackets, and
/// names the half that failed by the word before the first `:`; the
/// word-for-word `--break` tests pin both.)
pub(crate) const FUNCTIONAL: &str = "functional: ";
// ANCHOR_END: blind

// ANCHOR: lvs
/// Rebuilds the netlist from the layout's metal and checks it against the
/// netlist synthesis built and the formula it came from.
///
/// `e` must be the extraction of `l`, and `l` the layout of `n` (placement
/// puts the die pins in `n`'s order, which is how die pins get their names).
/// With mismatched arguments the verdict means nothing, but it still never
/// panics: every lookup is checked.
///
/// On success it returns the extracted netlist, renumbered canonically (see
/// the module docs), which then equals `n` (in a `blind-lvs` build it only
/// computes the formula; see the end of this doc). Cost: O(pins²) for the
/// renumbering and the structural map (at most 36 pins), plus 2^inputs
/// simulations (at most 16) for the functional check.
///
/// # Errors
///
/// [`Error::Lvs`] with the first failure, as one line:
///
/// - `structural: cell 0 (ND2) pin A: expected net a, found net b`, with
///   ` (functional check passes: NAND is symmetric)` appended when the whole
///   difference is one cell's two inputs swapped, or ` (functional check
///   passes)` for any other structural failure that leaves the function
///   intact;
/// - `functional: output out is 0 at a=1 b=0 c=1, should be 1` when the
///   drawing is wired as the netlist says but the netlist doesn't compute
///   the formula;
/// - `functional: the drawn gates form a loop` when the metal wires a gate's
///   output back to its own input, through other gates or none, which a
///   swapped label can do. A gate in a loop has no value of its own (in
///   silicon it can hold either value, or oscillate), so the loop is
///   reported rather than simulated, even when no output depends on it.
///
/// When both checks fail, the structural failure comes first, because it
/// names a pin, which says where to look, and the functional one follows in
/// brackets, because it names a row, which says the chip is really wrong:
/// `structural: ... found net b (functional: output out is 0 at ...)`.
///
/// A tapeout built with `--features blind-lvs` ignores the structural half's
/// verdict ([`BLIND`]), so only a functional failure gets reported, and a
/// netlist it returns is only known to compute the formula, not to equal `n`.
pub fn lvs(d: &Design, n: &Netlist, l: &Layout, e: &Extraction) -> Result<Netlist, Error> {
    let ext = extracted(n, l, e);
    // The structural half's failure, if any; a blind build drops it.
    let pins = structural(n, &ext, l).err().filter(|_| !BLIND);
    match (pins, functional(d, &ext)) {
        (None, Ok(())) => Ok(ext),
        (None, Err(f)) => Err(Error::Lvs(f)),
        (Some(s), Err(f)) => Err(Error::Lvs(format!("{s} ({f})"))),
        (Some(s), Ok(())) => Err(Error::Lvs(format!(
            "{s} (functional check passes{})",
            symmetric(n, &ext)
        ))),
    }
}
// ANCHOR_END: lvs

// ANCHOR: extracted
/// The netlist the metal really builds: one gate per cell, wired to the
/// components its pins landed on, numbered canonically (module docs).
///
/// Input and output names come from `n` by position, because placement puts
/// the die pins in `n`'s order. Names are labels, like the text a designer
/// puts on a pin in a layout editor; the connections never come from `n`.
fn extracted(n: &Netlist, l: &Layout, e: &Extraction) -> Netlist {
    // A key for the piece of metal under each pin, in `extract::pins` order.
    // A pin with no metal under it gets a key of its own, past every
    // component id, so it is a one-pin net that equals nothing else: two bare
    // pins must never count as connected just because both have nothing.
    let mut keys = (0..).map(|i| {
        let c = e.pin_component.get(i).copied().flatten();
        NetId(c.unwrap_or(e.component_count + i))
    });
    let mut gates = Vec::new();
    for c in &l.placement.cells {
        let mut nets: Vec<NetId> = keys.by_ref().take(c.pins.len()).collect();
        // `Y` is always a cell's last pin. Placement never makes a cell with
        // no pins; if one turned up, it would drive nothing, so it is skipped.
        if let Some(output) = nets.pop() {
            gates.push(Gate {
                kind: c.kind,
                inputs: nets,
                output,
            });
        }
    }
    // `zip` takes from `n`'s list first and stops when it runs out, so the
    // inputs take exactly the next `n.inputs.len()` keys, and the outputs
    // the ones after.
    let mut inputs: Vec<(String, NetId)> = (n.inputs.iter().zip(keys.by_ref()))
        .map(|((name, _), key)| (name.clone(), key))
        .collect();
    let mut outputs: Vec<(String, NetId)> = (n.outputs.iter().zip(keys))
        .map(|((name, _), key)| (name.clone(), key))
        .collect();
    // ANCHOR: renumber
    // A key's canonical id is its position in `order`, the first time it is
    // met. Renumbering in the order of the module docs (die inputs, gate
    // outputs, then the leftovers) is just meeting the keys in that order.
    let mut order: Vec<NetId> = Vec::new();
    let mut id = |key: NetId| {
        let at = order.iter().position(|&k| k == key);
        NetId(at.unwrap_or_else(|| {
            order.push(key);
            order.len() - 1
        }))
    };
    for (_, net) in &mut inputs {
        *net = id(*net);
    }
    for g in &mut gates {
        g.output = id(g.output);
    }
    for net in gates.iter_mut().flat_map(|g| &mut g.inputs) {
        *net = id(*net);
    }
    for (_, net) in &mut outputs {
        *net = id(*net);
    }
    // ANCHOR_END: renumber
    Netlist {
        inputs,
        outputs,
        gates,
        net_count: order.len(),
    }
}
// ANCHOR_END: extracted

// ANCHOR: structural
/// The structural check: the die pins, then every cell pin in cell order,
/// must sit on the metal of the net `n` gives them, through a map from net to
/// component that stays one-to-one. `Err` holds the whole message.
///
/// The extracted netlist's ids stand in for components: canonical
/// renumbering gives every component exactly one id, so "same id" is "same
/// piece of metal". Gate kinds and the cell count aren't compared: placement
/// copies both from `n`, and no layout edit can change them.
fn structural(n: &Netlist, ext: &Netlist, l: &Layout) -> Result<(), String> {
    // Every (netlist net, component) pair claimed so far. A short list with
    // a linear search: at most 36 pins, so a map would cost more than it
    // saves, and the list reads both ways (net to metal, metal to net).
    let mut claimed: Vec<(NetId, NetId)> = Vec::new();
    // Each cell output's (net, metal). A pin can land on metal whose driver
    // comes later in the walk, so the error names that driver's net rather
    // than say nothing is connected. Die inputs need no entry: they're
    // claimed first, before any pin can land on their metal.
    let ys = n.gates.iter().zip(&ext.gates);
    let drivers: Vec<_> = ys.map(|(w, g)| (w.output, g.output)).collect();
    let mut check = |want: NetId, got: NetId| {
        let home = claimed.iter().find(|c| c.0 == want).map(|c| c.1);
        let owner = claimed.iter().find(|c| c.1 == got).map(|c| c.0);
        match (home, owner) {
            (Some(h), _) if h == got => Ok(()),
            (None, None) => {
                claimed.push((want, got));
                Ok(())
            }
            // Either the net already lives on other metal, or this metal
            // already belongs to another net. Name the net that owns it, or
            // failing that another net whose driver sits on it; with
            // neither, nothing walked so far claims this metal and no other
            // net drives it, and the message says the pin has no connection.
            _ => {
                let driver = drivers.iter().find(|d| d.1 == got && d.0 != want);
                let net = owner.or(driver.map(|d| d.0)).map(|m| n.net_name(m));
                let found = net.map_or("no connection to it".into(), |m| format!("net {m}"));
                Err(format!("expected net {}, found {found}", n.net_name(want)))
            }
        }
    };
    let ins = (n.inputs.iter().zip(&ext.inputs)).map(|pair| ("input", pair));
    let outs = (n.outputs.iter().zip(&ext.outputs)).map(|pair| ("output", pair));
    for (side, ((name, want), (_, got))) in ins.chain(outs) {
        check(*want, *got).map_err(|m| format!("structural: {side} {name}: {m}"))?;
    }
    let cells = l.placement.cells.iter().zip(n.gates.iter().zip(&ext.gates));
    for (i, (c, (want, got))) in cells.enumerate() {
        for (pin, (w, g)) in c.pin_names().iter().zip(pins(want).zip(pins(got))) {
            let label = c.kind.label();
            check(w, g).map_err(|m| format!("structural: cell {i} ({label}) pin {pin}: {m}"))?;
        }
    }
    Ok(())
}
// ANCHOR_END: structural

/// A gate's nets in pin order: its inputs (`A`, then `B`), then its output
/// `Y`, the order [`crate::place::Cell::pin_names`] names them in.
fn pins(g: &Gate) -> impl Iterator<Item = NetId> {
    g.inputs.iter().copied().chain([g.output])
}

// ANCHOR: functional
/// The functional check: on every row of the formula's truth table, each
/// output of the extracted netlist equals the formula's. `Err` holds the
/// whole message, for the first row (in row order) and the first output that
/// differ, or the loop line from [`in_order`].
///
/// The rows run over **every input the formula names**
/// ([`Design::inputs`]), not over the chip's die pins, and that choice is
/// the whole point. Folding can legitimately remove an input (`a & 0 | b &
/// c` has no pin for `a`), so the chip may have fewer inputs than the
/// formula. If I ran the rows over the chip's inputs and let [`eval`] read
/// the missing names as 0, an input that was dropped by mistake would read
/// as 0 too, and only the rows where it is 0 would ever be compared:
/// `~a & (b^c)` built as a lone `XR2(b, c)` would pass. Running over the
/// formula's inputs compares the rows where the dropped input is 1 as well.
/// A legitimately folded input still passes, because the formula's outputs
/// don't change with it, and a wrongly dropped one fails on the first row
/// where it matters.
///
/// For each formula row, [`project_row`] builds the chip's row from it: the
/// chip's input `i` takes the bit of the formula input with the same name.
/// The message's row leaves out an input with no die pin that doesn't
/// change the failing output on that row, so it never names an input
/// folding removed; an input the chip lost by mistake stays in when it
/// matters on that row.
/// `verify`'s check 0 runs this same walk on the synthesised netlist.
/// Outputs past the eighth have no bit in [`simulate`]'s `u8`, and
/// synthesis never makes one.
pub(crate) fn functional(d: &Design, ext: &Netlist) -> Result<(), String> {
    debug_assert!(d.outputs.len() <= crate::synth::MAX_GATES);
    let ext = &in_order(ext)?;
    let names = d.inputs();
    // Rows 0 to 2^k - 1. `row_count` is `None` only past 31 inputs, where a
    // `u32` can't number the rows; `parse` stops at 4, so that never happens.
    for row in 0..row_count(names.len()).unwrap_or(0) {
        let drawn = simulate(ext, project_row(ext, &names, row));
        for (j, (output, e)) in d.outputs.iter().enumerate().take(u8::BITS as usize) {
            let (layout, formula) = (drawn >> j & 1, u8::from(eval(e, &names, row)));
            if layout != formula {
                // The row names the die's inputs and any input this output
                // depends on here: one folding removed has no pin and
                // changes nothing, and one the chip lost by mistake shows
                // when it changes this output on this row.
                let pin = |name: &String| ext.inputs.iter().any(|(n, _)| n == name);
                let live = |i| eval(e, &names, row ^ (1u32 << i)) != (formula == 1);
                let at: Vec<String> = (names.iter().enumerate())
                    .filter(|&(i, name)| pin(name) || live(i))
                    .map(|(i, name)| format!("{name}={}", u8::from(bit(row, i))))
                    .collect();
                return Err(format!(
                    "{FUNCTIONAL}output {output} is {layout} at {}, should be {formula}",
                    at.join(" ")
                ));
            }
        }
    }
    Ok(())
}
// ANCHOR_END: functional

// ANCHOR: in_order
/// `ext` with its gates in an order [`simulate`] can evaluate in one pass:
/// each gate after every gate that drives one of its inputs. Synthesis
/// already emits that order, and the first-ready pick keeps it unchanged. A
/// layout whose labels were swapped before routing can wire a cell to a
/// later cell's output, which a pass in cell order would read before it was
/// computed, or around to its own output, which no order evaluates. A loop
/// is a functional failure of its own, whether or not an output depends on
/// it: the drawing is no longer logic that settles to one value per row.
/// (`a_dead_loop_is_reported_though_the_outputs_are_right` shows one that
/// drives nothing.)
pub(crate) fn in_order(ext: &Netlist) -> Result<Netlist, String> {
    let mut sorted = ext.clone();
    let mut left = std::mem::take(&mut sorted.gates);
    while !left.is_empty() {
        let fed = |g: &Gate| (g.inputs.iter()).any(|i| left.iter().any(|h| h.output == *i));
        let next = left.iter().position(|g| !fed(g));
        let looped = || format!("{FUNCTIONAL}the drawn gates form a loop");
        let gate = left.remove(next.ok_or_else(looped)?);
        sorted.gates.push(gate);
    }
    Ok(sorted)
}
// ANCHOR_END: in_order

// ANCHOR: symmetric
/// The tail of the "functional check passes" suffix: `: NAND is symmetric`
/// (or `NOR`, `XOR`) when the whole difference between the extracted netlist
/// and `n` is one cell's two inputs swapped, else nothing.
///
/// I test "the whole difference" literally: find the first gate that
/// differs, swap its inputs back, and compare the netlists entire. Any second
/// difference, anywhere, makes them unequal. This is only called once the
/// functional check has passed, and a swap on these three kinds always
/// leaves the function as it was, so the suffix never contradicts itself.
fn symmetric(n: &Netlist, ext: &Netlist) -> &'static str {
    let mut fixed = ext.clone();
    let differs = n.gates.iter().zip(&ext.gates).position(|(a, b)| a != b);
    let Some(gate) = differs.and_then(|g| fixed.gates.get_mut(g)) else {
        return "";
    };
    gate.inputs.reverse();
    let kind = gate.kind;
    if fixed != *n {
        return "";
    }
    match kind {
        GateKind::Nand2 => ": NAND is symmetric",
        GateKind::Nor2 => ": NOR is symmetric",
        GateKind::Xor2 => ": XOR is symmetric",
        // Reversing one input changes nothing, so an inverter that differs
        // still differs and the function returned above; this arm is here
        // only because the match names every kind.
        GateKind::Inv => "",
    }
}
// ANCHOR_END: symmetric

// The negative tests: layouts that are wrong in a known way, and the exact
// line LVS gives for each.
#[cfg(test)]
mod negative;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corrupt::{Edit, apply, short_edits};
    use crate::extract::extract;
    use crate::generate::DEFAULT_SEED;
    use crate::parse::{Expr, parse};
    use crate::place::fixtures;
    use crate::rng::Rng;
    use crate::route::Layer;
    use crate::synth::synth;
    use crate::{layout, signoff};

    /// Parses and synthesises `src`, which may hold several outputs.
    pub(super) fn built(src: &str) -> (Design, Netlist) {
        let d = parse(src).unwrap();
        let n = synth(&d).unwrap();
        (d, n)
    }

    /// The formula a netlist computes, written back as a design: each output
    /// expanded gate by gate into NOT, AND, OR and XOR. It gives the
    /// functional check something to compare with for netlists that never
    /// came from a formula (the fixtures and the random ones). [`eval`] reads
    /// the result and [`simulate`] reads the netlist, two evaluators that
    /// share only the row numbering ([`bit`]), so agreement still means
    /// something.
    fn design_of(n: &Netlist) -> Design {
        fn expr(n: &Netlist, net: NetId) -> Expr {
            if let Some((name, _)) = n.inputs.iter().find(|(_, id)| *id == net) {
                return Expr::Var(name.clone());
            }
            let g = n.gates.iter().find(|g| g.output == net).unwrap();
            let arg = |k: usize| Box::new(expr(n, g.inputs[k]));
            match g.kind {
                GateKind::Inv => Expr::Not(arg(0)),
                GateKind::Nand2 => Expr::Not(Box::new(Expr::And(arg(0), arg(1)))),
                GateKind::Nor2 => Expr::Not(Box::new(Expr::Or(arg(0), arg(1)))),
                GateKind::Xor2 => Expr::Xor(arg(0), arg(1)),
            }
        }
        let outputs = (n.outputs.iter()).map(|(name, net)| (name.clone(), expr(n, *net)));
        Design {
            outputs: outputs.collect(),
            bare_name: false,
        }
    }

    /// Every fixture (the examples' hand-derived netlists, the half adder
    /// and both full adders) and 300 random netlists: one or two outputs
    /// (synthesis allows up to 8), every gate kind, inputs that fan out. On
    /// each, the extracted netlist is the one that was laid out, field for
    /// field: canonical renumbering lands every net on its synthesis number.
    #[test]
    fn extracted_netlist_equals_the_netlist_laid_out() {
        let mut rng = Rng::new(DEFAULT_SEED);
        let mut netlists = fixtures::all();
        netlists.extend((0..300).map(|_| fixtures::random(&mut rng)));
        for n in &netlists {
            let ext = signoff(&design_of(n), n, &layout(n));
            assert_eq!(ext.as_ref(), Ok(n), "{n:?}");
        }
    }

    /// The half adder, `s = a^b; co = a&b`, passes with both outputs
    /// compared on every row, and its extracted netlist names both.
    #[test]
    fn lvs_two_outputs() {
        let (d, n) = built("s = a^b; co = a&b");
        assert_eq!(n, fixtures::half_adder());
        let ext = signoff(&d, &n, &layout(&n)).unwrap();
        assert_eq!(ext, n);
        assert_eq!(ext.net_name(NetId(4)), "co");
    }

    /// The functional half compares all eight outputs, not seven. A layout
    /// whose eighth output is wrong fails the structural half first, so
    /// only a direct call shows that `functional` reaches it: the H50 code
    /// review cut the eighth off its loop and every other test passed.
    #[test]
    fn functional_checks_the_eighth_output() {
        let eight = "p=~a; q=~b; r=~c; s=~d; t=~(a&b); u=~(a|b); v=a^b; w=~(c&d)";
        let (d, n) = built(eight);
        assert_eq!(n.gates.len(), 8);
        assert_eq!(functional(&d, &n), Ok(()));
        let (_, wrong) = built(&eight.replace("~(c&d)", "~(c|d)"));
        let msg = functional(&d, &wrong).unwrap_err();
        assert!(msg.starts_with("functional: output w is "), "{msg}");
    }

    /// The structural half checks the die's inputs before its outputs, and
    /// that order decides which pin the message names when both are wrong.
    /// Here input `b` sits on `a`'s net and output `co` on `s`'s: the input
    /// is named. The H50 code review found nothing pinned this order.
    #[test]
    fn structural_names_a_wrong_input_before_a_wrong_output() {
        let (_, n) = built("s = a^b; co = a&b");
        let mut ext = n.clone();
        ext.inputs[1].1 = ext.inputs[0].1;
        ext.outputs[1].1 = ext.outputs[0].1;
        let msg = structural(&n, &ext, &layout(&n)).unwrap_err();
        assert!(msg.starts_with("structural: input b: "), "{msg}");
    }

    /// With the `--break short` bridge, `signoff` reports DRC and never gets to
    /// LVS. LVS alone would have objected too, but with a line that says only
    /// that input `b` sits on `a`'s metal; DRC's SHORT names both nets, at the
    /// bridge where they touch. That difference is why DRC goes first. The
    /// functional check fails as well (`a` and `b` are one wire now), so the
    /// line has no "functional check passes" suffix.
    #[test]
    fn signoff_runs_drc_before_lvs() {
        let (d, n) = built("(a&b)|~c");
        let mut l = layout(&n);
        for edit in short_edits(&l).unwrap().0 {
            apply(&mut l, &edit);
        }
        assert!(matches!(signoff(&d, &n, &l), Err(Error::Drc(v)) if !v.is_empty()));
        assert_eq!(
            lvs(&d, &n, &l, &extract(&l)),
            Err(Error::Lvs(
                "structural: input b: expected net b, found net a (functional: output out is 1 at a=0 b=1 c=1, should be 0)".into()
            ))
        );
    }

    /// No single edit to the metal passes DRC and fails LVS, on the hero and
    /// on the mux (where `s` fans out to two cells): every link added or
    /// removed on either layer and every via drilled or removed, on every
    /// tile. Each edit either trips DRC or leaves the extracted netlist
    /// equal to the synthesised one. Some edits really do pass (a wire
    /// extended one tile past a corner, still on its own net), so the test
    /// isn't vacuous.
    ///
    /// This is the module docs' claim made concrete: once DRC passes, the
    /// components are exactly the placement's labels, so the LVS errors are
    /// reachable only by wrong labels (the swap) or a wrong netlist.
    #[test]
    fn drc_clean_edits_never_fail_lvs() {
        for src in ["(a&b)|~c", "y = s&a | ~s&b"] {
            let (d, n) = built(src);
            let clean = layout(&n);
            let w = clean.grid.width();
            let link = |x, y, layer, add| Edit::Link { x, y, layer, add };
            let mut harmless = 0;
            for (i, add) in (0..w * clean.grid.height()).flat_map(|i| [(i, true), (i, false)]) {
                let (x, y) = (i % w, i / w);
                let via = Edit::Via { x, y, add };
                for edit in [link(x, y, Layer::M1, add), link(x, y, Layer::M2, add), via] {
                    let mut l = clean.clone();
                    apply(&mut l, &edit);
                    match signoff(&d, &n, &l) {
                        Err(Error::Drc(_)) => {}
                        // An edit that changed nothing (a link that was
                        // already there) proves nothing, so only real
                        // changes count towards "some edits pass".
                        Ok(ext) if ext == n => harmless += usize::from(l != clean),
                        other => panic!("{src}: {edit:?} gave {other:?}"),
                    }
                }
            }
            assert!(harmless > 0, "{src}: no edit passed DRC");
        }
    }
}
