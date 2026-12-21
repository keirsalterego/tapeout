//! Unit tests for `synth.rs`. I keep them out of that file so it reads as
//! the synthesizer alone, top to bottom; as a child module they still
//! reach its private items through `use super::*`.

use super::*;

use crate::generate::{DEFAULT_SEED, EXAMPLES, case_seed, case_size, gen_expr};
use crate::parse::{Expr, eval, parse, vars};
use crate::rng::Rng;
use GateKind::{Inv, Nand2, Xor2};

/// Parses and synthesises `src`, failing the test on any error.
fn netlist(src: &str) -> Netlist {
    synth(&parse(src).unwrap()).unwrap()
}

/// Parses `src` and returns what synthesis says about it, error or not.
fn try_synth(src: &str) -> Result<Netlist, Error> {
    synth(&parse(src).unwrap())
}

/// One gate of an expected netlist, with nets written as plain numbers.
fn gate(kind: GateKind, inputs: &[usize], output: usize) -> Gate {
    Gate {
        kind,
        inputs: inputs.iter().map(|&net| NetId(net)).collect(),
        output: NetId(output),
    }
}

/// The first `(row, output)` where the netlist and the formula disagree,
/// or `None` if they agree on every row of every output.
///
/// The rows run over the formula's own inputs, not the netlist's, and
/// each is projected onto the netlist with [`project_row`]: that way an
/// input synthesis wrongly dropped is still set to 1 on half the rows,
/// where the formula notices it's missing.
fn first_mismatch(d: &Design, n: &Netlist) -> Option<(u32, usize)> {
    let names = d.inputs();
    (0..1u32 << names.len()).find_map(|row| {
        let bits = simulate(n, project_row(n, &names, row));
        d.outputs
            .iter()
            .enumerate()
            .find(|(k, (_, e))| (bits >> k & 1 == 1) != eval(e, &names, row))
            .map(|(k, _)| (row, k))
    })
}

/// Checks the invariants the module docs promise every later stage:
/// inputs are nets `0..n` in sorted name order, gate `i` drives net
/// `n + i`, every gate has its kind's arity and reads only earlier nets,
/// every output is driven by a gate, and `net_count` counts every net.
fn assert_invariants(n: &Netlist, context: &str) {
    let first_gate_net = n.inputs.len();
    for (i, (_, net)) in n.inputs.iter().enumerate() {
        assert_eq!(*net, NetId(i), "{context}");
    }
    assert!(n.inputs.windows(2).all(|w| w[0].0 < w[1].0), "{context}");
    for (i, g) in n.gates.iter().enumerate() {
        assert_eq!(g.output, NetId(first_gate_net + i), "{context}");
        assert_eq!(g.inputs.len(), g.kind.arity(), "{context}");
        assert!(g.inputs.iter().all(|net| *net < g.output), "{context}");
    }
    assert_eq!(n.net_count, first_gate_net + n.gates.len(), "{context}");
    let driven = |net: &NetId| (first_gate_net..n.net_count).contains(&net.0);
    assert!(n.outputs.iter().all(|(_, net)| driven(net)), "{context}");
}

/// The gate counts the dual-polarity DP must reach, and one formula just
/// past the 15-gate limit (16 gates, the count the `TooLarge` docs
/// quote). Each count is the cheapest NAND/NOR/XOR/INV tree for its
/// formula, so one gate too many means a polarity choice went wrong
/// somewhere.
#[test]
fn dp_gate_counts() {
    let cases = [
        ("(a&b)|~c", 2),
        ("~~a&b", 2),
        ("a&(a|b)", 3),
        ("a&b|a&c", 3),
        ("y = s&a | ~s&b", 4),
        ("a^b^c", 2),
        ("y = a&b | a&c | b&c", 6),
        ("a&~b|c^d", 5),
        ("a&b|c&d|a&c|b&d|a&d|b&c", 13),
    ];
    for (src, gates) in cases {
        assert_eq!(netlist(src).gates.len(), gates, "{src}");
    }
    assert_eq!(
        try_synth("a&b|c&d|a&c|b&d|a&d|b&c|a^d"),
        Err(Error::TooLarge { gates: 16 })
    );
}

/// The hero, `(a&b)|~c`, is exactly NAND(NAND(a, b), c): two gates where
/// one cell per operator would take five. Placement, routing and the book
/// all draw this netlist, so I pin every net, not just the count.
#[test]
fn and_or_inv_example() {
    let expected = Netlist {
        inputs: vec![
            ("a".into(), NetId(0)),
            ("b".into(), NetId(1)),
            ("c".into(), NetId(2)),
        ],
        outputs: vec![("out".into(), NetId(4))],
        gates: vec![gate(Nand2, &[0, 1], 3), gate(Nand2, &[3, 2], 4)],
        net_count: 5,
    };
    assert_eq!(netlist("(a&b)|~c"), expected);
}

/// The netlist computes the formula on every row, for an XOR, a NOR and
/// a 4-input mix of NAND, XOR and INV (the last two are also examples),
/// and for the six examples.
#[test]
fn preserves_function_examples() {
    for src in ["a^b", "~(a|b)", "a&~b|c^d"].into_iter().chain(EXAMPLES) {
        let n = netlist(src);
        assert_eq!(first_mismatch(&parse(src).unwrap(), &n), None, "{src}");
    }
}

/// Folding removes constants before any gate is chosen: `a & 0 | b` is
/// only the wire `b`, and in `a & 0 | b & c` the input `a` disappears
/// from the chip entirely.
#[test]
fn folds_constants() {
    assert_eq!(
        try_synth("a & 0 | b"),
        Err(Error::JustWire {
            output: None,
            input: "b".into(),
            simplified: true,
            quoted: true,
        })
    );
    let n = netlist("a & 0 | b & c");
    let names: Vec<_> = n.inputs.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["b", "c"]);
}

/// A formula that folds to a constant is refused, but synthesis finds
/// constants only by folding: `a | ~a` is always 1, and still becomes 2
/// real gates here. (The command line refuses it before synthesis, by its
/// truth table; that's `refuse_trivial`'s test.)
#[test]
fn rejects_constant() {
    assert_eq!(
        try_synth("1"),
        Err(Error::Constant {
            output: None,
            value: true,
            simplified: false,
        })
    );
    assert_eq!(netlist("a | ~a").gates.len(), 2);
}

/// Synthesis shares no gates, the first of the README's Known limits:
/// a subformula used twice is built twice, `~a` in `~a&b | ~a&c` and
/// `a^b` in the full adder (once in the sum's chain of two XORs, once
/// more in the carry: three XR2 cells).
#[test]
fn no_gate_sharing() {
    let count = |n: &Netlist, k: GateKind| n.gates.iter().filter(|g| g.kind == k).count();
    assert_eq!(count(&netlist("~a&b | ~a&c"), Inv), 2);
    assert_eq!(count(&netlist("s = a^b^c; co = a&b | c&(a^b)"), Xor2), 3);
}

/// `~~a` folds to `a` before the DP sees it, so `~~a & b` is the same
/// chip as `a & b`, gate for gate.
#[test]
fn double_negation() {
    assert_eq!(netlist("~~a & b").gates, netlist("a & b").gates);
}

/// A root that cancels down to a bare input is a wire, never a 0-gate
/// netlist whose output pin is an input pin. `~(a^1)` gets there through
/// two rules: `x^1 = ~x`, then `~~x = x`.
#[test]
fn double_negation_root_is_wire() {
    for (src, input) in [("~~a", "a"), ("~(a^1)", "a"), ("0|~~b", "b")] {
        let wire = Error::JustWire {
            output: None,
            input: input.into(),
            simplified: true,
            quoted: true,
        };
        assert_eq!(try_synth(src), Err(wire), "{src}");
    }
}

/// A bare name is not a simplified wire, and the text around it picks
/// the hint: `a` alone is the shell-quoting case, while `(a)`, `a;`,
/// ` a ` and `out = a` were quoted. None names an output the user didn't.
#[test]
fn bare_input_is_an_unsimplified_wire() {
    for src in ["a", "(a)", "a;", " a ", "out = a"] {
        let wire = Error::JustWire {
            output: None,
            input: "a".into(),
            simplified: false,
            quoted: src != "a",
        };
        assert_eq!(try_synth(src), Err(wire), "{src:?}");
    }
}

/// The error names the output whenever the user named it: a lone output
/// called `y`, and `out` too when it sits among others, where the default
/// name is just one of several.
#[test]
fn errors_name_a_named_output() {
    let wire = |output: &str| Error::JustWire {
        output: Some(output.into()),
        input: "a".into(),
        simplified: false,
        quoted: true,
    };
    assert_eq!(try_synth("y = a"), Err(wire("y")));
    assert_eq!(try_synth("out = a; y = a & b"), Err(wire("out")));
}

/// With two or more outputs, the error names the output at fault: here
/// the second one, `co`, behind a good first output `s`.
#[test]
fn named_outputs_name_the_culprit() {
    let a = || Box::new(Expr::Var("a".into()));
    let design = |second: Expr| Design {
        outputs: vec![("s".into(), Expr::Not(a())), ("co".into(), second)],
        bare_name: false,
    };
    let wire = synth(&design(Expr::Var("a".into())));
    let constant = synth(&design(Expr::And(a(), Box::new(Expr::Const(false)))));
    assert_eq!(
        wire,
        Err(Error::JustWire {
            output: Some("co".into()),
            input: "a".into(),
            simplified: false,
            quoted: true,
        })
    );
    assert_eq!(
        constant,
        Err(Error::Constant {
            output: Some("co".into()),
            value: false,
            simplified: true,
        })
    );
}

/// The XOR `neg` tie: `~(a^b)` costs 2 as XR2(a, INV(b)), as
/// XR2(INV(a), b), or as INV(XR2(a, b)). A direct gate beats the INV
/// fallback, and between the two direct forms the right operand is the
/// one inverted.
#[test]
fn xor_tie_inverts_right_operand() {
    let expected = [gate(Inv, &[1], 2), gate(Xor2, &[0, 2], 3)];
    assert_eq!(netlist("~(a^b)").gates, expected);
}

/// The XOR `pos` tie: `a^~b` costs 2 as XR2(a, INV(b)) or as
/// XR2(INV(a), b), and the rule keeps both operands as written.
#[test]
fn xor_tie_keeps_operands_positive() {
    let expected = [gate(Inv, &[1], 2), gate(Xor2, &[0, 2], 3)];
    assert_eq!(netlist("a^~b").gates, expected);
}

/// The XOR `neg` choice when it isn't a tie: in `~(~a^b)` inverting the
/// left operand is free (it is already `~a`), so the whole formula is
/// one XR2(a, b). Always inverting the right operand would cost 3.
#[test]
fn xor_inverts_whichever_operand_is_cheaper() {
    assert_eq!(netlist("~(~a^b)").gates, [gate(Xor2, &[0, 1], 2)]);
}

/// The limit is exactly [`MAX_GATES`]: `~(a&b|c&d|a&c|b&d|a&d|b&c|a^d)`
/// is 15 gates and accepted, and without its outer NOT it is 16 and
/// refused with that count.
#[test]
fn gate_limit_is_fifteen() {
    assert_eq!(netlist("~(a&b|c&d|a&c|b&d|a&d|b&c|a^d)").gates.len(), 15);
    assert_eq!(
        try_synth("a&b|c&d|a&c|b&d|a&d|b&c|a^d"),
        Err(Error::TooLarge { gates: 16 })
    );
}

/// Fifteen outputs of one gate each, the most outputs the gate limit
/// allows. Every output has its own bit in the word [`simulate`] and
/// [`simulate_with_fault`] return, and every bit is read: on every row,
/// each of the 15 bits matches its formula, and a fault on the last
/// gate changes the last bit on some row. With an 8-bit word, the
/// ninth to fifteenth outputs would have been silently dropped.
///
/// [`simulate_with_fault`]: crate::atpg::simulate_with_fault
#[test]
fn fifteen_outputs_each_keep_their_bit() {
    let pairs = ["a,b", "a,c", "a,d", "b,c", "b,d", "c,d"];
    let forms: Vec<String> = ["~({x}&{y})", "~({x}|{y})", "{x}^{y}"]
        .iter()
        .flat_map(|op| pairs.map(|p| op.replace("{x}", &p[..1]).replace("{y}", &p[2..])))
        .take(15)
        .collect();
    let src: Vec<String> = forms
        .iter()
        .enumerate()
        .map(|(k, f)| format!("o{k} = {f}"))
        .collect();
    let src = src.join("; ");
    let d = crate::parse::parse(&src).unwrap();
    let n = netlist(&src);
    assert_eq!((n.gates.len(), n.outputs.len()), (15, 15), "{src}");
    let names = d.inputs();
    for row in 0..16 {
        let bits = simulate(&n, project_row(&n, &names, row));
        for (k, (_, e)) in d.outputs.iter().enumerate() {
            let want = crate::parse::eval(e, &names, row);
            assert_eq!(bits >> k & 1 == 1, want, "output o{k} row {row:04b}");
        }
    }
    let last = crate::atpg::Fault {
        site: crate::atpg::FaultSite::Stem(n.gates[14].output),
        stuck_at: false,
    };
    assert!((0..16).any(|row| {
        crate::atpg::simulate_with_fault(&n, &last, row) >> 14 & 1 != simulate(&n, row) >> 14 & 1
    }));
}

/// Synthesis builds exactly the netlists the placement fixtures derive by
/// hand from the rules: the six examples in order, then the half adder and
/// both full adders. Two independent readings of the rules agreeing net
/// for net is what lets the layout tests use either; if they ever
/// disagree, one of us misread a tie rule.
#[test]
fn synth_matches_hand_fixtures() {
    use crate::parse::parse;
    use crate::place::fixtures;
    let single = [
        fixtures::hero(),
        fixtures::nor(),
        fixtures::mixed(),
        fixtures::folded(),
        fixtures::mux(),
        fixtures::majority(),
    ];
    for (src, hand) in EXAMPLES.iter().zip(single) {
        assert_eq!(netlist(src), hand, "{src}");
    }
    let multi = [
        ("s = a^b; co = a&b", fixtures::half_adder()),
        ("s = a^b^c; co = a&b | c&(a^b)", fixtures::adder6()),
        ("s = a^b^c; co = a&b | a&c | b&c", fixtures::adder8()),
    ];
    for (src, hand) in multi {
        assert_eq!(synth(&parse(src).unwrap()), Ok(hand), "{src}");
    }
}

/// Bit `k` of `simulate`'s answer is output `k`. I build the half adder's
/// design, `s = a^b; co = a&b`, by hand rather than parse it, so the
/// parser plays no part (synthesis still builds the netlist): on row 3
/// (a=1, b=1) only `co` is 1, on row 1 only `s` is. Each output also
/// gets its own driving gate (no sharing).
#[test]
fn two_output_simulate_bits() {
    let var = |name: &str| Box::new(Expr::Var(name.into()));
    let half_adder = Design {
        outputs: vec![
            ("s".into(), Expr::Xor(var("a"), var("b"))),
            ("co".into(), Expr::And(var("a"), var("b"))),
        ],
        bare_name: false,
    };
    let n = synth(&half_adder).unwrap();
    assert_ne!(n.outputs[0].1, n.outputs[1].1);
    assert_eq!(simulate(&n, 3), 0b10);
    assert_eq!(simulate(&n, 1), 0b01);
}

/// The property every later check rests on, over 500 generated formulas of
/// 1 to 8 operators (seeds and sizes as in the property tests): an
/// accepted design keeps the netlist invariants, computes its formula on
/// every row and has exactly as many gates as the DP priced it at (one
/// per gate or INV, nothing per wire; with no sharing they can't drift
/// apart), and a refused one really is the constant or the wire the
/// error names. A failure prints the seed and the formula, so the case can
/// be replayed.
#[test]
fn generated_formulas_keep_their_function() {
    const CASES: u64 = 500;
    let mut accepted = 0;
    for i in 0..CASES {
        let seed = case_seed(DEFAULT_SEED, i);
        let src = gen_expr(&mut Rng::new(seed), case_size(i, CASES));
        let context = format!("seed {seed:#x}, formula {src:?}");
        let d = parse(&src).unwrap();
        let e = &d.outputs[0].1;
        let names = vars(e);
        let rows = 0..1u32 << names.len();
        match synth(&d) {
            Ok(n) => {
                accepted += 1;
                assert_invariants(&n, &context);
                assert_eq!(first_mismatch(&d, &n), None, "{context}");
                assert_eq!(plan(&fold(e))[0].0, n.gates.len(), "{context}");
            }
            Err(Error::Constant { value, .. }) => {
                assert!(
                    rows.into_iter().all(|row| eval(e, &names, row) == value),
                    "{context}"
                );
            }
            Err(Error::JustWire { input, .. }) => {
                let wire = Expr::Var(input);
                let same = |row| eval(e, &names, row) == eval(&wire, &names, row);
                assert!(rows.into_iter().all(same), "{context}");
            }
            Err(Error::TooLarge { gates }) => assert!(gates > MAX_GATES, "{context}"),
            Err(other) => panic!("{context}: unexpected {other:?}"),
        }
    }
    // Guard against a vacuous pass: if synthesis refused nearly
    // everything, the function check above would prove nothing.
    assert!(accepted > CASES / 2, "only {accepted} of {CASES} accepted");
}

/// Each cell computes its textbook truth table, on all input
/// combinations. `simulate` (synthesis checks, LVS) and the scalar fault
/// simulator `simulate_with_fault` bottom out in `GateKind::eval`, so
/// this is their root of trust. The bit-parallel simulator that finds
/// ATPG's detect sets uses word operators of its own, and
/// `prop_fault_sim_matches_literal_injection` ties it back to this one.
#[test]
fn gate_kinds_compute_their_truth_tables() {
    for a in [false, true] {
        assert_eq!(GateKind::Inv.eval(&[a]), !a);
        for b in [false, true] {
            assert_eq!(GateKind::Nand2.eval(&[a, b]), !(a && b));
            assert_eq!(GateKind::Nor2.eval(&[a, b]), !(a || b));
            assert_eq!(GateKind::Xor2.eval(&[a, b]), a != b);
        }
    }
}

/// Net names follow three cases: input names, output names,
/// and `n<id>` for the internal wires. The netlist is the hero's,
/// `(a&b)|~c` = ND2(ND2(a, b), c), built by hand.
#[test]
fn net_names_follow_the_three_cases() {
    let hero = Netlist {
        inputs: vec![
            ("a".into(), NetId(0)),
            ("b".into(), NetId(1)),
            ("c".into(), NetId(2)),
        ],
        outputs: vec![("out".into(), NetId(4))],
        gates: vec![
            Gate {
                kind: GateKind::Nand2,
                inputs: vec![NetId(0), NetId(1)],
                output: NetId(3),
            },
            Gate {
                kind: GateKind::Nand2,
                inputs: vec![NetId(3), NetId(2)],
                output: NetId(4),
            },
        ],
        net_count: 5,
    };
    let names: Vec<_> = (0..5).map(|i| hero.net_name(NetId(i))).collect();
    assert_eq!(names, ["a", "b", "c", "n3", "out"]);
}

/// Labels and arities match the cell names used in the drawing, the key
/// line and every message.
#[test]
fn gate_labels_and_arity() {
    let kinds = [
        GateKind::Inv,
        GateKind::Nand2,
        GateKind::Nor2,
        GateKind::Xor2,
    ];
    let labels: Vec<_> = kinds.iter().map(|k| k.label()).collect();
    assert_eq!(labels, ["INV", "ND2", "NR2", "XR2"]);
    let arities: Vec<_> = kinds.iter().map(|k| k.arity()).collect();
    assert_eq!(arities, [1, 2, 2, 2]);
}

/// The oracle sees an input synthesis wrongly dropped. A netlist for
/// `~a & (b ^ c)` that forgot `a` (just XR2(b, c)) agrees with the formula
/// on every row where a = 0, so a check over only the netlist's own rows
/// would pass it. Walking the formula's rows catches it at a=1 b=1 c=0.
#[test]
fn dropped_live_input_is_caught() {
    let d = parse("~a & (b ^ c)").unwrap();
    let wrong = Netlist {
        inputs: vec![("b".into(), NetId(0)), ("c".into(), NetId(1))],
        outputs: vec![("out".into(), NetId(2))],
        gates: vec![Gate {
            kind: GateKind::Xor2,
            inputs: vec![NetId(0), NetId(1)],
            output: NetId(2),
        }],
        net_count: 3,
    };
    assert_eq!(first_mismatch(&d, &wrong), Some((0b011, 0)));
    assert_eq!(first_mismatch(&d, &synth(&d).unwrap()), None);
}
