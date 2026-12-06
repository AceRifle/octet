import { createElement } from "react";
import { renderToString } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { PermissionControl } from "../components/RunStrip";
import { footerParts, permissionChip, type FooterState } from "./composerbar";
import { PERMISSIONS } from "./format";
import {
  branchTitle,
  ISOLATIONS,
  permissionControl,
  permissionRows,
  RUN_ON,
  stripContents,
  stripMenu,
  threadBranch,
  WORKSPACE,
  type StripInput,
  type StripPlace,
} from "./runstrip";

const HERE: StripInput = {
  here: "This PC",
  machines: [
    { id: "server", name: "Server", away: null },
    { id: "laptop", name: "Laptop", away: "off" },
  ],
  runsOn: null,
  offersRunsOn: true,
  isolation: "auto",
  noProject: false,
  keepsWorking: "It keeps working when this PC is off.",
};

const rows = (input: StripInput) =>
  stripMenu(input)?.groups.map((group) => [group.label, group.items.map((item) => `${item.label}${item.selected ? " ✓" : ""}${item.disabled ? " (away)" : ""}`)]);

describe("the strip's menu", () => {
  it("has Run on (this computer and each Connect computer) and Workspace", () => {
    expect(rows(HERE)).toEqual([
      [RUN_ON, ["This PC ✓", "Server", "Laptop (away)"]],
      [WORKSPACE, ["The project folder", "Its own copy", "Decide for me ✓"]],
    ]);
    expect(stripMenu(HERE)).toMatchObject({ label: "This PC · Decide for me", icon: "scale", warn: false });
  });

  it("describes each row, for the row that is hovered", () => {
    const menu = stripMenu(HERE)!;
    expect(menu.groups[0]!.items.map((item) => item.about)).toEqual([null, HERE.keepsWorking, "off"]);
    expect(menu.groups[1]!.items.map((item) => item.about)).toEqual(ISOLATIONS.map((entry) => entry.about));
  });

  it("names the computer chosen, and warns when it is away", () => {
    expect(stripMenu({ ...HERE, runsOn: "server", isolation: "copy" })).toMatchObject({
      label: "Server · Its own copy",
      icon: "computer",
      warn: false,
    });
    const away = stripMenu({ ...HERE, runsOn: "laptop" })!;
    expect(away.warn).toBe(true);
    // The computer chosen can still be chosen again; the others that are away cannot.
    expect(away.groups[0]!.items.find((item) => item.key === "laptop")).toMatchObject({ selected: true, disabled: false });
  });

  it("has no workspace for a thread without a project folder", () => {
    expect(rows({ ...HERE, noProject: true })).toEqual([[RUN_ON, ["This PC ✓", "Server", "Laptop (away)"]]]);
    expect(stripMenu({ ...HERE, noProject: true })?.label).toBe("This PC");
  });

  it("is the workspace alone without other computers", () => {
    const alone = { ...HERE, machines: [], offersRunsOn: false };
    expect(rows(alone)).toEqual([[WORKSPACE, ["The project folder", "Its own copy", "Decide for me ✓"]]]);
    expect(stripMenu({ ...alone, isolation: "folder" })).toMatchObject({ label: "The project folder", icon: "folder" });
    expect(stripMenu({ ...alone, noProject: true })).toBeNull();
  });
});

const NEW: StripPlace = { started: false, noAccount: false, reading: false, readOnly: false, narrow: false };
const STARTED: StripPlace = { ...NEW, started: true };

describe("what the strip holds", () => {
  it("a new thread: its choices and the permission mode at the right end (no branch badge)", () => {
    expect(stripContents(NEW)).toEqual({ shown: true, choices: true, branch: false, permission: "choose", compact: false });
  });

  it("a started thread: the permission mode alone (no branch badge)", () => {
    expect(stripContents(STARTED)).toEqual({ shown: true, choices: false, branch: false, permission: "choose", compact: false });
  });

  it("never shows a branch badge in the bottom-right strip", () => {
    for (const place of [
      NEW,
      STARTED,
      { ...NEW, narrow: true },
      { ...STARTED, narrow: true },
      { ...STARTED, readOnly: true },
      { ...NEW, reading: true },
    ]) {
      expect(stripContents(place).branch).toBe(false);
    }
  });

  it("a started thread in its own copy says the copy's branch; in the folder, the folder's", () => {
    const copy = { workspace: { branch: "octet/fix-login" } };
    expect(threadBranch(copy)).toEqual({ copy: "octet/fix-login" });
    expect(branchTitle("octet/fix-login", true)).toBe("It works in its own copy, on the branch octet/fix-login");
    expect(threadBranch({ workspace: null })).toBe("folder");
    expect(threadBranch({})).toBe("folder");
    expect(branchTitle("main", false)).toBe("The project folder is on the branch main");
  });

  it("a started thread without git, or without a project: the permission mode alone", () => {
    // (The branch is asked of the folder; a folder not in git has none, so nothing is drawn for it.)
    expect(threadBranch({ no_project: true })).toBeNull();
    expect(stripContents(STARTED).permission).toBe("choose");
  });

  it("a started thread on another computer: the same, until only Connect's copy of it is read", () => {
    expect(stripContents(STARTED)).toMatchObject({ shown: true, permission: "choose" });
    expect(stripContents({ ...STARTED, reading: true })).toMatchObject({ shown: false, permission: null });
    // A new thread for a computer read from Connect's copy keeps its choices, but no mode to change.
    expect(stripContents({ ...NEW, reading: true })).toMatchObject({ shown: true, choices: true, permission: null });
  });

  it("a read-only thread: Read-only as plain text, with the title the chip had", () => {
    expect(stripContents({ ...STARTED, readOnly: true }).permission).toBe("read-only");
    expect(permissionControl("ask", "read-only")).toEqual({
      label: "Read-only",
      title: permissionChip("ask", true).title,
      ariaLabel: permissionChip("ask", true).title,
      set: false,
      warn: false,
    });
  });

  it("the narrow layout: the strip stays; a new thread's full strip has the mode's mark alone", () => {
    expect(stripContents({ ...NEW, narrow: true })).toEqual({ shown: true, choices: true, branch: false, permission: "choose", compact: true });
    expect(stripContents({ ...STARTED, narrow: true })).toMatchObject({ shown: true, choices: false, branch: false, compact: false });
    expect(stripContents({ ...STARTED, narrow: true, readOnly: true })).toMatchObject({ permission: "read-only", compact: false });
  });

  it("no account: no strip, as before", () => {
    expect(stripContents({ ...NEW, noAccount: true }).shown).toBe(false);
    expect(stripContents({ ...STARTED, noAccount: true }).shown).toBe(false);
  });
});

describe("the permission control", () => {
  it("names the mode, says Permissions as its tooltip, and marks a mode that is not the usual one", () => {
    expect(permissionControl("ask", "choose")).toEqual({
      label: "Ask every time",
      title: "Permissions",
      ariaLabel: "Permissions: Ask every time",
      set: false,
      warn: false,
    });
    expect(permissionControl("plan", "choose")).toMatchObject({ label: "Plan first", set: true, warn: false });
    expect(permissionControl("accept_edits", "choose")).toMatchObject({ set: true, warn: false });
    expect(permissionControl("full_auto", "choose")).toMatchObject({ label: "Full auto", set: true, warn: true });
  });

  it("has a row per mode, in the order and words the model control's permissions have, the chosen one checked", () => {
    const rows = permissionRows("plan");
    expect(rows.map((row) => [row.label, row.about])).toEqual(PERMISSIONS.map((entry) => [entry.label, entry.about]));
    expect(rows.filter((row) => row.selected).map((row) => row.mode)).toEqual(["plan"]);
  });

  it("draws the mark and the name with no caret; in a full strip the mark alone", () => {
    const html = renderToString(createElement(PermissionControl, { mode: "full_auto", permission: "choose", compact: false }));
    expect(html).toContain('title="Permissions"');
    expect(html).toContain('aria-label="Permissions: Full auto"');
    expect(html).toContain("cc-set");
    expect(html).toContain("cc-warn");
    expect(html).toContain(">Full auto<");
    expect(html).not.toContain("cc-caret");
    const compact = renderToString(createElement(PermissionControl, { mode: "ask", permission: "choose", compact: true }));
    expect(compact).toContain('aria-label="Permissions: Ask every time"');
    expect(compact).not.toContain(">Ask every time<");
    expect(compact).not.toContain("cc-set");
  });

  it("is plain text for a read-only thread: nothing to click", () => {
    const html = renderToString(createElement(PermissionControl, { mode: "ask", permission: "read-only", compact: false }));
    expect(html).toContain(">Read-only<");
    expect(html).toContain("cc-static");
    expect(html).not.toContain("<button");
  });
});

describe("the footer beside the strip", () => {
  const FOOT: FooterState = {
    thread: true,
    busy: false,
    hasText: false,
    attachments: 0,
    reading: false,
    noAccount: false,
    takesFiles: true,
    canVoice: false,
    away: null,
    notThere: null,
    sending: false,
    preparing: false,
    connected: true,
    enterSteers: false,
    permission: "full_auto",
    readOnly: false,
    permissionInStrip: false,
  };
  const chipWith = (place: StripPlace, state: Partial<FooterState>) =>
    footerParts({ ...FOOT, ...state, reading: place.reading, permissionInStrip: stripContents(place).permission !== null }).permission;

  it("has no chip where the strip has the control, for a new and a started thread, in either layout", () => {
    for (const place of [NEW, STARTED, { ...NEW, narrow: true }, { ...STARTED, narrow: true }]) {
      expect(chipWith(place, {})).toBe(false);
      expect(chipWith(place, { readOnly: true })).toBe(false);
    }
  });

  it("would have the chip back where the strip has no control and the thread can be changed", () => {
    expect(footerParts({ ...FOOT, permissionInStrip: false }).permission).toBe(true);
    // Read from Connect's copy: neither the strip nor the footer has it, as before.
    expect(chipWith({ ...STARTED, reading: true }, {})).toBe(false);
  });
});
