# HotDock

A dock for Windows 11 that takes the place of the taskbar.

I made this for myself. I wanted a floating glass dock with my apps and a few small
widgets on it, I wanted to know exactly what it does on my machine, and I wanted it to
feel smooth on a 144 Hz screen. It is built around how I use my own computer: two
monitors, Unity, Photoshop, Steam games and Wallpaper Engine all have to keep working.

It turned out well enough that I am putting it here. If it is useful to you, take it.
It is not a product, there is no roadmap promise and no support, but issues and ideas
are welcome.

> **Status: early.** This is a from-scratch rewrite in Rust of the dock I use every day.
> The foundation is done and tested; the dock itself is still a plain placeholder strip,
> so there is nothing to use yet.

## What works today

A dock that hides the taskbar has to be able to give it back, so that came first.
Whatever happens to HotDock, you are never left without a taskbar:

- Before the taskbar is touched, HotDock writes down how to restore it.
- A normal exit, a Windows sign-out or a crash inside HotDock restores it at once.
- A small watchdog process restores it when HotDock is ended from outside (End task,
  `taskkill`), then starts HotDock again, at most three times in five minutes.
- If all of that was skipped (power loss), the next start repairs it.
- Starting HotDock twice does not start a second dock.
- Rescue switch: `hotdock.exe --restore` brings the Windows taskbar back no matter what.

## What comes next

Roughly in this order, as I find the time:

1. **The dock itself**: pinned and running apps, window previews, drag to reorder.
2. **Shell pieces**: system tray, Start / Search / Quick Settings above the dock, a
   second monitor, full-screen apps.
3. **Widgets**: media, system gauges, Claude usage (read-only), GitHub activity, calendar.
4. **Settings** and a widget gallery.
5. **A proper release** you can install.

## How it is made

The design, the decisions and the testing are mine. The code is written together with
Claude (Anthropic's AI), which is why it shows up as a co-author on the commits. Every
change is built and tested on my own machine before it lands here.

HotDock's logo and icons are hand-drawn by me.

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

HotDock'u kendim için yaptım: Windows 11'de görev çubuğunun yerini alan, uygulamalarımın
ve birkaç küçük widget'ın durduğu bir dock. Güzel olunca buraya koydum; işine yarayan
alıp kullanabilir. Bir ürün değil, destek sözü yok. Şu an Rust ile baştan yazılıyor ve
erken aşamada: temel güvenlik kısmı hazır (HotDock nasıl kapanırsa kapansın Windows
görev çubuğu geri gelir), dock'un kendisi sırada.

## License

[MIT](LICENSE): use it, change it, share it; just keep the license file.

The typeface is [Inter](https://github.com/rsms/inter), which is built into the program. It has its own license, the SIL Open Font License: see `assets/fonts/OFL.txt`.
