<p align="center">
  <img src="art/logo.png" width="760" alt="chad, printed on a punch card. The holes are real punch card code and read: chad, the bit of paper that falls out when you punch a card.">
</p>

I copy and paste all day. The Windows clipboard history kept hanging on me, worse with every pin. So I built my own.

chad takes over Win+V. Same key, looks like the rest of Windows 11, and your pins come along. One exe, 440 KB. No tray icon, no settings, nothing goes online.

<p align="center">
  <img src="art/demo.gif" width="760" alt="Two Notepad windows side by side getting the same keys at the same time. On the right chad's list is there at once and the text is pasted while the Windows panel on the left is still open.">
</p>

Same keys, same clips, real time. That's a test VM with no graphics card, so both are slower there than on a desk.

## Numbers

                  window up    done drawing    memory
    Windows 11    53 ms        565 ms          73 MB
    chad          10 ms        39 ms           2.6 MB

My PC, ten openings each, timed from the key press, medians. Both had 9 pins, chad had 477 clips on top. Memory is what Task Manager shows, for Windows that's TextInputHost.exe.

On the VM, six rounds of ten: theirs had the window up in 36 to 72 ms and was done drawing in 364 to 491, chad in 3 to 4 and 55 to 85. Memory 155 to 204 MB against 1.6. The first opening after the clipboard service starts took theirs 0.5 to 1.4 s, chad's first one 5 to 38 ms.

The list has a thread of its own. When some program sits on the clipboard, it still opens and tells you which one.

Time yours with `cargo run --release --example stopwatch`. It works on theirs and on mine.

## Get it

Download [chad.exe](https://github.com/ZX41R/chad/releases/latest/download/chad.exe), run it, press Take over. Your Windows pins get copied first. Then Explorer restarts once, that's what lets go of Win+V.

It isn't signed, so SmartScreen will nag. More info, Run anyway. Or build it yourself with `cargo build --release`.

Don't like it? Settings, Installed apps, chad, Uninstall. Windows gets Win+V and its pins back.

## Keys

    win+v            open, again to close
    1 to 9           paste a recent clip
    f1 to f10        paste a pin
    enter            paste the selected one
    shift+enter      the same without its formatting, a picture as a PNG file
    letters          search
    space            look inside
    tab              pin or unpin
    shift+up/down    move a pin
    del              remove, twice for a pin
    shift+del twice  clear everything that isn't pinned

Hold win and tap v to walk down the list, let go to paste.

Click a text item to keep its formatting. To paste without formatting, move the pointer over the item and click **Aa** on the right.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="art/dark.png">
  <img src="art/light.png" width="360" alt="The list with four pins on F1 to F4 and nine recent clips on 1 to 9. Each has the icon of the program it came from, one of them is a picture.">
</picture>

## Inside

- The panel never takes the focus, so the paste lands where you were typing.
- No keyboard hook and no network code. The keys are plain `RegisterHotKey` ones, held only while the panel is open.
- Every clip is its own file, compressed and encrypted with AES-256-GCM. The key is wrapped by DPAPI for your Windows account. It keeps 500 clips or 128 MB, pins don't count.
- Clips that a password manager marks as private are skipped.
- A picture is kept once and handed out in the shape the program asks for: PNG, a bitmap with its transparency, or one on white for the programs that would show it black. With a folder in front it lands as a PNG file.
- Rust, with `windows-sys` as the only dependency.

<details>
<summary>What it changes on your PC</summary>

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

The exe copies itself to `%LOCALAPPDATA%\chad` and keeps the clips there. Pictures pasted as files go through `%TEMP%\chad`, unencrypted, and are cleared out after a day. Uninstalling puts the registry back and leaves the clips until you delete the folder.

</details>

## Not yet

- Windows that run as admin don't take keys from a normal program. chad puts the clip on the clipboard and you press ctrl+v yourself.
- With the Start menu open the panel goes to the left edge, Start draws over everything.
- No screen reader support.
- No IME in the search.
- Emoji are black and white.
- I only run Windows 11. 10 should work, I haven't tried it.

A chad is the bit of paper that falls out when you punch a card. The holes in the logo are real punch card code and say just that.

MIT
