//! Pictures of a tab for somebody watching.
//!
//! - Nothing is made until a stream is started for a tab, and nothing after
//!   it was stopped.
//! - Frames are JPEG and never larger than the size the watcher names (but
//!   see [`moving`] for a still 1 pixel wide); the page's own size does not
//!   change ([`fit`]).
//! - Each frame waits for the caller's [`Stream::ack`] before the next is
//!   asked for: the browser itself holds the next screencast frame back until
//!   the last one is acknowledged, so a slow watcher never makes frames pile
//!   up.
//! - While the page keeps changing, frames come from the browser's
//!   screencast at three quarters of the size ([`moving`]) and lower
//!   quality, at most one every [`MOVING_EVERY`] (20 a second): a watcher's
//!   acknowledgement that comes sooner after the frame was handed out is
//!   held back from the browser until then (and sent by the next call of
//!   [`Stream::next`]), so the browser makes no frame meanwhile instead of
//!   making frames to be thrown away. Once the page has **settled** — no
//!   new screencast frame for [`SETTLE`] after the last one was acknowledged
//!   *to the browser* — one sharp still at the full size follows (a
//!   screenshot), and then nothing until the page changes again. While an
//!   acknowledgement is held back the browser may send nothing, so that time
//!   never counts as quiet: the [`SETTLE`] begins when the browser is told.
//! - Not every screencast frame is a change. A frame that repeats the last
//!   one or any picture dropped as no change since a picture was last handed
//!   out (the page as it was, however late the browser sends it), a frame
//!   drawn at another size than the page's, and the frames the browser
//!   sends because a still was taken (its "echo": coming within [`ECHO`] of
//!   it) or while a [`Tab::screenshot`] is taken or within [`ECHO`] after
//!   (after a whole-page one, within [`PICTURE_ECHO_MOST`]), are
//!   acknowledged and not handed out ([`Stream::dropped`] counts them). When
//!   a frame came counts, not when it is read: a watcher may ask for it long
//!   after. Counting the echo as a change would make a still, an echo, a
//!   still... for ever. A frame in a picture's time that shows something not
//!   seen before may be a change: it is looked at once more, and a change
//!   comes as that look's still.
//! - A frame dropped after the still may have hidden a change: the browser
//!   draws nothing new while a frame is on the way, and it does not send the
//!   skipped drawing once the frame is acknowledged (the trial lost a single
//!   change for good that way; in review's test, green then blue 700 ms
//!   later: blue was drawn while the echo of a look was on its way, and no
//!   frame of it ever came). So after such a frame one more still is taken
//!   once the page has been quiet for [`SETTLE`]. It is handed out only when
//!   it differs from the last still (and is then treated as a new still).
//!   Each still makes an echo, which is again such a frame: the looking ends
//!   after [`FRUITLESS_LOOKS_MOST`] looks in a row that showed nothing new,
//!   so a page that stays still costs that many screenshots more. A change
//!   is then lost only when the page draws it while the last of those
//!   looks' echoes is on its way (a millisecond or two, about a second after
//!   the page's last change; on two busy processor cores up to a second and
//!   more, seen in the tests), against the whole time of the looks before.
//!   A dropped frame that waited longer than [`ECHO`] to be read (the
//!   watcher was away, and the browser drew nothing new meanwhile) asks for
//!   one more look even then.
//! - So that no change is lost for good, the looking does not end there: once
//!   those looks are over, the stream goes on looking slowly, one look every
//!   [`LOOK_EVERY`] (3 seconds) after the last, for as long as it runs and
//!   the page rests. Such a look is handed out, like the others, only when it
//!   differs from the last still; a change the page drew under the last
//!   quick look's echo comes within [`LOOK_EVERY`] that way. A screencast
//!   frame that is a change (the browser's own report) ends the slow pace
//!   and the stream goes on as above. A resting page that is followed costs
//!   one screenshot every [`LOOK_EVERY`] and its echo, nothing more: the
//!   slow look's echo does not start the quick looks again (they are at
//!   their bound, see [`FRUITLESS_LOOKS_MOST`]). One exception, at most one
//!   quick look per slow look: a frame dropped as the slow look's echo that
//!   is no picture seen as an echo since the last picture handed out (a
//!   resting page's echoes are the same pictures each time) may be a change
//!   the page drew in that moment, so it is looked at once more. That look's
//!   own echo asks for nothing (it is a quick look, at the bound).
//! - While a still is being taken, frames that come are read and
//!   acknowledged at once, not handed out (the still shows the page), so
//!   that none holds the browser back until the still is there; one more
//!   look follows, under the same bound.
//! - A still is quick to take only while the browser draws: some browsers
//!   hand out a picture of a page at rest when they next draw it, which may
//!   be more than a second later (Edge 158 drawing with a graphics card:
//!   0.06–1.6 s, against 20–40 ms drawing in software). Such a look would
//!   stretch the quick looks over seconds, and a change the page makes
//!   meanwhile would come only as the look's still, late. So a still not
//!   there after [`NUDGE_AFTER`] makes the browser draw something that
//!   changes no pixel ([`Stream::nudge`]); a browser that answers sooner is
//!   never nudged.
//! - [`Stream::next`] may be given up half way and called again: a still
//!   being taken stays the stream's, and the next call waits for that one
//!   (giving up every few milliseconds still lets each still finish).
//! - "Settled" means the page drew nothing for [`SETTLE`]. On a busy
//!   computer that can also happen while a page moves; the still then comes
//!   early and the frames go on when the page draws again.

use std::time::Duration;

use base64::Engine;
use serde_json::json;
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

use crate::browser::Tab;
use crate::cdp::Event;
use crate::error::{Error, Result};
use crate::page::Arrival;

/// How long a page must stay still to count as settled.
pub const SETTLE: Duration = Duration::from_millis(300);
/// How long after a still a screencast frame counts as its echo.
pub const ECHO: Duration = Duration::from_millis(250);
/// After a whole-page picture ([`Tab::screenshot`]) the page is given its
/// own size back, and the browser draws it again, late on a busy computer
/// (seen: 1.7 s after the picture here held to two processors; on GitHub's
/// Linux computer at 1.41 and 1.78 s), and more than once. A redraw that
/// shows the page as it was is no change whenever it comes (see the
/// module's notes). For this long after the size was given back, a frame
/// showing something not seen before is not handed out either, as it may
/// be a redraw half done: it is looked at once more, and a change the page
/// made meanwhile comes as that look's still (a little late, not lost).
/// Past this, such a frame is a change; one the picture made that came
/// later still would be handed out as one (a frame too many, nothing lost).
pub const PICTURE_ECHO_MOST: Duration = Duration::from_secs(5);
/// JPEG quality of the frames while the page changes.
pub const MOVING_QUALITY: u32 = 50;
/// The least time between two frames handed out while the page changes: at
/// most 20 a second. Kept by holding back the browser's acknowledgement of
/// the last frame (see the module's notes).
pub const MOVING_EVERY: Duration = Duration::from_millis(50);
/// The widest a frame is made while the page changes (unless half the
/// still is wider: see [`moving`]).
pub const MOVING_WIDEST: u32 = 640;
/// How often the stream looks at a page at rest once the quick looks after
/// its still are over (see the module's notes): one screenshot this long
/// after the last.
pub const LOOK_EVERY: Duration = Duration::from_secs(3);
/// At most this many pictures dropped as echoes are remembered (to know a
/// resting page's echo again).
const ECHOES_KEPT: usize = 16;
/// How long a still's picture may take before the browser is nudged to
/// draw (see [`Stream::nudge`]), and how often again while it is not there.
/// A browser that answers sooner (most do, in 20–50 ms) is never nudged.
const NUDGE_AFTER: Duration = Duration::from_millis(50);
/// JPEG quality of the still once it has settled.
pub const STILL_QUALITY: u32 = 85;

/// A width and a height in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// The largest picture of a `page` that fits in `most` without being made
/// larger than the page itself, keeping its shape. Never smaller than 1×1.
pub fn fit(page: Size, most: Size) -> Size {
    let page_w = page.width.max(1) as u64;
    let page_h = page.height.max(1) as u64;
    let most_w = most.width.max(1).min(page.width.max(1)) as u64;
    let most_h = most.height.max(1).min(page.height.max(1)) as u64;
    // Scale by the tighter of the two limits.
    let (width, height) = if most_w * page_h <= most_h * page_w {
        (most_w, (page_h * most_w / page_w).max(1))
    } else {
        ((page_w * most_h / page_h).max(1), most_h)
    };
    Size { width: width as u32, height: height as u32 }
}

/// Half of a size: the smallest the frames are while the page changes.
pub fn half(size: Size) -> Size {
    Size { width: (size.width / 2).max(1), height: (size.height / 2).max(1) }
}

/// The size of the frames while the page changes, for a still of `full`:
/// three quarters of it, but at most [`MOVING_WIDEST`] wide and never less
/// than [`half`] of it (when half is wider than that, half), keeping the
/// still's shape.
///
/// Never the still's own width. A drawing at the still's width is how the
/// still's echo is known (`Stream::is_echo` judges by the width the page
/// was drawn at), and the watcher is told a still from a moving frame by
/// `Frame::sharp`; keeping the two widths apart as well means that nothing
/// that tells pictures by their width can take one for the other. Three
/// quarters (or half) of a width of 2 or more is always narrower; a still
/// 1 pixel wide has no narrower width, so its moving frames are 2 pixels
/// wide (the one case where a frame is wider than the watcher asked).
pub fn moving(full: Size) -> Size {
    let full_width = full.width.max(1) as u64;
    let full_height = full.height.max(1) as u64;
    let half_width = (full_width / 2).max(1);
    let mut width = (full_width * 3 / 4).min(MOVING_WIDEST as u64).max(half_width);
    if width == full_width {
        width = full_width + 1;
    }
    let height = (full_height * width / full_width).max(1);
    Size { width: width as u32, height: height as u32 }
}

/// The width and height a JPEG says it has (its frame header), if it is one.
pub fn jpeg_size(bytes: &[u8]) -> Option<Size> {
    if bytes.get(..2)? != [0xFF, 0xD8] {
        return None;
    }
    let mut at = 2;
    while at + 4 <= bytes.len() {
        if bytes[at] != 0xFF {
            return None;
        }
        let marker = bytes[at + 1];
        if marker == 0xFF {
            at += 1;
            continue;
        }
        let length = u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]) as usize;
        // Start-of-frame markers (not DHT, JPG or DAC).
        if (0xC0..=0xCF).contains(&marker) && ![0xC4, 0xC8, 0xCC].contains(&marker) {
            let header = bytes.get(at + 4..at + 9)?;
            let height = u16::from_be_bytes([header[1], header[2]]) as u32;
            let width = u16::from_be_bytes([header[3], header[4]]) as u32;
            return Some(Size { width, height });
        }
        at += 2 + length;
    }
    None
}

/// One picture for the watcher.
#[derive(Debug, Clone)]
pub struct Frame {
    /// The JPEG, base64-encoded as the browser sent it.
    pub jpeg_base64: String,
    pub size: Size,
    /// The sharp still after the page settled (`false`: a frame while it
    /// changes).
    pub sharp: bool,
}

impl Frame {
    pub fn jpeg(&self) -> Vec<u8> {
        base64::engine::general_purpose::STANDARD.decode(&self.jpeg_base64).unwrap_or_default()
    }
}

enum Waiting {
    /// Nothing handed out is waiting for its acknowledgement.
    Nothing,
    /// A screencast frame; its acknowledgement goes to the browser.
    Screencast(i64),
    /// The still (nothing to tell the browser).
    Still,
}

/// A running stream of one tab's pictures.
pub struct Stream {
    tab: Tab,
    events: mpsc::UnboundedReceiver<Event>,
    full: Size,
    waiting: Waiting,
    /// Whether the page changed since the last still.
    moved: bool,
    /// When the last screencast frame was acknowledged to the browser
    /// (`None` while an acknowledgement is held back: nothing is quiet then).
    acked_at: Option<Instant>,
    /// The least time between two frames handed out while the page changes
    /// ([`MOVING_EVERY`]).
    every: Duration,
    /// When the last frame was handed out while the page changes.
    handed_at: Option<Instant>,
    /// The watcher's acknowledgement of that frame, held back from the
    /// browser until the time given (sent by [`Stream::next`]).
    held: Option<(i64, Instant)>,
    stopped: bool,
    /// The last screencast frame that came, to know the same one again.
    last: Option<u64>,
    /// When the last still was taken (see `is_echo`).
    still_at: Option<Instant>,
    /// The last still handed out, to know the same one again.
    last_still: Option<u64>,
    /// A frame was dropped after the still: look once more when it is quiet.
    recheck: bool,
    dropped: u64,
    /// Looks in a row, since a picture was last handed out, that showed
    /// nothing new.
    fruitless: u32,
    /// The still being taken, kept across calls of [`Stream::next`].
    looking: Option<Look>,
    /// How many stills were taken (handed out or not).
    looks: u64,
    /// A frame came while the still was being taken.
    came_while_looking: bool,
    /// One of them was no picture in `echoes`.
    fresh_while_looking: bool,
    /// The browser was told to draw highlights for [`Stream::nudge`].
    overlay_on: bool,
    /// The last look was a slow one ([`LOOK_EVERY`]).
    slow_look: bool,
    /// The pictures dropped (echoes, repeats) since a picture was last
    /// handed out, the latest last (at most `ECHOES_KEPT`).
    echoes: Vec<u64>,
}

/// A still being taken: what the browser is to answer next.
struct Look {
    /// It is the second look (the page did not move since the last still).
    second_look: bool,
    stage: Stage,
    /// When a call of [`Stream::next`] last began to wait for the answer.
    waiting_since: Instant,
    /// When to nudge the browser next while the picture is not there
    /// ([`Stream::nudge`]; only while the picture itself is asked for).
    nudge_at: Option<Instant>,
    /// How many nudges were sent for it.
    nudges: u32,
}

enum Stage {
    /// The page's layout (where the visible part is).
    Metrics(crate::cdp::Asked),
    /// The picture itself.
    Capture(crate::cdp::Asked),
}

/// What ended one wait for a still's answer.
enum Woke {
    Answer(Option<Result<serde_json::Value>>),
    Event(Option<Event>),
    Nudge,
}

/// At most this many looks in a row that show nothing new, after a picture
/// was handed out, before the stream waits for the page to move again
/// (see the module's notes). Three: a change lost under the first or the
/// second look's echo is still caught, and a page at rest costs three
/// screenshots, about a second, after its last change; after them, one
/// every [`LOOK_EVERY`].
pub const FRUITLESS_LOOKS_MOST: u32 = 3;

fn fingerprint(data: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    data.hash(&mut hasher);
    hasher.finish()
}

impl Tab {
    /// Start pictures for a watcher whose pictures may be at most `most`.
    pub async fn stream(&self, most: Size) -> Result<Stream> {
        self.stream_paced(most, MOVING_EVERY).await
    }

    /// [`Tab::stream`] with another least time between two frames while
    /// the page changes; `Duration::ZERO` is the stream as it was before
    /// [`MOVING_EVERY`]. For the tests that measure what the cap changes.
    #[doc(hidden)]
    pub async fn stream_paced(&self, most: Size, every: Duration) -> Result<Stream> {
        let view = self.view();
        let full = fit(Size { width: view.width, height: view.height }, most);
        let small = moving(full);
        let events = self.events();
        self.call(
            "Page.startScreencast",
            json!({
                "format": "jpeg",
                "quality": MOVING_QUALITY,
                "maxWidth": small.width,
                "maxHeight": small.height,
                "everyNthFrame": 1,
                // The browser holds the next frame until this one is
                // acknowledged (it would otherwise keep three on the way).
                "maxFramesInFlight": 1,
            }),
        )
        .await?;
        Ok(Stream {
            tab: self.clone(),
            events,
            full,
            waiting: Waiting::Nothing,
            moved: true,
            acked_at: Some(Instant::now()),
            every,
            handed_at: None,
            held: None,
            stopped: false,
            last: None,
            still_at: None,
            last_still: None,
            recheck: false,
            dropped: 0,
            fruitless: 0,
            looking: None,
            looks: 0,
            came_while_looking: false,
            fresh_while_looking: false,
            overlay_on: false,
            slow_look: false,
            echoes: Vec::new(),
        })
    }
}

impl Stream {
    /// The size of the sharp still.
    pub fn full_size(&self) -> Size {
        self.full
    }

    /// How many frames the browser sent that showed no change (the same
    /// picture again, or a still's echo): acknowledged, not handed out.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// How many stills were taken, handed out or not (a still that showed
    /// nothing new is not handed out).
    pub fn looks(&self) -> u64 {
        self.looks
    }

    /// The next picture. Waits while the last one is not acknowledged.
    /// `Err` when the tab or the browser has gone.
    ///
    /// Safe to drop half way (a caller may wait for it in `select!` or with
    /// a time limit, and ask again): nothing is lost. A still being taken
    /// stays the stream's, and the next call goes on waiting for it instead
    /// of beginning another.
    pub async fn next(&mut self) -> Result<Frame> {
        if self.stopped {
            return Err(Error::Refused("This stream was stopped.".into()));
        }
        loop {
            // The watcher's acknowledgement held back (`ack`): sent once its
            // time has come. Given up while waiting, it stays held for the
            // next call. Only from then may the browser send the next
            // frame, so only from then can the page be quiet (`acked_at`).
            if let Some((number, due)) = self.held {
                tokio::time::sleep_until(due).await;
                self.held = None;
                self.acknowledge(number);
            }
            if self.looking.is_some() {
                match self.go_on_looking().await? {
                    Some(frame) => return Ok(frame),
                    None => continue,
                }
            }
            // When to look: `SETTLE` after the last acknowledgement while the
            // page moved or a look is asked for; else, at rest (the quick
            // looks over), `LOOK_EVERY` after the last look (`true`: slow).
            let look_at = match (&self.waiting, self.acked_at) {
                (Waiting::Nothing, Some(acked)) if self.moved || self.recheck => {
                    Some((acked + SETTLE, false))
                }
                (Waiting::Nothing, _) if !self.moved => self.still_at.map(|at| (at + LOOK_EVERY, true)),
                _ => None,
            };
            let event = match look_at {
                Some((at, slow)) => match tokio::time::timeout_at(at, self.events.recv()).await {
                    Ok(event) => event,
                    Err(_) => {
                        self.begin_look(slow)?;
                        continue;
                    }
                },
                None => self.events.recv().await,
            };
            let Some(event) = event else {
                return Err(if self.tab.shared.connection.is_closed() {
                    Error::Stopped
                } else {
                    Error::TabGone
                });
            };
            match event.method.as_str() {
                "Page.screencastFrame" => {
                    let number = event.params["sessionId"].as_i64().unwrap_or_default();
                    let data = event.params["data"].as_str().unwrap_or_default().to_string();
                    let fingerprint = fingerprint(&data);
                    let repeated = self.last == Some(fingerprint);
                    self.last = Some(fingerprint);
                    // The same picture again is no change. And every
                    // screenshot (the still) makes the browser send one more
                    // frame, taken while the page was drawn at the still's
                    // size for a moment: that one is no change either. Both
                    // are acknowledged here and never handed out.
                    let arrival = self.tab.with_page(|page| page.arrival(number)).flatten();
                    // A picture the stream has already dropped as no change
                    // since it last handed one out is the page as it was,
                    // whenever it comes: an echo the browser was late to
                    // send (a whole-page picture's redraw came 1.8 s late on
                    // GitHub's Linux computer) is still the same picture.
                    let known = self.echoes.contains(&fingerprint);
                    let pictured = arrival.is_some_and(|arrival| arrival.pictured);
                    if repeated || known || self.is_echo(arrival, &event.params["metadata"]) {
                        self.dropped += 1;
                        self.tab.shared.connection.send(
                            Some(&self.tab.session),
                            "Page.screencastFrameAck",
                            json!({ "sessionId": number }),
                        );
                        // While it was on the way, a change may have gone
                        // undrawn (see the module's notes): look once more,
                        // unless the looks in a row that found nothing are
                        // at their bound. Even then, when the frame waited
                        // to be read (the watcher was away): all that while
                        // the browser drew nothing new. And after a slow
                        // look, when it is no echo seen before (see the
                        // module's notes): once, the next look is quick.
                        // And in a picture's time, when it shows what was
                        // not seen before: a picture's echo or a change, the
                        // stream cannot tell which, so the look says (a
                        // change comes as its still, a little late, never
                        // lost; an echo makes the same still again, and
                        // nothing is handed out).
                        let waited = arrival.is_some_and(|arrival| arrival.at.elapsed() >= ECHO);
                        let unseen = self.remember_echo(fingerprint);
                        let fresh = self.slow_look && unseen;
                        if !self.moved
                            && (waited
                                || fresh
                                || (pictured && unseen)
                                || self.fruitless < FRUITLESS_LOOKS_MOST)
                        {
                            self.recheck = true;
                            self.acked_at = Some(Instant::now());
                        }
                        continue;
                    }
                    let bytes = base64::engine::general_purpose::STANDARD.decode(&data).unwrap_or_default();
                    let size = jpeg_size(&bytes).unwrap_or(moving(self.full));
                    self.waiting = Waiting::Screencast(number);
                    self.handed_at = Some(Instant::now());
                    self.moved = true;
                    self.recheck = false;
                    self.fruitless = 0;
                    self.echoes.clear();
                    return Ok(Frame { jpeg_base64: data, size, sharp: false });
                }
                "Inspector.targetCrashed" | "Inspector.detached" => return Err(Error::TabGone),
                _ => {}
            }
        }
    }

    /// Whether a screencast frame is a still's echo. Taking the still makes
    /// the browser draw the page once at the still's width and once more at
    /// its own, and either drawing may come as a screencast frame (the
    /// trial saw both, one, or the other, within about 30 ms). So a frame
    /// drawn at another size than the page's is an echo (a still's, or a
    /// whole-page picture's, which lays the page out taller), whenever it
    /// comes, and so is any frame that comes within [`ECHO`] of a still. A
    /// change the page makes in that very moment is caught by the second
    /// look (`recheck`).
    fn is_echo(&mut self, arrival: Option<Arrival>, metadata: &serde_json::Value) -> bool {
        // (The browser says the size in the page's own pixels: zoomed, the
        // view's size over the zoom.)
        let (width, height) = self.tab.view().page_size();
        let other = |name: &str, own: u32| {
            metadata[name].as_f64().is_some_and(|drawn| (drawn - f64::from(own)).abs() >= 1.0)
        };
        let foreign = other("deviceWidth", width) || other("deviceHeight", height);
        // Judged by when the frame came (`arrival`, noted by the reading
        // thread), not when it is read: the watcher may ask for it much
        // later (seen: a picture's echo read 600 ms after it came was
        // handed out as a change).
        let arrived = arrival.map(|arrival| arrival.at).unwrap_or_else(std::time::Instant::now);
        let just_after =
            self.still_at.is_some_and(|at| arrived.saturating_duration_since(at.into_std()) < ECHO);
        // A picture somebody else took of the tab ([`Tab::screenshot`]) has
        // its echo too: a frame that came while it was taken or within
        // [`ECHO`] after, or (a whole-page picture) within
        // [`PICTURE_ECHO_MOST`] after the page had its own size back. Such a
        // frame showing something not seen before is looked at once more
        // (see `next`).
        let pictured = match arrival {
            Some(arrival) => arrival.pictured,
            None => self.tab.with_page(|page| page.captured_within(ECHO)).unwrap_or(false),
        };
        foreign || just_after || pictured
    }

    /// Begin the sharp still: a screenshot of what the page shows, at the
    /// full size (finished by [`Stream::go_on_looking`]).
    /// `slow`: a look at the slow pace of a page at rest ([`LOOK_EVERY`]).
    fn begin_look(&mut self, slow: bool) -> Result<()> {
        let asked = self.tab.ask("Page.getLayoutMetrics", json!({}))?;
        self.looks += 1;
        self.slow_look = slow;
        if slow {
            // The quick looks are over, also when none was taken (a still
            // with no echo asks for none): this look's echo asks for no
            // more, so that a resting page costs one look per `LOOK_EVERY`.
            self.fruitless = self.fruitless.max(FRUITLESS_LOOKS_MOST);
        }
        self.came_while_looking = false;
        self.fresh_while_looking = false;
        // What the browser draws from here on may be the still's echo,
        // also when the caller stops waiting before the still is there.
        self.still_at = Some(Instant::now());
        self.looking = Some(Look {
            second_look: !self.moved,
            stage: Stage::Metrics(asked),
            waiting_since: Instant::now(),
            nudge_at: None,
            nudges: 0,
        });
        Ok(())
    }

    /// Wait for the still begun, from where it is. `None` when it was the
    /// second look and showed nothing new. Dropped half way, the still
    /// stays where it is for the next call.
    async fn go_on_looking(&mut self) -> Result<Option<Frame>> {
        loop {
            // When the answer came: now, or (it came while nobody waited,
            // the last call was given up) at the earliest when that call
            // began to wait. Not when it is read: a still read late would
            // make a change that came meanwhile look like its echo.
            let (answer, came): (Option<Result<serde_json::Value>>, Instant) = loop {
                let Some(look) = self.looking.as_mut() else { return Ok(None) };
                let asked = match &mut look.stage {
                    Stage::Metrics(asked) | Stage::Capture(asked) => asked,
                };
                match asked.try_recv() {
                    Ok(answer) => break (Some(answer), look.waiting_since),
                    Err(oneshot::error::TryRecvError::Closed) => break (None, Instant::now()),
                    Err(oneshot::error::TryRecvError::Empty) => {}
                }
                look.waiting_since = Instant::now();
                let nudge_at = look.nudge_at;
                // Frames that come meanwhile are read and acknowledged at
                // once: one left waiting would hold the browser back, and
                // what the page draws after the still's picture would never
                // be sent (seen: a change 700 ms after another, lost).
                let woke = tokio::select! {
                    answer = &mut *asked => Woke::Answer(answer.ok()),
                    event = self.events.recv() => Woke::Event(event),
                    _ = tokio::time::sleep_until(nudge_at.unwrap_or_else(Instant::now)), if nudge_at.is_some() => {
                        Woke::Nudge
                    }
                };
                match woke {
                    Woke::Event(event) => self.while_looking(event)?,
                    Woke::Answer(answer) => break (answer, Instant::now()),
                    Woke::Nudge => self.nudge(),
                }
            };
            // Answered: never waited for again.
            let Some(look) = self.looking.take() else { return Ok(None) };
            if look.nudges > 0 {
                self.tab.shared.connection.send(Some(&self.tab.session), "Overlay.hideHighlight", json!({}));
            }
            let answer = answer.unwrap_or(Err(Error::Stopped)).map_err(|err| self.tab.gone_or(err))?;
            match look.stage {
                Stage::Metrics(_) => {
                    let viewport = &answer["cssVisualViewport"];
                    let page_width =
                        viewport["clientWidth"].as_f64().unwrap_or(self.full.width as f64).max(1.0);
                    // Zoomed, the browser draws each of the page's pixels
                    // `zoom` times as large already.
                    let zoom = self.tab.view().scale();
                    let asked = self.tab.ask(
                        "Page.captureScreenshot",
                        json!({
                            "format": "jpeg",
                            "quality": STILL_QUALITY,
                            "clip": {
                                "x": viewport["pageX"].as_f64().unwrap_or(0.0),
                                "y": viewport["pageY"].as_f64().unwrap_or(0.0),
                                "width": page_width,
                                "height": viewport["clientHeight"].as_f64().unwrap_or(self.full.height as f64),
                                "scale": self.full.width as f64 / (page_width * zoom),
                            },
                        }),
                    )?;
                    self.still_at = Some(Instant::now());
                    self.looking = Some(Look {
                        second_look: look.second_look,
                        stage: Stage::Capture(asked),
                        waiting_since: Instant::now(),
                        nudge_at: Some(Instant::now() + NUDGE_AFTER),
                        nudges: 0,
                    });
                }
                Stage::Capture(_) => {
                    let came_meanwhile = std::mem::take(&mut self.came_while_looking);
                    let fresh_meanwhile = std::mem::take(&mut self.fresh_while_looking) && self.slow_look;
                    let frame = self.looked(look.second_look, &answer, came);
                    // A frame came while the still was taken: the page may
                    // have drawn more after the still's picture, so look
                    // once more (under the bound; after a slow look, also
                    // when the frame is no echo seen before).
                    if came_meanwhile && (fresh_meanwhile || self.fruitless < FRUITLESS_LOOKS_MOST) {
                        self.recheck = true;
                        if frame.is_none() {
                            self.acked_at = Some(Instant::now());
                        }
                    }
                    return Ok(frame);
                }
            }
        }
    }

    /// An event that came while a still was being taken. A screencast
    /// frame is acknowledged at once and not handed out (the still shows
    /// the page), and one more look follows the still.
    fn while_looking(&mut self, event: Option<Event>) -> Result<()> {
        let Some(event) = event else {
            return Err(if self.tab.shared.connection.is_closed() { Error::Stopped } else { Error::TabGone });
        };
        match event.method.as_str() {
            "Page.screencastFrame" => {
                let number = event.params["sessionId"].as_i64().unwrap_or_default();
                let fingerprint = fingerprint(event.params["data"].as_str().unwrap_or_default());
                self.last = Some(fingerprint);
                if self.remember_echo(fingerprint) {
                    self.fresh_while_looking = true;
                }
                self.tab.with_page(|page| page.arrival(number));
                self.dropped += 1;
                self.tab.shared.connection.send(
                    Some(&self.tab.session),
                    "Page.screencastFrameAck",
                    json!({ "sessionId": number }),
                );
                self.came_while_looking = true;
                Ok(())
            }
            "Inspector.targetCrashed" | "Inspector.detached" => Err(Error::TabGone),
            _ => Ok(()),
        }
    }

    /// The still has come (at `came`).
    fn looked(&mut self, second_look: bool, answer: &serde_json::Value, came: Instant) -> Option<Frame> {
        let data = answer["data"].as_str().unwrap_or_default().to_string();
        let fingerprint = fingerprint(&data);
        self.moved = false;
        self.recheck = false;
        self.still_at = Some(came);
        if second_look && self.last_still == Some(fingerprint) {
            // Nothing new: its echo asks for one more look only while the
            // looks in a row that found nothing are below their bound (past
            // it, the slow looks go on: see the module's notes).
            self.fruitless = self.fruitless.saturating_add(1);
            self.acked_at = None;
            return None;
        }
        // A still that shows something new (also a second look that found
        // a change) may again have hidden one behind its echo.
        self.fruitless = 0;
        self.echoes.clear();
        self.last_still = Some(fingerprint);
        let bytes = base64::engine::general_purpose::STANDARD.decode(&data).unwrap_or_default();
        let size = jpeg_size(&bytes).unwrap_or(self.full);
        self.waiting = Waiting::Still;
        Some(Frame { jpeg_base64: data, size, sharp: true })
    }

    /// The watcher has the last picture: the next may come.
    ///
    /// A frame of a changing page acknowledged sooner than [`MOVING_EVERY`]
    /// after it was handed out is acknowledged to the browser only then (by
    /// the next call of [`Stream::next`]): the browser makes no frame
    /// meanwhile. A slower watcher's acknowledgement goes to the browser at
    /// once. A still has nothing to tell the browser and is never held.
    pub fn ack(&mut self) {
        match std::mem::replace(&mut self.waiting, Waiting::Nothing) {
            Waiting::Screencast(number) => {
                let due = self.handed_at.map(|handed| handed + self.every);
                match due {
                    Some(due) if due > Instant::now() => {
                        // Not quiet while held: the browser may send nothing.
                        self.held = Some((number, due));
                        self.acked_at = None;
                    }
                    _ => self.acknowledge(number),
                }
            }
            // A second look armed meanwhile keeps its time.
            Waiting::Still => self.acked_at = if self.recheck { Some(Instant::now()) } else { None },
            Waiting::Nothing => {}
        }
    }

    /// Make the browser draw once while a still's picture is not there.
    /// Some browsers hand out a picture of a page at rest only when they
    /// next draw it, which a page at rest may not do for more than a second
    /// (seen with Microsoft Edge 158 drawing with a computer's graphics
    /// card: 0.06 to 1.6 s; the same browser drawing in software answered
    /// in 20 to 40 ms). A highlight of no colour over one pixel is such a
    /// drawing: nothing of the page and no pixel of the picture changes.
    /// Again every [`NUDGE_AFTER`] until the picture is there (a nudge sent
    /// before the browser waits for its drawing does nothing), moved by a
    /// pixel each time so that each is a new drawing (seen: a highlight put
    /// and taken away at once did nothing); taken away once the picture is
    /// there. Not answered: a browser that refuses it is only never nudged.
    fn nudge(&mut self) {
        let Some(look) = self.looking.as_mut() else { return };
        let x = look.nudges % 2;
        look.nudges += 1;
        look.nudge_at = Some(Instant::now() + NUDGE_AFTER);
        let connection = &self.tab.shared.connection;
        let session = Some(self.tab.session.as_str());
        // Only for a browser that needs it: the highlight needs the page's
        // document part and the overlay on (the commands go in this order).
        if !std::mem::replace(&mut self.overlay_on, true) {
            for method in ["DOM.enable", "Overlay.enable"] {
                connection.send(session, method, json!({}));
            }
        }
        connection.send(
            session,
            "Overlay.highlightRect",
            json!({ "x": x, "y": 0, "width": 1, "height": 1, "color": { "r": 0, "g": 0, "b": 0, "a": 0 } }),
        );
    }

    /// Note a picture dropped as no change; `true` when it was not among
    /// those dropped since a picture was last handed out.
    fn remember_echo(&mut self, fingerprint: u64) -> bool {
        if self.echoes.contains(&fingerprint) {
            return false;
        }
        if self.echoes.len() >= ECHOES_KEPT {
            self.echoes.remove(0);
        }
        self.echoes.push(fingerprint);
        true
    }

    /// Tell the browser the frame `number` is taken: it may send the next,
    /// and the page counts as quiet from now if none comes.
    fn acknowledge(&mut self, number: i64) {
        self.tab.shared.connection.send(
            Some(&self.tab.session),
            "Page.screencastFrameAck",
            json!({ "sessionId": number }),
        );
        self.acked_at = Some(Instant::now());
    }

    /// Stop the pictures; nothing more is made.
    pub async fn stop(mut self) -> Result<()> {
        self.stopped = true;
        self.events.close();
        self.tab.call("Page.stopScreencast", json!({})).await.map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(width: u32, height: u32) -> Size {
        Size { width, height }
    }

    #[test]
    fn a_picture_fits_the_watcher_and_keeps_the_pages_shape() {
        assert_eq!(fit(size(1280, 800), size(640, 640)), size(640, 400));
        assert_eq!(fit(size(1280, 800), size(1000, 400)), size(640, 400));
        // Never larger than the page itself.
        assert_eq!(fit(size(1280, 800), size(4000, 4000)), size(1280, 800));
        assert_eq!(fit(size(390, 844), size(1920, 1080)), size(390, 844));
        assert_eq!(fit(size(390, 844), size(1920, 422)), size(195, 422));
        // Nothing comes out as nothing.
        assert_eq!(fit(size(1280, 800), size(0, 0)), size(1, 1));
        assert_eq!(fit(size(10_000, 1), size(100, 100)), size(100, 1));
    }

    #[test]
    fn frames_while_moving_are_half_the_size() {
        assert_eq!(half(size(640, 400)), size(320, 200));
        assert_eq!(half(size(1, 1)), size(1, 1));
        assert_eq!(half(size(641, 3)), size(320, 1));
    }

    #[test]
    fn frames_while_moving_are_three_quarters_at_most_640_wide_and_never_the_stills_width() {
        let page = size(1280, 800);
        // (asked, the still, the moving frames)
        for (asked, still, small) in [
            (size(640, 640), size(640, 400), size(480, 300)),
            (size(641, 10_000), size(641, 400), size(480, 299)),
            (size(853, 10_000), size(853, 533), size(639, 399)),
            (size(854, 10_000), size(854, 533), size(640, 399)),
            (size(1280, 800), size(1280, 800), size(640, 400)),
            (size(4000, 4000), size(1280, 800), size(640, 400)),
            // A still 1 pixel wide: the one width with none narrower.
            (size(1, 1), size(1, 1), size(2, 2)),
            (size(1, 640), size(1, 1), size(2, 2)),
            (size(2, 2), size(2, 1), size(1, 1)),
            (size(3, 3), size(3, 1), size(2, 1)),
        ] {
            assert_eq!(fit(page, asked), still, "asked {asked:?}");
            assert_eq!(moving(still), small, "asked {asked:?}");
        }
        // Half is wider than 640: half.
        assert_eq!(moving(size(1920, 1080)), size(960, 540));
        // Every asked width, on pages of three shapes: never the still's
        // width, never less than half, three quarters up to 640 wide.
        for page in [size(1280, 800), size(390, 844), size(1920, 1080)] {
            for width in 1..=2000 {
                let still = fit(page, size(width, 10_000));
                let small = moving(still);
                assert_ne!(small.width, still.width, "page {page:?}, asked {width}");
                assert!(small.height >= 1);
                if still.width > 1 {
                    assert!(small.width < still.width, "page {page:?}, asked {width}");
                    assert!(small.width >= half(still).width, "page {page:?}, asked {width}");
                    let three_quarters = still.width * 3 / 4;
                    if half(still).width <= MOVING_WIDEST {
                        assert_eq!(small.width, three_quarters.min(MOVING_WIDEST).max(half(still).width));
                        assert!(small.width <= MOVING_WIDEST);
                    } else {
                        assert_eq!(small.width, half(still).width);
                    }
                }
            }
        }
    }

    #[test]
    fn a_jpegs_size_is_read_from_its_frame_header() {
        // SOI, an APP0 segment, then SOF0 with height 400 and width 640.
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x4A, 0x46];
        jpeg.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08, 0x01, 0x90, 0x02, 0x80, 0x03]);
        assert_eq!(jpeg_size(&jpeg), Some(size(640, 400)));
        // A Huffman table (C4) is skipped, not taken for a frame header.
        let mut with_table = vec![0xFF, 0xD8, 0xFF, 0xC4, 0x00, 0x03, 0x00];
        with_table.extend_from_slice(&[0xFF, 0xC2, 0x00, 0x11, 0x08, 0x00, 0x10, 0x00, 0x20, 0x03]);
        assert_eq!(jpeg_size(&with_table), Some(size(32, 16)));
        assert_eq!(jpeg_size(b"\x89PNG"), None);
        assert_eq!(jpeg_size(&[0xFF, 0xD8]), None);
    }
}
