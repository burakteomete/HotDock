<p align="center">
  <img src="docs/images/logo.png" alt="HotDock" width="380">
</p>

<p align="center">A dock for Windows 11 that takes the place of the taskbar.</p>

<p align="center">
  <img src="docs/images/hero.webp" alt="A desktop with palm trees at sunset and HotDock along the bottom edge in place of the taskbar">
  <br>
  <sub>Wallpaper: <a href="https://steamcommunity.com/sharedfiles/filedetails/?id=3102260128">GTA VI + GTA V Pause theme</a> by somarali on the Steam Workshop, made from the GTA VI teaser art by Rockstar Games.</sub>
</p>

I made this for myself. I wanted a floating glass dock with my apps and a few small
widgets on it, I wanted to know exactly what it does on my machine, and I wanted it to
feel smooth on a 144 Hz screen. It is built around how I use my own computer: two
monitors, Unity, Photoshop, Steam games, etc.

It turned out well enough that I am putting it here. If it is useful to you, take it.
It is not a product and there is no support, but issues and ideas are welcome.

## What it does

- Your pinned and open apps, with window previews, jump lists and a right-click menu in
  the same glass as the dock.
- Drag apps to reorder them; drop one onto another to make a group, as on a phone.
- Widgets, all optional: media, system (GPU temperature, CPU, memory), Claude usage and
  GitHub activity (both off until you turn them on), the notification area, network and
  sound, date and time, show desktop. Add them from a gallery and arrange them on the
  dock itself.
- Frosted or clear glass, three sizes, floating or attached to the edge, ready-made
  themes. The dock can take on the colours of an app that fills the screen.
- Hides never, always or only when a window reaches it. A dock on every screen you want.
- Everything in Turkish and English.

<p align="center">
  <img src="docs/images/widgets.gif" alt="The pointer rests on the media widget, which widens to show its buttons, then on the Claude usage widget, which shows the weekly limit too">
</p>

<p align="center">
  <img src="docs/images/popups.png" alt="A group's panel with two apps, and window previews of three differently shaped windows">
</p>

<p align="center">
  <img src="docs/images/app-colours.gif" alt="A dark window fills the screen and the dock takes on its colours; the window closes and the dock is glass again">
</p>

<p align="center">
  <img src="docs/images/edit-mode.gif" alt="Editing the dock: every widget has a red remove button, and the GitHub widget is dragged past the system widget and back">
</p>

<p align="center">
  <img src="docs/images/settings.png" alt="The settings window, on the Dock page" width="760">
</p>

## Your taskbar always comes back

A dock that hides the taskbar has to be able to give it back, so that came first.
A normal exit, a crash, signing out or shutting down restores it at once. If HotDock is
ended from outside (End task), a small watchdog restores it and starts HotDock again.
If the power goes, the next sign-in repairs it. And `hotdock.exe --restore` brings the
Windows taskbar back no matter what.

## Installing

1. Download the zip from [Releases](https://github.com/burakteomete/HotDock/releases)
   and unpack it anywhere.
2. Start `hotdock.exe`. Windows will probably say "Windows protected your PC", because
   the program is not signed (a certificate costs money every year). Choose
   **More info → Run anyway**.
3. In the settings window, choose **Kur** (Install) on the Home page. HotDock copies
   itself to `%LOCALAPPDATA%\Programs\HotDock` and adds itself to the Start menu and to
   Windows' list of installed apps. No administrator rights are needed.

To update, start the new `hotdock.exe` and install it the same way. To uninstall, use
**Settings → Apps** in Windows or **Kaldır** on the Home page.

Tested on Windows 11 25H2. Windows 10 may work but is not tested.

## How it is made

The design, the decisions and the testing are mine. The code is written together with
Claude (Anthropic's AI), which is why it shows up as a co-author on the commits. Every
change is built and tested on my own machine before it lands here, and GitHub builds
every push from source on a clean machine.

HotDock's logo and icons are hand-drawn by me.

## Building

You need Rust (stable, MSVC toolchain) on Windows.

```
cargo build --release
```

`target\release\hotdock.exe` is the dock. `hdtest.exe` next to it is the test program:
it drives HotDock with the mouse and the keyboard and checks that the taskbar comes back
however HotDock ends. It moves the mouse for a few minutes, so leave the computer alone
meanwhile, and run it only while no HotDock is running: `target\release\hdtest.exe out`

No prebuilt binaries are part of this repository. Releases are built by GitHub from the
tagged source (`.github/workflows`).

## Privacy

HotDock collects nothing and sends nothing: no telemetry, no update checks. The Claude
and GitHub widgets are off until you turn them on, and talk only to that service.
Everything else stays on your machine. The details are in [PRIVACY.md](PRIVACY.md).

## Türkçe

HotDock'u kendim için yaptım: Windows 11'de görev çubuğunun yerini alan, uygulamalarımın
ve birkaç küçük widget'ın durduğu cam bir dock. Güzel olunca buraya koydum; işine yarayan
alıp kullanabilir. Bir ürün değil, destek sözü yok, ama sorunlar ve fikirler için Issues
açık.

Kurmak için [Releases](https://github.com/burakteomete/HotDock/releases) sayfasından
zip'i indir, `hotdock.exe`'yi çalıştır. Windows "Windows bilgisayarınızı korudu" derse
(program imzasız) **Ek bilgi → Yine de çalıştır** de. Ayarlar penceresinde Ana sayfa'daki
**Kur** düğmesi HotDock'u kurar; yönetici izni gerekmez. Kaldırmak için Windows Ayarlar →
Uygulamalar ya da Ana sayfa'daki **Kaldır**. HotDock nasıl kapanırsa kapansın görev çubuğun
geri gelir.

## License

[MIT](LICENSE). The typeface is [Inter](https://github.com/rsms/inter), under the SIL Open
Font License (`assets/fonts/OFL.txt`). The licenses of the Rust crates HotDock is built
with are in [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt).
