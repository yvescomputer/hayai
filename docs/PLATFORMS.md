# Platforms

One code base, no feature flags to set: `cargo build` on each system makes the app for it. What a system does not have is left out quietly, never a
crash. [ARCHITECTURE.md](ARCHITECTURE.md) says how each of them is built.

| | Linux | macOS | Windows |
|---|---|---|---|
| Needs | Wayland, or X11 | macOS 14 | Windows 10 1703 |
| Draws with | Vulkan 1.3, else the processor | Metal | Vulkan 1.3, else the processor |
| The system's glass | blur behind windows where the desktop has it | Liquid Glass (macOS 26), vibrancy before | Mica, acrylic (Windows 11 22H2) |
| Title bar | the desktop's, or drawn by Hayai | the system's, or yours with its three buttons | the system's, or yours with snap layouts |
| Menu bar | in the window | the system's | in the window |
| Input methods | Wayland text input, XIM | yes | yes |
| Screen readers | AT-SPI | VoiceOver | UI Automation |
| File dialogs, notifications | desktop portal | yes | yes, without buttons on notifications |
| Panels, docks, overlays | layer shell, X11 | no | no |
| Real system controls | no | switch, slider, button, any `NSView` | no |
| `hayai dev` (live reload) | yes | yes | no |

## Where it has been tested

This is a young project. What is listed here has been seen working; everything else is written to the documentation and may surprise you.

| | Seen working | Not seen yet |
|---|---|---|
| Linux, Wayland | Sway and Hyprland, one NVIDIA card, several screens and scales, 60 to 240 Hz | AMD and Intel cards, GNOME, KDE, touch screens |
| Linux, X11 | Xwayland with Openbox and picom, typing through fcitx5 | Xorg on a real screen |
| macOS | macOS 27 on Apple silicon: all tests, all looks, the native controls | Intel Macs, how smooth it is on a screen (the test machine was locked) |
| Windows | Windows 11 in a virtual machine, drawn without a graphics card: all tests, snapping, scaling, the Japanese input method, drag and drop, dialogs, clipboard, notifications | any real graphics card, Mica and acrylic, touch, pen, Windows 10 |
| Screen readers | what they are told, checked by scripts | people using them |

If you try it on something in the right column, please open an issue and say how it went, also if it went well.

## Linux

Wayland is used if there is one, otherwise X11. `HAYAI_PLATFORM=x11` or `wayland` decides it by hand. The feature `x11` can be left out.

* The icon and the name in the dock come from a desktop file called like `WindowOptions::app_id`. `hayai build` makes one.
* `WindowKind::Panel` is for bars, docks, wallpapers and notices: see [the guide](GUIDE.md#bars-and-overlays-linux) and `examples/panel.rs`. GNOME has no layer shell, so
  there it is a normal window.
* Libraries of the desktop are loaded when needed: a program starts on machines without X11, without Vulkan or without a portal.

## macOS

```rust,ignore
col().native()                                        // Liquid Glass, or vibrancy on older systems
mac::native_switch(on)                                // a real NSSwitch
mac::native_view(|mtm| view)                          // any NSView
menu_bar([AppMenu::new("View", [item("Bigger", bigger).keys("cmd+k")])])
WindowOptions { decorations: false, traffic_lights: Some((24.0, 24.0)), ..Default::default() }
```

* Text is as bold as AppKit draws it. `Font::SANS` is San Francisco; the default is Inter, as everywhere.
* `hayai build` makes an `.app`. Notifications only work from one. Signing and notarising are up to you, with Apple's own tools.

## Windows

```rust,ignore
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]   // or a console opens too
WindowOptions { backdrop: Backdrop::Mica, background: Color::CLEAR, ..Default::default() }
```

* `.title_zone(Zone::Drag)`, `Zone::Maximize` and so on make your own title bar behave like the system's, with snap layouts.
* Icon, version and manifest: `tools/winres` in a build script, no Windows SDK needed. Without one, `hayai build` adds the icon.
* `Font::SANS` is Segoe UI, and smoothing follows the ClearType settings.

## Variables for trying things out

| | |
|---|---|
| `HAYAI_RENDERER=cpu` | draw with the processor, as on a machine without a usable GPU |
| `HAYAI_PLATFORM=x11`, `wayland` | which one to use on Linux |
| `HAYAI_SCALE=1.5` | the scale on X11 |
| `HAYAI_DECORATIONS=client` | Hayai's own title bar on Linux |
| `HAYAI_REDUCED_MOTION=1` | as if the person had asked for less movement |
| `HAYAI_A11Y=1` | switch accessibility on without a screen reader |
| `HAYAI_TRACE=1` | times of the start and of slow frames, on stderr |
| `HAYAI_VALIDATE=1` | Vulkan's validation layer, if it is installed |
| `HAYAI_HZ=120` | stands in for a sleeping display on a Mac |
| `HAYAI_OLD_GLASS=1` | the look before macOS 26 |
| `HAYAI_EDITOR="code -g {file}:{line}"` | what the inspector opens sources with |
