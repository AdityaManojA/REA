# Bundled fonts

These font files are embedded in the rf binary (`crates/rf-render/src/fonts.rs`,
`include_bytes!`) and their licence files ship with the installer. Every file is the
original, unmodified file from the source below: not renamed, subset or converted.

**Source:** [github.com/google/fonts](https://github.com/google/fonts), commit
`5026800714d07231937d92eb4cceabf06e05d74e` (2026-11-26), directory `ofl/<dir>/` for each
family. The upstream repository and commit each family was built from are taken from that
directory's `METADATA.pb`.

**Licence:** all nine families are licensed under the SIL Open Font License, Version 1.1.
Each directory's `OFL.txt` is copied unchanged from the source directory; its licence body is
the standard OFL 1.1 text (identical across all nine), preceded by the copyright line quoted
below. Every `METADATA.pb` says `license: "OFL"`. Under the OFL the fonts may be bundled with
software but not sold on their own; documents made with them are not covered by the licence.

| Family | Dir | Files | Bytes | Licence | Copyright line (from `OFL.txt`) | Upstream (from `METADATA.pb`) |
|---|---|---|---:|---|---|---|
| Inter (default) | `inter` | `Inter[opsz,wght].ttf`, `Inter-Italic[opsz,wght].ttf` | 1,783,172 | OFL 1.1 | Copyright 2020 The Inter Project Authors (https://github.com/rsms/inter) | github.com/rsms/inter @ `66647c0bbbe41a850d79d9c76fb13add3378940f` |
| Roboto | `roboto` | `Roboto[wdth,wght].ttf`, `Roboto-Italic[wdth,wght].ttf` | 1,019,528 | OFL 1.1 | Copyright 2011 The Roboto Project Authors (https://github.com/googlefonts/roboto-classic) | github.com/googlefonts/roboto-classic @ `91d5d3e5b81efa04a77925cc609fdcdd7ee663d1` |
| IBM Plex Sans | `ibmplexsans` | `IBMPlexSans[wdth,wght].ttf`, `IBMPlexSans-Italic[wdth,wght].ttf` | 1,136,868 | OFL 1.1 | Copyright © 2017 IBM Corp. with Reserved Font Name "Plex" | github.com/googlefonts/plex @ `3e312890b3b9e47378b30dedfe4196a42151243c` |
| Noto Sans | `notosans` | `NotoSans[wdth,wght].ttf`, `NotoSans-Italic[wdth,wght].ttf` | 4,371,736 | OFL 1.1 | Copyright 2022 The Noto Project Authors (https://github.com/notofonts/latin-greek-cyrillic) | github.com/notofonts/latin-greek-cyrillic @ `c4a321e123e4d4ff315f57f4e0adf294fe3a95be` |
| Source Serif 4 | `sourceserif4` | `SourceSerif4[opsz,wght].ttf`, `SourceSerif4-Italic[opsz,wght].ttf` | 2,064,940 | OFL 1.1 | Copyright 2014 The Source Serif 4 Project Authors (https://github.com/adobe-fonts/source-serif) | github.com/adobe-fonts/source-serif @ `b3980ade53bb3d023a0006076d05349236b309b1` |
| Playfair Display | `playfairdisplay` | `PlayfairDisplay[wght].ttf`, `PlayfairDisplay-Italic[wght].ttf` | 579,412 | OFL 1.1 | Copyright 2017 The Playfair Display Project Authors (https://github.com/clauseggers/Playfair-Display), with Reserved Font Name "Playfair Display" | github.com/aaronbell/Playfair-Display @ `e9c6c4f96e929d6b39cf13d8349816c4424e4254` |
| Bebas Neue | `bebasneue` | `BebasNeue-Regular.ttf` | 61,400 | OFL 1.1 | Copyright © 2010 by Dharma Type. | github.com/dharmatype/Bebas-Neue @ `686d14af640c17af3691c597778f121d840d9051` |
| JetBrains Mono | `jetbrainsmono` | `JetBrainsMono[wght].ttf`, `JetBrainsMono-Italic[wght].ttf` | 378,764 | OFL 1.1 | Copyright 2020 The JetBrains Mono Project Authors (https://github.com/JetBrains/JetBrainsMono) | github.com/JetBrains/JetBrainsMono @ `19371302b95d218af43299bce79ddbddd0bc364d` |
| IBM Plex Mono | `ibmplexmono` | 14 static files: `IBMPlexMono-{Thin,ExtraLight,Light,Regular,Medium,SemiBold,Bold}.ttf` and the matching `…Italic.ttf` (`IBMPlexMono-Italic.ttf` for Regular) | 1,973,388 | OFL 1.1 | Copyright © 2017 IBM Corp. with Reserved Font Name "Plex" | github.com/googlefonts/plex @ `9ab3b5b3b96325fb20f365ee0804adca92024cbf` |

**Total:** 29 font files, 13,369,208 bytes (12.75 MiB).

Reserved Font Names apply to IBM Plex ("Plex") and Playfair Display: a modified version
could not use those names. These files are shipped unmodified.

To add or update a family: copy the font file(s) and the licence file exactly as shipped,
add a row here, add the files to `FONT_FILES` in `crates/rf-render/src/fonts.rs`, and run the
`rf-render` tests (one of them checks that every directory here has a licence file).
