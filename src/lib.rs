//! tapeout: a boolean formula in, a verified two-layer chip layout out.
//!
//! I'm building a miniature of the path a chip design takes before it goes to
//! the factory: synthesis turns the formula into gates, placement puts the
//! gates on a grid, routing draws the wires, and then the layout is checked
//! twice from its own geometry, against the wiring rules (DRC) and against the
//! formula (LVS). Last, I work out the smallest set of test inputs that catches
//! every stuck wire that can change the answer.
//!
//! Each stage is a module, and each module's docs say what it takes and what
//! it hands on:
//!
//! ```text
//! parse → synth → place → route → extract → drc → lvs → atpg → render
//! ```
//!
//! Everything here is exhaustive on purpose: at most 4 inputs means at most 16
//! truth-table rows, so every proof is "I tried every case", not "I sampled".

// Each module documents itself with `//!` inside its own file. I keep outer
// `///` docs off these declarations, because rustdoc would then resolve the
// module's intra-doc links from here, where names like `Expr` are not in scope.

// Errors for every stage, with the exact user-facing texts and exit codes.
pub mod error;
// The pipeline stages (rustfmt sorts these; the flow is parse → synth →
// place → route → the checkers).
pub mod parse;
pub mod place;
pub mod route;
pub mod synth;
// Seedable randomness and the formula generator, for the self-checks. The
// module is `generate`, not `gen`, because `gen` is reserved in Rust 2024.
pub mod generate;
pub mod rng;
// The terminal drawing and the report lines under it.
pub mod render;
// The edit injector: the one way tests, `--break` and the sweep damage a
// layout on purpose, so every checker is tested against the same faults.
pub mod corrupt;
// The referee for the sweep: connectivity worked out again, independently of
// the extractor.
pub mod oracle;
// The checkers, which re-read the routed layout from its geometry alone:
// extraction finds what the metal connects, DRC judges it against the
// wiring rules, and LVS rebuilds the netlist from it and compares that with
// the formula.
pub mod drc;
pub mod extract;
pub mod lvs;
// The factory test: every stuck wire that can change an output, and the
// fewest input rows that catch them all.
pub mod atpg;

use error::Error;
use parse::{DEFAULT_OUTPUT, Design, Expr, bit, eval, row_count};
use place::Placement;
use route::Layout;
use synth::Netlist;

/// Everything one run of tapeout learned about a formula, ready to draw.
///
/// It holds each stage's result, from the parsed design to the netlist the
/// checkers rebuilt from the drawn metal, then the factory test and the
/// notes, so `render` gets everything it draws in one value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// The parsed formula: one or more named outputs.
    pub design: Design,
    /// The gates synthesis chose for it, after constant folding: the
    /// netlist every later stage places, routes and checks against.
    pub netlist: Netlist,
    /// The placed and routed chip: the cells, the die pins and the metal,
    /// which is what the terminal drawing shows.
    pub layout: Layout,
    /// The netlist LVS rebuilt from the layout's metal alone. A report only
    /// exists once LVS has passed, and then this equals [`Report::netlist`]
    /// field for field. Later stages read this one anyway, so the factory
    /// test is computed on what was drawn, not on what was meant.
    pub extracted: Netlist,
    /// The factory test, computed on the extracted netlist: every single
    /// stuck wire, which input rows catch each one, and the smallest set of
    /// rows that catches every catchable one.
    pub atpg: atpg::Atpg,
    /// Facts about the formula worth telling the user, from its truth table:
    /// an input that never changes an output, an output that is always the
    /// same, an output that only copies an input. They never change the
    /// exit code.
    pub notes: Vec<String>,
}

// ANCHOR: blind
/// The checker this build switches off on purpose, if any: the Cargo
/// feature's name, then what it does.
///
/// A self-check that has only ever been seen passing proves little, so these
/// switches are how anyone can break a checker and watch `tapeout verify`
/// fail (README, "How it is tested"). `blind-lvs` lets every pin through
/// LVS's structural half, `blind-rows` every row through its functional half,
/// and `blind-drc` every layout through DRC, and a different attack in
/// `verify` catches each. They're compile-time switches rather than flags
/// because a flag would ship a way to turn a checker off in every binary; no
/// release is built with one. A blind binary names its switch in `--version`
/// and in its bug reports, so a copy of it can be told from a real one (its
/// `LVS pass` line still claims both halves, as a broken checker would). Two at
/// once don't compile, since a build named after one switch with two
/// checkers off would lie about itself. The `compile_error!` below says so,
/// and the cases are written so that exactly one is defined whatever the
/// features, so that message is the only error a judge sees.
#[cfg(feature = "blind-lvs")]
pub const BLIND: Option<(&str, &str)> = Some(("blind-lvs", "LVS skips its structural half"));
/// See the `blind-lvs` case above.
#[cfg(all(feature = "blind-rows", not(feature = "blind-lvs")))]
pub const BLIND: Option<(&str, &str)> = Some(("blind-rows", "LVS skips its functional half"));
/// See the `blind-lvs` case above.
#[cfg(all(
    feature = "blind-drc",
    not(feature = "blind-lvs"),
    not(feature = "blind-rows")
))]
pub const BLIND: Option<(&str, &str)> = Some(("blind-drc", "DRC reports no violations"));
/// No checker is switched off: every release, and every build without a
/// `blind-*` feature.
#[cfg(not(any(feature = "blind-lvs", feature = "blind-rows", feature = "blind-drc")))]
pub const BLIND: Option<(&str, &str)> = None;
#[cfg(any(
    all(feature = "blind-lvs", feature = "blind-rows"),
    all(feature = "blind-lvs", feature = "blind-drc"),
    all(feature = "blind-rows", feature = "blind-drc"),
))]
compile_error!("each blind-* feature switches off one checker: build with one at a time");
// ANCHOR_END: blind

// ANCHOR: run
/// Runs the whole pipeline on one formula: parse the text into a design,
/// synthesise the design into gates, lay the gates out on a die, and check
/// the layout against the wiring rules and the formula.
///
/// The first error stops the run, so a formula that doesn't parse never
/// reaches synthesis, and a layout that fails DRC never reaches LVS.
///
/// # Errors
///
/// Any [`Error`] a stage reports: a bad formula (exit 1), a formula with
/// nothing to build or too much to build (exit 1), or a layout that tapeout
/// rejected itself, [`Error::Drc`] or [`Error::Lvs`] (exit 2).
pub fn run(src: &str) -> Result<Report, Error> {
    let design = parse::parse(src)?;
    let netlist = synth::synth(&design)?;
    let layout = layout(&netlist);
    let extracted = signoff(&design, &netlist, &layout)?;
    let atpg = atpg::atpg(&extracted);
    let notes = notes(&design);
    Ok(Report {
        design,
        netlist,
        layout,
        extracted,
        atpg,
        notes,
    })
}
// ANCHOR_END: run

// ANCHOR: notes
/// The notes under the die: every input that can't change an output, and
/// every output that never changes at all, worked out from the formula's
/// truth table.
///
/// A user who types `a & 0 | b & c` gets a chip with two input pins, not
/// three, and deserves to know why. Synthesis folded `a` away, so the
/// netlist no longer mentions it, which is why I compute the notes from the
/// *formula*, over every name the user typed (`Design::inputs`), before any
/// folding. The same test catches inputs that cancel by logic rather than by
/// a constant: in `a & (b|~b)`, `b` survives synthesis as a real pin, yet no
/// value of it ever changes the answer.
///
/// The test for "input i doesn't matter to output k" is the textbook one:
/// pair each row that has input i off with the same row with it on, and see
/// whether the output ever differs, that is `f(row) == f(row + bit)` on
/// every row whose bit i is clear. An output is constant when every row
/// gives the same value as row 0. With at most 4 inputs that is at most 16
/// rows per check, so I evaluate the tree directly each time instead of
/// building and caching a truth table first.
///
/// With two or more outputs, an input gets a note only when it changes *none*
/// of them. My first version wrote one line per (input, output) pair, and
/// eight inverters got 24 notes: it's normal for one output of several to
/// ignore some inputs, so those lines were noise around the one fact worth
/// telling, an input nothing uses.
///
/// An output whose every row equals one input's (`a & a`, `a | a&b`) gets a
/// note too: its gates simplify to a wire. Synthesis refuses a formula that
/// *folds* to a wire (`~~a`, `a&1`), but it doesn't simplify by logic, so
/// these get built as written, and the note says what the chip amounts to.
///
/// The order is fixed, so the output is the same on every run: the inputs in
/// sorted order, then one line per constant output or wire, in formula
/// order. An input of a constant output can get both kinds of line, because
/// both statements are true.
///
/// Notes never change the exit code: a design with notes still passes.
///
/// # Examples
///
/// ```
/// use tapeout::parse::parse;
/// use tapeout::notes;
///
/// let d = parse("a & 0 | b & c")?;
/// assert_eq!(notes(&d), ["note: input a does not affect the output"]);
/// # Ok::<(), tapeout::error::Error>(())
/// ```
#[must_use]
pub fn notes(d: &Design) -> Vec<String> {
    let vars = d.inputs();
    // `parse` allows at most 4 inputs, so this is at most 16 rows.
    let Some(rows) = row_count(vars.len()) else {
        return Vec::new();
    };
    let named = d.outputs.len() > 1;
    let mut out = Vec::new();
    for (i, input) in vars.iter().enumerate() {
        // `i` is below `vars.len()`, which is below 32 once `rows` exists,
        // so this shift can't overflow.
        let mask = 1u32 << i;
        // Each row with this input off, against the same row with it on.
        // `r + mask` sets the bit because it's clear. I used to compare every
        // row with `r ^ mask`, which visits each pair twice. Mutation testing
        // (change one operator, expect a test to fail) showed `r | mask`
        // there gives the same answer on every formula: half its comparisons
        // are the right pairs and the other half a row against itself. With
        // each pair walked once there is no spare half to hide in.
        let off = (0..rows).filter(|r| r & mask == 0);
        let ignored = |e: &Expr| {
            off.clone()
                .all(|r| eval(e, &vars, r) == eval(e, &vars, r + mask))
        };
        if d.outputs.iter().all(|(_, e)| ignored(e)) {
            out.push(if named {
                format!("note: input {input} does not affect any output")
            } else {
                format!("note: input {input} does not affect the output")
            });
        }
    }
    for (name, e) in &d.outputs {
        // A note names the output whenever the user gave it a name other
        // than the default `out`, as the errors do: `y = a & a` and `y = a`
        // both say `output y`.
        let named = named || name != DEFAULT_OUTPUT;
        let first = eval(e, &vars, 0);
        if (0..rows).all(|r| eval(e, &vars, r) == first) {
            let v = u8::from(first);
            out.push(if named {
                format!(
                    "note: output {name} is always {v}, so some stuck wires can never change it"
                )
            } else {
                format!("note: the output is always {v}, so some stuck wires can never change it")
            });
            continue;
        }
        // The input this output copies, if any: bit `i` of the row is input
        // `i`'s value. Two different inputs differ on some row, so at most
        // one can match.
        let copies = (0..vars.len()).find(|&i| (0..rows).all(|r| eval(e, &vars, r) == bit(r, i)));
        if let Some(input) = copies.and_then(|i| vars.get(i)) {
            out.push(if named {
                format!(
                    "note: output {name} always equals input {input}: its gates simplify to a wire"
                )
            } else {
                format!(
                    "note: the output always equals input {input}: the gates simplify to a wire"
                )
            });
        }
    }
    out
}
// ANCHOR_END: notes

// ANCHOR: signoff
/// Checks a finished layout: extracts its connectivity from the metal, runs
/// DRC on it, and only if DRC finds nothing, runs LVS. Returns the netlist
/// LVS rebuilt from the metal.
///
/// The order lives here, in one function, because everything that checks a
/// layout goes through it: `run` for every formula, `--break`, the corruption
/// sweep and `verify`. DRC must come first. A short or a break reported by LVS
/// reads as "this pin found the wrong net" or "this output is wrong on row 5",
/// true but useless; DRC says which nets touch, and a tile where they meet. And
/// once DRC passes, the pieces of metal are exactly the nets the router was
/// asked to draw, so an LVS failure after it can only mean the labels or the
/// netlist were wrong, never the metal ([`lvs`] explains why).
///
/// Extraction runs once and both checkers read it, so the two can never
/// disagree about what the metal connects.
///
/// # Errors
///
/// [`Error::Drc`] with every violation, sorted, if DRC finds any; otherwise
/// [`Error::Lvs`] if the layout doesn't match the netlist or the formula.
///
/// # Examples
///
/// ```
/// use tapeout::{layout, parse::parse, signoff, synth::synth};
///
/// let d = parse("(a&b)|~c")?;
/// let n = synth(&d)?;
/// // A layout the router drew for `n` passes, and the netlist rebuilt from
/// // its metal is the one synthesis built.
/// assert_eq!(signoff(&d, &n, &layout(&n))?, n);
/// # Ok::<(), tapeout::error::Error>(())
/// ```
pub fn signoff(d: &Design, n: &Netlist, l: &Layout) -> Result<Netlist, Error> {
    let e = extract::extract(l);
    let violations = drc::drc(l, n, &e);
    if !violations.is_empty() {
        return Err(Error::Drc(violations));
    }
    lvs::lvs(d, n, l, &e)
}
// ANCHOR_END: signoff

// ANCHOR: layout
/// Lays out a netlist, letting `edit` change the placement before the wires
/// are drawn.
///
/// Layout is the two physical stages in a row: [`place::place`] decides where
/// every cell sits, then [`route::route`] draws the wires between the pins. The
/// hook between them exists for the label swaps: `--break swap` and the relabel
/// sweep exchange the net labels of two pins to show that LVS ([`crate::lvs`])
/// catches a chip wired to the wrong pins. Relabelling before routing, rather
/// than editing a finished layout, keeps that fault honest: the router wires
/// every pin exactly as labelled, so the metal is a faithful drawing of the
/// wrong circuit. Where the router has tracks for the swapped labels, the
/// geometry stays legal and DRC (the design rules: no shorts, no breaks, no
/// stray metal) passes, and only a check against the netlist and the formula
/// can object; that's the swap `--break swap` picks. Elsewhere a label lands
/// where the router has no track for it, and DRC catches the metal first, as it
/// does for 2,827 of the relabel sweep's 6,149 swaps.
///
/// It cannot fail, so it returns a [`Layout`], not a `Result`: placement
/// sizes every gap for the router, and the router gives every wire private
/// tracks (the docs of [`route`] explain why that is enough).
#[must_use]
pub fn layout_with(n: &Netlist, edit: impl Fn(&mut Placement)) -> Layout {
    let mut p = place::place(n);
    edit(&mut p);
    route::route(n, p)
}

/// Lays out a netlist: places its cells and routes its wires, with no edit in
/// between. Every caller except the label swaps (`--break swap` and the
/// relabel sweep) uses this.
///
/// # Examples
///
/// `~(a|b)` is one NOR gate reading nets 0 and 1 and driving net 2. Its die
/// is 13 tiles wide and 7 tall, the smallest for a two-input gate (`~a`, one
/// inverter, is 11 × 6).
///
/// ```
/// use tapeout::synth::{Gate, GateKind, NetId, Netlist};
/// let nor = Netlist {
///     inputs: vec![("a".into(), NetId(0)), ("b".into(), NetId(1))],
///     outputs: vec![("out".into(), NetId(2))],
///     gates: vec![Gate {
///         kind: GateKind::Nor2,
///         inputs: vec![NetId(0), NetId(1)],
///         output: NetId(2),
///     }],
///     net_count: 3,
/// };
/// let l = tapeout::layout(&nor);
/// assert_eq!((l.grid.width(), l.grid.height()), (13, 7));
/// ```
#[must_use]
pub fn layout(n: &Netlist) -> Layout {
    layout_with(n, |_| {})
}
// ANCHOR_END: layout

// The corruption sweep: every small edit near the metal, caught or proven
// harmless.
pub mod sweep;
// `tapeout verify`: the self-checks, built into the binary.
pub mod verify;
// `--break`: plant a fault on purpose and watch a check catch it.
pub mod plant;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;

    /// Joins single-output parses into one design, as the `;` grammar does.
    fn design(outputs: &[&str]) -> Design {
        let outputs = outputs.iter().flat_map(|s| parse(s).unwrap().outputs);
        Design {
            outputs: outputs.collect(),
            bare_name: false,
        }
    }

    /// A constant switched `a` off, so the chip has no pin for it, and the
    /// note says why.
    #[test]
    fn folded_input_note() {
        let d = parse("a & 0 | b & c").unwrap();
        assert_eq!(notes(&d), ["note: input a does not affect the output"]);
    }

    /// `b | ~b` is always 1, so `b` has a pin but can't change the answer. No
    /// constant appears in the formula, so only the truth table can find this.
    /// What's left is `a & 1`, so the output is just `a`, and says so,
    /// naming it when the formula did.
    #[test]
    fn cancelled_input_note() {
        let d = parse("a & (b|~b)").unwrap();
        assert_eq!(
            notes(&d),
            [
                "note: input b does not affect the output",
                "note: the output always equals input a: the gates simplify to a wire",
            ]
        );
        // Named by the user, the output is named in the note too.
        assert_eq!(
            notes(&parse("y = a & (b|~b)").unwrap())[1],
            "note: output y always equals input a: its gates simplify to a wire"
        );
    }

    /// `a & a` and `a | a&b` are just `a` by logic, though nothing folds
    /// away, so they're built; the note says the chip amounts to a wire. An
    /// output that equals an input inverted is a real inverter and gets none.
    #[test]
    fn wire_by_logic_note() {
        for f in ["a & a", "a | a&b", "b & (a | b)"] {
            assert!(run(f).is_ok(), "{f} is built, not refused");
            let want = if f.starts_with('b') { "b" } else { "a" };
            assert_eq!(
                notes(&parse(f).unwrap()).last().map(String::as_str),
                Some(
                    format!(
                        "note: the output always equals input {want}: the gates simplify to a wire"
                    )
                    .as_str()
                ),
                "{f}"
            );
        }
        assert!(notes(&parse("~(a & a)").unwrap()).is_empty());
    }

    /// A formula where every input matters gets no notes at all, so the
    /// hero's output has no note lines between the key and the verdicts.
    #[test]
    fn hero_has_no_notes() {
        assert!(notes(&parse("(a&b)|~c").unwrap()).is_empty());
    }

    /// `a | ~a` is always 1 (synthesis has no tautology check, so it reaches
    /// the drawing). Both rules fire: `a` can't change the output, and the
    /// output never changes; the input line comes first.
    #[test]
    fn constant_output_note() {
        assert_eq!(
            notes(&parse("a | ~a").unwrap()),
            [
                "note: input a does not affect the output",
                "note: the output is always 1, so some stuck wires can never change it",
            ]
        );
        // The contradiction is built too, and gets the always-0 note.
        assert!(run("a & ~a").is_ok());
        assert_eq!(
            notes(&parse("a & ~a").unwrap()),
            [
                "note: input a does not affect the output",
                "note: the output is always 0, so some stuck wires can never change it",
            ]
        );
    }

    /// The 256-byte limit fits the largest design the other limits allow,
    /// if it's written without spaces: 8 one-gate outputs with 8-character
    /// names come to 239 bytes and build. With the usual spaces the same
    /// design is 278 bytes, and the refusal says what to shorten.
    #[test]
    fn eight_outputs_with_long_names_fit() {
        let outputs: Vec<String> = (1..=8)
            .map(|i| format!("result_{i}=~(input_aa&input_bb)"))
            .collect();
        let tight = outputs.join(";");
        assert_eq!(tight.len(), 239);
        assert!(run(&tight).is_ok(), "{tight}");
        let spaced = tight
            .replace('=', " = ")
            .replace('&', " & ")
            .replace(';', "; ");
        assert_eq!(spaced.len(), 278);
        let err = run(&spaced).expect_err("over 256 bytes");
        assert_eq!(err, Error::TooLong { len: 278 });
        assert_eq!(
            err.hint().as_deref(),
            Some("4 inputs and 8 gates fit: shorten names, drop spaces or repeated terms")
        );
    }

    /// With two or more outputs, an input that some output ignores is
    /// normal and gets no note; only an input that no output uses does
    /// (`d` here, which cancels in `s` and is absent from `co`). A constant
    /// output still gets its own line, naming it, and so does `s`, which is
    /// just input `a` once `d` cancels.
    #[test]
    fn two_output_notes_name_the_output() {
        let d = design(&["s = a & (d | ~d)", "co = a & b", "z = b & ~b"]);
        assert_eq!(
            notes(&d),
            [
                "note: input d does not affect any output",
                "note: output s always equals input a: its gates simplify to a wire",
                "note: output z is always 0, so some stuck wires can never change it",
            ]
        );
        assert!(notes(&design(&["s = a ^ c", "co = a & b"])).is_empty());
    }
}
