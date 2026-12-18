# Bundled fonts

GridFlow draws every report (the Sankey SVG and PNG, and the PDF) with **Inter**, bundled in the
program so that the output looks the same on every machine and never depends on the fonts
installed on the system (owner decision D5-A). The API embeds these files with `include_bytes!`
(`crates/api/src/reports/fonts.rs`), and a unit test checks each one against the SHA-256 below.

- **Font:** Inter, version 4.1 (font revision `4.001;git-9221beed3`), by The Inter Project Authors.
- **Source:** the official release <https://github.com/rsms/inter/releases/tag/v4.1>, asset
  `Inter-4.1.zip` (<https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip>,
  33,707,794 bytes, SHA-256 `9883fdd4a49d4fb66bd8177ba6625ef9a64aa45899767dde3d36aa425756b11e`).
- **Files taken:** the static TrueType fonts from `extras/ttf/` (not the variable font) and the
  licence `LICENSE.txt`, saved here unchanged as `OFL.txt`.
- **Licence:** SIL Open Font License, Version 1.1 (see [OFL.txt](OFL.txt)). The fonts may be
  bundled and redistributed with GridFlow; they must keep this licence and may not be sold on
  their own.

| File | From the zip | Bytes | SHA-256 |
| --- | --- | ---: | --- |
| `Inter-Regular.ttf` | `extras/ttf/Inter-Regular.ttf` | 411,640 | `40d692fce188e4471e2b3cba937be967878f631ad3ebbbdcd587687c7ebe0c82` |
| `Inter-Medium.ttf` | `extras/ttf/Inter-Medium.ttf` | 417,300 | `97ad806f526e41546d46365bb3a393145f75b7b1568913db74549ad8b8dba872` |
| `Inter-SemiBold.ttf` | `extras/ttf/Inter-SemiBold.ttf` | 419,744 | `78a843fade9d4612a5567302fb595b56976eb5fcebf4fea5a5912d638bafcde3` |
| `Inter-Bold.ttf` | `extras/ttf/Inter-Bold.ttf` | 420,428 | `288316099b1e0a47a4716d159098005eef7c0066921f34e3200393dbdb01947f` |
| `OFL.txt` | `LICENSE.txt` | 4,380 | `262481e844521b326f5ecd053e59b98c8b2da78c8ee1bdbb6e8174305e54935a` |

To update: download a newer official release, replace the files, and update this table and the
checksums in `crates/api/src/reports/fonts.rs` (the test fails until both agree).
