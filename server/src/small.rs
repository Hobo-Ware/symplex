//! Text and optional numbers that take little room, because a library holds hundreds of thousands of them.

use parking_lot::RwLock;
use rustc_hash::FxHashSet;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::alloc::{Layout, alloc, dealloc, handle_alloc_error};
use std::ptr::NonNull;
use std::sync::LazyLock;

const HEAD: usize = size_of::<u32>();

/// Text behind one pointer, with its length stored in front of it. Empty text takes no memory of its own.
#[derive(Default)]
#[repr(transparent)]
pub struct Str(Option<NonNull<u8>>);

// SAFETY: `Str` owns its bytes, never changes them and shares them only as `&str`.
unsafe impl Send for Str {}
unsafe impl Sync for Str {}

impl Str {
    fn layout(len: usize) -> Layout {
        Layout::from_size_align(HEAD + len, align_of::<u32>()).expect("text fits in memory")
    }

    fn new(text: &str) -> Str {
        if text.is_empty() {
            return Str(None);
        }
        let len = u32::try_from(text.len()).expect("text is under 4 GB");
        let layout = Str::layout(text.len());
        // SAFETY: the block has room for the length and the text, and is aligned for the length.
        unsafe {
            let Some(at) = NonNull::new(alloc(layout)) else { handle_alloc_error(layout) };
            at.cast::<u32>().write(len);
            at.add(HEAD).copy_from_nonoverlapping(NonNull::from(text).cast(), text.len());
            Str(Some(at))
        }
    }
}

impl Drop for Str {
    fn drop(&mut self) {
        if let Some(at) = self.0 {
            // SAFETY: `new` made this block with the layout that belongs to this length.
            unsafe { dealloc(at.as_ptr(), Str::layout(at.cast::<u32>().read() as usize)) }
        }
    }
}

impl std::ops::Deref for Str {
    type Target = str;
    fn deref(&self) -> &str {
        let Some(at) = self.0 else { return "" };
        // SAFETY: `new` wrote this many bytes of valid text behind the length.
        unsafe { std::str::from_utf8_unchecked(std::slice::from_raw_parts(at.add(HEAD).as_ptr(), at.cast::<u32>().read() as usize)) }
    }
}

impl Clone for Str {
    fn clone(&self) -> Str {
        Str::new(self)
    }
}

impl From<&str> for Str {
    fn from(text: &str) -> Str {
        Str::new(text)
    }
}

impl From<String> for Str {
    fn from(text: String) -> Str {
        Str::new(&text)
    }
}

impl From<&String> for Str {
    fn from(text: &String) -> Str {
        Str::new(text)
    }
}

impl From<std::borrow::Cow<'_, str>> for Str {
    fn from(text: std::borrow::Cow<str>) -> Str {
        Str::new(&text)
    }
}

impl std::borrow::Borrow<str> for Str {
    fn borrow(&self) -> &str {
        self
    }
}

impl std::borrow::Borrow<str> for &'static Str {
    fn borrow(&self) -> &str {
        self
    }
}

impl AsRef<str> for Str {
    fn as_ref(&self) -> &str {
        self
    }
}

impl AsRef<std::path::Path> for Str {
    fn as_ref(&self) -> &std::path::Path {
        (**self).as_ref()
    }
}

impl std::fmt::Debug for Str {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        std::fmt::Debug::fmt(&**self, f)
    }
}

impl std::fmt::Display for Str {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        std::fmt::Display::fmt(&**self, f)
    }
}

impl PartialEq for Str {
    fn eq(&self, other: &Str) -> bool {
        **self == **other
    }
}

impl Eq for Str {}

impl PartialOrd for Str {
    fn partial_cmp(&self, other: &Str) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Str {
    fn cmp(&self, other: &Str) -> std::cmp::Ordering {
        (**self).cmp(&**other)
    }
}

impl std::hash::Hash for Str {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        (**self).hash(state)
    }
}

impl Serialize for Str {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(self)
    }
}

impl<'de> Deserialize<'de> for Str {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Str, D::Error> {
        struct Text;
        impl serde::de::Visitor<'_> for Text {
            type Value = Str;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("text")
            }
            fn visit_str<E>(self, text: &str) -> Result<Str, E> {
                Ok(text.into())
            }
        }
        from.deserialize_str(Text)
    }
}

impl rusqlite::ToSql for Str {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        (**self).to_sql()
    }
}

/// Text that many items share, such as a studio. Each different one is kept once, for as long as the server runs.
#[derive(Clone, Copy)]
pub struct Word(&'static Str);

static WORDS: LazyLock<RwLock<FxHashSet<&'static Str>>> = LazyLock::new(RwLock::default);

impl From<&str> for Word {
    fn from(text: &str) -> Word {
        if let Some(known) = WORDS.read().get(text) {
            return Word(known);
        }
        let mut words = WORDS.write();
        if let Some(known) = words.get(text) {
            return Word(known);
        }
        let new: &'static Str = Box::leak(Box::new(text.into()));
        words.insert(new);
        Word(new)
    }
}

impl Default for Word {
    fn default() -> Word {
        static EMPTY: Str = Str(None);
        Word(&EMPTY)
    }
}

impl std::ops::Deref for Word {
    type Target = str;
    fn deref(&self) -> &str {
        self.0
    }
}

impl std::fmt::Debug for Word {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// A number type with one value that stands for "none".
pub trait Spare: Copy {
    const NONE: Self;
    fn is_none(self) -> bool;
}

impl Spare for i32 {
    const NONE: i32 = i32::MIN;
    fn is_none(self) -> bool {
        self == Self::NONE
    }
}

impl Spare for i64 {
    const NONE: i64 = i64::MIN;
    fn is_none(self) -> bool {
        self == Self::NONE
    }
}

impl Spare for f64 {
    const NONE: f64 = f64::NAN;
    fn is_none(self) -> bool {
        self.is_nan()
    }
}

/// `Option<T>` in the room of a `T`.
#[derive(Clone, Copy)]
pub struct Maybe<T>(T);

impl<T: Spare> Maybe<T> {
    pub fn get(self) -> Option<T> {
        (!self.0.is_none()).then_some(self.0)
    }

    pub fn map<R>(self, f: impl FnOnce(T) -> R) -> Option<R> {
        self.get().map(f)
    }

    pub fn and_then<R>(self, f: impl FnOnce(T) -> Option<R>) -> Option<R> {
        self.get().and_then(f)
    }

    pub fn filter(self, f: impl FnOnce(&T) -> bool) -> Option<T> {
        self.get().filter(f)
    }

    pub fn unwrap_or(self, other: T) -> T {
        self.get().unwrap_or(other)
    }

    pub fn is_some(self) -> bool {
        !self.0.is_none()
    }

    pub fn is_none(self) -> bool {
        self.0.is_none()
    }
}

impl<T: Spare> Default for Maybe<T> {
    fn default() -> Self {
        Maybe(T::NONE)
    }
}

impl<T: Spare> From<Option<T>> for Maybe<T> {
    fn from(value: Option<T>) -> Self {
        Maybe(value.unwrap_or(T::NONE))
    }
}

impl<T: Spare + std::fmt::Debug> std::fmt::Debug for Maybe<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        self.get().fmt(f)
    }
}

impl<T: Spare + PartialEq> PartialEq for Maybe<T> {
    fn eq(&self, other: &Self) -> bool {
        self.get() == other.get()
    }
}

impl<T: Spare + rusqlite::ToSql> rusqlite::ToSql for Maybe<T> {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        if self.is_none() { Ok(rusqlite::types::Null.into()) } else { self.0.to_sql() }
    }
}

impl<T: Spare + PartialEq> PartialEq<Option<T>> for Maybe<T> {
    fn eq(&self, other: &Option<T>) -> bool {
        self.get() == *other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_survives_copies_and_empties() {
        let words = ["", "a", "Amélie", "日本語", &"long ".repeat(5000)];
        let kept: Vec<Str> = words.iter().map(|w| Str::from(*w)).collect();
        let copies = kept.clone();
        drop(kept);
        assert!(copies.iter().zip(words).all(|(a, b)| **a == *b));
        assert_eq!((size_of::<Str>(), Str::default().len()), (8, 0));
        let sent = std::thread::spawn(move || copies[3].to_string()).join().unwrap();
        assert_eq!(sent, "日本語");
    }

    #[test]
    fn maybe_numbers_take_no_extra_room() {
        assert_eq!((size_of::<Maybe<i64>>(), size_of::<Maybe<i32>>()), (8, 4));
        assert_eq!(Maybe::from(Some(0.0)).get(), Some(0.0));
        assert_eq!(Maybe::<i64>::default().get(), None);
        assert_eq!(Maybe::from(Some(-5)), Some(-5));
    }
}
