# Parsing a formula

The pipeline starts where the user does: with a line of text. This chapter builds the parser, the stage that turns `(a&b)|~c` into a tree the rest of tapeout can walk, or turns anything else into an error message that says what's wrong and how to fix it.

In the Precision lane this stage matters more than its size suggests. Every hostile input a judge types, the empty string, the curly quotes from a word processor, thirty thousand brackets, `a && b` out of habit, lands here before it reaches anything else. So the parser has two jobs of equal weight: read every valid formula correctly, and refuse every invalid one with a message a person can act on, without ever panicking or running out of stack.

The parser is in `src/parse.rs`, its error messages in `src/parse/hints.rs`, and the error type in `src/error.rs`. The code below is included from those files as they are now, and every message in this chapter matches a build of commit `9c5f9d5`: I ran each input again there. Where a paragraph describes an earlier state, it names that commit.

## What a parser produces

A formula is text, and text is the wrong shape for a program that wants to pick gates. Parsing turns it into a **syntax tree**. Here's the tree for the running example:

```text
        |
       / \
      &   ~
     / \   \
    a   b   c
```

Every inner node is an operator and every leaf is an input name or a constant. The brackets are gone: the shape of the tree now says what they said, that `a&b` is worked out before the `|`.

In the code the tree is an enum, `Expr`, with one variant per thing the grammar can produce: `Var(String)`, `Const(bool)`, `Not`, `And`, `Or` and `Xor`, the last four holding their children in `Box`es (a type can't contain itself by value, but it can contain a pointer to itself). The parser returns a `Design`: a list of outputs, each a name and an `Expr`, plus one flag, `bare_name`, that says whether the whole text was a single name and nothing else (the command-line chapter shows what it's for). An output you don't name is called `out`.

## The grammar

This is the whole language, one rule per line. The quoted pieces, and the names, are **tokens**: the smallest units the text is cut into, a name, a digit or a symbol each. Whitespace (space, tab, CR and LF) is allowed between any two of them.

```text
input      := assignment (';' assignment)* ';'?
assignment := (ident '=')? expr          -- lookahead: ident, then '='
expr       := xor ('|' xor)*             -- loosest
xor        := and ('^' and)*
and        := unary ('&' unary)*
unary      := ('~' | '!') unary | atom   -- each ~ or ! adds 1 to depth
atom       := ident | '0' | '1' | '(' expr ')'   -- each ( adds 1 to depth
ident      := [a-z][a-z0-9_]*, at most 8 characters
```

The parser is **recursive descent**: one function per rule, and each function calls the functions for the rules below it. Reading the code is reading the grammar.

Precedence falls out of which rule calls which. An `expr` is built from `xor`s, which are built from `and`s, which are built from `unary`s. So `&` groups before `^`, `^` before `|`, and `~` binds tightest of all. That's the order C and Rust use for their bitwise operators, so `a | b & c` means `a | (b & c)` here too. The test `parses_precedence` pins exactly that: `a | b & ~c` must parse to `Or(a, And(b, Not(c)))`.

Here's the loosest level, OR:

```rust,noplayground
{{#include ../../../src/parse.rs:parse_expr}}
```

and the tightest binary level, AND:

```rust,noplayground
{{#include ../../../src/parse.rs:parse_and}}
```

XOR, in between, has the same shape. The `while` loop is what makes each operator left-associative: every new operand is attached to everything parsed so far, so `a|b|c` becomes `(a|b)|c`. Writing the rule with recursion on the right would have produced `a|(b|c)` instead.

`!` is a second spelling of `~`. Programmers type it out of habit, and refusing it would punish them for that. Both become `Expr::Not`, and the test `bang_is_not` checks that `!a` and `~a` give the same tree.

## Tokens before trees: the lexer

The parser doesn't read characters. A **lexer** runs once, up front, and cuts the text into the tokens the code above has been peeking at:

```rust,noplayground
{{#include ../../../src/parse.rs:lex}}
```

A few decisions live in this one function.

- **Names are read greedily.** `abc1` is one name. A name can't start with a digit, so `1a` is the constant `1` followed by the name `a`, and the parser will report a missing operator between them.
- **A name over 8 characters becomes a `LongName` token**, which the parser reports as "too long" when it gets there.
- **The lexer stops at the earliest character it can't use**, and leaves an error token there. That keeps errors in left-to-right order. In `a b é`, the missing operator at column 3 is reported, not the `é` at column 5; the test `leftmost_error_wins` checks exactly that case.

Every character outside the language becomes a `Bad` token, and that includes every non-ASCII character. That fact comes back when we get to columns.

## The depth guard

Recursive descent has one danger. Every `(` makes the parser call itself again, and a hostile input can nest as deep as it likes. If the recursion goes deep enough, the program runs out of stack.

In Rust a stack overflow isn't a panic. The runtime prints "has overflowed its stack" and aborts the process, and `catch_unwind` can't catch it, so the exit-2 safety net from the rules chapter would never get a chance to run. The only defence is to make sure the recursion can never go that deep. (I checked the abort behaviour on a scratch program: `catch_unwind` around unbounded recursion still ends in "fatal runtime error: stack overflow, aborting".)

So the parser counts its depth explicitly:

```rust,noplayground
{{#include ../../../src/parse.rs:depth_guard}}
```

The whole guard is in the order of operations. Every `(` and every `~` or `!` calls `enter` *before* the parser reads what it encloses, so the 33rd level is refused before any recursion happens for it. Here's the only place the parser recurses, the bracketed atom:

```rust,noplayground
{{#include ../../../src/parse.rs:parse_atom}}
```

`enter` runs, and only then does `self.expr()` go a level deeper. When the `)` has been checked, the level is given back with `self.depth -= 1`.

The other nesting operator, NOT, doesn't recurse at all:

```rust,noplayground
{{#include ../../../src/parse.rs:parse_unary}}
```

The grammar rule for `unary` is recursive, but its recursion has a simple shape: any number of NOTs, then one atom. So the code counts the NOTs in a loop, reads the atom, and wraps it that many times. Each NOT still counts one level and is refused past 32, but a long chain of `~` costs no stack.

Why a counter, when the 256-byte length limit already caps nesting at 255 levels? Because how much stack 255 levels of recursion takes depends on frame sizes the compiler chooses, which differ between platforms and optimisation levels. A limit of 32 doesn't depend on any of that, and it gives the user a named error with a hint instead of a crash.

Three tests pin the guard down:

- `rejects_too_deep`: 33 `(` around an `a` is `TooDeep`. And 100,000 `(` is `TooLong { len: 100000 }`, because the length check runs before the parser ever sees the text.
- `deep_unary_chain`: 255 `~` followed by `a`, the deepest nesting a 256-byte formula can hold, is `TooDeep`, not a stack overflow. It runs in the Windows CI job too, where the main thread's stack is 1 MB.
- `depth_32_accepted_33_rejected`: 32 levels parse, of brackets and of `~`, and two 32-deep groups side by side parse too. That last case catches a counter that forgets to give a level back: it would refuse the second group.

I rejected two alternatives. A parser generator would be a dependency, and tapeout has none. The shunting-yard algorithm parses without recursion at all, but on its own it doesn't check that operands and operators take turns (it happily reads `a b &`), so messages like "expected operand" would need a second state machine running beside it. With the depth bound, recursion is safe, and the grammar stays visible in the code.

## The order of the checks

Here's the entry point, with every check in the order it runs:

```rust,noplayground
{{#include ../../../src/parse.rs:parse}}
```

1. **Length**, in bytes, before anything is read. A huge argument costs nothing to refuse.
2. **Syntax**, which includes the depth limit, the name-length limit and the reserved names `n0`, `n1`, ..., because all three only make sense while reading. Syntax errors come out left to right.
3. **The naming rules** for designs with several outputs, in `check_names`.
4. **The input count** and **name clashes**, in `finish`, which need every output's tree at once.

The test `checks_run_in_their_fixed_order` takes this one pair at a time: each input in it breaks two rules, and the earlier rule has to be the one reported. For example, 200 copies of `é` are 400 bytes and also full of bad characters, and the answer must be `TooLong { len: 400 }`.

Length counts bytes, because bytes are what the operating system hands the program and what costs memory and time. The test `len_counts_bytes_not_chars` shows the difference: 128 `é` are exactly 256 bytes, so they pass the length check and fail on the `é` at column 1; 129 of them are 258 bytes and fail the length check. And `len_256_accepted_257_rejected` pins the edge: the running example padded with spaces to 256 bytes parses, and to 257 it doesn't.

## Columns are characters

Every syntax error carries a column, and the command line echoes the formula with a caret under it. The column is a 1-based **character** count from the start of the input:

```rust,noplayground
{{#include ../../../src/parse.rs:columns}}
```

Bytes and characters differ for anything outside ASCII: `é` is 2 bytes, and an emoji is 4. A caret placed by byte offset would land in the wrong place. The tests check both: in `a & é` the error is at column 5 (`notation_hints`), and in `a & 😀` it's at column 5 too (`characters_quoted_safely_in_messages`).

There's a second, quieter guarantee here. The lexer stops at the earliest non-ASCII character, and every non-ASCII character is an error, so everything *before* an error's column is ASCII. Each ASCII character takes one cell in a terminal, so the caret needs no table of character widths to line up. In practice `col` returns `at + 1`; it counts characters anyway, so the promise holds even if a non-ASCII token is ever allowed.

Here is what that looks like. This is real output, from a build of commit `9c5f9d5`; the error goes to stderr and the exit code is 1:

```text
$ tapeout 'a &'
error: expected operand at column 4
a &
   ^
hint: '&' needs a signal on each side, e.g. 'a & b'
```

## Messages that say how to fix it

Every syntax error goes through one small function, `syntax`, which builds an `Error::Parse` from a column, a message and a hint, so no syntax error can leave without a hint. The texts are fixed, and the tests pin them word for word. Here are the main families, each with the test that pins it.

**A missing operand.** The hint depends on the token *before* the gap, because that's the token missing its partner:

```rust,noplayground
{{#include ../../../src/parse/hints.rs:operand_error}}
```

From `expected_operand_hint_follows_the_token_before_the_gap`:

| Input | Message | Hint |
|---|---|---|
| `(` | `expected operand at column 2` | `put a formula inside the ( ), e.g. '(a & b)'` |
| `;y=a&b` | `expected operand at column 1` | `remove this ';': there's no formula before it` |
| `a \|` | `expected operand at column 4` | `'\|' needs a signal on each side, e.g. 'a \| b'` |
| `~` | `expected operand at column 2` | `'~' needs a signal after it, e.g. '~a'` |
| `!` | `expected operand at column 2` | `'!' needs a signal after it, e.g. '!a'` |
| `y = ;` | `expected operand at column 5` | `put a formula after '=', e.g. 'y = a & b'` |

An empty formula is the same error at column 1, and a formula of three spaces puts it at column 4, after the spaces (`rejects_empty`).

**Something wrong after an operand.** When an operand is complete, only certain tokens may follow it: `)` inside brackets, and `;` or the end at the top level. `end_operand` decides which mistake anything else is:

```rust,noplayground
{{#include ../../../src/parse/hints.rs:end_operand}}
```

The tests `rejects_unbalanced` and `unclosed_paren_names_the_innermost_open_one` pin the bracket messages: `(a & b` gives `expected ')' at column 7 to close '(' at column 1` with the hint `add the missing ')', e.g. '(a & b)'`, and in `a & (b` the message names the `(` at column 5, the innermost one still open. Two operands in a row, as in `a b`, give `expected an operator at column 3`.

**A character the language doesn't use.** The message quotes the character, and the hint guesses what you meant. Uppercase letters get `names are lowercase: a-z, then a-z 0-9 _ (max 8 chars)`, and so does an `_` where a name would start. A digit from 2 to 9 gets `the constants are 0 and 1, and a name starts with a-z`, because `a & 2` more likely meant a constant than a name (both in `names_start_with_a_lowercase_letter`). `+`, `*` and `'`, which mean OR, AND and NOT in other notations, each get a hint naming the operator to use instead, and so do a lone `-` and the textbook symbols `¬ ∧ ∨ ⊕ ⊻`. An arrow (`->`, `=>`, `<-`, `⇒`) or a double arrow (`<->`, `<=>`, `⇔`) gets the formula that computes it, since there's no implication or equivalence operator. A comparison gets its formula too: `a < b` is `~a & b`, `a <= b` is `~a | b`, and `a <> b`, not equal, is `a ^ b`. The `<` looks two characters ahead, so `<=>` gets the equivalence and `<=` the comparison. A fullwidth character from an East Asian input method, `＆` or an ideographic space, gets `retype it in ASCII` (all in `notation_hints`). Any other character outside ASCII is quoted with its code point after it, `'é' (U+00E9)`, because a Cyrillic `а` looks exactly like a Latin `a`, and `unexpected 'а'` next to a hint that allows a-z would read as nonsense; a letter like that gets `names use the plain letters a-z: retype this one`. Curly quotes and the non-breaking space, the two things copy-paste from a document brings in, get messages that say exactly that (`nbsp_and_smart_quotes_clear_error`). Anything else gets the list of characters a formula can use.

A hostile input can hold characters a terminal would act on: an escape that clears the screen, a right-to-left override that reverses the rest of the line. Those never go into a message as themselves. They're written as their code point instead, so `a & \x1b[2J` gives `unexpected U+001B at column 5`, and `a`, U+202E, `b` gives `unexpected U+202E at column 2` (`characters_quoted_safely_in_messages`).

**The limits.** These variants build their own text, and `display_and_hint_texts_word_for_word` in `src/error.rs` pins each message and hint:

| Error | Message | Hint |
|---|---|---|
| too long | `formula is 300 bytes; the limit is 256` | `4 inputs and 15 gates fit: shorten names, drop spaces or repeated terms` |
| too deep | `nesting deeper than 32 (parentheses and ~ both count)` | `remove redundant ( ) or ~~ pairs` |
| long name | `name at column 1 is 9 characters long; the limit is 8` | `use a shorter name, e.g. 'a1'` |
| five inputs | `5 inputs (a b c d e); the limit is 4` | `4 inputs keep every proof exhaustive (2^4 = 16 rows); see "Why the limits"` |
| name clash | `output name 'a' at column 1 is also an input` | `rename the output; an output can't be an input or feed another output` |
| `out` clash | `input 'out' clashes with the default output name` | `name the output, e.g. 'y = out & a'` |

The numbers in the messages come from the same constants the checks use, so a message can't drift from its limit. The hints are fixed text, pinned word for word by that test.

## The programmer's operators

People who write code all day type `a && b` without thinking. The brief asks judges to try "ambiguous" input, and these four are an obvious place to start. Each gets a message aimed at the character that gave it away and a hint naming what to write instead. From `notation_hints`:

| Input | Message | Hint |
|---|---|---|
| `a && b` | `unexpected '&' at column 4` | `'&&' is not an operator here: use a single & for AND` |
| `a \|\| b` | `unexpected '\|' at column 4` | `'\|\|' is not an operator here: use a single \| for OR` |
| `a == b` | `unexpected '=' at column 4` | `'==' is not an operator here: for equal write ~(a ^ b)` |
| `a != b` | `unexpected '!' at column 3` | `'!=' is not an operator here: for not-equal write a ^ b` |

Here the parser looks at raw characters instead of tokens, because the giveaway is two characters standing next to each other. (The arrows above and the `10` case below are caught the same way.) In `operand_error`, the `doubled` closure checks whether the character just before an unexpected `&`, `|` or `=` is the same character. In `end_operand`, `then(b'=')` checks whether an `=` or `!` is followed straight away by `=`.

For `&&`, `||` and `==` the caret goes on the second character, because the one before it parsed fine: `a &` is a reasonable start, and `a =` reads as naming an output called `a`. For `!=` it goes on the `!`, because a `!` right after an operand is already wrong. Spacing matters, as it should: `a ! = b` isn't `!=`, so it gets `expected an operator at column 3` (`comparisons_anywhere_get_the_programmer_hint`).

## Words, constants and a missing `;`

Two operands in a row usually mean a missing operator, and the hint says `join signals with & | or ^, e.g. 'a & b'`. A hostile tester found the shapes where that hint points the wrong way, and `missing_operator` now picks a better one (all in `notation_hints`):

| Input | Hint |
|---|---|
| `not a`, `a and b`, `a xor b`, `nand(a & b)` | the word is a name here; for NOT write `~`, for AND `&`, and so on. The word can be under the caret (`and`) or just before it (`not`) |
| `y=a&b z=a\|b` | `separate outputs with ;, e.g. 's = a^b; co = a&b'`: a name and `=` at the top level start the next output |
| `a & 10` | `the constants are the single digits 0 and 1`: `10` lexes as two constants |
| `a ^ 0x1` | the same hint with `; there's no hex` on the end: `0x1` lexes as the constant `0` and the name `x1` |
| `a & false` | refused: `'false' at column 5 is reserved: the constants are 0 and 1`, hint `write 0 for false` |

`true` and `false` are legal names by the grammar, so the last one isn't a syntax error. It's refused anyway, in the same place as the reserved `n0`, `n1`, ...: whoever types `a & false` means the constant, and an AND gate with a pin called `false` would answer a question they didn't ask.

## Several outputs

The grammar reads several outputs separated by `;`, so a chip can have a sum and a carry: `s = a^b; co = a&b`. With two or more outputs, every one must be named, no name may repeat, and no output may read another as an input. The two naming rules live in `check_names`; the third is the name-clash check in `finish`. Here are the naming rules:

```rust,noplayground
{{#include ../../../src/parse.rs:check_names}}
```

The naming rules run after the whole input has parsed, so a syntax error anywhere, even inside a later output, is still the one reported. The tests pin each rule: `outputs_must_be_named` puts the caret on the first token of the unnamed formula, `duplicate_output_rejected` on the second definition of the repeated name, and `output_used_as_input_rejected` refuses `co` reading the output `s`, because outputs are separate formulas over shared inputs, not a chain. `full_adder_parses_as_two_outputs` checks the full adder comes out as two named outputs over three shared inputs, in source order. A `;` after the last output is allowed (`trailing_semicolon_ok`), and since it separates nothing, `y = a&b;` is still one output, and an unnamed one keeps the default name `out` (`trailing_semicolon_keeps_one_output`). An empty output, between two `;` or before the first, is a missing formula, reported where the formula should start (`empty_segment_rejected`).

There's one more naming rule, and it reaches inside formulas: the names `n0`, `n1`, `n2` and so on are reserved. They're the names every report gives the chip's internal wires, so the output of gate 3 prints as `n3`. If an input could be called `n3` too, a line like `planted: net n3 (x=11 y=6) stuck at 0` could mean either wire. The checks would still be right, since they compare net numbers, not names, but the report would be ambiguous, and the report is what a reader trusts. So `tapeout 'n3 & a'` gets `'n3' at column 1 is reserved: n0, n1, ... name internal wires`, with the hint `rename it, e.g. 'x3'`, and `notation_hints` pins the same message for an input and an output named that way. Commit `fb3afee` added it, after the rest of the pipeline was built.

When I first wrote the parser, the stages after it didn't handle two outputs yet, so `parse` refused a second output with a clear error, a one-output guard, and the multi-output rules were tested through a test-only entry point. Commit `ab048d8` lifted the guard once every stage after the parser had two-output tests, and the naming tests now run through `parse` itself.

## Two helpers for later stages

The module has two more public pieces, both small.

`eval` computes a formula on one row of its truth table. It's the reference LVS compares the drawn chip against, row by row:

```rust,noplayground
{{#include ../../../src/parse.rs:eval}}
```

`vars[i]` takes bit `i` of the row number, so with inputs `[a, b]`, row 1 is a = 1, b = 0. A name that isn't in `vars` reads as 0. The checks don't lean on that, though. Synthesis folds `a & 0 | b & c` down to a chip whose only inputs are b and c, and LVS walks every row of the *formula's* inputs and maps each one onto the chip's smaller input list. Evaluating with the chip's list instead would let an input that synthesis wrongly dropped read as 0 on every row, and the two sides would agree. The row is a `u32`, so it has no bit past 31; the helper `bit` reads a name at such a position as 0 instead of overflowing the shift (`eval_ignores_positions_beyond_bit_31`).

The other piece is a printer: `Display` for `Expr` writes a tree back as a formula with the fewest brackets that keep its shape. The test `printer_roundtrip_examples` checks that `a|b&~c`, `(a|b)&c`, `~(a^b)`, `a|(b|c)` and `a^(b^c)` print exactly as written and parse back to the same tree. The property test `prop_print_parse_roundtrip` checks the same for every formula in the random corpus, as the property-test chapter shows.

## How it was built and tested

The parser was built on its own branch and merged into `main` at 18:38:51 UTC. Git shows four commits (UTC, 18 December):

| Time | Commit | What it did |
|---|---|---|
| 18:31:29 | `ea7c03f` | the grammar, the limits, caret columns and the error type, with their tests |
| 18:34:03 | `d64bdb6` | `;` between outputs, behind the one-output guard |
| 18:35:47 | `9db804e` | tests for the hostile inputs a judge would try |
| 18:36:09 | `d52fded` | two doc comments corrected to say exactly what the code checks |

I wrote the test table for this stage, every input and every expected error, before kickoff; my planning notes stay outside the repository, so that part you have to take on trust. What git shows is that the code and those tests landed in the same commit, `ea7c03f`, so it can't show a failing test committed before the code that fixed it, and I won't claim more than it shows. The hostile-input tests came after, and the commit message for `9db804e` records that I checked the depth and printer tests fail when I break the code they guard.

At commit `9c5f9d5`, `cargo test` runs 47 tests in the parser module and 9 in the error module, and all of them pass.

Since the command line merged, every parser error reaches the screen in that format. At commit `fa5693e` a valid formula still printed nothing and exited 0, because the renderer that draws the result hadn't merged yet; it has since, and the rendering chapter shows its output. The command-line chapter covers the error plumbing; here is one more real run, from commit `9c5f9d5`:

```text
$ tapeout 'a &&'
error: unexpected '&' at column 4
a &&
   ^
hint: '&&' is not an operator here: use a single & for AND
```

## What's next

The parser hands over a tree. The next stage, synthesis, turns that tree into gates: it's where `(a&b)|~c` becomes two NANDs, the way the crash course did it by hand.
