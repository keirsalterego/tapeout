//! Unit tests for `lvs.rs`. I keep them out of that file so it reads as
//! the LVS check alone, top to bottom; as a child module they still
//! reach its private items through `use super::*`.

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
/// (synthesis allows up to 15), every gate kind, inputs that fan out. On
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

/// The functional half compares all fifteen outputs, the most the gate
/// limit allows, not fourteen. A layout whose last output is wrong fails
/// the structural half first, so only a direct call shows that
/// `functional` reaches it: the H50 code review cut the last output off
/// its loop (then the eighth) and every other test passed.
#[test]
fn functional_checks_the_last_output() {
    let all = "p=~a; q=~b; r=~c; s=~d; t=~(a&b); u=~(a|b); v=a^b; x=~(c|d); \
               y=c^d; z=~(a&c); o1=~(b|d); o2=a^c; o3=~(a|c); o4=b^d; w=~(c&d)";
    let (d, n) = built(all);
    assert_eq!(n.gates.len(), 15);
    assert_eq!(functional(&d, &n), Ok(()));
    let (_, wrong) = built(&all.replace("w=~(c&d)", "w=~(c|d)"));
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
