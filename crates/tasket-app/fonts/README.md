# Fonts compiled into the app

Tasket is under the AGPL 3.0, and these files become part of its binary, so each is under
a licence the AGPL can take in. Fonts under the SIL Open Font License are left out for
that reason: its condition 5 keeps a font under the OFL and no other licence.

| File | Family | From | Licence |
| --- | --- | --- | --- |
| `Roboto-Regular.ttf`, `Roboto-Italic.ttf`, `Roboto-Medium.ttf`, `Roboto-Bold.ttf`, `RobotoCondensed-Bold.ttf` | Roboto 2.138 | https://github.com/googlefonts/roboto, Copyright 2011 Google Inc. | Apache 2.0 (`LICENSE-Apache-2.0.txt`) |
| `RobotoMono-Regular.ttf` | Roboto Mono 3.000 | https://github.com/googlefonts/robotomono, Copyright 2015 The Roboto Mono Project Authors | Apache 2.0 (`LICENSE-Apache-2.0.txt`) |
| `Tasket-Icons.ttf` | Tasket Icons | built by `icons.py` in this folder | Tasket's own (AGPL 3.0) |

Each font file names its licence in its `name` table. The Apache License 2.0 is
compatible with version 3 of the GPL, and so with the AGPL
(https://www.gnu.org/licenses/license-list.html#apache2).

Roboto has no arrows and no check mark, which is why the icons are a font of their own.
Iced compiles an icon font of its own into every app (`Iced-Icons`, made with Fontello);
Tasket draws nothing with it.
