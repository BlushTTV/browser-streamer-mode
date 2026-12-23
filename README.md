<div align="center">

<img src="bilder/icon.png" width="112" alt="Browser Streamer Mode">

# Browser Streamer Mode

**Verdeckt beim Streamen die Adresszeile deines Browsers** — für Discord, OBS und Co. unter Windows

**[Deutsch](#deutsch)** · [English](#english)

**Lizenz: [MIT](LICENSE)**

[![Download](https://img.shields.io/badge/Download-Windows-2ea043?style=for-the-badge)](https://github.com/BlushTTV/browser-streamer-mode/releases/latest)
[![Fragen? Komm auf Discord](https://img.shields.io/badge/Discord-Fragen%20und%20Austausch-5865F2?style=for-the-badge&logo=discord&logoColor=white)](https://discord.com/invite/sW4CYXz8QA)

</div>

---

<a name="deutsch"></a>

## Deutsch

Der Balken steckt fest im Browser-Fenster. Er bewegt sich mit und ist auch dann zu sehen, wenn du nur das Browser-Fenster überträgst. Klicks gehen einfach hindurch, du kannst die Adresszeile also normal benutzen.

### So sieht es aus

**Ohne** das Programm:

![Browser-Fenster mit lesbarer Adresse](bilder/vorher.png)

**Mit** Abdeckung:

![Die Adresszeile ist hinter einem Milchglas-Balken verschwunden](bilder/nachher.png)

Mit **Tabs verdecken**:

![Tabs und Adresszeile sind verdeckt](bilder/tabs.png)

### Starten

1. `BrowserStreamerMode.exe` unter [Releases](https://github.com/BlushTTV/browser-streamer-mode/releases/latest) herunterladen.
2. Doppelklick. Neben der Uhr erscheint das lila-blaue Symbol (evtl. hinter dem kleinen Pfeil ^).
3. Vor dem ersten Stream kurz in der Vorschau nachsehen, ob der Balken da ist.

Windows warnt beim ersten Start möglicherweise, weil die EXE nicht signiert ist. Wer ihr nicht vertraut, kann das Programm aus dem Quelltext selbst bauen.

### Bedienung

<img src="bilder/menue.png" alt="Menü des Programms">

- **Strg+Alt+H** schaltet die Abdeckung an und aus. Unter „Einstellungen“ lässt sich das ändern.
- **Tabs verdecken** deckt zusätzlich die Tab-Leiste ab.
- **Einstellungen**: Tastenkombi, Start mit Windows (anfangs aus) und Sprache (Deutsch oder Englisch).
- Lila-blaues Symbol = an, graues Symbol mit rotem Zeichen = aus.

### Browser

Getestet ist das Programm mit **Brave** unter Windows 11. Erkannt werden außerdem Chrome, Edge, Chromium, Opera, Vivaldi, Thorium, Firefox, LibreWolf, Waterfox, Floorp und Zen. Dort bitte vorher selbst ausprobieren.

### Was nicht verdeckt wird

- Vorschläge, die beim Tippen unter der Adresszeile aufklappen
- die Link-Anzeige unten links und die Lesezeichen-Leiste
- Adressen, die auf der Webseite selbst stehen
- eine Leiste, die der Browser im Vollbild (F11) ausfährt, wenn nur das Fenster übertragen wird

Das Programm ist eine Hilfe und keine Garantie. Bei wirklich vertraulichen Seiten lieber gar nicht übertragen.

### Datenschutz

Das Programm fragt Windows nur nach der **Lage** des Adressfelds, die Adresse selbst liest es nicht aus. Um zu prüfen, ob der Balken wirklich deckt, macht es kurz ein Bild vom oberen Teil des Fensters. Das bleibt im Arbeitsspeicher und wird sofort verworfen. Es wird nichts ins Internet gesendet.

### Selbst bauen

Benötigt werden [Rust](https://rustup.rs) mit der Toolchain `stable-x86_64-pc-windows-gnu` und MinGW-w64 (z. B. [WinLibs](https://winlibs.com)). `gcc` und `windres` müssen im `PATH` liegen.

```
cargo build --release
```

Fragen oder eine Idee? [Komm auf Discord](https://discord.com/invite/sW4CYXz8QA).

---

<a name="english"></a>

## English

**Hides your browser's address bar while you stream** — for Discord, OBS and the like on Windows.

The bar sits inside the browser window itself. It moves along with it and stays visible even if you only share the browser window. Clicks pass straight through, so you can keep using the address bar as usual.

### What it looks like

**Without** the program:

![Browser window with a readable address](bilder/vorher.png)

**With** the cover on:

![The address bar is hidden behind a frosted bar](bilder/nachher.png)

With **Cover tabs**:

![Tabs and address bar are covered](bilder/tabs.png)

### Getting started

1. Download `BrowserStreamerMode.exe` from [Releases](https://github.com/BlushTTV/browser-streamer-mode/releases/latest).
2. Double-click it. The purple-blue icon appears next to the clock (it may be behind the small ^ arrow).
3. Before your first stream, check the preview to make sure the bar is there.

Windows may show a warning on first launch because the EXE is not signed. If you would rather not trust it, you can build the program from source.

### Usage

<img src="bilder/menu-en.png" alt="The program's menu">

The program starts in German on a German Windows and in English everywhere else. You can switch under **Settings** (**Einstellungen** in German).

- **Cover** turns the bar on and off, and so does **Ctrl+Alt+H**.
- **Cover tabs** also covers the tab strip.
- **Settings**: choose a different shortcut, start with Windows (off by default) and switch the language.
- **Quit** closes the program.
- Purple-blue icon = on, grey icon with a red sign = off.

### Browsers

Tested with **Brave** on Windows 11. Chrome, Edge, Chromium, Opera, Vivaldi, Thorium, Firefox, LibreWolf, Waterfox, Floorp and Zen are recognised too, but please try those yourself first.

### What is not covered

- suggestions that drop down below the address bar while you type
- the link preview at the bottom left and the bookmarks bar
- addresses shown on the web page itself
- a toolbar the browser slides out in full screen (F11) when only the window is shared

This program is a helper, not a guarantee. For truly confidential pages, better not to share at all.

### Privacy

The program only asks Windows for the **position** of the address field, it does not read the address itself. To check that the bar really covers it, it briefly takes an image of the top part of the window. That image stays in memory and is discarded right away. Nothing is sent to the internet.

### Building it yourself

You need [Rust](https://rustup.rs) with the `stable-x86_64-pc-windows-gnu` toolchain and MinGW-w64 (e.g. [WinLibs](https://winlibs.com)). `gcc` and `windres` must be in your `PATH`.

```
cargo build --release
```

Questions or an idea? [Join the Discord](https://discord.com/invite/sW4CYXz8QA).

---

<div align="center">

© 2026 [BlushTTV](https://github.com/BlushTTV) · [MIT](LICENSE)

</div>
