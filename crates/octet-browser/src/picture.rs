//! A picture of a tab's page, saved as a PNG file: [`Tab::screenshot`].

use std::path::Path;

use base64::Engine as _;
use serde_json::json;

use crate::browser::Tab;
use crate::error::{Error, Result};
use crate::script::PAGE_ANSWER;
use crate::stream::Size;

/// A picture of the whole page is at most this many CSS pixels high; a
/// longer page is pictured from its top down to here (the answer says so).
/// About ten screens: more makes a file nobody reads whole, and the browser
/// takes long to draw it.
pub const WHOLE_PAGE_MOST: u32 = 8_000;

/// How long a whole-page picture waits, after giving the page its own size
/// back, for the page to be drawn at that size again.
const REDRAWN_MOST: std::time::Duration = std::time::Duration::from_secs(2);

/// The answer while a picture of the tab is still being taken (no queue).
const PICTURE_UNDER_WAY: &str = "A picture of this page is still being taken. Try again in a moment.";

/// How long the browser is given to draw a picture.
const PICTURE_MOST: std::time::Duration = std::time::Duration::from_secs(30);

/// What [`Tab::screenshot`] saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pictured {
    /// The picture's size in pixels.
    pub size: Size,
    /// The page was longer than [`WHOLE_PAGE_MOST`] and only its top was
    /// pictured: how high it is (CSS pixels).
    pub cut_from: Option<u32>,
}

impl Tab {
    /// Save a PNG picture of what the page shows (`whole_page`: of the
    /// whole page, at most [`WHOLE_PAGE_MOST`] pixels of it from the top) at
    /// exactly `path`, which is made or replaced. A [`crate::Stream`] of the
    /// tab is not disturbed: what the browser sends because of the picture
    /// is not handed out as a change. Refused at once while another picture
    /// of the tab is being taken (also one whose caller gave up and whose
    /// answer has not come yet).
    pub async fn screenshot(&self, path: &Path, whole_page: bool) -> Result<Pictured> {
        if let Some(dialog) = self.dialog() {
            return Err(Error::Refused(dialog.blocks()));
        }
        // Ended however this ends, also when the caller stops waiting half
        // way (the future is dropped): see `Capturing`.
        let Some(mut capturing) = Capturing::begin(self) else {
            return Err(Error::Refused(PICTURE_UNDER_WAY.into()));
        };
        let taken = self.take_picture(whole_page, &mut capturing).await;
        drop(capturing);
        let (bytes, cut_from) = taken?;
        let size = png_size(&bytes).ok_or_else(|| Error::Browser("the picture is not a PNG".into()))?;
        if let Some(folder) = path.parent().filter(|folder| !folder.as_os_str().is_empty()) {
            std::fs::create_dir_all(folder).map_err(|err| {
                Error::Refused(format!("The folder {} cannot be made ({err}).", folder.display()))
            })?;
        }
        std::fs::write(path, &bytes).map_err(|err| {
            Error::Refused(format!("The picture cannot be saved at {} ({err}).", path.display()))
        })?;
        Ok(Pictured { size, cut_from })
    }

    /// A PNG picture of what the page shows now, as a person sees it: the
    /// visible part, at the view's size (its zoom included), scroll bars
    /// and all. Nothing is saved; a [`crate::Stream`] of the tab is not
    /// disturbed. Refused as [`Tab::screenshot`] is.
    pub async fn picture(&self) -> Result<Vec<u8>> {
        if let Some(dialog) = self.dialog() {
            return Err(Error::Refused(dialog.blocks()));
        }
        let Some(capturing) = Capturing::begin(self) else {
            return Err(Error::Refused(PICTURE_UNDER_WAY.into()));
        };
        let answer = self.page_call("Page.captureScreenshot", json!({ "format": "png" }), PICTURE_MOST).await;
        drop(capturing);
        let data = answer?["data"].as_str().unwrap_or_default().to_string();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data)
            .map_err(|_| Error::Browser("the picture could not be read".into()))?;
        png_size(&bytes).ok_or_else(|| Error::Browser("the picture is not a PNG".into()))?;
        Ok(bytes)
    }

    async fn take_picture(
        &self,
        whole_page: bool,
        capturing: &mut Capturing<'_>,
    ) -> Result<(Vec<u8>, Option<u32>)> {
        let mut params = json!({ "format": "png" });
        let mut cut_from = None;
        if whole_page {
            let metrics = self.page_call("Page.getLayoutMetrics", json!({}), PAGE_ANSWER).await?;
            let content = &metrics["cssContentSize"];
            let width = content["width"].as_f64().unwrap_or(1.0).max(1.0).ceil();
            let height = content["height"].as_f64().unwrap_or(1.0).max(1.0).ceil();
            let view = self.view();
            // Zoomed in, the picture is drawn larger: at most as many of its
            // own pixels high, so fewer of the page's.
            let most = (WHOLE_PAGE_MOST as f64 / view.scale().max(1.0)).floor();
            if height > most {
                cut_from = Some(height as u32);
            }
            let shown = height.min(most);
            params["clip"] = json!({ "x": 0, "y": 0, "width": width, "height": shown, "scale": 1 });
            // The page is laid out as high as it is (at most `most`) for the
            // picture, and given its own size back right after. (The
            // browser's own way, `captureBeyondViewport`, left the page's
            // scroll bars hidden for good: seen, the page was 15 pixels
            // wider after, and a stream of it showed that as a change.)
            // From here the page may be laid out for the picture: given its
            // own size back however this ends.
            capturing.relaid = true;
            self.page_call(
                "Emulation.setDeviceMetricsOverride",
                crate::browser::metrics(view, Some(shown as u32)),
                PAGE_ANSWER,
            )
            .await?;
        }
        // Without a clip: what the viewport shows, scroll bars and all.
        let answer = if whole_page {
            // The browser, when it has drawn the picture, puts back the size
            // the page had when the picture began (seen: a size given back
            // meanwhile was undone). So the answer is kept by `capturing`:
            // given up before it comes, the page gets its own size back only
            // after the browser has answered.
            capturing.picture =
                Some(self.shared.connection.ask(Some(&self.session), "Page.captureScreenshot", params)?);
            let slot = &mut capturing.picture;
            let answer = self
                .page_answer_or_dialog(
                    async move {
                        let answer = match slot.as_mut() {
                            Some(picture) => picture.await.unwrap_or(Err(Error::Stopped)),
                            None => Err(Error::Stopped),
                        };
                        // Answered: nothing is left to wait for.
                        *slot = None;
                        answer
                    },
                    PICTURE_MOST,
                )
                .await;
            if capturing.picture.is_some() {
                // Not answered (no answer in time, or a dialog): the page is
                // given its own size back when the browser has answered,
                // by `capturing` when it is dropped.
                return Err(match answer {
                    Ok(Err(dialog)) => Error::Refused(dialog.blocks()),
                    Ok(Ok(_)) => Error::NoAnswer("the page is busy"),
                    Err(err) => err,
                });
            }
            answer.and_then(|answer| answer.map_err(|dialog| Error::Refused(dialog.blocks())))
        } else {
            self.page_call("Page.captureScreenshot", params, PICTURE_MOST).await
        };
        if whole_page {
            for (method, params) in crate::browser::view_commands(self.view()) {
                let _ = self.call(method, params).await;
            }
            self.with_page(|page| page.own_size_back());
            capturing.relaid = false;
            // Until the page has been drawn at its own size again (two of
            // its animation frames), so that drawing still counts as the
            // picture's (a stream does not hand it out as a change). Seen on
            // a busy computer: without this it could come later than
            // `ECHO` after. A page too busy to draw is not waited for long.
            let frame = self.id().0.clone();
            let drawn = "function () {
                return new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => done(true))));
            }";
            let _ = tokio::time::timeout(REDRAWN_MOST, self.in_world(&frame, drawn, vec![])).await;
        }
        let answer = answer?;
        let data = answer["data"].as_str().unwrap_or_default();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data)
            .map_err(|_| Error::Browser("the picture could not be read".into()))?;
        Ok((bytes, cut_from))
    }
}

/// A picture being taken of a tab: while it lives, a [`crate::Stream`] of
/// the tab takes what the browser draws for its echo. Dropped, it ends that
/// (also when the picture's future is dropped half way, by a caller's time
/// limit), and when the page was still laid out for a whole-page picture it
/// gives the page its own size back (sent without waiting for the answer:
/// a drop cannot wait). When the browser was still drawing the picture,
/// both are done once it has answered (it puts back the size the page had
/// when the picture began), by a thread of their own.
struct Capturing<'t> {
    tab: &'t Tab,
    /// The page may be laid out for a whole-page picture now.
    relaid: bool,
    /// The whole-page picture the browser is drawing now: where its answer
    /// comes.
    picture: Option<crate::cdp::Asked>,
}

impl<'t> Capturing<'t> {
    /// `None` while another picture of the tab is being taken (also one
    /// given up whose answer has not come): the two would lay the page out
    /// for each other.
    fn begin(tab: &'t Tab) -> Option<Self> {
        match tab.with_page(|page| page.capture_alone()) {
            Some(false) => None,
            // (`None`: the tab has gone; the picture's calls say so.)
            _ => Some(Capturing { tab, relaid: false, picture: None }),
        }
    }

    /// The page gets its own size back (when it was laid out for the
    /// picture), and the picture ends.
    fn end(tab: &Tab, relaid: bool) {
        if relaid {
            for (method, params) in crate::browser::view_commands(tab.view()) {
                tab.shared.connection.send(Some(&tab.session), method, params);
            }
        }
        tab.with_page(|page| {
            if relaid {
                page.own_size_back();
            }
            page.capture_ended();
        });
    }
}

impl Drop for Capturing<'_> {
    fn drop(&mut self) {
        match self.picture.take() {
            Some(picture) if self.relaid => {
                // A thread, not a task: the caller's runtime may end first.
                // (The wait ends also when the browser goes away.)
                let tab = self.tab.clone();
                std::thread::spawn(move || {
                    let _ = picture.blocking_recv();
                    Capturing::end(&tab, true);
                });
            }
            _ => Capturing::end(self.tab, self.relaid),
        }
    }
}

/// The size of a PNG picture, from its header.
pub fn png_size(bytes: &[u8]) -> Option<Size> {
    if bytes.len() < 24 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    Some(Size { width, height })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_png_header_gives_the_size() {
        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        bytes.extend_from_slice(&640u32.to_be_bytes());
        bytes.extend_from_slice(&480u32.to_be_bytes());
        assert_eq!(png_size(&bytes), Some(Size { width: 640, height: 480 }));
        assert_eq!(png_size(b"GIF89a"), None);
    }
}
