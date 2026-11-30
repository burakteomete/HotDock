# Privacy

HotDock collects nothing about you and sends nothing anywhere. There is no telemetry, no
analytics, no crash reporting and no update check. This page lists everything it does
that touches the network or leaves something on your computer.

## The network

HotDock connects to the internet only for the two widgets that show something from an
account of yours, and only after you turn them on. Both are off at first.

- **Claude usage** talks only to `api.anthropic.com`. To ask how much of your Claude limits
  you have used, it reads the sign-in that Claude Code already keeps on your computer
  (`%USERPROFILE%\.claude\.credentials.json`): only the access token and when it expires.
  It never refreshes that sign-in, never writes to the file, and never keeps or logs the
  token. It asks every few minutes while the widget is on the dock.
- **GitHub activity** talks only to `api.github.com`. It uses a key (a fine-grained
  personal access token) that you create on GitHub and paste into the settings yourself;
  reading public repositories is all it needs. The key is kept encrypted with Windows'
  own data protection (only your Windows account can read it) in
  `%LOCALAPPDATA%\HotDock\github.key`. It is never written to the settings file or the
  log. "Anahtarı kaldır" (Remove key) deletes it.

The settings window is drawn by Microsoft's WebView2 (part of Windows 11), but its pages
come from inside the program, not from the internet. The links in it (source code,
issues, releases) open in your browser only when you click them.

## What stays on your computer

In `%LOCALAPPDATA%\HotDock`:

- `settings.json`: your settings, your pinned apps, groups and their order.
- `log.txt` (and `log.old.txt` once it passes 2 MB): what HotDock did, for finding
  problems. It names programs (for example `spotify.exe`), never window titles, what
  you are playing, your files or your keys. It is never sent anywhere.
- `restore.json`, only while HotDock has the taskbar: how to give it back.
- `restarts.json`: when the watchdog last restarted HotDock.
- `github.key`, only if you saved a GitHub key.
- `WebView`: the settings window's own browser data.
- `start.png`, only if you put one there for the Start button.

When you install HotDock, the program goes to `%LOCALAPPDATA%\Programs\HotDock`.

## What HotDock writes in Windows

Only what you ask for, and all of it for your Windows account alone:

- "Start with Windows" adds a `HotDock` value to your startup list
  (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`).
- While HotDock has the taskbar, a one-time `HotDock.Rescue` value under `RunOnce`
  stands by: if the computer goes off before HotDock could give the taskbar back, it
  gives it back at your next sign-in. It is removed as soon as the taskbar is back.
- Installing adds a Start menu shortcut and lists HotDock under Settings → Apps
  (`HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\HotDock`). The desktop
  shortcut is made only if you ask for it.
- While it runs, HotDock sets the Windows taskbar to hide and puts it back when it ends.

Uninstalling removes all of the above; you choose whether `%LOCALAPPDATA%\HotDock` (your
settings) goes too.

## What HotDock reads from Windows

To show the dock, HotDock reads, on your computer only: your open windows and their
programs, the taskbar's pinned apps (once, at the first start), jump lists, the
notification area's icons, what is playing (Windows' media controls), the network and
sound status, and processor, memory and graphics card readings. None of it is stored
beyond what is listed above, and none of it leaves your computer.
