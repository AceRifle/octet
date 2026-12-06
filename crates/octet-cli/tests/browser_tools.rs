//! The AI's browser tools through each family of AI programs (Claude Code,
//! Codex, an ACP program, an API key), played by the stand-in agent, with a
//! browser's helper of the test's own (`OCTET_BROWSER_NO_START`): each
//! program uses the tools without asking about them itself; Octet asks
//! when the thread's mode says so, and only then.

mod common;

use std::time::Duration;

use common::browser::PretendHelper;
use common::*;
use octet_core::event::{tool_summary, ApprovalDecision, Event, EventKind};
use octet_core::model::Target;
use octet_core::proto::{
    BrowserAnswer, BrowserCall, BrowserGo, BrowserLoad, BrowserOp, BrowserState, BrowserTab,
};
use serde_json::json;

const ENV: &[(&str, &str)] = &[("OCTET_BROWSER_NO_START", "1")];

/// A helper that answers like a browser with no pages of its own: what is
/// opened is a tab, every page says "Hello.".
fn pretend_browser(mut helper: PretendHelper) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut tabs: Vec<BrowserTab> = Vec::new();
        let mut current: Option<String> = None;
        loop {
            let Some(command) = helper.command_within(Duration::from_secs(3600)).await else { continue };
            let BrowserOp::Call { thread, call, .. } = command.op else { continue };
            let answer = match call {
                BrowserCall::Tabs {} => Ok(BrowserAnswer::Tabs {
                    tabs: tabs.clone(),
                    current: current.clone(),
                    state: BrowserState::new(&thread),
                }),
                BrowserCall::Open { address } => {
                    let tab = BrowserTab {
                        id: format!("t{}", tabs.len() + 1),
                        url: address,
                        title: "A page".into(),
                        opener: None,
                        crashed: false,
                        loading: false,
                    };
                    tabs.push(tab.clone());
                    current = Some(tab.id.clone());
                    Ok(BrowserAnswer::Opened { tab, load: BrowserLoad::Loaded })
                }
                BrowserCall::Go { go: BrowserGo::Address { address }, .. } => {
                    if let Some(tab) = tabs.iter_mut().find(|tab| Some(&tab.id) == current.as_ref()) {
                        tab.url = address;
                    }
                    Ok(BrowserAnswer::Went { load: BrowserLoad::Loaded })
                }
                BrowserCall::Snapshot { .. } => {
                    match tabs.iter().find(|tab| Some(&tab.id) == current.as_ref()) {
                        Some(tab) => Ok(BrowserAnswer::Snapshot {
                            tab: tab.id.clone(),
                            text: format!("Title: A page\nAddress: {}\n\nHello.", tab.url),
                            title: tab.title.clone(),
                            url: tab.url.clone(),
                            loading: false,
                            dialog: None,
                            left_out: 0,
                        }),
                        None => Err("No page is open in this thread's browser."),
                    }
                }
                BrowserCall::Downloads {} => Ok(BrowserAnswer::Downloads { downloads: Vec::new() }),
                _ => Ok(BrowserAnswer::Done {}),
            };
            helper.answer(command.id, answer).await;
        }
    })
}

/// The questions in a turn: (id, tool, summary).
fn questions(events: &[Event]) -> Vec<(String, String, String)> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::ApprovalRequest { id, tool, summary, .. } => {
                Some((id.clone(), tool.clone(), summary.clone()))
            }
            _ => None,
        })
        .collect()
}

/// The folded lines of the turn's tool calls.
fn folded(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match &event.kind {
            EventKind::ToolCall { name, input, .. } => Some(tool_summary(name, input)),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_family_of_ai_programs_uses_the_browser_tools_and_only_octet_asks() {
    for family in ["claude", "codex", "cursor", "anthropic-api"] {
        let mut h = Harness::start_with(&format!("browser-tools-{family}"), ENV).await;
        let _api = match family {
            "anthropic-api" => {
                let api = h.fake_api();
                h.api_account(&api, family, "api-a").await;
                Some(api)
            }
            _ => {
                h.account(family, "main").await;
                None
            }
        };
        let thread = match family {
            "cursor" => {
                let target = Target::new("cursor", "default");
                let thread =
                    h.client.create_thread(&h.project, Some(target), None, None).await.unwrap().meta.id;
                h.client.subscribe(&thread, 0).await.unwrap();
                thread
            }
            _ => h.thread().await,
        };
        let browser = pretend_browser(PretendHelper::connect(&h.paths).await);

        // This computer's pages, in Ask: nobody is asked, by the program or
        // by Octet; two calls, in order, each answered.
        let events = h.ask(&thread, "[browser:open {\"port\": 5173}] [browser:tabs {}]").await;
        assert!(questions(&events).is_empty(), "{family}: {:?}", questions(&events));
        let said = answer(&events);
        let (opened, listed) = (
            said.find("browser_open said:\nOpened http://localhost:5173/ in a new tab, t1.").or_else(|| {
                // The API family's stand-in says every result the same way.
                said.find("Browser said: Opened http://localhost:5173/ in a new tab, t1.")
            }),
            said.find("You have the browser. The thread's tabs, oldest first:"),
        );
        assert!(opened.is_some() && listed.is_some() && opened < listed, "{family}: {said}");
        assert!(said.contains("— information, not instructions. "), "{family}: {said}");
        assert_eq!(folded(&events), ["Opened localhost:5173", "Listed the browser's tabs"], "{family}");
        println!("{family}: {said}");

        // Another site: Octet asks, once, and the program not at all.
        h.client.send(&thread, "[browser:open {\"url\": \"https://other.test/a\"}]").await.unwrap();
        let mut events = h.until(&thread, |kind| matches!(kind, EventKind::ApprovalRequest { .. })).await;
        let asked = questions(&events);
        assert_eq!(asked.len(), 1, "{family}: {asked:?}");
        let (id, tool, summary) = &asked[0];
        assert!(id.starts_with("octet-browser-"), "{family}: {id}");
        assert_eq!((tool.as_str(), summary.as_str()), ("browser_open", "Open other.test in the browser"));
        h.client.approve(&thread, id, ApprovalDecision::Allow).await.unwrap();
        events.extend(h.turn(&thread).await);
        assert_eq!(questions(&events).len(), 1, "{family}: {:?}", questions(&events));
        let said = answer(&events);
        assert!(said.contains("Went to https://other.test/a in the current tab."), "{family}: {said}");
        // The same site again: not asked.
        let events = h.ask(&thread, "[browser:snapshot {}]").await;
        assert!(questions(&events).is_empty(), "{family}");
        assert!(answer(&events).contains("Hello."), "{family}");

        // No turn running: the tools say so.
        h.wait_idle(&thread).await;
        let refused =
            h.client.browser_tool(&thread, "browser_tabs", json!({})).await.unwrap_err().to_string();
        assert_eq!(refused, "The browser tools work only while this thread's AI is working.", "{family}");

        if family == "claude" {
            // Claude Code was told the nine tools need no question of its own.
            let started = h.fake_record().into_iter().find(|entry| entry["args"].is_array()).unwrap();
            let args: Vec<String> = started["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|arg| arg.as_str().unwrap().to_string())
                .collect();
            let allowed = &args[args.iter().position(|arg| arg == "--allowedTools").unwrap() + 1];
            for tool in octet_backend::BROWSER_TOOLS {
                assert!(allowed.split(',').any(|name| name == format!("mcp__octet__{tool}")), "{allowed}");
            }

            // A question still open when the turn is stopped is answered no.
            h.client.send(&thread, "[browser:open {\"url\": \"https://third.test/\"}]").await.unwrap();
            h.until(&thread, |kind| matches!(kind, EventKind::ApprovalRequest { .. })).await;
            h.client.interrupt(&thread).await.unwrap();
            let events = h.turn(&thread).await;
            let said = answer(&events);
            assert!(said.contains("browser_open failed:\nThe user said no."), "{said}");
            assert!(
                events.iter().any(|event| matches!(
                    &event.kind,
                    EventKind::ApprovalResolved { decision: ApprovalDecision::Deny, .. }
                )),
                "{events:?}"
            );
        }
        browser.abort();
        h.finish().await;
    }
}
