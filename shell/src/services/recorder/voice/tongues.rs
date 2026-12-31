//! The languages captions can be asked for in: of the 99 Whisper knows, the
//! ones its authors say it writes well enough (OpenAI's list, the ones with
//! less than half of the words wrong).

pub struct Tongue {
    pub code: &'static str,
    /// Its place among the model's.
    pub index: u32,
    pub es: &'static str,
    pub en: &'static str,
    /// What the ones who speak it call it.
    pub own: &'static str,
}

const fn t(code: &'static str, index: u32, es: &'static str, en: &'static str, own: &'static str) -> Tongue {
    Tongue { code, index, es, en, own }
}

/// Spanish and English first, then the usual ones and the rest by name.
#[rustfmt::skip]
pub const TONGUES: [Tongue; 57] = [
    t("es", 3, "Español", "Spanish", "Español"),
    t("en", 0, "Inglés", "English", "English"),
    t("pt", 8, "Portugués", "Portuguese", "Português"),
    t("fr", 6, "Francés", "French", "Français"),
    t("de", 2, "Alemán", "German", "Deutsch"),
    t("it", 15, "Italiano", "Italian", "Italiano"),
    t("zh", 1, "Chino", "Chinese", "中文"),
    t("ja", 7, "Japonés", "Japanese", "日本語"),
    t("ko", 5, "Coreano", "Korean", "한국어"),
    t("ru", 4, "Ruso", "Russian", "Русский"),
    t("ar", 13, "Árabe", "Arabic", "العربية"),
    t("hi", 17, "Hindi", "Hindi", "हिन्दी"),
    t("af", 68, "Afrikáans", "Afrikaans", "Afrikaans"),
    t("hy", 53, "Armenio", "Armenian", "Հայերեն"),
    t("az", 45, "Azerbaiyano", "Azerbaijani", "Azərbaycanca"),
    t("be", 71, "Bielorruso", "Belarusian", "Беларуская"),
    t("bs", 56, "Bosnio", "Bosnian", "Bosanski"),
    t("bg", 33, "Búlgaro", "Bulgarian", "Български"),
    t("kn", 47, "Canarés", "Kannada", "ಕನ್ನಡ"),
    t("ca", 11, "Catalán", "Catalan", "Català"),
    t("cs", 24, "Checo", "Czech", "Čeština"),
    t("hr", 32, "Croata", "Croatian", "Hrvatski"),
    t("da", 26, "Danés", "Danish", "Dansk"),
    t("sk", 39, "Eslovaco", "Slovak", "Slovenčina"),
    t("sl", 46, "Esloveno", "Slovenian", "Slovenščina"),
    t("et", 48, "Estonio", "Estonian", "Eesti"),
    t("fi", 18, "Finés", "Finnish", "Suomi"),
    t("cy", 38, "Galés", "Welsh", "Cymraeg"),
    t("gl", 60, "Gallego", "Galician", "Galego"),
    t("el", 22, "Griego", "Greek", "Ελληνικά"),
    t("he", 20, "Hebreo", "Hebrew", "עברית"),
    t("hu", 27, "Húngaro", "Hungarian", "Magyar"),
    t("id", 16, "Indonesio", "Indonesian", "Bahasa Indonesia"),
    t("is", 52, "Islandés", "Icelandic", "Íslenska"),
    t("kk", 57, "Kazajo", "Kazakh", "Қазақша"),
    t("lv", 42, "Letón", "Latvian", "Latviešu"),
    t("lt", 34, "Lituano", "Lithuanian", "Lietuvių"),
    t("mk", 49, "Macedonio", "Macedonian", "Македонски"),
    t("ms", 23, "Malayo", "Malay", "Bahasa Melayu"),
    t("mi", 36, "Maorí", "Maori", "Māori"),
    t("mr", 61, "Maratí", "Marathi", "मराठी"),
    t("nl", 12, "Neerlandés", "Dutch", "Nederlands"),
    t("ne", 54, "Nepalí", "Nepali", "नेपाली"),
    t("no", 29, "Noruego", "Norwegian", "Norsk"),
    t("fa", 41, "Persa", "Persian", "فارسی"),
    t("pl", 10, "Polaco", "Polish", "Polski"),
    t("ro", 25, "Rumano", "Romanian", "Română"),
    t("sr", 44, "Serbio", "Serbian", "Српски"),
    t("sw", 59, "Suajili", "Swahili", "Kiswahili"),
    t("sv", 14, "Sueco", "Swedish", "Svenska"),
    t("tl", 89, "Tagalo", "Tagalog", "Tagalog"),
    t("th", 30, "Tailandés", "Thai", "ไทย"),
    t("ta", 28, "Tamil", "Tamil", "தமிழ்"),
    t("tr", 9, "Turco", "Turkish", "Türkçe"),
    t("uk", 21, "Ucraniano", "Ukrainian", "Українська"),
    t("ur", 31, "Urdu", "Urdu", "اردو"),
    t("vi", 19, "Vietnamita", "Vietnamese", "Tiếng Việt"),
];

/// To find out which one they talk.
pub const AUTO: &str = "auto";

/// What the setting can be: `AUTO` and each code.
pub const CODES: &[&str] = &{
    let mut all = [AUTO; TONGUES.len() + 1];
    let mut i = 0;
    while i < TONGUES.len() {
        all[i + 1] = TONGUES[i].code;
        i += 1;
    }
    all
};

pub fn named(code: &str) -> Option<&'static Tongue> {
    TONGUES.iter().find(|t| t.code == code)
}

impl Tongue {
    pub fn name(&self) -> &'static str {
        crate::settings::tr(self.es, self.en)
    }

    /// Without its accents, by any of its names or its code.
    pub fn answers(&self, query: &str) -> bool {
        let bare = |s: &str| -> String {
            let plain = |c: char| "áéíóúü".chars().position(|a| a == c).map_or(c, |i| "aeiouu".as_bytes()[i] as char);
            s.to_lowercase().chars().map(plain).collect()
        };
        let q = bare(query.trim());
        self.code == q || [self.es, self.en, self.own].iter().any(|n| bare(n).contains(&q))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_has_its_own_place() {
        let mut places: Vec<u32> = TONGUES.iter().map(|t| t.index).collect();
        places.sort_unstable();
        places.dedup();
        assert!(places.len() == TONGUES.len() && places.last() < Some(&99));
        assert_eq!((CODES[0], CODES[1], CODES.len()), ("auto", "es", 58));
        assert!(CODES.iter().enumerate().all(|(i, c)| CODES[..i].iter().all(|o| o != c)));
        // After the first two and the usual ones, by name.
        assert!(TONGUES[12..].windows(2).all(|w| w[0].es.chars().next() <= w[1].es.chars().next()));
    }

    #[test]
    fn they_are_found_by_any_name() {
        let found = |q: &str| TONGUES.iter().filter(|t| t.answers(q)).map(|t| t.code).collect::<Vec<_>>();
        assert_eq!(found("aleman"), ["de"]);
        assert_eq!(found("Deut"), ["de"]);
        assert_eq!(found("japanese"), ["ja"]);
        assert_eq!(found("日本"), ["ja"]);
        assert_eq!(found("pt"), ["pt"]);
        assert_eq!(found("").len(), TONGUES.len());
        assert!(found("klingon").is_empty());
    }
}
