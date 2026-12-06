// What is on screen, as a stack, and what Back does: the arrow in a top bar,
// the phone's Back button and Escape in a browser all go through here.
//
// On a narrow screen (`narrow.ts`) one thing is on screen at a time: the
// list; over it a thread (or the start of a new one); over that the changes
// or the browser of the thread, and the terminal, full screen. Settings, the automations and the projects
// lie over whatever was there; in Settings, one page lies over the list of
// its pages; a project's page lies over the list of projects. Back closes an open dialog or menu first, else it takes away
// what is on top; on the list it leaves the app (a phone's app goes to the
// background and stays as it is).
//
// On a wide screen the list and the thread are both there: Back closes a
// pane, a project's page, Settings, the automations or the projects, else it leaves.

/** One layer of what is on screen. */
export type Screen =
  | "list"
  | "thread"
  | "changes"
  | "browser"
  | "terminal"
  | "settings"
  | "settings-page"
  | "automations"
  | "projects"
  | "project-page";

/** What the page has open right now. */
export interface OnScreen {
  /** One thing at a time (the phone layout). */
  narrow: boolean;
  view: "chat" | "settings" | "automations" | "projects";
  /** Narrow: the thread (or the start of a new one) is over the list. */
  threadOpen: boolean;
  /** The changes of the thread on screen are open. */
  reviewing: boolean;
  /** The browser pane of the thread on screen is open (in the place of the changes: one or the other). */
  browser?: boolean;
  /** The terminals of the thread on screen are open. */
  terminal: boolean;
  /** Narrow, in Settings: one page is open over the list of pages. */
  settingsPage: boolean;
  /** In the projects: one project's page is open over the list of them. */
  projectPage?: boolean;
}

/** What one press of Back does. */
export type Step =
  /** Close the dialog or menu that is open (nothing else happens). */
  | "close"
  | "close-terminal"
  | "close-changes"
  | "close-browser"
  /** From a page of Settings to the list of its pages. */
  | "settings-pages"
  | "close-settings"
  | "close-automations"
  /** From a project's page to the list of projects. */
  | "projects-list"
  | "close-projects"
  /** From a thread to the list. */
  | "list"
  /** The app goes to the background. */
  | "leave";

/** What is on screen, from the bottom up: the last one is what the person sees. */
export function screens(on: OnScreen): Screen[] {
  const stack: Screen[] = ["list"];
  const thread = on.narrow ? on.threadOpen : true;
  if (on.narrow && on.threadOpen) stack.push("thread");
  // The changes and the terminal belong to the thread on screen (on a wide screen it is always there).
  if (on.view === "chat" && thread) {
    if (on.reviewing) stack.push("changes");
    else if (on.browser === true) stack.push("browser");
    if (on.terminal) stack.push("terminal");
  }
  if (on.view === "settings") {
    stack.push("settings");
    if (on.narrow && on.settingsPage) stack.push("settings-page");
  } else if (on.view === "automations") {
    stack.push("automations");
  } else if (on.view === "projects") {
    stack.push("projects");
    if (on.projectPage === true) stack.push("project-page");
  }
  return stack;
}

/** What Back does now. `overlay`: a dialog or a menu is open. */
export function backStep(on: OnScreen, overlay: boolean): Step {
  if (overlay) return "close";
  const top = screens(on).at(-1)!;
  switch (top) {
    case "terminal":
      return "close-terminal";
    case "changes":
      return "close-changes";
    case "browser":
      return "close-browser";
    case "settings-page":
      return "settings-pages";
    case "settings":
      return "close-settings";
    case "automations":
      return "close-automations";
    case "project-page":
      return "projects-list";
    case "projects":
      return "close-projects";
    case "thread":
      return "list";
    case "list":
      return "leave";
  }
}
