# Bundled Bible translations

These JSON corpora were copied from the frozen legacy Live Psalms 1.1.0
reference tree (`live-psalm/src/data/bibles/`) for offline installation by the
Phase 3 Bible library.

| File | Translation | Language | Licence / distribution status | Source |
| --- | --- | --- | --- | --- |
| `asv.json` | American Standard Version (1901) | English | Public domain; redistribution permitted | <https://ebible.org/asv/> |
| `bsb.json` | Berean Standard Bible | English | Public domain; redistribution permitted | <https://bereanbible.com/> |

The application records the same licence metadata on each installed
translation. Translations whose licence metadata does not permit
redistribution are still usable locally, but their full text is omitted from
project exports and only passage references travel. The bundled files are not
modified at runtime; import/export packages use the versioned
`live-psalm-bible` JSON format.

The KJV file present in the legacy tree was intentionally not bundled because
its public-domain status differs by jurisdiction (for example, Crown copyright
in the United Kingdom).
