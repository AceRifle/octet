//! What the window's own web view kept of what was typed into the page.
//!
//! Its suggestions are off (`generalAutofillEnabled: false` in
//! `tauri.conf.json`), but an earlier version had them on, and WebView2 kept
//! what was typed into plain fields and boxes in its profile in the clear
//! (a key typed with "Show" on, for one). At every start, once the page has
//! drawn itself, the window's own profile forgets those two kinds of data and
//! nothing else: the page's own saved state, cookies and the rest stay.
//!
//! WebView2's `ICoreWebView2Profile2::ClearBrowsingData` (runtime
//! 1.0.1245.22 and later; the profile through `ICoreWebView2_13`, 1.0.1210.39).
//! A runtime too old for it: nothing happens, one line in the log.
//! (The browser pane's browser is another program with its own profile.)

#[cfg(windows)]
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_BROWSING_DATA_KINDS, COREWEBVIEW2_BROWSING_DATA_KINDS_GENERAL_AUTOFILL,
    COREWEBVIEW2_BROWSING_DATA_KINDS_PASSWORD_AUTOSAVE,
};

/// The kinds cleared: what WebView2 kept for its suggestions (general
/// autofill) and its saved passwords (password autosave). Nothing else.
#[cfg(windows)]
pub fn kinds() -> COREWEBVIEW2_BROWSING_DATA_KINDS {
    COREWEBVIEW2_BROWSING_DATA_KINDS_GENERAL_AUTOFILL | COREWEBVIEW2_BROWSING_DATA_KINDS_PASSWORD_AUTOSAVE
}

/// Have the window's own profile forget what it kept for suggestions and
/// saved passwords. Asynchronous: it does not hold up the page.
#[cfg(windows)]
pub fn forget(window: &tauri::WebviewWindow) {
    use webview2_com::ClearBrowsingDataCompletedHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2Profile2, ICoreWebView2_13};
    use windows::core::Interface;

    let _ = window.with_webview(|webview| unsafe {
        let Ok(page) = webview.controller().CoreWebView2() else { return };
        let profile = page.cast::<ICoreWebView2_13>().and_then(|page| page.Profile());
        let Ok(profile) = profile.and_then(|profile| profile.cast::<ICoreWebView2Profile2>()) else {
            eprintln!("octet: this WebView2 runtime is too old to clear what it kept of typed text");
            return;
        };
        let done = ClearBrowsingDataCompletedHandler::create(Box::new(|result| {
            if result.is_err() {
                eprintln!("octet: what WebView2 kept of typed text was not wholly cleared ({result:?})");
            }
            Ok(())
        }));
        if let Err(err) = profile.ClearBrowsingData(kinds(), &done) {
            eprintln!("octet: what WebView2 kept of typed text could not be cleared ({err})");
        }
    });
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_PROFILE, COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_SITE,
        COREWEBVIEW2_BROWSING_DATA_KINDS_BROWSING_HISTORY, COREWEBVIEW2_BROWSING_DATA_KINDS_COOKIES,
        COREWEBVIEW2_BROWSING_DATA_KINDS_LOCAL_STORAGE, COREWEBVIEW2_BROWSING_DATA_KINDS_SETTINGS,
    };

    /// Suggestions and saved passwords, and none of the page's own state.
    #[test]
    fn only_what_was_kept_of_typed_text_is_cleared() {
        assert_eq!(kinds().0, 1024 | 2048);
        for kept in [
            COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_PROFILE,
            COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_SITE,
            COREWEBVIEW2_BROWSING_DATA_KINDS_LOCAL_STORAGE,
            COREWEBVIEW2_BROWSING_DATA_KINDS_COOKIES,
            COREWEBVIEW2_BROWSING_DATA_KINDS_SETTINGS,
            COREWEBVIEW2_BROWSING_DATA_KINDS_BROWSING_HISTORY,
        ] {
            assert_eq!(kinds().0 & kept.0, 0, "{kept:?}");
        }
    }
}
