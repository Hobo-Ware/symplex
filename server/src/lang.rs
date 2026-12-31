use rustc_hash::FxHashMap;
use std::sync::LazyLock;

pub struct Language {
    pub two: &'static str,
    pub three: &'static str,
    pub bibliographic: &'static str,
    pub english: &'static str,
    pub native: &'static str,
}

static ALL: LazyLock<Vec<Language>> = LazyLock::new(|| {
    include_str!("../data/languages.tsv")
        .lines()
        .filter_map(|l| {
            let mut c = l.split('\t');
            Some(Language { two: c.next()?, three: c.next()?, bibliographic: c.next()?, english: c.next()?, native: c.next()? })
        })
        .collect()
});

static BY_CODE: LazyLock<FxHashMap<&'static str, usize>> = LazyLock::new(|| {
    let mut map = FxHashMap::default();
    for (n, l) in ALL.iter().enumerate() {
        for code in [l.two, l.three, l.bibliographic] {
            if !code.is_empty() {
                map.insert(code, n);
            }
        }
    }
    map
});

pub fn find(code: &str) -> Option<&'static Language> {
    let base = code.split(['-', '_']).next()?.to_ascii_lowercase();
    BY_CODE.get(base.as_str()).map(|n| &ALL[*n])
}

pub fn by_english_name(name: &str) -> Option<&'static Language> {
    ALL.iter().find(|l| l.english.eq_ignore_ascii_case(name))
}
