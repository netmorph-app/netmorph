// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Texts of netmorph in German and English.
//!
//! The texts are in `locales/en.json` and `locales/de.json`; code refers to
//! them by key with [`tr!`]. A missing key, a missing translation or a wrong
//! placeholder is an error of the build.
//!
//! The language is one for the process ([`set_language`]). The service
//! answers every client in the language of the client: [`with_language`] and
//! [`scope`] override the language for a closure or a future. Details in
//! `docs/architecture.md#languages`.

#![forbid(unsafe_code)]

use std::cell::Cell;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU8, Ordering};
use std::task::{Context, Poll};

#[cfg(feature = "clap")]
pub mod help;
mod texts;

#[doc(hidden)]
pub use texts::{TextId, check, fill, find, is_plain, text};
pub use texts::{keys, lookup};

/// A language netmorph has texts in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Language {
    /// English, also for every language without texts.
    #[default]
    English = 0,
    /// German.
    German = 1,
}

impl Language {
    /// All languages.
    pub const ALL: [Self; 2] = [Self::German, Self::English];

    /// Code of the language, as in files and HTML.
    pub const fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::German => "de",
        }
    }

    /// The language with the code.
    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|language| language.code() == code)
    }

    /// The language for a language tag of the system such as `de-AT`;
    /// English if there are no texts in it.
    pub fn from_tag(tag: &str) -> Self {
        let primary = tag.split(['-', '_']).next().unwrap_or_default();
        Self::from_code(&primary.to_ascii_lowercase()).unwrap_or_default()
    }

    /// The language with the number `language as u8`; English if unknown.
    pub fn from_byte(byte: u8) -> Self {
        Self::ALL
            .into_iter()
            .find(|language| *language as u8 == byte)
            .unwrap_or_default()
    }

    /// Name of the language in the language itself.
    pub const fn native_name(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::German => "Deutsch",
        }
    }
}

/// The language of the process.
static LANGUAGE: AtomicU8 = AtomicU8::new(Language::English as u8);

thread_local! {
    /// The language of what runs on this thread at the moment.
    static OVERRIDE: Cell<Option<Language>> = const { Cell::new(None) };
}

/// Sets the language of the process.
pub fn set_language(language: Language) {
    LANGUAGE.store(language as u8, Ordering::Relaxed);
}

/// The language texts are in now.
pub fn language() -> Language {
    OVERRIDE
        .get()
        .unwrap_or_else(|| Language::from_byte(LANGUAGE.load(Ordering::Relaxed)))
}

/// Restores the language of the thread, also after a panic.
struct Restore(Option<Language>);

impl Drop for Restore {
    fn drop(&mut self) {
        OVERRIDE.set(self.0);
    }
}

/// Runs `work` with texts in `language`, whatever the language of the
/// process is. Does not reach threads and tasks started in it, see
/// [`inherit`].
pub fn with_language<T>(language: Language, work: impl FnOnce() -> T) -> T {
    let _restore = Restore(OVERRIDE.replace(Some(language)));
    work()
}

/// The closure with the language of the caller, for another thread.
pub fn inherit<T>(work: impl FnOnce() -> T) -> impl FnOnce() -> T {
    let language = language();
    move || with_language(language, work)
}

/// Runs `future` with texts in `language`. Does not reach tasks started in
/// it.
pub fn scope<F: Future>(language: Language, future: F) -> Scope<F> {
    Scope {
        language,
        future: Box::pin(future),
    }
}

/// Future of [`scope`].
#[derive(Debug)]
pub struct Scope<F> {
    language: Language,
    future: Pin<Box<F>>,
}

impl<F: Future> Future for Scope<F> {
    type Output = F::Output;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let language = self.language;
        with_language(language, || self.future.as_mut().poll(context))
    }
}

/// The decimal separator of the language of [`language`].
pub fn decimal_separator() -> &'static str {
    match language() {
        Language::English => ".",
        Language::German => ",",
    }
}

/// The text with the key in the language of [`language`].
///
/// Without placeholders the result is a `&'static str`. Placeholders are
/// given by name, as variable or with a value, and give a `String`:
///
/// ```
/// use netmorph_i18n::tr;
///
/// let error = "access denied";
/// assert_eq!(tr!("common.cancel"), "Cancel");
/// assert_eq!(
///     tr!("common.the-log-cannot-be-read", error),
///     "The log cannot be read: access denied"
/// );
/// ```
///
/// An unknown key and a missing or superfluous placeholder do not compile.
#[macro_export]
macro_rules! tr {
    ($key:literal $(,)?) => {{
        const ID: $crate::TextId = $crate::find($key);
        const _: () = $crate::is_plain(ID);
        $crate::text(ID)
    }};
    ($key:literal, $($name:ident $(= $value:expr)?),+ $(,)?) => {{
        const ID: $crate::TextId = $crate::find($key);
        const _: () = $crate::check(ID, &[$(stringify!($name)),+]);
        $crate::fill(ID, &[$((stringify!($name), &$crate::tr!(@value $name $(= $value)?))),+])
    }};
    (@value $name:ident = $value:expr) => { $value };
    (@value $name:ident) => { $name };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_tags_of_the_system_are_matched_by_their_language() {
        for (tag, language) in [
            ("de", Language::German),
            ("de-DE", Language::German),
            ("DE-at", Language::German),
            ("en-US", Language::English),
            ("fr-FR", Language::English),
            ("", Language::English),
        ] {
            assert_eq!(Language::from_tag(tag), language, "{tag}");
        }
    }

    #[test]
    fn codes_and_numbers_round_trip() {
        for language in Language::ALL {
            assert_eq!(Language::from_code(language.code()), Some(language));
            assert_eq!(Language::from_byte(language as u8), language);
        }
        assert_eq!(Language::from_code("fr"), None);
        assert_eq!(Language::from_byte(9), Language::English);
    }

    #[test]
    fn texts_follow_the_language_of_the_thread() {
        assert_eq!(tr!("common.cancel"), "Cancel");
        with_language(Language::German, || {
            assert_eq!(tr!("common.cancel"), "Abbrechen");
            with_language(Language::English, || {
                assert_eq!(tr!("common.cancel"), "Cancel");
            });
            assert_eq!(tr!("common.cancel"), "Abbrechen");
            let work = inherit(|| tr!("common.cancel"));
            assert_eq!(std::thread::spawn(work).join().unwrap(), "Abbrechen");
        });
        assert_eq!(tr!("common.cancel"), "Cancel");
    }

    #[test]
    fn the_language_is_restored_after_a_panic() {
        let result = std::panic::catch_unwind(|| {
            with_language(Language::German, || panic!("on purpose"));
        });
        assert!(result.is_err());
        assert_eq!(language(), Language::English);
    }

    #[test]
    fn a_future_keeps_its_language_between_polls() {
        let mut steps = 0;
        let future = std::future::poll_fn(move |_| {
            steps += 1;
            if steps < 3 {
                return Poll::Pending;
            }
            Poll::Ready(language())
        });
        let mut scoped = std::pin::pin!(scope(Language::German, future));
        let mut context = Context::from_waker(std::task::Waker::noop());
        for _ in 0..2 {
            assert!(scoped.as_mut().poll(&mut context).is_pending());
            assert_eq!(language(), Language::English);
        }
        assert_eq!(
            scoped.as_mut().poll(&mut context),
            Poll::Ready(Language::German)
        );
    }

    #[test]
    fn placeholders_are_filled_by_name() {
        let error = "x {name} y";
        assert_eq!(
            tr!("common.the-log-cannot-be-read", error),
            "The log cannot be read: x {name} y"
        );
    }
}
