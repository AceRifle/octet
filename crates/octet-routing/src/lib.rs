//! What a thread runs on.
//!
//! Pure decisions, no processes and no storage: which model and account come
//! next when one runs out ([`route`]), what a model name typed by a person
//! means ([`resolve`]), which agents exist ([`agents`]), and which skills,
//! commands, working rules and project notes an AI is given ([`skills`]), and
//! which tool servers of the user's own it is offered ([`mcp`]). The
//! engine owns the state and asks this crate what to do with it. The one
//! part that writes: the person's own agent, skill and command files,
//! changed through [`library`].

pub mod agents;
mod frontmatter;
pub mod library;
pub mod mcp;
pub mod resolve;
pub mod route;
pub mod skills;
