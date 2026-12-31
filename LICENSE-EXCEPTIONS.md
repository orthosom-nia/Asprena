# What applies to which part of Asprena

Copyright (C) 2026 Asprena contributors

Asprena is free software: you can redistribute it and/or modify it under the
terms of the GNU General Public License as published by the Free Software
Foundation, either version 3 of the License, or (at your option) any later
version. It comes without any warranty. The full text is in `LICENSE`.

## Plugins: additional permission under GNU GPL version 3, section 7

A plugin is a separate work that Asprena loads while it runs and that works with
Asprena only through the interface declared in `docs/asprena_plugin.h`. The
copyright holders of Asprena give you permission to combine Asprena with plugins,
and to convey the combination, whatever the license of the plugins is. The
plugins keep their own license; the GNU GPL applies to the rest.

If you modify Asprena, you may extend this permission to your version, but you
do not have to.

## The plugin interface and SDK: MIT

These may be copied into plugins under any license. They are under the MIT
license (`LICENSE-MIT`), not the GNU GPL:

- `docs/asprena_plugin.h`
- `crates/asprena-plugin/`
- the code in `docs/PLUGIN_AI.md`

## The name and the icon: not licensed

The name "Asprena" and its icon (`assets/icons/`, `tools/icon/`, and the pictures
made from them) are not covered by the licenses above. You may use them to share
unmodified copies of Asprena and to write about it. Give another app, or a
modified version that you distribute, its own name and icon.

## Third-party parts

They keep their own licenses: see `THIRD_PARTY_NOTICES.md` and `licenses/`.
