//! Drawing the screen.

use octet_core::event::question_title;
use octet_core::model::ThreadStatus;
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use ratatui::Frame;

use super::app::{App, Focus, COMMANDS};
use super::menu::{Mark, Menu};
use super::text::{clean, fit, width};
use crate::common::usage_summary;

const DIM: Style = Style::new().fg(Color::DarkGray);
const BOLD: Style = Style::new().add_modifier(Modifier::BOLD);
const ACCENT: Style = Style::new().fg(Color::Cyan);
const WARN: Style = Style::new().fg(Color::Yellow);
const BAD: Style = Style::new().fg(Color::Red);
const GOOD: Style = Style::new().fg(Color::Green);

const SIDEBAR_WIDTH: u16 = 30;
const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
/// The typing box grows up to this many lines.
const INPUT_LINES: usize = 8;

pub fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    if area.width < 36 || area.height < 10 {
        frame.render_widget(Paragraph::new("Make this window a little bigger."), area);
        return;
    }
    let [body, status] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(area);
    app.sidebar_visible = app.show_sidebar && area.width >= 76;
    let main = if app.sidebar_visible {
        let [side, main] =
            Layout::horizontal([Constraint::Length(SIDEBAR_WIDTH), Constraint::Min(1)]).areas(body);
        draw_sidebar(frame, app, side);
        main
    } else {
        body
    };
    let cursor = draw_main(frame, app, main);
    draw_status(frame, app, status);

    if app.help {
        draw_help(frame, app, area);
    } else if let Some(menu) = &app.menu {
        draw_menu(frame, menu, area);
    } else if app.focus == Focus::Input {
        frame.set_cursor_position(cursor);
    }
}

fn spinner(app: &App) -> &'static str {
    SPINNER[(app.tick as usize) % SPINNER.len()]
}

// ───────────────────────── thread list ─────────────────────────

fn draw_sidebar(frame: &mut Frame, app: &App, area: Rect) {
    let block = Block::new().borders(Borders::RIGHT).border_style(DIM);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let room = inner.width as usize;
    let height = inner.height as usize;

    let mut lines = vec![Line::from(Span::styled(" Threads", DIM.add_modifier(Modifier::BOLD)))];
    let rows = height.saturating_sub(1);
    // Keep the highlighted entry on screen in a long list.
    let first = (app.sidebar_index + 1).saturating_sub(rows);
    for index in first..(app.threads.len() + 1).min(first + rows) {
        let highlighted = app.focus == Focus::Sidebar && index == app.sidebar_index;
        let (glyph, glyph_style, title, open) = match index.checked_sub(1).map(|i| &app.threads[i]) {
            None => ("+", ACCENT, "New thread".to_string(), app.current.is_none()),
            Some(thread) => {
                let (glyph, style) = match thread.meta.status {
                    ThreadStatus::Running => (spinner(app), ACCENT),
                    ThreadStatus::WaitingApproval => ("?", WARN),
                    ThreadStatus::Error => ("!", BAD),
                    ThreadStatus::Idle if thread.meta.unread || app.unread.contains(&thread.meta.id) => {
                        (crate::automation::UNREAD, GOOD)
                    }
                    ThreadStatus::Idle => (" ", DIM),
                };
                let open = app.current.as_deref() == Some(thread.meta.id.as_str());
                // A sub-agent sits under the thread that started it.
                let title = match (&thread.meta.parent, thread.meta.pinned) {
                    (Some(_), _) => format!("↳ {}", clean(&thread.meta.title)),
                    (None, true) => format!("{} {}", crate::library::PIN, clean(&thread.meta.title)),
                    (None, false) => clean(&thread.meta.title),
                };
                (glyph, style, title, open)
            }
        };
        let title_style = match (highlighted, open) {
            (true, _) => Style::new().add_modifier(Modifier::REVERSED),
            (false, true) => BOLD,
            (false, false) => Style::new(),
        };
        let marker = if open { "▌" } else { " " };
        let title = fit(&title, room.saturating_sub(4));
        let pad = " ".repeat(room.saturating_sub(3 + width(&title)));
        lines.push(Line::from(vec![
            Span::styled(marker, ACCENT),
            Span::styled(glyph, glyph_style),
            Span::raw(" "),
            Span::styled(format!("{title}{pad}"), title_style),
        ]));
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

// ───────────────────────── the open thread ─────────────────────────

/// Draws the conversation and the typing box; returns where the cursor goes.
fn draw_main(frame: &mut Frame, app: &mut App, area: Rect) -> Position {
    let room = area.width as usize;
    let text_room = room.saturating_sub(3).max(4);

    // The typing box, showing the lines around the cursor when it is full.
    let layout = app.input.layout(text_room);
    let input_height = layout.lines.len().clamp(1, INPUT_LINES);
    let cursor_line = layout.cursor.1 as usize;
    let input_first = (cursor_line + 1).saturating_sub(input_height);

    // Everything between the conversation and the typing box.
    let mut panel: Vec<Line> = Vec::new();
    if let Some(thread) = app.thread().filter(|thread| !thread.queue.is_empty()) {
        let steer = if thread.meta.status.is_busy() { " · Ctrl+S sends the first one now" } else { "" };
        let heading = if thread.queue_held {
            // Stopped, failed or restarted: nothing goes until the user says.
            format!("  Queued ({}), not sent yet · held — /resume to go on", thread.queue.len())
        } else {
            format!("  Queued ({}), not sent yet · sent when this step is done{steer}", thread.queue.len())
        };
        panel.push(Line::from(Span::styled(fit(&heading, room), WARN)));
        for (index, queued) in thread.queue.iter().take(4).enumerate() {
            let text = clean(&queued.text).replace('\n', " ");
            panel.push(Line::from(Span::styled(fit(&format!("   {}. {text}", index + 1), room), DIM)));
        }
        if thread.queue.len() > 4 {
            panel.push(Line::from(Span::styled(format!("   … and {} more", thread.queue.len() - 4), DIM)));
        }
    }
    if !app.attached.is_empty() {
        // What goes with the next message.
        let names: Vec<String> =
            app.attached.iter().map(|file| format!("📎 {}", clean(&file.name))).collect();
        let line = format!("  {}   · /attach clear removes them", names.join("  "));
        panel.push(Line::from(Span::styled(fit(&line, room), ACCENT)));
    }
    let asking = app.current.as_ref().and_then(|id| app.views.get(id)).and_then(|view| view.asking.first());
    if let Some(asking) = asking {
        let ask = format!(
            "  ? Needs your answer: {}",
            clean(&question_title(&asking.questions)).replace('\n', " ")
        );
        panel.push(Line::from(Span::styled(fit(&ask, room), WARN.add_modifier(Modifier::BOLD))));
        if let Some(question) = asking.current() {
            let part = if asking.questions.len() > 1 {
                format!("question {} of {}: ", asking.answers.len() + 1, asking.questions.len())
            } else {
                String::new()
            };
            let how = match (question.options.is_empty(), question.multiple) {
                (true, _) => "type your answer",
                (false, false) => "type a choice's number or your own answer",
                (false, true) => "type the choices' numbers (commas between them) or your own answer",
            };
            panel.push(Line::from(Span::styled(
                fit(&format!("    {part}{how} · Enter answers · Esc closes it"), room),
                WARN,
            )));
        }
    }
    let pending = app.current.as_ref().and_then(|id| app.views.get(id)).and_then(|view| view.pending.first());
    if let Some(pending) = pending {
        let ask = format!("  ? Needs your OK: {}", pending.summary.replace('\n', " "));
        panel.push(Line::from(Span::styled(fit(&ask, room), WARN.add_modifier(Modifier::BOLD))));
        panel.push(Line::from(Span::styled(
            fit("    Alt+Y allow · Alt+A allow for this session · Alt+N decline", room),
            WARN,
        )));
    }
    for command in app.command_hints().into_iter().take(6) {
        let name = format!("  /{} {}", command.name, command.args);
        let name = fit(&name, 33);
        let pad = " ".repeat(34usize.saturating_sub(width(&name)).max(1));
        panel.push(Line::from(vec![
            Span::styled(name, ACCENT),
            Span::styled(fit(&format!("{pad}{}", command.about), room.saturating_sub(34)), DIM),
        ]));
    }
    // The conversation always keeps a few lines.
    let spare = (area.height as usize).saturating_sub(2 + input_height + 4);
    panel.truncate(spare);

    let [header_area, chat_area, panel_area, rule_area, input_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(panel.len() as u16),
        Constraint::Length(1),
        Constraint::Length(input_height as u16),
    ])
    .areas(area);

    // The conversation.
    let height = chat_area.height as usize;
    app.page = height;
    let status = app.thread().map(|thread| thread.meta.status);
    let compacting = app.thread().is_some_and(|thread| thread.meta.compacting_since.is_some());
    let waiting = app.thread().and_then(|thread| thread.meta.waiting.clone());
    let tail = match (status, waiting) {
        (Some(ThreadStatus::Running), _) => vec![
            Line::default(),
            Line::from(vec![
                Span::styled(format!("  {} ", spinner(app)), ACCENT),
                Span::styled(
                    if compacting { "compacting…  Esc stops it" } else { "working…  Esc stops it" },
                    DIM,
                ),
            ]),
        ],
        // Octet carries on with this thread by itself later.
        (_, Some(waiting)) => vec![
            Line::default(),
            Line::from(vec![
                Span::styled("  ⏸ ", WARN),
                Span::styled(
                    fit(
                        &format!("{} · /continue · /cancel-wait", crate::info::waiting_words(&waiting)),
                        room,
                    ),
                    WARN,
                ),
            ]),
        ],
        _ => Vec::new(),
    };
    let mut below = 0;
    let accounts = &app.accounts;
    let account_name = |id: &str| match accounts.iter().find(|account| account.id == id) {
        Some(account) => account.label.clone(),
        None => "(removed)".to_string(),
    };
    let view = app.current.as_ref().and_then(|id| app.views.get_mut(id)).filter(|view| !view.is_empty());
    let lines = match view {
        Some(view) => {
            let window = view.window(room, height, app.scroll, tail, &account_name);
            app.scroll = window.scroll;
            below = window.below;
            window.lines
        }
        None => {
            app.scroll = 0;
            let mut lines = welcome(app, room);
            lines.extend(tail);
            lines
        }
    };
    frame.render_widget(Paragraph::new(lines), chat_area);

    // The line above the conversation: which thread, where.
    let folder = match app.thread() {
        Some(thread) if thread.meta.no_project => Some(crate::common::project_word(&thread.meta)),
        _ => app.project_dir().file_name().map(|name| name.to_string_lossy().into_owned()),
    };
    let folder = folder.unwrap_or_else(|| app.project_dir().display().to_string());
    let title = app.thread().map(|thread| clean(&thread.meta.title)).unwrap_or_else(|| "New thread".into());
    let right = if below > 0 { format!("↓ {below} more lines · PgDn ") } else { String::new() };
    let left_room = room.saturating_sub(width(&right) + 1);
    let title = fit(&format!(" {title}"), left_room.saturating_sub(width(&folder) + 5).max(8));
    let folder = fit(&format!("  ·  {folder}"), left_room.saturating_sub(width(&title)));
    let pad = " ".repeat(room.saturating_sub(width(&title) + width(&folder) + width(&right)));
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(title, BOLD),
            Span::styled(folder, DIM),
            Span::raw(pad),
            Span::styled(right, WARN),
        ])),
        header_area,
    );

    frame.render_widget(Paragraph::new(panel), panel_area);

    // The line above the typing box: a message for the user, or the keys.
    let rule = match &app.notice {
        Some(notice) => {
            let style = if notice.error { BAD } else { ACCENT };
            Line::from(Span::styled(
                fit(&format!(" {}", clean(&notice.text).replace('\n', " ")), room),
                style,
            ))
        }
        // Connect's copy of the machine is read: that is said all along.
        None if crate::reach::copy().is_some() => {
            let copy = crate::reach::copy().unwrap_or_default();
            Line::from(Span::styled(fit(&format!(" {copy}"), room), WARN))
        }
        None => {
            let keys = match (app.focus, status.is_some_and(ThreadStatus::is_busy)) {
                (Focus::Sidebar, _) => "↑↓ choose · Enter open · Tab back to typing",
                (Focus::Input, true) => "Enter queue · Ctrl+S steer · Esc stop · F1 help",
                (Focus::Input, false) => "Enter send · Shift+Enter new line · / commands · @ files · F1 help",
            };
            let keys = fit(keys, room.saturating_sub(6));
            let rest = "─".repeat(room.saturating_sub(width(&keys) + 5));
            Line::from(Span::styled(format!("── {keys} {rest}"), DIM))
        }
    };
    frame.render_widget(Paragraph::new(rule), rule_area);

    // The typing box.
    let typing: Vec<Line> = layout
        .lines
        .iter()
        .enumerate()
        .skip(input_first)
        .take(input_height)
        .map(|(index, line)| {
            let marker = if index == 0 { "› " } else { "  " };
            Line::from(vec![
                Span::styled(marker, ACCENT.add_modifier(Modifier::BOLD)),
                Span::raw(line.clone()),
            ])
        })
        .collect();
    frame.render_widget(Paragraph::new(typing), input_area);

    Position::new(
        input_area.x + 2 + layout.cursor.0.min(area.width.saturating_sub(3)),
        input_area.y + (cursor_line - input_first) as u16,
    )
}

/// Shown while a thread has no conversation yet.
fn welcome(app: &App, room: usize) -> Vec<Line<'static>> {
    let mut lines = vec![
        Line::default(),
        Line::from(vec![
            Span::styled("  Octet", ACCENT.add_modifier(Modifier::BOLD)),
            Span::styled(format!("  {}", octet_core::version()), DIM),
        ]),
        Line::default(),
    ];
    let mut say = |text: &str, style: Style| lines.push(Line::from(Span::styled(fit(text, room), style)));
    if app.accounts.is_empty() {
        say("  Connect an account to get started. Type one of these and press Enter:", Style::new());
        say("", DIM);
        say("      /account add claude", ACCENT);
        say("      /account add codex", ACCENT);
        say("", DIM);
        say("  Your browser opens on the provider's own sign-in page.", DIM);
    } else {
        say("  Type what you want done and press Enter.", Style::new());
        say("", DIM);
        say("  F2  model, effort and options", DIM);
        say("  F3  account", DIM);
        say("  F4  how much the AI may do without asking", DIM);
        say("  F1  every key and command", DIM);
        say("", DIM);
        say("  /profile   lists of models that keep a long task going when usage runs out", DIM);
        say("  /settings  failover, notifications, keep-awake, sub-agents", DIM);
    }
    lines
}

// ───────────────────────── bottom line ─────────────────────────

fn draw_status(frame: &mut Frame, app: &App, area: Rect) {
    let room = area.width as usize;
    let mut parts: Vec<(String, Style)> = Vec::new();
    if app.accounts.is_empty() {
        parts.push(("no account connected".into(), WARN));
    } else {
        parts.push((app.model_label(), ACCENT));
        match app.account() {
            // A new thread on a profile gets its account when it starts.
            None if app.thread().is_none() && app.profile().is_some() => {}
            Some(account) => {
                let limited = account.exhausted_until.is_some_and(|until| until > chrono::Utc::now());
                let usage = if account.usage.is_empty() && !limited {
                    String::new()
                } else {
                    format!(" ({})", usage_summary(account))
                };
                parts.push((format!("{}{usage}", account.label), if limited { BAD } else { Style::new() }));
            }
            None => parts.push(("no account for this provider".into(), WARN)),
        }
        parts.push((app.permission().label().to_string(), Style::new()));
        // A thread with its own copy of the project: the branch it is on.
        if let Some(workspace) = app.thread().and_then(|thread| thread.meta.workspace.as_ref()) {
            parts.push((format!("branch {}", workspace.branch), Style::new()));
        }
        if let Some(percent) = app
            .thread()
            .and_then(|t| t.usage.as_ref())
            .and_then(|u| u.context_percent())
            .filter(|percent| *percent > 0)
        {
            let style = if percent >= 85 { WARN } else { Style::new() };
            parts.push((format!("memory {percent}% full"), style));
        }
    }
    let working = app.threads.iter().filter(|thread| thread.meta.status == ThreadStatus::Running).count();
    let waiting = |question: bool| {
        app.threads
            .iter()
            .filter(|thread| {
                thread.meta.status == ThreadStatus::WaitingApproval && thread.meta.asks_question == question
            })
            .count()
    };
    if working > 1 || (working == 1 && !app.busy()) {
        parts.push((format!("{working} working"), ACCENT));
    }
    for words in waiting_words(waiting(false), waiting(true)) {
        parts.push((words, WARN));
    }
    if let Some(version) = &app.update {
        parts.push((format!("Octet {version} is out: /update"), GOOD));
    }

    let mut spans = vec![Span::raw(" ")];
    let mut used = 1;
    for (index, (text, style)) in parts.into_iter().enumerate() {
        let separator = if index == 0 { "" } else { " │ " };
        let left = room.saturating_sub(used + width(separator));
        if left < 6 {
            break;
        }
        let text = fit(&text, left);
        used += width(separator) + width(&text);
        spans.push(Span::styled(separator, DIM));
        spans.push(Span::styled(text, style));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

// ───────────────────────── pop-ups ─────────────────────────

/// A box of the wanted size in the middle of the screen.
/// The status line's words for the threads waiting on the person: for an OK
/// (an approval), or for an answer (the AI's question with choices).
fn waiting_words(approvals: usize, questions: usize) -> Vec<String> {
    let mut words = Vec::new();
    if approvals > 0 {
        words.push(format!("{approvals} waiting for your OK"));
    }
    if questions > 0 {
        words.push(format!("{questions} waiting for your answer"));
    }
    words
}

fn centered(area: Rect, wanted_width: usize, wanted_height: usize) -> Rect {
    let width = (wanted_width as u16).min(area.width.saturating_sub(2)).max(10);
    let height = (wanted_height as u16).min(area.height.saturating_sub(2)).max(3);
    Rect::new(area.x + (area.width - width) / 2, area.y + (area.height - height) / 2, width, height)
}

fn draw_menu(frame: &mut Frame, menu: &Menu, area: Rect) {
    let label_width = menu.rows.iter().map(|row| width(&row.label)).max().unwrap_or(0);
    let detail_width = menu.rows.iter().map(|row| width(&row.detail)).max().unwrap_or(0);
    let wanted = (label_width + detail_width + 12).max(width(&menu.hint) + 4).max(width(&menu.title) + 6);
    let popup = centered(area, wanted.min(96), menu.rows.len() + 4);
    frame.render_widget(Clear, popup);
    let block = Block::bordered().border_style(ACCENT).title(format!(" {} ", menu.title));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let room = inner.width as usize;
    let rows = (inner.height as usize).saturating_sub(2);
    let first = (menu.selected + 1).saturating_sub(rows);
    let mut lines: Vec<Line> = Vec::new();
    for (index, row) in menu.rows.iter().enumerate().skip(first).take(rows) {
        if row.choice.is_none() {
            lines.push(Line::from(Span::styled(
                fit(&format!(" {}", row.label), room),
                DIM.add_modifier(Modifier::BOLD),
            )));
            continue;
        }
        let mark = match row.mark {
            Mark::None => "   ",
            Mark::Current => " ● ",
            Mark::On => "[x]",
            Mark::Off => "[ ]",
        };
        let label = fit(&row.label, room.saturating_sub(6));
        let label = format!(" {mark} {label}{}", " ".repeat(label_width.saturating_sub(width(&label))));
        let detail = fit(&format!("  {}", row.detail), room.saturating_sub(width(&label)));
        let pad = " ".repeat(room.saturating_sub(width(&label) + width(&detail)));
        if index == menu.selected {
            let style = Style::new().add_modifier(Modifier::REVERSED);
            lines.push(Line::from(Span::styled(format!("{label}{detail}{pad}"), style)));
        } else {
            lines.push(Line::from(vec![Span::raw(label), Span::styled(detail, DIM)]));
        }
    }
    while lines.len() < rows + 1 {
        lines.push(Line::default());
    }
    lines.push(Line::from(Span::styled(fit(&format!(" {}", menu.hint), room), DIM)));
    frame.render_widget(Paragraph::new(lines), inner);
}

fn draw_help(frame: &mut Frame, app: &mut App, area: Rect) {
    const KEYS: &[(&str, &str)] = &[
        ("Enter", "send (queued while the AI is working)"),
        ("Shift+Enter, Ctrl+J", "new line"),
        ("Ctrl+S", "steer: push your message into the running work now"),
        ("Esc", "stop the running work"),
        ("Alt+Y / Alt+A / Alt+N", "allow / allow for this session / decline"),
        ("Enter / Esc, a question", "answer it (a choice's number, or your own words) / close it"),
        ("F2   F3   F4", "model · account · permissions"),
        ("Ctrl+N", "new thread"),
        ("Ctrl+↑ / Ctrl+↓", "previous / next thread"),
        ("Tab", "thread list (or complete a /command or @file)"),
        ("Ctrl+B", "show or hide the thread list"),
        ("PgUp / PgDn", "scroll the conversation"),
        ("↑ / ↓", "earlier messages you sent"),
        ("Ctrl+C", "clear what is typed; again to close the window"),
    ];
    let mut lines = vec![Line::from(Span::styled(" Keys", BOLD))];
    for (key, about) in KEYS {
        lines.push(Line::from(vec![Span::styled(format!("  {key:<24}"), ACCENT), Span::raw(*about)]));
    }
    lines.push(Line::default());
    lines.push(Line::from(Span::styled(" Commands", BOLD)));
    for command in COMMANDS {
        let name = format!("/{} {}", command.name, command.args);
        lines.push(Line::from(vec![Span::styled(format!("  {name:<34}"), ACCENT), Span::raw(command.about)]));
    }
    lines.push(Line::default());
    lines.push(Line::from(Span::styled(" Closing this window stops nothing: threads keep working.", DIM)));

    let popup = centered(area, 92, lines.len() + 2);
    frame.render_widget(Clear, popup);
    let hidden = lines.len().saturating_sub(popup.height.saturating_sub(2) as usize);
    app.help_scroll = app.help_scroll.min(hidden);
    let title = if hidden > 0 {
        " Octet help · ↑↓ scroll · any other key closes "
    } else {
        " Octet help · any key closes "
    };
    let block = Block::bordered().border_style(ACCENT).title(title);
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    let room = inner.width as usize;
    let lines: Vec<Line> = lines
        .into_iter()
        .skip(app.help_scroll)
        .take(inner.height as usize)
        .map(|line| {
            // Keep each line inside the box.
            let mut left = room;
            let spans: Vec<Span> = line
                .spans
                .into_iter()
                .map(|span| {
                    let text = fit(&span.content, left);
                    left = left.saturating_sub(width(&text));
                    Span::styled(text, span.style)
                })
                .collect();
            Line::from(spans)
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_waits_for_an_answer_and_an_approval_for_an_ok() {
        assert!(waiting_words(0, 0).is_empty());
        assert_eq!(waiting_words(1, 0), ["1 waiting for your OK"]);
        assert_eq!(waiting_words(0, 1), ["1 waiting for your answer"]);
        assert_eq!(waiting_words(2, 1), ["2 waiting for your OK", "1 waiting for your answer"]);
    }
}
