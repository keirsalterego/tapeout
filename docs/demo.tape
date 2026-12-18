# The README's GIF. Regenerate it from the repo root with:
#   cargo build --release && vhs docs/demo.tape
# Three beats, about 25 seconds: a full adder, a planted short caught by DRC,
# and the self-checks.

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
Type "# now short two wires on purpose"
Enter
Type "tapeout 's = a^b^c; co = a&b | c&(a^b)' --break short"
Sleep 400ms
Enter
Sleep 5s

Hide
Type "clear"
Enter
Show
Type "# now it checks itself on 20 random chips"
Enter
Type "tapeout verify 20"
Sleep 400ms
Enter
# The verdict is the last thing on screen; hold it long enough to read
# before the GIF loops.
Sleep 8s
