# Vendored asset provenance

The review page serves these JavaScript/font files from its own token-protected
origin; no asset CDN or package manager is required at runtime. Project-owned
code is MIT, but these files retain their own terms. Complete direct and bundled
notices are provided in [NOTICE](../NOTICE) and the license files below. Embedded
legal comments and all shipped binary/minified bytes are preserved.

The scripts in `vendor/` are stored with gzip, as `NAME.gz`, and senpai sends them
that way. The names, sizes and digests here are those of the file inside. To make
one again: `gzip -9n < mermaid.min.js > mermaid.min.js.gz`. Another gzip can give
other compressed bytes; `node --test tests/test_diff_view.js` checks the file inside.

## Matching published builds

Versions below identify npm packages, not necessarily font design versions.
Source links identify a verified matching publication, not an unrecorded original
download URL. Publisher tarball integrity metadata was checked and shipped bytes
compared to archive members; the task-list wrapper and Allo are the stated exceptions.

| Shipped file | Matching package/publication | Archive member | Terms |
| --- | --- | --- | --- |
| `vendor/markdown-it.min.js` | [markdown-it 14.1.0](https://registry.npmjs.org/markdown-it/14.1.0) | `dist/markdown-it.min.js` | [MIT](vendor/LICENSE.markdown-it.txt), bundled dependencies in NOTICE |
| `vendor/markdown-it-task-lists.min.js` | [markdown-it-task-lists 2.1.0](https://registry.npmjs.org/markdown-it-task-lists/2.1.0) | `dist/markdown-it-task-lists.min.js`, existing wrapper modification | [ISC](vendor/LICENSE.markdown-it-task-lists.txt) |
| `vendor/markdown-it-footnote.min.js` | [markdown-it-footnote 4.0.0](https://registry.npmjs.org/markdown-it-footnote/4.0.0) | `dist/markdown-it-footnote.min.js` | [MIT](vendor/LICENSE.markdown-it-footnote.txt) |
| `vendor/highlight.min.js` | [@highlightjs/cdn-assets 11.10.0](https://registry.npmjs.org/%40highlightjs%2Fcdn-assets/11.10.0) | `highlight.min.js` | [BSD-3-Clause](vendor/LICENSE.highlight.js.txt) |
| `vendor/mermaid.min.js` | [mermaid 13.0.0](https://registry.npmjs.org/mermaid/13.0.0) | `dist/mermaid.min.js` | [MIT](vendor/LICENSE.mermaid.txt), ported code in NOTICE |
| `fonts/inter-latin-var.woff2` | [@fontsource-variable/inter 5.0.20](https://registry.npmjs.org/%40fontsource-variable%2Finter/5.0.20) | `files/inter-latin-wght-normal.woff2` | [OFL-1.1](fonts/OFL-inter.txt) |
| `fonts/source-serif-4-latin-var.woff2` | [@fontsource-variable/source-serif-4 5.0.20](https://registry.npmjs.org/%40fontsource-variable%2Fsource-serif-4/5.0.20) | `files/source-serif-4-latin-wght-normal.woff2` | [OFL-1.1](fonts/OFL-source-serif-4.txt), Reserved Font Name Source |
| `fonts/jetbrains-mono-400.woff2` | [@fontsource/jetbrains-mono 5.0.20](https://registry.npmjs.org/%40fontsource%2Fjetbrains-mono/5.0.20) | `files/jetbrains-mono-latin-400-normal.woff2` | [OFL-1.1](fonts/OFL.txt) |
| `fonts/jetbrains-mono-700.woff2` | Same JetBrains publication | `files/jetbrains-mono-latin-700-normal.woff2` | [OFL-1.1](fonts/OFL.txt) |
| `logos.json` | [simple-icons 16.41.0](https://registry.npmjs.org/simple-icons/16.41.0) | the path of 23 files in `icons/`, by file name | [CC0-1.0](https://creativecommons.org/publicdomain/zero/1.0/); the logos stay trademarks of their owners |
| `fonts/allo-latin-var.woff2` | [Allo 1.2.5](https://allo.joshpuckett.me/downloads/Allo-1.2.5.zip) | `fonts/webfonts/AlloVariableFriendly.woff2`, reduced as described below | [OFL-1.1](fonts/OFL-allo.txt), no Reserved Font Name |

Nerd-font names in CSS prefer fonts already installed on the user's system; no
Nerd Font binary is bundled. Fonts above, except Allo, are redistributed
unchanged with their names and OFL notices. Package 5.0.20 is the matching JetBrains publication;
current latest is not used as a substitute source/version claim.

Allo was reduced with fonttools 4.69.1 from an archive member with SHA-256
`4ca1c2d0ea559d193f638f3eefdad054b1eb838866eac115465556120a351ddb`:

```sh
pyftsubset AlloVariableFriendly.woff2 --flavor=woff2 --output-file=latin.woff2 \
  --layout-features=kern,liga,tnum,ccmp,mark,locl \
  --unicodes=U+0000-00FF,U+0131,U+0152-0153,U+02BB-02BC,U+02C6,U+02DA,U+02DC,U+2000-206F,U+20AC,U+2122,U+2190-2193,U+2212,U+2215
fonttools varLib.instancer latin.woff2 wght=400:800 opsz=16 -o allo-latin-var.woff2
```

The task-list file preserves its existing 22-character function/return wrapper
insertion relative to the 2.1.0 published minified build. Complete byte comparison
found only those insertions; all other code and the banner are unchanged. This is
a modified ISC distribution, not an assertion of byte-identical upstream content.
No other asset was upgraded or modified during public-readiness preparation.

## Bundled attribution and version limits

Mermaid 13.0.0 lists only packages of its own project as dependencies, and the
paths in the unminified `dist/mermaid.js` name no other source. Its package has no
source map. The file opens with the notices of the code that was ported into it
(BSD-3-Clause, ISC and MIT); NOTICE repeats them. The file holds more of them than
the `THIRD_PARTY_NOTICES` of the package. The tarball has the integrity
`sha512-0Uk8PJOpT+swi1Pl+tuja0rpeBFNpC8KXNQwFqyBvggxR3ywmM6fA4JJDSJCTjFvPHSjlly7dsuedjHZR4GGIQ==`.

Markdown-it's release commit `0fe7ccb4b7f30236fb05f623be6924961d296d3d`
has no dependency lock and its published browser build has no source map. Its
browser includes mdurl, uc.micro, linkify-it, punycode.js and entities; argparse is
CLI-only. The published dependency ranges and verified reference notice versions
are retained in NOTICE. Exact resolved browser dependency versions are not all
established; in particular entities 4.4.0/4.5.0 provide identical BSD-2-Clause
copyright/terms. Do not describe those references as an exact build lock.

## Shipped SHA-256

These digests cover the actual distributed bytes, of a script after decompression,, including the task-list
modification. They are content checks, not a security or vulnerability assessment.

| File | SHA-256 |
| --- | --- |
| `vendor/markdown-it.min.js` | `38c70a1e7ca91ab40e2d9e6e60129851a717ed1c7d4acbbdd41bf9503791cf68` |
| `vendor/markdown-it-task-lists.min.js` | `4f3b23f41bb3787957da2602fbccc4df0d017928c1fce62583159e096b832a81` |
| `vendor/markdown-it-footnote.min.js` | `d6fee58a3b56c5742fa18f3e01f1d317cc99975683ebd39c9195cb2aff0c2e42` |
| `vendor/highlight.min.js` | `471ef9ae90c407af440fcdc48edfeeb562106b3267bd12d99071c162fb52ed32` |
| `vendor/highlight-protobuf.min.js` | `22faafea7ddd968f9f4fd73791400c36a3e1a24005c86903dd7f6479cb144206` |
| `vendor/mermaid.min.js` | `bf855332d909c8a5ec994c173e012110dea009ff1fc5d562cd736a76d4971bc5` |
| `fonts/inter-latin-var.woff2` | `f052ee44c3728dfd23aba8a4567150bc314d23903026fbb6ad089422c2df56af` |
| `fonts/source-serif-4-latin-var.woff2` | `42c9a2125f752f225d8aa7b1d95075c4c6a7f91e78d521a50ae318b9ab15bd04` |
| `fonts/jetbrains-mono-400.woff2` | `7c53386f55c866c1b4c9309c4bcf74eda10896aab3a1780b0af5cc4976e27a27` |
| `fonts/jetbrains-mono-700.woff2` | `ed8b8f71b22bf3b6e1ec1cf9b24dd999785aae33d6256950c1f86c97e423b6ef` |
| `logos.json` | `a0ba4ea2abc06d6000edd3eda1afe70443c8ca5083228e6e033ea96c5ba13b2e` |
| `fonts/allo-latin-var.woff2` | `4ee0c976bf87b448fad968b027081f5e72afc8f02b296cf48def69f6a961f153` |

## Updating assets

An update is a separate reviewed change: establish the actual publication/build,
verify integrity and shipped hashes, retain complete direct/bundled copyright and
license terms, consider security/support effects, and run the existing renderer
and Markdown regressions. Do not strip banners, silently alter fonts/Reserved
Font Names or infer transitive licensing from a top-level SPDX label.
