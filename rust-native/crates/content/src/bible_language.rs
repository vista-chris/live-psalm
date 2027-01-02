//! Bible language grouping, localized book names and book-name normalization.
//!
//! Translation datasets key their books by canonical English names. The display
//! helpers here mirror the legacy application's `bibleLanguages.ts` so the
//! native Bible tab and version picker present the same language groups and
//! localized book labels. Only name mappings live here, never Bible text.

use crate::bible::CANONICAL_BOOKS;

/// Language group used by the version picker and book-name localization.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BibleLanguageGroup {
    /// English.
    English,
    /// Swahili.
    Swahili,
    /// Luo / Dholuo.
    Luo,
    /// Kikuyu.
    Kikuyu,
    /// Kalenjin.
    Kalenjin,
    /// Kamba.
    Kamba,
    /// Maasai.
    Maasai,
    /// Online API translations.
    ApiOnline,
}

impl BibleLanguageGroup {
    /// Operator-facing label matching the legacy version picker.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::Swahili => "Swahili",
            Self::Luo => "Luo",
            Self::Kikuyu => "Kikuyu",
            Self::Kalenjin => "Kalenjin",
            Self::Kamba => "Kamba",
            Self::Maasai => "Maasai",
            Self::ApiOnline => "API Online",
        }
    }

    /// All language groups in version-picker order.
    pub const ALL: [Self; 8] = [
        Self::English,
        Self::Swahili,
        Self::Luo,
        Self::Kikuyu,
        Self::Kalenjin,
        Self::Kamba,
        Self::Maasai,
        Self::ApiOnline,
    ];
}

/// Resolve a translation's language group from its name, abbreviation and id.
///
/// Mirrors the legacy `getBibleLanguageGroup` substring rules.
#[must_use]
pub fn bible_language_group(name: &str, abbreviation: &str, id: &str) -> BibleLanguageGroup {
    let haystack = format!("{name} {abbreviation} {id}").to_lowercase();
    if haystack.contains("luo") || haystack.contains("muma") {
        return BibleLanguageGroup::Luo;
    }
    if haystack.contains("swahili")
        || haystack.contains("kiswahili")
        || haystack.contains("suv")
        || haystack.contains("rsuv")
        || haystack.contains("takatifu")
        || haystack.contains("habari njema")
    {
        return BibleLanguageGroup::Swahili;
    }
    if haystack.contains("kalenjin")
        || haystack.contains("baibil")
        || haystack.contains("klj")
    {
        return BibleLanguageGroup::Kalenjin;
    }
    if haystack.contains("kamba")
        || haystack.contains("mbivilia")
        || haystack.contains("kmb")
        || haystack.contains("mbv")
    {
        return BibleLanguageGroup::Kamba;
    }
    if haystack.contains("kikuyu") || haystack.contains("ibuku") || haystack.contains("gky") {
        return BibleLanguageGroup::Kikuyu;
    }
    if haystack.contains("maasai") || haystack.contains("mas") {
        return BibleLanguageGroup::Maasai;
    }
    BibleLanguageGroup::English
}

const SWAHILI_BOOKS: &[(&str, &str)] = &[
    ("Genesis", "Mwanzo"),
    ("Exodus", "Kutoka"),
    ("Leviticus", "Mambo Ya Walawi"),
    ("Numbers", "Hesabu"),
    ("Deuteronomy", "Kumbukumbu La Torati"),
    ("Joshua", "Yoshua"),
    ("Judges", "Waamuzi"),
    ("Ruth", "Ruthu"),
    ("1 Samuel", "1 Samweli"),
    ("2 Samuel", "2 Samweli"),
    ("1 Kings", "1 Wafalme"),
    ("2 Kings", "2 Wafalme"),
    ("1 Chronicles", "1 Mambo Ya Nyakati"),
    ("2 Chronicles", "2 Mambo Ya Nyakati"),
    ("Ezra", "Ezra"),
    ("Nehemiah", "Nehemia"),
    ("Esther", "Esta"),
    ("Job", "Ayubu"),
    ("Psalms", "Zaburi"),
    ("Proverbs", "Mithali"),
    ("Ecclesiastes", "Mhubiri"),
    ("Song of Solomon", "Wimbo Ulio Bora"),
    ("Isaiah", "Isaya"),
    ("Jeremiah", "Yeremia"),
    ("Lamentations", "Maombolezo"),
    ("Ezekiel", "Ezekieli"),
    ("Daniel", "Danieli"),
    ("Hosea", "Hosea"),
    ("Joel", "Yoeli"),
    ("Amos", "Amosi"),
    ("Obadiah", "Obadia"),
    ("Jonah", "Yona"),
    ("Micah", "Mika"),
    ("Nahum", "Nahumu"),
    ("Habakkuk", "Habakuki"),
    ("Zephaniah", "Sefania"),
    ("Haggai", "Hagai"),
    ("Zechariah", "Zekaria"),
    ("Malachi", "Malaki"),
    ("Matthew", "Mathayo"),
    ("Mark", "Marko"),
    ("Luke", "Luka"),
    ("John", "Yohana"),
    ("Acts", "Matendo Ya Mitume"),
    ("Romans", "Warumi"),
    ("1 Corinthians", "1 Wakorintho"),
    ("2 Corinthians", "2 Wakorintho"),
    ("Galatians", "Wagalatia"),
    ("Ephesians", "Waefeso"),
    ("Philippians", "Wafilipi"),
    ("Colossians", "Wakolosai"),
    ("1 Thessalonians", "1 Wathesalonike"),
    ("2 Thessalonians", "2 Wathesalonike"),
    ("1 Timothy", "1 Timotheo"),
    ("2 Timothy", "2 Timotheo"),
    ("Titus", "Tito"),
    ("Philemon", "Filemoni"),
    ("Hebrews", "Waebrania"),
    ("James", "Yakobo"),
    ("1 Peter", "1 Petro"),
    ("2 Peter", "2 Petro"),
    ("1 John", "1 Yohana"),
    ("2 John", "2 Yohana"),
    ("3 John", "3 Yohana"),
    ("Jude", "Yuda"),
    ("Revelation", "Ufunuo"),
];

const KIKUYU_BOOKS: &[(&str, &str)] = &[
    ("Genesis", "Kĩambĩrĩria"),
    ("Exodus", "Thaama"),
    ("Leviticus", "Alawii"),
    ("Numbers", "Ndari"),
    ("Deuteronomy", "Gũcookerithia Maathani"),
    ("Joshua", "Joshua"),
    ("Judges", "Atiirĩrĩri Bũrũri"),
    ("Ruth", "Ruthu"),
    ("1 Samuel", "1 Samũeli"),
    ("2 Samuel", "2 Samũeli"),
    ("1 Kings", "1 Athamaki"),
    ("2 Kings", "2 Athamaki"),
    ("1 Chronicles", "1 Maũndũ Ma Matukũ Ma Tene"),
    ("2 Chronicles", "2 Maũndũ ma Matukũ ma Tene"),
    ("Ezra", "Ezara"),
    ("Nehemiah", "Nehemia"),
    ("Esther", "Esiteri"),
    ("Job", "Ayubu"),
    ("Psalms", "Thaburi"),
    ("Proverbs", "Thimo"),
    ("Ecclesiastes", "Kohelethu"),
    ("Song of Solomon", "Rwĩmbo rũrĩa Rwega mũno"),
    ("Isaiah", "Isaia"),
    ("Jeremiah", "Jeremia"),
    ("Lamentations", "Macakaya"),
    ("Ezekiel", "Ezekieli"),
    ("Daniel", "Danieli"),
    ("Hosea", "Hosea"),
    ("Joel", "Joeli"),
    ("Amos", "Amosi"),
    ("Obadiah", "Obadia"),
    ("Jonah", "Jona"),
    ("Micah", "Mika"),
    ("Nahum", "Nahumu"),
    ("Habakkuk", "Habakuku"),
    ("Zephaniah", "Zefania"),
    ("Haggai", "Hagai"),
    ("Zechariah", "Zekaria"),
    ("Malachi", "Malaki"),
    ("Matthew", "Mathayo"),
    ("Mark", "Mariko"),
    ("Luke", "Luka"),
    ("John", "Johana"),
    ("Acts", "Atũmwo"),
    ("Romans", "Aroma"),
    ("1 Corinthians", "1 Akorinitho"),
    ("2 Corinthians", "2 Akorinitho"),
    ("Galatians", "Agalatia"),
    ("Ephesians", "Aefeso"),
    ("Philippians", "Afilipi"),
    ("Colossians", "Akolosai"),
    ("1 Thessalonians", "1 Athesalonike"),
    ("2 Thessalonians", "2 Athesalonike"),
    ("1 Timothy", "1 Timotheo"),
    ("2 Timothy", "2 Timotheo"),
    ("Titus", "Tito"),
    ("Philemon", "Filemona"),
    ("Hebrews", "Ahibirania"),
    ("James", "Jakubu"),
    ("1 Peter", "1 Petero"),
    ("2 Peter", "2 Petero"),
    ("1 John", "1 Johana"),
    ("2 John", "2 Johana"),
    ("3 John", "3 Johana"),
    ("Jude", "Judasi"),
    ("Revelation", "Kũguũrĩrio kwa Johana"),
];

const LUO_BOOKS: &[(&str, &str)] = &[
    ("Genesis", "Chakruok"),
    ("Exodus", "Wuok"),
    ("Leviticus", "Tim Jo-Lawi"),
    ("Numbers", "Kwan"),
    ("Deuteronomy", "Rapar Mar Chik"),
    ("Joshua", "Joshua"),
    ("Judges", "Jongʼad Bura"),
    ("Ruth", "Ruth"),
    ("1 Samuel", "1 Samuel"),
    ("2 Samuel", "2 Samuel"),
    ("1 Kings", "1 Ruodhi"),
    ("2 Kings", "2 Ruodhi"),
    ("1 Chronicles", "1 Weche Mag Ndalo"),
    ("2 Chronicles", "2 Weche Mag Ndalo"),
    ("Ezra", "Ezra"),
    ("Nehemiah", "Nehemia"),
    ("Esther", "Esta"),
    ("Job", "Ayub"),
    ("Psalms", "Zaburi"),
    ("Proverbs", "Ngeche"),
    ("Ecclesiastes", "Eklesiastes Kata Jayalo"),
    ("Song of Solomon", "Wer Mamit Moloyo Wende Moko Duto"),
    ("Isaiah", "Isaya"),
    ("Jeremiah", "Jeremia"),
    ("Lamentations", "Ywagruok"),
    ("Ezekiel", "Ezekiel"),
    ("Daniel", "Daniel"),
    ("Hosea", "Hosea"),
    ("Joel", "Joel"),
    ("Amos", "Amos"),
    ("Obadiah", "Obadia"),
    ("Jonah", "Jona"),
    ("Micah", "Mika"),
    ("Nahum", "Nahum"),
    ("Habakkuk", "Habakuk"),
    ("Zephaniah", "Zefania"),
    ("Haggai", "Hagai"),
    ("Zechariah", "Zekaria"),
    ("Malachi", "Malaki"),
    ("Matthew", "Injili Mar Mathayo"),
    ("Mark", "Injili Mar Mariko"),
    ("Luke", "Injili Mar Luka"),
    ("John", "Injili Mar Johana"),
    ("Acts", "Tich Joote"),
    ("Romans", "Jo-Rumi"),
    ("1 Corinthians", "1 Jo-Korintho"),
    ("2 Corinthians", "2 Jo-Korintho"),
    ("Galatians", "Jo-Galatia"),
    ("Ephesians", "Jo-Efeso"),
    ("Philippians", "Jo-Filipi"),
    ("Colossians", "Jo-Kolosai"),
    ("1 Thessalonians", "1 Jo-Thesalonika"),
    ("2 Thessalonians", "2 Jo-Thesalonika"),
    ("1 Timothy", "1 Timotheo"),
    ("2 Timothy", "2 Timotheo"),
    ("Titus", "Tito"),
    ("Philemon", "Filemon"),
    ("Hebrews", "Jo-Hibrania"),
    ("James", "Jakobo"),
    ("1 Peter", "1 Petro"),
    ("2 Peter", "2 Petro"),
    ("1 John", "1 Johana"),
    ("2 John", "2 Johana"),
    ("3 John", "3 Johana"),
    ("Jude", "Juda"),
    ("Revelation", "Fweny"),
];

fn language_map(group: BibleLanguageGroup) -> Option<&'static [(&'static str, &'static str)]> {
    match group {
        BibleLanguageGroup::Swahili => Some(SWAHILI_BOOKS),
        BibleLanguageGroup::Kikuyu => Some(KIKUYU_BOOKS),
        BibleLanguageGroup::Luo => Some(LUO_BOOKS),
        _ => None,
    }
}

fn canonical_alias(book: &str) -> &str {
    let trimmed = book.trim();
    match trimmed {
        "Psalm" => "Psalms",
        "Song of Songs" | "Canticles" => "Song of Solomon",
        "Revelations" => "Revelation",
        _ => trimmed,
    }
}

/// Localized display name for a canonical book, in the translation's language.
#[must_use]
pub fn localized_book_name(
    book: &str,
    translation_id: &str,
    translation_name: &str,
    abbreviation: &str,
) -> String {
    let canonical = canonical_alias(book);
    let group = bible_language_group(translation_name, abbreviation, translation_id);
    if let Some(map) = language_map(group)
        && let Some((_, localized)) = map
            .iter()
            .find(|(english, _)| english.eq_ignore_ascii_case(canonical))
    {
        return (*localized).to_owned();
    }
    canonical.to_owned()
}

/// Resolve a localized book label back to its canonical English name.
#[must_use]
pub fn canonical_book_name(
    book: &str,
    translation_id: &str,
    translation_name: &str,
    abbreviation: &str,
) -> String {
    let trimmed = canonical_alias(book);
    for map in [SWAHILI_BOOKS, KIKUYU_BOOKS, LUO_BOOKS] {
        if let Some((english, _)) = map
            .iter()
            .find(|(_, localized)| localized.to_lowercase() == trimmed.to_lowercase())
        {
            return (*english).to_owned();
        }
    }
    let group = bible_language_group(translation_name, abbreviation, translation_id);
    if let Some(map) = language_map(group)
        && let Some((english, _)) = map
            .iter()
            .find(|(_, localized)| localized.to_lowercase() == trimmed.to_lowercase())
    {
        return (*english).to_owned();
    }
    trimmed.to_owned()
}

/// Normalize a raw book name, abbreviation or numeric index (1-66) to one of
/// the canonical 66 book names, mirroring the legacy importer behavior.
#[must_use]
pub fn normalize_book_name(input: &str) -> String {
    if input.trim().is_empty() {
        return String::new();
    }
    let clean = input.trim().to_lowercase();
    if clean.chars().all(|ch| ch.is_ascii_digit()) {
        if let Ok(number) = clean.parse::<usize>()
            && (1..=66).contains(&number)
        {
            return CANONICAL_BOOKS[number - 1].to_owned();
        }
    }
    let localized = canonical_book_name(input, "", "", "");
    if let Some(exact) = CANONICAL_BOOKS
        .iter()
        .find(|book| book.eq_ignore_ascii_case(localized.trim()))
    {
        return (*exact).to_owned();
    }
    let compact = clean.replace(char::is_whitespace, "");
    if let Some(canonical) = abbreviation_lookup(&compact) {
        return canonical.to_owned();
    }
    if let Some(canonical) = abbreviation_lookup(&clean) {
        return canonical.to_owned();
    }
    if let Some(prefix) = CANONICAL_BOOKS.iter().find(|book| {
        let lower = book.to_lowercase();
        lower.starts_with(&clean) || clean.starts_with(&lower)
    }) {
        return (*prefix).to_owned();
    }
    input.trim().to_owned()
}

fn abbreviation_lookup(value: &str) -> Option<&'static str> {
    Some(match value {
        "gen" | "ge" | "gn" => "Genesis",
        "exod" | "ex" | "exo" => "Exodus",
        "lev" | "le" | "lv" => "Leviticus",
        "num" | "nu" | "nm" => "Numbers",
        "deut" | "dt" | "de" => "Deuteronomy",
        "josh" | "jos" => "Joshua",
        "judg" | "jdg" | "jg" => "Judges",
        "ru" | "rut" => "Ruth",
        "1sam" | "1sa" | "1s" => "1 Samuel",
        "2sam" | "2sa" | "2s" => "2 Samuel",
        "1kgs" | "1ki" | "1k" => "1 Kings",
        "2kgs" | "2ki" | "2k" => "2 Kings",
        "1chr" | "1ch" => "1 Chronicles",
        "2chr" | "2ch" => "2 Chronicles",
        "ezr" => "Ezra",
        "neh" | "ne" => "Nehemiah",
        "esth" | "est" => "Esther",
        "jb" => "Job",
        "ps" | "psalm" | "psa" => "Psalms",
        "prov" | "pr" | "pro" => "Proverbs",
        "ecc" | "eccl" | "ec" => "Ecclesiastes",
        "song" | "sos" | "cant" => "Song of Solomon",
        "isa" | "is" => "Isaiah",
        "jer" | "je" => "Jeremiah",
        "lam" | "la" => "Lamentations",
        "ezek" | "eze" | "ez" => "Ezekiel",
        "dan" | "da" | "dn" => "Daniel",
        "hos" | "ho" => "Hosea",
        "jl" => "Joel",
        "am" => "Amos",
        "obad" | "ob" => "Obadiah",
        "jon" => "Jonah",
        "mic" | "mi" => "Micah",
        "nah" | "na" => "Nahum",
        "hab" | "hb" => "Habakkuk",
        "zeph" | "zep" => "Zephaniah",
        "hag" | "hg" => "Haggai",
        "zech" | "zec" => "Zechariah",
        "mal" | "ml" => "Malachi",
        "matt" | "mt" | "mat" => "Matthew",
        "mark" | "mk" | "mrk" => "Mark",
        "luke" | "lk" | "luk" => "Luke",
        "john" | "jn" | "jhn" => "John",
        "acts" | "ac" => "Acts",
        "rom" | "ro" | "rm" => "Romans",
        "1cor" | "1co" => "1 Corinthians",
        "2cor" | "2co" => "2 Corinthians",
        "gal" | "ga" => "Galatians",
        "eph" | "ep" => "Ephesians",
        "phil" | "php" => "Philippians",
        "col" | "co" => "Colossians",
        "1thess" | "1th" => "1 Thessalonians",
        "2thess" | "2th" => "2 Thessalonians",
        "1tim" | "1ti" => "1 Timothy",
        "2tim" | "2ti" => "2 Timothy",
        "tit" | "ti" => "Titus",
        "phlm" | "phm" => "Philemon",
        "heb" | "he" => "Hebrews",
        "jas" | "jm" => "James",
        "1pet" | "1pe" => "1 Peter",
        "2pet" | "2pe" => "2 Peter",
        "1john" | "1jn" => "1 John",
        "2john" | "2jn" => "2 John",
        "3john" | "3jn" => "3 John",
        "jd" => "Jude",
        "rev" | "re" | "apoc" => "Revelation",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_group_and_localized_names_match_legacy() {
        assert_eq!(
            bible_language_group("Biblia Takatifu (SUV)", "SUV", "bible-swahili-suv"),
            BibleLanguageGroup::Swahili
        );
        assert_eq!(
            bible_language_group("Bible Muma", "LUO", "custom-luo"),
            BibleLanguageGroup::Luo
        );
        assert_eq!(
            localized_book_name("John", "bible-swahili-suv", "Swahili", "SUV"),
            "Yohana"
        );
        assert_eq!(
            canonical_book_name("Yohana", "bible-swahili-suv", "Swahili", "SUV"),
            "John"
        );
        assert_eq!(
            localized_book_name("Genesis", "bible-eng-asv", "American Standard Version", "ASV"),
            "Genesis"
        );
    }

    #[test]
    fn normalize_book_names_handles_aliases_numbers_and_abbreviations() {
        assert_eq!(normalize_book_name("John"), "John");
        assert_eq!(normalize_book_name("1john"), "1 John");
        assert_eq!(normalize_book_name("Ps"), "Psalms");
        assert_eq!(normalize_book_name("Psalm"), "Psalms");
        assert_eq!(normalize_book_name("43"), "John");
        assert_eq!(normalize_book_name("Yohana"), "John");
        assert_eq!(normalize_book_name("mwanzo"), "Genesis");
        assert_eq!(normalize_book_name("Revelations"), "Revelation");
    }
}
