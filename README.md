# HotDock

A dock for Windows 11 that takes the place of the taskbar: a floating glass bar with
your apps and a row of small widgets. Written in Rust, drawn natively, no telemetry.

> **Status: early.** The foundation is in place and tested; the dock itself is still a
> plain placeholder strip. Do not expect a usable dock yet.

## What works today

HotDock replaces the Windows taskbar, so the first thing it has to get right is giving
it back. Whatever happens to HotDock, you are never left without a taskbar:

- Before the taskbar is touched, HotDock writes down how to restore it.
- A normal exit, a Windows sign-out or a crash inside HotDock restores it at once.
- A small watchdog process restores it when HotDock is ended from outside (End task,
  `taskkill`), then starts HotDock again, at most three times in five minutes.
- If all of that was skipped (power loss), the next start repairs it.
- Starting HotDock twice does not start a second dock.
- Rescue switch: `hotdock.exe --restore` brings the Windows taskbar back no matter what.

## Roadmap

1. **Foundation** (done): single instance, taskbar takeover and restore, watchdog.
2. **Dock core**: pinned and running apps, window previews, drag to reorder, jump lists.
3. **Shell pieces**: system tray, Start / Search / Quick Settings above the dock, more
   than one monitor, full-screen apps.
4. **Widgets**: media, system gauges, Claude usage (read-only), GitHub activity, calendar.
5. **Settings** and a widget gallery.
6. **Release**: installer and signed-off builds from CI.

## Building

You need Rust (stable, MSVC toolchain) on Windows 10 or 11.

```
cargo build --release
```

`target\release\hotdock.exe` is the dock. `hdtest.exe`, built next to it, is the test
program: it starts HotDock, ends it in every way that matters and checks that the
taskbar came back. Run it only while no HotDock is running:

```
target\release\hdtest.exe out
```

Nothing is downloaded at run time and no prebuilt binaries are part of this repository.

## Privacy

HotDock collects nothing and sends nothing. Widgets that talk to a service (your own
Claude or GitHub account) are off until you turn them on, and talk only to that service.
The log stays on your machine (`%LOCALAPPDATA%\HotDock\log.txt`).

## Türkçe

HotDock, Windows 11'de görev çubuğunun yerini alan bir dock: uygulamalarınız ve küçük
widget'lar için yüzen bir cam bar. Rust ile yazılıyor, telemetri yok. Proje henüz
başlangıç aşamasında: şimdilik temel güvenlik kısmı hazır (HotDock nasıl kapanırsa
kapansın Windows görev çubuğu geri gelir), dock'un kendisi sırada.

## License

[MIT](LICENSE)
