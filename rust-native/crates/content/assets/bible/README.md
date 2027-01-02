# Bundled Bible translations

These 14 JSON corpora mirror the Electron `origin/main` manifest at
`src/data/bibles/` (12 English plus 2 Swahili). They are embedded in the native
binary and installed offline by default, matching Electron's "Offline" version
list.

| File | Translation | Language | Licence / distribution status | Source |
| --- | --- | --- | --- | --- |
| `swahili-suv.json` | Biblia Takatifu (SUV - Swahili Union Version) | Swahili | Copyright Bible Society of Tanzania; bundled offline, export gated | <https://www.biblesociety.or.tz/> |
| `swahili-rsuv.json` | Biblia Habari Njema (RSUV - Swahili) | Swahili | Copyright Bible Society of Tanzania / UBS; bundled offline, export gated | <https://www.biblesociety.or.tz/> |
| `eng-amp.json` | Amplified Bible | English | Copyright The Lockman Foundation; bundled offline, export gated | <https://www.lockman.org/> |
| `eng-niv.json` | New International Version | English | Copyright Biblica; bundled offline, export gated | <https://www.biblica.com/> |
| `eng-nkjv.json` | New King James Version | English | Copyright Thomas Nelson; bundled offline, export gated | <https://www.thomasnelson.com/> |
| `eng-esv.json` | English Standard Version | English | Copyright Crossway; bundled offline, export gated | <https://www.crossway.org/> |
| `eng-nlt.json` | New Living Translation | English | Copyright Tyndale House Foundation; bundled offline, export gated | <https://www.tyndale.com/> |
| `eng-kjv.json` | King James Version | English | Public domain outside the UK (Crown copyright in the UK); bundled offline, export gated | — |
| `eng-nasb.json` | New American Standard Bible | English | Copyright The Lockman Foundation; bundled offline, export gated | <https://www.lockman.org/> |
| `eng-tpt.json` | The Passion Translation | English | Copyright BroadStreet Publishing; bundled offline, export gated | <https://www.broadstreetpublishing.com/> |
| `eng-gnt.json` | Good News Translation | English | Copyright American Bible Society; bundled offline, export gated | <https://www.americanbible.org/> |
| `eng-asv.json` | American Standard Version | English | Public domain; redistribution permitted | <https://ebible.org/asv/> |
| `eng-rsv.json` | Revised Standard Version | English | Copyright NCC; bundled offline, export gated | <https://www.ncccusa.org/> |
| `eng-tlb.json` | The Living Bible | English | Copyright Tyndale House Foundation; bundled offline, export gated | <https://www.tyndale.com/> |

All fourteen are preinstalled in new workspaces, with NKJV active by default
(matching Electron). Existing workspaces receive any missing manifest texts
once through `bundled_bible_seed_version` version 2; translations removed after
the upgrade are not resurrected. Licences remain attached to every translation:
exports/project packages omit restricted full texts and carry only references.
Custom JSON/XML/package imports keep their own licence metadata. The bundled
files are not modified at runtime.
