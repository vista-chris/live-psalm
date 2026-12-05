/**
 * Bible language and book-name localisation.
 *
 * Translation datasets key their books by the canonical English name, so the
 * reference shown on a slide stays English unless we map it for display. These
 * maps come from the official USFM headings of the Swahili (Neno 2015),
 * Kikuyu (2013) and Dholuo (2020) Bibles. Languages without a map fall back to
 * the canonical English book name.
 */

export type LanguageGroup =
  | 'Swahili'
  | 'Kalenjin'
  | 'Kamba'
  | 'Kikuyu'
  | 'Luo'
  | 'Maasai'
  | 'English'
  | 'API Online';

export function getBibleLanguageGroup(name: string, abbr: string, id: string): LanguageGroup {
  const s = (name + ' ' + abbr + ' ' + id).toLowerCase();
  if (s.includes('luo') || s.includes('muma')) return 'Luo';
  if (
    s.includes('swahili') ||
    s.includes('kiswahili') ||
    s.includes('suv') ||
    s.includes('rsuv') ||
    s.includes('takatifu') ||
    s.includes('habari njema')
  ) {
    return 'Swahili';
  }
  if (s.includes('kalenjin') || s.includes('baibil') || s.includes('klj')) return 'Kalenjin';
  if (s.includes('kamba') || s.includes('mbivilia') || s.includes('kmb') || s.includes('mbv')) {
    return 'Kamba';
  }
  if (s.includes('kikuyu') || s.includes('ibuku') || s.includes('gky')) return 'Kikuyu';
  if (s.includes('maasai') || s.includes('mas')) return 'Maasai';
  return 'English';
}

type BookNameMap = Record<string, string>;

const BOOK_NAMES: Partial<Record<LanguageGroup, BookNameMap>> = {
  Swahili: {
  "3 John": "3 Yohana",
  "1 Peter": "1 Petro",
  "Acts": "Matendo Ya Mitume",
  "Revelation": "Ufunuo",
  "Jude": "Yuda",
  "2 John": "2 Yohana",
  "1 John": "1 Yohana",
  "2 Peter": "2 Petro",
  "James": "Yakobo",
  "Hebrews": "Waebrania",
  "Philemon": "Filemoni",
  "Titus": "Tito",
  "2 Timothy": "2 Timotheo",
  "1 Timothy": "1 Timotheo",
  "2 Thessalonians": "2 Wathesalonike",
  "1 Thessalonians": "1 Wathesalonike",
  "Colossians": "Wakolosai",
  "Philippians": "Wafilipi",
  "Ephesians": "Waefeso",
  "Galatians": "Wagalatia",
  "2 Corinthians": "2 Wakorintho",
  "1 Corinthians": "1 Wakorintho",
  "Romans": "Warumi",
  "John": "Yohana",
  "Luke": "Luka",
  "Mark": "Marko",
  "Matthew": "Mathayo",
  "Malachi": "Malaki",
  "Zechariah": "Zekaria",
  "Haggai": "Hagai",
  "Zephaniah": "Sefania",
  "Habakkuk": "Habakuki",
  "Nahum": "Nahumu",
  "Micah": "Mika",
  "Jonah": "Yona",
  "Obadiah": "Obadia",
  "Amos": "Amosi",
  "Joel": "Yoeli",
  "Hosea": "Hosea",
  "Daniel": "Danieli",
  "Ezekiel": "Ezekieli",
  "Lamentations": "Maombolezo",
  "Jeremiah": "Yeremia",
  "Isaiah": "Isaya",
  "Song of Solomon": "Wimbo Ulio Bora",
  "Ecclesiastes": "Mhubiri",
  "Proverbs": "Mithali",
  "Psalms": "Zaburi",
  "Job": "Ayubu",
  "Esther": "Esta",
  "Nehemiah": "Nehemia",
  "Ezra": "Ezra",
  "2 Chronicles": "2 Mambo Ya Nyakati",
  "1 Chronicles": "1 Mambo Ya Nyakati",
  "2 Kings": "2 Wafalme",
  "1 Kings": "1 Wafalme",
  "2 Samuel": "2 Samweli",
  "1 Samuel": "1 Samweli",
  "Ruth": "Ruthu",
  "Judges": "Waamuzi",
  "Joshua": "Yoshua",
  "Deuteronomy": "Kumbukumbu La Torati",
  "Numbers": "Hesabu",
  "Leviticus": "Mambo Ya Walawi",
  "Exodus": "Kutoka",
  "Genesis": "Mwanzo"
},
  Kikuyu: {
  "3 John": "3 Johana",
  "1 Peter": "1 Petero",
  "Acts": "Atũmwo",
  "Revelation": "Kũguũrĩrio kwa Johana",
  "Jude": "Judasi",
  "2 John": "2 Johana",
  "1 John": "1 Johana",
  "2 Peter": "2 Petero",
  "James": "Jakubu",
  "Hebrews": "Ahibirania",
  "Philemon": "Filemona",
  "Titus": "Tito",
  "2 Timothy": "2 Timotheo",
  "1 Timothy": "1 Timotheo",
  "2 Thessalonians": "2 Athesalonike",
  "1 Thessalonians": "1 Athesalonike",
  "Colossians": "Akolosai",
  "Philippians": "Afilipi",
  "Ephesians": "Aefeso",
  "Galatians": "Agalatia",
  "2 Corinthians": "2 Akorinitho",
  "1 Corinthians": "1 Akorinitho",
  "Romans": "Aroma",
  "John": "Johana",
  "Luke": "Luka",
  "Mark": "Mariko",
  "Matthew": "Mathayo",
  "Malachi": "Malaki",
  "Zechariah": "Zekaria",
  "Haggai": "Hagai",
  "Zephaniah": "Zefania",
  "Habakkuk": "Habakuku",
  "Nahum": "Nahumu",
  "Micah": "Mika",
  "Jonah": "Jona",
  "Obadiah": "Obadia",
  "Amos": "Amosi",
  "Joel": "Joeli",
  "Hosea": "Hosea",
  "Daniel": "Danieli",
  "Ezekiel": "Ezekieli",
  "Lamentations": "Macakaya",
  "Jeremiah": "Jeremia",
  "Isaiah": "Isaia",
  "Song of Solomon": "Rwĩmbo rũrĩa Rwega mũno",
  "Ecclesiastes": "Kohelethu",
  "Proverbs": "Thimo",
  "Psalms": "Thaburi",
  "Job": "Ayubu",
  "Esther": "Esiteri",
  "Nehemiah": "Nehemia",
  "Ezra": "Ezara",
  "2 Chronicles": "2 Maũndũ ma Matukũ ma Tene",
  "1 Chronicles": "1 Maũndũ Ma Matukũ Ma Tene",
  "2 Kings": "2 Athamaki",
  "1 Kings": "1 Athamaki",
  "2 Samuel": "2 Samũeli",
  "1 Samuel": "1 Samũeli",
  "Ruth": "Ruthu",
  "Judges": "Atiirĩrĩri Bũrũri",
  "Joshua": "Joshua",
  "Deuteronomy": "Gũcookerithia Maathani",
  "Numbers": "Ndari",
  "Leviticus": "Alawii",
  "Exodus": "Thaama",
  "Genesis": "Kĩambĩrĩria"
},
  Luo: {
  "3 John": "3 Johana",
  "1 Peter": "1 Petro",
  "Acts": "Tich Joote",
  "Revelation": "Fweny",
  "Jude": "Juda",
  "2 John": "2 Johana",
  "1 John": "1 Johana",
  "2 Peter": "2 Petro",
  "James": "Jakobo",
  "Hebrews": "Jo-Hibrania",
  "Philemon": "Filemon",
  "Titus": "Tito",
  "2 Timothy": "2 Timotheo",
  "1 Timothy": "1 Timotheo",
  "2 Thessalonians": "2 Jo-Thesalonika",
  "1 Thessalonians": "1 Jo-Thesalonika",
  "Colossians": "Jo-Kolosai",
  "Philippians": "Jo-Filipi",
  "Ephesians": "Jo-Efeso",
  "Galatians": "Jo-Galatia",
  "2 Corinthians": "2 Jo-Korintho",
  "1 Corinthians": "1 Jo-Korintho",
  "Romans": "Jo-Rumi",
  "John": "Injili Mar Johana",
  "Luke": "Injili Mar Luka",
  "Mark": "Injili Mar Mariko",
  "Matthew": "Injili Mar Mathayo",
  "Malachi": "Malaki",
  "Zechariah": "Zekaria",
  "Haggai": "Hagai",
  "Zephaniah": "Zefania",
  "Habakkuk": "Habakuk",
  "Nahum": "Nahum",
  "Micah": "Mika",
  "Jonah": "Jona",
  "Obadiah": "Obadia",
  "Amos": "Amos",
  "Joel": "Joel",
  "Hosea": "Hosea",
  "Daniel": "Daniel",
  "Ezekiel": "Ezekiel",
  "Lamentations": "Ywagruok",
  "Jeremiah": "Jeremia",
  "Isaiah": "Isaya",
  "Song of Solomon": "Wer Mamit Moloyo Wende Moko Duto",
  "Ecclesiastes": "Eklesiastes Kata Jayalo",
  "Proverbs": "Ngeche",
  "Psalms": "Zaburi",
  "Job": "Ayub",
  "Esther": "Esta",
  "Nehemiah": "Nehemia",
  "Ezra": "Ezra",
  "2 Chronicles": "2 Weche Mag Ndalo",
  "1 Chronicles": "1 Weche Mag Ndalo",
  "2 Kings": "2 Ruodhi",
  "1 Kings": "1 Ruodhi",
  "2 Samuel": "2 Samuel",
  "1 Samuel": "1 Samuel",
  "Ruth": "Ruth",
  "Judges": "Jongʼad Bura",
  "Joshua": "Joshua",
  "Deuteronomy": "Rapar Mar Chik",
  "Numbers": "Kwan",
  "Leviticus": "Tim Jo-Lawi",
  "Exodus": "Wuok",
  "Genesis": "Chakruok"
}
};

const ALIASES: Record<string, string> = {
  Psalm: 'Psalms',
  'Song of Songs': 'Song of Solomon',
  Canticles: 'Song of Solomon',
  Revelations: 'Revelation'
};

function canonicalBook(book: string): string {
  const trimmed = book.trim();
  return ALIASES[trimmed] || trimmed;
}

/** Localised book name for display. Falls back to the canonical English name. */
export function getLocalizedBookName(
  book: string,
  translationId: string,
  translationName?: string,
  abbreviation?: string
): string {
  const canonical = canonicalBook(book);
  const language = getBibleLanguageGroup(translationName || '', abbreviation || '', translationId);
  return BOOK_NAMES[language]?.[canonical] || canonical;
}

/** Reverse lookup for parsing a localised reference back to the canonical name. */
export function getCanonicalBookName(
  book: string,
  translationId: string,
  translationName?: string,
  abbreviation?: string
): string {
  const canonical = canonicalBook(book);
  if (!BOOK_NAMES.English) {
    for (const map of Object.values(BOOK_NAMES)) {
      const match = Object.entries(map || {}).find(([, local]) => local.toLowerCase() === canonical.toLowerCase());
      if (match) return match[0];
    }
  }
  const language = getBibleLanguageGroup(translationName || '', abbreviation || '', translationId);
  const map = BOOK_NAMES[language];
  if (map) {
    const match = Object.entries(map).find(([, local]) => local.toLowerCase() === canonical.toLowerCase());
    if (match) return match[0];
  }
  return canonical;
}
