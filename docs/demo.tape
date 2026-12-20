# The README's GIF. Regenerate it from the repo root with:
#   cargo build --release && cargo build --features blind-lvs \
#     --target-dir target/blind && vhs docs/demo.tape
# Four beats, about 40 seconds: a full adder, a planted swap that passes DRC
# and only LVS catches, the self-checks passing, and the same self-checks
# failing on a build whose LVS was blinded on purpose. The second build is
# made beforehand so the GIF shows the run, not the compiler.

Output docs/demo.gif

Set Shell "bash"
Set FontFamily "JetBrainsMono Nerd Font"
Set FontSize 16
Set Width 960
Set Height 880
Set Padding 20
Set TypingSpeed 35ms
Set Theme "Catppuccin Mocha"

Hide
Type "export PATH=$PWD/target/release:$PATH PS1='$ ' && clear"
Enter
Show

Type "# a full adder: 1+1+1 = 11 in binary. s = sum, co = carry"
Enter
Type "tapeout 's = a^b^c; co = a&b | c&(a^b)'"
Sleep 400ms
Enter
Sleep 5s

Hide
Type "clear"
Enter
Show
Type "# now swap two wires: legal metal, wrong pins"
Enter
Type "tapeout 's = a^b^c; co = a&b | c&(a^b)' --break swap"
Sleep 400ms
Enter
Sleep 7s

Hide
Type "clear"
Enter
Show
Type "# now it checks itself on 20 random chips"
Enter
Type "tapeout verify 20"
Sleep 400ms
Enter
Sleep 5s

Hide
Type "clear"
Enter
Show
Type "# now blind its LVS to pins on purpose: verify must fail"
Enter
Type "cargo run -q --features blind-lvs --target-dir target/blind -- verify 20"
Sleep 400ms
Enter
# The verdict is the last thing on screen; hold it long enough to read
# before the GIF loops.
Sleep 9s
