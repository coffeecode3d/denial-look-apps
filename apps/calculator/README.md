# Calculator

A calculator for Denial phones, drawn with GPUI and Denial's mobile
materials.

<img src="../../docs/icons/calculator.png" width="72" alt="Calculator icon">

- Exact real and complex arithmetic instead of `f64`, based on Hans-J. Boehm's
  constructive reals. Results keep their precision: `(1÷3)×3` is `1`,
  `(√17)²` is `17`, `ln(e²)` is `2`, `i²` is `−1` and `e^(iπ)+1` is `0`.
- Symbolic result chip for exact answers (`= 1/3`, `= √2`, `= πi`) and a
  scrollable precision window for long decimals, with ◀/▶ buttons, the mouse
  wheel and keyboard navigation.
- Standard and Scientific keypads. Scientific adds RAD/DEG, INV, trig and
  inverse trig, square root, powers, `ln`, `log`, `π`, `e`, `i`, `x²`, `Ans`
  and `eˣ` across three rows. The keypad reshapes for portrait and landscape
  and sits on an island surface so it stays legible over busy wallpapers.
- A safe expression evaluator with operator precedence, parentheses, decimals,
  unary minus and percent, implicit multiplication, and a live result above
  the keypad.
- History of the last 60 calculations, saved to
  `$XDG_STATE_HOME/denial-calculator/history.json` (usually
  `~/.local/state/denial-calculator/history.json`). Tap an entry to reuse its
  exact result, or clear the list from the history sheet.
- Full keyboard support: digits and numpad, operators, parentheses, Enter and
  equals, Backspace/Delete, Escape, clipboard copy/cut/paste, Up/Down history
  stepping, a `Ctrl+H` history drawer with `1`–`9` quick pick, mode/angle/INV
  toggles, precision scrolling, and inline LaTeX commands (`\pi`, `\sqrt`,
  `\sin`, `\arcsin`, `\ln`, `\log`, `\exp`, `\i`, …).
- Live appearance: follows Denial's settings and wallpaper accent while open.

![Calculator](../../docs/screenshots/calculator.png)

## Running

```sh
cargo run --release -p calculator-gpui
```

The window takes `--fullscreen`.

## Installing on a phone

```sh
install -Dm755 target/release/calculator-gpui /usr/lib/calculator-gpui/calculator-gpui
install -Dm644 packaging/io.github.coffeecode3d.Calculator.desktop \
  /usr/share/applications/io.github.coffeecode3d.Calculator.desktop
install -Dm644 packaging/io.github.coffeecode3d.Calculator.png \
  /usr/share/icons/hicolor/512x512/apps/io.github.coffeecode3d.Calculator.png
gtk-update-icon-cache -f /usr/share/icons/hicolor
update-desktop-database /usr/share/applications
```

On Arch Linux ARM, `denial-look-apps` in `packaging/arch/` packages this and
the other apps into a pacman repository (see the top-level README).
