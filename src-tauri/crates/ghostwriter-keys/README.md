# ghostwriter-keys

Global keyboard shortcuts for Rust on macOS, Windows and Linux. A hotkey can
be a key with modifiers, a bare key, or modifiers alone, and a registered
hotkey can be blocked from reaching the focused application. A raw event
listener is included for "press the keys you want" recording screens.

On Linux the process reads `/dev/input/event*` through evdev, which needs
membership in the `input` group or a udev rule granting access to those nodes
and to `/dev/uinput` (the latter only for blocking).

Licensed MIT, see `LICENSE`.
