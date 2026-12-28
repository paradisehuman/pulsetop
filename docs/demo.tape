# Records docs/demo.gif with https://github.com/charmbracelet/vhs
#
#     cargo build --release && vhs docs/demo.tape
#
# Uses --demo, so nobody's real processes end up in the picture.
Output docs/demo.gif

Set Shell bash
Set FontSize 15
Set Width 1100
Set Height 640
Set Padding 12
Set Framerate 12
Set Theme "Catppuccin Mocha"

Hide
Type "target/release/pulsetop --demo -i 250"
Enter
Sleep 12s
Show
Sleep 3s
Type "s"
Sleep 1500ms
Type "s"
Sleep 500ms
Type "s"
Sleep 500ms
Type "s"
Sleep 500ms
Type "s"
Sleep 1s
Type@150ms "/alex"
Enter
Sleep 1500ms
Down@200ms 4
Sleep 500ms
Type "k"
Sleep 2s
Type "n"
Sleep 800ms
Escape
Sleep 300ms
Escape
Sleep 500ms
Type "?"
Sleep 2500ms
Type " "
Sleep 1500ms
