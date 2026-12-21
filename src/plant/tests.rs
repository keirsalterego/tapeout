//! Unit tests for `plant.rs`. I keep them out of that file so it reads as
//! the fault planter behind `--break` alone, top to bottom; as a child module they still
//! reach its private items through `use super::*`.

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
        let src = gen_design(&mut rng, 1 + i % 15);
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
    for (src, kind) in [
        ("~a", Kind::Swap),
        ("a&a", Kind::Swap),
        ("~a", Kind::Short),
        ("a^a", Kind::Open),
    ] {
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
