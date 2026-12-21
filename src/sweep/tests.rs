//! Unit tests for `sweep.rs`. I keep them out of that file so it reads as
//! the corruption sweep alone, top to bottom; as a child module they still
//! reach its private items through `use super::*`.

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
        (184, 8845, [1007, 717, 4835, 0, 0, 0], 15404),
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
