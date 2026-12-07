# README demo. Render with: vhs demo.tape
# Records whichever `ampfive` is on your PATH.

Output demo.gif
Require ampfive

# Look: change these and render again.
Set Theme "Catppuccin Mocha"
Set FontSize 16
Set Width 940
Set Height 500
Set Padding 24
Set WindowBar Colorful
Set WindowBarSize 40
Set BorderRadius 10
Set Margin 20
Set MarginFill "#ffffff"
Set TypingSpeed 40ms

# The demo works in a throwaway home directory, never on ~/.ampfive.
Hide
Type 'rm -rf /tmp/ampfive-demo && mkdir /tmp/ampfive-demo && export HOME=/tmp/ampfive-demo && clear' Enter
Sleep 500ms
Show

# TUI, starting from nothing
Type "ampfive" Sleep 400ms Enter
Sleep 1.2s

# Two top-level tasks
Type "a" Sleep 400ms
Type "Trip to Lisbon" Sleep 300ms Enter Sleep 400ms
Type "a" Sleep 400ms
Type "Groceries" Sleep 300ms Enter Sleep 600ms

# Open the first one and break it down
Type "k" Sleep 500ms
Type "l" Sleep 800ms
Type "a" Sleep 400ms
Type "Book flights" Sleep 300ms Enter Sleep 300ms
Type "a" Sleep 400ms
Type "Find a place to stay" Sleep 300ms Enter Sleep 300ms
Type "a" Sleep 400ms
Type "Things to see" Sleep 300ms Enter Sleep 600ms

# One level deeper
Type "l" Sleep 800ms
Type "a" Sleep 400ms
Type "Tram 28" Sleep 300ms Enter Sleep 300ms
Type "a" Sleep 400ms
Type "LX Factory" Sleep 300ms Enter Sleep 800ms

# Back out, tick one off, watch the progress boxes
Type "h" Sleep 1.2s
Type "k" Sleep 300ms
Type "k" Sleep 500ms
Space Sleep 1s
Type "h" Sleep 1.8s
Type "q" Sleep 700ms

# Same tasks from the CLI
Type "ampfive ls -r" Sleep 400ms Enter
Sleep 2.2s
Type "ampfive done 1.2" Sleep 400ms Enter
Sleep 1.2s
Type "ampfive ls 1" Sleep 400ms Enter
Sleep 3.5s

Hide
Type 'rm -rf /tmp/ampfive-demo' Enter
Sleep 300ms
