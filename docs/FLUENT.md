# The look of Windows 11, in numbers

For components that should feel at home on Windows. Read from the styles of WinUI 3 (release 1.5, `controls/dev/CommonStyles`);
line heights from Microsoft's page on typography. The title bar buttons are the one row from memory, not from a source.
Sizes are logical pixels.

## Sizes

| Control | |
|---|---|
| Button, text field, combo box | 32 high; button padding 11 5 11 6, text field 10 5 6 6 |
| Corners | 4 for controls and rows, 8 for menus, dialogs, cards on top of something, windows |
| Outline | 1 everywhere; the bottom edge of a focused text field is 2 in the accent colour |
| Check box | 20, mark 12, 8 to its label, row 32 high |
| Radio button | dot 12, hover 14, pressed 10 |
| Switch | 40 x 20, fully round; knob 12, hover 14, pressed 17 x 14 (it stretches) |
| Slider | track 4, corners 2; thumb 18 with a dot of 12 in the accent colour, scaled to 0.86 at rest, 1.167 on hover, 0.71 pressed |
| Progress bar | 3 high, corners 1.5, on a track of 1 |
| Menu | padding 0 2; item margin 4 2, padding 11 8 11 9 (narrow, for the mouse: 11 4 11 5), corners 4; 28 for the icon; divider 1 |
| Tooltip | padding 9 6 9 8, text 12, at most 320 wide |
| Dialog | 320 to 548 wide, 184 to 756 high, padding 24, 12 below the title |
| List row | at least 40 high (menu of a combo box: 32), corners 4, bar of 3 x 16 at the left in the accent colour when selected |
| Scroll bar | 12 wide, thumb 6 with corners 3, at least 30 long, thin line until the pointer is near |
| Title bar buttons | 46 x 32; Close turns #C42B1C with white ink on hover |

## Text

Segoe UI Variable ("system-ui"). Caption 12, Body 14, Body Strong 14 semibold, Body Large 18, Subtitle 20 semibold, Title 28 semibold, Title Large 40 semibold,
Display 68 semibold. Line heights 16, 20, 20, 24, 28, 36, 52, 92.

## Colours

| | Light | Dark |
|---|---|---|
| Text | black 89.4% | white |
| Text, secondary; placeholder | black 62% | white 77.3% |
| Text, tertiary; pressed | black 44.7% | white 52.9% |
| Text, disabled | black 36.1% | white 36.5% |
| Text on accent | white | black |
| Text on accent, pressed | white 70.2% | black 50.2% |
| Control | white 70.2% | white 5.9% |
| Control, hover | #F9F9F9 50.2% | white 8.2% |
| Control, pressed | #F9F9F9 30.2% | white 3.1% |
| Control, disabled | #F9F9F9 30.2% | white 4.3% |
| Text field, focused | white | #1E1E1E 70.2% |
| Row or menu item, hover; selected | black 3.5% | white 5.9% |
| Row or menu item, pressed | black 2.4% | white 3.9% |
| Check box, switch off: fill | black 2.4% | black 9.8% |
| the same, hover | black 5.9% | white 4.3% |
| the same, pressed | black 9.4% | white 7.1% |
| their outline; slider track | black 44.7% | white 54.5% |
| Outline of a control | black 5.9% | white 7.1% |
| its darker edge | black 16.1% | white 9.4% |
| Outline of an accent control | white 7.8% | white 7.8% |
| its bottom edge | black 40% | black 13.7% |
| Card | white 70.2% | white 5.1% |
| Card outline | black 5.9% | black 9.8% |
| Divider | black 5.9% | white 8.2% |
| Menu, tooltip outline | black 5.9% | black 20% |
| Dialog, window outline | #757575 40% | #757575 40% |
| Window without Mica | #F3F3F3 | #202020 |
| Layer on Mica (the content area) | white 50.2% | #3A3A3A 29.8% |
| Shade behind a dialog | black 30.2% | black 30.2% |
| Focus ring, outer 2 px | black 89.4% | white |
| Focus ring, inner 1 px | white 70.2% | black 70.2% |
| Critical | #C42B1C | #FF99A4 |
| Caution | #9D5D00 | #FCE100 |
| Success | #0F7B0F | #6CCB5F |

The accent is `system().accent`. Windows uses a darker shade of it in light mode (`SystemAccentColorDark1`) and a lighter one in dark mode
(`SystemAccentColorLight2`), at 90% on hover and 80% pressed.

Controls have depth through their outline only: a vertical gradient over 3 pixels. In light mode the darker edge is at the
bottom, in dark mode the lighter one is at the top. Accent controls have the dark edge at the bottom. Pressed controls have a flat outline.

In high contrast use only the colours of `system().theme`, solid, and 2 pixel outlines.

## Movement

| | |
|---|---|
| Colour changes, switch knob size | 83 ms |
| Fast: scroll bar, slider dot back to rest | 167 ms |
| Normal: slider dot on hover and press, switch knob let go, things that move or grow | 250 ms |
| Curve | `cubic-bezier(0, 0, 0, 1)`: fast at the start, a long soft end |
| Scroll bar | widens after 400 ms, thins again after 500 ms |

## Materials

* Mica: windows that stay open. Mica Alt: windows with tabs in the title bar, for a stronger contrast. Both turn solid when the window is not active.
* Acrylic: menus and other things that come and go. Never two on top of each other.
