//! What a page shows, as text the AI reads: [`Tab::snapshot`].
//!
//! It is made from the browser's accessibility tree (what a screen reader
//! is told), not from a script in the page, so a page cannot change what it
//! says about itself beyond what it shows.
//!
//! # The format
//!
//! First the page's title and address, a line when it is still loading, and
//! when it shows a dialog, that dialog first (and nothing else: the page
//! cannot be read while it waits for an answer). Then an outline: one thing
//! per line, `- ` and what it is, two spaces further in for what is inside
//! it. What can be acted on, and the parts of a page (its landmarks, forms,
//! lists, tables, frames), carry a reference such as `[e12]`, to be given to
//! [`Tab::act`] or as [`SnapshotOptions::within`]. A reference stays the same
//! for the same thing in every snapshot of one document; a new document
//! starts over with new numbers, and a number is never given twice.
//!
//! - `heading "Title": level 1`
//! - `text: Some words of the page` (runs of text are joined into a line)
//! - `link "Prices" [e3] -> /prices` (an address of the same site is
//!   written from its path on; another site's in full)
//! - `button "Send" [e4]: disabled`
//! - `textbox "Email" [e5]: type email, "a@example.test", placeholder "you@…", required`
//! - `password field "Password" [e6]` (its value, and how long it is, are
//!   never written)
//! - `checkbox "Agree" [e7]: checked`, `radio "Small" [e8]: not checked`
//! - `choice list "Size" [e9]: "M" chosen`, with its `option "S"` lines and
//!   `option "M": chosen` inside
//! - `tab "Two" [e10]: selected`, `menu item "Open" [e11]`
//! - `table "Prices" [e12]:` with `row: Item | Price` lines
//! - `image "A red bicycle"` (an image without a description is left out)
//! - `navigation "Main" [e13]:`, `main [e14]:`, `form "Sign in" [e15]:`
//! - `frame "Map" [e16] -> /map.html:` with its page's outline inside, or
//!   `a frame from other.test, not read` for a frame of another site
//!
//! States follow after a colon: `disabled`, `required`, `invalid`,
//! `expanded`, `collapsed`, `focused`, `selected`, `pressed`, `read only`.
//! What the page hides, and wrappers with nothing of their own, are left
//! out.
//!
//! A snapshot is cut at [`SnapshotOptions::limit`] characters (by default
//! [`SNAPSHOT_CHARS`]), at the end of a line; its last line then says how
//! many lines were left out and how to read them.
//!
//! An example, from the tests' page of every kind of thing (the numbers
//! come from one count for the whole browser, so they need not start at 1):
//!
//! ```text
//! Title: Shop
//! Address: http://127.0.0.1:54412/t2/kinds
//! - banner [e71]:
//!   - navigation "Main" [e72]:
//!     - link "Home" [e73] -> /t2/done
//!     - link "Prices" [e74] -> https://other.test/prices
//! - main [e75]:
//!   - heading "Shop": level 1
//!   - text: Everything on one page.
//!   - form "Order" [e76]:
//!     - textbox "Name" [e77]: placeholder "Your name", required, focused
//!     - textbox "Email" [e78]: type email, "not an address", invalid
//!     - password field "Password" [e79]
//!     - password field "Secret" [e80]
//!     - choice list "Size" [e81]: "M" chosen
//!       - option "S"
//!       - option "M": chosen
//!       - option "L"
//!     - list box "Extras" [e82]: several can be chosen
//!       - option "Cheese" [e83]: chosen
//!       - option "Ham" [e84]
//!     - checkbox "Gift wrap" [e85]: checked
//!     - radio "Fast" [e86]: not checked
//!     - radio "Slow" [e87]: not checked
//!     - textbox "A note" [e88]
//!     - button "Order" [e89]: disabled
//!   - tab list [e90]:
//!     - tab "One" [e91]: selected
//!     - tab "Two" [e92]
//!   - menu "Actions" [e93]:
//!     - menu item "Open" [e94]
//!     - menu item "Close" [e96]
//!   - group [e97]:
//!     - disclosure "More" [e98]: expanded
//!     - text: Hidden text shown
//!   - group [e99]:
//!     - disclosure "Less" [e100]: collapsed
//!   - table "Prices" [e101]:
//!     - row: Item | Price
//!     - row: Tea | 3
//!   - image "A red bicycle"
//! - footer [e102]:
//!   - text: The end
//! ```

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;

use serde_json::{json, Value};

use crate::address;
use crate::browser::Tab;
use crate::error::{Error, Result};
use crate::page::{one_line, Dialog};
use crate::script::{Undo, PAGE_ANSWER};

/// How many characters a snapshot has at most when the caller says nothing.
pub const SNAPSHOT_CHARS: usize = 30_000;

/// How many fields are looked at closely (their kind, placeholder, and
/// whether they hold a password) per snapshot; the value of any field
/// beyond them is not written.
const FIELDS_LOOKED_AT: usize = 500;

/// What to read of a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotOptions {
    /// At most this many characters (see the module's text).
    pub limit: usize,
    /// Only this part of the page: a reference of an earlier snapshot of the
    /// same document (`e12` or `[e12]`).
    pub within: Option<String>,
}

impl Default for SnapshotOptions {
    fn default() -> Self {
        SnapshotOptions { limit: SNAPSHOT_CHARS, within: None }
    }
}

/// A page as text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// Everything, as described in the module's text.
    pub text: String,
    pub title: String,
    pub url: String,
    pub loading: bool,
    /// The dialog the page shows (the outline is not there then).
    pub dialog: Option<Dialog>,
    /// How many lines of the outline were left out at the limit.
    pub left_out: usize,
}

/// What is known about one field besides its accessibility node.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Field {
    /// `type` of an `<input>`, lower case.
    pub kind: Option<String>,
    pub placeholder: Option<String>,
    /// It is, or was at some time, a password field: its value is never written.
    pub password: bool,
    /// Octet could not find out whether it is, or was, a password field
    /// (the browser did not describe it, or the page's record of fields
    /// that were ever password fields could not be read): its value is not
    /// written either.
    pub unsure: bool,
}

impl Field {
    /// What is known of the field `backend` from the browser's description
    /// of its node (`None`: it could not be described) and the fields of its
    /// document that were ever password fields (`None`: they could not be
    /// read).
    pub(crate) fn from_description(
        backend: i64,
        described: Option<&Value>,
        ever: Option<&HashSet<i64>>,
    ) -> Field {
        let mut field = Field { unsure: described.is_none() || ever.is_none(), ..Field::default() };
        if let Some(described) = described {
            let attributes = described["node"]["attributes"].as_array().cloned().unwrap_or_default();
            let attribute = |wanted: &str| {
                attributes
                    .chunks(2)
                    .find(|pair| pair[0].as_str().is_some_and(|name| name.eq_ignore_ascii_case(wanted)))
                    .and_then(|pair| pair.get(1).and_then(Value::as_str).map(str::to_string))
            };
            let local = described["node"]["localName"].as_str().unwrap_or_default();
            if local == "input" {
                field.kind = Some(attribute("type").unwrap_or_else(|| "text".into()).to_ascii_lowercase());
            }
            field.placeholder = attribute("placeholder");
            let autocomplete = attribute("autocomplete").unwrap_or_default().to_ascii_lowercase();
            field.password = field.kind.as_deref() == Some("password")
                || autocomplete.contains("current-password")
                || autocomplete.contains("new-password");
        }
        field.password |= ever.is_some_and(|ever| ever.contains(&backend));
        field
    }
}

/// Whether the value of a field of `role` may be written, from what is
/// known of it (`None`: it was not looked at closely). A field that may hold
/// a password (a text box, search box or editable choice box) is written
/// only when it was looked at, it is known not to be or have been a
/// password field, and nothing about that was left unsure.
pub(crate) fn value_may_be_written(role: &str, field: Option<&Field>) -> bool {
    match role {
        "textbox" | "searchbox" | "combobox" => field.is_some_and(|field| !field.password && !field.unsure),
        _ => !field.is_some_and(|field| field.password || field.unsure),
    }
}

/// One line of the outline before it is written, with what is inside it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Item {
    /// `button`, `text`, `heading`, … (`text` items have only `name`).
    pub kind: String,
    pub name: String,
    pub reference: Option<u64>,
    /// `-> /path`, written after the reference.
    pub target: Option<String>,
    pub facts: Vec<String>,
    pub children: Vec<Item>,
    /// A frame of another site: written as `a frame from {name}, not read`.
    pub foreign_frame: bool,
}

/// A run of text, and whether it came straight from the page's text (and
/// may run on into the text next to it) or from an element holding only
/// text (a line of its own unless spaces join them).
#[derive(Debug, Clone)]
enum Piece {
    Item(Item),
    Text {
        text: String,
        direct: bool,
    },
    /// A line break (`<br>`) or the edge of a block: text does not run on.
    Break,
}

/// The accessibility tree of one document, by node id.
pub(crate) struct Tree<'a> {
    nodes: HashMap<&'a str, &'a Value>,
    root: Option<&'a Value>,
}

impl<'a> Tree<'a> {
    pub(crate) fn new(nodes: &'a [Value]) -> Self {
        let by_id: HashMap<&str, &Value> =
            nodes.iter().filter_map(|node| node["nodeId"].as_str().map(|id| (id, node))).collect();
        let root = nodes
            .iter()
            .find(|node| node.get("parentId").is_none() && role(node) == "RootWebArea")
            .or_else(|| nodes.iter().find(|node| node.get("parentId").is_none()))
            .or(nodes.first());
        Tree { nodes: by_id, root }
    }

    fn children(&self, node: &Value) -> Vec<&'a Value> {
        node["childIds"]
            .as_array()
            .map(|ids| {
                ids.iter().filter_map(|id| id.as_str().and_then(|id| self.nodes.get(id).copied())).collect()
            })
            .unwrap_or_default()
    }
}

fn role(node: &Value) -> &str {
    node["role"]["value"].as_str().unwrap_or_default()
}

fn name(node: &Value) -> String {
    one_line(node["name"]["value"].as_str().unwrap_or_default(), 300)
}

fn value_of(node: &Value) -> Option<String> {
    let value = &node["value"]["value"];
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(yes) => Some(yes.to_string()),
        _ => None,
    }
}

fn property<'v>(node: &'v Value, wanted: &str) -> Option<&'v Value> {
    node["properties"]
        .as_array()?
        .iter()
        .find(|property| property["name"] == wanted)
        .map(|property| &property["value"]["value"])
}

fn flag(node: &Value, wanted: &str) -> bool {
    match property(node, wanted) {
        Some(Value::Bool(yes)) => *yes,
        Some(Value::String(text)) => text != "false" && !text.is_empty(),
        _ => false,
    }
}

fn backend(node: &Value) -> Option<i64> {
    node["backendDOMNodeId"].as_i64()
}

/// Roles whose name is made from what is inside them: what is inside is
/// left out, but for what can be acted on.
const NAMED_FROM_CONTENT: &[&str] = &[
    "link",
    "button",
    "heading",
    "tab",
    "option",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "treeitem",
    "checkbox",
    "radio",
    "switch",
    "DisclosureTriangle",
    "PopUpButton",
    "ToggleButton",
    "columnheader",
    "rowheader",
    "cell",
    "gridcell",
    "caption",
    "legend",
    "Legend",
    "figcaption",
    "label",
    "LabelText",
    "term",
    "definition",
    "tooltip",
];

/// Roles a person acts on: they always carry a reference.
const ACTIONABLE: &[&str] = &[
    "link",
    "button",
    "textbox",
    "searchbox",
    "spinbutton",
    "combobox",
    "listbox",
    "option",
    "checkbox",
    "radio",
    "switch",
    "slider",
    "tab",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "treeitem",
    "DisclosureTriangle",
    "PopUpButton",
    "ToggleButton",
    "ColorWell",
    "Date",
    "DateTime",
    "InputTime",
    "scrollbar",
];

/// Parts of a page: they carry a reference, to read only them, and hold
/// what is inside them.
const PARTS: &[(&str, &str)] = &[
    ("banner", "banner"),
    ("navigation", "navigation"),
    ("main", "main"),
    ("contentinfo", "footer"),
    ("complementary", "aside"),
    ("region", "region"),
    ("search", "search"),
    ("form", "form"),
    ("article", "article"),
    ("dialog", "dialog"),
    ("alertdialog", "alert dialog"),
    ("list", "list"),
    ("tablist", "tab list"),
    ("tabpanel", "tab panel"),
    ("menu", "menu"),
    ("menubar", "menu bar"),
    ("toolbar", "toolbar"),
    ("tree", "tree"),
    ("table", "table"),
    ("grid", "grid"),
    ("treegrid", "tree grid"),
    ("radiogroup", "radio group"),
    ("group", "group"),
    ("figure", "figure"),
    ("feed", "feed"),
    ("Details", "details"),
];

/// Groups without a reference of their own: what is inside them is shown in them.
const GROUPS: &[(&str, &str)] = &[
    ("listitem", "item"),
    ("alert", "alert"),
    ("status", "status"),
    ("log", "log"),
    ("note", "note"),
    ("blockquote", "quote"),
    ("Pre", "preformatted"),
    ("code", "code"),
    ("math", "math"),
    ("row", "row"),
    ("rowgroup", "rows"),
    ("DescriptionList", "description list"),
];

/// Wrappers that are a block of their own: their text is not run on into
/// what is around them.
const BLOCKS: &[&str] = &[
    "paragraph",
    "generic",
    "Section",
    "section",
    "Div",
    "LabelText",
    "Abbr",
    "Ruby",
    "Canvas",
    "Audio",
    "Video",
    "Iframe",
    "IframePresentational",
    "header",
    "footer",
    "SectionFooter",
    "SectionHeader",
];

/// What a role is called in the outline.
fn kind_of(role: &str) -> String {
    let named = match role {
        "textbox" => "textbox",
        "searchbox" => "search box",
        "spinbutton" => "number field",
        "combobox" => "combo box",
        "listbox" => "list box",
        "slider" => "slider",
        "switch" => "switch",
        "menuitem" => "menu item",
        "menuitemcheckbox" => "menu checkbox",
        "menuitemradio" => "menu radio",
        "treeitem" => "tree item",
        "DisclosureTriangle" => "disclosure",
        "PopUpButton" => "pop-up button",
        "ToggleButton" => "toggle button",
        "ColorWell" => "colour field",
        "Date" => "date field",
        "DateTime" => "date and time field",
        "InputTime" => "time field",
        "columnheader" => "column header",
        "rowheader" => "row header",
        "gridcell" => "cell",
        "progressbar" => "progress bar",
        "meter" => "meter",
        "scrollbar" => "scroll bar",
        "image" | "img" | "graphics-symbol" => "image",
        "Iframe" => "frame",
        other => {
            if let Some((_, name)) = PARTS.iter().chain(GROUPS).find(|(role, _)| *role == other) {
                return name.to_string();
            }
            return other.to_string();
        }
    };
    named.to_string()
}

/// Turns accessibility nodes into outline items. References are given by
/// `assign(backend node, label)`.
pub(crate) struct Builder<'b> {
    /// Fields by backend node.
    pub fields: &'b HashMap<i64, Field>,
    /// The page's own address, for writing addresses of the same site short.
    pub page_url: String,
    pub assign: &'b mut dyn FnMut(i64, &str) -> u64,
    /// Frames of the document, by the backend node of their `<iframe>`:
    /// their items (read) or the site they are from (not read).
    pub frames: &'b HashMap<i64, FrameContent>,
}

/// What is inside a frame.
#[derive(Debug, Clone)]
pub(crate) enum FrameContent {
    Read { url: String, items: Vec<Item> },
    Foreign { site: String },
}

impl Builder<'_> {
    /// The items of a whole document.
    pub(crate) fn document(&mut self, tree: &Tree) -> Vec<Item> {
        let Some(root) = tree.root else { return Vec::new() };
        let pieces = self.inside(tree, root);
        join(pieces)
    }

    fn reference(&mut self, node: &Value, label: &str) -> Option<u64> {
        backend(node).map(|backend| (self.assign)(backend, label))
    }

    /// What is inside `node`, as pieces.
    fn inside(&mut self, tree: &Tree, node: &Value) -> Vec<Piece> {
        let mut pieces = Vec::new();
        for child in tree.children(node) {
            pieces.extend(self.pieces(tree, child));
        }
        pieces
    }

    /// One node and what is inside it, as pieces.
    fn pieces(&mut self, tree: &Tree, node: &Value) -> Vec<Piece> {
        let role = role(node);
        if node["ignored"].as_bool().unwrap_or(false) || role == "none" || role == "presentation" {
            return self.inside(tree, node);
        }
        match role {
            "InlineTextBox" | "ListMarker" | "separator" | "splitter" => return Vec::new(),
            "StaticText" => {
                let text = node["name"]["value"].as_str().unwrap_or_default().to_string();
                return if text.is_empty() { Vec::new() } else { vec![Piece::Text { text, direct: true }] };
            }
            "LineBreak" => return vec![Piece::Break],
            _ => {}
        }
        if role == "image"
            || role == "img"
            || role == "graphics-symbol"
            || role == "Canvas" && !name(node).is_empty()
        {
            let name = name(node);
            if name.is_empty() {
                return Vec::new();
            }
            return vec![Piece::Item(Item { kind: "image".into(), name, ..Item::default() })];
        }
        if role == "Iframe" || role == "IframePresentational" {
            return vec![Piece::Item(self.frame(node))];
        }
        if role == "table" || role == "grid" || role == "treegrid" {
            return vec![Piece::Item(self.table(tree, node))];
        }
        if role == "row" {
            return vec![Piece::Item(self.row(tree, node))];
        }
        if ACTIONABLE.contains(&role) || focusable_area(node) {
            return vec![Piece::Item(self.actionable(tree, node))];
        }
        if role == "heading" {
            let mut facts = Vec::new();
            if let Some(level) = property(node, "level").and_then(Value::as_i64) {
                facts.push(format!("level {level}"));
            }
            let mut item = Item { kind: "heading".into(), name: name(node), facts, ..Item::default() };
            item.children = self.acted_on_inside(tree, node);
            return vec![Piece::Break, Piece::Item(item), Piece::Break];
        }
        if PARTS.iter().any(|(part, _)| *part == role) {
            let kind = kind_of(role);
            let name = name(node);
            let label = labelled(&kind, &name);
            let reference = self.reference(node, &label);
            let mut facts = states(node, role);
            if role == "listbox" && flag(node, "multiselectable") {
                facts.push("several can be chosen".into());
            }
            let children = join(self.inside(tree, node));
            return vec![Piece::Item(Item { kind, name, reference, facts, children, ..Item::default() })];
        }
        if let Some((_, kind)) = GROUPS.iter().find(|(group, _)| *group == role) {
            let children = join(self.inside(tree, node));
            let name = if NAMED_FROM_CONTENT.contains(&role) || role == "listitem" {
                String::new()
            } else {
                name(node)
            };
            // An item holding only text is that text on its line.
            if let [only] = children.as_slice() {
                if only.kind == "text" && name.is_empty() {
                    return vec![Piece::Item(Item {
                        kind: kind.to_string(),
                        name: String::new(),
                        facts: vec![only.name.clone()],
                        ..Item::default()
                    })];
                }
            }
            if children.is_empty() && name.is_empty() {
                return Vec::new();
            }
            return vec![Piece::Item(Item { kind: kind.to_string(), name, children, ..Item::default() })];
        }
        if role == "progressbar" || role == "meter" {
            let mut facts = Vec::new();
            if let Some(value) = property(node, "valuetext")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| value_of(node))
            {
                facts.push(value);
            }
            return vec![Piece::Item(Item {
                kind: kind_of(role),
                name: name(node),
                facts,
                ..Item::default()
            })];
        }
        if NAMED_FROM_CONTENT.contains(&role) {
            // A label, a caption, a cell outside a table: its text, and
            // what can be acted on inside it.
            let acted = self.acted_on_inside(tree, node);
            let text = name(node);
            let mut pieces = vec![Piece::Break];
            // A label's text is the name of the field in it already.
            let said = acted.iter().any(|item| !text.is_empty() && item.name.contains(&text));
            if !text.is_empty() && !said {
                pieces.push(Piece::Text { text, direct: false });
            }
            pieces.extend(acted.into_iter().map(Piece::Item));
            pieces.push(Piece::Break);
            return pieces;
        }
        let inside = self.inside(tree, node);
        if BLOCKS.contains(&role) || role == "RootWebArea" {
            // A wrapper: what is inside it, as a block of its own. One that
            // holds only text is that text.
            if inside.iter().all(|piece| matches!(piece, Piece::Text { .. })) {
                let text: String = inside
                    .iter()
                    .map(|piece| if let Piece::Text { text, .. } = piece { text.as_str() } else { "" })
                    .collect();
                if text.trim().is_empty() {
                    return Vec::new();
                }
                // Text that begins or ends with a space runs on into the
                // text beside it, as the page shows it.
                return vec![Piece::Text { text, direct: false }];
            }
            let mut pieces = vec![Piece::Break];
            pieces.extend(inside);
            pieces.push(Piece::Break);
            return pieces;
        }
        // Inline wrappers (strong, emphasis, mark, …) and roles this does
        // not know: what is inside them, run on.
        let own = name(node);
        let known_inline = matches!(
            role,
            "strong"
                | "emphasis"
                | "mark"
                | "subscript"
                | "superscript"
                | "time"
                | "deletion"
                | "insertion"
                | "Abbr"
                | "Ruby"
                | "RubyAnnotation"
                | "contentdeletion"
                | "contentinsertion"
                | "comment"
        );
        if !known_inline && !own.is_empty() && inside.is_empty() {
            return vec![Piece::Item(Item {
                kind: kind_of(role),
                name: own,
                facts: states(node, role),
                ..Item::default()
            })];
        }
        inside
    }

    /// Only what can be acted on inside a node named from its content.
    fn acted_on_inside(&mut self, tree: &Tree, node: &Value) -> Vec<Item> {
        let mut found = Vec::new();
        for piece in self.inside(tree, node) {
            if let Piece::Item(item) = piece {
                collect_acted(item, &mut found);
            }
        }
        found
    }

    fn actionable(&mut self, tree: &Tree, node: &Value) -> Item {
        let role = role(node);
        let own_name = name(node);
        let mut facts = Vec::new();
        let mut target = None;
        let mut children = Vec::new();
        let field = backend(node).and_then(|backend| self.fields.get(&backend));
        let native_select = role == "combobox" && is_native_select(tree, node);
        let password = matches!(role, "textbox" | "searchbox" | "combobox")
            && !native_select
            && (field.is_some_and(|field| field.password)
                || value_of(node)
                    .is_some_and(|value| !value.is_empty() && value.chars().all(|c| c == '•' || c == '●')));
        let kind = if focusable_area(node) {
            "area".to_string()
        } else if password {
            "password field".to_string()
        } else if native_select {
            "choice list".to_string()
        } else {
            kind_of(role)
        };
        // The reference first, then what is inside (whose references follow).
        let reference = self.reference(node, &labelled(&kind, &own_name));
        match role {
            "link" => {
                target = property(node, "url")
                    .and_then(Value::as_str)
                    .map(|url| short_address(url, &self.page_url));
                children = self.acted_on_inside(tree, node);
            }
            "textbox" | "searchbox" | "spinbutton" | "combobox" | "Date" | "DateTime" | "InputTime"
            | "ColorWell" | "slider"
                if !native_select =>
            {
                if !password {
                    if let Some(input) = field.and_then(|field| field.kind.as_deref()) {
                        if !matches!(input, "text" | "" | "search" | "number" | "password")
                            && role == "textbox"
                        {
                            facts.push(format!("type {input}"));
                        }
                    }
                    // A field not looked at closely (beyond the first
                    // `FIELDS_LOOKED_AT`), or one Octet could not find out
                    // about, may hold a password: no value.
                    if value_may_be_written(role, field) {
                        if let Some(value) = value_of(node).filter(|value| !value.is_empty()) {
                            facts.push(format!("\"{}\"", one_line(&value, 200)));
                        }
                    }
                }
                if let Some(placeholder) = field.and_then(|field| field.placeholder.as_deref()) {
                    if !placeholder.is_empty() && one_line(placeholder, 300) != own_name {
                        facts.push(format!("placeholder \"{}\"", one_line(placeholder, 100)));
                    }
                }
                if flag(node, "readonly") {
                    facts.push("read only".into());
                }
                if role == "combobox" {
                    children = self.options(tree, node, false);
                }
            }
            "combobox" => {
                // A `<select>`: its options are inside it, without references
                // (it is chosen from as a whole).
                let options = self.options(tree, node, true);
                let chosen: Vec<String> = options
                    .iter()
                    .filter(|option| option.facts.iter().any(|fact| fact == "chosen"))
                    .map(|option| format!("\"{}\"", option.name))
                    .collect();
                if !chosen.is_empty() {
                    facts.push(format!("{} chosen", chosen.join(", ")));
                }
                children = options;
            }
            "listbox" => {
                if flag(node, "multiselectable") {
                    facts.push("several can be chosen".into());
                }
                children = self.options(tree, node, !self.custom(node));
            }
            "checkbox" | "radio" | "switch" | "menuitemcheckbox" | "menuitemradio" => {
                facts.push(
                    match property(node, "checked").and_then(Value::as_str) {
                        Some("true") => "checked",
                        Some("mixed") => "partly checked",
                        _ => "not checked",
                    }
                    .into(),
                );
            }
            _ => {
                if !NAMED_FROM_CONTENT.contains(&role) {
                    children = join(self.inside(tree, node));
                } else {
                    children = self.acted_on_inside(tree, node);
                }
            }
        }
        // A `<select>` is said to be collapsed as long as its list is not
        // open: that goes without saying.
        facts.extend(states(node, role).into_iter().filter(|state| !(native_select && state == "collapsed")));
        Item { kind, name: own_name, reference, target, facts, children, foreign_frame: false }
    }

    /// Whether a list box is one of the page's own making (its options are
    /// clicked) rather than a `<select>`.
    fn custom(&self, node: &Value) -> bool {
        // A `<select multiple>` is a list box whose options are not focusable.
        !flag(node, "focusable") || property(node, "activedescendant").is_some()
    }

    /// The options of a list, with references when they are clicked on.
    fn options(&mut self, tree: &Tree, node: &Value, native: bool) -> Vec<Item> {
        let mut found = Vec::new();
        self.find_options(tree, node, native, &mut found);
        found
    }

    fn find_options(&mut self, tree: &Tree, node: &Value, native: bool, found: &mut Vec<Item>) {
        for child in tree.children(node) {
            let role = role(child);
            if role == "option" && !child["ignored"].as_bool().unwrap_or(false) {
                let name = name(child);
                let mut facts = Vec::new();
                if flag(child, "selected") {
                    facts.push("chosen".to_string());
                }
                if flag(child, "disabled") {
                    facts.push("disabled".to_string());
                }
                let reference = if native { None } else { self.reference(child, &labelled("option", &name)) };
                found.push(Item { kind: "option".into(), name, reference, facts, ..Item::default() });
            } else if role == "group" && !native {
                // Options in groups of a list of the page's own.
                self.find_options(tree, child, native, found);
            } else {
                self.find_options(tree, child, native, found);
            }
        }
    }

    fn table(&mut self, tree: &Tree, node: &Value) -> Item {
        let role = role(node);
        let kind = kind_of(role);
        let mut own_name = name(node);
        let mut children = Vec::new();
        for piece in self.inside(tree, node) {
            match piece {
                Piece::Item(item) if item.kind == "caption" && own_name.is_empty() => own_name = item.name,
                Piece::Item(item) => children.push(item),
                Piece::Text { text, .. } if !text.trim().is_empty() => {
                    // A caption's text (the caption itself is named from it).
                    if own_name.is_empty() {
                        own_name = one_line(&text, 300);
                    }
                }
                _ => {}
            }
        }
        // Row groups (`<thead>`, `<tbody>`) add nothing.
        let mut rows = Vec::new();
        for child in children {
            if child.kind == "rows" {
                rows.extend(child.children);
            } else {
                rows.push(child);
            }
        }
        let label = labelled(&kind, &own_name);
        let reference = self.reference(node, &label);
        Item { kind, name: own_name, reference, children: rows, facts: states(node, role), ..Item::default() }
    }

    fn row(&mut self, tree: &Tree, node: &Value) -> Item {
        let mut cells: Vec<Item> = Vec::new();
        for child in tree.children(node) {
            let role = role(child);
            if child["ignored"].as_bool().unwrap_or(false) {
                continue;
            }
            if matches!(role, "cell" | "gridcell" | "columnheader" | "rowheader") {
                let text = name(child);
                let acted = self.acted_on_inside(tree, child);
                let text = if text.is_empty() {
                    // A cell named from nothing (a grid's): its text.
                    let pieces = self.inside(tree, child);
                    let joined = join(pieces);
                    joined
                        .iter()
                        .filter(|item| item.kind == "text")
                        .map(|item| item.name.clone())
                        .collect::<Vec<_>>()
                        .join(" ")
                } else {
                    text
                };
                let reference = if flag(child, "focusable") && role == "gridcell" {
                    self.reference(child, &labelled("cell", &text))
                } else {
                    None
                };
                let mut facts = states(child, role);
                if role == "columnheader" || role == "rowheader" {
                    facts.insert(0, "header".into());
                }
                cells.push(Item {
                    kind: "cell".into(),
                    name: text,
                    reference,
                    facts,
                    children: acted,
                    ..Item::default()
                });
            } else {
                for piece in self.pieces(tree, child) {
                    if let Piece::Item(item) = piece {
                        cells.push(item);
                    }
                }
            }
        }
        let plain = cells
            .iter()
            .all(|cell| cell.kind == "cell" && cell.reference.is_none() && cell.children.is_empty());
        if plain {
            let line = cells
                .iter()
                .map(|cell| if cell.name.is_empty() { "-".to_string() } else { cell.name.clone() })
                .collect::<Vec<_>>()
                .join(" | ");
            return Item { kind: "row".into(), facts: vec![line], ..Item::default() };
        }
        Item { kind: "row".into(), children: cells, ..Item::default() }
    }

    fn frame(&mut self, node: &Value) -> Item {
        let own_name = name(node);
        let content = backend(node).and_then(|backend| self.frames.get(&backend)).cloned();
        match content {
            Some(FrameContent::Read { url, items }) => {
                let label = labelled("frame", &own_name);
                let reference = self.reference(node, &label);
                Item {
                    kind: "frame".into(),
                    name: own_name,
                    reference,
                    target: Some(short_address(&url, &self.page_url)),
                    children: items,
                    ..Item::default()
                }
            }
            Some(FrameContent::Foreign { site }) => {
                Item { kind: "frame".into(), name: site, foreign_frame: true, ..Item::default() }
            }
            None => Item {
                kind: "frame".into(),
                name: "a site not known".into(),
                foreign_frame: true,
                ..Item::default()
            },
        }
    }
}

/// A `<select>` (not a combo box a page made): its options are in a pop-up list.
fn is_native_select(tree: &Tree, node: &Value) -> bool {
    tree.children(node).iter().any(|child| role(child) == "MenuListPopup")
}

/// An element a page made focusable without saying what it is (a
/// scrolling area, a clickable box): acted on like the others.
fn focusable_area(node: &Value) -> bool {
    role(node) == "generic" && flag(node, "focusable")
}

fn collect_acted(item: Item, found: &mut Vec<Item>) {
    if item.reference.is_some() {
        found.push(item);
    } else {
        for child in item.children {
            collect_acted(child, found);
        }
    }
}

/// The states of a node worth saying.
fn states(node: &Value, role: &str) -> Vec<String> {
    let mut facts = Vec::new();
    if flag(node, "disabled") {
        facts.push("disabled".to_string());
    }
    if flag(node, "required") {
        facts.push("required".to_string());
    }
    if matches!(property(node, "invalid").and_then(Value::as_str), Some(text) if text != "false") {
        facts.push("invalid".to_string());
    }
    match property(node, "expanded") {
        Some(Value::Bool(true)) => facts.push("expanded".to_string()),
        Some(Value::Bool(false)) => facts.push("collapsed".to_string()),
        _ => {}
    }
    if flag(node, "selected") && matches!(role, "tab" | "treeitem" | "row" | "gridcell" | "cell") {
        facts.push("selected".to_string());
    }
    match property(node, "pressed").and_then(Value::as_str) {
        Some("true") => facts.push("pressed".to_string()),
        Some("mixed") => facts.push("partly pressed".to_string()),
        _ => {}
    }
    if flag(node, "focused") {
        facts.push("focused".to_string());
    }
    facts
}

/// `button "Send"`: what a reference stands for, in sentences.
pub(crate) fn labelled(kind: &str, name: &str) -> String {
    if name.is_empty() {
        kind.to_string()
    } else {
        format!("{kind} \"{}\"", one_line(name, 80))
    }
}

/// An address as a link shows it: from its path on when it is on the
/// page's own origin, in full otherwise; cut at 100 characters.
pub(crate) fn short_address(url: &str, page: &str) -> String {
    let short = match (url::Url::parse(url), url::Url::parse(page)) {
        (Ok(target), Ok(page))
            if target.origin() == page.origin() && matches!(target.scheme(), "http" | "https") =>
        {
            let mut path = target.path().to_string();
            if let Some(query) = target.query() {
                path.push('?');
                path.push_str(query);
            }
            if let Some(fragment) = target.fragment() {
                path.push('#');
                path.push_str(fragment);
            }
            path
        }
        _ => url.to_string(),
    };
    one_line(&short, 100)
}

/// Pieces to items: runs of text joined, breaks dropped.
fn join(pieces: Vec<Piece>) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    // The text being gathered, and whether it may run on.
    let mut text = String::new();
    let mut open = false;
    let mut last_direct = false;
    let flush = |text: &mut String, items: &mut Vec<Item>| {
        let line = one_line(text, 2_000);
        if !line.is_empty() {
            items.push(Item { kind: "text".into(), name: line, ..Item::default() });
        }
        text.clear();
    };
    for piece in pieces {
        match piece {
            Piece::Text { text: run, direct } => {
                let joins = open
                    && (direct
                        || last_direct
                        || text.ends_with(char::is_whitespace)
                        || run.starts_with(char::is_whitespace));
                if !text.is_empty() && !joins {
                    flush(&mut text, &mut items);
                }
                text.push_str(&run);
                last_direct = direct;
                open = true;
            }
            Piece::Break => {
                flush(&mut text, &mut items);
                open = false;
            }
            Piece::Item(item) => {
                flush(&mut text, &mut items);
                open = false;
                items.push(item);
            }
        }
    }
    flush(&mut text, &mut items);
    items
}

/// The outline's lines, each with the nearest reference at or above it.
pub(crate) fn lines(items: &[Item]) -> Vec<(String, Option<u64>)> {
    let mut out = Vec::new();
    write_items(items, 0, None, &mut out);
    out
}

fn write_items(items: &[Item], depth: usize, above: Option<u64>, out: &mut Vec<(String, Option<u64>)>) {
    for item in items {
        let mut line = "  ".repeat(depth);
        line.push_str("- ");
        if item.foreign_frame {
            line.push_str(&format!("a frame from {}, not read", item.name));
            out.push((line, above));
            continue;
        }
        if item.kind == "text" {
            line.push_str("text: ");
            line.push_str(&item.name);
            out.push((line, above));
            continue;
        }
        line.push_str(&item.kind);
        if !item.name.is_empty() {
            line.push_str(&format!(" \"{}\"", item.name.replace('"', "'")));
        }
        if let Some(reference) = item.reference {
            line.push_str(&format!(" [e{reference}]"));
        }
        if let Some(target) = &item.target {
            line.push_str(&format!(" -> {target}"));
        }
        if !item.facts.is_empty() {
            line.push_str(": ");
            line.push_str(&item.facts.join(", "));
        } else if !item.children.is_empty() {
            line.push(':');
        }
        let here = item.reference.or(above);
        out.push((line, here));
        write_items(&item.children, depth + 1, here, out);
    }
}

/// What the note on lines left out may take.
const NOTE_ROOM: usize = 250;

/// The lines that fit in `limit` characters (with the header's `used`),
/// and the note on those left out.
pub(crate) fn fit(lines: &[(String, Option<u64>)], used: usize, limit: usize) -> (Vec<String>, usize) {
    let whole: usize = used + lines.iter().map(|(line, _)| line.chars().count() + 1).sum::<usize>();
    if whole <= limit {
        return (lines.iter().map(|(line, _)| line.clone()).collect(), 0);
    }
    // Room for the note on what is left out.
    let room = limit.saturating_sub(NOTE_ROOM);
    let mut kept = Vec::new();
    let mut total = used;
    for (at, (line, _)) in lines.iter().enumerate() {
        if total + line.chars().count() + 1 > room {
            let left = lines.len() - at;
            let example = lines[at].1.or_else(|| lines[at..].iter().find_map(|(_, reference)| *reference));
            let how = match example {
                Some(reference) => format!(
                    "To read them, take a snapshot within a part's reference (for example [e{reference}], which the next of them is in), or with a larger limit."
                ),
                None => "To read them, take a snapshot with a larger limit.".to_string(),
            };
            kept.push(format!(
                "{left} more {} left out. {how}",
                if left == 1 { "line is" } else { "lines are" }
            ));
            return (kept, left);
        }
        total += line.chars().count() + 1;
        kept.push(line.clone());
    }
    (kept, 0)
}

/// `e12`, `[e12]` or `12` as a number.
pub(crate) fn parse_reference(text: &str) -> Option<u64> {
    let text = text.trim().trim_start_matches('[').trim_end_matches(']').trim();
    let digits = text.strip_prefix('e').or_else(|| text.strip_prefix('E')).unwrap_or(text);
    digits.parse().ok().filter(|number| *number > 0)
}

/// Find the item with `reference` among `items`.
fn find(items: &[Item], reference: u64) -> Option<&Item> {
    for item in items {
        if item.reference == Some(reference) {
            return Some(item);
        }
        if let Some(found) = find(&item.children, reference) {
            return Some(found);
        }
    }
    None
}

/// A document's title and items, on the way (see `Tab::document_items`).
type Outlined<'s> = Pin<Box<dyn Future<Output = Result<(String, Vec<Item>)>> + Send + 's>>;

impl Tab {
    /// What the page shows now, as text (see the module's text for the
    /// format).
    pub async fn snapshot(&self, options: &SnapshotOptions) -> Result<Snapshot> {
        let within = match &options.within {
            Some(text) => Some(self.own_reference(text)?),
            None => None,
        };
        let info = self.info().ok_or(Error::TabGone)?;
        let mut header = vec![String::new(), format!("Address: {}", one_line(&info.url, 500))];
        let loading = self.with_page(|page| page.loading).unwrap_or(false);
        if loading {
            header.push("(The page is still loading.)".into());
        }
        let blocked = |dialog: Dialog, mut header: Vec<String>| {
            header[0] = format!("Title: {}", one_line(&info.title, 300));
            header.push(dialog.blocks());
            header.push("The page cannot be read while the dialog is open.".into());
            Snapshot {
                text: header.join("\n"),
                title: info.title.clone(),
                url: info.url.clone(),
                loading,
                dialog: Some(dialog),
                left_out: 0,
            }
        };
        if let Some(dialog) = self.dialog() {
            return Ok(blocked(dialog, header));
        }
        if info.crashed {
            return Err(Error::Refused(
                "The page in this tab has crashed: it can be loaded again, sent to another address or closed.".into(),
            ));
        }
        let (title, items) = match self.outline(&info.url).await {
            // The page's own title as it is now (the tab's is told later).
            Ok((title, items)) => (if title.is_empty() { info.title.clone() } else { title }, items),
            Err(Error::Refused(text)) if self.dialog().is_some() && !text.is_empty() => {
                let dialog = self.dialog().expect("a dialog");
                return Ok(blocked(dialog, header));
            }
            Err(err) => return Err(err),
        };
        let items = match within {
            Some(reference) => match find(&items, reference) {
                Some(item) => {
                    header.push(format!("Only the part [e{reference}]:"));
                    vec![item.clone()]
                }
                None => return Err(Error::Refused(crate::script::GONE.into())),
            },
            None => items,
        };
        header[0] = format!("Title: {}", one_line(&title, 300));
        let all = lines(&items);
        let used: usize = header.iter().map(|line| line.chars().count() + 1).sum();
        let (kept, left_out) = fit(&all, used, options.limit.max(500));
        header.extend(kept);
        Ok(Snapshot { text: header.join("\n"), title, url: info.url, loading, dialog: None, left_out })
    }

    /// The number of a reference of this tab's document, or why not.
    pub(crate) fn own_reference(&self, text: &str) -> Result<u64> {
        let Some(number) = parse_reference(text) else {
            return Err(Error::Refused(format!(
                "\"{}\" is not a reference; references look like e12, as a snapshot shows them.",
                one_line(text, 40)
            )));
        };
        let state = self.shared.state.lock().unwrap();
        let ours = state.tabs.get(&self.id().0).is_some_and(|tab| tab.page.by_number.contains_key(&number));
        if ours {
            return Ok(number);
        }
        let elsewhere =
            state.tabs.iter().any(|(id, tab)| *id != self.id().0 && tab.page.by_number.contains_key(&number));
        if elsewhere {
            return Err(Error::Refused(
                "That reference is from another tab's snapshot; take a snapshot of this tab.".into(),
            ));
        }
        if number > state.last_reference {
            return Err(Error::Refused("No snapshot gave that reference; take a snapshot first.".into()));
        }
        Err(Error::Refused(crate::script::GONE.into()))
    }

    /// The outline of the tab's document and its frames of the same site.
    async fn outline(&self, page_url: &str) -> Result<(String, Vec<Item>)> {
        let tree = self.page_call("Page.getFrameTree", json!({}), PAGE_ANSWER).await?;
        let mut frames_known: HashMap<String, String> = HashMap::new();
        gather_frames(&tree["frameTree"], &mut frames_known);
        let main = tree["frameTree"]["frame"]["id"].as_str().unwrap_or(&self.id().0).to_string();
        let page_site = address::site(page_url);
        self.document_items(&main, page_url, page_site.as_deref(), &frames_known, 0).await
    }

    /// The items of the document in `frame` (and its title), its frames read
    /// in turn (at most a few deep). Boxed because it calls itself.
    fn document_items<'s>(
        &'s self,
        frame: &'s str,
        page_url: &'s str,
        page_site: Option<&'s str>,
        frames_known: &'s HashMap<String, String>,
        depth: usize,
    ) -> Outlined<'s> {
        Box::pin(async move {
            let answer = self
                .page_call("Accessibility.getFullAXTree", json!({ "frameId": frame }), PAGE_ANSWER)
                .await?;
            let nodes = answer["nodes"].as_array().cloned().unwrap_or_default();
            let tree = Tree::new(&nodes);
            // Fields: their kind, placeholder, and whether they are, or
            // were, password fields.
            // When this cannot be read, no field of the document is known
            // never to have been a password field: no value is written.
            let ever = self.password_nodes(frame).await.ok();
            let mut fields = HashMap::new();
            let wanted: Vec<i64> = nodes
                .iter()
                .filter(|node| {
                    matches!(role(node), "textbox" | "searchbox" | "spinbutton" | "combobox")
                        && !node["ignored"].as_bool().unwrap_or(false)
                })
                .filter_map(backend)
                .take(FIELDS_LOOKED_AT)
                .collect();
            for backend in wanted {
                let described = self
                    .page_call("DOM.describeNode", json!({ "backendNodeId": backend }), PAGE_ANSWER)
                    .await
                    .ok();
                fields.insert(backend, Field::from_description(backend, described.as_ref(), ever.as_ref()));
            }
            {
                let mut state = self.shared.state.lock().unwrap();
                if let Some(tab) = state.tabs.get_mut(&self.id().0) {
                    tab.page.passwords.extend(
                        fields.iter().filter(|(_, field)| field.password).map(|(backend, _)| *backend),
                    );
                    for (backend, field) in fields.iter_mut() {
                        field.password |= tab.page.passwords.contains(backend);
                    }
                }
            }
            // Frames inside.
            let mut frames = HashMap::new();
            for node in nodes.iter().filter(|node| matches!(role(node), "Iframe" | "IframePresentational")) {
                let Some(backend) = backend(node) else { continue };
                let described = self
                    .page_call("DOM.describeNode", json!({ "backendNodeId": backend }), PAGE_ANSWER)
                    .await
                    .ok();
                let child = described
                    .as_ref()
                    .and_then(|described| described["node"]["frameId"].as_str())
                    .map(str::to_string);
                let src = described
                    .as_ref()
                    .and_then(|described| {
                        let attributes = described["node"]["attributes"].as_array()?;
                        attributes
                            .chunks(2)
                            .find(|pair| pair[0] == "src")
                            .and_then(|pair| pair.get(1).and_then(Value::as_str).map(str::to_string))
                    })
                    .unwrap_or_default();
                let known_url = child.as_ref().and_then(|child| frames_known.get(child)).cloned();
                let content = match (child, known_url) {
                    (Some(child), Some(url))
                        if depth < 3
                            && (address::site(&url).as_deref() == page_site || !url.starts_with("http")) =>
                    {
                        match self.document_items(&child, page_url, page_site, frames_known, depth + 1).await
                        {
                            Ok((_, items)) => FrameContent::Read { url, items },
                            Err(Error::Refused(text)) => return Err(Error::Refused(text)),
                            Err(_) => FrameContent::Foreign { site: address::site(&url).unwrap_or(url) },
                        }
                    }
                    (_, Some(url)) => FrameContent::Foreign { site: address::site(&url).unwrap_or(url) },
                    (_, None) => {
                        let absolute = url::Url::parse(page_url)
                            .ok()
                            .and_then(|base| base.join(&src).ok())
                            .map(|url| url.to_string())
                            .unwrap_or(src);
                        FrameContent::Foreign {
                            site: address::site(&absolute).unwrap_or_else(|| "another site".to_string()),
                        }
                    }
                };
                frames.insert(backend, content);
            }
            let id = self.id().0.clone();
            let shared = self.shared.clone();
            let frame_id = frame.to_string();
            let mut assign = move |backend: i64, label: &str| -> u64 {
                let mut state = shared.state.lock().unwrap();
                let state = &mut *state;
                let mut next = state.last_reference;
                let number = match state.tabs.get_mut(&id) {
                    Some(tab) => tab.page.reference(backend, &frame_id, label, &mut next),
                    None => 0,
                };
                state.last_reference = next;
                number
            };
            let mut builder = Builder {
                fields: &fields,
                page_url: page_url.to_string(),
                assign: &mut assign,
                frames: &frames,
            };
            let title = tree.root.map(name).unwrap_or_default();
            Ok((title, builder.document(&tree)))
        })
    }

    /// The backend nodes of the `<input>`s of `frame`'s document that are,
    /// or were at some time, password fields (Octet's helper follows them).
    async fn password_nodes(&self, frame: &str) -> Result<HashSet<i64>> {
        let context = self.world(frame).await?;
        let _release = Undo::release_group(self, "octet-passwords");
        let answer = self
            .page_call(
                "Runtime.evaluate",
                json!({
                    "expression": "(() => { const helper = globalThis.__octet; if (!helper) throw new Error('no helper'); return Array.from(document.querySelectorAll('input')).filter((input) => String(input.type).toLowerCase() === 'password' || helper.ever.has(input)); })()",
                    "contextId": context,
                    "objectGroup": "octet-passwords",
                }),
                PAGE_ANSWER,
            )
            .await?;
        self.password_backends(&answer).await
    }

    /// The nodes of the array `answer` holds. Any part that cannot be read
    /// fails the whole: a field missing from it would be taken for one that
    /// never held a password.
    async fn password_backends(&self, answer: &Value) -> Result<HashSet<i64>> {
        let unknown = || Error::Browser("the fields that were password fields could not be read".into());
        let array = answer["result"]["objectId"].as_str().filter(|_| answer["exceptionDetails"].is_null());
        let array = array.ok_or_else(unknown)?;
        let properties = self
            .page_call(
                "Runtime.getProperties",
                json!({ "objectId": array, "ownProperties": true }),
                PAGE_ANSWER,
            )
            .await?;
        let mut found = HashSet::new();
        for property in properties["result"].as_array().into_iter().flatten() {
            if property["value"]["subtype"] != "node" {
                continue;
            }
            let object = property["value"]["objectId"].as_str().ok_or_else(unknown)?;
            let described =
                self.page_call("DOM.describeNode", json!({ "objectId": object }), PAGE_ANSWER).await?;
            found.insert(described["node"]["backendNodeId"].as_i64().ok_or_else(unknown)?);
        }
        Ok(found)
    }
}

fn gather_frames(tree: &Value, into: &mut HashMap<String, String>) {
    if let Some(id) = tree["frame"]["id"].as_str() {
        let url = format!(
            "{}{}",
            tree["frame"]["url"].as_str().unwrap_or_default(),
            tree["frame"]["urlFragment"].as_str().unwrap_or_default()
        );
        into.insert(id.to_string(), url);
    }
    for child in tree["childFrames"].as_array().into_iter().flatten() {
        gather_frames(child, into);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A node of a canned tree.
    fn node(id: u32, role: &str, name: &str, children: &[u32], properties: Value) -> Value {
        json!({
            "nodeId": id.to_string(),
            "ignored": false,
            "role": { "type": "role", "value": role },
            "name": { "type": "computedString", "value": name },
            "childIds": children.iter().map(|child| child.to_string()).collect::<Vec<_>>(),
            "backendDOMNodeId": id,
            "properties": properties,
        })
    }

    fn props(pairs: &[(&str, Value)]) -> Value {
        Value::Array(
            pairs
                .iter()
                .map(|(name, value)| json!({ "name": name, "value": { "type": "x", "value": value } }))
                .collect(),
        )
    }

    fn text(id: u32, words: &str) -> Value {
        node(id, "StaticText", words, &[], json!([]))
    }

    fn outline(nodes: Vec<Value>, fields: HashMap<i64, Field>) -> String {
        let tree = Tree::new(&nodes);
        let mut given: HashMap<i64, u64> = HashMap::new();
        let mut assign = |backend: i64, _: &str| -> u64 {
            let next = given.len() as u64 + 1;
            *given.entry(backend).or_insert(next)
        };
        let frames = HashMap::new();
        let mut builder = Builder {
            fields: &fields,
            page_url: "http://127.0.0.1:5000/shop".into(),
            assign: &mut assign,
            frames: &frames,
        };
        let items = builder.document(&tree);
        lines(&items).into_iter().map(|(line, _)| line).collect::<Vec<_>>().join("\n")
    }

    fn canned() -> Vec<Value> {
        let mut nodes = vec![
            json!({ "nodeId": "1", "ignored": false, "role": { "value": "RootWebArea" }, "name": { "value": "Shop" }, "childIds": ["2"], "backendDOMNodeId": 1 }),
            // An ignored wrapper whose children are not.
            json!({ "nodeId": "2", "ignored": true, "role": { "value": "none" }, "childIds": ["3", "10"], "parentId": "1", "backendDOMNodeId": 2 }),
            node(3, "banner", "", &[4], json!([])),
            node(4, "navigation", "Main", &[5, 7], json!([])),
            node(5, "link", "Home", &[6], props(&[("url", json!("http://127.0.0.1:5000/"))])),
            text(6, "Home"),
            node(7, "link", "Elsewhere", &[8], props(&[("url", json!("https://other.test/a?b=1"))])),
            text(8, "Elsewhere"),
            node(10, "main", "", &[11, 13, 20, 40, 50], json!([])),
            node(11, "heading", "Shop", &[12], props(&[("level", json!(1))])),
            text(12, "Shop"),
            // A paragraph whose text is split by an inline element.
            node(13, "paragraph", "", &[14, 15, 17], json!([])),
            text(14, "Everything "),
            node(15, "strong", "", &[16], json!([])),
            text(16, "on one"),
            text(17, " page."),
            node(20, "form", "Order", &[21, 22, 23, 24, 30, 31], json!([])),
            node(21, "textbox", "Name", &[], props(&[("required", json!(true))])),
            node(22, "textbox", "Password", &[], json!([])),
            node(23, "textbox", "Email", &[], props(&[("invalid", json!("true")), ("focused", json!(true))])),
            node(24, "combobox", "Size", &[25], json!([])),
            node(25, "MenuListPopup", "", &[26, 27], json!([])),
            node(26, "option", "S", &[], props(&[("selected", json!(false))])),
            node(27, "option", "M", &[], props(&[("selected", json!(true))])),
            node(30, "checkbox", "Gift wrap", &[], props(&[("checked", json!("false"))])),
            node(31, "button", "Order", &[32], props(&[("disabled", json!(true))])),
            text(32, "Order"),
            node(40, "table", "", &[41, 43, 46], json!([])),
            node(41, "caption", "Prices", &[42], json!([])),
            text(42, "Prices"),
            node(43, "row", "", &[44, 45], json!([])),
            node(44, "columnheader", "Item", &[], json!([])),
            node(45, "columnheader", "Price", &[], json!([])),
            node(46, "row", "", &[47, 48], json!([])),
            node(47, "cell", "Tea", &[], json!([])),
            node(48, "cell", "3", &[], json!([])),
            node(50, "image", "", &[], json!([])),
        ];
        // Values of fields.
        nodes[17]["value"] = json!({ "type": "string", "value": "Ann" });
        nodes[18]["value"] = json!({ "type": "string", "value": "••••••" });
        nodes[19]["value"] = json!({ "type": "string", "value": "not an address" });
        nodes[20]["value"] = json!({ "type": "string", "value": "M" });
        nodes
    }

    #[test]
    fn an_outline_says_what_a_page_shows() {
        let mut fields = HashMap::new();
        fields.insert(
            21,
            Field {
                kind: Some("text".into()),
                placeholder: Some("Your name".into()),
                password: false,
                unsure: false,
            },
        );
        fields.insert(
            22,
            Field { kind: Some("password".into()), placeholder: None, password: true, unsure: false },
        );
        fields.insert(
            23,
            Field { kind: Some("email".into()), placeholder: None, password: false, unsure: false },
        );
        let text = outline(canned(), fields);
        let expected = r#"- banner [e1]:
  - navigation "Main" [e2]:
    - link "Home" [e3] -> /
    - link "Elsewhere" [e4] -> https://other.test/a?b=1
- main [e5]:
  - heading "Shop": level 1
  - text: Everything on one page.
  - form "Order" [e6]:
    - textbox "Name" [e7]: "Ann", placeholder "Your name", required
    - password field "Password" [e8]
    - textbox "Email" [e9]: type email, "not an address", invalid, focused
    - choice list "Size" [e10]: "M" chosen
      - option "S"
      - option "M": chosen
    - checkbox "Gift wrap" [e11]: not checked
    - button "Order" [e12]: disabled
  - table "Prices" [e13]:
    - row: Item | Price
    - row: Tea | 3"#;
        assert_eq!(text, expected, "\n{text}");
    }

    #[test]
    fn a_password_is_never_written_even_unlooked_at() {
        // No field details at all: the value of a textbox is not written,
        // and one of bullets is a password field.
        let text = outline(canned(), HashMap::new());
        assert!(text.contains("password field \"Password\" [e8]\n"), "{text}");
        assert!(!text.contains("••"), "{text}");
        assert!(!text.contains("Ann"), "{text}");
        // A field once a password keeps its value hidden whatever it says now.
        let mut nodes = canned();
        nodes[18]["value"] = json!({ "type": "string", "value": "hunter2" });
        let mut fields = HashMap::new();
        fields.insert(
            22,
            Field { kind: Some("text".into()), placeholder: None, password: true, unsure: false },
        );
        let text = outline(nodes, fields);
        assert!(!text.contains("hunter2"), "{text}");
        // Nothing else is said of it either (not how long its value is).
        assert!(text.contains("\n    - password field \"Password\" [e8]\n"), "{text}");
    }

    #[test]
    fn a_value_is_written_only_when_octet_knows_it_is_no_password() {
        let input = |kind: &str| json!({ "node": { "localName": "input", "attributes": ["type", kind, "placeholder", "Your name"] } });
        let none = HashSet::new();
        let switched: HashSet<i64> = [21].into_iter().collect();
        // Known: a text field never a password field.
        let known = Field::from_description(21, Some(&input("text")), Some(&none));
        assert!(!known.password && !known.unsure);
        assert!(value_may_be_written("textbox", Some(&known)));
        // A field a script switched from a password field to plain text.
        let was = Field::from_description(21, Some(&input("text")), Some(&switched));
        assert!(was.password);
        assert!(!value_may_be_written("textbox", Some(&was)));
        // The record of fields that were password fields could not be read:
        // no value of the document's fields, though each is described.
        let unread = Field::from_description(21, Some(&input("text")), None);
        assert!(unread.unsure && !unread.password);
        assert_eq!(unread.placeholder.as_deref(), Some("Your name"));
        for role in ["textbox", "searchbox", "combobox", "spinbutton"] {
            assert!(!value_may_be_written(role, Some(&unread)), "{role}");
        }
        // The field could not be described.
        let undescribed = Field::from_description(21, None, Some(&none));
        assert!(undescribed.unsure);
        assert!(!value_may_be_written("textbox", Some(&undescribed)));
        // Not looked at: a text box's value is not written; a number's is.
        assert!(!value_may_be_written("textbox", None));
        assert!(!value_may_be_written("combobox", None));
        assert!(value_may_be_written("spinbutton", None));

        // In the outline: the fields are there, with their names and
        // references, and without their values.
        let unsure = |backend: i64| {
            Field::from_description(
                backend,
                Some(&json!({ "node": { "localName": "input", "attributes": ["type", "text"] } })),
                None,
            )
        };
        let fields: HashMap<i64, Field> =
            [21, 22, 23].into_iter().map(|backend| (backend, unsure(backend))).collect();
        let mut nodes = canned();
        nodes[18]["value"] = json!({ "type": "string", "value": "hunter2" });
        let text = outline(nodes, fields);
        assert!(text.contains("\n    - textbox \"Name\" [e7]: required\n"), "{text}");
        assert!(text.contains("\n    - textbox \"Password\" [e8]\n"), "{text}");
        assert!(text.contains("\n    - textbox \"Email\" [e9]: invalid, focused\n"), "{text}");
        assert!(
            !text.contains("Ann") && !text.contains("hunter2") && !text.contains("not an address"),
            "{text}"
        );
        // One field that could not be described, the others known.
        let mut fields = HashMap::new();
        fields.insert(21, Field::from_description(21, None, Some(&none)));
        fields.insert(23, Field::from_description(23, Some(&input("email")), Some(&none)));
        let text = outline(canned(), fields);
        assert!(!text.contains("Ann"), "{text}");
        assert!(text.contains("\"not an address\""), "{text}");
        // The bullets are still the last net.
        assert!(text.contains("password field \"Password\" [e8]\n"), "{text}");
    }

    #[test]
    fn text_runs_join_but_blocks_stay_apart() {
        let nodes = vec![
            json!({ "nodeId": "1", "role": { "value": "RootWebArea" }, "name": { "value": "" }, "childIds": ["2", "4", "6"] }),
            node(2, "generic", "", &[3], json!([])),
            text(3, "First line"),
            node(4, "generic", "", &[5], json!([])),
            text(5, "Second line"),
            node(6, "paragraph", "", &[7, 8, 9], json!([])),
            text(7, "One"),
            node(8, "LineBreak", "\n", &[], json!([])),
            text(9, "Two"),
        ];
        assert_eq!(
            outline(nodes, HashMap::new()),
            "- text: First line\n- text: Second line\n- text: One\n- text: Two"
        );
    }

    #[test]
    fn a_long_outline_is_cut_at_a_line_with_a_way_on() {
        let lines: Vec<(String, Option<u64>)> =
            (0..100).map(|at| (format!("- text: line {at:03}"), Some(at / 10 + 1))).collect();
        let (kept, left) = fit(&lines, 0, 700);
        assert!(left > 0);
        let note = kept.last().unwrap();
        assert!(note.starts_with(&format!("{left} more lines are left out.")), "{note}");
        assert!(note.contains("[e"), "{note}");
        let written: usize = kept.iter().map(|line| line.chars().count() + 1).sum();
        assert!(written <= 700, "{written}");
        assert_eq!(kept.len() - 1 + left, 100);
        let (all, none) = fit(&lines, 0, 1_000_000);
        assert_eq!((all.len(), none), (100, 0));
    }

    #[test]
    fn references_are_read_however_written() {
        assert_eq!(parse_reference("e12"), Some(12));
        assert_eq!(parse_reference("[e12]"), Some(12));
        assert_eq!(parse_reference(" E7 "), Some(7));
        assert_eq!(parse_reference("12"), Some(12));
        assert_eq!(parse_reference("e0"), None);
        assert_eq!(parse_reference("button"), None);
    }

    #[test]
    fn addresses_of_links_are_written_short_on_the_same_site() {
        assert_eq!(short_address("http://127.0.0.1:5000/a/b?c#d", "http://127.0.0.1:5000/x"), "/a/b?c#d");
        assert_eq!(
            short_address("http://127.0.0.1:5001/a", "http://127.0.0.1:5000/x"),
            "http://127.0.0.1:5001/a"
        );
        assert_eq!(short_address("mailto:a@b.test", "http://127.0.0.1:5000/x"), "mailto:a@b.test");
        assert!(
            short_address(&format!("https://other.test/{}", "x".repeat(300)), "http://a.test/")
                .chars()
                .count()
                <= 101
        );
    }
}
