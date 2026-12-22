# chad

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="dark.png">
  <img src="light.png" width="400" alt="A menu with four pins on F1 to F4 and nine recent clips on 1 to 9. Each has the icon of the program it came from, one of them is a picture.">
</picture>

Clipboard history for Windows. It takes Win+V away from the one Microsoft ships. One exe, about 440 KB. No installer, no tray icon, no settings.

I wrote it because theirs hangs on me, and it got worse the more I pinned.

Ten openings each on my PC, timed from the key press. Medians.

                  window up    done drawing    memory
    Windows 11    53 ms        565 ms          73 MB
    chad          10 ms        39 ms           2.6 MB

Both had 9 pins, chad had 477 clips on top. Memory is the number Task Manager shows. For Windows that's TextInputHost.exe, which draws the emoji panel too.

It looks like any other menu in Windows 11 and follows dark and light. A chad is the bit of paper that falls out when you punch a card.

## Install

Get chad.exe from the releases, run it, press Take over.

Your Windows pins come over first and get read back from disk. Then the Windows history goes off and Explorer restarts once, which is what frees Win+V. Folder windows close and running file copies stop, so let those finish. The exe copies itself to `%LOCALAPPDATA%\chad`, so you can throw the download away.

It isn't signed and SmartScreen will complain. More info, Run anyway. Or build it yourself, see below.

## Keys

    win+v            open, again to close
    1 to 9           paste a recent clip
    f1 to f10        paste a pin
    enter            paste the selected one
    shift+enter      the same without its formatting, a picture as a PNG file
    letters          search
    space            look inside, right arrow while searching
    tab              pin or unpin
    shift+up/down    move a pin
    del              remove, twice for a pin
    shift+del twice  clear everything that isn't pinned

Hold win and tap v to walk down the list. Let go to paste.

The mouse works too.

## How it works

The panel never takes the focus. Whatever you were typing in stays in front, and that's where the paste goes. The keys are plain `RegisterHotKey` ones, taken when the panel opens and given back when it closes. There's no keyboard hook and no network code.

Every clip is a file: compressed, AES-256-GCM, with a random key that DPAPI wraps for your Windows account. The order and the F key are in the file name. Pinning is a rename and there's no index to break. It keeps 500 clips or 128 MB. Pins don't count.

A picture is kept once, as the PNG if the program that copied it gave one. When you paste it the clipboard gets promises: a PNG, a bitmap with its transparency, and one with the transparent parts on white for the programs that would show them black. chad makes the one the program asks for, when it asks. With a folder in front the picture arrives as a PNG file, and shift+enter does that anywhere. Those files go to `%TEMP%\chad`, they are not encrypted, and chad clears them out once they are a day old.

One thread does all the clipboard and disk work, another one draws. If a program hangs halfway through a copy, the first one waits and the panel still opens.

Clips that a password manager marks as private are skipped.

Rust, with `windows-sys` as the only dependency.

## What it changes

All of it under `HKEY_CURRENT_USER`, no admin needed.

    Software\Microsoft\Clipboard
        EnableClipboardHistory = 0
    Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced
        DisabledHotkeys = V
    Software\Microsoft\Windows\CurrentVersion\Run
        chad
    Software\Microsoft\Windows\CurrentVersion\App Paths\chad.exe
    Software\Microsoft\Windows\CurrentVersion\Uninstall\chad
    Software\chad
        the old values

## Undo

Uninstall it in Settings like anything else, or Win+R, `chad undo`. Windows gets its history, its pins and Win+V back, and Explorer restarts once more. While it starts it can miss a Win+V, so give it a moment. Your clips stay in `%LOCALAPPDATA%\chad` until you delete the folder.

## Limits

- Windows that run as admin don't take keys from a normal program. chad puts the clip on the clipboard and you press ctrl+v yourself.
- The Start menu draws over everything, so with Start open the panel goes to the left edge.
- No screen reader support yet.
- No IME in the search.
- Emoji are black and white.
- I only run Windows 11. 10 should work, I haven't tried it.

## Build

    cargo build --release

Rust 1.95 or newer and the MSVC build tools.

## License

MIT
