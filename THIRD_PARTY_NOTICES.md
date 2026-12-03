# Third-Party Notices & Attributions

Aagedal NLE Project Converter is licensed under the GNU General Public License v3.0 (GPL-3.0-or-later).

This project builds upon format research, design patterns, and MIT-licensed reference resources from the open-source post-production community:

## Ersiter/pr2resolve (MIT License)
- Source: https://github.com/Ersiter/pr2resolve
- Copyright (c) 2026 ersit
- Used for: DaVinci Resolve 21 minimal project archive template (`crates/nle-resolve/resources/resolve21_native_template.drp`) and documented native Resolve `.drp` / Premiere `.prproj` schema conventions (`SetupBA`, `MediaTimemapBA`, `FLStudioModelBA`, `Sm2SequenceLockableBlob`, `Sm2TiItemLockableBlob`, DRX grade attachment).

```text
MIT License

Copyright (c) 2026 ersit

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## ChatOctopus/timeline (MIT License)
- Source: https://github.com/ChatOctopus/timeline
- Copyright (c) 2026 Chat Octopus
- Architectural inspiration for exact rational-time canonical intermediate representation (`Rational { num, den }`) across FCPXML, XMEML, and OTIO adapters.

## lucuma13/prem-down (MIT License)
- Source: https://github.com/lucuma13/prem-down
- Copyright (c) 2026 Luis Gómez Gutiérrez
- Format research and ablation-verified Adobe Premiere Pro project (`.prproj`) and Production (`.prodset`) downgrade rules (`crates/nle-premiere/src/downgrade.rs`): release-to-schema version table (`CS4` v22 through `2027` v46), Premiere Pro 2026+ sparse-to-dense `<VideoComponentParam>` `<LowerBound>`/`<UpperBound>` sentinel reconstruction (`false`/`true` plus Lumetri Color `0fde4e9f-f895-4ba3-b0fe-9a6feafda583` `u64::MAX` override), and `.prodset` UTF-8 ↔ UTF-16LE encoding / `mMinCompatibleProjectVersion` conventions.

```text
MIT License

Copyright (c) 2026 Luis Gómez Gutiérrez

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
