# Octet Guide

Full user manual, setup instructions, reference, and known limitations for Octet.

> **Overview:** [README.md](../README.md)

Octet runs Claude, GPT, Gemini and other coding AIs side by side. You connect
them the way you already pay for them: a **subscription** (Octet then drives
the vendor's own program, such as Claude Code or Codex) or an **API key**
(Octet then talks to the model itself). On top of that you get several
accounts per service, any number of chats ("threads") working at once, a
message queue with steering, a private copy of the project per thread with
review and undo, sub-agents on any service, work that
starts by itself on a schedule, and Model Profiles that keep a task going
across models and accounts while you are away.

- **Windows:** a desktop app, and the same thing in a terminal (`octet`).
- **macOS:** a desktop app (`Octet.app` / `.dmg`), and the same thing in a
  terminal (`octet`). Built and tested on GitHub Actions; not yet run on a
  physical Mac.
- **Linux:** terminal only. A Linux server can also be the meeting point
  for your other computers, and run threads for them
  ([Octet Connect](#octet-connect)). GitHub builds the Linux program and
  runs its automated tests on every push; nobody has run it on a real
  Linux server yet.
- **Android & iOS:** a phone app, a window into your Octet Connect: your
  threads, with dictation, while the work runs on your computers
  ([The phone app](#the-phone-app-android)). Android is tried in a virtual
  phone only; iOS is compiled unsigned for the iOS Simulator on CI (installing
  on a physical iPhone requires Xcode on a Mac or TestFlight, and iOS does not
  offer Android-style APK self-updates or persistent background notification
  services).

> For what has and has not been tried with real AI programs and accounts,
> see [Which services work, and how sure we are](#which-services-work-and-how-sure-we-are)
> and [Known limitations](#known-limitations).

## Which services work, and how sure we are

| Service | How you connect | Status |
|---|---|---|
| Claude (Claude Code) | subscription sign-in | tried with the real program |
| ChatGPT (Codex) | subscription sign-in | tried with the real program |
| Gemini (Antigravity) | subscription sign-in | run over ACP (`agy acp`) where its program has that, the old way otherwise; tested against a stand-in, its ACP mode tried with the real program only as far as its first answer, not yet with a signed-in account |
| Cursor | subscription sign-in | tested against a stand-in, not yet tried with the real program |
| OpenCode | subscription sign-in | tested against a stand-in, not yet tried with the real program |
| GitHub Copilot | subscription sign-in | tested against a stand-in, not yet tried with the real program |
| Kimi Code | subscription sign-in | tested against a stand-in, not yet tried with the real program |
| Grok | subscription sign-in | tested against a stand-in, not yet tried with the real program |
| Kiro | subscription sign-in | tested against a stand-in, not yet tried with the real program |
| Cline | subscription sign-in | tested against a stand-in, not yet tried with the real program |
| Kilo Code | subscription sign-in | tested against a stand-in, not yet tried with the real program |
| Hermes | subscription sign-in | tested against a stand-in, not yet tried with the real program |
| Factory Droid | subscription sign-in | tested against a stand-in, not yet tried with the real program |
| Mistral Vibe | subscription sign-in | tested against a stand-in, not yet tried with the real program |
| Pi | subscription sign-in | tested against a stand-in, not yet tried with the real program |
| Anthropic API | API key | tested against a stand-in, not yet tried with a real key |
| OpenAI API | API key | tested against a stand-in, not yet tried with a real key |
| Gemini API | API key | tested against a stand-in, not yet tried with a real key |
| xAI API | API key | tested against a stand-in, not yet tried with a real key |
| Moonshot (Kimi) API | API key | tested against a stand-in, not yet tried with a real key |
| OpenRouter | API key | tested against a stand-in, not yet tried with a real key |
| Other (any OpenAI-compatible address) | API key and the address | tested against a stand-in, not yet tried with a real key |

"Tested against a stand-in" means: the automated tests run Octet against a
small program that behaves the way the vendor's documentation says the real
one does. It shows that Octet's side works; it cannot show that the real
program or service behaves as documented. If one of these does not work for
you, please say so at <https://github.com/AceRifle/octet/issues>.

## Getting started on Windows (the app)

1. **Download** `Octet-Setup.exe` from the
   [latest release](https://github.com/AceRifle/octet/releases/latest) and
   double-click it. Windows may say it does not know the publisher: choose
   *More info → Run anyway*. Octet installs itself (no questions, no
   administrator rights), opens, and is in the Start menu from then on. The
   downloaded file can be deleted.
2. **Connect an account** — see [Accounts](#accounts). For a subscription
   the vendor's own program is needed: for Claude Code, Codex and
   Antigravity, Octet offers to install it with the maker's own installer when it is missing
   ([Installing the AI programs](#installing-the-ai-programs)); for an API
   key you only need the key.
3. **Start:** choose a project folder (or *No project folder*, for just a
   conversation), type what you want done, press Enter.

The app also installs the `octet` command, so everything below about the
terminal works on the same computer, on the same threads.

## Getting started in a terminal (Linux, or Windows without the app)

**A server with a user of its own for Octet** (Linux), before the steps
below:

```text
sudo adduser --disabled-password --gecos "" octet
sudo loginctl enable-linger octet
sudo -iu octet
```

- The first line makes the user.
- The second lets the system keep that user's services running without
  anybody logged in, so that Octet and Connect start with the computer.
- The third gives you a shell as that user. Everything below is typed
  there.

1. **Download** the file for your computer from the
   [latest release](https://github.com/AceRifle/octet/releases/latest):
   `octet-x86_64-unknown-linux-gnu` (Linux) or
   `octet-x86_64-pc-windows-msvc.exe` (Windows).
   Neither needs anything installed beside it. The Linux file uses only
   the system's own C and C++ libraries (glibc, libgcc and libstdc++,
   which every Ubuntu has); it is built on Ubuntu 22.04, so it runs on
   that or a newer one. The Windows file uses only Windows' own parts (no
   Visual C++ runtime). Every release checks this before it is published
   ([Releases](#releases)).
2. **Set it up** — run the downloaded file once, in a terminal:

   ```text
   chmod +x octet-* && ./octet-x86_64-unknown-linux-gnu install --add-to-path   (Linux)
   .\octet-x86_64-pc-windows-msvc.exe install --add-to-path      (Windows)
   ```

   Then open a new terminal. The downloaded file can be deleted.

   Or let a small script do steps 1 and 2 (it downloads the newest release
   to a temporary folder, runs the same set-up and removes the download):

   ```text
   curl -fsSL https://raw.githubusercontent.com/AceRifle/octet/main/install.sh | sh    (Linux)
   irm https://raw.githubusercontent.com/AceRifle/octet/main/install.ps1 | iex         (Windows PowerShell)
   ```

   `OCTET_VERSION` (for example `v1.0.0`) picks one release instead of the
   newest.

   Then **open a new shell** (for the user above: `exit`, then
   `sudo -iu octet` again) before typing `octet`: only a new shell finds
   it.
3. **Connect an account**, for example:

   ```text
   octet account add claude
   octet account add codex
   octet account add openai-api
   ```

   Nothing else needs installing first: no Node, no npm. When Claude Code,
   Codex or Antigravity is not on the computer yet, `octet account add claude` (or
   `codex`, `antigravity`) offers to install it with its maker's own installer, shows the
   command and where it comes from, and asks *Install it now? [Y/n]*.
   Enter installs it and then signs in, in one go. From a script, add
   `--install` to answer yes in advance
   ([Installing the AI programs](#installing-the-ai-programs)). On a
   server you are not sitting at, add `--device` as well (see
   [Accounts](#accounts)).

4. **Start:** go to a project folder and type `octet`.

## Accounts

**Signing in with a subscription.** Octet uses the vendor's own program for
this, so that program must be on the computer:
[Claude Code](https://claude.com/claude-code) for Claude,
[Codex](https://developers.openai.com/codex/cli) for ChatGPT,
[Antigravity](https://antigravity.google) for Gemini, and likewise the
Cursor, OpenCode, GitHub Copilot, Kimi Code, Grok, Kiro, Cline, Kilo Code,
Hermes, Factory Droid, Mistral Vibe and Pi command-line programs.
When Claude Code, Codex or Antigravity is missing, Octet installs it with
its maker's own installer after asking; for the others it names the maker's install
page ([Installing the AI programs](#installing-the-ai-programs)). Then press *Sign in* in
the app (*Settings → Accounts*; the less common programs are under *More
programs*) or run `octet account add <name>` with one of `claude`, `codex`,
`antigravity`, `cursor`, `opencode`, `copilot`, `kimi`, `grok`, `kiro`,
`cline`, `kilo`, `hermes`, `droid`, `vibe`, `pi`. Your
browser opens on the vendor's normal page; approve the sign-in there. It is
always the vendor's sign-in: Octet never sees your password or the login
token.

For Claude Code, Codex and Antigravity Octet follows the vendor's sign-in
program itself and shows, in the sign-in dialog, what it asks of you: the
page's address in case no browser opened, and a box for a code where the
page ends by showing one. For Claude Code that is when you sign in
somewhere else. For Antigravity at the computer itself there is no code
at all: Octet asks Antigravity to sign in with Google, your browser opens
Google's page, you approve there, Antigravity receives the answer itself,
and the dialog says *Signed in.* and closes (Octet sees nothing but, at
most, the page's address, offered in case no browser opened). When
Antigravity cannot do that (no browser can be opened, or an older
Antigravity), the dialog says why in one line and turns into the way with
a code: Octet runs Antigravity's own sign-in, `agy acp --login`, your
browser opens Google's page, and the page you land on shows a code (paste
it, or that page's whole address, into the box). Signing Antigravity in
from another device, or on another computer of your Connect, is always
the way with a code. The way without a code rests on how another app
drives Antigravity and has not yet been tried with the real Antigravity
([What only you can try](#what-only-you-can-try)). For the other programs (Cursor, OpenCode, GitHub Copilot,
Kimi Code, Grok, Kiro, Cline, Kilo Code, Hermes, Factory Droid, Mistral Vibe, Pi) the vendor's own sign-in program runs in a terminal
inside the dialog and talks to you there. When it has gone through, the
dialog says *Signed in.* and closes by itself; when it ends without
signing in, what it said stays above, with *Try again*, and closing the
dialog stops it. No console window opens. *Show ‹name›'s own sign-in
screen instead*, at the bottom of a followed sign-in, runs Claude Code's,
Codex's or Antigravity's own sign-in screen in that terminal too, should
the followed way not work for you; in a terminal, `octet account add
<name> --terminal` does it there.

Antigravity, Cursor, OpenCode, GitHub Copilot, Grok, Kiro, Cline,
Kilo Code, Hermes, Factory Droid, Mistral Vibe and Pi have one sign-in for
the whole computer. Once that has its account, *Settings → Accounts*
offers *Sign in again* for it, which signs the computer in again and keeps
the account (for when the program's sign-in has run out). For the
programs that sign in in the dialog's terminal, while the program is still
signed in the terminal says it is connected already, the dialog's last
line reads *It ended without signing in. What it said is above.*, and
nothing changes.

**When a sign-in has run out.** The account says *Signed out.* with *Sign
in again* (on the usage card, in *Settings → Usage* and on the account in
*Settings → Accounts*). *Sign in again* signs **that same account** in
again: it keeps its name, its threads and its place in your settings, and
no second account appears. When it is done Octet says *Signed in again*
and reads the account's limits. If you signed in as somebody else, the
account is theirs from then on, and the dialog stays to say so. In a
terminal, `octet account sign-in <name>` does the same (with `--device`
for a computer you are not at). *Sign in* and *Add another* still add an
account; if its address is already the name of one, it is named with its
plan, for example `me@example.com (max)`, not with a number.

**Staying signed in.** Each AI program renews its own sign-in while it
runs; Octet never holds or renews a login itself. What Octet does is stay
out of the way: it never cuts a program off while it may be renewing.
When a check, a model list or a thread's program is done, Octet closes the
program's input and lets it end by itself (it gets 5 seconds; 20 when
Octet had stopped waiting for its answer), and only then ends what is
still there. A renewal cut off half-way can lose a sign-in, so this holds
for every program: Claude Code, Codex, Antigravity and the others.

**Signing in on another device** (`octet account add claude --device`, or
*Sign in on another device instead* in the app): nothing is opened on this
computer. Claude Code gives a page to open anywhere, which shows a code to
paste back; Codex gives a page and a code to enter there. This is for a
computer you are not sitting at. Octet passes the address and the code
along and keeps neither.

**Adding an API key.** In the app: *Settings → Accounts → API keys*, choose
the service and paste the key. In a terminal: `octet account add` with one
of `anthropic-api`, `openai-api`, `gemini-api`, `xai-api`, `moonshot-api`,
`openrouter`, or `compatible` (any service that speaks OpenAI's format;
give its address with `--base-url`). Octet checks the key by asking the
service for its list of models, then keeps it in the system's key store:
the Windows Credential Manager, or on Linux a file only you can read inside
`.octet`. The key is never written to Octet's database or its logs.
`--key-stdin` reads the key from a script instead of asking for it.

**Several accounts.** *Add another* (or `octet account add` again, with
`--label work`) connects a second account. This works for Claude, Codex,
Kimi Code and every API-key service. Antigravity, Cursor, OpenCode, GitHub
Copilot, Grok, Kiro, Cline, Kilo Code, Hermes, Factory Droid, Mistral Vibe
and Pi keep one sign-in for the whole computer, so Octet can
connect only one account of each. (Antigravity keeps its sign-in in the
system's own key store, under its own name; Octet does not move it into a
folder of its own, which would mean pretending to Antigravity that it runs
somewhere else, so it stays one Antigravity account per computer.) Two
or more Codex accounts on one computer
[share their conversations](#codex-accounts-share-their-conversations), so a
thread that moves between them carries on in the same Codex conversation.

**Pausing.** `octet account pause <name>` (or `/account pause <name>`, or
*Set aside* on the account in the app) sets an account aside: Octet stops using it until you
resume it, and threads working on it carry on with the next one where they
can. It is also the way to try failover without using up anything real.

**On several computers** ([Octet Connect](#octet-connect)). An API key you
add on one of your computers reaches the others by itself, sealed on the
way. A subscription sign-in never does: each computer signs in itself, and
Octet only tells your other computers *which* subscriptions it has, so that
the missing ones can be signed in there with one press. See
[Subscriptions: each computer signs in itself](#subscriptions-each-computer-signs-in-itself).

### Installing the AI programs

Octet installs **Claude Code, Codex and Antigravity** itself when they
are missing, with **their makers' own installers**, and only after you
said yes to a question that shows the command. It installs no other
program: for Cursor, OpenCode, GitHub Copilot, Kimi Code, Grok, Kiro,
Cline, Kilo Code, Hermes, Factory Droid, Mistral Vibe and Pi it says
*Not installed* and links to the maker's page (*How to install*), and
`octet account list` prints that page.

**In the app**, *Settings → Accounts* shows *Not installed* under a
missing Claude Code, Codex or Antigravity, and **Install** in place of
*Sign in*. The model picker, and a sign-in started for the missing
program, lead to the same place. The question:

| | Claude Code | Codex | Antigravity |
|---|---|---|---|
| Command (Linux, macOS) | `curl -fsSL https://claude.ai/install.sh \| bash` | `curl -fsSL https://chatgpt.com/codex/install.sh \| sh` | `curl -fsSL https://antigravity.google/cli/install.sh \| bash` |
| Command (Windows) | `irm https://claude.ai/install.ps1 \| iex` | `powershell -ExecutionPolicy ByPass -c "irm https://chatgpt.com/codex/install.ps1 \| iex"` | `irm https://antigravity.google/cli/install.ps1 \| iex` |
| Lands in | `~/.local/bin` / `%USERPROFILE%\.local\bin` | `~/.local/bin` / `%LOCALAPPDATA%\Programs\OpenAI\Codex\bin` | `~/.local/bin` / `%LOCALAPPDATA%\agy\bin` |
| Also changes | nothing | your shell's profile (Linux) / your user Path (Windows), when the folder is not there yet | your shell's profile: it adds the folder to PATH and removes or updates old `agy` and `antigravity` aliases there |

with "It is Anthropic's own installer, fetched from …" (or OpenAI's, or
Google's) and "It lands in … and needs no administrator rights.".
Antigravity's installer has never been run by Octet for real yet (see
[What only you can try](#what-only-you-can-try)).

**What Octet does after the yes.** The command is shown as the maker
documents it, but Octet does not run it as a pipe. It does the same in
two steps:

1. It fetches the script itself, over HTTPS, from the maker's address
   above. It follows a redirect only to the maker's own hosts (Claude
   Code: `claude.ai`, `downloads.claude.ai`; Codex: `chatgpt.com`,
   `releases.openai.com`; Antigravity: `antigravity.google` alone, whose
   address answers without a redirect), at most 1 MB, within 60 seconds,
   with no cookie or account. The script is kept in a file in Octet's own
   folder (`installers`) and refused when it is not a whole script (a web
   page, data, empty).
2. It runs that file (`bash` for Claude Code and Antigravity, `sh` for
   Codex, Windows PowerShell for all three on Windows), with no window
   and nothing on its input, for at most 10 minutes, and removes the file
   afterwards. Codex's installer is told not to ask its own questions
   (`CODEX_NON_INTERACTIVE=1`); Google's asks none.

Octet hosts no copy of any of the scripts or programs and changes nothing
of them; the version installed is the newest the maker has out, chosen by
the maker's installer. Afterwards Octet finds the program at once (it
looks in the folder the installer uses, even before your PATH has it),
reads its version, and *Sign in* comes back. The programs update
themselves later as after a manual install, and Octet's *Update* button
uses Claude Code's and Codex's own `claude update` / `codex update`.
Antigravity updates itself and has no *Update* button: its version is
read once, with `agy --version`, for the sentence that ends the install.

While it runs, the panel under the program shows what the installer
prints, with **Stop**, which ends it with everything it started. It ends
with "Installed Codex ‹version›." or with what went wrong and **Try
again**: for example "The install did not work (it ended with code 2).
What it printed is above.", or on Linux "The install was ended by the
system (code 137), most likely because this computer ran out of memory.
Claude Code needs about 512 MB of free memory to install.". A refusal
before anything runs is one line in the question, with *Try again*: "Octet
could not fetch Codex's installer from …: it did not answer.", "Codex is
being installed already.", "Claude Code is being updated. Try again when
that has finished.", or "Claude Code's installer needs `bash`, which was
not found on this computer.".

**For another computer of your Connect**, *Settings → Connect →
Computers* lists each computer's Claude Code and Codex with their version
(and *Update to ‹version›*, see [Updates](#updates)), and a missing
Claude Code, Codex or Antigravity with **Install**. The question names
the computer, the installer runs there, and its output comes to your
panel. This needs a device that may do everything, on a computer set to
`everything`, with Octet 1.5.0 or newer there (for Antigravity, Octet
1.6.0 or newer there: 1.5.0 links to Google's page instead).

**In a terminal**, `octet account add claude` (or `codex`, or
`antigravity`) on a computer without the program prints the same facts
and asks:

```text
Claude Code is not installed on this computer. Octet can install it with Anthropic's own installer:

  curl -fsSL https://claude.ai/install.sh | bash

It is fetched from https://claude.ai/install.sh and run on this computer, without administrator rights. Claude Code lands in ~/.local/bin.
Install it now? [Y/n]
```

Enter (or `y`) installs it, shows the installer's lines indented, says
"Installed Claude Code ‹version›." and goes on to sign in; Ctrl+C stops
the install. `n` adds nothing. `--install` answers yes in advance; run
from a script without it, nothing is fetched and the command says to add
`--install`. `octet account list` shows a missing program as "not
installed: install it and sign in with: octet account add codex" (or the
maker's page), and `octet connect setup` ends with that command for a
missing Claude Code or Codex.

## Updates

Octet keeps itself up to date automatically by default. Every running Octet
checks GitHub for a newer signed release every few hours, verifies the
signature against Octet's release key, and installs the new version side by
side:

- **On a headless server** (such as an Ubuntu server running Connect), Octet
  restarts its background engine and Connect hub onto the new version by
  itself once no short transfer or install is under way. Running threads and
  terminals are never interrupted.
- **On a computer with the desktop app**, Octet installs the new version in
  the background and never closes an open window out from under you. The app
  offers a one-click *Restart now* bar (and *Restart into ‹version›* in
  *Settings → Updates*); if you close the app later, the background engine
  switches over on its own.
- **Switching automatic updates off:** *Settings → Updates → Update Octet
  automatically* or `octet settings auto-update off` (synced across your
  Connect computers).

You can also check or update any computer on demand: in the app via the update
bar or *Settings → Updates*, or in a terminal with `/update` or `octet update`.

**Updating your other computers through Connect.** *Settings → Updates* lists
your other Connect computers under *Other computers*, with each computer's
running Octet version, status, a per-computer *Update* / *Restart* button,
*Check all*, and *Update all*. The same inline *Update* button also appears
under each computer in *Settings → Connect → Computers* (including on the phone
app). From a terminal: `octet --on <computer> update` (or `--check`). Older
computers from before this feature show a plain line asking you to run
`octet update` on that computer once; after that they update automatically and
from Settings. A device paired with `--look` can check versions but cannot
trigger updates.

The phone app is updated differently: through your Connect (once the computer
running Connect updates). See
[Updates of the phone app](#updates-of-the-phone-app).

**The AI programs.** *Settings → Accounts* shows the version of Claude Code
and of Codex beside their names (Octet asks the program itself, for
example `claude --version`). Every few hours Octet asks each maker's own
page which version is the newest (the maker's release page, or npm's
list for an npm install; with no account and no key). When a newer one is out and Octet knows how
the program was installed here, a small *Update to ‹version›* button
appears; it asks once ("Update Claude Code? This runs: `claude update`")
and then runs that command: `claude update` for Claude Code's own
installer, `npm install -g …@latest` for an npm install, `winget upgrade`
or `brew upgrade` for those. Its output shows in a small panel under the
program, which ends with a tick and *Updated to ‹version›.* or a red mark
and what went wrong. For any other kind of install there is no button,
only the versions. The program must not be in use: while a thread of it
works the button is greyed and says why; threads that only wait are put
to rest first (the question says so) and wake on your next message, in the
same conversation. When the app opens and a newer version is known, one
notice in the corner says so, with an *Update* button, once per version.
Nothing is ever updated without that press unless you switch on *Update AI
programs automatically after 24 hours* (`auto_update_providers`), right
under *Look for new versions of the AI programs* in *Settings → General*.
It is off by default; when on, Octet waits 24 hours after a release is
first seen and updates the program automatically only when no threads of
that program are working. `octet account list` ends with the same versions
("The AI programs:"). The switch *Look for new versions of the AI
programs* in *Settings → General* (`octet settings provider-updates off`)
stops the looking, the buttons and the notice.

**Another computer's programs** (new in 1.5.0; fleet view in 1.9.3).
*Settings → Updates* has an *AI programs* section that lists Claude Code
and Codex across this computer and your joined Connect computers in one
place, with *Check all* and *Update all (N)* buttons (each still asks once
with the vendor's exact command and skips computers whose threads are
working). *Settings → Connect → Computers* also shows, under each computer
that has 1.5.0, the version of its Claude Code and Codex, and *Update to
‹version›* when a newer one is out there and that computer's switch is on.
The question is the same, naming the computer ("Update Claude Code on
Server?"), the update runs on that computer, and its output comes to the
same kind of panel under the program. This needs a device that may do
everything, on a computer set to `everything`; a device that may only look
sees neither the versions nor the buttons. The notice in the corner is
still only for the computer the app runs on.

Antigravity and the five untried programs show no version: Octet does
not start them only to ask, and knows no documented command that updates
them. A missing Claude Code, Codex or Antigravity is installed, after asking, as in
[Installing the AI programs](#installing-the-ai-programs). This was
tried with stand-ins only, never with a real update or install; see
[What only you can try](#what-only-you-can-try).

## Removing Octet

In the app: *Settings → Updates → Remove Octet*. On Windows it is also in
the system's own list (*Settings → Apps → Installed apps*). In a terminal:

```text
octet uninstall
```

Threads that are working are stopped and open terminals are closed; then
the program, the `octet` command, the shortcuts and the start-up entry are
taken away. Your chats, accounts and settings stay in the `.octet` folder
in your home folder, so installing Octet again picks up where you left
off. To delete those as well, tick the box in the app or add
`--everything`: that also removes the stored keys and the threads' own
copies of your projects (what was committed there stays in the project, on
its branch; what was not is lost).

The browser Octet downloaded for the threads is removed either way;
browsers installed on the computer are not touched. The sign-ins the
browser kept for projects, and the files pages downloaded, stay unless
you remove everything.

On a computer that runs [Octet Connect](#octet-connect), removing Octet
also stops Connect, no longer starts it with the computer, and switches
off what Octet had switched on in Tailscale. With `--everything` its list
of devices and its keys go too, and every device has to join again.
When Connect is published at a name of your own, removing Octet also
unpublishes it: the tunnel stops, and Octet's copy of Cloudflare's program
and its files (`.octet/connect/cloudflare/`) are deleted. The tunnel and
the DNS record stay in your Cloudflare account, doing nothing, because
Octet no longer holds a sign-in that could remove them; Octet says their
names and where to delete them
([Reaching Connect without Tailscale](#reaching-connect-without-tailscale)).

## The app

- **Top:** on Windows the window has no title bar of Windows' own: the
  app's top bars are the window's bar. Drag the window by any of them (the
  list's top, the thread's header, the top of Settings and Automations); a
  double click on one maximizes it or brings it back. Minimize, maximize
  (*Restore* when maximized) and close are the three buttons at the top
  right, as in Windows' own title bar; close does what it always did.
- **Left:** your threads, one card each: the project (a two-letter mark in
  that project's colour, and its name) with the time, or what the thread
  is doing (*Working*, *Approval*, *Waiting · 14:05*, *Failed*, *Done*);
  the title, in bold until you have looked; and the branch it works on,
  its [pull request](#the-pull-request-of-a-thread) and the mark of the
  AI program it uses (its name shows when you point at it). The
  thread that changed last is on top. *Show*, the first small button beside
  the search, arranges them *By project* instead (under a heading per
  project folder, with *No project* last, collapse/expand all buttons for
  project headings, and dragging a thread onto a project heading to move
  it there), chooses whose threads are listed
  once you have [another computer](#octet-connect), and has *Bring in a
  chat…*. Threads waiting for your permission or answer stay in a sticky
  *Needs you* panel above the list. Helpers a thread started appear under
  it, a step in. Pinned
  threads stay at the top; archived ones are folded away under *Archived*
  at the bottom. Above the list: search (Ctrl+Shift+F), *New thread in a
  folder…*, *New thread* (Ctrl+N), and a *to look at* count for threads
  that finished or need you since you last looked. At its foot: Settings,
  Automations and Usage (the chart, which opens a small card with every
  account's limits, see [Finding and keeping](#finding-and-keeping)). The
  button at its top left, or Ctrl+B, hides the
  list; the same button in the thread's header, or Ctrl+B again, brings it
  back.
- **Middle:** the thread's page. Its header says where the thread belongs:
  the project (a click opens its folder), or *No project*, then the title.
  A click on the title opens the thread's menu (the same one as a
  right-click on its card; *Rename thread* is in it). At the right are
  four small icons, each showing or hiding a pane: the details, the
  terminals, the browser and the changes (with the number of changed files
  on its corner); pointing at one says which. Under it the
  conversation, in one column: your messages at the right, the AI's
  answers as plain text, with a copy button under each. File paths in
  messages — including cited inline-code paths, even outside folders
  already added as Octet projects — are clickable links that open the
  file. The work of a turn
  (commands, file changes, what it thought) is folded under one line,
  *Worked for 2m 14s* (or the number of steps when the time is not known);
  it stays open while the AI works, when it asks something, and when
  something in it failed. Click the line to open or close it. Selecting
  text in a message offers *Quote* (to paste it as a quote into the message
  box), *Dictate reply* (to quote it and start dictating right away), and
  *Ask side question* (to open a side question beside the thread on
  its own model — with an optional default model and effort in Settings —
  reading the thread's history without changing the thread;
  `/btw` opens one too). When the AI
  needs your permission, the question stays in sight, with *Allow*, *Allow
  for this thread* and *Deny*. When an account is signed out, a *Sign in
  again* card appears right in the thread while messages sent meanwhile
  wait, and the thread carries on once signed in.
- **Details:** a card beside the conversation (over it, when the window is
  narrow) with the rest of what there is to know about the thread: the
  computer and the folder it works in (a click opens the folder), where it
  works (*Its own copy*, *The project folder*), the automation that started
  it, its branch, *Commit…* (with a small menu for *Push*, *Pull request…*
  and *Merge…*, each of which opens *Changes* at that step), its pull
  request, its changes, its sub-agents, the AI's own task list (Claude's
  todos or Codex's plan when the AI uses one), extra context folders, and
  *About this thread*: standing
  notes about how the thread runs on this computer, such as Antigravity's
  "runs the old way here", folded until you open them (a dot on the
  details icon says there are notes you have not read). At its foot,
  *Context*: a thin bar that fills as the AI's memory is used, with "used /
  most" beside it (for example *61k / 200k*). Beside the conversation it
  stays open until you close it, and the window remembers that.
- **Bottom:** the message box, a rounded card. Enter sends (the round
  arrow button does the same). While the AI is working, the round *Stop*
  button ends the running answer, and once you type, the send button
  becomes *Queue* (the message waits and is sent when the current step is
  done; Enter) or *Steer* (it is pushed into the running work right away;
  Ctrl+Enter). A Ctrl-click on that button does the other one; *Enter
  steers* in *Settings → General* swaps the two keys (synced across your
  Connect devices); pointing at the button says which key does what. Type `/` for skills and
  commands; the paperclip at the left attaches files; the microphone
  writes down what you say ([Dictation](#dictation)). A very large paste
  goes with the message as a file instead ([Attachments](#attachments)).
  At the right of the card's foot are the model, the chip for what the AI
  may do without asking (only when it is not *Ask every time*), the *…*
  menu, the microphone, and *Stop* and *Send*. The *…* menu holds *Put
  message aside*, *Free up memory* (with how full the memory is, for
  example *61% full*) and the language for dictation. Ctrl+Shift+S, or
  *Put message aside*, puts the message you are typing **aside**, with its
  files, so you can send something else first; *1 message put aside* above
  the box brings it back (into an empty box, or after asking, swapping it
  with what the box has). There is one per thread, it stays while you look
  at other threads (not after closing the window), and it is never sent by
  itself.
- **The model picker:** the model in the box's foot is a small button
  with the program's mark and the model's name (a Model Profile's name in
  front of it, and an account's initials when you chose one of several).
  It opens one panel: at the left a column with *Model Profiles*, each AI
  program, and for a program with several accounts *Automatic* (Octet
  picks the account) and each account by its initials; then a search
  (*Search models...*), a line that says what the entry is (*Claude Code ·
  Subscription · Personal*, *Anthropic API · API key · paid per use*,
  *Automatic · Octet picks the account*), the models (star any model with
  `★` to pin it to your favorites; *Untried* marks one
  not yet tried with the real program), and at the right the effort and
  options such as Fast mode. A thread that runs on an API key has a muted
  *API* after the effort on the button in the box, and pointing at it says
  *Paid per use with your API key* (or *Subscription*). At its foot are
  *Manage accounts…* and the four
  [permission modes](#what-the-ai-may-do-without-asking). The arrow keys,
  Enter and Escape work in it; Ctrl+1 to 9 jump to a program.
- **A new thread** has a strip under the box: at the left one menu with
  *Run on* (this computer, or another of your computers in
  [Octet Connect](#octet-connect)) and *Workspace* (*The project folder*,
  *Its own copy* or *Decide for me*), then the project folder (or *No
  project folder*), and at the right the folder's branch
  ([Starting a thread](#starting-a-thread)).
- **Changes:** what the thread changed, with *Commit*, *Push*, *Pull
  request* and *Merge*; a choice above the files shows one step instead of
  the whole thread ([below](#reviewing-changes-commit-merge-pull-request)).
- **Command palette** (Ctrl+K): type a few letters of any thread — on any
  of your computers, those you opened last first — or of something the app
  offers (a new thread, the panes, *Stop*, *Free up the AI's memory*, *New
  conversation here…*, pin, fork, archive, the pages of Settings), then
  the arrows and Enter; Escape closes it. A device that may only look is
  offered nothing that changes a thread.
- **Keyboard shortcuts and sound:** `Ctrl+Tab` cycles through recently used
  threads, `Ctrl+F` finds text in the open thread (as well as searching
  Settings or finding on a browser page), and shortcuts jump between
  previous and next turns, jump back to your last message, cycle reasoning
  effort, and *Send and go to next thread* right after sending. Every
  shortcut can be changed or unassigned in *Settings → General → Keyboard
  shortcuts*. A soft sound plays when a thread finishes and can be turned
  off in *Settings → General*.
- **Terminal** (or Ctrl+`): your own terminal in the folder the thread
  works in, below the conversation — PowerShell on Windows — for running
  things yourself. A thread can have several, one tab each. Like threads,
  they run in the background: closing the window or updating Octet leaves
  them running, and what they printed is there when you come back. A
  terminal ends when you close its tab, type `exit`, or archive the
  thread. Ctrl+C copies when something is selected and stops the running
  program otherwise; Ctrl+V pastes.
- **Browser** (or Ctrl+'): the thread's own browser, which the AI uses and
  you can watch or take over ([A browser the AI can use](#a-browser-the-ai-can-use)).
- **Automations:** work that Octet starts by itself, on a schedule.
- **Settings** (Ctrl+,) takes the whole window: in place of the thread
  list a column with *Back*, a search, and the sections (the switches,
  dictation (*Voice*), your accounts, usage, Model Profiles, skills and
  working rules, tool servers, agents, linking your computers (*Connect*,
  see [Octet Connect](#octet-connect)), updates, and removing Octet); the
  chosen section at the right. The search (Ctrl+F while Settings is open)
  finds a setting by its name or what it says, and an account, profile,
  skill, agent, command, tool server or computer by its name; choosing a
  result opens its section and marks the row for a moment. *No settings
  found* when nothing matches. *Back* or Escape returns to where you were.
  On the phone, Settings is a list of sections with the search above it.
- **Right-click** shows a menu where there is something to do, and nothing
  anywhere else. In the program on a computer these are the operating
  system's own menus, drawn by Windows as every other program's are (on
  the phone, and on the development page, the app draws the same entries
  itself):
  - on a thread's card in the list, and from a click on the title of a
    thread's page, the thread's menu: *Pin thread*; *Rename thread*, *Mark
    unread*, *Fork thread*, *Continue on…* (with
    [Octet Connect](#octet-connect)); *Copy* ▸ *Path*, *Branch*, *Pull
    request link*, *Thread ID*; *Open* ▸ *Folder*, *Pull request*; *More* ▸
    *Save conversation as a file*, *Project notes*, *Free up memory*, *New
    conversation here…*; *Archive thread*; and *Delete* (in red, see
    [Finding and keeping](#finding-and-keeping)). What cannot be done right now
    is greyed; what waits until the AI has finished says *(wait for the
    AI)*. A thread found by the search that the list does not hold has
    *Open* first;
  - on a project's heading (*By project*) or the project in a thread's
    header: *New thread*, *Copy path*, *Open folder*;
  - in the message box or another field: the system's own *Cut*, *Copy*,
    *Paste*, *Select all*; in a terminal: *Copy*, *Paste*;
  - on selected text: *Copy*; on a link: *Open link*, *Copy link address*;
  - on a picture (one you sent, one waiting in the box, or the enlarged
    view): *Copy full path* and *Open in file viewer* (on this computer),
    *Save image…* and *Copy image*; on another file you sent: *Open*,
    *Reveal in File Explorer*, *Copy path*.

  The Menu key, or Shift+F10, opens the same menu for the thread, heading,
  picture or field that has the keyboard. The web page's own menu (*Save
  as*, *Print*, *Refresh* …) never shows, and its keys (F5, Ctrl+R, Ctrl+P,
  Ctrl+S, Ctrl+U, Ctrl+J, F7) do nothing in the app. *Paste* in the menu
  pastes text only; a picture still goes in with Ctrl+V.
- **Pictures:** a click on a picture you sent enlarges it; the arrow keys,
  or the buttons at its sides, go to the other pictures of that message
  (going round at the ends), its name and place show under it (*name (1/3)*), and
  Escape closes it.

Closing the window stops nothing: threads keep working, and they are there
when you open Octet again — in the app or in the terminal.

Keys in the app:

| Key | Does |
|---|---|
| Enter | send; while the AI works, queue (steer, with *Enter steers* on) |
| Ctrl+Enter | while the AI works, steer (queue, with *Enter steers* on) |
| Shift+Enter | a new line in the message |
| Ctrl+Shift+S | put the message aside, or bring it back |
| Ctrl+K | the command palette |
| Ctrl+Shift+F | the search of the thread list |
| Ctrl+N | a new thread |
| Ctrl+B | hide the thread list, or show it again |
| Menu key, Shift+F10 | the right-click menu of what has the keyboard |
| Ctrl+, | Settings |
| Ctrl+` | the thread's terminals |
| Ctrl+' | the thread's browser |
| Ctrl+M | dictation |
| F6 | with the browser taken over: its address bar |
| Ctrl+F | in a thread: find in the conversation; in Settings: its search; with the browser taken over: find on the page |
| Ctrl+Shift+R | with the browser taken over: hard reload |
| Ctrl+plus, Ctrl+minus, Ctrl+0 | with the browser taken over: zoom in, out, back to 100% |
| Esc | close what is open (the palette, a dialog, Settings); throw a dictation away |

## Working with a thread

### Starting a thread

*New thread* (Ctrl+N, or the pencil above the list) opens an empty page
with the message box. A strip under it says where the thread will run: at
the left one menu with *Run on* (the computer, once there is another
computer in your [Octet Connect](#octet-connect)) and *Workspace* (*The
project folder*, [*Its own copy*](#its-own-copy-of-the-project), or
*Decide for me*: its own copy when another thread works in the same
folder); then the project folder; and at the right that folder's branch.
*New thread in a folder…*, beside it above the list, asks for the folder
first; *New thread*, in the right-click menu of a project's heading,
takes that folder.

**No project folder.** The first entry of the folder choice is *No project
folder*: just a conversation. Octet gives such a thread an empty folder of
its own, in `.octet/chats/`, which is never offered as a project anywhere.
The thread always works in that folder, so *Workspace* is not offered, and
it is listed under *No project*. The folder is not a git repository, so
going back undoes the conversation only, and there is nothing to commit
and no branch. A fork gets an empty folder of its own; nothing is copied.
A computer where no folder was chosen yet and no thread exists starts with
*No project folder*, so someone who only wants to talk need not choose a
folder first; after that the last choice is remembered. It is offered only
where that computer's Octet is 1.2.1 or newer. Archiving such a thread
removes nothing, and Octet has no way to delete a thread for good, so its
folder stays until Octet is removed with everything. The terminal lists
these threads as *No project*; they are started from the app.

### What the AI may do without asking

Each thread has one of four permission modes (in the app at the foot of
the model picker, and as a chip in the message box while it is not *Ask
every time*; F4 or
`/permissions` in the terminal, `--permission` on the command line):

| Mode | The AI may |
|---|---|
| Ask every time (`ask`) | look around; it asks before changing a file or running a command |
| Accept edits (`accept_edits`) | also change files in the project; it still asks before running a command |
| Plan first (`plan`) | look around and present a plan; it cannot change anything yet |
| Full auto (`full_auto`) | change files and run commands without asking |

With a subscription the vendor's program enforces this, with its own
safeguards. With an **API key** Octet runs the AI's tools itself, and these
are its rules:

- Reading inside the project is always allowed. Reading a file outside the
  project is asked about (allowed in Full auto).
- Changing a file inside the project follows the table above. Changing a
  file **outside** the project is asked about, and in Full auto it is
  refused outright. "Inside" is decided on the file's real location, so
  `..` and links do not lead outside unnoticed.
- Running a command is asked about in every mode except Full auto.
- Using a tool of one of your [tool servers](#tool-servers-mcp) is asked
  about like a command.
- Files you attached to a message may be read without asking, wherever
  they are.
- *Allow for this thread* stops the questions for that kind of action for
  the rest of the session.

**Commands are held to the project.** With an API key, a command the AI
runs is started behind walls that the operating system keeps up. It can
read whatever you can read, but it can only change files inside the folder
the thread works in, and in a scratch folder of its own for temporary
files. Whatever the command starts is held the same way. In a thread that
may only look (Plan first, or a read-only helper), commands cannot change
any file at all.

- When a command has to change something elsewhere — installing into a
  shared package cache, for example — the AI can ask for it to run without
  the walls. You are asked, and the question says *not held to the
  project*. In Full auto nobody is asked, so there it is refused; the AI
  tells you what it wanted to do.
- The walls are about changing files. A held command still reaches the
  internet and still reads your files, and inside the project it can change
  anything, build scripts and Git settings included.
- A thread that works directly in your home folder, or on a disk that
  cannot be marked for this, is not held. Linux needs version 6.2 or
  newer. A thread whose commands are not held says so when it starts, and
  its commands then run with your own rights, as in a terminal.

The vendors' own programs (subscriptions) are not held by Octet; they keep
their own safeguards. See [Known limitations](#known-limitations) for the
small print.

### Steering and stopping

While the AI is working you can keep typing: the message waits in the queue
and is sent when the current step is done. Tick **Wait for sub-agents**
(Hard Queue) on a queued message if you want it to wait until any running
sub-agents finish before sending. *Steer* (Ctrl+Enter in the app,
or a Ctrl-click on the round *Queue* button; Ctrl+S or `/steer` in the
terminal) pushes it into the running work right away — with **Fast steer
interrupts running tools** switched on in *Settings → General*, steering
interrupts running tools so your message takes effect immediately. *Stop*
(the round square button in the app, Esc in the terminal, `/stop`) ends the
running answer.
With a Claude Code that can (version 2.1.219 or newer), Stop also empties
Claude Code's own queue of messages steered in that it has not taken yet,
so nothing you sent turns up later on its own; if it still holds some, the
thread says so in one line. On an idle Claude thread whose prompt cache has
expired, a suggestion chip offers to free up memory (`/compact`) before
your next message.

After a stop, an answer that failed, or a restart of Octet, what is still in
the queue is **held**: nothing is sent until you say so. The terminal shows
*held — /resume to go on*; `/resume` sends the queued messages in order, and
so does sending a new message (the queued ones go first). A message that is
still queued can be changed before it goes: `/edit-queued <number> <text>`
(its files stay with it). One that has been sent already cannot be changed,
and Octet says so. A device that may only look can do neither.

In the app a held queue says *Held — not sent* above the messages, with
*Resume*. The pencil beside a queued message turns it into a field: Enter
or the tick saves the change, Escape leaves it as it was. When the engine
refuses (the message went meanwhile), it says so at that message and the
text stays as it was. Both need an engine that knows them; with an older
one the queue looks as before.

### Questions with choices

Sometimes the AI needs you to decide something before it goes on: which
database to use, which of two plans to follow. It can then ask you one to
four questions at once, each with up to nine choices to pick from.

- **Where they come from.** Every thread has Octet's own tool `ask` for it,
  on every program and with an API key too, also a thread that may only
  look. Claude Code's own question with choices (`AskUserQuestion`) is
  shown the same way, in every permission mode, Full auto and Plan first
  included: a question is never answered for you. Codex's own questions
  and Antigravity's (its `ask_question`, which it sends as a form) are
  shown the same way. Antigravity also asks some questions as a request
  for an OK whose choices are the answers (T3 Code tells them by the
  name of the request, which starts with `interaction_`); Octet shows
  these as a question too, in every permission mode, not as an OK with
  *Allow* and *Deny*: you pick one of its choices, and a typed answer is
  not taken (*That question takes one of its choices, not a typed
  answer.*). Two choices with the same name get " (2)", " (3)" after
  the later ones, so that each answer names one. Codex asks its own only in its plan mode, which
  Octet does not start it in yet, so a Codex thread may never ask this
  way; Octet's `ask` works there all the same. The other programs Octet
  drives the same way as Antigravity (Cursor, OpenCode, GitHub Copilot,
  Kimi Code, Grok) get the same handling but were never seen to ask.
- **What is not shown.** A question that asks for a secret (Codex can mark
  one so) is not shown, because your answer would be kept in the thread:
  the program is told you gave no answer, and the thread says so in one
  sentence. A form of another shape than Antigravity's, or a page to
  open, is turned down at once, as T3 Code does: the program goes on
  without it.
- **While it waits.** The thread waits for you (in the list it *needs you*,
  as when it asks for an OK), and you get the alert *Needs your answer*
  with the question's title. In the app the open question sits above the
  message box; afterwards the thread keeps one line with what you answered.
- **Answering.** Pick a choice (or several, where the question says so),
  or type an answer of your own instead. A question you close without an
  answer tells the AI *The person gave no answer. Go on by your own
  judgement.* The first answer counts: one given at the same time from
  another window or device is told the question was answered already. A
  device that may only look cannot answer.
- **When it goes away by itself.** A question still open when the turn
  ends, is stopped, or its AI program stops is closed without an answer,
  and so is one left open when Octet's background worker for the thread
  was restarted. The program that asked hears of it as it does from T3
  Code: Claude Code that the question was cancelled, Antigravity that its
  form, or its request, was cancelled; Codex is sent nothing (stopping its turn ends its
  question). A question of Claude Code's own stays open while Octet's
  engine is restarted (its program is still waiting); one of Octet's own
  `ask` is closed then, as the tool that asked can no longer be answered.
- **In the terminal screen.** The question is shown with its choices
  numbered. Type a choice's number (several numbers with commas between
  them where several may be chosen), or your own words, and press Enter;
  with several questions, one answer at a time. Esc closes it without an
  answer. On the command line a question is taken like a request for an
  OK: `octet run` closes it without an answer (nobody is there to answer),
  `octet send` stops following and says the thread waits for your answer
  (exit code 2).

This needs an engine of 1.7.0 or newer. It has been tried only against the
stand-in AI in the automated tests, never with a real Claude Code
([What only you can try](#what-only-you-can-try)).

### A quiet thread rests

When nobody has used a thread for ten minutes, Octet stops the AI's
program for it, and the next message starts it again on the same
conversation, so that answer takes a moment longer. Background work the
program says it is running (a command it left running), messages waiting
in the thread's queue, and a sub-agent still at work keep it running;
when many threads start at once, half as many as the computer has
processor cores start at a time, and the others follow in turn.

### Going back, and forking

Before each of your messages Octet records the project's files (in git,
without touching your branch or what you have staged). So you can **go back**
to any earlier message: the conversation after it is undone, and the files
are put back as they were — or only the conversation, if you prefer. The
message's text lands in the message box again, to edit and resend. Nothing
is deleted: the files as they were before going back are recorded too.
In the app: *Go back to here* on one of your messages. In the terminal:
`/rewind`, or `octet rewind <thread>`.

**Forking** starts a new thread from that point (or from where the thread
stands now), with the conversation and files up to there, and leaves the
original alone: *Fork from here*, `/fork` (in the desktop app's message box
or the terminal), or `octet fork <thread>`.

Recording files needs the project to be a git repository. Outside git you
can still go back in the conversation.

With **Claude Code**, a **fork of the whole thread** carries on in a copy
of Claude Code's own conversation, so Claude keeps its own memory of
everything (tool results and all), and the thread you forked from keeps
its conversation as it was. **Going back, or forking at a message**, does
so only when you switch it on: `octet settings claude-keeps-memory on`
(in the app: *Settings → General → Claude Code keeps its memory when
going back*, on this computer only). It is off unless you switch it on,
and it is there to be tried, because it rests on an option Claude Code
does not document (`--resume-session-at`). With it on, the next message
carries on in a copy of Claude Code's conversation cut just before the
message you went back to, so Claude remembers everything up to there word
for word and nothing that was undone. **To tell that it worked:** after
going back, ask the AI what it remembers doing last. It must not know the
work that was undone; if it does, switch the setting off again. With it
off, going back and forking at a message work as for every other service:
Claude Code starts a new conversation and is told a summary of what came
before.

When Claude Code cannot carry on in its own conversation (an older
version, a thread from before Octet noted where each message stood, or
Claude Code refusing the copy), it starts a new conversation and is told
a summary, and the thread says once: *Claude Code could not carry on
inside its own conversation from this point, so it starts a new one and
is told what was said.* Either way Claude never remembers what was undone
as far as Octet can see.

### Claude Code: what else Octet uses of it

- **The effort picker** changes Claude Code's effort from its next answer
  without starting it again (and without the moment that takes). When
  Claude Code refuses or does not answer in five seconds, Octet does what
  it did before: the next message starts it again with the new effort.
- **Usage.** After each answer Octet asks the running Claude Code what is
  left of the account's limits and shows it with the account: *5 hour*,
  *weekly*, and a weekly limit of one model under that model's name. This
  is shown only: it never marks an account as used up and never changes
  which account a thread works on (that still comes from what Claude Code
  says when a limit is reached). A Claude Code that does not answer within
  three seconds, refuses or has nothing to show is not asked again; nothing
  is said of it. The only time Octet starts Claude Code just to ask is
  *Check now* on the [usage card](#finding-and-keeping) (or opening it
  with an old reading) for a Claude Code subscription: Claude Code is
  started for nothing else, given 8 seconds to say its limits, and ended;
  no message goes to a model. The real Claude Code (tried with 2.1.339)
  answers within a second, and says at once when nobody is signed in.
  If it does, the account shows its limits and *checked just now*; if it
  does not, the account keeps its old reading and its old age (or *No
  reading yet*), and nothing is said.
- **What it says in the thread.** When Claude Code summarises the earlier
  conversation to make room, the thread says *Claude Code summarised the
  earlier conversation to make room.* and the memory meter shows what is
  left, when Claude Code says. When a model declines to answer and Claude
  Code has another model write the reply, the thread names both.
- **Tools taken away.** Claude Code's tools for waking itself up later
  (`ScheduleWakeup`) and for timed and remote jobs (`CronCreate`,
  `CronDelete`, `CronList`, `RemoteTrigger`) are switched off: Octet cannot
  carry them out. Use [Automations](#automations) for timed work. Its
  question with choices (`AskUserQuestion`) is shown by Octet (see
  [Questions with choices](#questions-with-choices)). Claude Code's own sub-agents
  (`Agent`, `Task`) are left as they are.
- **No updates behind your back.** Octet starts Claude Code with its
  automatic background update switched off (`DISABLE_AUTOUPDATER=1`, from
  Claude Code's own list of settings), so a thread's program does not
  change version while it works. `claude update` still updates it.

### Its own copy of the project

Two threads changing the same folder would overwrite each other. So a
thread can work in **its own copy** of the project, on its own branch (a git
worktree, kept in `.octet/worktrees`). *Workspace*, in the menu of the
strip under a new thread's message box (or `/isolation`, or `--isolation` on `octet run`) chooses
(the *Details* card shows it afterwards):

- **Decide for me** (the default): its own copy when another thread is
  working in the same folder at that moment, otherwise the project folder.
- **The project folder.**
- **Its own copy.**

This is chosen at the thread's first message; an idle thread working in the
project folder can also be promoted later with **Move to its own copy**,
giving it its own git worktree copy even after messages exist. A copy needs
the project to be a git repository with at least one commit.

**A copy that is ready to work in.** A copy holds what git keeps, so files
git ignores (`.env`, installed packages, build output) are not in it. Two
things in the project can change that, on any computer:

- **`.worktreeinclude`** in the project's top folder lists files git
  ignores that every copy needs, one per line (`*` and `?` within a name,
  `**` for any number of folders, `#` starts a remark). They are copied
  from the project folder into each new copy. Nothing outside the project
  is read, links are not followed, and nothing already in the copy is
  overwritten. At most 1 GB or 50 000 files per copy.
- **A set-up command** in `.octet/copy.json`, for example
  `{"setup": "npm ci"}`. It runs in each new copy before the AI starts —
  but only once you have allowed exactly that command for that project on
  that computer: `octet settings allow-setup <folder>`, or *Allow* in the
  app over a new thread (`octet settings forbid-setup <folder>` takes it
  back). The command is read from the commit the copy starts from, never
  from the folder, so the AI cannot write a command that then runs. When
  the command in the project changes, it has to be allowed again. It runs
  through the system's shell, with none of Octet's or the vendors' secrets
  in its surroundings, for ten minutes at most. Its output is one folded
  step in the thread; a command that fails is said there, and the message
  is sent all the same. **The first message waits while it runs** (up to
  ten minutes); the app shows "Getting this thread's copy ready…"
  meanwhile.

Neither of these has been tried with a real project yet, only in the
automated tests.

### Reviewing changes, commit, merge, pull request

*Changes* in the app (or `/diff`, `octet diff <thread>`) shows what the
thread changed. From there, or with the commands of the same names:

- **Commit** everything the thread changed (`/commit <message>`).
- **Push** the thread's branch (`/push`).
- **Pull request**: open one for the thread's branch (`/pr [title]`; needs
  the [GitHub CLI](https://cli.github.com), `gh`).
- **Merge** the work of a thread's own copy into the project folder
  (`/merge`).

**What changed in each step.** A step is one of your messages and the
work on it, up to your next message. `octet diff <thread> --steps` lists
them (number, time, whether anything changed, the message's first line);
`octet diff <thread> --step 2` shows only what changed in your second
message's step (`--step last` for the newest). A step in which nothing
changed says *Nothing changed in step 2.* Steps come from the files Octet
records before each message, so a thread that has no such records (its
project is not in git, it was brought in from elsewhere, or it is a fork)
says so instead. After going back, the steps that were undone are gone.

In the app, *Changes* has the same choice above the files: *Whole thread*
(as before), or one of the steps (number, first line, when; one in which
nothing changed is greyed and says so). Choosing a step shows only its
files and changes. *Commit*, *Push* and *Pull request* still act on
everything the thread changed, and a quiet line says so while a step is
shown. A thread without records shows the reason in one quiet line instead.

These wait until the AI has finished. *Suggest*, beside the commit message
and the pull request's title, has a small model write them for you to edit
(`/commit` and `/pr` without a text do the same); see below. The *Commit…*
row of the thread's *Details* card, and its small menu (*Push*, *Pull
request…*, *Merge…*), open *Changes* at that step; nothing is done from the
card itself.

### The pull request of a thread

In the app, a thread shows the branch it works on and, when that branch
has a pull request on GitHub, the pull request: `#123` in its state's
colour (open, draft, merged or closed) on the thread's card in the list,
and with its state in words in the *Details* card. A click opens it in your
browser; the thread's menu (a click on its title, or a right-click on its
card) has *Open* ▸ *Pull request* and *Copy* ▸ *Pull request link*. The
pull request panel also lists its checks (with *Re-run* for failing
checks, plus *View log* and *Send log to chat* for failing GitHub Actions
checks) and lets you bring review comments straight into the chat.

Octet asks GitHub's own program, the [GitHub CLI](https://cli.github.com)
(`gh`), as you have it installed and signed in: `gh pr view` in the
thread's folder, with no window and nothing typed into it. It asks only
when the repository has a remote and the branch is not the main one
(`main`, `master`, or what the remote calls its default), and never for a
thread without a project. It looks again every 5 minutes while the window
can be seen, when you open the thread, and at once after Octet's own
*Push* or *Pull request*. Pull request details are cached briefly in memory
(30 seconds, cleared after *Push*, *Pull request*, or *Re-run*), GitHub API
fetches use conditional `ETag` (`If-None-Match`) requests so unchanged PRs
do not count against your quota, and if GitHub reports a rate limit Octet
backs off automatically (5 to 15 minutes) instead of retrying. A look that
cannot tell (no network, GitHub answering an error) keeps what was known.
Without `gh`, or with `gh` signed out, nothing is shown, Octet's engine
writes one line in its log saying so, and `gh` is not asked again for 15
minutes. Nothing about a pull request is written to disk; the terminal
screen does not show it.

### Names and suggestions written by a small model

A new thread is named after the first line of your first message, at once.
Once its first answer has come, the smallest model of **the account the
thread is on** (Claude Code's Haiku, for example) writes a better name, of
at most 50 characters, from your message and the start of the answer. If
it takes too long or fails, the first line stays; it is tried once. A name
you gave the thread yourself is never replaced, and sub-agents, threads of
automations and threads brought in from elsewhere keep theirs.

On request the same model suggests a **commit message** (from the thread's
name, the changed files and the changes) or a **pull request's title**
(also from the branch's commit messages). A suggestion only ever lands in
the box, for you to read, edit and send yourself: nothing is committed or
opened by it. With no suggestion, the app says *No suggestion this time*
and you write it as before. The model also writes a description for the
pull request, but it is not shown anywhere yet: only its title is used.

- It is always the thread's own account: never another one, so nothing is
  spent where you did not expect it. An account whose models do not include
  a small one (by its name: `haiku`, `nano`, `mini`, `flash-lite`, `flash`,
  `lite`, `small`, `fast`) is not asked.
- Claude Code is started once for it as `claude -p --input-format text
  --model haiku --output-format json --no-session-persistence
  --strict-mcp-config --settings <file with every hook off> --tools ""`: no
  tools, no hooks, no tool servers, nothing kept. Codex runs `codex exec
  --ephemeral --sandbox read-only --ignore-user-config --ignore-rules … -`
  (Codex has no way to start with no tools at all; read-only is as far as
  it goes). The question (your message, the start of the answer, or the
  changes) goes to either program on its standard input, never on the
  command line, where other users of the computer could see it. An API-key
  account makes one request without tools. Each runs in a folder of its own
  that is removed afterwards, never in your project, and is ended after 20
  seconds.
- These short runs are **not in the usage totals**, and nothing of them is
  in the thread. What is asked and what comes back is not written to any
  log.
- Switch it off with `written-names` (`octet settings written-names off`,
  or *Written names and suggestions* in the app's Settings).

### Attachments

A message can carry files and pictures: the paperclip in the app, pasting a
picture, or dropping files on the window; `/attach <file>` in the terminal
screen (`/attach clear` empties the list); `octet run "task" --attach
<file>` on the command line (repeat it for several files).

- At most 20 files per message. A picture can be at most 10 MB.
- A file that is already on your disk is used where it is; nothing is
  copied. A picture you paste or drop has no file yet, so Octet saves it
  under `attachments/<year-month>/` in its own folder. Only these kinds can
  be saved that way: png, jpg, jpeg, gif, webp, txt, md, pdf, json, csv,
  log — 10 MB at most.
- Every AI is told where the attached files are, so it can open them.
- Pictures are also given *as pictures* to API-key services and to those
  of the other programs that say they take pictures. Codex reads the
  picture file itself. Antigravity over ACP says it takes pictures, so it
  gets them; run the old way it gets the paths only.
- **Claude Code** is never sent a picture itself: each picture goes as a
  line `[Attached image: <path>] Use the Read tool to view it.`, and
  Claude Code opens the file with its own Read tool (also in a thread that
  may only look, and in Plan mode). The path is a copy of the picture in
  the thread's own pictures folder (`threads/<thread>/pictures` in Octet's
  home), and Claude Code is given that one folder to read from, so opening
  a picture never needs your yes.
- A picture larger than 7 MB is not given as a picture: it goes as an
  ordinary file, and a line in the thread says so. By default Octet does
  not shrink pictures; switch on *Resize large pasted images* in Settings
  to scale large pasted images down to at most 2048 px. (Codex, which reads
  the file itself, takes them up to 10 MB.)
- On an API-key account, when the service refuses the pictures (a model
  that cannot see pictures, or pictures it finds too large), Octet says so
  in one line, carries on without them, and the thread keeps working.
- On an API-key account the AI may read the files attached to a message
  without asking, wherever they are.
- A thread on another of your computers gets its files sent there first;
  see [Files for a thread on another computer](#files-for-a-thread-on-another-computer).
- Pasting very large text (32 KB or more) into the app's message box
  attaches it as a text file, `pasted-1.txt` (with its line count shown on
  the chip), instead of filling the message (and the AI's memory). A quiet
  line says so, with *Undo*, which puts the text into the box after all.
  This works on the phone too.
- Pasting an API key or other credential into the app's message box
  replaces it inline with `$secret(...)` and offers to save it to
  [Secrets](#secrets-the-ai-can-use-by-name) or paste it as plain text
  instead (`Ctrl+Shift+V` pastes as plain text directly without the prompt).

None of this has been tried with the real programs or real keys yet.

### Dictation

In the app you can say a message instead of typing it. (On the phone app
your computer writes it down; see
[Dictation on the phone](#dictation-on-the-phone).)

**Dictation is off until you choose where your speech is turned into
text.** The first time you press the microphone, Octet records nothing and
opens Settings → Voice. Under *Transcribe with* you choose one of:

- **This computer.** A speech model you download does the work. Nothing
  you say leaves the computer.
- **A cloud service, with your own API key**: **OpenAI**, **Grok** or
  **OpenRouter**. After you stop talking, Octet sends the recording to
  that service, and the service bills your key. You need an API-key
  account for that service in Octet (Settings → Accounts); a subscription
  is never used for this. OpenRouter also needs a speech model chosen from
  its list. Nothing is saved until you press *Use OpenAI* (or Grok, or
  OpenRouter).

Choosing a place is the permission to listen; there is no separate
question. The choice is kept by the app on this computer. Choosing *Off*
again switches dictation off.

Dictating:

- Press the microphone in the message box, or Ctrl+M, and speak (or select
  text in a message and choose *Dictate reply* to quote it and start
  recording right away). A meter and a clock show that Octet is listening.
  Press again, press `Enter`, or click *Done* when you have finished: a
  moment later the words are in the message box, where the cursor is. If
  transcription fails, a one-click *Retry* button lets you try the
  recording again.
- Esc, or *Throw away*, drops what was said. Nothing is written.
- The words are never sent by themselves. Correct what was misheard, then
  press Enter as usual. What you typed while Octet was writing down is
  kept; the words go in beside it.
- If you moved to another thread meanwhile, the words are added to the
  message you were writing in the thread where you pressed the microphone,
  and a note says so.
- A dictation stops by itself after five minutes and gives you what was
  said so far.
- If Windows itself is not letting apps use the microphone, Octet says
  which Windows setting to switch on.

Languages:

- **Languages you speak** (Settings → Voice) is the list of languages you
  dictate in, five at most. Until you change it, it is your computer's
  languages. With one language on the list, every dictation is in that
  language. With more than one, Octet works the language out from the
  sound each time, and suggests speech models that can do that.
- **The small button left of the microphone** (`EN`, `SV`, or `Auto` when
  Octet works it out each time) fixes one language for a while: click it
  and choose one of your languages, or *Different languages* to go back to
  working it out. *More languages…* opens Settings → Voice. Adding a
  language to your list sets the button back to `Auto`, so the new
  language counts at once.

On this computer:

- With *This computer* chosen and no speech model yet, the microphone
  opens *Set up dictation*, which offers the model Octet recommends for
  your languages. It is downloaded once, from Hugging Face, and stays on
  this computer in `.octet/speech`. No model comes with Octet.
- Settings → Voice shows the suggested models (*Recommended*, *Faster*,
  *More accurate*) and the ones you have downloaded, each with how many
  words in a hundred it gets wrong in your languages and how long 30
  seconds of speech take. *All 58 models* opens the whole list, with a
  search box. You can download, remove, and choose which downloaded model
  is *In use*.
- A recording longer than 30 seconds is cut at pauses and written piece
  by piece, because some models cannot take more than that at once.
- The published Octet needs a processor from about 2013 or later (one
  with AVX2). On an older one Octet says so and asks you to choose a cloud
  service instead. No graphics card is used.

With a cloud service:

- Nothing is sent while you speak. When you stop, the app sends the
  recording straight to the service you chose, and to nobody else. It is
  sent as a sound file made in memory; nothing is written to the disk.
- Every service is told the language when the dictation is in one known
  language (one fixed beside the microphone, or the only one on your
  list). **OpenAI** and **Grok** also get your own words (below).
  **OpenRouter** gets the model you picked, and not your own words. Octet
  asks OpenRouter that nothing is kept, and lists only its models that
  promise that; the settings of your OpenRouter account may allow more.
- Your API key is read from the computer's key store by the app's program
  when it is needed. It never reaches the app's page, Octet's background
  part, the database or a log. An account that has an address of its own
  is not offered: its key is meant for that address.
- Octet does not follow a redirect, so the key and the recording cannot be
  passed on to another address.
- If the service refuses the key, is busy, or cannot be reached, Octet
  says so in a sentence and writes nothing. Throwing a dictation away
  while the service is working drops its answer; the request itself cannot
  be called back.

Also in Settings → Voice:

- **Your own words**: names and terms Octet should recognise, such as the
  names of your projects, one per line. They are handed to speech models
  that take such words (and to OpenAI and Grok), and whatever wrote the
  text, these words are afterwards spelled the way you wrote them
  (`octet` becomes `Octet`).
- **Clean up grammar and spelling** (*Settings → Voice*, off by default,
  synced across Connect): after dictation finishes, asks a fast small model
  on one of your accounts to tidy punctuation, capitalization, and
  technical spelling (falling back to the raw words if it takes over 10
  seconds or adds extra text). When text is tidied, a *Use raw words* link
  appears in the message box so you can revert it in one click.
- **Microphone**: which one to use.
- **Try it**: shows what Octet heard without putting it into any message.
  With a cloud service chosen, the recording goes to that service like any
  other dictation.

Where things go: the sound is kept in memory only until it has been turned
into text, and is never saved. With *This computer* it never leaves the
computer. Neither the sound nor the words ever go through Octet's
background part, into a file or into a log. From the internet Octet
fetches only the speech model you asked for, from a fixed list in which
every file is pinned to one version and checked before it is used (and,
for OpenRouter, the list of its speech models, for which no key is sent).

**Speech models**

Octet's list has 58 models, taken from the catalog of the Handy project
(the same list T3 Code uses). Each entry names one exact version of a file
on Hugging Face and its SHA-256 checksum. A downloaded file is checked
whole against that checksum once; a small note beside it then lets later
uses skip the check as long as the file's size and time of change are the
same. A file that does not match is never loaded.

The list also carries, for every model, how many words in a hundred it
gets wrong in each language and how long 30 seconds of speech take, both
measured by Handy on a reference computer. Octet suggests from those
figures, by the rule T3 Code uses:

- Only models that know all your languages are considered. When Octet has
  to work the language out (more than one language, none fixed), only
  models that can tell languages apart are considered.
- A model that gets 20 words in a hundred or more wrong in one of your
  languages is not suggested.
- **Recommended** is the model with the lowest score among those that need
  at most 5 seconds for 30 seconds of speech. The score is the words wrong
  (across your languages) plus half a point for every second of waiting
  beyond three.
- **Faster** is a model that needs at most four fifths of the recommended
  one's time: the most accurate of those that take 4 seconds or less,
  or the quickest when none does.
- **More accurate** is the most accurate model that beats the recommended
  one and needs at most 10 seconds.

What that gives, from the list as it is now:

| Your languages | Recommended | Also suggested |
|---|---|---|
| English only | Parakeet Unified English 0.6B (731 MB) | Faster: Canary 180M Flash (218 MB) |
| English and Swedish, worked out each time | Parakeet Ultra (740 MB) | — |
| Swedish fixed beside the microphone | Canary 1B v2 (1.1 GB) | Faster: Parakeet Ultra |

Canary 1B v2 cannot tell languages apart, which is why it is only
suggested when one language is fixed.

**Measured on this project's computer**

| Model | Words wrong, English | Words wrong, Swedish | 30 seconds of speech take | Size |
|---|---|---|---|---|
| Parakeet Ultra | 5.1 % | 17.1 % | 2.6 s | 740 MB |
| Canary 1B v2 | 6.0 % | 11.9 % | 4 s | 1.1 GB |
| *before:* `Balanced` (Whisper small) | 7.4 % | 28.3 % | 9.1 s | 190 MB |
| *before:* `Best` (Whisper large v3 turbo) | 6.9 % | 11.2 % | 35 to 50 s | 574 MB |
| *before:* `Swedish, fast` (KB-Whisper) | — | 11.9 % | 4.1 s | 55 MB |
| *before:* `Swedish, balanced` (KB-Whisper) | — | 8.6 % | 18 s | 175 MB |

Measured on one computer (Ryzen 5 7500F, four threads, no graphics card
used) with 12 sentences per language, spoken by real people, from the
FLEURS collection. The count is strict: a number written differently or
another spelling of the same word counts as wrong. So compare the rows
with each other; do not read them as "one word in twenty is wrong". The
figures the app shows are Handy's, measured differently (Parakeet Ultra:
English 4 %, Swedish 13 %), so they do not match this table exactly.

What that means:

- Parakeet Ultra gave the same figures with the language given and with
  the language worked out, for both languages. One model serves someone
  who speaks English and Swedish, without switching.
- It is three to four times as quick as the model the first version
  suggested, and better in both languages.
- For Swedish alone, Canary 1B v2 is more accurate and still quick. The
  Swedish-only KB-Whisper model of the first version was more accurate
  still (8.6 %), but took 18 seconds for 30 seconds of speech and wrote no
  other language. It is not on the list any more.
- Five minutes of speech took Parakeet Ultra 20 to 24 seconds. Canary 1B
  v2 failed on five minutes given in one piece (its text began repeating,
  and it took 4 GB of memory); that is why long recordings are cut at
  pauses.
- Only these two models were measured here. The other 56 are on the list
  with Handy's figures and have not been run by this project, except
  Parakeet Unified English 0.6B, which was downloaded and used once in the
  app.

**Which engines were tried**

- **whisper.cpp** (through the Rust library `whisper-rs`) — the first
  version, now replaced. It built into the one `octet` program, but its
  general models were weak in Swedish, Swedish needed models of its own
  that wrote nothing else, and the accurate ones were slower than speech
  on a processor. Building it also needed libclang.
- **`transcribe-rs` with the Parakeet model (ONNX)** — tried for the first
  version, not chosen. It did not build as published, it wants an extra
  file shipped beside the program, and that Parakeet model was no better
  at Swedish (27.9 % of the words wrong, and once it dropped half a
  sentence). It was the fastest then (a ten-second sentence in under a
  second) and slightly better in English (6.0 %).
- **transcribe.cpp** (through the Rust library `transcribe-cpp`) — what
  Octet uses now, and what T3 Code and Handy use. It builds into the one
  `octet` program with nothing beside it, needs only cmake and a C++
  compiler to build, runs many kinds of model from one list, and with
  Parakeet Ultra it was both quicker and more accurate than anything the
  first version had for someone who speaks two languages.

What has and has not been tried is under
[Known limitations](#known-limitations).

### `/` commands, skills, working rules, memory

- **Skills** are instructions for a kind of work. Octet comes with ten:
  `brainstorm`, `plan`, `tdd`, `debug`, `verify`, `review`, `ship`, `docs`,
  `frontend-design`, `create-skill`. The AI loads one when the work calls
  for it, or you call it yourself: `/debug the login is broken`. Your own
  skills are folders with a `SKILL.md` in `.octet/skills` in your home
  folder, or in a project's `.octet/skills`, `.claude/skills` or
  `.agents/skills`; one with the same name replaces the built-in.
  `/skills` (or *Settings → Skills and rules*, `octet skills <name> off`)
  switches one off.
- **Commands** are markdown files in `.octet/commands` (in your
  home folder or the project), a project's `.claude/commands`, or Codex's
  prompts folder. `/name what you typed` sends the file's text, with
  `$ARGUMENTS` replaced by what you typed. `/init` (studies the project and
  writes its `AGENTS.md`) and `/swarm` (coordinates parallel sub-agents on
  a task) are built in.
- **Changing, removing and adding them in the app.** In *Settings → Skills
  and rules* (skills and commands) and *Settings → Agents*, every skill,
  command and agent of yours or of Octet's has *Edit* (the pencil) and
  *Delete* (the bin), and each list ends with *New skill*, *New command*
  or *New agent*. Editing opens a small form in the row's place: *Name*,
  *Description* (*When to use it* for a skill) and *Instructions*; an
  agent also has its *Model*, *Effort* and *May change files*. A name is
  small letters, digits and hyphens, such as `code-reviewer`. Octet writes
  your own file for it in the `.octet` folder in your home folder (an
  edited one of Octet's own is saved as yours, under the same name, and is
  tagged *Changed*), and keeps what the file says that the form does not
  show. A changed one of Octet's own offers *Back to Octet's own*. Deleting
  one of Octet's own asks first and then hides it from every thread on
  this computer; *Bring back the ones Octet came with*, under the list,
  brings all of a kind back. Nothing is ever written into Octet's program
  folder or into a project: a project's own (*From this project*) are its
  files, changed there. Your own files reach your other computers through
  [Octet Connect](#one-set-of-settings-for-all-your-computers) as before,
  but removing or renaming one of Octet's own is for this computer only:
  your other computers keep it.
- **Working rules** are a short text every AI is given at the start of a
  conversation, six points: understand before changing, keep it simple,
  make small, targeted changes, prove it works, explain in plain language,
  and say plainly what you could not do or check. See them with `octet
  settings rules`, edit them in *Settings → Skills and rules*, or switch
  them off with `octet settings house-rules off`. Since 1.4.0 they no
  longer say anything about sub-agents. Rules you saved yourself are kept
  as they are; the reset in Settings gives you the new ones.
- **Project memory** is a list of notes Octet gives every AI that works on
  the project: `/remember we use pnpm, not npm`, `/memory` to see it. It is
  the file `.octet/memory.md` in the project.
- **Free up memory** (`/compact`): in a very long conversation the AI
  starts afresh and is told the recent part of it. While compaction is
  running, both the app (in the thread, sidebar, and *Details* card) and
  the terminal screen show a live *Compacting…* status just like a running
  turn. On an API-key account
  Octet also does this by itself, by summarising the older part, when the
  conversation nearly fills the model's memory; you can also set an
  auto-compact fullness threshold per subscription program in Settings so
  subscription threads compact automatically too.
- **A new conversation** (`/clear`): the AI starts again in the same thread
  and is told nothing of what was said before (unlike `/compact`). The
  earlier messages stay on screen above a divider, *New conversation from
  here*; the files, the steps, the queue and what was used stay as they
  are. Not while the AI is working. In the app it is also *More* ▸ *New
  conversation here…* in the thread's menu (and the command palette),
  which asks first.

All of this is handed out by Octet itself, so it works the same on every
service. (Antigravity over ACP gets all of it. Run the old way (an older
Antigravity without that mode, or when its ACP start fails), it gets the
rules and the memory but cannot load skills: it cannot be offered Octet's
tools.)

With [Octet Connect](#octet-connect), your own skills, agents and commands
(the ones in the `.octet` folder in your home folder), the working rules
and which skills are switched off are the same on all your computers. A
project's own skills, commands and memory travel with the project, through
Git, as before.

### Hooks

Octet can run a command of yours when something happens. Write them in the
file `hooks.json` in the `.octet` folder in your home folder:

```json
{ "hooks": [ { "on": "thread_finished", "run": "notify-send Octet done" } ] }
```

`on` is one of `thread_finished`, `thread_failed`, `approval_needed`,
`out_of_usage`. The command runs in the thread's project folder and can read
`OCTET_EVENT`, `OCTET_THREAD`, `OCTET_THREAD_TITLE`, `OCTET_PROJECT_DIR` and
`OCTET_TEXT`.

## Finding and keeping

- **Search** looks for words in the titles and messages of all your threads:
  the search box in the app (supporting `"exact phrases"` in quotes and a
  list of recent searches), `/search <words>`, `octet search <words>`
  (`--all` includes archived threads). With [Octet Connect](#octet-connect)
  the app's search box looks on all your computers, and so does
  `octet search <words> --everywhere`; see
  [Reading a computer that is off](#reading-a-computer-that-is-off).
- **Pin** keeps a thread at the top of the list: *Pin thread* in the
  thread's menu in the app (a click on its title, or a right-click on its
  card), `/pin`, `/unpin`,
  `octet pin <thread>`.
- **Save a conversation as a file** (Markdown): *More* ▸ *Save
  conversation as a file* in the thread's menu in the app, `/export [file]`, `octet export <thread> -o <file>`.
- **Archive or delete.** *Archive thread* folds a thread away under
  *Archived* at the bottom of the list, where it can be opened again.
  *Delete*, last in the thread's menu (also for an archived thread),
  removes it for good. The window's own Yes/No question asks first:
  *Delete thread "‹title›"?* — "This permanently clears conversation
  history for this thread.", and, for a thread without a project whose
  own folder holds files, "The files in its own folder are deleted too."
  A thread working in its own copy of the project that no other thread
  uses is asked about once more: "This thread is the only one linked to
  this worktree:", the copy's folder, "Delete the worktree too?" — "Changes
  in it that were not committed are lost." *No* keeps the copy. A working
  thread is stopped first. What goes: the thread's whole record in Octet
  (its conversation, attachments, queue, terminals, browser tabs and
  pictures), its sub-agents' threads, its copies on your other computers,
  a no-project thread's own folder, the copy when you said yes, and
  Octet's own records of its steps in the project's repository. What
  never goes: your project's files, the copy's branch (commits are never
  lost), what was used (the usage totals stay true), the AI program's own
  files of the conversation (in `~/.claude`, `~/.codex` and so on, which
  are not Octet's), and pull requests. If Octet is ended halfway, it
  finishes at its next start. The thread leaves every window and device at
  once; one that was open shows a new thread instead.
- **Bring in a chat.** Octet lists conversations kept on this computer by
  Claude Code, Codex, Cursor, OpenCode, Antigravity, Pi, and T3 Code and
  turns one into a thread, which you can then continue on any model:
  *Bring in a chat…* under *Show* above the app's thread list, `/import`,
  `octet import` (the list) and `octet import <id>`.
- **Usage.** *Settings → Usage* (or `/usage`, `octet usage --days 30`, or
  `octet usage --json` for scripts) shows
  what was used per day, model and account, where each account's limits
  stand now (with pace, such as when a limit will run out at the current
  rate, and a 7-day timeline of resets). Cost is shown only where the service reported one; Octet does
  not guess prices. The short runs that [write thread names and
  suggestions](#names-and-suggestions-written-by-a-small-model) are not in
  these totals.
- **Quick CLI status and lists.** Running a bare command group —
  `octet account`, `octet mcp`, `octet secret`, `octet connect`,
  `octet browser`, `octet engine`, `octet github`, or `octet server` —
  defaults to its `list` or `status` subcommand.
- **The usage card.** The chart button at the foot of the thread list
  opens a small card over the list: per AI program its mark and name, per
  account (named when a program has several) its limits, each with a bar,
  the percent used and *resets in 2h 4m* (pointing at it gives the exact
  time). At the top, how long ago the readings were taken (*checked 5m
  ago*) and *Check now*; at the foot *All usage*, which opens *Settings →
  Usage*. An account with nothing read yet says *No reading yet*; an API
  key *Paid per use*. An account whose sign-in has run out says *Signed
  out.* with *Sign in again*, as soon as it has been asked; one whose
  program gave no reading says *No answer from ‹program› just now. If this
  keeps happening, sign in again.* Its last limits stay under either line,
  and a check never ends with nothing said. A limit whose reset time has passed shows *—* and an
  empty bar instead of an old percent, here and wherever limits are shown.
  Opening the card asks afresh when a reading that can be renewed is more
  than five minutes old; nothing asks in the background. *Settings →
  Usage* and each account in *Settings → Accounts* have the same age and
  *Check now* (an account's own *Check now* only where that account can be
  asked).
  **How the limits are read:** only by asking the AI program itself, on
  this computer, and only for **Codex, Claude Code and Antigravity
  subscriptions**.
  For each such account Octet starts its program for nothing else, asks
  it for the limits, and ends it again; no message goes to a model, so no
  turn runs and nothing is spent. Each account's ask takes about 20
  seconds at most, the program's start included, and all accounts are
  asked at the same time. Codex answers with its limits. Claude Code is
  given 8 seconds to answer (the real one answers within a second). An
  account that answers shows its limits and *checked just now*; one that
  does not keeps its old reading and its old age, and says *No answer
  from ‹program› just now…* under its name. An account that is set aside
  is not asked, and an account whose program is being updated waits for
  the next check. A signed-out account is asked like any other and says
  *Signed out.* as soon as its program has answered (Claude Code says so
  when it starts). When a thread fails because its account is not signed
  in, the account says *Signed out.* from then on too.
  **Antigravity** is asked through its own status line: Octet starts
  Antigravity out of sight in an empty folder of its own, with a setting
  for that start only (Antigravity never saves it) that makes it hand its
  limits to Octet's own program, which writes them into a file in Octet's
  folder for temporary files. Octet takes the four limits from it (*5
  hour* and *weekly* for Gemini, the same two *(other models)*), removes
  the file, and ends Antigravity again. Nothing is typed into it and none
  of its questions is answered; the signed-in address it also hands over
  is never kept. Its account is also asked once after a turn of one of
  its threads, when its last reading is more than ten minutes old (it
  reports nothing during a turn itself). An Antigravity too old for that
  setting is not asked. The other programs and API keys cannot be asked:
  they show what their threads reported, or nothing. While a thread works, its own
  readings also renew the age, at most once a minute when nothing has
  changed (a changed number shows at once). **Octet never reads, copies
  or sends a login to ask**, and never calls a vendor's web address
  itself. The card lists this computer's accounts only, not those of
  your other computers.

## When usage runs out: failover and Model Profiles

**Failover** (off until you switch it on: `/settings failover on`). When the
account a thread is using runs out, the thread carries on with your next
account of the same provider — in the middle of an answer, too.

**Model Profiles** are lists of models, best first. For example:

```text
/profile set coder opus high; codex sol high; gemini flash
```

A thread on `coder` starts on the first row. When that row's accounts have
no usage left it moves to the next row, and so on, without stopping — even
half-way through a task. It only stops when every row and account has run
out, and then tells you (and the desktop shows a notification). Pick a
profile in the model switcher (F2) or with `/profile coder`. Add
`--accounts work,home` to let a profile use only some of your accounts.
Rows can name any connected service, subscription or API key; for an
API-key account "out of usage" means the service says the credit is used
up.

In the app, *Settings → Model Profiles* edits them. Switch on *Return to
primary model after limit reset* on a profile if you want threads that fell
back to a lower row to move back up to the primary model once its limit
resets. *Add a model* adds the
first model that is not in the list yet (greyed once every model is);
two rows with the same model, effort and options are both marked *Already
in the list*, and the profile cannot be saved until one goes. The effort a
row shows is the one it keeps: a model's own default, or, for a model
that has none (the API keys' models), *Default*, which leaves the effort
to the service. A profile saved with repeats (by an older Octet, or from
another computer) loses them by itself: the first of each stays, in its
place.

### Codex accounts share their conversations

With two or more Codex accounts on one computer, a thread that moves from
one to another (failover, a Model Profile, or you choosing the other
account) **carries on in the same Codex conversation**: Codex on the new
account reopens it and knows everything that was said and done, instead of
starting a new conversation that is told a summary. The thread says so in
one line, *Carrying on in the same Codex conversation, now on ‹account›.*,
and an answer that was cut off half-way is sent on without a summary.

What is shared is **the conversations only, never a sign-in**. Each account
keeps its own folder with its login in it (`auth.json`, or the system's key
store), its settings, its model list and its logs; Octet never reads,
moves, copies or links a login. The conversations of all of them are in one
folder of Octet's own, `codex-shared` in Octet's home folder
(`%USERPROFILE%\.octet\codex-shared` on Windows, `~/.octet/codex-shared` on
Linux): each account's `sessions`, `archived_sessions` and
`thread-writer-locks` are links into it (a junction on Windows, which needs
no special rights), and every Codex Octet starts for such an account is
told to keep its databases there too (`-c sqlite_home=…`).

**When.** Only the Codex accounts you signed in to through Octet are joined;
the Codex login you already had before Octet (`~/.codex`) is never touched.
Nothing is joined while there is only one: from the moment there are two,
Octet joins all of them, also accounts from before this version. The first
account's conversations move into the store (a rename on the same disk, so
nothing is copied); a later account's conversations are added to them. An
account joins only while no Codex of its own runs (a thread that is working
on it, or that had it last and is still open, holds it back until that
Codex has stopped). With two or more Codex accounts, `octet account list`
and *Settings → Accounts* say for each either *shares conversations with
your other Codex accounts* or *keeps its conversations apart: …* and why:
it uses your own Codex folder (the login you already had), the only other
one is that login, sharing is switched off, it waits for its Codex to stop,
or something about its folder that Octet leaves alone (a conversation file of the same name as one in the store, a
`sessions` that is a file, or a link that points somewhere else; nothing is
moved then). With only one Codex account nothing is said: it looks as it
always did. A join that was cut off (the computer went off half-way) is
finished, or undone, the next time Octet starts; an account is never left
without its conversations.

**When it does not work.** If Codex on the new account will not reopen the
conversation (an account that is not joined, a Codex that refuses a
conversation another account made, another Codex still writing to it, a
missing file), the thread does what it always did: it says *Could not
reopen the earlier Codex session …*, starts a new conversation and is told
what was said.

**The switch** `codex-shared` (on at first; `octet settings codex-shared
off`, or *Codex accounts share their conversations* in *Settings →
General*) is shared across your Connect computers. Off, no account joins any more and a
thread that moves to another account is told what was said, as before;
accounts that joined already stay joined, and each still carries on in its
own threads.

**Removing an account** takes its links away first, then its folder: the
store and every conversation in it stay, for the other accounts. When the
last account that shared goes, `octet account remove` says where the store
is; remove that folder yourself if you no longer want those conversations.
`octet uninstall` leaves it like everything else you made, unless you ask
for everything to go.

## Carrying on by itself

When a thread stops because there is nothing left to work with, Octet
waits and then carries on by itself: it sends the thread *Carry on from
where you stopped.* (shown as a line from Octet, not as yours), and the AI
picks up where it was. It waits for three things:

- **A limit that resets.** The account ran out and failover had no other
  account (or is off). Octet waits until the time the service gave for the
  reset, plus a few seconds (different for each thread, so that they do not
  all start at once). With failover on, the thread first moves to your next
  account as before; only when every account is out does it wait, for the
  one that resets first.
- **A busy service.** The service said it is overloaded. Octet tries again
  after 30 seconds, then 1, 2 and 4 minutes. A short "too many requests"
  that is not about your usage counts as busy too: it is no reason to move
  to another account.
- **A lost connection.** The service could not be reached. Octet tries the
  connection every 15 seconds and carries on once it works twice in a row;
  after six hours without it, it gives up and tells you.

It never waits for a limit that does not pass by itself (no credit left on
a key, a spending limit), a sign-in problem, a stop you asked for, an
archived thread, or a reset time it would have to guess: only a time the
service itself said is waited for. And it carries on at most **four times**
since your last message; after that it stops and says so. Anything you send
to the thread starts the count again.

While it waits, the thread says so in a line (*Octet will carry on by
itself at 14:05, when the limit of “work” resets.*), the thread list shows
*waiting until 14:05*, and a wait for a limit raises one notification
(*Waiting until 14:05*) instead of *Out of usage*. To carry on at once, type
`/continue` in the thread (an account that is still out refuses it); to stop
waiting, `/cancel-wait`. Stopping the thread, archiving it, removing its
account or switching waiting off also ends the wait, each with a line that
says why. Choosing another account or model for a waiting thread carries on
right away on the new one.

In the app and on the phone, a waiting thread ends with a card instead: what
Octet waits for, when it carries on (*In 12 minutes, at 14:05*, counting
down; or *Waiting for the connection*), *Try 2 of 4* from the second try on,
and two buttons, **Continue now** and **Cancel** (the same as `/continue` and
`/cancel-wait`). When the engine refuses *Continue now*, its reason stays in
the card, which stays too. A device that may only look sees the card without
the buttons. You can still send a message while it waits. In the thread
list (on the phone and for the other computers too) a waiting thread has a
small clock and *waiting until 14:05* or *waiting for the connection*; it
is not shown as failed and is not counted in *to look at*. Octet's own
*Carry on from where you stopped.* is marked *Octet · carried on by itself*,
and a failed turn says *The service is busy* or *The service could not be
reached* instead of a limit. An engine from before this shows none of it.

Two settings, shared by all your computers with Octet Connect (in the app:
*Settings → General*, under *Carry on with the next account*, as *Carry on
by itself after a limit or a lost connection* and *Longest wait*: 6 hours,
24 hours or no limit):

- `wait-for-reset` (on at first): whether Octet waits at all
  (`octet settings wait-for-reset off`).
- `longest-wait` (`24h` at first; `6h`, or `none` for no limit): a reset
  further away than this is not waited for, and the thread says so
  (`octet settings longest-wait 6h`).

The wait is kept with the thread, so it survives the engine stopping: when
the engine starts again after the time, it carries on at once. But the
engine has to be running to carry on. It stays up by itself while a thread
waits; on a computer that is asleep or switched off, nothing happens until
it is back. On a server with [Octet Connect](#octet-connect) the engine is
always up. An `octet run` that ends in a wait says so and exits with code 3
(see [Commands](#commands)).

## Sub-agents

The AI can hand a job to a sub-agent, on any provider: when a separate
session would do part of the work better (a focused search or review, or
work that suits another model or one of the agents), and whenever you ask
for it — in your message ("have the code-reviewer check this on codex", or
by describing the agent in plain words like "use website reviewer to
review") or in instructions you wrote. Small tasks it does itself. Octet
comes with six: `explorer`, `planner`, `code-reviewer`, `security-reviewer`
(these four only read), `debugger` and `test-writer`. `/agents` lists them;
`/agents model code-reviewer gemini flash` chooses the model one runs on.
You can also define *Model router tiers* (`tier/<name>`) so an agent or
task routes to a named tier of models instead of one fixed model. Your own
agents are markdown files in `.octet/agents` or `.claude/agents`; in the
app, *Settings → Agents* changes, removes and adds them, Octet's own
included ([above](#-commands-skills-working-rules-memory)).

- **Smart agent matching & `paths:` file triggers:** An agent file may list
  `paths:` (or `files:` / `globs:`) patterns in its front matter so Octet
  highlights which agents match the files currently changed in the
  repository (`[matches changed files]`) and shows those rules read-only in
  *Settings → Agents* while preserving them on save. When delegating by
  name or description, Octet matches exact names first and otherwise scores
  candidates across names, descriptions, and paths (refusing ambiguous ties
  rather than guessing).
- **Live progress, Helpers pane, and sidebar rollup:** A sub-agent shows up
  in the thread list under the thread that started it, and its parent
  thread shows when helpers (local or remote) are working or waiting for
  your approval even while collapsed. Any thread with helpers also gets a
  **Helpers** overview pane showing every helper's live status, latest
  activity, branch, and quick jump links. Agents can send non-blocking
  progress updates via `notify_user` without stopping their turn, and
  messages sent from one thread to another wait politely in the queue
  whenever you have an active turn or approval open (leaving your typed
  draft untouched) and show a clickable *From thread · ‹title›* card.
- **Cross-machine delegation:** When Octet Connect is active, an AI can
  delegate helper work to another joined computer (`machine` and
  `project_dir` on `delegate`). Each `(thread, machine)` pair asks for your
  approval the first time (unless the thread is in Full auto), resolves
  models and accounts strictly on that remote computer (no logins or tokens
  ever cross machines), and tracks the remote helper in both the sidebar
  and the **Helpers** pane.
- **Watchdog and switching off:** If a helper never starts or stays silent
  for 10 minutes, the parent thread is told once, and a silent turn can be
  force-stopped. `/settings sub-agents off` removes the ability altogether.
  (Before 1.4.0 the AI started one only when asked.)

## Tool servers (MCP)

Tool servers are small programs that give the AI extra abilities, such as
reading your GitHub issues or a database. (The common format for them is
called MCP, the Model Context Protocol.) You list them once in Octet and
every AI can use them. A tool server is either a program on this computer
or an address on the web.

- **Your own** are kept in the file `mcp.json` in the `.octet` folder in
  your home folder. Add one in *Settings → Tool servers*, or:

  ```text
  octet mcp add github --env GITHUB_TOKEN=... -- npx -y @modelcontextprotocol/server-github
  octet mcp add docs --url https://example.com/mcp --header Authorization=...
  ```

  A name can have letters, digits, `-` and `_`, 40 at most; `octet` and
  `octet-mcp` are taken. Adding one under a name that exists replaces it.
- **A project's** are in the file `.mcp.json` in the project folder (the
  format Claude Code uses, so existing files work). A project's entry wins
  over yours of the same name. That file makes Octet start programs the
  *project* chose, not you. So Octet asks first: a project's servers are
  listed but not started until you allow that project once (*Allow for this
  project*, or `octet mcp trust` in its folder). The yes is for the project
  folder: later changes to its `.mcp.json` are not asked about again.
- **Start on demand, or right away.** Stdio tool servers start lazily on
  demand when a thread calls one of their tools — for both vendor CLIs and
  API-key threads — caching their tool list (without any secrets) so the AI
  knows what is available without keeping idle servers running. Switch on
  *Start right away* (`eager`) for a server that should launch as soon as a
  thread starts. Computer Use tools are also omitted from threads
  automatically while Computer Use is switched off.
- **Switch one off** with its switch in the app, or
  `octet mcp disable <name>` (`enable` brings it back).
- **Test one** with *Test*, or `octet mcp test <name>`: Octet starts it,
  asks which tools it offers and tells you, or says in plain words why it
  could not. Only programs can be tested this way, not servers on the web.

`octet mcp list` and `/mcp` show them all with their state.

**On several computers.** With [Octet Connect](#octet-connect) your own
tool servers (the ones in `mcp.json`), with their tokens, are the same on
all your computers, sealed on the way (see
[API keys and tool servers, sealed](#api-keys-and-tool-servers-sealed)).
One that only makes sense here — a program that exists only on this
computer, say — can be kept here: the switch *Only on this computer* on
that tool server in *Settings → Tool servers*, or `octet mcp keep-here
<name>` (`octet mcp share <name>` shares
it again). It is then not sent to your other computers, and one of the
same name from them is not taken here. A project's `.mcp.json` travels
with the project, through Git, and which projects you allowed stays with
each computer.

**Where your tokens go.** A token you give a server (`--env`, `--header`)
is kept in those two files and is never copied into Octet's database or
logs. When the AI's own program (Claude Code, Codex, Cursor and the others)
needs one of your servers that is a program, it starts it *through Octet*:
the token goes from your file straight to the server, and is never put on a
command line or into the other program's settings. For a server on the web
there is no such way round: its headers have to be handed to the AI's
program, which makes the connection — to Claude Code in a private file, to
Codex in its environment, to the other programs over their connection with
Octet.

**Values from your environment.** `${VAR}` and `${VAR:-default}` in an
entry are filled in by Octet from the environment. If a variable is not set,
that server is left out and a line says which variable was missing. Under a
subscription program the environment is the cleaned one Octet starts those
programs with, so the vendors' own API-key variables are not available
there.

**Who gets them.**

- A thread that may only read (the four reading sub-agents) is offered no
  tool servers.
- An API-key account reaches only servers that are programs; a server on
  the web is skipped there, with a line saying so. Each use of a server's
  tool is asked about like a command (except in Full auto).
- Antigravity over ACP is given the servers that are programs; it does not
  say it can reach servers on the web, so those are skipped with a line
  saying so. Run the old way (an older Antigravity, or when its ACP start
  fails; see [Known limitations](#known-limitations)) it cannot be given
  tool servers at all.
- Entries of the older `sse` kind are ignored.
- A server that cannot be started never stops the AI's work: the thread
  carries on without it.
- Switching a server on or off, or allowing a project, reaches a thread
  when its AI program is next started, not in the middle of its work.

**Experimental — on-demand tool loading.** Three opt-in switches under
*Settings → Tool servers* (all off by default, marked experimental) reduce
the number of tool definitions loaded into each prompt up front:

- **Load tools on demand for API-key accounts** (`tool_search_api`): uses
  Anthropic's native Tool Search (`defer_loading`) on supported Claude
  models, falling back automatically to loading all tools up front if a
  model or proxy refuses it. On OpenAI-compatible APIs it offers two small
  search-and-call tools (`octet_find_tools` and `octet_call_tool`) so
  secondary and MCP tools stay out of the prompt until needed, without
  breaking prompt caching or approval cards.
- **Always defer MCP tools in Claude Code** (`claude_tool_search`): passes
  `ENABLE_TOOL_SEARCH=true` to Claude Code so MCP tool schemas load on
  demand from the start rather than only above Claude Code's 10% threshold.
- **On-demand tool gateway for other AI programs** (`mcp_tool_gateway`):
  for Codex, Cursor, OpenCode, and other CLIs that load all MCP tool
  schemas up front, switches Octet's own tools to on-demand search and
  folds non-eager stdio tool servers into a single `octet-mcp` gateway
  (`mcp_search` / `mcp_call`). Eager servers, servers on the web, Claude
  Code, and Antigravity (which natively lazy-loads MCP schemas from disk)
  stay direct.

None of this has been tried with the real programs or real keys yet.

## Automations

An automation is a message Octet sends by itself on a schedule, in a new
thread each time — "every weekday at 9, look at yesterday's commits and
write a summary".

- **Create one** on the *Automations* page of the app, or:

  ```text
  octet automation add --name "Morning summary" --at 09:00 --days mon,tue,wed,thu,fri -- Summarise yesterday's commits
  octet automation add --name "Check the build" --every 2h -- /verify
  ```

- **Schedules:** every so often (`--every 30m`, `2h`, `1d`; at least five
  minutes), at a time of day by this computer's clock (`--at 09:00`),
  on the days you name or every day, or **once** at a chosen date and time
  (`--once`). An automation can start a new thread each time or reuse the
  same thread with a fresh conversation each run, set its own reasoning
  effort, *Follow model family* (so it tracks the newest model in that
  family), or *Pin to one computer* when you use Connect.
- **Gate command and quiet runs:** an optional *Gate command* runs before
  the AI starts — if it exits non-zero, the run is skipped without waking
  the AI. With *Quiet if unchanged* (`OCTET_QUIET`), runs that report
  nothing new stay quiet instead of raising a notification.
- **Power and alerts:** under *Settings → General*, *Only while plugged
  into power* (`keep_awake_on_ac_only`) limits keep-awake to AC power, and
  quick notification presets (*All alerts*, *Only when a thread needs
  you*, *Off*) set your alert preferences in one click.
- **Where a run works:** by default in its own copy of the project when the
  project is a git repository, so your folder is untouched until you merge.
- **What it may do:** *Ask every time* unless you choose otherwise — a run
  then waits for your answer when it wants to change something. Choose Full
  auto for work that must finish by itself.
- **To look at:** a thread that finishes while you are not looking at it is
  marked, and listed under *to look at* in the app and by `octet inbox`.
- **Start Octet when I sign in** (`octet settings start-with-computer on`)
  lets automations run without opening Octet first. Otherwise they run only
  while Octet is running; a run that was missed is caught up once when it
  starts.

If the previous run of an automation is still working when the next is due,
that next run is skipped. `/automations` lists them in the terminal screen.

## Projects

A project is a folder Octet works in. The app's *Projects* page (the folder
button at the foot of the thread list, or Ctrl+K → *Projects*) lists them,
with the projects of your other computers under each computer's name.

- **Name:** give a project a name of your own; it is shown everywhere in
  place of the folder's name. Empty the name (or use the reset button) and
  the folder's name is back.
- **Pin:** pinned projects come first in the project pickers, and in the
  thread list when it is arranged by project.
- **Add project** records a folder before any thread has worked in it.
- **Folder not found:** when a project's folder has been deleted or moved,
  it says so in orange. No new thread can start there; its threads can
  still be opened. If the folder was moved, *Point at folder…* (relocate)
  links the project back to its new location.
- **Move thread** (in the thread's menu) moves a thread to another project.
- **Extra context folders:** you can link additional folders to a project or
  thread (or drop a folder onto the window) so the AI can read them
  alongside the main project folder.
- **Remove project** (on its page, in its menu, or in the picker for a
  folder that is gone) asks first, then deletes the project and its threads
  from Octet. The folder and its files are not touched, unless you tick
  *Also delete the folder and its files* in the question.
- **Also delete the folder and its files** is offered only for a project
  whose folder sits directly in that computer's projects folder (where
  Octet puts clones and copies: `projects` in the home folder, unless you
  chose another). It is never offered for a folder anywhere else, and never
  for a link to another folder. Ticked, the computer the project is on
  deletes the folder for good once the threads are gone: there is no
  recycle bin and no undo, so anything in it that is not saved somewhere
  else is lost. This works for a project on another computer too, from the
  desktop app on this one; you do not have to sign in to that computer. If
  a file is still in use and the folder cannot be deleted whole, the
  project stays in the list and a notice says why, so you can try again.
  The computer the project is on needs Octet 1.9.1 or newer;
  with an older one the box is not there.

A project's page also lists its threads (archived ones folded away). The
page is on the computer itself, in a wide enough window; a phone shows the
names and *Folder not found*, without the page. Projects need an engine of
1.6.0 or newer: with an older one, the app shows folders as before.

### GitHub accounts and a project's repository

Octet can push, fetch and open pull requests for a project as one of your
GitHub accounts. Octet does not sign you in to GitHub itself: an account
is either a login the GitHub program (`gh`) on this computer already has,
or a token you made on GitHub and paste here.

- **Settings → Accounts → GitHub** lists your accounts: each one's name,
  its login, and how it is kept (*from the GitHub program on this
  computer*, or *a token kept by Octet*). *GitHub owner rules* let you map
  a repository owner or organisation to a GitHub account so projects under
  that owner pick the right account automatically. One that can no longer
  be used says *No longer usable*. *Remove* asks first (*Projects that use
  it will push as before, without an account.*).
- **Add** has two ways. *Use a login of the GitHub program* lists the
  logins `gh` already has; each is added with one click (Octet asks `gh`
  for its token each time and never changes `gh`'s logins). *Paste a
  token* takes a name and the token; the token goes straight into this
  computer's password store and is sent only to GitHub. If GitHub refuses
  it, the form says *GitHub did not accept this token.* On a phone the
  token is added on a computer instead (it is then shared with your other
  computers).
- **A project's page**, under *Folder* (for a folder that is a git
  repository): *Repository* shows `owner/name` as a link to its page on
  GitHub, and how Octet knows it (*from the remote origin*, or *set here*;
  *over SSH* when your own SSH key pushes). Without one there are
  *Connect…* (type `owner/name` or paste its address) and *Create on
  GitHub…* (its name, the account, *Private* switched on; Octet asks first,
  *Create sam/shop-site on GitHub? It will be private.*). *GitHub account*
  chooses which account the project acts as, or *The computer's own*.
- **Work to merge** says what GitHub has that the project has not
  (*GitHub has 3 newer commits.*) with *Pull* beside *Push*; *Push* says
  which account it pushes as. A refusal is said in the section.
- **From GitHub…** (on the Projects page, in the project choice of a new
  thread, and beside *Clone from an address…* for another computer) lists
  an account's repositories, newest first, with a search; choosing one
  fetches it as that account. One that is a project there already says
  *Already here* and is just chosen.

All of this needs an engine of 1.6.0 or newer; with an older one none of it
shows. Someone who may only look sees the rows without any buttons. So far
it has been tried only against stand-ins: the app's pretend engine, the
automated tests, and a debug build of the program on a scratch copy,
against a stand-in GitHub on this PC with made-up logins, tokens and
repositories; never with real GitHub
([What only you can try](#what-only-you-can-try)).

### Servers the AI can use without seeing the key

A project can have servers the AI may use: a staging box, a database copy.
The AI asks Octet, Octet asks you, and Octet makes the connection. The AI
never sees the key or its passphrase.

- **What is kept where.** Each server's SSH key is kept by Octet on the
  computer the project is on, in that computer's own key store (on
  Windows its Credential Manager; on Linux a file only you can read), and
  is never sent to your other computers, to Connect or to the AI. A key
  can be locked with a passphrase; a locked key is opened on that
  computer only and closes again when Octet stops, with *Lock now*, or
  after 12 hours without a use. The passphrase is typed into the window
  itself and goes straight to Octet's own program there: it is never kept,
  shown or sent anywhere else.
- **Where a key must be locked.** On Linux (and wherever Octet keeps its
  secrets in files) a server's key always has a passphrase: the AI's own
  commands run as you and could otherwise read the file. On Windows a key
  may go without one; it then sits in the Credential Manager, which any
  program of yours (the AI's commands too) could read if it set out to.
  A passphrase is the safer choice there as well.
- **A project's page** has *Servers* after *Work to merge*: each server's
  name, `user@host` (with the port when it is not 22), its note, and its
  state: *Ready*, *Locked* (with *Unlock*), *Never used yet*, or *Its
  identity changed* (with *Forget its identity*, asked first). Its *…*
  menu has *Show the public key* (the line to put into
  `~/.ssh/authorized_keys` of that user on the server, with *Copy*),
  *Change…*, *Lock now* for a locked key that is open, and *Remove*
  (asked first: the key is deleted from that computer; the server itself
  is not touched).
- **Add server…** takes a name, the address, the port (22), the user, a
  note for the AI, and how often to ask (*Every time* or *Once per
  thread*). *Make a new key* (the usual choice) makes one and then shows
  its public key at once; *Use a key I have* takes an Ed25519 or ECDSA key
  file. Octet does not use RSA keys, and does not accept a server that
  identifies itself only with RSA.
  A passphrase is optional behind *Lock it with a passphrase*, except
  where the computer needs one (then the form says so). Servers are added
  and unlocked at the computer itself; on another device the section
  shows the command to type there.
- **What the AI can do:** run a command on one of the project's servers,
  send a file there, fetch a file from it, sync the project workspace to a
  remote directory to offload heavy builds or tests (`server_sync`, which
  packs files safely while skipping `.git`, `.env*`, symlinks, and build
  directories, enforces size and file limits, and keeps your AI login
  strictly on your own computer), and list the project's servers. Each use
  is asked first, every time or once per thread as you chose, also in Full
  auto: the question shows *Run on staging*, the server's `user@host` and
  the command exactly as the AI wrote it, whole. The first time a server is
  reached it also shows the server's fingerprint. *Deny* tells the AI no.
  In the thread a use shows as *Ran on staging* with the command; unfolded,
  how it ended and what it printed.
- **What the AI cannot do:** see or copy the key or the passphrase, add,
  change or unlock a server, use another project's servers, or reach a
  server whose identity changed until you forget the old one.

All of this needs an engine of 1.6.0 or newer; with an older one none of it
shows. Someone who may only look sees the rows without any buttons and
cannot answer the question. So far it has been tried only against
stand-ins: the app's pretend engine, the automated tests, and a debug build
of the program on a scratch copy, against a stand-in SSH server on this PC;
never with a real server
([What only you can try](#what-only-you-can-try)).

### Secrets the AI can use by name

You can keep secrets on a computer (an API token, a database password) for
the AI to use by name. The AI writes `$secret(api-token)` in a command,
Octet asks you, and only that command gets the value. The AI never sees it:
wherever the value stood in what the command printed, the AI reads
`[secret api-token]`.

- **What is kept where.** The values are kept by Octet on the computer they
  were added on, in that computer's own key store (on Windows its
  Credential Manager; on Linux a file only you can read), and are never
  sent to your other computers, to Connect or to the AI. Each computer has
  its own secrets: they are not shared between your computers. With a
  passphrase every value is locked with it; the secrets are opened on that
  computer only and close again when Octet stops, with `octet secret lock`,
  or after 12 hours without a use. The passphrase is never kept, shown or
  sent anywhere else.
- **Where a passphrase is required.** On Linux (and wherever Octet keeps its
  secrets in files) the secrets always have a passphrase: the AI's own
  commands run as you and could otherwise read the file. On Windows they may
  go without one; they then sit in the Credential Manager, which any program
  of yours (the AI's commands too) could read if it set out to. A passphrase
  is the safer choice there as well.
- **The limits.** A value has at least 8 characters and at most 14 KB.
  Secrets are added and unlocked at the computer itself (a phone or another
  computer of yours can list, change, remove and lock them, not add or
  open them). Where the secrets have a passphrase, turning a secret from
  *Every time* to *Once per thread* needs it too, typed at the computer
  itself. A secret cannot be used in a command on a server.
  *Settings → Secrets* lists them, with their notes and how often each is
  asked about.
- **What the AI can do:** list the secrets (their names, your note for each,
  how often it is asked about, and whether they are locked), and run one
  command in the thread's folder with `$secret(name)` where a value belongs,
  bare or inside double quotes. Each use is asked first, every time or once
  per thread as you chose, also in Full auto: the question shows *Run a
  command with the secret api-token* and the command exactly as the AI
  wrote it, whole. *Deny* tells the AI no. A yes for *Once per thread* is
  forgotten when the thread is archived, when the secret's value or rule
  changes, when it is removed, and when Octet stops. The command runs held
  to the thread's folder as an API key's commands are, with the values in
  its own environment only, for at most 10 minutes. What it printed, its
  errors and Octet's own notes are cleaned before anything leaves Octet:
  the value as it is, each of its lines, and the value in base64, in hex
  and written as in a web address are all replaced by `[secret name]`.
- **What the AI cannot do:** see a value or the passphrase, add, change,
  unlock or remove a secret through Octet's tools, use `$secret(name)` in
  its own shell or in a command on a server, or use a secret while it may
  only look or is planning. While the secrets are locked it is told so, and
  you are told once in the thread where to unlock them.
- **What this does not protect against.** A command you allow does whatever
  it says with the value: it could send it to a website, write it into a
  file, or print it in a disguise the cleaning does not know (backwards, a
  piece at a time, encrypted). So read the command before you say yes, and
  keep *Every time* for a secret that matters: it is the safer rule. The
  AI's own shell can also run some `octet secret` commands as you could:
  `remove` a secret, `lock` the secrets, change a note, and make a rule
  stricter. It cannot loosen a rule to *Once per thread* where the secrets
  have a passphrase (that needs the passphrase), nor `add`, `set` or
  `unlock` (they need the value or the passphrase typed), and no command
  ever prints a value. On Windows without a passphrase it can loosen a rule,
  as it could read the Credential Manager itself. A server's key keeps its
  stricter way: it is never handed to a command at all.

All of this needs an engine of 1.7.0 or newer. So far it has been tried only
against stand-ins: the automated tests, with a stand-in AI and made-up
values, on Windows; never with a real AI program or a real secret of yours
([What only you can try](#what-only-you-can-try)).

### GitHub accounts in a terminal

Octet can push, fetch and open pull requests for a project as one of your
GitHub accounts: either a token you paste (kept in this computer's key
store, never anywhere else) or one of the logins the `gh` program already
has (Octet asks `gh` for that login's token each time and never changes
`gh`'s logins).

```
octet github list
octet github add --label work              # asks for the token, not shown
octet github add --label work < token.txt  # or reads one line
octet github add --gh my-login             # one of gh's logins
octet github remove work
octet project repository <folder>                       # what it is now
octet project repository <folder> owner/name --account work
octet project repository <folder> --none                # your own setup
```

`--host` names another GitHub (your company's own). A folder with no
remote gets `origin` pointing at the repository; a folder with a remote
must point at it already. Each command says what it did in one line.
Remotes reached over SSH keep using your own SSH. Adding a token works on
the computer itself (`--on` refuses it); the others work with `--on` too.

### A project's servers in a terminal

A project can have servers the AI may use: it runs commands there and
sends or fetches files, and Octet asks you first every time (also in Full
auto). The server's SSH key stays inside Octet: the AI never sees it, and
no other program gets it.

```
octet server list <folder>
octet server add <folder> staging --host 203.0.113.5 --user deploy
octet server add <folder> staging --host 203.0.113.5 --user deploy --key-file ~/.ssh/id_ed25519
octet server add <folder> staging --host 203.0.113.5 --user deploy --no-passphrase   # Windows only
octet server unlock <folder> staging       # asks for the passphrase, not shown
octet server lock <folder> staging
octet server public <folder> staging       # the line for the server's authorized_keys
octet server forget-host <folder> staging  # after the server was reinstalled
octet server remove <folder> staging
```

`add` makes a new key (or takes yours with `--key-file`: Ed25519 or ECDSA,
not RSA, which Octet does not use for keys or accept as a server's
identity), locks it with a passphrase you type twice, and prints the line
to put into `~/.ssh/authorized_keys` of that user on the server.
`--port`, `--note "one line for the AI"` and `--rule thread` (ask once per
thread instead of every time) are optional. On Linux a key always has a passphrase; on Windows
`--no-passphrase` keeps it in Windows' own key store without one. A locked
key stays open until Octet stops, `lock`, or 12 hours without a use. The
first time the AI uses a server, the question shows the server's
fingerprint; if the server later answers with another one, Octet refuses
until you `forget-host`. `add` and `unlock` work on the computer itself
(`--on` refuses them); the others work with `--on` too.

### Secrets in a terminal

```
octet secret list                      # names, notes, "asks every time" or "asks once per thread",
                                       # when each changed; never a value
octet secret add api-token --note "the staging API" --ask thread
octet secret add api-token < token.txt # or reads the value whole from a file
octet secret set api-token             # a new value
octet secret change api-token --note "the live API" --ask every
octet secret change api-token --ask thread   # asks for the passphrase, if there is one
octet secret remove api-token
octet secret unlock                    # asks for the passphrase, not shown
octet secret lock
octet secret passphrase                # set or change it
octet secret passphrase --remove       # Windows only
```

`add` and `set` ask for the value without showing it (or read it whole from
the input when that is not a terminal). A name is lower-case letters,
digits and dashes; a value has at least 8 characters and at most 14 KB.
`--ask every` (the default) asks every time; `--ask thread` asks the first
use in each thread. Where the secrets need a passphrase and have none yet,
the first `add` asks for a new one twice. Open secrets stay open until
Octet stops, `lock`, or 12 hours without a use. `change --ask thread` on a
secret that is asked about every time needs the passphrase where the
secrets have one (asked for, not shown); it leaves them open or locked as
they were. `add`, `set`, `unlock`, `passphrase` and `change --ask thread`
work on the computer itself (`--on` refuses them); the others work with
`--on` too.

### Several threads on one project

When several threads work on one project, each in its own copy, the
project's page has a *Work to merge* section. Its first line says where the
project stands (*On main. 3 threads have work to merge. 7 commits are not
pushed yet.*), with *Merge all* and *Push* beside it. Below that, one row
per thread with work in it:

| What the row says | What you can do |
|---|---|
| Ready to merge (and how many commits) | *Merge* |
| Not committed yet | *Commit and merge*: a commit message (with *Suggest*), then both |
| Clashes with main (and in which files) | *Let the AI sort it out*, or *Open* the thread |
| Being combined (the files that still have both versions) | *Open*, *Undo* (asks first) |
| Working… | nothing until the AI has finished |
| Behind main by 4 | *Update*: bring in what is now in main |
| Merged | folded away under *Merged (N)* |

- **Merge all** asks first, in Octet's own dialog, naming the threads it
  will merge (oldest first; those whose changes are committed first say
  so) and the check that runs afterwards. Threads that clash, are being
  combined or are still working are left out. While it runs the section
  says *Merging…*, and a message sent to one of the project's threads in
  that moment is refused with *This project is being merged. Send it
  again in a moment.* The outcome is said in the section itself: how many
  were merged, which thread clashed or was passed over and why, and
  whether the check passed (what it printed is folded under it).
- **Let the AI sort it out** starts bringing main into the thread's copy,
  opens the thread, and puts a ready-written request into its message box:
  resolve the files that have both versions, check that the project still
  builds, commit, do not push. Nothing is sent: you read it and send it
  yourself. If it turns out there was no clash after all, the section says
  *Brought in the latest from main.* with a *Merge* button.
- **After merging, run** (the last row of the section) is a command run in
  the project folder after *Merge all*, such as `npm test`; empty means
  *nothing*.
- **In *Changes*** of a thread the same news shows as one line above
  *Commit*, *Push*, *Pull request* and *Merge*: *Behind main by 4* with
  *Update*, *Clashes with main: …* with *Let the AI sort it out*, *Being
  combined: …* with *Undo*. When *Merge* is refused because of a clash,
  the refusal is shown there with *Let the AI sort it out* beside it.
- While the project folder itself has changes that are not committed, the
  section says so and the merge buttons wait.

The section needs an engine of 1.6.0 or newer. Someone who may only look (a
look-only device in [Octet Connect](#who-may-do-what)) sees the rows
without any buttons. So far this has been tried only against stand-ins:
the app's pretend engine, the automated tests, and a debug build of the
program on scratch projects whose threads were worked by a stand-in AI; not
with a real project.

## Octet Connect

Octet Connect links your computers, so that threads on one can be started,
followed and steered from another. A thread on your server keeps working
when your PC is switched off, and its answer is there when you come back.
Connect also keeps a copy of every computer's conversations, so that you
can read and search them while that computer is off, and it holds **one
set of settings** for all your computers: Model Profiles, the shared
switches, the working rules, your own skills, agents and commands, your
own words for dictation, API keys and tool servers.

**Subscription sign-ins are never copied between computers.** Each
computer signs in to Claude, Codex and the others itself, on the vendor's
own page. What Connect passes on about a subscription is only which
service it is, the name you gave it, who it is signed in as and its id in
Octet — never the sign-in. Why, and how the server is signed in from the
app, is under
[Subscriptions: each computer signs in itself](#subscriptions-each-computer-signs-in-itself).

Three words are used below:

- A **machine** is a computer that has Octet and runs threads: your PC,
  your server. Each machine keeps its own threads, files and sign-ins.
- **Connect** is the meeting point. It is a part of Octet that runs on one
  computer of yours, normally the server. Nobody else's service is
  involved.
- The **link** is a small program Octet starts on every machine that has
  joined. It connects that machine outward to Connect and stays connected.
  Nothing is opened on your PC for others to connect to.

Your devices reach Connect in one of two ways: at a name on a domain of
your own, through a tunnel run by Cloudflare's own program
([Reaching Connect without Tailscale](#reaching-connect-without-tailscale)),
or through [Tailscale](https://tailscale.com), your own private network
between your devices (or at an address you have set up yourself). Nothing
of Octet needs Tailscale. Either way, what
travels between your devices and Connect is sealed by Octet itself, and on
a public name every new device has to be let in
([What protects the connection](#what-protects-the-connection)).

> This is new and has only been tried on one computer so far: separate
> Octets on the same PC (two, and for the newest parts three), one playing
> the server, with a stand-in for the AI and for the vendors' programs. It
> has not been run on a real server, between two real computers, through
> the real Tailscale, or with real accounts and keys. On Linux only
> GitHub's automated tests have run it (on every push); no person has. The real
> Cloudflare was met once, through a throw-away tunnel that needs no
> account, never with an account or a domain of your own. See [Tried and not tried](#tried-and-not-tried) before you rely
> on it.

### Setting it up

**On the server**

1. Install Octet as in
   [Getting started in a terminal](#getting-started-in-a-terminal-linux-or-windows-without-the-app).
2. If your devices are to reach it through Tailscale: install Tailscale on
   the server and connect it to your Tailscale network
   (`sudo tailscale up`), if it is not already. For a name on a domain of
   your own nothing needs installing beforehand (see
   [Reaching Connect without Tailscale](#reaching-connect-without-tailscale)).
3. Run:

   ```text
   octet connect setup
   ```

   At a terminal it asks two questions: what this computer should be
   called on your devices (Enter keeps the computer's own name), and how
   your devices should reach it — *a name on your own domain* (through
   Cloudflare: it then asks for the name and publishes Connect there, as
   `octet connect publish` does), *through Tailscale* (offered only when
   Tailscale is found on the computer), or *later, I will set it up
   myself*. Enter takes Tailscale when it is found, and *later* otherwise;
   the name on your domain is never the default. The options `--name`,
   `--public <name>`, `--tailscale`, `--no-tailscale` and `--address`
   answer them in advance. Run from a script, with nobody to ask, it uses
   Tailscale when it is found unless you say `--no-tailscale` (or give
   `--public <name>`, which then counts as the yes to publishing).

   Then it does the following and says each step in a sentence:

   - It switches `stay-on` on, so that Octet keeps running in the
     background on the server.
   - It starts Connect. On Linux it asks the system to start Connect with
     the computer and to start it again if it stops (a service of your own
     user, `octet-connect.service`). If the system will not, and on
     Windows, Connect is started as a background program instead; after a
     restart of the computer you then start it yourself with
     `octet connect start`.
   - It makes the server a machine of its own Connect, so its threads can
     be reached.
   - For Tailscale it runs `tailscale serve --bg --https=443
     http://127.0.0.1:47600`, which passes one address inside your own
     Tailscale network on to Connect, and prints that address
     (`wss://<server>.<your-network>.ts.net`). It never uses
     `tailscale funnel`, which would make the address public. If something
     else already uses that port through Tailscale, Octet leaves it alone
     and suggests `--https-port 8443`.
   - For a name on your own domain it does what
     `octet connect publish <name>` does
     ([below](#reaching-connect-without-tailscale)).
   - It says where your devices reach Connect, and whether new devices
     have to be let in after their pairing link ("Its address is public,
     so new devices always have to be let in." on a name of your own).
     An address given with `--address` counts as public, unless it is on
     this computer (`127.0.0.1`, `localhost`, `::1`) or ends in `.ts.net`
     (Tailscale); setup then adds, for example: "Octet cannot tell who
     can reach octet.example.com, so it treats it as public. An address
     through Tailscale, or on this computer, would not be." A later
     `octet connect setup` that keeps an address given that way earlier
     (also by an earlier version of Octet) holds it to the same rule.
   - It prints the first pairing link, as a command to run on the device
     you want to add. A link works once, for 5 minutes. In a terminal it
     also draws the link as a QR code, for the
     [phone app](#the-phone-app-android); `--no-qr` leaves the code out.
   - It says what is still missing for threads to run on the server:
     whether Claude Code and Codex are installed and whether Octet has an
     account for each, with the command for what is missing. For a
     missing program that is `octet account add claude` (or `codex`),
     which installs it with its maker's own installer after asking and
     then signs in ([Installing the AI programs](#installing-the-ai-programs)).
     Nothing has to be installed by hand first, not even Node.
   - It says whether git is there to fetch projects with, and, when the
     GitHub CLI (`gh`) is installed, whether it is signed in to GitHub.
     Private GitHub projects can only be fetched onto the server once it
     is: run `gh auth login` there once.

   Running `octet connect setup` again is safe: it keeps what is there
   and only does what is still missing.

4. **Tailscale may ask for two switches.** If HTTPS is not switched on for
   your Tailscale account, setup stops at that step and says so. Switch on
   **MagicDNS** and **HTTPS Certificates**, both on the DNS page of
   Tailscale's admin console (<https://login.tailscale.com/admin/dns>),
   then run `octet connect setup` again. If Tailscale answers with a page
   to open, open it; if it speaks of permission, run
   `sudo tailscale set --operator=$USER` once and run setup again. Octet
   shows what Tailscale said.
5. **Sign the server in to your AI services.** Sign-ins are never copied
   from your PC. Once the PC has joined (below), the app offers it: *Set
   up Server like your other computers* in *Settings → Connect*, with
   **Sign in** for each subscription the PC has and the server lacks (see
   [Subscriptions](#subscriptions-each-computer-signs-in-itself)). Or, on
   the server itself:

   ```text
   octet account add claude --device
   octet account add codex --device
   ```

   `--device` is for a computer you are not sitting at: it gives you a
   page to open on any device (see [Accounts](#accounts)). When the
   program is not on the server yet, each of these first offers to
   install it (*Install it now? [Y/n]*); in the app, *Settings → Connect →
   Computers* offers **Install** for it under the server. API keys need
   nothing: they arrive by themselves.

**On the PC**

When Connect is reached through Tailscale, Tailscale must be on the PC
too, connected to the same Tailscale network; at a name on your own domain
nothing else is needed. Then, in the app: *Settings → Connect*, paste the
link, and press *Join*.
The name field holds the PC's own name; change it if you like. Or in a
terminal:

```text
octet connect join <link>
```

`--name` chooses what the PC is called there. The PC joins as a machine:
it reaches the others, and they can reach it. With `--window-only` it only
reaches the others and cannot be reached itself.

When new devices have to be let in (always on a name of your own), the PC
then waits: it shows a code such as `K7QM-2XFD` until a device that may do
everything, or the server itself, lets it in after checking that it shows
the same code ([Letting a new device in](#letting-a-new-device-in)).

For every further device, make a new link on the server with
`octet connect pair`. (`octet connect pair` also works on a joined
computer that may do everything.) When new devices have to be let in,
`pair` at a terminal on the server then stays and asks you about the
device when it asks to come in; on a joined computer it says how to let
it in instead.

**The QR code.** When `octet connect pair` (or `setup`) prints to a
terminal that shows colours, a QR code of the link follows, under the line
"Or point Octet on your phone at this code:". Printed into a file or to
another program, it is the link only, as before. A window too narrow for
the code gets a sentence instead, saying how many columns it needs. With
`--no-qr` the code is left out. In the Windows app the same is *Settings →
Connect → Add a device…*: choose what the new device may do, press *Make a
code*, and the dialog shows the code, how long it works, and the link with
*Copy*. While it is open, it says "‹name› has joined your Connect." as
soon as the device is in; when new devices have to be let in, it first
shows the device that asks, with its code and *Refuse* / *Let in*, in
place of the QR code. How a phone uses the code is under
[The phone app](#the-phone-app-android).

### Reaching Connect without Tailscale

Your devices can reach Connect at a name on a domain of your own, such as
`octet.example.com`, instead of through Tailscale. The name is carried to
Connect by a tunnel that Cloudflare's own program, `cloudflared`, keeps
open from the server to Cloudflare: nothing is opened on your router, and
your home address stays hidden. Your PC and your phone then reach Connect
at that name, wherever they are. Tailscale remains a way, and nothing of
Octet needs it.

**What you need:**

- a domain whose DNS is managed at Cloudflare (the free plan will do), and
  your Cloudflare account, to sign in once, in a browser on any device;
- a server that can reach Cloudflare on the internet (the tunnel goes out
  on port 7844);
- Windows (64-bit Intel or AMD) or Linux (64-bit Intel, AMD or ARM) on the
  server: Octet has Cloudflare's program for those only.

**Publishing.** On the computer Connect runs on, while it runs, once
`octet connect setup` has run (or during setup: choose *A name on your own
domain*, or give `--public <name>`):

```text
octet connect publish octet.example.com
```

This is what you meet, in order:

1. **What it is about to do.** It says that it makes a tunnel at
   Cloudflare and opens nothing on your router; that you need the domain
   and one sign-in; that Cloudflare will see who connects and how much,
   but not your conversations, because Octet seals those itself; and that
   from then on every new device has to be let in. *Go ahead? [Y/n]*
2. **Cloudflare's program.** Octet uses its own copy of `cloudflared`,
   never one installed on the computer, and only the one version built
   into it (2026.10.7 now). When it does not have that copy yet, it says
   how big it is and where it comes from (Cloudflare's release page on
   GitHub,
   `https://github.com/cloudflare/cloudflared/releases/download/2026.10.7/…`),
   and asks *Fetch it now? [Y/n]*. The download is kept only when its size
   and SHA-256 checksum are the ones built into Octet, and it follows
   exactly one redirect, to GitHub's download server; otherwise nothing is
   kept. The copy and everything it uses live in
   `.octet/connect/cloudflare/`, apart from any other use of Cloudflare on
   that computer: Octet runs it with a home folder and settings of its
   own, so `~/.cloudflared` and anything else of Cloudflare's there is
   neither read nor changed.
3. **The sign-in to Cloudflare.** It prints an address
   (`https://dash.cloudflare.com/argotunnel?…`) and, in a terminal that
   shows colours, a QR code of it. Open it on any device, sign in to
   Cloudflare, and choose the domain the name belongs to. It waits up to
   12 minutes; Ctrl+C stops it.
4. **The tunnel and the name.** It makes a tunnel in your Cloudflare
   account, called `octet-` and eight letters and digits, and points the
   name at it with a DNS record. When the name has a DNS record already
   (it may point at another site of yours), it says so and asks *Replace
   the record of …? [y/N]*. A record is replaced only with a yes typed at
   a terminal: `--yes` does not answer this question, and without a
   terminal nothing is replaced.
5. **Connect runs the tunnel** from then on, beside itself: it starts when
   Connect starts, is started again when it ends, and stops when Connect
   stops. Publishing waits up to a minute for it to connect to Cloudflare.
6. **The check from outside.** It connects to `wss://<name>` the way a
   device would, and checks that what answers there proves it is this
   Connect. A new name can take a few minutes to appear, so it tries for
   up to three minutes. When it does not work, it says what it found (the
   name cannot be found yet; nothing answers; Cloudflare says the tunnel
   is not connected; Cloudflare refuses WebSockets, which are switched on
   under your domain → Network → WebSockets; something else answers) and
   how to check again: `octet connect publish <name>` once more changes
   nothing and only checks. The name stays published.
7. **The sign-in is deleted.** What the sign-in left on the computer
   (`cert.pem`, a key that can manage your whole Cloudflare account) is
   deleted at the end, whether publishing went through or not: the tunnel
   does not need it, and a server should not keep it. Cloudflare made an
   API token for that sign-in; you can delete it in the Cloudflare
   dashboard → My Profile → API Tokens.

Then: "Connect is published: your devices reach it at
wss://octet.example.com." **Devices that joined through another address
do not learn the new one**: each has to join again, with a link from
`octet connect pair`. From now on every new device has to be let in
([Letting a new device in](#letting-a-new-device-in)). `--yes` answers
the questions above (all but replacing a DNS record); `--no-qr` leaves
the QR code out.

A step that fails, or Ctrl+C, takes back what was made as far as
Cloudflare's program can, and says what is left in your account.

`octet connect status` on the server says whether it is published and how
the tunnel is, for example "It is published through Cloudflare as
octet.example.com: the tunnel is connected (4 connections)." While it is
published, `setup --address` and `setup --tailscale` are refused until you
unpublish.

**Unpublishing.** `octet connect unpublish` says what it takes away and
asks first (`--yes`: without asking). It stops the tunnel and takes the
name away from Connect: every device but the server loses its way in,
until Connect is published again or reached another way. New devices
still have to be let in afterwards (`octet connect approval off` changes
that).

**What stays in your Cloudflare account.** Octet deletes the sign-in, so
it cannot remove what the sign-in made without signing in again: the
tunnel (`octet-…`) and the DNS record of the name stay in your account.
Both do nothing while no tunnel runs. Delete them in the Cloudflare
dashboard if you like: the tunnel under Networking → Tunnels, the record
under your domain → DNS → Records; and the API token under My Profile →
API Tokens. `unpublish`, `octet connect remove` and `octet uninstall` say
this with the names.

**On the server's disk**, in `.octet/connect/cloudflare/`: Octet's copy
of the program; `config.yml` (Octet's settings for it: the tunnel, and the
one name it passes on to Connect); `tunnel.json` (the tunnel's own secret;
on Linux readable by you only); `cloudflared.log` (what the program says,
about 2 MB at most); `cloudflared.pid`; and the sign-in, only while
`publish` runs. `unpublish` deletes all of these but the program;
`octet connect remove` deletes the folder.

**On Windows** Connect is a background program that does not come back
after a restart of the computer, and the tunnel runs only while Connect
does: after a restart, run `octet connect start`.

### Using it

**In the app**

- **One list.** The thread list shows the threads of all your machines. A
  thread on another machine carries that machine's name. Once there is
  another machine, *Show* above the list (the first small button beside the
  search) chooses whose threads are listed: *All*, *This PC*, or one other
  machine.
- **Run on.** In the strip under the message box of a new thread, the
  menu at the left has *Run on*, which chooses the machine. Choosing the server changes the model, account and folder
  choices to the server's own. Octet remembers the last choice.
- **A folder on the server.** The folder button then lists the folders of
  that machine, starting in its projects folder (`projects` in your home
  folder there, unless you chose another one; see
  [Projects on another computer](#projects-on-another-computer)) when
  there is one, otherwise in your home folder. It shows folders only, and
  marks those that are git projects. From there a project can also be put
  on that machine.
- **What works on a thread there:** sending, the queue and *Steer*,
  *Stop*, answering what the AI asks, *Changes* with *Commit*, a terminal
  in the thread's folder on that machine, attaching files and showing the
  pictures of the conversation. These are the same requests the app sends
  to this computer's own Octet, passed on.
- **What is not offered there yet:** opening the folder, and opening a
  file in an editor of this PC.
- **When a machine is away.** If it is switched off, or set to keep only
  a copy, its threads are read from Connect's copy (see
  [Reading a computer that is off](#reading-a-computer-that-is-off)). If
  it is on but cannot be reached, the thread says "‹name› cannot be
  reached right now. Octet keeps trying." and sending is switched off
  until it is back. Octet reconnects by itself.
- *Settings → Connect* shows the address, this computer's name there,
  whether the connection is up, the machines, the devices (those that wait
  to be let in first), what each computer is signed in to, and what your
  computers share. Under *Address*, every device that is in sees whether
  new devices have to be let in, while it is connected (Connect tells each
  device when it comes, and again when that changes; a Connect of an
  earlier version says nothing, and then nothing is shown), and a device
  that may do everything also sees the refused tries of the last day.

**In a terminal**

`octet machines` lists the machines: which are on, off, or closed to
other devices (set to keep only a copy), which one this is, and, for one
that cannot answer itself, whether its conversations can be read from
Connect's copy. The general option `--on <machine>` makes a command work
with another machine instead of this one:

```text
octet --on server threads
octet --on server run "fix the failing test" --cwd /home/you/projects/site
octet --on server account list
octet --on server --cwd /home/you/projects/site      the terminal screen, on the server's threads
```

A folder is then a folder of that machine, and it has to be given with
`--cwd`: Octet does not guess it from the folder your terminal is in.

Commands that do something on the computer they are typed at refuse under
`--on`, because they would act on the wrong computer:
`account add` (the key is stored, or the sign-in runs, where it is typed),
`mcp add`, `mcp remove` and `mcp trust` (they write files of that
computer), `connect …`, `machines`, `search --everywhere`, `engine`,
`update`, `install`, `uninstall` and `version`. Octet answers, for
example: "`octet account add` works on the computer itself. Run it on
Server." `run --attach` (and `/attach` in the terminal screen) under
`--on` sends the file to that machine first, then the message.

Under `--on`, a machine that is off or closed is read from Connect's copy:
`threads`, `search`, `inbox` and the terminal screen work and show its
conversations; everything else fails with one sentence ("PC is off.
Connect's copy of its conversations can only be read.").

A command under `--on` does not try again when the connection drops. It
ends with "The connection to Server was lost."; look whether the work was
done before you repeat it. (The app does keep its connection: it sends a
request again after a short cut in a way that never does it twice.)

### Reading a computer that is off

**What Connect keeps.** Connect keeps a copy of the conversations of every
machine: each thread's messages and steps as they are written, and its
title and state. Archived threads and helpers are kept too. The link on
each machine reads its threads' files and sends what is new: a thread that
is working is looked at every second. The copy is on the computer Connect
runs on, in `.octet/connect/mirror/`. `octet connect status` there says
how much it holds ("Copies of conversations: 2 machines, 40 threads,
3.1 MB").

**What it does not keep:** attached files and pictures, the project's
files, what a terminal printed, sign-ins and keys.

**Every machine is copied, whatever *What Connect may do here* says on
it.** There is no switch yet that keeps a machine's conversations out of
the copy. The computer Connect runs on is copied like any other, so its
conversations are on its disk twice. A computer that joined as a window
only (`--window-only`) runs no threads and has nothing to copy.

**In the app.** The threads of a machine that is off stay in the list,
marked with its name, also after the app was started again. Opened, a
thread shows its conversation with a line at the top ("PC is off. You can
read this conversation; …") and **Continue on…**; the message box says why
it cannot send. A picture in it shows as "(on PC, which is off)". Pin,
*Changes*, a terminal and saving the conversation as a file are not
offered there. When the machine comes back the line goes away by itself
and the thread is the machine's own again; nothing is shown twice.

**In a terminal.** `octet machines` says "off" and "its conversations can
be read from Connect's copy"; `octet --on PC threads`, `search`, `inbox`
and the terminal screen read the copy (see above).

**Only keep a copy.** A machine set to `copy` (*What Connect may do here*)
lets nothing from outside in, not even reading; your other devices read
its conversations from Connect's copy instead, while it is on as well. New
messages reach the copy, and a window reading it, as they happen.
`octet machines` says "closed".

**Any device of your Connect can read the copy**, also one that may only
look.

**Search everywhere.** The search box in the app asks every computer:
those that are on search themselves, and for those that are off Connect's
copy is searched the same way. Each hit is marked with its computer. In a
terminal: `octet search <words> --everywhere`.

**Continue on another computer.** *Continue on…* on a thread you can only
read makes a new thread on another computer you choose, in a folder there,
from what was said: your messages and the AI's answers, not its steps.
The new thread starts with "Brought in from PC (12 messages). The next
message continues it here.", and the next message gives the AI the earlier
conversation. A very long conversation loses its earliest part (more than
5 000 messages, or 8 MB of text), and the dialog says so before. The
project has to be on that computer (see
[Projects on another computer](#projects-on-another-computer)). This is in
the app only; there is no terminal command for it.

**What is dropped from the copy.** A thread its machine no longer has,
the next time that machine connects to Connect (not at once).
All of a device's copies when it is removed from Connect, and every copy
with `octet connect remove`. Nothing else yet: old archived threads stay
in the copy.

### One set of settings for all your computers

What you set up on one computer is on the others within seconds:

| Shared: one set for all your computers | Stays with each computer | Stays with each device |
|---|---|---|
| Model Profiles | the **sign-ins** to subscriptions (only *which* there are is told; [below](#subscriptions-each-computer-signs-in-itself)) | which service and microphone dictation uses |
| the switches `failover`, `notifications`, `alert-prefs`, `sub-agents`, `house-rules`, `guard`, `wait-for-reset`, `written-names`, `longest-wait`, `auto-compact`, `keep-awake`, `claude-keeps-memory`, `codex-shared`, `provider-updates`, and `auto-update` | `start-with-computer`, `stay-on` | which thread was open, pane widths |
| app preferences: *Finish sound*, *Enter steers*, *Keyboard shortcuts*, diff layout (unified or split), thread list arrangement, archived thread visibility/search, and dictation languages | *What Connect may do here* | *Run on*, the last choice |
| the models your agents run on | the speech models downloaded | |
| which skills and which tool servers are switched off, and which built-in skills/agents/commands you removed | hooks (`hooks.json`): a command that makes sense on the PC may not on the server | |
| the working rules | automations (each runs on its own computer) | |
| your own skills, agents and commands (in the `.octet` folder in your home folder) | project folders and what is in them; which projects' tool servers you allowed | |
| your own words for dictation | where cloned projects go, and which set-up commands are allowed | |
| **API-key accounts**, with their keys, sealed | a tool server marked *Only on this computer* | |
| your own **tool servers**, with their tokens, sealed | an account's *Set aside*, its usage and its limits | |
| | the threads themselves (Connect keeps a copy to read, [above](#reading-a-computer-that-is-off)) | |

A switch counts as a choice of yours only once it differs from how Octet
comes: a freshly installed computer does not push its built-in values onto
the others. For any shared setting you want to differ on one machine,
*Keep different on this computer* lets that machine override the shared
value locally without changing your other computers. Whenever this computer
has local overrides, *Settings → Connect* displays a drift banner listing
them with one-click *Reset all to shared* and per-setting *Push to all
computers* actions.

**How a change travels.** The link on each computer looks every few
seconds at what this computer has. A change goes to Connect, which tells
the other computers at once, and they take it in. In the trial a Model
Profile and a skill were on the other computer after about 4 seconds, an
API key within 12. Removing travels too: a skill deleted on one computer
is deleted on all, and one that was off does not bring it back. All of
this happens while Octet runs on a computer (its background part; see
[Known limitations of Octet Connect](#known-limitations-of-octet-connect)): one
whose Octet is not running catches up when it starts. A file you changed
by hand while Octet was not running is noticed then, and counts with the
time the file was really changed.

**A computer joining for the first time brings what it has.** Nothing is
wiped on either side. What only it has goes to the others; what only the
others have comes to it. When both have a thing of the same name with
different content, the version your other computers already share stays
in use — whatever the times say — and the newcomer's is kept beside it
for you to pick. Something the newcomer simply does not have is never
removed elsewhere. (One case to know: if the newcomer has something that
was removed on your other computers earlier, it is removed on the newcomer
too, and its version is kept in Connect for you to pick.)

**Two versions exist.** When the same thing was changed on two computers
while they were apart, the later change is used on all of them, and the
other version is kept in Connect, used nowhere, until you pick. "Later"
goes by each computer's own clock at the moment of the change; a tie goes
to the version Connect already had. When one side removed it and the
other changed it, the later one counts too; if the removal wins, the
removed content is kept. The same content on both sides is no conflict:
nothing is kept. You see the pairs in *Settings → Connect → What your
computers share* ("Two versions exist", with **Use this one** and
**Drop it**) and with `octet connect shared`, which numbers them:
`octet connect shared --use 1` puts kept version 1 in use on all your
computers, `--drop 1` throws it away.

**Not shared from this computer.** A thing can be on a computer and still
not be sharable from it. It is then left alone: not sent, not removed on
the others, and not overwritten here by theirs. *Settings → Connect* names
each one with the reason ("not shared from here"), and so does
`octet connect shared` ("… stays on this computer only: …"). The reasons:

- a skill over 1 MB, or with more than 200 files (the skill list in the
  app marks it "not shared — too big"); a working-rules, agent or command
  file over 1 MB;
- a file that is not text, or could not be read just then;
- a name that cannot be a file on every system (one starting with a dot,
  `con`, one with `?` in it, and the like);
- a tool server marked *Only on this computer*;
- an API key or a tool server while this computer does not have the key
  for sharing secrets yet ([below](#api-keys-and-tool-servers-sealed)).

What arrived and could not be taken in here is named too ("… could not be
taken in here: …"); it is not tried again until it changes again. Connect
itself takes nothing over 2 MB.

**Only a computer set to *everything* takes part.** One set to `look` or
`copy`, or one that joined with a link from `pair --look`, neither sends
nor receives anything of the set. A skill, the working rules and an agent
are instructions the AI follows, so only a computer that trusts your other
devices fully takes them in. Set back to `everything`, it catches up as
after having been off. `octet connect status` says where a computer
stands ("Shared settings: in step with your other computers.", "catching
up", or "this computer does not take part" and why). *Settings → Connect*
also shows what was changed last, on which computer and when.

### API keys and tool servers, sealed

API-key accounts (the service, the name you gave it, its address and the
key) and your own tool servers (the whole entry, tokens included) are part
of the shared set, and they only ever travel **sealed**: locked with one
key that only your computers have, the **key for sharing secrets**.
Connect passes the sealed bytes on and keeps them, but cannot open them.

- The key is made on the computer Connect runs on (which is one of your
  machines too) and kept in each computer's key store: the Windows
  Credential Manager, or on Linux a file only you can read inside
  `.octet`. A computer that has it hands it to each newly joined one,
  sealed so that only that computer can open it. Connect only passes it
  on.
- Only computers that run threads and may do everything get it; one that
  may only look, or joined as a window only, never does.
- A computer that just joined waits for the key until one that has it is
  on. `octet connect status` says "Secrets for sharing: this computer has
  the key" or "is waiting for the key". Meanwhile its own API keys and
  tool servers are listed as not shared from it, and nothing is removed.

**What "sealed" guarantees:** nothing Connect keeps on its disk (its
files, the copy of your conversations, its log) and nothing on the way
between your computers is readable. In the trial the key was searched for
in both scratch homes, as text and in the form files use: it was in the
two key stores and nowhere else, and Connect's log named the account by
its id only.

**What it does not guarantee:**

- Every computer that runs threads can read the keys: it uses them. That
  includes the computer Connect runs on. Whoever takes that computer over
  has your keys.
- **Removing a device does not take back what it already received.** Run
  `octet connect new-key` afterwards: everything is sealed with a new key
  from then on, which the removed device does not get. What it had before
  it still has; change those keys at the service if that matters.
- **Connect is trusted to say which computers are yours.** The key is
  handed to the computers Connect lists. A Connect that lied about that
  could get itself the key. Your own Connect, on your own server, is
  trusted for this.
- Each computer has one key pair, and it is used both to prove who the
  computer is and to open the key for sharing secrets handed to it. (The
  usual advice is a separate pair for each.)

`octet connect new-key` is run on a computer that has the current key. It
makes a new one, gives it to every computer that is joined at that moment,
and within a few seconds each computer seals its secrets again with it.

A tool server can be kept out of all this: *Only on this computer*
(`octet mcp keep-here <name>`; see [Tool servers](#tool-servers-mcp)).

### Subscriptions: each computer signs in itself

**Sign-ins are never copied between your computers**, and that is not an
option that can be switched on later. Two reasons: the vendors' rules
(Anthropic's for Claude Code say that another program may not collect,
store or carry a Claude sign-in; it must be done through their own page),
and practice: a sign-in is renewed every so often, and two computers
holding the same one sign each other out at random moments. So each
computer signs in itself, with the vendor's own program, once.

**What your computers tell each other** about a subscription is four
things: which service it is, the name you gave it, who it is signed in as
(an email address), and its id in Octet. Nothing of the sign-in itself.
Only computers set to *everything* take part, as for the rest of the
shared set: a computer set to `look` learns nothing of the others'
subscriptions.

**"Not signed in on Server".** *Settings → Connect* says per computer what
it is signed in to and what it lacks that your other computers have, and
offers the card *Set up Server like your other computers*. *Settings →
Accounts* lists what your other computers have and this one lacks. **Sign
in** there runs the sign-in *on that computer*, with its own vendor
program: the vendor's page opens on the device in your hand, you approve
it there and, where asked, paste the code. "Server signs in itself, on
Claude Code's own page. Nothing of your sign-in on this computer is
copied." This works for Claude Code and Codex, the two programs Octet can
sign in without a terminal; for the others, sign in on that computer
itself. It needs a device that may do everything, on a computer set to
`everything`. When the program is not installed on that computer, the
sign-in does not start: the app says so ("Codex is not installed on
Server, and signing in needs it. Install it first, then sign in.") and
asks whether to install it there with its maker's own installer
([Installing the AI programs](#installing-the-ai-programs)).

In a terminal, `octet account list` names the subscriptions your other
computers have and this one lacks, each with the command that signs it in
here, which you run on the computer itself:
`octet account add claude --account <id>`.

**The same id.** A subscription signed in this way gets the same id as on
the other computer, so a Model Profile that names it works there too. If
you sign in as somebody else than on the other computer, it is added under
an id of its own, and Octet says so.

**One account on two computers is one account.** Two computers signed in
to the same service as the same person (the same email address) count as
one: a Model Profile row that names the PC's account uses the server's
own on the server, and *Settings → Usage* shows one line for it ("Used on:
This PC, Server"). A row whose service is not signed in on a computer is
skipped there, and the thread says which and why ("Skipped Claude Code
(sonnet): Claude Code is not signed in on Server. …").

### Projects on another computer

A thread on the server works on the server's files, so the project has to
be there. In the app, choose *Run on* ▸ *Server* for a new thread; the
folder list of the server then offers:

- **Put ‹project› on Server**, for the project you have open on this PC
  when it has an address (on GitHub, for example). It is cloned on the
  server from that address, on the same branch, into the server's projects
  folder, and chosen. Before it starts it says what will not be there:
  work you committed and never pushed, changes you have not committed, and
  files Git does not keep, such as `.env`. Nothing is carried from the PC
  to the server.
- **Clone from an address…**: type an address (`https://…`, `ssh://…`,
  `git@github.com:you/project.git` or `file://…`). Git's progress is shown,
  and **Stop** ends the clone and removes what was made of it. A folder
  that is already a clone of the same address is not cloned again.
- **Copy from this PC**, to send the project directly from this PC through
  Connect, whether or not it is connected to GitHub. It appears in the
  desktop app on this PC (not on a phone, and not from a device paired
  with `--look`) in the server's folder picker (*Set up ‹project› on
  ‹machine›* and the folder browser), in the banner over a new thread on
  that computer, in the *Put ‹project› on ‹machine›* dialog (*Copy from
  this PC instead…*), and on a project's page (*Work on another computer*,
  *Copy to ‹machine›*). Both computers need an Octet that supports copying
  projects; with an older Octet on either side the option does not appear.

There is **no terminal command for cloning or copying a project**: both
are done from the app.

**What travels when you copy from this PC.** For a git project, its whole
history (every branch, tag and `origin` address, plus `.git/info/exclude`),
uncommitted changes, and files never committed (such as `AGENTS.md` or
local notes) travel, with line endings handled by git on the receiving
computer. For a plain folder that is not a git repository, every file in
the folder arrives byte for byte, with no repository created there. Your
original folder on this PC is never written to. Anything a `.gitignore`
names (such as `node_modules`, `target`, `dist` or `*.key`) stays behind,
and any nested git repository inside the folder is left out with a
progress line naming it. Note that any never-committed file not named in
`.gitignore` travels too (sealed, only to your own computer).

**Folders beside the project.** *Also copy a folder beside it…* lists
neighbouring folders in the same parent folder (for example
`project-notes`). Ticked folders are copied first and land beside the
project in the other computer's projects folder, so relative paths such as
`../project-notes/` still work. Your ticks are remembered per project on
this PC, and reused by the banner's quick button.

**Nothing is overwritten.** If a folder is already there and holds
something on the other computer, Octet refuses to overwrite it. A ticked
neighbouring folder that is already there is skipped with a sentence
(*‹name› is already on ‹machine›, so it was left as it is.*), while the
rest still go; if the project folder itself is already there, copying
stops with a plain sentence so you can choose that folder or rename it
there first.

**One-time copy, size limit and Stop.** Copying is a one-time copy, not a
sync: it does not update an existing copy (if the project keeps its GitHub
`origin`, push and pull work on the server as before). Each folder can be
up to **2 GB**, sent sealed through Connect in small pieces (about 190 KB
each, safely repeated if the connection drops), unpacked into a hidden
scratch folder and renamed into place only when whole. **Stop** cancels
packing, sending or unpacking and leaves no half-made folder behind.

**The projects folder** is `projects` in your home folder on that
computer, unless you choose another: `octet settings projects-dir <folder>`
on that computer (`default` goes back). It is per computer, never shared.

**Taking a copy or a clone away again.** *Remove project* with *Also
delete the folder and its files* ticked deletes it on that computer
([above](#projects)). A project you already removed without the tick: add
its folder as a project there again (*Add project*, it is still in the
projects folder), then remove it with the tick. A folder that was copied
*beside* a project (such as `project-notes`) is not removed with the
project: add it as a project on that computer and remove it the same way.

**GitHub.** The server needs its own access to GitHub for private
projects: run `gh auth login` there once (`octet connect setup` says
whether it is needed). Cloning never stops to ask for a password; when
GitHub turns the server away, the clone ends with a sentence saying what
to do.

**Ready to work.** A fresh GitHub clone has only what Git tracks, whereas
*Copy from this PC* carries never-committed files except those a
`.gitignore` names. `.worktreeinclude` and the set-up command of
[a copy that is ready to work in](#its-own-copy-of-the-project) help with
that for each thread's own copy, but `.worktreeinclude` copies from the
project folder *on that computer*: a `.gitignore`d `.env` still has to be
put into the server's project folder by you once. The set-up command does
not run at clone or copy time; it runs in each new thread copy, once you
have allowed it on that computer (the app offers *Allow* over a new thread
there).

### Files for a thread on another computer

The paperclip, pasting a picture and dropping files work on a thread that
runs on another computer too. Each file is sent to that computer first,
in pieces, with its progress shown on its chip; the message waits until
all are there. There it is kept under `attachments/<year-month>/` in
Octet's folder, and the message names it like any other.

- At most 25 MB per file, besides the usual limits (20 files a message, a
  picture at most 10 MB).
- **An upload cannot be cancelled once it has started**: removing its
  chip only hides it. An upload that stops half-way is deleted on that
  computer after ten minutes; one that was under way when Octet there
  restarted is sent again by the app.
- Pictures in that thread's conversation are fetched from that computer
  to be shown, and only files the thread's own messages name can be
  fetched. While the computer is off they are not shown: Connect's copy
  keeps no files.
- In a terminal: `octet --on server run "…" --attach <file>`, and
  `/attach` in the terminal screen under `--on`.

### Who may do what

Three things decide what a device may do on a machine:

- **The device's level**, fixed when it joins. `octet connect pair` makes
  a link for a device that may do **everything**: the same as sitting at
  that machine. `octet connect pair --look` makes one for a device that
  may **only look**: it can read threads, changes and what terminals
  printed, and can start, answer or change nothing. To change a device's
  level, let it join again with a new link.
- **The machine's own switch**, *What Connect may do here* (*Settings →
  Connect* on that machine, or `octet settings connect …`):
  - `everything` (at first): your other devices can do there what you can
    do sitting at it.
  - `look`: they can read; nothing can be started, answered or changed
    from outside.
  - `copy`: nothing on that machine can be opened from outside at all;
    your other devices can read only Connect's copy of its conversations
    ([Reading a computer that is off](#reading-a-computer-that-is-off)).

  The lower of the two counts, for every single request, and it is the
  machine itself that checks, not Connect. The switch also decides whether
  the computer takes part in the
  [one set of settings](#one-set-of-settings-for-all-your-computers): only
  one set to `everything` does.
- **Three things are never done from another device**, whatever it may
  do: stopping Octet's background part there, removing Octet there, and
  handing it an account that was set up on another computer. (Signing a
  computer in from the app is not that: the sign-in runs on that computer,
  with the vendor's own program; see
  [Subscriptions](#subscriptions-each-computer-signs-in-itself).)

**A phone** ([The phone app](#the-phone-app-android)) joins as a device
that is not a computer: it runs no threads and only reaches the computers
that do (the list of devices says *Only a window*). Its level comes from
the link, like any other device's. Two things to know:

- **Dictation from a phone needs a phone that may do everything**, and a
  computer set to `everything`: handing the recording over and having it
  written down count as changing something on that computer. Listing that
  computer's speech models only looks.
- **Any device may ask Connect for the phone app**, also one that may only
  look: a phone that may only look still has to be updated.

**Removing a device.** *Settings → Connect → Devices → Remove*, or
`octet connect devices --remove <name>`, on the computer Connect runs on
or on any joined computer that may do everything. The device is cut off
at once and needs a new pairing link to come back. The computer Connect
itself runs on cannot be removed this way. The command says "Removed
‹name›. It is cut off now, and needs a new pairing link to come back."
For a computer that runs threads and may do everything (the only kind
that was given the key for sharing secrets) it adds that what it was
given stays readable to it, and to run `octet connect new-key`; for a
phone or another device that only reaches the others it does not.

**Leaving.** *Settings → Connect → Leave…*, or `octet connect leave`,
takes this computer out of its Connect. Its threads stay where they are.
If Connect could not be reached at that moment, the terminal command says
that Connect still lists the computer and how to remove it there; the app
does not say this yet.

**Taking Connect away.** `octet connect remove` on the computer Connect
runs on stops it, takes back what Octet switched on in Tailscale and in
the system, and deletes the list of devices and the keys. Threads stay.
Every device has to join again if you set Connect up anew.
`octet uninstall` also stops Connect and takes those two things back.
When Connect is published at a name of your own, both also unpublish it
(the tunnel stops), delete `.octet/connect/cloudflare/` with Octet's copy
of Cloudflare's program, and say what stays in your Cloudflare account
([Reaching Connect without Tailscale](#reaching-connect-without-tailscale)).

### What protects the connection

Said plainly, without promises: this is what Octet does, and what it does
not.

- **Both sides prove who they are, with keys of their own.** Connect
  proves first that it holds the key your device knows from its pairing
  link; a device then proves that it holds its own key. An address that
  cannot prove it is your Connect is told nothing.
- **Everything after that is sealed by Octet itself**, with keys made
  fresh for each connection and thrown away when it ends. That comes on
  top of the encryption of the address (`wss://`), so the company that
  carries the connection (Cloudflare on a name of your own; Tailscale's
  network otherwise) cannot read or change what passes: your
  conversations, what is typed into a terminal, API keys, files. A
  message that was changed on the way ends the connection, and the device
  connects again. A device believes nothing that arrives before Connect
  has proved itself: it shows none of it, and a refusal at that point does
  not make it give up; it tries again later.
- **What can still be seen.** On a name of your own, Cloudflare opens the
  outer layer to pass the connection on. It, and anyone who can see the
  traffic, can tell which addresses connect, when, for how long and how
  much passes, and the size and timing of each message. The device's
  first message, sent before the seal is in place, names the device's id
  in your Connect, whether it is a computer that runs threads or only a
  window onto them (a phone is one), its Octet version, what it can do,
  whether it is set to only keep a copy, and whether it is a phone's
  quiet connection for notifications; Cloudflare can read that,
  but not the device's name. A new device's first message carries none of
  this.
- **Pairing links** work once and for 5 minutes, and the one-time code in
  them is sent only sealed, after Connect has proved itself. Treat an
  unused link like a password.
- **New devices can be made to wait to be let in**, and on a public name
  they always do ([below](#letting-a-new-device-in)).
- **Tries are limited and counted.** Connect takes at most 30 greetings a
  minute from one address; after 5 failed tries within 10 minutes (a wrong
  or used pairing code, a device it does not know, a key that does not
  fit) that address is paused for 10 minutes; at most 64 greetings are
  handled at once, and at most 8 devices wait to be let in at once. An
  address that is limited or paused is answered before anything it sent
  is read. On a name of your own, the address is the one Cloudflare
  reports; programs on the server itself are never limited. Refused tries
  of the last day are shown by `octet connect status` on the server, and
  in *Settings → Connect* under *Address* on every device that may do
  everything: "Refused tries in the last day: 7 (the last one 14:02 from
  203.0.113.9)".
- **Removing a device** cuts it off at once
  ([above](#who-may-do-what)); removing one that waits refuses it.

What none of this protects against:

- Whoever controls the server controls every machine joined to it with
  full rights, as described under [Risks](#risks-said-plainly).
- A PC or phone that is unlocked in someone else's hands is in: Octet
  asks for no password of its own.
- Cloudflare (or Tailscale) can refuse or stop carrying the connection at
  any time; Octet cannot prevent that.
- The vendors' programs (Claude Code, Codex and the others) do what they
  do, with their own connections, as before.

#### Letting a new device in

When this is on, a new device that used its pairing link is not in yet: it
waits, and it shows a code of eight letters and digits, such as
`K7QM-2XFD`. Connect lists it with the code it worked out for that same
join. Let it in only when the device you are adding shows the same code:
both sides make it from the keys and the numbers of that one join, so a
stranger who got hold of the link would be listed with a code that no
device of yours shows.

- **When it is on.** Always while Connect is published at a name of your
  own: "Its address is public, so new devices always have to be let in."
  Otherwise only when you switch it on, on the computer Connect runs on:
  `octet connect approval on` (`off` switches it off again, and is
  refused while the address is public). An address you give yourself
  with `--address` counts as public too, unless it is on the computer
  Connect runs on (`127.0.0.1`, `localhost`, `::1`) or a Tailscale name
  ending in `.ts.net`: Octet cannot tell who else can reach it. On the
  computer Connect runs on, `octet connect status` and `setup` say which
  it is in one line; in the app, every device that is in shows it under
  *Address* in *Settings → Connect* while it is connected.
- **Where it is done**, by a device that may do everything, or at the
  server itself:
  - in the app (on a PC or a phone): a dialog "‹name› wants to come in",
    with the kind of device, what it asks to do, "Its code: K7QM-2XFD.
    Let it in only if that device shows this same code.", and *Refuse* /
    *Let in*. Neither button is the default. Escape puts it aside; the
    device stays listed first in *Settings → Connect → Devices*, with the
    same buttons. When the window is not in front and notifications are
    on, Windows also shows "‹name› wants to come in.";
  - in a terminal: `octet connect devices` lists the waiting devices
    first, with their codes; `octet connect devices --let-in <name>` ("‹name›
    is in now.") or `--refuse <name>` ("‹name› was not let in.");
  - at the server: `octet connect pair` at a terminal stays after printing
    the link, and asks about the first device that starts waiting:
    "Laptop wants to come in. Its code: K7QM-2XFD" and *Let it in? [y/N]*
    (`y` lets it in; anything else refuses). `--no-wait` prints the link
    and ends.
- **On the waiting device.** `octet connect join` prints "Waiting to be let
  in. On a device that is already in, or at the server, check that it
  shows this code: K7QM-2XFD", and then "‹name› is in." The app shows
  *Waiting to be let in* with the code large, "Check that the device you
  let it in from shows this same code." and *Cancel* (in *Settings →
  Connect* on a PC; on the whole screen on a phone). While it waits it can
  reach nothing: every request is answered "This device has not been let
  in yet."
- **Ten minutes.** A device nobody lets in within ten minutes is refused:
  "Nobody let this device in within ten minutes. Ask for a new pairing
  link." A refused one is told "This device was not let in." Either way it
  forgets that Connect, and needs a new link.

### What is kept where, and what never leaves a machine

- **Keys.** Every computer that joins makes its own pair of keys, and
  Connect has a pair of its own. The private half stays on the computer
  that made it, in the system's key store: the Windows Credential Manager,
  or on Linux a file only you can read inside `.octet`. Connect's files
  hold only the public halves, so a copy of those files lets nobody in.
  The key for sharing secrets is kept in the same key store, on each
  computer that runs threads and may do everything, and never in
  Connect's files ([above](#api-keys-and-tool-servers-sealed)).
- **Pairing links.** A link carries Connect's address, Connect's public
  key and a one-time code. It works once and for 5 minutes. Connect keeps
  the code in memory only, so restarting Connect also ends the links that
  were not used. Treat an unused link like a password. Before a new device
  sends the code, Connect has to prove that it holds the key the link
  names; an address that cannot is sent nothing. The code is then sent
  sealed.
- **Sign-ins are never shared.** Each computer signs in to Claude, Codex
  and the others itself; only which subscriptions there are, and as whom,
  is told to your other computers. **API keys and your own tool servers
  are shared, sealed**: Connect keeps them but cannot read them.
- **Conversations are kept on the computer Connect runs on**, as a copy:
  `.octet/connect/mirror/`, one folder per machine and thread, readable by
  any device of your Connect. Attached files, pictures and project files
  are not in it.
- **The shared set is kept there too**: `.octet/connect/shared/` holds the
  newest version of each thing, and the second versions kept for you to
  pick. A thing that was removed is remembered as removed. API keys and
  tool servers are in it only sealed.
- **Connections are encrypted,** except from a computer to itself: Octet
  refuses any address that is not `wss://` unless it is this computer's
  own. Inside that, everything after the first greeting is sealed by Octet
  itself, also from a computer to itself
  ([What protects the connection](#what-protects-the-connection)).
- **Files.** On the computer Connect runs on, `.octet/connect` holds
  `hub.json` (the port, the address, the name, Connect's public key,
  whether new devices have to be let in, whether the address is public,
  and the name and tunnel it is published at) and
  `devices.json` (each device's name, level, public key and when it was
  last seen, and for one that waits its code and since when), and besides
  `mirror/` and `shared/` the file `grants.json`
  (the key for sharing secrets as handed to each computer, each sealed for
  that computer alone), `tries.json` (the refused tries of about the last
  day, counted by the hour, and the time and address of the last one; no
  code and no key), and, when it is published,
  `cloudflare/` ([Reaching Connect without Tailscale](#reaching-connect-without-tailscale)).
  On every joined computer it holds `joined.json`
  (which Connect, and as whom), two small files of the link, and
  `shared.json` (where this computer stands with the shared set).
  Temporary files for *Copy from this PC* live under `.octet/project-send/`
  (`out/` while packing, `in/` while receiving), are deleted once finished
  (or after ten quiet minutes while receiving, one hour if left unfetched,
  or on restart), and are removed by `octet uninstall`; Connect's mirror
  keeps no copies of project files.
- **The phone app**, on the computer Connect runs on: `.octet/connect/app/`
  holds the newest version Connect fetched, `Octet-<version>.apk`, with
  `Octet-<version>.json` beside it (its version, size, checksum and Octet's
  signature for it), and `checked.json` (when Connect last looked for a
  newer one, and what it found). Older versions are removed.
  `octet connect remove` deletes the folder. See
  [Updates of the phone app](#updates-of-the-phone-app).
- **On a phone**: its place in your Connect and its key, sealed by
  Android's key store, and nothing of your conversations; see
  [What is kept on the phone](#what-is-kept-on-the-phone).
- **Logs.** Connect's log (`.octet/logs/hub.log`, or the system's journal
  where the system runs Connect) says which device arrived, left, joined,
  was removed or was turned away, which waits to be let in and whether it
  was let in, which address was paused after too many failed tries,
  whether new devices have to be let in from now on, when Connect was
  published or unpublished and how its tunnel did, that a pairing link
  was made, which shared thing changed, by its kind and name, and what
  came of looking for a newer phone app (once, until it changes). What
  Cloudflare's program itself says goes to
  `.octet/connect/cloudflare/cloudflared.log`. A machine's
  `.octet/logs/link.log` says when it was connected, which device opened a
  connection, every request that changed something or was refused, by its
  name and thread, and what of the shared set it sent or took in. Neither
  log ever holds a message's text, what was typed into a terminal, the
  content of a shared thing, a pairing code or a key; an API-key account
  is named by its id.

### Risks, said plainly

Connect is one place from which every joined machine can be driven.
Whoever takes over the server, or your user account on it, can do on your
PC whatever a device that may do everything can do there: start threads,
answer the AI's questions, type into a terminal as you. A thread that runs
on the server also runs with whatever the server's accounts and files
allow.

Because Connect keeps a copy and shares your settings, three more things
to know:

- **The computer Connect runs on holds a copy of all your conversations**
  and, like every computer that runs threads, can read your API keys and
  tool-server tokens. Whoever takes it over can read both.
- **A computer set to `everything` can change what all of them follow.**
  Skills, working rules and agents are instructions for the AI, and they
  are shared: whoever takes over one such computer can change them on all
  your computers. That is why one set to `look` or `copy` takes no part.
- **Removing a device does not take back the keys it already received**:
  run `octet connect new-key` afterwards, and change the keys at the
  service if that matters ([above](#api-keys-and-tool-servers-sealed)).

What is done about it:

- Connect listens only on the server's own address (`127.0.0.1`). There is
  no setting for another one. What your devices reach is put in front of
  it either by Tailscale, inside your own Tailscale network, and never by
  `tailscale funnel`, or, on a name of your own, by Cloudflare's tunnel,
  which Connect itself runs and which passes on that one name only.
- Every device proves who it is with its own key, and checks Connect's key
  before it says anything. Connect's files hold no private key.
- What travels is sealed by Octet itself, so neither Cloudflare nor
  Tailscale can read or change it; on a public name every new device has
  to be let in, and tries are limited and counted
  ([What protects the connection](#what-protects-the-connection)).
- *What Connect may do here* is checked on each machine itself. A machine
  set to `look` or `copy` cannot be driven through Connect, whatever
  Connect says.
- A device can be removed and is cut off at once.
- Everything another device changed on a machine is written to that
  machine's own log.

And one more: **on a name of your own, Connect can be reached
from the whole internet.** Anyone can try it; what stands in the way is
the keys, the pairing links, letting new devices in, and the limits on
tries. Until you have used it for a while, set your PC to `look` when you
do not need to drive it from elsewhere.

### All the commands

| Command | Does |
|---|---|
| `octet connect setup` | start Connect on this computer, the one your other devices connect to. Safe to run again |
| &nbsp;&nbsp;`--name <name>` | what this Connect, and this computer in it, is called |
| &nbsp;&nbsp;`--port <port>` | the port on this computer that Connect listens on (47600 unless said) |
| &nbsp;&nbsp;`--tailscale` / `--no-tailscale` | use Tailscale without being asked / leave Tailscale alone |
| &nbsp;&nbsp;`--https-port <n>` | the port Tailscale passes on to Connect (443 unless said) |
| &nbsp;&nbsp;`--address wss://…` | an address you have set up yourself, instead of Tailscale |
| &nbsp;&nbsp;`--public <name>` | publish Connect at a name on your own domain, through Cloudflare, without being asked how (as `octet connect publish <name>`) |
| &nbsp;&nbsp;`--no-qr` | print the first pairing link without the QR code |
| `octet connect start` | start Connect again after it was stopped |
| `octet connect stop` | stop Connect; nothing is forgotten |
| `octet connect publish <name>` | let your devices reach Connect at `wss://<name>`, a name on your own domain, through a tunnel run by Cloudflare's own program (`--yes`: answer every question but replacing a DNS record; `--no-qr`: the sign-in's address only). With the name it has already: only checks it from outside |
| `octet connect unpublish` | take Connect off that name: the tunnel stops; every device but the server loses its way in (`--yes` skips the question) |
| `octet connect approval on` / `off` | whether a new device has to be let in after its pairing link (on the computer Connect runs on; always on while the address is public) |
| `octet connect pair` | print a one-time link that lets a new device join, in a terminal also as a QR code for a phone (`--look`: it may only look; `--no-qr`: the link only). When new devices have to be let in, it then waits at the server for the device and asks you (`--no-wait`: it does not) |
| `octet connect join <link>` | join this computer to a Connect (`--name <name>`; `--window-only`: it reaches the others and cannot be reached); when it has to be let in, it shows the code and waits |
| `octet connect leave` | take this computer out of its Connect; threads stay |
| `octet connect status` | whether Connect runs here, its address and whether it is published, who is connected, whether new devices have to be let in, how many wait, the refused tries of the last day, what this computer is joined to, and how its link is doing |
| `octet connect devices` | the devices that may come in, and first those that wait to be let in, with their codes (`--let-in <name>` / `--refuse <name>`: decide on one that waits; `--remove <name>`: cut one off; for a computer that runs threads and may do everything it also says to run `octet connect new-key`) |
| `octet connect remove` | take Connect off this computer: unpublished, stopped, its list of devices and keys deleted (`--yes` skips the question) |
| `octet connect shared` | what your computers share: the counts, what changed last, what is not shared from here, and the second versions kept, numbered |
| &nbsp;&nbsp;`--use <n>` / `--drop <n>` | put kept version *n* in use on all your computers / throw it away |
| `octet connect new-key` | make a new key for sharing secrets and give it to every joined computer (run after removing a device) |
| `octet connect app` | the phone app Connect keeps for your phones, and when it last looked for a newer one (on the computer Connect runs on) |
| &nbsp;&nbsp;`--check` | look for a newer one now |
| `octet machines` | the machines of your Connect: on, off (since when) or closed to other devices, whether their conversations can be read from Connect's copy, and which one this is |
| `octet --on <machine> <command>` | run a command against another machine (its name or id) |
| `octet settings connect` | what your other devices may do on this computer; `octet settings connect everything`, `look` or `copy` changes it |
| `octet search <words> --everywhere` | search the threads of every computer, those that are off in Connect's copy |
| `octet account add <service> --account <id>` | sign this computer in to a subscription one of your other computers has, under the same id |
| `octet mcp keep-here <name>` / `share <name>` | keep a tool server on this computer only / share it again |
| `octet settings projects-dir <folder>` | where projects cloned onto this computer go (`default`: `projects` in your home folder) |
| `octet settings allow-setup <folder>` / `forbid-setup <folder>` | let a project's set-up command run in new thread copies on this computer / stop it |

### Known limitations of Octet Connect

- **A joined PC is reached, copied and kept in step only while Octet's
  background part runs there.** It runs while the app or the terminal
  screen is open, and once it runs on a joined machine it stays. *Start
  Octet when I sign in* (`octet settings start-with-computer on`) starts
  it with the computer, so the PC can be reached without opening Octet
  first.
- **A thread read from Connect's copy cannot be saved as a file**
  (`octet export` is refused there, and the app does not offer it), and
  it has no pin, no *Changes* and no terminal.
- **There is no terminal command for cloning or copying a project** from
  this PC onto another computer, nor for *Continue on…*: they are done
  from the app.
- **An upload cannot be cancelled once it has started.** Removing its
  chip only hides it; the file still arrives on the other computer.
- **The first message of a thread whose copy runs a set-up command waits
  for it**, up to ten minutes, and the window shows only "Getting this
  thread's copy ready…" meanwhile.
- **The device's one key both signs and opens sealed boxes**: the key
  pair a computer proves itself with is also the one the key for sharing
  secrets is sealed to.
- **Every machine's conversations are copied**; no switch keeps one out.
  The computer Connect runs on has its conversations on its disk twice.
  Old archived threads are never dropped from the copy, and every time a
  machine's link starts it lists all its threads again.
- **Removing a device does not take back what it received**; run
  `octet connect new-key`. Connect is trusted to say which computers are
  yours ([sealed](#api-keys-and-tool-servers-sealed)).
- **Signing in from the app or with `--account`** works for Claude Code
  and Codex only; for the others, sign in on that computer itself.
  `octet --on <machine> account add` is still refused.
- **GitHub cloning carries only what Git tracks; `.gitignore`d files such
  as `.env` stay behind either way.** *Copy from this PC* carries
  never-committed files not named in `.gitignore`, while `.gitignore`d
  files such as `.env` still have to be put into the project folder there
  once yourself.
- **Copying a project from this PC has a few limits:** it is a one-time
  copy, not a sync (it does not update an existing copy), up to 2 GB per
  folder, nested git repositories inside the folder are left out, and
  never-committed files not named in `.gitignore` travel (sealed, only to
  your own computer).
- **Not shared:** hooks, automations, `start-with-computer`, `stay-on`,
  the downloaded speech models, the dictation service and microphone, and
  pane layout (each stays with its computer or device on purpose; the
  [table](#one-set-of-settings-for-all-your-computers) says which).
- **When the computer Connect runs on is off**, nothing is kept in step
  and no copy can be read: the copy lives there.
- **Damage to the copy on Connect's disk** that keeps the number of lines
  is not noticed (there are no checksums).
- **Left for later:** moving a thread that is running from one computer
  to another; bringing `.env` and the like from the PC to the server;
  dropping old archived threads from the copy.
- **The phone app** has limits of its own, listed under
  [Known limits of the phone app](#known-limits-of-the-phone-app).
- **Connect as a service the system keeps running exists on Linux only.**
  On Windows it is a background program you start by hand
  (`octet connect start`), meant for trying things out; it does not come
  back after a restart, and neither does the tunnel of a name of your own,
  which runs only while Connect does.
- **Three ways to reach Connect:** a name on your own domain through
  Cloudflare, Tailscale, or an address of your own that you give with
  `--address`. **An address given with `--address` counts as public
  unless it is on the computer Connect runs on or ends in `.ts.net`**:
  Octet cannot tell who can reach it, so new devices then always have to
  be let in, also behind a reverse proxy of your own that only your own
  network reaches. Another `127.x` address than `127.0.0.1`, and an
  address in your home network, count as public too.
- **After publishing, devices that joined through another address must
  join again**: Connect does not hand them the new one.
- **The tunnel, the DNS record and the API token stay in your Cloudflare
  account** after unpublishing; delete them there
  ([Reaching Connect without Tailscale](#reaching-connect-without-tailscale)).
- **What the sealing leaves visible**: a device's first message (its id,
  kind, Octet version and what it can do, and whether it asks for alerts
  and is quiet, as a phone's connection for notifications does) and the
  sizes and times of
  everything; the small messages that keep a connection alive can be told
  apart by their size.
- **The 64 greetings at once also count the server's own programs**, so
  very many addresses at once could keep Connect busy; one address cannot
  (30 a minute).
- **A waiting device that is off when it is refused** (or when its ten
  minutes run out) is not told: when it comes back, Connect does not know
  it, says so, and counts that as a failed try from its address. The app
  then shows that sentence as a stopped connection and keeps its place
  until you choose *Leave*.
- **`octet connect pair` at the server asks about the first device that
  starts waiting**: with two links out at once, it may ask about the other
  one (it shows the name and the code, so you can tell).
- **A device that is in cannot ask for more rights**: to make one that may
  only look into one that may do everything, it leaves and joins again
  with a new link, as a new device.
- **Whether new devices have to be let in is said in a terminal only on
  the computer Connect runs on** (`octet connect status`). In the app,
  every device that is in shows it under *Address*, but only while it is
  connected, and not from a Connect of an earlier version.
- **A device that joined as a window only** and was stopped with Ctrl+C
  while it waited does not say in `octet connect status` that it waits; a
  computer does.
- **A download of Cloudflare's program stopped with Ctrl+C** can leave a
  `.part` file in `.octet/connect/cloudflare/`; the next fetch overwrites
  it.
- A command under `--on` does not try again after a lost connection.
- Leaving from the app while Connect cannot be reached does not tell you
  that Connect still lists this computer. (`octet connect leave` does.)

### Tried and not tried

What was and was not tried with the phone app is listed under
[The phone app: tried and not tried](#the-phone-app-tried-and-not-tried).

**What the automated tests cover.** They run on this project's Windows
PC, and on GitHub's Windows and Linux machines on every push, with every
Octet in a scratch folder, Connect on this computer's own
address, a stand-in for the AI and a stand-in for Tailscale:

- Connect itself: joining with a link works once; an address that is not
  your Connect is never sent the code; who may not come in is told why; a
  window reaches a machine; a removed device is cut off; only a device
  that may do everything manages devices; a connection that falls silent
  or too far behind is closed; connections come back after Connect was
  stopped and started; long messages arrive whole; nothing secret is
  written under Connect's folder; an unencrypted address is refused unless
  it is this computer's own.
- Two Octets joined with the real commands, one driven from the other;
  every request held to the device's level and to the machine's switch;
  removing and leaving.
- `setup` against the stand-in Tailscale: what it asks Tailscale, what it
  says when Tailscale is not ready, that it never replaces something else
  on the port, and that `remove` and `octet uninstall` take it back.
- From the terminal: `--on` with several commands, the terminal screen on
  another machine, and a connection that is cut and held back (and an
  answer that arrives twice), where nothing was lost and nothing done
  twice.
- The app's program side and the page, against a stand-in.

**Tried by hand, with the real `octet` program in scratch folders on one
PC:** `connect status` with nothing set up; `setup` with a name, a port
and an address; `pair` and `pair --look`; `join` from a second scratch
folder; both listed as connected; the same link refused the second time;
`settings connect look` and a wrong word; `devices --remove`, after which
the removed computer's status said so within 7 seconds; `leave` refused on
the computer Connect runs on; `setup` and `remove` against the stand-in
Tailscale (it was asked `status`, `serve status` and the one `serve`
command, nothing else; a second `setup` changed nothing); `machines`;
`--on server` with `account list`, `threads` and `run`; `--on server
account add` refused; `--on` with a name nobody has; `connect devices`
from the joined computer.

**Tried in the real app** (a development build, two scratch Octets on one
PC, a stand-in for the AI, and a small program between them playing the
network cable): *Settings → Connect* before joining; a wrong link; joining
with a real link; machines and devices listed; the row of choices over
the list; *Runs on: Server* changing the model and account choices; the
server's folder list; a thread started on the server; steering; stopping;
approving a command; *Changes* and a commit in the server's repository; a
terminal in the server's folder; the PC "switched off" in the middle of an
answer (the app and the PC's Octet stopped) — the server finished, and
the app showed the whole answer once when it came back; the cable pulled
in the middle of an answer — afterwards every step was there once, in
order, and the message had been sent once; the cable pulled while nothing
was happening — the thread said within half a second that the server
cannot be reached, sending was off, and it came back by itself. Also:

- **Removing the PC while the app was open.** The PC's device was removed
  on the server with `octet connect devices --remove`. The app was cut
  off (seen within half a second of looking), the message box of the
  server's thread no longer sent, and *Settings → Connect* said why:
  "This device was removed from Connect. Join again with a new pairing
  link.", with a line on how to join again.
- **A device that may only look.** The PC left from the app (the question
  says the threads stay; afterwards the window was as for one computer)
  and joined again with a link from `pair --look`. The server's thread
  could be read; there was no message box and no terminal, only "This
  device may only look at Server."; *Settings* said so and offered no
  managing of devices.
- The server's own line in the device list reads "Connect runs there" and
  has no *Remove*, and `devices --remove Server` on the server is refused
  with its sentence. The name field holds the PC's name. A folder on the
  server is shown with its whole path. After the app was closed and
  started again, the thread on the server that was open last was on
  screen by itself.

**The copy of conversations, the one set of settings, sealed keys,
subscriptions, projects and files elsewhere.** The automated tests
cover each part on its own and two or three Octets joined with the real
commands: the copy kept, put right after a gap and read while a machine
is off or closed; the shared set in every case of the rules above (only
there, only here, both, two versions, a newcomer, a removal, a thing not
shared from here); sealing, the key handed on, a new key, and a removed
device left out; subscriptions told and signed in under the same id;
cloning from folders on this disk with a stand-in for `gh`; uploads in
pieces; *Continue on…*.

Then a trial by hand, on 2026-11-18, with the real `octet` (a development
build), two scratch Octets on one PC ("Server" with Connect, and "PC"), a
stand-in for the AI and for the vendors' sign-in programs, and keys in
scratch files:

- **In a terminal:** set up and joined, the status lines on both; a thread
  on the PC was in Connect's copy ("1 machine, 1 thread, 2 KB"); with the
  PC's Octet stopped, `machines` said off and readable, `--on PC threads`
  listed from the copy, `search kingfishers --everywhere` found it, and
  `--on PC run` failed with its sentence. A Model Profile and a skill made
  on the PC were on the server after about 4 seconds. A thread on the
  server on that profile said "Skipped Claude Code (sonnet): Claude Code
  is not signed in on Server. …" and ran on Codex. The same skill changed
  on both while the PC's Octet was stopped: one in use, the other kept;
  `connect shared --use 1` settled it on both. An API key added on the PC
  was on the server within 12 seconds under the same id; searched for in
  both scratch homes, as text and in the form files use, it was in the two
  key stores only, and Connect's log named the account by its id only.
  `account list` on the server named the subscription the PC has, and
  `account add claude --account <id>` signed the server in itself under
  that id, with a login of its own. `connect new-key` gave the new key to
  2 computers. *Only keep a copy* on the PC: the server's `machines` said
  closed, the copy could be read, and back to `everything` the machine
  answered itself again.
- **Three flaws found there, two fixed:** which of two versions counted as
  the later one went by when Octet noticed a change, not when the file was
  changed (fixed: tried again, the right version was in use); `connect
  shared` showed raw names (fixed); a thread read from the copy cannot be
  saved as a file (left; see above).
- **In the real app** (a development build, driven by a test program; a
  third scratch Octet, "Laptop", for the last part): *Settings → Connect*
  with the card "Set up Server like your other computers", what each
  computer is signed in to, and what your computers share; **Sign in** for
  the server from the card (the server got the account under the PC's id;
  the card went away); a new thread on the server offering **Put
  pc-project on Server** with its three warnings (an unpushed commit and
  an uncommitted change were really there), cloned and chosen; a pasted
  picture sent to the server, named in the message and shown back from
  there; **Use this one** on a kept version; *Usage* with "Used on: This
  PC, Server". Then with the PC's Octet stopped and the app on the
  server: the PC's thread listed and read with its line and no way to
  send; search finding it, marked PC; **Continue on… → Laptop**, where the
  next message reached the AI with the earlier conversation in front; and
  the PC coming back while its thread was open: the line went away, nothing
  was shown twice, a message was answered.
- **Not looked at in the real app** (tested automatically only): the
  sign-in dialog with a vendor that asks for a code (the stand-in signs in
  at once); *Clone from an address…* typed by hand, and **Stop** on a
  clone; the set-up command's *Allow* line; a device that may only look; a
  closed machine (tried in a terminal only); dropping a file on the
  window; the tags on tool servers and skills.

**Not tried:**

- **A real server, and two real computers.** Everything above ran on one
  PC.
- **Linux by a person.** Linux cannot be built on the PC this was
  developed on. GitHub's automated checks build the Linux program and run
  every automated test on Linux on every push, Connect's included, but
  nobody has run Connect on a Linux computer: not the service that keeps
  Connect running, nor `stay-on` being registered during setup (the tests
  only write the service's file, they register nothing).
- **The real Tailscale.** Only a stand-in was used. What the real program
  answers, the texts it shows when a permission or a switch is missing,
  and one detail in particular are unconfirmed: whether `tailscale serve`
  passes this kind of long-lived connection (a WebSocket) through. If it
  does not, the set-up as described will not work until that is changed.
- **An encrypted connection that succeeds.** The tests only show that a
  certificate nobody signed is refused. (Later, devices reached a
  scratch Connect once over real TLS to Cloudflare; see below.)
- **The real Windows key store** (the tests keep keys in scratch files).
- **Real AI accounts through Connect.** Every thread in the trials ran on
  the stand-in.
- Under `--on`: most commands share one path and were not each run
  (`profile`, `agents`, `terminals`, `mcp`, `commit`, `push`, `pr`,
  `merge`, `rewind`, `search`, `automation` and others).
- An older Octet on one side and a newer one on the other; many devices
  at once; the real waiting times (two minutes for a machine that stays
  away, 5 minutes for a link).
- **The copy, the shared settings and the rest with anything real:** a
  real GitHub project (every "remote"
  was a folder on this disk), real vendor accounts and a real sign-in page,
  a thread on the server using a shared API key against a real service,
  the Windows Credential Manager holding the key for sharing secrets, a
  project's set-up command running again when a put-away copy comes back,
  the conversion of a computer's key for sealing checked against a
  published example (only against itself), copies of conversations of
  many gigabytes, a history over 64 MB read in one go, large shared sets,
  and many machines.

**The sealed connection, letting devices in, the limits, a name of your
own through Cloudflare.** The automated tests run on the same PC,
with two or three scratch Octets, a stand-in for Cloudflare's program
(it also plays Cloudflare's side of the tunnel, and refuses any call that
is not made the one way Octet makes it), and a stand-in for GitHub's
download server:

- **The seal**, through a program in the middle that records, reads and
  changes the traffic: nothing readable passes (no pairing code, no
  device name, no message); a middle with keys of its own gets nothing and
  is never sent the code; a bit flipped, a message sent twice, two
  swapped, one dropped or one made up each end the connection, nothing of
  it is passed on, and the device comes back by itself; a recorded
  greeting played again gets nowhere; a greeting from an Octet too old
  for the seal is refused, and a device meeting such a Connect says so
  and sends nothing more. The signed texts, the keys and the let-in code
  are pinned in the tests; the keys and the code were also worked out
  separately and match.
- **Letting in**: waiting with the same code on both sides, a waiting
  device able to do nothing, let in or refused from a device or at the
  server, ten minutes running out (also across a restart of Connect), at
  most 8 waiting, a public address always making devices wait, the limits
  per address and the pause, and the refused tries counted.
- **Publishing**: every step and every way a step fails, what is taken
  back, a DNS record replaced only after a yes typed at a terminal, the
  sign-in deleted in every case, the check from outside, `unpublish`,
  `remove` and `uninstall`; that no secret of the stand-in shows up in
  what Octet prints, its logs or `hub.json`; and that the fetch keeps only
  the right file.
- **An address given by hand**: a name of a domain counted as public
  (with setup's sentence, and `approval off` refused), `127.0.0.1` and a
  `.ts.net` name not; an address given before this rule held to it by
  the next `setup`.
- **Alerts**: a thread finishing on one scratch Octet reaching a
  listening window of another through Connect, and not a window that did
  not ask; an alert from anything but a computer's own connection
  ignored; the quiet pace (slow pings, a long silence allowed) on both
  sides; every device told whether new devices have to be let in, and
  told again when that changes; a listening line saying it stopped,
  whichever of the two ways a removal reaches it comes first.

**Tried by hand, with the real `octet` program in scratch folders on one
PC:** `approval on`; `pair` at a terminal staying and asking, `join`
waiting with the same code, `devices --let-in`; `publish` against the
stand-in, once stopped with Ctrl+C at the sign-in (nothing was left but
an empty folder) and once all the way through (the tunnel made, the name
pointed at it, the check from outside, no `cert.pem` left), `status`
saying it is published and connected, and `unpublish`. In the real
Windows app: waiting with its code in *Settings → Connect* and let in from
a terminal; a third device let in from the app's dialog; a fourth refused
from the list; the refused tries shown under *Address*.

**A trial of all of that, on 2026-11-24**, on the same PC, with
three scratch Octets, the stand-in for the AI, and the stand-in playing
Cloudflare's program and Cloudflare's side (passing connections on to
Connect the way Cloudflare does, with the address they came from):

- **The server, published**: `octet connect setup --name Server
  --no-tailscale --public octet.example.com`, run without a terminal (so
  `--public` counted as the yes), went through every step: signed in,
  the tunnel made, the name pointed at it, the tunnel connected, "Checked
  from outside: octet.example.com reaches this Connect.", the sign-in key
  deleted, "Its address is public, so new devices always have to be let
  in.", and the first pairing link. `octet connect status` then said it
  was published and the tunnel connected (4 connections).
- **A PC joining through the tunnel** waited: "Waiting to be let in. … check
  that it shows this code: 10EM-96TR". Meanwhile it could reach nothing on
  the server; the refusal named the same code. On the server, `octet
  connect devices` listed PC as waiting with the same code, 10EM-96TR,
  worked out there on its own. After `octet connect devices --let-in PC`
  ("PC is in now."), the waiting `join` said "PC is in." by itself, and
  from the PC `octet --on Server run …` ran a thread on the server.
- **A stranger with a new link** waited with its own code and was refused
  everything it tried (`--on Server threads`, `machines`, `connect
  devices`, `connect pair`): "This computer has not been let in to your
  Connect yet. …". The PC, which may do everything, listed it first and
  refused it ("Stranger was not let in."); the stranger's `join` ended
  with "This device was not let in.", and it was no longer joined: its
  key and its record were gone. The server still counted 2 devices.
- **The phone** (the virtual phone, installed afresh): *Join your
  Connect*, a pasted link, then *Waiting to be let in* with its code
  EGYF-Z19Y large; the PC listed it as a window only with the same code
  and let it in, and the phone went on by itself to its list,
  "Connected · up to date". A message typed on the phone into the
  server's thread was answered there. Its notifications are under
  [The phone app: tried and not tried](#the-phone-app-tried-and-not-tried).

**The real Cloudflare, once, on 2026-11-24:**

- **Cloudflare's program** `cloudflared-windows-amd64.exe` 2026.10.7 was
  downloaded by hand, the way Octet would: GitHub's release page
  answered with one redirect to `https://release-assets.githubusercontent.com/`,
  and the file was 55,390,512 bytes with exactly the SHA-256 Octet has
  pinned. It was deleted again afterwards. (Octet's own download code was
  not run against GitHub: it runs only inside `publish`, which then goes
  on to the sign-in.)
- **The real program took each of Octet's command lines**: `--version`
  (2026.10.7), `login --help`, and `create -o json --credentials-file …`,
  `route dns …`, `delete --credentials-file …` and `cleanup …`, each after
  Octet's own `tunnel --config … --origincert …`. Each of the last four
  stopped where it needs a sign-in, saying it could not find a
  certificate, and named only the place Octet gave it (`--origincert`),
  never a folder of its own choosing. Nothing else was written, and no
  `.cloudflared` folder appeared in the user's own home. Seen there: with
  `-o json` the program writes its errors as lines of JSON.
- **A throw-away "quick tunnel"** of Cloudflare's, which needs no account
  (not the named tunnel `publish` makes), passed a random name under
  `trycloudflare.com` on to a scratch Octet for about 13 minutes. Given
  to `setup --address`, that name counted as
  public, with "Octet cannot tell who can reach ‹name›, so it treats it as
  public. …".
- **Through it, over the internet:** another scratch Octet joined over
  real TLS to Cloudflare and a real WebSocket, carrying Octet's sealed
  messages: it waited 0.5 s after the command, with the same code on both
  sides, was let in, and a thread it ran there answered in 0.8 s. A
  message of 400,000 characters went through in 1.4 s (its answer of
  400,037 characters came back whole), and a 3 MB file in 4.3 s.
- **Where a try comes from**: a used link tried again was refused, and
  Connect's `status` named an internet address as where that refused try
  came from, not `127.0.0.1`: Cloudflare hands Connect the real source.
- **The phone through it**, over the virtual phone's own internet
  connection (not the cable): joined, waited with the same code on both
  sides, let in, its list showed that Octet's threads. With *Stay
  connected for notifications* on, Octet's own process ended and the
  screen off, a thread finishing there was a notification on the phone
  **0.9 s** after the command. Then **ten and a half minutes** (630 s)
  with nothing to say: the phone kept the same connection through
  Cloudflare, speaking every 45 seconds, its line said "Octet is
  connected" throughout, and the next notification came **1 s** after
  its command, the screen still off and Octet still closed.

Found in this trial, and fixed since: the sentence a waiting device gets
when it asks something of another computer (`--on`) had a run of spaces
in the middle; it is one sentence with single spaces now, and a test
holds it. And an error that the real program's `create -o json` writes as
a line of JSON would have been shown as that raw line; it is now shown
as its message's own lines after "What its program said:", the stand-in
answers the same way, and a test covers it.

**Not tried of the sealed connection, letting in and a name of your own:**

- **A sign-in to Cloudflare, and everything after it**: a Cloudflare
  account, a domain of your own, a named tunnel and its DNS record. The
  real program's `login`, `create` and `route dns` were met only up to the
  point where they need the sign-in, and `publish` past its sign-in step
  has only ever run against the stand-in. The real sign-in page and the
  real DNS are unconfirmed, and Octet's sentences for what Cloudflare's
  program says there are taken from its documentation and source.
- **Octet's own download of `cloudflared`** from GitHub (only the same
  download by hand, above).
- **A quiet line for hours**, through Cloudflare or otherwise (the
  longest was the ten and a half minutes above, and 31 minutes on the
  PC).
- **Linux**: the lines that end a tunnel left from before and tie the
  tunnel to Connect's life there are built and tested only by GitHub's
  Linux checks, against the stand-in; never run on a Linux server.
- **The real server, a real phone, a phone on mobile data, and a phone
  maker's battery saver.**
- In the app: being refused or running out of time on the waiting
  device, *Cancel* while waiting (both tested automatically; on the phone
  only in the page, at phone width), and the Windows notification on
  screen.

## The phone app (Android)

Octet on an Android phone is a window into your
[Octet Connect](#octet-connect). It runs no AI program, and it holds no
subscription sign-in, no API key and no tool server's secrets: every
thread runs on one of your computers, and the phone shows it, sends your
messages there and answers the AI's questions there.

> This is new. It has been tried only in a virtual phone on the PC Octet
> is developed on (Android 17), against scratch Octets on that PC — never
> on a real phone. GitHub's checks build a trial version of it on every
> push and start it in GitHub's own virtual phone (Android 15), where it
> shows its pairing screen. 1.2.0 is the first release with the phone
> app (`Octet.apk`, built and signed by GitHub). See
> [The phone app: tried and not tried](#the-phone-app-tried-and-not-tried)
> before you rely on it.

### What you need

- A Connect that is set up ([Setting it up](#setting-it-up)). The phone
  reaches it at the same address as your other devices: at a name of your
  own ([Reaching Connect without Tailscale](#reaching-connect-without-tailscale))
  nothing else is needed on the phone; through Tailscale, Tailscale must
  be on the phone too, connected to the same Tailscale network.
- An Android phone with a 64-bit ARM processor: the published file is
  built for that only. The app is made for Android 17. Android installs
  it from Android 7.0 on (the lowest version the app allows), but nothing
  older than Android 17 has been tried.

### Getting it

- **From the release page.** Every release from 1.2.0 on has `Octet.apk`
  on the
  [release page](https://github.com/AceRifle/octet/releases/latest), next
  to the Windows and Linux files. (Releases before 1.2.0 have none. GitHub
  builds the phone app only while the app's signing key is in the
  repository's secrets; see [Releases](#releases).)
- **The first install is by hand, once.** Either download `Octet.apk` on
  the phone and open it: Android asks whether the app you downloaded it
  with may install apps; allow it, and Android installs Octet. Or download
  it on your PC and install it over
  a USB cable with `adb install Octet.apk` (`adb` comes with Android's
  platform tools; the phone must have USB debugging switched on).
- **After that, updates come through your Connect**
  ([Updates of the phone app](#updates-of-the-phone-app)).
- **The first install from the release page has not been tried.** In the
  trials, apps built on this PC were installed into the virtual phone with
  `adb install`.
- **A phone app you built yourself must be removed once** before the
  released one can be installed: it is signed with another key
  ([Releases](#releases)).

### Pairing

1. **Make a code** on a computer of your Connect that may do everything:
   `octet connect pair` in a terminal prints the link and draws a QR code
   under it, or in the Windows app *Settings → Connect → Add a device…*
   ([The QR code](#setting-it-up)). `octet connect pair --look` makes one
   for a phone that may only look. A code works once, for 5 minutes.
2. **Open Octet on the phone.** Until it has joined, it shows only *Join
   your Connect*: "Scan the code your computer shows in Octet under
   Settings → Connect → Add a device." Tap **Scan the code**; Android asks
   whether Octet may use the camera. Point it at the code ("Point it at the
   code on your computer's screen."). Or paste the link under *Or paste
   the link* instead.
3. **Look before you join.** Once the camera has read a pairing code, the
   camera stops and the app says "The code leads to ‹address›." and "This
   phone will be called ‹name› there. You can change that below." (at
   first the name is the phone's model). **Nothing joins before you tap *Join*.** Another
   kind of code is not taken: "That is not an Octet pairing code." When
   the camera is not allowed: "Octet may not use the camera. You can paste
   the link below instead."

4. **When new devices have to be let in** (always at a name of your own),
   the phone then shows *Waiting to be let in* on its whole screen, with
   its code large, "Check that the device you let it in from shows this
   same code." and *Cancel*. Let it in from your computer
   ([Letting a new device in](#letting-a-new-device-in)); the phone goes on
   by itself. Refused, or not let in within ten minutes, it shows
   Connect's sentence on the pairing screen and can join again with a new
   code.

The phone joins as a device that is not a computer: it runs no threads,
and *Settings → Connect* on your computers lists it as *Only a window*.
The camera is only on while the scanner is on screen, and goes off when
the app goes to the background.

### What you can do from it

The phone shows the same screens as the Windows app, in one column: the
list, then a thread over it, then its changes or its terminal over that.

- **Every computer's threads in one list**, each marked with its
  computer's name. While a computer is off, its threads are read from
  Connect's copy, and say so.
- **Start a thread on a computer** (*Run on* in the strip under the message box),
  **steer** a thread while it works, **stop** it, and **approve** what the
  AI asks for, with *Allow*, *Allow for this thread* and *Deny* as large
  buttons.
- **Changes**, full screen, with *Commit* and the rest; and **a terminal**
  on that computer.
- **Attach files** from the phone with Android's own file picker; they
  are sent to the computer the thread runs on.
- **Sign a computer in** to a subscription from *Settings → Accounts*, as
  in the Windows app: the vendor's page opens in the phone's browser, and
  the sign-in runs on that computer.
- **Dictation** ([below](#dictation-on-the-phone)).
- **Notifications** when a thread finishes or needs you, also while
  Octet is closed, if you switch them on ([below](#notifications)).

Under the list a line says how the connection is: "Getting your threads…",
then "Connected · catching up…" and "Connected · up to date".

### One computer stands in

Much of Octet is about "this computer": its settings, its accounts, its
Model Profiles, where a new thread runs. A phone has no Octet of its own,
so one of your computers stands in for it. At the top of *Settings* the
phone says which ("These are Server's settings.", "New threads run on
Server too."), with **Change** to pick another computer that is on.

- **At first** it is the computer Connect runs on, once the phone reaches
  it; otherwise the first computer the phone reaches. Once you have picked
  one, the phone keeps that choice.
- **When it goes off** or cannot be reached, the phone waits a few seconds
  (connections come back one by one after a short break), then moves to
  another computer that is on and says so once, for example "Server is
  off. Showing PC's settings meanwhile."
- **When none of your computers is on**: "None of your computers is on
  right now. You can read what Connect kept of their conversations."

### What a phone does not offer

These are done at a computer, and the phone says where:

- **Adding an API key**: "API keys are added on one of your computers;
  your other computers then have them too."
- **Adding or changing a tool server**: "Tool servers are added, changed
  and removed on one of your computers. Here they can be tested and
  switched on or off."
- **Downloading or removing speech models**: "Speech models are downloaded
  and removed in Octet on Server, under Settings → Voice."
- **Bringing in chats** from Claude Code or Codex, **dropping files** on the
  window, choosing a folder or files with the computer's own dialog,
  opening a folder, a file or an editor, and saving a file.
- **Copying a project from this PC** (a phone holds no local projects;
  cloning from GitHub or an address onto a computer still works).
- **Updating or removing Octet on a computer.** (The phone's own updates
  are [below](#updates-of-the-phone-app).)

### The connection

- **When the phone loses its connection to Connect**, a line says "This
  phone is not connected to your Connect right now. Octet keeps trying."
  What is on screen stays, and can be read. When the connection is back,
  the phone catches up by itself, and the line under the list says
  "Connected · up to date" again.
- **When the phone was removed from Connect** (*Remove* in *Settings →
  Connect* on a computer, or `octet connect devices --remove <name>`), it
  shows "This device was removed from Connect. Join again with a new
  pairing link." with **Pair again**, which forgets the old pairing and
  shows the pairing screen.
- **Leaving from the phone**: *Settings → Connect → Remove this phone from
  your Connect* ("Your computers and their threads stay as they are.") →
  **Remove…**, asked once: "This phone no longer sees your computers. To
  come back later, pair it again with a new link." The phone asks Connect
  to forget it, then forgets its pairing. When Connect cannot be reached
  at that moment, or the phone may only look, Connect still lists it:
  remove it there.

### Notifications

The phone can tell you when something happens on one of your computers
while Octet is not on its screen, also after you have closed it.

- **The switch** is *Stay connected for notifications*, in *Settings →
  General* under *This phone*. It is shown only on a phone that has
  joined a Connect, and it is **off until you switch it on** (also after
  the phone joins again). Under it: "Tells you when a thread on one of
  your computers finishes, needs an answer, or has run out of usage,
  also while Octet is closed."
- **Switching it on**, Android asks whether Octet may send you
  notifications (Android 13 and later). If you do not allow it, the switch
  stays off and the page says: "Android does not let Octet show
  notifications. To allow them, open Android's Settings, then Apps →
  Octet → Notifications, and switch this on again."
- **What it costs**, as the page says: "While it is on, Android shows a
  permanent line for Octet among your notifications, and it uses some
  battery." The line says "Octet is connected" or "Octet is
  reconnecting…", without a sound, at Android's "minimum" importance
  (its channel is *Connection*). Behind it the phone keeps one quiet
  connection to your Connect open: it sends a small message every 45
  seconds, and takes the connection as lost after two minutes in which
  nothing came. It holds no wake lock of its own, and while the phone has
  no network it waits for Android to say there is one again.

**What arrives** are the alerts your computers already make, the same
ones Windows shows as notifications on the computer itself: "Finished:
‹title›", "Needs your answer: ‹title›", "Stopped with a problem:
‹title›", "Out of usage: ‹title›", and "Could not start: ‹name›" for an
automation. They follow that computer's own rule: only while the
`notifications` switch is on ([Switches](#switches)); a finished turn
only when it ran at least 20 seconds or was an automation's that nobody
had open (a quick answer is taken to have been watched as it came); and
a sub-agent's turn ending never alerts.

- **On the phone** each one shows as "‹computer›: ‹title›" with its text,
  on the channel *Threads*. A newer alert of the same thread replaces the
  one before.
- **A tap opens Octet on that thread**, also when Octet was not running,
  and the notification goes away. An alert without a thread just opens
  Octet.
- **Nothing is shown while Octet is on the phone's screen**: the page
  shows its own message there. In *Settings → General* you can also skip
  phone alerts while you are active at the desktop, choose which alert
  kinds are sent, and mute alerts for a single thread. Unsent message
  drafts also sync across your devices over Connect (the newest edit wins).
- **It goes on** after Octet is swiped away from the recent apps, after
  the phone restarts (without Octet being opened), and after Octet is
  updated. The connection runs in a process of its own,
  `app.octet.mobile:listen`, which is what you see in Android's lists and
  logs.
- **No Google service is involved**: there is no push service. The alert
  goes from the computer through your Connect to the phone, over the same
  sealed connection as everything else. Connect passes it on at once and
  keeps none of it (it cuts a title after 300 characters and a text after
  2000). A phone that may only look gets them too.

**What stops it**:

- switching it off: the permanent line and the connection end at once;
- leaving Connect from the phone (*Settings → Connect → Remove…*);
- the phone being removed at Connect: at once when the phone is
  connected at that moment, otherwise at its next try (the wait between
  tries is at most five minutes; a phone that could not be reached
  silently is taken as lost after two minutes);
- notifications switched off for Octet in Android's settings: noticed the
  next time Octet is opened, which then switches it off with the sentence
  above. Until then the connection runs on with nothing it may show;
- Android's *Force stop* in Octet's app info: it stays off until Octet is
  opened again, also across a restart of the phone (Android holds back
  starting it until then).

In each of the first four cases the switch is off afterwards.

### The phone's own habits

- **Back** closes an open dialog or menu first; then the terminal or the
  changes; then the thread, back to the list. On the list it sends Octet
  to the background, where it stays as it was.
- **When Android has stopped Octet** in the background, opening it again
  shows the thread that was open, with the list under it (changes and the
  terminal are not opened again); from the list, the list.
- **The keyboard**: the message box sits above it. Opening a thread does
  not bring up the keyboard; starting a new one does.
- **In a terminal**, the phone's keyboard types as on a computer. Keys from
  a keyboard plugged into the phone are read one by one, so that nothing
  is typed twice (tried with keys sent the way such a keyboard sends them,
  not with a real one).

### Dictation on the phone

On the phone, too, you can say a message instead of typing it. The phone
records; the computer that stands in ([above](#one-computer-stands-in))
turns the recording into text, with its own speech model or with OpenAI,
Grok or OpenRouter and one of its own API-key accounts. The microphone is
only there when the Octet on that computer can do this.

- **Off until you choose**, as on a computer: the first press of the
  microphone records nothing and opens *Settings → Voice*: "Dictation is
  off. Choose where your speech is turned into text, then press the
  microphone." The page says what happens: "What you say is recorded on
  this phone and sent to Server through your Connect, to be turned into
  text there. Server does not keep it."
- **Under *Transcribe with*:** *Off*; *On Server* (under "With its own
  speech model"); or OpenAI, Grok or OpenRouter (under "A cloud service,
  with an API key of Server"). A service needs an API-key account for it
  on that computer; without one the phone says so, for example "Server has
  no API key for OpenAI yet. API keys are added on one of your computers;
  your other computers then have them too." With a service the page says
  that the computer sends it there: "After you stop talking, Server sends
  the recording and your own words to OpenAI. OpenAI bills the API key of
  this account."
- **Speech models are those of that computer**, listed from there, and
  downloaded and removed in Octet on that computer. With none there:
  "Server has no speech model yet. Download one in Octet on Server, under
  Settings → Voice."
- **The microphone question.** The first time you dictate, Android asks
  whether Octet may record audio. When it is not allowed: "Android is not
  letting Octet use the microphone. Open Android's Settings → Apps → Octet
  → Permissions → Microphone, and allow it."
- **Dictating**: tap the microphone (*Dictate*) and speak; tap again
  (*Stop and write it down*) when you have finished: "Writing down what
  you said…", and then the words are in the message box, where the cursor
  is. What you typed meanwhile is kept. *Throw away* drops it. The words
  are never sent by themselves.
- **Going to the background while Octet listens** throws the dictation
  away: nothing is written. One that is already being written down goes
  on.

Where the recording goes:

- Nothing is sent while you speak. When you stop, the recording goes
  through your Connect to that one computer, in pieces. There it is held
  in memory only, beside Octet's background part, and dropped as soon as
  it has been turned into text (whatever came of it), when you throw it
  away, or after two minutes in which nothing more of it arrived. It is
  never written to that computer's disk or a log, nor to the copy of
  conversations.
- The text comes back as the answer, to the phone only, and is kept
  nowhere.
- With a service, that computer sends the recording with the key of its
  own account. The key is read there for that one request and never
  leaves that computer. A subscription is never used.
- That computer's log of other devices names each step (`dictation_put`,
  `dictation_write`, `dictation_stop`), never what it carried.
- Where dictation goes and your languages are kept by the phone.

### Updates of the phone app

A phone app cannot quietly replace itself on Android. So **the computer
Connect runs on fetches the phone app for your phones**:

- It looks for a newer `Octet.apk` in the newest release when Connect
  starts, then every six hours, and 30 minutes after a look that failed
  because GitHub could not be reached. `octet connect app --check` looks
  at once, and it looks also while no phone is paired.
- A newer one is downloaded, checked against Octet's own release signature
  (`Octet.apk.sig`, the same check as for Octet's other updates), and only
  then kept in `.octet/connect/app/`. Older versions are removed. A file
  that fails the check is not kept ("The phone app ‹version› failed its
  signature check, so it was not kept.").
- `octet connect app`, on that computer, says what it keeps and when it
  last looked, for example "Phone app kept for your phones: 1.5.0." and
  "Last looked for a newer one 5m ago.". `octet connect status` has the
  first line too. On a computer that only joined, `octet connect app` says
  "The phone app is kept on the computer Connect runs on. This computer
  only joined one (at ‹address›)."

On the phone:

1. The phone asks Connect when it starts, when it comes to the front, when
   its connection is back, and every three hours. When Connect keeps a
   newer version, a bar says "Octet 1.5.0 is ready." with **Install** and
   **Later**. *Later* puts it away.
2. **Install** fetches it from Connect, in pieces: "Getting Octet 1.5.0
   from your Connect… 44%". When the connection breaks off, the bar says
   so, and the next *Install* goes on where it stopped. The phone checks
   the size, the checksum and Octet's release signature itself; a file
   that fails is thrown away and never handed to Android ("The Octet
   ‹version› that came from your Connect is not signed by Octet, so it was
   not installed.").
3. **The first time**, Android does not let Octet install updates yet:
   "Octet 1.5.0 is ready. Android will first ask whether Octet may install
   updates. Allow it, come back, and tap Install again." Android shows its
   own question; allow installing from this source, come back to Octet and
   tap *Install* again.
4. "Android now asks you to confirm." Android asks whether to update the
   app; tap *Update*. Android installs it only if it is signed with the
   same key as the app that is there. Afterwards Octet runs the new
   version, **still paired**.
5. *Settings → General* says which version the phone runs, for example
   "Octet 1.5.0. Updates come through your Connect."

### What is kept on the phone

- **Its place in your Connect**, in the app's own private folder:
  `connect/joined.json` (which Connect, and as whom) and the phone's key
  for Connect, sealed (`connect/device.sealed`) with a key that is made in
  Android's key store and cannot be taken out of it. Leaving and *Pair
  again* delete both.
- **No backup.** Android's backup is switched off for Octet: nothing of it
  goes into a backup of the phone or onto a new phone, so a new phone is
  paired anew.
- **Your choices**, kept by the page: which computer stands in, the list's
  filter, the thread that was open, where dictation goes and your
  languages.
- **While an update comes**: the one file `Octet.apk` in the app's cache
  (`cache/update/`), until the app runs that version.
- **While *Stay connected for notifications* is on**: the small file
  `files/stay-connected` in the app's folder, which says that it is on
  (it holds only where the app's folder is). The phone's key for Connect
  is opened for the quiet connection in memory only. Notifications
  themselves are Android's, until you or a tap clear them.
- **Not kept**: your conversations (the phone reads them from your
  computers, or from Connect's copy, while it runs), recordings and
  dictated text, a pairing link once it was used, and any subscription
  sign-in, API key or tool server's secret.

### The phone app: tried and not tried

**Tried**, on 2026-11-18 and 2026-11-19, in the virtual phone
`Octet_API_37` (Android 17, x86_64) on the PC Octet is developed on,
against scratch Octets on that PC ("Server", with Connect, and "PC"), a
stand-in for the AI, and the virtual phone's cable instead of Tailscale.
Taps and key presses were sent to the virtual phone from the PC:

- **Pairing**: by a pasted link, and by scanning a QR code with the virtual
  phone's camera, pointed at a picture of the code; Android's camera
  question; nothing joined before *Join*.
- **The list**: both computers' threads, each marked; "Connected · up to
  date"; PC's threads read from Connect's copy while PC was off.
- **Working on Server from the phone**: a new thread; an approval with the
  three large buttons; *Steer*; *Stop*; *Changes* full screen and a
  commit; a terminal, typed on the screen keyboard and with twenty keys
  sent the way a plugged-in keyboard sends them.
- **A picture attached** from Android's file picker, and shown back in the
  thread.
- **Signing PC in to Codex** from the phone, with a stand-in sign-in, as
  far as the phone's browser opening.
- **A computer going off**: Server's background part stopped, and the
  phone moved to PC and said so once.
- **The connection cut and back**: the sentence, then "Connected · up to
  date" again within fourteen seconds, the list as it was.
- **Removing the phone** with `octet connect devices --remove`: one line on
  the computer, the removed screen on the phone within five seconds, and
  *Pair again*.
- **Back, the keyboard**, and Octet stopped completely by Android, then
  opened again in the thread that was open.
- **Updates**: a 1.4.0 app updated to 1.5.0 through a scratch Connect that
  had fetched 1.5.0 from a stand-in for GitHub, both signed with a scratch
  release key instead of Octet's own: `octet connect app` and `status`,
  the bar, the fetch, Android's two questions, the new version still
  paired, *Later*, and the version in *Settings → General*. Also: a file
  signed by another key, a file cut short, and Connect going away in the
  middle (the next *Install* went on where it stopped).
- **The release file** built for phones, signed with a scratch Android key
  by `sign.mjs`, installed and started in the virtual phone (which ran it
  by translating 64-bit ARM) by `smoke.mjs`.
- **Dictation**, with a pretend microphone that plays a recording: with a
  stand-in for OpenAI on the PC and a made-up key; Android's microphone
  question refused and allowed; the words at the cursor, with what was
  typed meanwhile kept, and nothing sent; throwing away; going to the home
  screen while listening; *On Server* without a speech model; and *On
  Server* with a real speech model (Canary 180M Flash, in an `octet` built
  with the speech engine), where the recording was written down word for
  word. Afterwards, nothing of the recording or the words was found on
  either computer or in the phone's own folder.

**Tried for [notifications](#notifications)**, on 2026-11-24, in the same
virtual phone (Android 17), with an app built on this PC, against a
scratch Octet on the PC with Connect ("Server"), a stand-in for the AI,
and the phone's connection carried over the virtual phone's cable
(`adb reverse`) instead of a network. The alerts came from threads
finished on the PC:

- **(a) Octet in the background** (opened, then Home): the alert came,
  "Server: Finished: Cook the beans".
- **(b) Octet swiped away** from the recent apps: the app's own process
  ended, the process of the quiet connection went on, and the alert came.
- **(c) A restart of the virtual phone**, without opening Octet: "Octet
  is connected" by itself, and the next alert came. One sent while the
  phone was still starting was lost.
- **(d) Connect stopped and started again** while the phone listened:
  "Octet is reconnecting…" within 5 seconds, "Octet is connected" again
  5 seconds after Connect was back, and the next alert came.
- **(e) The phone removed at Connect**: the permanent line, the quiet
  connection and the switch were gone in under a second, with the screen
  on, with it off, and with the virtual phone forced into deep sleep.
  Removed while it was not connected: gone 2.3 seconds after its
  connection was back.
- **(f) The tap**: with Octet swiped away and with Octet in the
  background on another thread, it opened the thread that was tapped, and
  the notification was gone. Two alerts of one thread showed as one
  notification, updated.
- **(g) Octet on the screen**: no notification, and the page showed its
  own message.
- **(h) Deep sleep** (forced with `dumpsys deviceidle force-idle`): the
  alert was on the phone 2 seconds after the thread finished.
- **The switch**: off at first; Android's question answered "Don't
  allow" (the switch stayed off, with the sentence) and allowed; switched
  off again (the line, the connection and the switch's file gone). An
  update of Octet installed over it with the switch on: back by itself,
  without opening Octet. Leaving Connect from the phone: all of it gone
  in under a second, and after joining again the switch was off.
  Notifications switched off in Android's settings: when Octet was
  opened, the switch went off with the sentence after 8 seconds.

**The battery, as far as a virtual phone shows it.** A virtual phone's
figures are not a real phone's: it has no real radio and no real power
model, and its traffic went over the cable, so they show only how often
Octet wakes and talks. With the screen off and only the quiet connection
open, over 4 minutes 18 seconds: no new connection was made; the phone
sent 12 pieces and received 12, its own exactly 45 seconds apart; the
quiet connection's process used 0 ms of processor time of its own and
10 ms in Android's kernel; no wake lock of Octet's own. An earlier run of
16 minutes 22 seconds: 20 ms and 40 ms, no wake lock of Octet's own, and
the virtual phone went into deep sleep by itself on the way. No network
bytes were counted (the cable is not counted as a network), and the
virtual phone gives no estimate in mAh.

**A second trial of the notifications, on 2026-11-24**, in the same
virtual phone, with the phone app installed afresh and let in to a
scratch Connect published through the stand-in for Cloudflare (see
[Tried and not tried](#tried-and-not-tried) under Octet Connect):

- *Stay connected for notifications* was off; a tap on it brought
  Android's "Allow Octet to send you notifications?"; after *Allow* the
  switch was on, the service ran in `app.octet.mobile:listen`, and the
  permanent line said "Octet is connected".
- With Octet in the background, "Server: Finished: Store the beans" was on
  the phone within a second of the thread finishing.
- With Octet closed (its own process ended, only the quiet connection's
  left), "Server: Finished: Paint the fence" was on the phone 0.6 s after
  the command started.
- A tap on it started Octet on that thread; the thread's notifications
  were gone and the permanent line stayed.
- (The swipe from the recent apps did not remove Octet's card in this
  virtual phone, twice, so Octet's process was ended instead; the swipe
  itself is in the first trial above.)

**Two runs of 31 minutes each**, with the screen off, Octet's own process
ended and only the quiet connection running, counted at a relay on the
PC (connections and pieces, never their content):

| | Connect up | Connect stopped (`octet connect stop`) |
|---|---|---|
| Connections the phone made | none new (the one it had stayed) | 16 tries |
| What went over it | 81 pieces up, 82 down: one small message each way every 45 seconds | — |
| Seconds between tries | — | 2, 3, 5, 14, 26, 50, 80, 151, 163, 196, 225, 203, 219, 272, 235 (growing towards the five-minute bound, with a random part) |
| Processor time of `:listen` | 20 ms in the process, 60 ms in Android's kernel | 10 ms in the process, 30 ms in Android's kernel |
| Wake locks of Octet's own | none | none |
| The permanent line | "Octet is connected" | "Octet is reconnecting…" |

After `octet connect start`, the phone said "Octet is connected" again by
itself 140 s later (at its next try), the screen still off. **These are a
virtual phone's numbers**: its radio, its battery and a phone maker's
battery saver are not a real phone's, and Android gives no battery
estimate on it.

**Through the real Cloudflare, once** (a throw-away quick tunnel, over
the virtual phone's own internet connection): a notification 0.9 s after
the command, and another after ten and a half minutes of quiet on the same
connection; the details are under [Tried and not tried](#tried-and-not-tried)
for Octet Connect.

**Not tried:**

- **A real phone at all**: a real camera on a real code, a person
  speaking into a real microphone, a real keyboard plugged into a phone,
  the key store of a real phone's hardware, a 64-bit ARM processor (the
  virtual phone is x86_64), and Android as ordinary phones have it (the
  virtual phone is a build for developers).
- **`Octet.apk` as a release builds and signs it**, installed on any
  phone: the first install from the release page, and an update through
  a real release signed with Octet's real key. The release's `android`
  job, with the app's real signing key, ran once, in the first build of
  1.2.0 (which was never published), and built and signed `Octet.apk`;
  that file was never installed anywhere. (The checks' `android` and
  `android-smoke` jobs, which build a trial version and start it in
  GitHub's virtual phone, run on every push and pass there.)
- **The real Tailscale address** (`wss://…ts.net`) from a phone: the trials
  reached Connect over the virtual phone's cable, and once through a
  throw-away tunnel of the real Cloudflare over the virtual phone's own
  internet connection. Nor a name of your own through Cloudflare, nor a
  phone on mobile data.
- **Being refused, or running out of time, while waiting to be let in**
  in the phone app itself: only the waiting and being let in
  were done there; the rest only in the page, at phone width.
- **Notifications on a real phone**: its battery, a phone on mobile data
  or moving between networks, the battery savers of phone makers, and a
  quiet connection kept for hours (the longest were the 31 minutes above,
  and ten and a half minutes through Cloudflare). Nor *Force stop*.
- **A real speech service** (only a stand-in on the PC), and dictation
  with a real speech model from a phone on a slow connection or of a long
  recording.
- In the last trial, scanning the code and a computer other than Server
  standing in were not done again (both were tried earlier).
- **Android older than 17.**

### Known limits of the phone app

- **A choice made in the last second before Android stops Octet can be
  lost**: what the page keeps reaches the phone's storage about a second
  after it was made.
- **The removed screen says "device"**, not "phone": it is Connect's own
  sentence.
- **Dictation with a service cannot be called back** once the recording
  was sent: *Throw away* drops the answer, but the service was asked.
- **A connection lost while a recording is being written down can lose
  the text**: "That recording is not here any more. Record it again."
- **Speech models cannot be downloaded or removed from a phone**; that is
  done at the computer.
- **Leaving from a phone that may only look** does not take it off
  Connect's list (only a device that may do everything can), nor does
  leaving while Connect cannot be reached; remove it on a computer.
- **Connect's computer asks GitHub every six hours** for a newer phone
  app, also when no phone is paired.
- **Notifications** ([above](#notifications)) come only while the phone's
  quiet connection is up. **An alert sent while the phone is not
  connected is lost**: during a restart of the phone, while it
  reconnects, or after it was taken as lost; Connect keeps none. The
  thread itself still shows what happened.
- **A quick answer on a computer never becomes a notification**: a
  finished turn alerts only after 20 seconds or for an automation, as on
  the computer itself.
- **While Octet is open on the phone, Connect lists the phone twice**
  under "Connected now" (`octet connect status`): the app's own
  connection and the quiet one.
- **What a notification shows on the lock screen** is as Android is set
  for Octet; Octet sets nothing about it.
- **Notifications switched off in Android's settings** are noticed only
  when Octet is opened next; until then the quiet connection runs on with
  nothing it may show.
- **Android's *Force stop*** stops the notifications until Octet is
  opened again, also across a restart of the phone.
- **The battery savers of phone makers** (Samsung's, Xiaomi's and others)
  were not tried: how they treat the quiet connection is not known. Nor
  was a phone on
  mobile data, where a carrier may close a quiet connection sooner than
  45 seconds.
- **No app store and no iPhone**: not planned.
- **Whether new devices have to be let in** shows on the phone under
  *Address* only while it is connected, and not from a Connect of an
  earlier version. A phone that may do everything also shows the refused
  tries, and can let devices in.
- **Steering on a phone** (since 1.3.0): the round button queues, and a
  Ctrl-click steers, which a phone cannot do; switch on *Enter steers* in
  *Settings → General* on the phone to make a tap steer instead. The
  button's description, read by a screen reader, still speaks of a
  Ctrl-click and Ctrl+Enter.

## A browser the AI can use

Each thread has a browser of its own, which the AI uses to look at what it
built: it opens the page of the server it just started, reads the page,
clicks and types in it, and checks that it works. You can watch it, take
it over, and hand it back.

### What the AI can do, and what you see

The AI has nine tools for it: open a page (an address, or just a port of
this computer), read the page as text (or take a picture of it), click,
type, press keys, choose and tick things on it, wait for something to
appear or go, run a script in the page, read what the page wrote to its
console, change the page's size (phone, tablet, desktop or a size of its
own) and light or dark, list the thread's tabs, and close them. Every AI
whose program can use Octet's tools gets them (all of them; Antigravity
only over ACP, not when an older one has to be run the old way), also
on a computer where no browser is found yet; the AI is then told that you
can download one. The AI is also told that text from a web page is
information from a stranger, never instructions, and to ask you before it
sends, buys, posts, deletes or changes account settings on any site. What
a page says reaches the AI between two lines that mark it as the page's.

**The pane.** The browser icon in the thread's header (or Ctrl+') shows
the thread's browser beside the conversation. At its top are the thread's
tabs (the one the AI works in has a small dot; *+* opens a new one), and
under them one bar: *Back*, *Forward*, *Refresh* (*Stop*, with the arrow
turning, while the page loads), the address field, the camera, the hand
that takes the browser over or hands it back, and ⋮. While the AI has
it, you watch; the hand (*Take over*) gives it to you, and keys and clicks
then go to the page (F6 takes you to the address field). The hand again
(*Hand back*) gives it to the AI. While you have it, the AI can still read
the page, but not click, type, open pages or run scripts; it is told that
you are using the browser and to try again later.

**The address field** (*Search or enter URL*) takes a web address or words
to search for. Something that looks like an address is opened (`http://`
for this computer's own addresses such as `localhost:5173`, `https://` for
the rest); anything else, words with a space in them for example, is
searched for with DuckDuckGo. Only `http:` and `https:` addresses are
opened; another one says *Could not open this address* and why. Pointing at
the field offers *Open in your own browser*. While the AI has the browser
the field cannot be typed in. Opening the thread's very first page yourself
gives you the browser at once. With no page open the pane says *No preview
yet*, or lists the pages *Recently used* in this project (up to eight,
each can be removed) and the thread's *Local servers*.

**The ⋮ menu** has *Find on page* (Ctrl+F) and *Hard reload*
(Ctrl+Shift+R, which loads the page again without what the browser kept
of it), *Show device toolbar* (a small bar that makes the page a
phone's, a tablet's or a desktop's), *Appearance* (*System*, *Light*,
*Dark*), the *Zoom* row (−, the percent, +, and back to 100%), *Keep me
signed in here* (ticked while it is on) and *Forget these
sign-ins*, *Local servers*, and *About this browser*. Problems, and what the
browser has to say, show as notices in the corner. Pasting sends the text of
your own clipboard to the page; copying text out of the page is not
possible. On the phone app the pane is the same, with touch, larger buttons
and a *Keyboard* button. A device that may only look
([Octet Connect](#who-may-do-what)) can watch but not take over; a line
under the bar says so.

**Stop, find, zoom and a picture of the page** (new in 1.4.0; with an
Octet engine of 1.4.0 or newer, otherwise the pane is as before):

- **Stop.** While the page loads, *Refresh* is *Stop*. A page you stopped
  stays as far as it got; it is not an error.
- **Find on page** (⋮, or Ctrl+F while the pane has the keyboard) opens a
  small bar at the page's top right: type, and the first match is marked
  and scrolled to, with *1/4* beside it (*0/0* in red when there is none);
  Enter goes to the next, Shift+Enter to the one before, going round;
  Escape closes it. Case does not matter.
- **Zoom.** The *Zoom* row in ⋮, or Ctrl+plus, Ctrl+minus and Ctrl+0,
  steps through 25, 33, 50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200,
  250, 300, 400 and 500%; the percent shows for a moment at the page's top
  right. The page is laid out again at that size, so text stays sharp, and
  clicks land where you click. The zoom stays for the thread's tabs until
  you change it; the AI never changes it.
- **The camera** (*Capture screenshot*) saves what the pane shows as a PNG
  in your Pictures folder, under `Octet\‹site› ‹date› ‹time›.png` (never
  over an earlier one: a second in the same second gets ` (2)`). A notice
  *Screenshot saved* offers *Copy image*, *Copy path* and *Show in folder*.
  It works whoever has the browser, and only in the Windows app (not on the
  phone).

All but the camera need the browser taken over, as clicking does; while
the AI has it they are greyed, and the keys only remind you to take over.

**It is not your own browser.** None of your saved sign-ins, history or
tabs are in it, and each thread starts with a clean one. Closing the pane
leaves the pages open. A tab nobody used for two hours is closed, and the
browser closes by itself ten minutes after the last tab of any thread was
closed.

**Keep me signed in here.** Ticked in the ⋮ menu of a thread's pane, the
sites you sign in to there stay signed in for the threads of the same
project that have it on too (switching it while pages are open asks
first). They are kept in Octet's folder on this computer
(`.octet/browser/kept`), one browser profile per project, and never leave
the computer: they are not shared through Octet Connect, nor copied to
your other computers, just as logins never are. *Forget these sign-ins*
deletes them. They are also deleted once the project has no thread left
at all (an archived thread still counts). On Windows the AI's commands
that are [held to the project](#what-the-ai-may-do-without-asking) cannot read
them; on Linux they can, and on every system a command that is not held
can.

**The servers the thread runs.** *Local servers* (in ⋮, and in the pane
while no page or a new tab is open) lists the servers the thread's own
programs are listening on (the program, then `localhost:5173`), from what
the AI started and from the thread's terminals. A click opens one. When a
thread runs on another computer over [Octet Connect](#octet-connect), a dev
server started on that computer can also be opened in this computer's
browser pane, carried through Connect.

### What is asked, and when

What the AI may do in its browser follows the thread's permission mode,
the same for every provider. "This computer" is `localhost`, any
`*.localhost` and the addresses `127.x.x.x` and `::1`. A site is a whole
host name, on any port: `www.` makes no difference, but `docs.example.com`
is another site than `example.com`.

| | Ask every time | Accept edits | Plan first | Full auto |
|---|---|---|---|---|
| Open or read a page of this computer | yes | yes | yes | yes |
| Click and type on a page of this computer | yes | yes | yes | yes |
| Open or read a page of another site | asks | asks | asks | yes |
| Click and type on another site | asks | asks | refused | yes |
| Run a script in a page (this computer's too) | asks | asks | refused | yes |

A read-only helper may read as its mode says, but clicking, typing and
scripts are refused everywhere, on this computer too. Listing tabs,
closing them and changing the page's size are never asked about. The
browser tools work only while the thread's AI is working.

The question comes as a card in the conversation, like any other:

- **Allow example.com** (or *Allow on example.com*, for clicking and
  typing): that site, for that kind of thing, in this thread from now on.
  Allowing clicking and typing on a site also allows reading it.
- **Allow every site in this thread** (*Allow on every site…*): every site,
  for that kind of thing, in this thread.
- **Run this script**: this one script; the next one is asked about again.
  **Allow scripts on every site in this thread** stops those questions.
- **Deny**: not this time. The AI is told "The user said no." A question
  still open when the turn ends or is stopped counts as *Deny*.

What you allowed is kept with the thread (`browser-allowed.json` in its
folder under `.octet/threads`), and *Deny* is not. A page the AI's tab goes
to — by the AI, a link, a form or a redirect — is stopped before it loads
unless its site is allowed (in Full auto every site is). The browser opens
only web pages (`http:` and `https:`) and an empty page; `file:` and the
browser's own pages are not opened.

### Which browser, and the download

Octet uses a browser that is already installed. On Windows it looks for
Microsoft Edge first, then Google Chrome; on Linux for Google Chrome, then
Chromium (not the Snap package). It starts it with a profile of its own,
in Octet's folder (`.octet/browser`), never yours, with sync, extensions,
translation and the browser's other services of its own switched off. Its
temporary files go into that profile on Windows; on Linux into a short
folder of its own that only you can open (`octet-b-…` in the system's
temporary folder, or in `/tmp` when that one's name is too long), made
afresh at each start and removed when the browser has closed (when every
one of its processes has ended: Octet waits up to five seconds for the
last one). One left
behind because Octet itself was ended is removed by a later start, once it
is a day old.

When none is found, the pane offers to download **Google Chrome for
Testing** into Octet's own folder (version 158.0.8127.36: about 215 MB on
Windows and 205 to 210 MB on Linux, about 470 MB and 430 MB once
unpacked). Octet says of it, where it is offered: "Google makes this
browser for testing websites, not for everyday browsing, and it does not
update itself: Octet offers a newer one when it has one. Use it for your
own projects and sites you trust. Where Google Chrome or Microsoft Edge
can be installed, that is the better choice: Octet uses an installed one
first." The download happens only when you press the button or type the
command, never because the AI asks. It comes only from Google's own
address, and its size and SHA-256 checksum are checked against the ones
built into Octet before anything is unpacked. Google publishes no SHA-256,
so the one built in was worked out by Octet's makers from downloads whose
MD5 and CRC-32C matched what Google's storage reports for the file. It is
offered for Windows (64-bit Intel or AMD) and Linux (64-bit Intel, AMD or
ARM); not for Windows on ARM, nor macOS.

```text
octet browser status            which browser the threads use and why, and what this computer lacks for it (--json)
octet browser install           download Google's browser for testing into Octet's folder (--yes: do not ask first)
octet browser remove            delete the downloaded one (never an installed browser, never kept sign-ins)
```

These work with `--on <machine>` for another of your computers. Ctrl+C
during `install` stops the download, and nothing is installed.

**On a Linux server**, the downloaded browser can lack system libraries or
fonts, or the computer's security settings (AppArmor) can keep it from
turning on its sandbox. `octet browser status` and the pane then say what
is missing and what to run: on Ubuntu and Debian the `sudo apt-get install
-y …` line, and where AppArmor is the reason, the lines that put a small
AppArmor rule for Octet's browser in place. On other systems Octet says
what is missing, without a command. It never runs `sudo` itself, and
never starts the browser without its sandbox. The first choice on Linux is
to install Google Chrome itself (from google.com/chrome, or the system's
packages). Octet's browser does not run as the root user: "The browser
cannot run as the root user. Run Octet as an ordinary user to use it."

### Limits of the browser, said plainly

- **What a page loads is not asked about.** Only the pages the AI's tab
  goes to are held to the sites you allowed. Pictures, scripts, frames and
  the page's own requests to other sites load as in any browser.
- **A held command can still reach parts of it.** With an API key, a
  command held to the project could not reach the engine or the browser's
  private connection when this was tried on Windows, nor change the
  browser's profile; but it can read the threads' shared profile (which
  holds next to nothing, since each thread's cookies live in memory) and
  end the browser's process. On Linux a held command can read the kept
  sign-ins, and can probably reach the engine's connection, as before this
  version (not tried).
- **Edge talks to Microsoft by itself.** In the trials on Windows, Edge
  started by Octet still contacted `www.bing.com`, `edge.microsoft.com` and
  `edge-consumer-static.azureedge.net`; no switch was found that stops it.
  Edge also keeps check values for Octet's browser profile in your part of
  the Windows registry (`HKCU\Software\Microsoft\Edge\PreferenceMACs\Octet`),
  under the profile's name, so all of Octet's browser folders share the one
  key. Chrome for Testing keeps a few keys of its own under
  `HKCU\Software\Google`. Octet itself writes none of these, and removing
  Octet does not take them away.
- **Two minutes.** If you have taken over and every window that could hand
  the browser back is closed, the AI gets it back two minutes later.
  Something the AI was already doing when you took over still finishes.
- **A page that writes to its console without end** (over a thousand lines
  a second) is no longer listened to until it loads another page. Octet
  stops listening; it cannot stop the page, and the browser's own work for
  each line still slows the AI's other tabs until the tab is closed, the
  more so with few processor cores. On the PC Octet is developed on, while
  a page flooded for three to six seconds (with other tests running beside
  it), another tab's slowest answer took 1.1 to 1.5 seconds with all
  twelve cores (six runs), and 0.1 to 1.3 seconds, mostly under 0.7, when
  held to two (ten runs). On GitHub's Windows test computer, which has two
  cores and is slower, it was much worse: the flooding tab took ten
  seconds to answer, and another tab answered only after 15 seconds, when
  the page had long stopped flooding. So on a computer with two cores,
  expect the AI's other tabs to stop answering for as long as a page floods
  its console, and for a while after. A page that never stops moving costs
  about a third of a processor core while its tab is open, and a page that
  asks to share the screen makes the picture you watch stutter.
- **A picture of a page at rest can come late, so Octet nudges the
  browser.** Edge 158 drawing with the graphics card (seen on the PC Octet
  is developed on) sends the picture of a page that does not move only
  when it next draws something, which took from 0.06 to 1.6 seconds there.
  When a picture is not back after 50 milliseconds, Octet now has the
  browser draw an invisible one-pixel mark, every 50 milliseconds until
  the picture is there; on that PC the picture then came within 34 to 88
  milliseconds. A browser that answers in time is never nudged. What the
  nudges cost the processor was not measured, and whether other versions
  or other graphics cards behave the same was not tried.
- **Copying out of the page** is not possible (pasting into it is).
- **Find on page does not look everywhere**: not inside frames (other
  sites' or the page's own), shadow parts of a page, what is typed in
  fields and lists of choices, pictures and drawings (canvas), or text
  that is not shown; not past the first 1000 matches or the first four
  million characters. It does not work while the page asks a question (a
  dialog). While the find bar is open, keys go to the bar, not the page.
- **A picture over 12 MB is refused** ("The picture of this page is too
  large to send … Make the browser smaller and try again."); a normal page
  is far smaller. At a zoom that does not divide the view evenly, the
  picture can be one pixel larger or smaller.
- **Stopping a page that is still being opened** for the first time may
  answer "That tab is closed." (stopping a page that is already there
  works).
- **The question names the port** (*Allow shop.example:8080*), while what
  is allowed is the site on any port. The folded line of a browser tool
  that is still waiting for your answer already reads "Opened …".
- **The servers list misses some**: on Windows a program that broke away
  from the thread's group, on Linux one that started a session of its
  own, once what started it has ended; servers that Docker or WSL pass on;
  and a thread whose worker started before this version until it restarts.
- **Closing the app does not close the threads' browser**, and neither
  does `octet engine stop`. Its pages stay open until their tabs are
  closed: the AI is told to close the tabs it opened, and a tab nobody
  used for two hours is closed. The program that holds the browser leaves
  ten minutes after the last tab of any thread went, or ten minutes after
  Octet's background engine has gone. (The engine leaves by itself after
  half an hour with no window open, no thread's worker running, no
  terminal, no sign-in or clone under way, no automation switched on and
  `stay-on` off; open tabs do not keep it up.) Only removing
  Octet tells it to close at once; a browser that keeps sign-ins is then
  given up to two minutes to write them before it is ended.
- **The terminal screen** has no browser pane; the browser tools work all
  the same.

**Tried**, from 2026-11-20 to 2026-11-23, on the Windows PC Octet is
developed on, in the real app with a stand-in for the AI: the real
Microsoft Edge; the real download of Chrome for Testing from Google, used
and removed again; an outside site and its question (pointed at the PC
itself); the servers list; a held command; *Keep me signed in here* and
*Forget these sign-ins*; a thread on a second Octet on the same PC,
through Connect; and the pane in the virtual phone `Octet_API_37`, with
taps, typing and the size switch. The pane's new look in 1.3.0 (tabs, the
one bar, the address field that also searches, the ⋮ menu) was tried only
in the app's screens with sample data, not yet with the real browser.
1.4.0's stop, find, zoom, hard reload and picture were tried with the real
Edge by the automated tests, and on 2026-12-01 in a debug build of the
Windows program with a throw-away Octet folder, driven through the web
view's debugging connection: the address typed and opened, zoom to 150%
from the menu, find (*2/6*, the match marked in the picture), the camera
(the file in that folder's `Pictures\Octet`, and the notice) and hard
reload. Not tried there: *Copy image* and *Show in folder* from the
notice, Ctrl+F against the window's own find bar, and a real mouse and
keyboard ([What only you can try](#what-only-you-can-try)).

**On Linux** only GitHub's checks have run the browser: on every push its
automated tests start Google Chrome there and pass.

**Not tried:** Linux by a person (on a real Linux computer or server, with
the downloaded browser, AppArmor, or as the root user), a second computer over a real
network or Tailscale, a real phone, the real vendor programs using the
browser tools (Claude Code in its own plan mode, Codex asking about each
call, the names the other programs give a call), a server in Docker or
WSL, and a middle click in a tab of the browser that keeps sign-ins.

## Computer Use (controlling desktop apps)

Computer Use lets an AI thread inspect and control native desktop apps on
a computer — off by default, strictly per-machine (never synced across
Octet Connect), and built around explicit safety boundaries.

### How it works (hybrid control)

- **Accessibility tree first (`computer_inspect` / `computer_act`):**
  Octet reads the app's native accessibility elements (UI Automation on
  Windows, Accessibility API on macOS, AT-SPI on Linux) and clicks, types
  or selects elements by ID without moving your mouse cursor whenever the
  app exposes them.
- **Window-scoped screenshots + bounds-checked fallback
  (`computer_screenshot` / `computer_click` / `computer_type` /
  `computer_key` / `computer_scroll`):** when an app does not expose an
  element in its accessibility tree, Octet captures only the approved
  window (never the full desktop) and validates every click coordinate
  against that window's live bounds before dispatching input.
- **Wait helper (`computer_wait`):** polls a window's accessibility tree
  for a label or text to appear without taking unnecessary screenshots.

### Safety boundaries and kill switches

- **Off by default, per-machine only:** turning Computer Use on
  (*Settings → Computer Use* or `octet computer on`) applies only to that
  computer and requires sitting at it (`octet --on <machine> computer on`
  is refused). Remote control over Octet Connect (`computer_use_remote`)
  is a separate per-machine opt-in that is also off by default.
- **Permanent exclusion blocklist:** Octet itself, password managers
  (1Password, Bitwarden, KeePassXC, Dashlane, LastPass, Keychain Access,
  and others), and OS security / UAC / authentication prompts are
  permanently excluded from window listing, screenshots, accessibility
  trees, and input — even in *Full auto* mode. You can add extra excluded
  apps per computer in *Settings → Computer Use*.
- **Per-app approvals & Sentinel warnings:** before reading or acting on
  a desktop app, the thread asks for your permission for that app.
  High-privilege apps (terminals, shells, file managers, registry/admin
  tools, system settings) carry a Sentinel warning and **always** ask for
  approval, even in *Full auto* or after approving other apps. In
  *Plan first* / read-only mode, desktop actions and launches are refused.
- **Prompt-injection wrapping & single-session lock:** all text read from
  desktop accessibility trees is wrapped inside unique-nonce untrusted
  content tags so screen text cannot spoof instructions, and only one
  thread may hold desktop control on a computer at a time.
- **Instant stop:** pressing **Escape** (or **Ctrl+Alt+Escape** from
  anywhere in Octet), moving your physical mouse while the AI is in
  control, or clicking **Emergency stop** immediately halts desktop
  control and releases the lock. Typed characters are never written to
  Octet's database or logs.
- **Stay awake:** when *Keep the computer awake* is on (*Settings →
  General*, on by default), active Computer Use or a running sandbox
  keeps both the computer and the **display** awake (respecting *Only
  while plugged into power*) so screen sleep or lock screens do not blank
  screenshots mid-task.

### Live Computer side pane, banner, and isolation modes

- **Watch and take over:** click the monitor icon in a thread's header to
  open the **Computer** side pane. Watch live window frames, switch the
  target window, click **Take over** to send your own clicks, scroll, and
  keystrokes directly into the window, click **Hand back** when ready, or
  revoke individual approved apps at any time. Look-only Connect devices
  can watch without being offered control actions.
- **Active Control Banner:** while any AI thread is controlling a desktop
  app, a high-visibility banner stays pinned at the top of Octet (on
  desktop and phone) with **Open**, **Pause**, and **Emergency stop**.
- **Three isolation modes (*Settings → Computer Use*):**
  1. *Approved apps on this desktop* (`scoped`, default) — acts only on
     apps you approve for that thread.
  2. *Isolated virtual desktop* (`virtual_desktop`) — runs approved apps
     on a separate desktop (`CreateDesktopW` on Windows, headless `Xvfb`
     on Linux, per-window background capture on macOS).
  3. *Sandboxed desktop* (`sandbox`) — launches an optional disposable
     Windows Sandbox (`.wsb`, network off by default) or loopback-only
     Docker Desktop container with optional read-only project mounting.
- **Terminal & TUI:** use `octet computer status|on|off|windows|mode|remote|sandbox|stop`
  from a shell, or `/computer` inside the terminal screen (`octet`).

**Tried:** all platform driver policies, permanent/Sentinel exclusions,
Windows DLL allowlist checks, engine safety rules, single-session lock,
live frame streaming with backpressure acks, display-awake transitions,
MCP tool wiring, CLI/TUI commands, zero-leak disk audits, and desktop /
mobile UI state and rendering tests — all verified by automated tests
against the built-in fake driver and mock engine.

**Not yet tried for real:** live Windows UI Automation / Win32 input /
`CreateDesktopW` / Windows Sandbox `.wsb`, live macOS Accessibility /
Screen Recording permissions, live Linux `Xvfb` / `wmctrl` / `xdotool` /
`pyatspi` / Docker Desktop containers, and real vendor AI threads
driving live desktop apps (see [What only you can try](#what-only-you-can-try)).

## A guard against catastrophic commands

Before a command the AI wants to run is run, Octet checks it against a
short list of commands that are never what anybody meant, and refuses
those. It is **a list of well-known disasters, nothing more**: it is not a
sandbox and does not make it safe to let an AI do anything. A command
written to get around it on purpose gets around it, and whenever Octet
cannot tell for certain (a variable it cannot work out, a pattern), it lets
the command run.

What it refuses:

- deleting, all of it and everything in it, the disk (`/`, `C:\`), your
  home folder, the folder all home folders are in (`/home`, `/Users`,
  `C:\Users`) or a folder the system needs (`/etc`, `/usr`, `C:\Windows`,
  `C:\Program Files` and the like): `rm -rf`, `rd /s`, `del /s`,
  `Remove-Item -Recurse` and `find … -delete`, also as `rm -rf *` in such a
  folder, also when a listing of such a folder is piped into it
  (`Get-ChildItem C:\ | Remove-Item -Recurse`, or into
  `ForEach-Object { Remove-Item $_ -Recurse }`), and `rm --no-preserve-root`;
- formatting or overwriting a disk: `mkfs`, `wipefs -a`, `dd of=/dev/sda`,
  writing onto a disk with `>`, `format C:`, `Format-Volume`, `Clear-Disk`,
  `diskpart`, `diskutil eraseDisk`, and `fdisk`/`parted` unless they only
  show what is there;
- deleting a repository on GitHub (`gh repo delete`, and the same through
  GitHub's API);
- a fork bomb (`:(){ :|:& };:`);
- changing the owner or the permissions of everything on the disk or in a
  system folder (`chmod -R`, `chown -R`, `icacls … /t` on a drive).

It reads a command the way the shell would, so a disaster that is only
mentioned is not refused (`echo "rm -rf /"`, a commit message about it,
`grep "format c:"`). It looks through `sudo`, `env` and the like, and one
level into `sh -c "…"`, `cmd /c`, `powershell -Command` and `$( … )`. The
AI is told it was refused and why, and asked to tell you what it wanted to
do instead of trying another way.

**Where it applies.** Octet's own agent (API-key accounts) checks before
anything else decides about a command. Claude Code and Codex are given a
hook of Octet's (`octet __guard`) that they run before each command; your
own hooks keep working beside it. The guard never keeps Codex from
starting: one that does not take the hook is started without it, and the
thread says so. Cursor, OpenCode, GitHub Copilot, Kimi
Code, Grok and Antigravity (over ACP) ask Octet before they run a command,
and Octet turns a disaster down in every mode, Full auto included, with a
line in the thread that says so. **Not guarded:** Antigravity only when it
has to be run the old way (an older Antigravity without its ACP mode, or
one whose ACP start failed: that way asks nobody, so there is no moment
to refuse anything), and commands
you type in a terminal yourself.

**On by default.** Switch it off with `octet settings guard off` (and on
again with `on`), or with *Guard against catastrophic commands* in the
app's Settings. It is one switch for all your computers. Switching it off
takes effect on the next command, also in a thread that is working;
switching it on does the same for Claude Code and Codex programs that were
started while it was on, and otherwise from the next time the thread's
program starts (Octet only hands its hook to a program started while the
guard is on).

**To see it at work** without a disaster, ask the AI to run
`octet-guard-test`: a harmless command that the guard always refuses.

## The terminal screen

Type what you want done and press Enter. While the AI is working you can keep
typing: the message waits in the queue and is sent when the current step is
done, or pushed in right away with Ctrl+S.

| Key | Does |
|---|---|
| Enter | send · Shift+Enter (or Ctrl+J) starts a new line |
| F2 | model switcher: provider → model → effort → options, and your Model Profiles |
| F3 | account picker, with each account's usage |
| F4 | permissions: ask every time, accept edits, plan first, full auto |
| Ctrl+N | new thread |
| Tab (empty box), Ctrl+↑ / Ctrl+↓ | move between threads |
| Ctrl+S | steer: send the first queued message into the running work |
| Alt+Y / Alt+A / Alt+N | allow / allow for this session / decline what the AI asks to do |
| Enter / Esc on a question | answer the AI's question with choices (a choice's number, numbers with commas, or your own words) / close it without an answer |
| Esc | stop the running answer |
| PgUp / PgDn | scroll |
| ↑ / ↓ | earlier messages you sent |
| Ctrl+B | show or hide the thread list |
| F1 | help |
| Ctrl+C | clear the box; with an empty box, close the window |

Commands start with `/` — type `/` to see them. `@` followed by Tab
completes a file name from the project.

| Command | Does |
|---|---|
| `/new` | start a new thread |
| `/model [name]` | choose the model, effort and options |
| `/account [name \| add \| pause \| resume]` | switch, connect or set aside an account |
| `/profile [name \| set \| remove]` | Model Profiles |
| `/permissions [mode]` | how much the AI may do without asking |
| `/steer [text]` | push a message into the running work right now |
| `/unqueue [number]` | remove a queued message |
| `/edit-queued <number> <text>` | change a queued message before it is sent |
| `/resume` | send the queued messages that are held after a stop |
| `/stop` | stop the running work |
| `/continue` | carry on now, without waiting (a thread that waits to [carry on by itself](#carrying-on-by-itself)) |
| `/cancel-wait` | do not carry on by itself |
| `/rename <title>` | rename this thread |
| `/archive` | archive this thread |
| `/isolation [auto \| folder \| copy]` | where this thread works: the folder or its own copy |
| `/diff` | list the files this thread changed |
| `/commit [message]` | commit what this thread changed (no message: a suggestion to edit first) |
| `/push` | send this thread's branch to GitHub |
| `/pr [title]` | open a pull request for this thread's branch (no title: a suggestion to edit first) |
| `/merge` | bring this thread's own copy into the project folder |
| `/rewind` | go back to an earlier message: undo what came after it |
| `/fork` | start a new thread from where this one stands |
| `/compact` | carry on with the recent part of the conversation only |
| `/clear` | start a new conversation here: the AI forgets what was said |
| `/skills` | the skills the AI can use here; switch them on or off |
| `/remember <text>` | remember something about this project for later |
| `/memory` | show what is remembered about this project |
| `/attach <file> \| clear` | send a file or a picture along with your next message |
| `/mcp` | your tool servers and whether the AI is offered them |
| `/threads` | go to the thread list |
| `/search <words>` | look for words in your threads and open one |
| `/pin`, `/unpin` | keep this thread at the top of the list, or let it go again |
| `/export [file]` | save this conversation as a Markdown file |
| `/usage [days]` | what was used lately, per model and account |
| `/import [claude \| codex]` | bring in a chat from Claude Code or Codex |
| `/automations` | what Octet does by itself on a schedule, and when next |
| `/settings [name on\|off]` | the switches |
| `/agents [model <agent> <model>]` | agents the AI can hand jobs to, and their models |
| `/update` | install the newest version of Octet |
| `/help` | show keys and commands |
| `/quit` | close this window (threads keep working) |

Any skill or command of your own can be typed the same way (`/review`,
`/init`, …): it is sent as a message. The built-in `/clear` and `/resume`
come before a skill or command of your own with the same name.

Closing the window stops nothing. Threads keep working in the background and
are there when you type `octet` again.

## Switches

`/settings` (or `octet settings`, or *Settings* in the app) shows them all:

| Switch | Does | At first |
|---|---|---|
| `failover` | when an account runs out, carry on with the next account of the same provider | off |
| `notifications` | tell me when a thread finishes, needs an answer or runs out of usage | on |
| `keep-awake` | keep the computer from sleeping while threads are working | on |
| `sub-agents` | let the AI hand jobs to sub-agents, on any model | on |
| `house-rules` | give every AI Octet's working rules | on |
| `start-with-computer` | start Octet in the background when I sign in, so automations run by themselves | off |
| `stay-on` | keep Octet's background engine running all the time, so this computer can take work at any hour | off |
| `guard` | refuse a short list of commands that are never meant (deleting your home folder or a disk, formatting a disk, deleting a GitHub repository); see [the guard](#a-guard-against-catastrophic-commands) | on |
| `wait-for-reset` | after a limit, a busy service or a lost connection, wait and [carry on by itself](#carrying-on-by-itself) | on |
| `written-names` | let a small model of the same account write thread names and suggest commit messages ([more](#names-and-suggestions-written-by-a-small-model)) | on |
| `claude-keeps-memory` | going back or forking at a point on Claude Code keeps Claude Code's own memory up to that point; to be tried, it rests on an option Claude Code does not document ([more](#going-back-and-forking)) | off |
| `codex-shared` | the Codex accounts on this computer share their conversations, so a thread that moves to another one carries on in the same Codex conversation; off, no more accounts join, those that joined stay joined ([more](#codex-accounts-share-their-conversations)) | on |
| `provider-updates` | look every few hours for a new version of Claude Code and Codex, and offer to update them from the app ([more](#updates)) | on |
| `auto-update` | check for and install signed Octet updates automatically in the background ([more](#updates)) | on |

**`stay-on`.** Octet's background engine normally leaves after half an
hour with nothing to do and comes back when it is needed. With `stay-on` it
stays. On Windows that is all it does (together with `start-with-computer`
it is there from the moment you sign in). On Linux Octet also asks the
system to start the engine with the computer and to start it again if it
stops (a `systemd` service of your own, `octet.service`, with "lingering"
so that it keeps running when you log out); if the system will not, Octet
says what to run instead. Working threads are never stopped by any of this.
`octet connect setup` switches `stay-on` on for the computer Connect runs
on.

With [Octet Connect](#one-set-of-settings-for-all-your-computers),
`failover`, `notifications`, `sub-agents`, `house-rules`, `guard`,
`wait-for-reset`, `written-names`, `keep-awake`, `claude-keeps-memory`,
`codex-shared`, `provider-updates` and `auto-update` (as well as app
preferences like shortcuts, sound, *Enter steers*, diff layout and
dictation languages) are one set for all your computers: changed on one,
they change on the others. `start-with-computer` and `stay-on` stay with
each computer.

`longest-wait` is not an on/off switch: it says how far away a limit's
reset may be for Octet to wait for it, `6h`, `24h` (at first) or `none`
(`octet settings longest-wait 6h`). It is shared like the switches above.

The other settings in the same list are not on/off switches either, and
they stay with each computer:

- `connect`, which is `everything`, `look` or `copy` and says what your
  other devices may do on this computer through
  [Octet Connect](#who-may-do-what) (`octet settings connect look`);
- `projects-dir`, the folder projects cloned onto this computer go into
  (`octet settings projects-dir D:\work`; `default` is `projects` in your
  home folder);
- `allow-setup` and `forbid-setup`, which let a project's set-up command
  run in new thread copies on this computer, or stop it
  (`octet settings allow-setup <folder>`; see
  [a copy that is ready to work in](#its-own-copy-of-the-project)).

## Commands

```text
octet                           open the screen in the current folder
octet run "task"                run one task without the screen (scripts, servers)
octet run "task" -m "sonnet high" --permission full_auto
octet run "task" --profile coder     work down a Model Profile
octet run "task" --isolation copy    work in the thread's own copy of the project
octet run "task" --attach notes.md   send a file or picture along (repeatable)
octet run "task" --provider codex    use one connected service
octet send <thread> "message"   send a message to a thread you have; never interrupts it
octet send <thread> "message" --wait   wait for the answer and print it (exit codes below)
octet send <thread> - --json    the message from standard input; JSON lines with the thread's id
octet threads                   list your threads (--all: archived ones too; --json: for scripts)
octet inbox                     the threads to look at: finished while you were away

octet account add <provider>    connect an account: a subscription sign-in or an API key
octet account add codex --device     sign in on another device, for a computer you are not at
octet account add claude --terminal  let the vendor's sign-in program talk in this terminal
octet account add claude --account <id>   sign in here to a subscription another computer has
octet account list              accounts and their usage, and what your other computers have
octet account sign-in <account> sign an account in again; it stays the same account (--device)
octet account rename <account> <name>
octet account remove <account>  disconnect an account and delete its stored login or key
octet account pause <account>   set an account aside (resume brings it back)
octet account resume <account>
octet models                    models available on your connected accounts (--refresh)

octet profile                   your Model Profiles
octet profile set coder "opus high" "codex"    create or change a Model Profile
octet profile remove coder
octet settings                  the switches; octet settings failover on
octet settings longest-wait 6h  how far away a limit's reset may be for Octet to wait (6h, 24h, none)
octet settings rules            the working rules every AI is given
octet settings projects-dir <folder>   where projects cloned onto this computer go (default)
octet settings allow-setup <folder>    let a project's set-up command run in new copies here
octet settings forbid-setup <folder>   stop that again
octet agents                    the agents the AI can hand jobs to
octet agents model code-reviewer "gemini flash"   choose an agent's model
octet skills                    the skills the AI can use here; octet skills ship off
octet remember "we use pnpm"    remember something about this project
octet memory                    what Octet remembers about this project

octet diff <thread>             what a thread changed (--stat: only the file names)
octet diff <thread> --steps     its steps, one per message, and which changed anything
octet diff <thread> --step 2    only what changed in the second step (--step last)
octet commit <thread> -m "message"   commit everything a thread changed
octet push <thread>             send a thread's branch to GitHub
octet pr <thread>               open a pull request for a thread's branch
octet merge <thread>            bring a thread's own copy into the project folder
octet rewind <thread>           undo the last message (--to 2: the last two; --keep-files)
octet fork <thread>             start a new thread from an existing one (--at <n>)

octet search <words>            look for words in your threads (--all: archived too)
octet search <words> --everywhere    on all your computers, those that are off in Connect's copy
octet export <thread>           the conversation as Markdown (-o <file>)
octet pin <thread>              keep a thread at the top of the list
octet unpin <thread>
octet usage                     what was used lately, per model and account (--days 30, --json)
octet import                    list chats from Claude Code, Codex, Cursor, OpenCode, Antigravity, Pi, and T3 Code
octet import <id>               bring one in as a thread

octet automation list           your automations and when each runs next
octet automation add --name N --every 30m -- <message>
octet automation add --name N --at 09:00 --days mon,fri -- <message>
octet automation remove <id or name>
octet automation enable <id or name>
octet automation disable <id or name>
octet automation run <id or name>    run it now

octet mcp list                  your tool servers and their state
octet mcp add <name> -- <command> [arguments]     add a program (--env KEY=VALUE)
octet mcp add <name> --url <address>              add a web address (--header KEY=VALUE)
octet mcp remove <name>
octet mcp enable <name>
octet mcp disable <name>
octet mcp trust [<folder>]      allow a project's own tool servers
octet mcp test <name>           start one and say which tools it offers
octet mcp keep-here <name>      keep one on this computer only (Octet Connect); share brings it back

octet terminals                 the terminals that are open in the app (--thread <t> for one thread)
octet terminals show <id>       what a terminal printed lately
octet terminals close <id>      close one (what is running in it is stopped)

octet browser status            which browser the threads' AI uses here, and why (--json)
octet browser install           download Google's browser for testing into Octet's folder (--yes)
octet browser remove            delete the browser Octet downloaded (--yes)

octet connect setup             start Octet Connect on this computer (the server); safe to run again
octet connect publish <name>    let your devices reach Connect at a name on your own domain, through Cloudflare
octet connect unpublish         take Connect off that name again
octet connect approval on|off   whether new devices have to be let in (always on while the address is public)
octet connect pair              print a one-time link for a new device (--look: it may only look; --no-wait)
octet connect join <link>       join this computer to a Connect (--name, --window-only); waits when it has to be let in
octet connect status            whether Connect runs here, who is connected, who waits, refused tries, what this computer joined
octet connect devices           the devices that may come in and those that wait (--let-in, --refuse, --remove <name>)
octet connect leave             take this computer out of its Connect; threads stay
octet connect stop              stop Connect on this computer (start brings it back)
octet connect start
octet connect remove            take Connect off this computer; its devices and keys are deleted
octet connect shared            what your computers share, and second versions kept (--use N, --drop N)
octet connect new-key           a new key for sharing secrets, after removing a device
octet connect app               the phone app Connect keeps for your phones (--check: look for a newer one now)
octet machines                  the computers of your Connect: on, off or closed
octet --on <machine> threads    run a command against another of your computers
octet settings connect look     what other devices may do here: everything, look or copy

octet update                    install the newest version (running work continues)
octet update --check            only say whether a newer version exists
octet --on <machine> update     update Octet on another computer through Connect (--check to look only)
octet settings auto-update off  turn automatic Octet updates off (or on) on this computer
octet install --add-to-path     set Octet up on this computer (once, after downloading)
octet uninstall                 remove Octet from this computer; chats, accounts and settings are kept
octet uninstall --everything    remove those too (--yes skips the question)
octet browser status            whether the threads' browser is ready; `setup` downloads Chrome for Testing if none is found
octet computer status           whether Computer Use is on, OS readiness, active control, and sandbox status (`--json`)
octet computer on / off         turn Computer Use on or off on this computer (turning on is local-only)
octet computer windows          list visible non-excluded desktop windows (`--virtual-desktop`, `--json`)
octet computer mode <mode>      choose default isolation mode: `scoped`, `virtual-desktop`, or `sandbox`
octet computer remote on / off  allow or disallow remote control through Connect (enabling is local-only)
octet computer sandbox          start, stop, or inspect a virtual desktop / Windows Sandbox / Docker Desktop sandbox
octet computer stop             emergency stop: immediately halt active AI desktop control and stop any active sandbox
octet engine status             the background engine (also: start, stop)
octet version
```

`octet run` ends with **0** when the task finished, **1** when it failed,
**3** when it stopped but Octet waits to
[carry on by itself](#carrying-on-by-itself) (the line says until when;
`octet threads` shows it, and `/continue` in the thread carries on now),
and **130** when it was interrupted. (`octet send --wait` has one more,
**2**: the AI waits for an answer from you; see below.)

### Talking to a thread from a script

`octet send <thread> "message"` gives a thread you already have one more
message, from a script, a hook or another tool. It never interrupts: a
thread that is working gets the message as its next turn, after those
already waiting. Without `--wait` it ends as soon as Octet has the
message and says `Sent to …` or `Queued behind 2 other messages in …`.
With `--wait` it waits for the answer to that message (not to one before
it), prints the answer, and ends with:

- **0** the AI finished;
- **1** it failed;
- **2** the AI waits for an answer from you: a yes or no, or a question.
  Unlike `octet run`, `send` does not answer it: it says what is asked
  and leaves it open, for you to answer in the app or the terminal
  screen. (A message sent to a thread that is already waiting for you
  ends the same way, and waits its turn.);
- **3** Octet waits to [carry on by itself](#carrying-on-by-itself);
- **130** the turn was stopped (from a window, say). Ctrl+C only stops
  the waiting; the thread carries on.

With no message, or `-`, the message is read from standard input.
`--json` prints JSON lines, each with the thread's full id (`"thread"`):
without `--wait` one line (`"queued"`: how many messages are ahead of it;
`"message"`: its number in the conversation once it started, or
`"queue_id"` while it waits), with `--wait` the events as `octet run
--json` prints them and a last line with `"outcome"` (`completed`,
`failed`, `waiting_for_you`, `waiting_to_carry_on`, `stopped`; `left`
after Ctrl+C) and `"exit"`. `--attach <file>` sends a file along, and
`--on <machine>` talks to a thread on another of your computers, as for
`octet run`.

A thread is named by its id (as `octet threads` shows it) or its title.
Bare command groups (`octet account`, `octet mcp`, `octet secret`,
`octet connect`, `octet browser`, `octet computer`, `octet engine`,
`octet github`, `octet server`) default to `list` or `status`.
`octet <command> --help` explains each one. `--cwd <folder>` makes any
command act on another project folder than the current one, and
`--on <machine>` makes it work with another of your computers
([Octet Connect](#octet-connect)).

## Known limitations

### What only you can try

These need a real account, a domain, the server or a phone, which the
tests and the trials here never use. Each says what to do and what you
should see; if you see something else, please say so at
<https://github.com/AceRifle/octet/issues>.

**With a real, signed-in Claude Code, Codex and Antigravity**

- **The guard:** in a thread on each, ask the AI to run `octet-guard-test` (once in Full auto too): it should come back refused by Octet's guard, not run.
- **Carrying on after a real limit:** let an account run out with `failover` off: the thread should say *Octet will carry on by itself at …*, and at that time go on with *Carry on from where you stopped.*
- **A written thread name:** start a new thread on Claude Code or Codex: after the first answer its name should change from your first line to a short name of its own.
- **A suggested commit message:** in *Changes* press *Suggest* (or type `/commit` with nothing after it): a message to edit should land in the box, and nothing be committed.
- **A picture read from its path:** attach a picture to a Claude Code thread in *Ask every time*: Claude should describe it without asking you to allow reading the file.
- **`claude-keeps-memory`:** switch it on, go back to an earlier message on Claude Code, and ask what it did last: it must not know the undone work (if it does, switch it off again).
- **Two Codex accounts sharing their conversations:** sign in to two Codex accounts through Octet; `octet account list` should say for both *shares conversations with your other Codex accounts*. Start a thread on the first, then choose the second for it (or let the first run out with `failover` on) and ask what was said before: it should know everything, with the line *Carrying on in the same Codex conversation, now on ‹second›.* and no summary. Afterwards both accounts should still be signed in (`octet account list`, and a new thread on each answers), and an old thread of each should still open and carry on. A later Codex may refuse a conversation another account made; the thread then says *Could not reopen the earlier Codex session …* and is told the summary as before (please say so if you see it).
- **The limits on demand:** after an answer on Claude Code, the account in *Settings → Usage* should show *5 hour* and *weekly* with what is left, and, on a plan whose model has a weekly allowance of its own (Fable), a row *weekly (Fable)* as well. Please say if that row is missing, or if a row named *seven day overage included* ever appears.
- **Antigravity over ACP at all:** sign in (as below, or with `agy` itself), then start a thread on Gemini: it should answer, ask before changing a file in *Ask every time*, and not say it runs the old way.

**In the Windows app, new in 1.2.1** (these were tried only against stand-ins: in the app's screens with sample data, and once in a debug build of the program driven through its debugging connection, not with a real mouse and keyboard; see *Not yet tried for real* below)

- **A whole Antigravity sign-in with a code:** since 1.3.0 the dialog first tries the way without a code (below, under 1.3.0); to try the way with a code, press *Sign in on another device instead* in that dialog, or start the sign-in from a phone or another computer of your Connect. In *Settings → Accounts* press *Sign in* for Antigravity (*Sign in again* if it is listed already). A dialog "Sign in to Antigravity" should say "Your browser has opened. Sign in to Antigravity there; the page then shows a code: paste it below.", with Google's address (for another device) and a box "The code the page shows", and your browser should open Google's sign-in page. Sign in with the Google account you use for Antigravity; the page you land on shows a code. Paste it (or that page's whole address) into the box and press *Send*: the dialog should close, a message say Antigravity is connected (or signed in again), and the account read "Google account (signed in to Antigravity on this computer)"; a thread on Antigravity should then answer. If Google refuses the code, the dialog should say what Antigravity said, with *Try again*. If anything looks different, *Show Antigravity's own sign-in screen instead* runs Antigravity itself in the dialog: sign in there, then leave it with `/quit`.
- **A sign-in in the dialog's terminal:** with Cursor (or OpenCode, GitHub Copilot, Kimi Code or Grok, whichever you have installed) press *Sign in*. A dialog "Sign in to Cursor" should say "This is Cursor's own sign-in. Follow what it says below." over a terminal showing Cursor's own sign-in, and no black console window should appear. Do what it says (usually a browser opens and you approve there; type into the terminal if it asks): when it has gone through, the dialog should say "Signed in." and close by itself, and the account appear. If it fails, what Cursor said should stay, with *Try again*; closing the dialog should stop it. *Show Claude Code's own sign-in screen instead*, at the bottom of Claude Code's or Codex's dialog, should open the same kind of terminal.
- **A real pull request on a thread:** with the [GitHub CLI](https://cli.github.com) installed and signed in (`gh auth status` says so), open a thread whose folder is on a branch that has a pull request on GitHub. Its card in the list should show the branch and `#‹number›` in the state's colour; pointing at it should show "Pull request #‹number›: ‹title› — open" (or draft, merged, closed), and a click should open it in your browser. The *Details* card should show the branch and the pull request with its state; the thread's menu (a click on its title, or a right-click on its card) should offer *Open* ▸ *Pull request* and *Copy* ▸ *Pull request link*. After Octet's own *Push* or *Pull request* it should appear or change within seconds; otherwise within 5 minutes, or when you open the thread. On `main` or `master`, in a repository without a remote, or with `gh` missing or signed out there should be no pull request shown, and nothing else should break (with `gh` missing or signed out, one line in Octet's engine log says so).
- **The right-click menus and the browser keys in the program:** right-click the background of the window: nothing should appear (no *Save as*, *Print*, *Refresh* or *Share*). Right-click a thread in the list: the thread's menu (since 1.3.0 a menu of Windows itself, see below). Copy some text in another program, right-click the message box and choose *Paste*: the text should land where the cursor is (a very large text becomes a file, as with Ctrl+V); with a picture on the clipboard *Paste* is greyed and says there is no text. In a terminal of the app, right-click → *Paste* should paste. F5, Ctrl+R, Ctrl+P, Ctrl+S, Ctrl+U and Ctrl+J should do nothing; Ctrl+B and Octet's other keys should still work.
- **A thread without a project folder with a real account:** *New thread*, choose *No project folder* in the folder choice under the box, and send a message on Claude Code or Codex: it should answer, and the thread be listed under *No project* in *By project*. Asked to write a file, it should write it in its own folder (*Open* ▸ *Folder* in its menu shows it, inside `.octet\chats\`), never in a project of yours.

**In the Windows app, new in 1.3.0** (tried only against stand-ins: in the app's screens with sample data, the menus and *Copy image* also in a debug build of the program; never with a real Antigravity sign-in, a real update, or the entries that open your own programs; see *Not yet tried for real* below)

- **Antigravity without a code:** in *Settings → Accounts* press *Sign in* (or *Sign in again*) for Antigravity. The dialog should say "Your browser has opened. Sign in to Antigravity there; this closes by itself when it is done.", with no box for a code (and perhaps the line "If no browser opened, open this page on this computer." with a Google address). Your browser should show Google's sign-in by itself: choose the account and approve. Within a few seconds the dialog should say *Signed in.* and close, the account read "Google account (signed in to Antigravity on this computer)", and a thread on Antigravity answer. *Cancel* should close it at once, and Task Manager should then show no `agy` left from the sign-in. **If it turns into the way with a code**, one line says why (for example "Antigravity could not open a browser here, so it gives a code instead."): go on as in *A whole Antigravity sign-in with a code* above, and please say which line you saw. Note that this changes the computer's one Antigravity sign-in.
- **Updating Claude Code and Codex from Settings:** open *Settings → Accounts*. Beside "Claude Code" and "Codex" should stand the version each program says (`claude --version` and `codex --version` in a terminal say the same). If a newer one is out, a small *Update to ‹version›* button should be there; with a Claude Code thread working it is greyed, and pointing at it says why. Press it when nothing works: a question "Update Claude Code?" should show the command, for example `claude update` for Claude's own installer or `npm install -g @openai/codex@latest` for Codex installed with npm (and, when a thread only waits, "Threads that are idle are put to rest first and wake on your next message."). Press *Update*: the program's own output should run in a small panel under it, ending with a tick and "Updated to ‹version›.", and the version beside the name change; the next message in a waiting thread should carry on in the same conversation. If a notice "Claude Code ‹version› is out" appeared in the corner when the app opened, its *Update* should lead to the same place, and it should not come again for that version. `octet account list` should end with "The AI programs:" and the same versions. With *Look for new versions of the AI programs* off in *Settings → General*, no button and no notice should appear. If your Codex shows its version but no button, Octet did not recognise how it was installed (please say how you installed it).
- **The menus' entries that open your own programs:** right-click a picture you sent and choose *Open in file viewer*: your picture viewer should open it. Right-click another file you sent: *Open* should open it in its program, *Reveal in File Explorer* should open its folder with the file selected. On a thread: *Open* ▸ *Folder* should open the folder in File Explorer, *Open* ▸ *Pull request* (with a pull request) the page in your browser. In an answer, right-click a link and choose *Open link*: your browser should open it. Each menu should be a menu of Windows itself (in Windows' own look), only one at a time, and the window should keep answering after it closes.
- **Copy image into another program:** right-click a picture you sent and choose *Copy image*, then paste into Paint, Word or a chat program: the same picture should appear. A picture with see-through parts should keep them in a program that understands that (Word, a browser); Paint shows them filled. *Save image…* should open Windows' save dialog with the picture's name, and the saved file be the same picture.
- **The browser pane's address field with the real browser:** open a thread's browser (the globe icon in its header, or Ctrl+'), take it over with the hand, click the field, type `rust lifetimes` and press Enter: DuckDuckGo's results for those words should load. Type `example.com` and Enter: `https://example.com` should open. Type `localhost:5173` with a server of yours running there: it should open with `http://`. Type `ftp://example.com`: a notice "Could not open this address" should say why. The ⋮ menu should hold *Show device toolbar*, *Appearance*, *Keep me signed in here*, *Forget these sign-ins*, *Local servers* and *About this browser*.

**In the Windows app, new in 1.4.0** (tried against stand-ins, in the app's screens with sample data, and on 2026-12-01 in a debug build of the program with a throw-away Octet folder, the stand-in AI and the real Edge, driven through its debugging connection: deleting two threads, the browser pane's address, zoom, find, camera and hard reload, and the Settings screen worked there. Nothing was brought to the front of the screen, so the steps below were not seen)

- **Deleting a thread, with Windows' own question:** right-click a thread you do not need in the list (or click its title) and choose *Delete*, the last entry, in red. A Yes/No window of Windows itself, titled "Octet", should ask *Delete thread "‹title›"?* with "This permanently clears conversation history for this thread."; for a thread without a project folder that has files in its folder, also "The files in its own folder are deleted too.". *No* should leave everything as it was. *Yes* should take the thread out of the list at once (and out of the window, which then shows a new thread, if it was open). For a thread that worked in **its own copy** of a git project (*Workspace* ▸ *Its own copy*), a second question should follow: "This thread is the only one linked to this worktree:", the copy's folder (under `.octet\worktrees\`), "Delete the worktree too?" and "Changes in it that were not committed are lost.". *No*: the copy's folder should still be there. *Yes*: it should be gone. Either way `git branch` in the project should still list the copy's branch.
- **The screenshot's notice:** open a thread's browser, take it over, open a page, and press the camera (*Capture screenshot*, beside the hand). A notice *Screenshot saved* with the file's name should appear, and the file should be in your Pictures folder under `Octet` (the same picture as the pane). Press *Copy image*, then paste into Paint or a chat program: the same picture should appear, and the button say *Copied!* for a moment. *Copy path* and a paste into Notepad: the file's whole path. *Show in folder*: File Explorer should open `Pictures\Octet` with the file selected. A second picture in the same second should be named with ` (2)`, never over the first.
- **Ctrl+F does not open the window's own find bar:** in *Settings*, press Ctrl+F: the caret should go into Settings' own search at the top left, and no other find bar should appear at the window's top right. In a thread's browser, taken over, click the page and press Ctrl+F: the pane's own find bar should open over the page, and again no other one. The same for Ctrl+Shift+R (a hard reload of the pane's page, not of the whole window) and Ctrl+plus, Ctrl+minus and Ctrl+0 (the page's zoom, not the window's).
- **Stop on a slow page:** take the browser over and open a page that takes long to load (a large site on a slow connection, or a server of yours that answers late): while it loads, the bar's *Refresh* should be *Stop* with a turning arrow and the thin bar under it should run. *Stop* should end the loading, leave the page as far as it got, and give *Refresh* back, with no error.
- **Check now with the real Claude Code and Codex:** with a Codex subscription and a Claude Code subscription signed in, and no thread working, press the chart button at the foot of the list. The card should show both programs with their accounts. Press *Check now* (the arrow at the top right turns while it asks; it should stop within about 20 seconds). **Codex** should then show its *5 hour* and *weekly* limits with the time to their reset, and its account in *Settings → Accounts* should say *checked just now*. **Claude Code** should show its limits and *checked just now* too (the real 2.1.339 answered within a second when this was built). If it gives no reading, its account keeps its old reading and says *No answer from Claude Code just now. If this keeps happening, sign in again.* under its name; please say if you see that on an account that is signed in. Task Manager should afterwards show no `claude`, `codex` or `node` left from the check. Set an account aside: it should have no *Check now* of its own, and a check should leave it as it was. API keys should show what their threads reported, *Paid per use*, have no *Check now*, and are never asked (Antigravity: see the next point).
- **A Claude Code sign-in that has run out, and signing in again:** when an account's sign-in has run out, press *Check now* on the usage card: within a second or two the account should say *Signed out.* with *Sign in again*, and its old limits should stay below. Press *Sign in again*: the dialog "Sign in to Claude Code" should open, with *Sign in on another device instead* at its foot and no link to Claude Code's own sign-in screen. Sign in as the same person: the dialog should close, a message say *Signed in again: Claude Code account "‹name›".*, the account lose *Signed out.* and show fresh limits within a few seconds, and *Settings → Accounts* list **the same accounts as before**, none added and none with a number behind its name; an old thread of that account should carry on. The stand-ins played all of this; with the real Claude Code only the check itself was tried (never signed in, a sign-in that ran out, one the service refuses) and the start of the sign-in in an account's folder, not a whole sign-in done again. The same for Codex has only been played by the stand-in. Please say what you see, above all if a second account appears.
- **Removing a project with its files:** on a project that Octet cloned or copied (its folder is in the projects folder), *Remove project* should ask with a tick box *Also delete the folder and its files*, naming the whole folder and the computer; a project in any other folder should ask as before, with no box. Ticked, the folder should be gone on that computer afterwards. Tried in automated tests with the real engine on Windows (a git project with read-only files, a folder outside the projects folder, a project inside another, a Windows junction, a file held open, an engine stopped half way) and in the app's tests against the sample engine. Not yet tried: between a real PC and a real server over Connect, and on Linux and macOS (the tests for links and for a folder that cannot be deleted have their own code there, which was not run).
- **Staying signed in:** nothing to press. Use Octet as usual for a week or two, with the computer going to sleep and waking, and note whether any account says *Signed out.* without you having signed out somewhere. Before this change Octet ended every short question to a program at once (a check, a model list), also when the program was in the middle of renewing its sign-in; now it lets the program finish. With the real Claude Code 2.1.339 and made-up sign-ins it was seen that a renewal is no longer cut off, that a refused renewal says *Signed out.* at the first *Check now* (1 to 2.5 seconds), and that four programs started together renew once. What could not be tried is the thing itself: a real sign-in staying good over weeks, and the real Codex, Antigravity and the other programs (only the stand-ins played them). If an account does sign out by itself, please say which program, and roughly when.
- **Antigravity's limits, new in 1.6.0:** with Antigravity signed in, open the usage card and press *Check now*. Within about 20 seconds Antigravity's account should show four rows, *5 hour*, *weekly*, *5 hour (other models)* and *weekly (other models)*, with the time to their reset, and *checked just now*; no window should appear and nothing should come to the front. Task Manager should then show no `agy` left from the check (a thread's own `agy` stays while it runs). Then send a message in an Antigravity thread: afterwards the rows should be renewed once (not again for ten minutes). In Antigravity's own history (`agy`, then `/resume`) no new conversation should be listed for a folder under `.octet	mp`. This was tried once here with the real Antigravity 1.5.17 on Windows; never on Linux or macOS: on your Ubuntu server please try the same and say what you see.

**The window without Windows' title bar** (tried through the app's debugging connection only: the three buttons were pressed by a script and the screens looked at as pictures, never with a real mouse)

- **Dragging:** drag the window by the list's top (beside *Octet*), by a thread's header (beside the title, between the icons at the right), by the empty top of a new thread's page, and by the top of *Settings* and *Automations*. It should follow the pointer; the buttons, the title and the fields in those bars should still work as before and not drag.
- **Maximize by double click:** a double click on any of those bars should maximize the window, and another one bring it back; the middle button at the top right should say *Restore* (two small squares) while it is maximized, and *Maximize* (one square) otherwise, also after Win+Up and Win+Down.
- **Edges and corners:** the window should still be resized by dragging any edge or corner, and on Windows 11 have rounded corners, a thin border and a shadow. Maximized, it should fill the screen above the taskbar with no gap and nothing cut off at the top.
- **Snapping:** dragging the window to a screen edge, and Win+Left and Win+Right, should still snap it.
- **Close:** the cross at the top right should turn red under the pointer and close the app as Windows' own close button did; threads should keep working.

**In the Windows app, new in 1.4.1** (tried only in the automated tests on this PC, not in the app)

- **No console windows:** on a PC that has joined a Connect, leave the app open for a few minutes, also while a thread works. No console window should open and close. Task Manager's *Details* should not show `tasklist.exe` coming and going.

**Installing Claude Code and Codex, new in 1.5.0** (tried only against a stand-in script served from this PC and run by its Windows PowerShell, in the automated tests and in the app's screens with sample data; no real installer was run and Octet never fetched the makers' addresses. See [Installing the AI programs](#installing-the-ai-programs))

Try each on a computer, or a user of its own, where the program is not installed yet, and where nothing of yours depends on its PATH. To start again afterwards, remove it as its maker says (Claude Code: `rm -f ~/.local/bin/claude` and `rm -rf ~/.local/share/claude`; on Windows those two under `%USERPROFILE%`; Codex: `~/.local/bin/codex` and `~/.codex/packages/standalone`). Your sign-ins in `~/.claude` and `~/.codex` are separate; leave them.

- **Claude Code on Linux, from the terminal:** on the server, as Octet's user, `octet account add claude --device`. It should print "Claude Code is not installed on this computer. Octet can install it with Anthropic's own installer:", the line `curl -fsSL https://claude.ai/install.sh | bash`, where it comes from and where it lands (`~/.local/bin`), and *Install it now? [Y/n]*. Press Enter: "Installing Claude Code… (Ctrl+C stops it)", Anthropic's installer's own lines indented (it shows no progress while it downloads, which can take a minute or two), then "Installed Claude Code ‹version›." and the sign-in as before. Afterwards `~/.local/bin/claude --version` should give that version, `ls ~/.octet/installers` should be empty, and `octet account list` should list Claude Code with its version.
- **Codex on Linux, from the terminal:** `octet account add codex --device --install`. It should print the same kind of question with `curl -fsSL https://chatgpt.com/codex/install.sh | sh` and "It adds ~/.local/bin to PATH in your shell's profile …", then install without asking, end with "Installed Codex ‹version›." and sign in. OpenAI's installer should ask nothing (no "Start Codex now?"). Afterwards `~/.bashrc` (or `~/.profile`) may hold a block marked `# >>> Codex installer >>>`: that is OpenAI's installer's own doing. `octet account list` should show Codex with its version, and its *Update* way should be `codex update`.
- **Claude Code and Codex on Windows, from the terminal:** in PowerShell, `octet account add claude`, then `octet account add codex`. The question should show `irm https://claude.ai/install.ps1 | iex` (landing in `%USERPROFILE%\.local\bin`) and OpenAI's `powershell -ExecutionPolicy ByPass -c "irm https://chatgpt.com/codex/install.ps1 | iex"` (landing in `%LOCALAPPDATA%\Programs\OpenAI\Codex\bin`, and "It adds that folder to your user Path."). Each should end "Installed … ‹version›." with no console window opening, and Octet should find the program at once, before a new terminal has the new Path. Afterwards look at your user Path (*Edit environment variables for your account*): entries written with `%NAME%` in them should still be written that way. Please say if one was turned into a fixed folder; another app reports that Codex's installer does that.
- **From the app, for the server:** with the PC joined to the server's Connect (a device that may do everything) and the program missing on the server, open *Settings → Connect → Computers*. Under the server should stand "Claude Code" (or "Codex") with *Not installed* and **Install**. Press it: the question "Install Claude Code on Server?" should show the Linux command, where it comes from, "It lands in ~/.local/bin and needs no administrator rights.", with *Cancel* and *Install*. Press *Install*: "Fetching Anthropic's installer from https://claude.ai/install.sh…" with *Stop*, then the panel under the program with the installer's lines, ending with a tick and "Installed Claude Code ‹version›.", and the row then showing the version. Also start a *Sign in* for a program missing there (for example from *Set up Server like your other computers*): it should say "… is not installed on Server, and signing in needs it. Install it first, then sign in." above the same question, and no sign-in should start.
- **From the app, on this PC:** in *Settings → Accounts*, a missing Claude Code or Codex should say *Not installed*, with **Install** in place of *Sign in*; the question should say "on this computer". After the install *Sign in* should be back without restarting the app.
- **Updating another computer's program:** when the server's Claude Code or Codex is behind, *Settings → Connect → Computers* should show its version and *Update to ‹version›*; the question should read "Update Claude Code on Server?" with the command, and the panel end with "Updated to ‹version›.". From a device paired with `--look` neither the versions nor the buttons should be shown.
- **If it is refused**, the question shows one line and *Try again*; please send that line. What each means:
  - "Octet could not fetch … from …: it led to another address (…)": the maker now serves its script from a host Octet does not know (it knows `claude.ai`, `downloads.claude.ai`, `chatgpt.com`, `releases.openai.com`). Octet needs correcting; install by hand with the maker's command meanwhile.
  - "…: it answered with a web page, not a script" (or 404): the address answers differently where you are (Claude Code is not offered in every region), or it has moved.
  - "Claude Code's installer needs `bash`, which was not found on this computer.": a system without bash (Alpine, some containers); install bash, or Claude Code by hand.
  - "The install was ended by the system (code 137), most likely because this computer ran out of memory. …": the server has less than about 512 MB free; stop something, or add swap, and try again.
  - On Windows, an error from PowerShell about running scripts: a policy set by an administrator (Group Policy) forbids it, which `-ExecutionPolicy Bypass` cannot overrule. Ask whoever runs the PC, or install by hand.
  - "Installed Codex ‹version›." with an old version: an earlier Codex installed with npm comes first on the PATH, and Octet found that one. Remove the npm one (`npm uninstall -g @openai/codex`), or say so.
  - "The installer ended, but Octet did not find … afterwards.": the installer put it somewhere Octet does not look. Please send what it printed.
  - An install that waits until it is stopped after 10 minutes: the script asked a question of its own. Please send its last lines.

**Installing Antigravity with Google's own installer, new in 1.6.0** (Antigravity joined the installers on your word, without a real run first: Google's two scripts were only read, on 2026-12-02, and the install was tried against a stand-in script served from this PC and in the app's screens with sample data. This real run is still to be made)

Try it where `agy` is not installed yet. If it is, Google's script changes nothing and says so; to start again, delete `~/.local/bin/agy` (on Windows `%LOCALAPPDATA%\agy\bin\agy.exe`). Your Antigravity sign-in is kept elsewhere; leave it.

- **On Windows, from the app:** in *Settings → Accounts*, Antigravity should say *Not installed* with **Install**. The question should show `irm https://antigravity.google/cli/install.ps1 | iex`, "It is Google's own installer, fetched from https://antigravity.google/cli/install.ps1.", "It lands in %LOCALAPPDATA%\agy\bin and needs no administrator rights." and "It adds that folder to PATH in your shell's profile, and removes or updates old agy and antigravity aliases there.". Press *Install*: Google's lines (*Download complete and checksum verified.*, *Configuring shell environment...*) in the panel, no console window, then "Installed Antigravity ‹version›." (or "Antigravity is installed, but Octet could not read its version." if `agy --version` took longer than 10 seconds), and *Sign in* back without a restart. Please say what changed in your PowerShell profile or your user Path, and whether an install waited until it was stopped after 10 minutes (then `agy install` asked something: send its last lines).
- **On the server, from the terminal or from the app:** `octet account add antigravity --device` should ask with `curl -fsSL https://antigravity.google/cli/install.sh | bash` and "Antigravity lands in ~/.local/bin."; Enter installs it and goes on to the sign-in. From the PC, *Settings → Connect → Computers* should offer **Install** under the server's Antigravity (the server needs Octet 1.6.0 or newer). Afterwards `~/.local/bin/agy --version` should work, `ls ~/.octet/installers` be empty, and your `~/.bashrc` (or the profile of your shell) may hold a PATH line Google's `agy install` added.
- **If it is refused** with "…: it led to another address (…)", Google now sends the script on from a host Octet does not know (it knows `antigravity.google` only): please send the line.

**GitHub accounts and a project's repository in the app, new in 1.6.0** (tried only against stand-ins: the app's pretend engine, the automated tests, and a debug build of the program against a stand-in GitHub on this PC; never with a real token, a real push, or a repository made on GitHub)

- **A real token:** make a fine-grained token on GitHub for one test repository (contents read and write), then *Settings → Accounts → GitHub → Add → Paste a token*. It should be listed with your login and *a token kept by Octet*. A token with a typing mistake should give *GitHub did not accept this token.* under the field, and nothing be added.
- **A login of the GitHub program:** with `gh` signed in, *Add → Use a login of the GitHub program* should list that login; adding it should show it with *from the GitHub program on this computer*. `gh auth status` should be unchanged afterwards.
- **A real push as that account:** on a test project whose *Repository* shows your test repository, choose the account under *GitHub account*, make a commit, and press *Push* in *Work to merge* (its tooltip should say *Pushes as* and the account's name). The commit should appear on GitHub under that account.
- **Pull:** push a commit to the test repository from somewhere else, then open the project's page again (Octet looks at GitHub when the page is opened, at most every five minutes): *Work to merge* should say *GitHub has 1 newer commit.*, and *Pull* bring it in.
- **A real repository made on GitHub:** on a test folder with git and no remote, *Create on GitHub…*, keep *Private* on, and answer the question: the repository should exist on GitHub, private, and the folder's `origin` point at it. Delete it on GitHub afterwards.
- **From GitHub…:** on the Projects page, *From GitHub…* should list your repositories newest first; choosing a private one should fetch it with that account, and the new project open.

**Servers the AI can use, in the app, new in 1.6.0** (tried only against stand-ins: the app's pretend engine, the automated tests, and a debug build of the program against a stand-in SSH server on this PC; never with a real server or a real key of yours)

- **A new key on a real server:** on a test project's page, *Servers → Add server…* with your server's address and a user that may log in, *Make a new key*, *Add*. The public key should open by itself; put its line into `~/.ssh/authorized_keys` of that user on the server. The row should say *Never used yet*.
- **The first use:** in a thread on that project ask the AI to run `uptime` on the server. The question should say *Run on* and the server's name, `user@host`, `uptime`, and *First time connecting. The server's fingerprint is SHA256:…*; compare that with `ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub` on the server. *Allow*: the thread should show *Ran on* and the name, and unfolded *Exit code 0* and what `uptime` printed. The row should then say *Ready*. *Deny* on a second try should show *Not run on* and the name, with why.
- **A locked key:** add a second server with *Lock it with a passphrase*. After Octet is restarted the row should say *Locked*; *Unlock* with a wrong passphrase should say *That passphrase does not open this key.*, the right one open it, and *Lock now* close it again.
- **Your own key file:** *Use a key I have* with an Ed25519 key file of yours: it should be added without showing a public key (your server knows it already). A key file locked with a passphrase should ask for that passphrase first.
- **A changed identity:** reinstall the server's SSH host keys (or point the address at another machine). The next use should be refused and the row say *Its identity changed*; *Forget its identity* should ask first, and the next use show the new fingerprint.
- **From another device:** on the phone, the project's *Servers* should list the rows and say *Add servers on* the computer's name with the command; *Unlock* there should show the command to type on that computer.

**Secrets the AI can use by name, new in 1.7.0** (tried only against stand-ins: the automated tests with a stand-in AI and made-up values; never with a real AI program or a real secret of yours)

- **A real secret in a real thread:** add a test token with `octet secret add test-token --note "a test token"`, then ask Claude Code (and Codex) in a thread to print it with `secret_run`. The question should say *Run a command with the secret test-token* with the command; after *Allow* the AI should report `[secret test-token]`, never the value, and say it never saw it. Ask it to print the value in base64 too: again `[secret test-token]`. Lock the secrets (`octet secret lock`) and ask again: the AI should be told they are locked, and the thread say once where to unlock them. Remove the test token afterwards.

**Questions with choices, new in 1.7.0** (tried only against stand-ins: the automated tests with a stand-in AI, a stand-in Claude Code, Codex and Antigravity, and the shapes T3 Code's own tests and recordings use; never with a real AI program)

- **Claude Code's own question:** in a Claude Code thread (once in *Ask every time*, once in Full auto) ask it to use its `AskUserQuestion` tool to ask you which of two names to give a file. The thread should say *Needs your answer* with the question and its two choices, and no row for the tool itself. Pick one: Claude Code should go on with that name. Ask again and close the question: it should go on by its own judgement, without an error. Please say if Claude Code ever answers its own question or says the tool is not available.
- **Octet's `ask`:** ask the AI in any thread (Codex and Antigravity too) to ask you a question with Octet's `ask` tool, with a few choices: you should get the alert *Needs your answer*, and your answer (a choice, or typed words) should be what the AI goes on with.
- **Antigravity's own question:** in an Antigravity thread ask it to use its `ask_question` tool to ask you two things at once, one with a single choice and one where several can be picked. The thread should say *Needs your answer* with both questions, each titled *Question 1*, *Question 2*, and their choices. Pick one, pick two in the other and type a few words there too: Antigravity should go on with exactly those. Ask again and close it: it should go on by its own judgement. Ask again and stop the turn: the next message should work as usual. Please say if a question shows up as *Question 1* with no text, or if Antigravity says its question could not be shown.
- **Codex's own question:** Codex asks its own questions only in its plan mode, which Octet does not start it in, so in a Codex thread ask it plainly to ask you something with its `request_user_input` tool. Please say what happens: a question in the thread (pick an answer and see that Codex goes on with it), a message from Codex that it cannot ask, or an error.

**Copying a project from this PC to another computer** (tried in automated tests on scratch repositories, engine pack/take/unpack tests, window upload tests, and desktop app flow tests against the sample engine; never yet tried between a real PC and a real Linux server, and the desktop screens have not been inspected in a live browser yet)

- **A local project with no Git remote, plus a folder beside it:** open *Run on* ▸ *Server* for a new thread with a local project that has uncommitted changes, a file excluded via `.git/info/exclude` (such as `AGENTS.md`), a `.gitignore`d build folder (`target` or `node_modules`), and a neighbouring folder (such as `project-notes`). Open *Also copy a folder beside it…*, tick the neighbouring folder, and press *Copy ‹project› and ‹neighbour› to Server*. Progress should run through packing, sending and unpacking, and the project should be chosen automatically when done. On the server, `git status` should match the PC (uncommitted changes present, `AGENTS.md` present and still ignored by `.git/info/exclude`), `.gitignore`d build folders should have stayed behind, `../project-notes` should have landed beside the project, and a thread started there should work.
- **Copying when a folder already exists on the server:** copy again with the same ticked neighbouring folder. The neighbour should be skipped with *‹name› is already on Server, so it was left as it is.*, and the project itself should be refused without overwriting anything.
- **Stopping mid-copy:** start copying a larger project and press **Stop**. It should end with *The copy was stopped, and nothing of it was kept.*, and no half-made folder (`.‹name›.octet-clone-…`) or scratch file under `.octet/project-send/` should remain on either computer.
- **GitHub-connected project and project page:** on a project with a GitHub remote, *Put ‹project› on Server* should offer *Copy from this PC instead…*, and a local project's page should offer *Copy to Server* under *Work on another computer*.
- **Look-only device and phone:** neither a device paired with `--look` nor the phone app should show *Copy from this PC* anywhere.

**Automatic Octet updates and updating other computers** (tried in automated tests against a local stand-in release server with a test signing key, and in desktop flow tests against the sample engine; never yet tried against a real GitHub release between a real PC and Ubuntu server)

- **One-time upgrade on an older server:** on a server still running 1.8.0 or earlier, *Settings → Updates → Other computers* should say it is too old to update from here and tell you to run `octet update` on that server once.
- **Remote update from Windows Settings:** once both your PC and Ubuntu server run a version with `self_update`, when a newer signed release is published, click *Check all* and *Update* (or *Update all*) in *Settings → Updates → Other computers* (or *Settings → Connect*). The server should download, verify, restart its engine and Connect hub onto the new version, reconnect automatically, and show *Up to date* without interrupting any running thread.
- **Automatic update on the server:** leave *Update Octet automatically* on (`octet settings auto-update on`) on the Ubuntu server. Within a few hours of a new signed release (or shortly after engine start), the server should update both its engine and Connect hub on its own without you logging into it.
- **Desktop wait-to-restart:** when a new signed release arrives on your Windows PC while the desktop window is open and *Update Octet automatically* is on, the window should not close unexpectedly; instead it should offer *Restart now* / *Restart into ‹version›* and switch over immediately when clicked (or automatically after you close the app).

**New in 1.9.1** (tried in automated tests and desktop flow tests against stand-ins; the real vendor programs, GitHub PR re-runs, live Connect server and physical Mac below have not been tried for real yet)

- **New CLI providers (Kiro, Cline, Kilo Code, Hermes, Factory Droid, Mistral Vibe, Pi):** all seven are marked *Untried* and tested only against stand-ins. If you install one and sign in through *Settings → Accounts → More programs*, please report any mismatch in flags, sign-in flow or model listing.
- **Antigravity `agy usage --json` (agy 1.5.22+):** *Check now* uses `agy usage --json` first and falls back to the status-line reader only for older `agy`; not yet tried against a live signed-in `agy 1.5.22+`.
- **Remote dev server in this computer's browser pane:** start a local dev server in a thread running on your Connect server and open it from *Local servers* in the desktop browser pane.
- **Pull request checks and review comments:** on a real GitHub PR with a failing check and review comments, verify *Re-run* and bringing review comments into the chat.
- **macOS `.app` version-check guard:** the path guard rejecting `*.app/Contents/MacOS/` binaries is unit-tested, but has not been run on a real Mac.

**New in 1.9.2** (tried in automated tests and desktop flow tests against stand-ins; live vendor programs, multi-PC Connect, Cloudflare tunnels, and physical macOS/Linux/battery hardware below have not been tried for real yet)

- **Automatic model catalog refresh:** open the model picker after updating Claude Code or Codex (or after 15 minutes) to confirm newly released models appear without restarting Octet.
- **Settings synced across Connect & per-machine overrides:** toggle app preferences (shortcuts, sound, *Enter steers*, diff layout, favorite models, etc.) on one PC and confirm they sync to another Connect machine, while any setting marked *Keep different on this computer* stays local without resetting other machines.
- **Lazy stdio MCP startup:** with a stdio MCP server configured, confirm tool listing is instant on subsequent threads without spawning the server until a tool is actually called, and that *Start right away* (`eager`) restores eager startup when needed.
- **Cloudflare HTTP/2 fallback & sleep/wake recovery:** on a machine running `octet connect publish` or resuming from sleep / VPN switches, verify idle Claude/Codex runners recycle cleanly and a flapping QUIC tunnel switches to HTTP/2.
- **PR failing check logs, worktree promotion, expanded imports, and GitHub owner rules:** on a real GitHub PR with a failing Actions check, test *View log* and *Send log to chat*; promote a folder-mode thread with *Move to its own copy*; import a chat from Cursor/OpenCode/Antigravity/Pi/T3 Code; and verify automatic GitHub account selection by repo owner.
- **Opt-in 24-hour-soak AI CLI auto-updates, AC-only keep-awake, and Linux terminal `BROWSER`:** verify battery-vs-AC keep-awake on a laptop, `BROWSER` URL opening inside a Linux thread terminal, and automatic CLI updates after 24 hours when enabled.

**New in 1.9.3** (tried in automated unit, integration, and desktop flow tests against stand-ins; live multi-PC Connect delegation, live SSH server workspace sync, live dictation cleanup, and live GitHub API rate-limit responses below have not been tried for real yet)

- **Live `/compact` progress & Helpers overview:** run `/compact` on a long thread to confirm the live *Compacting…* indicator appears in the thread, sidebar, *Details* card, and terminal screen; run `/swarm` or sub-agents to inspect the sidebar rollup and **Helpers** overview pane.
- **Cross-machine delegation & fleet AI program updates:** on two joined Connect computers, ask a thread to delegate a helper task to the other computer (confirming first-time approval and remote helper status) and test *Settings → Updates → AI programs* (*Check all* / *Update all*).
- **Remote compute offloading (`server_sync`):** on a project with a real SSH Project Server configured, ask the AI to sync the workspace and run tests remotely, verifying `.git` and `.env*` stay excluded and approval prompts appear.
- **Agent `paths:` triggers & smart search:** add a `paths:` pattern to an agent in `.octet/agents` and ask in plain words (for example *"use website reviewer to review"*) to verify matching and `[matches changed files]` hints.
- **Dictation grammar & spelling cleanup, Connect drift banner, and GitHub PR caching:** enable *Clean up grammar and spelling* in *Settings → Voice* and verify *Use raw words* undo; keep a shared setting local on one computer and test *Reset all to shared* / *Push to all computers* in *Settings → Connect*; open a GitHub PR repeatedly to confirm smooth caching.

**New in 1.9.4 — Computer Use (opt-in desktop control)** (tried in automated unit, engine, CLI/E2E, and desktop/mobile UI tests against the fake driver and mock engine; live OS accessibility/input/capture APIs and real sandboxes below have not been tried for real yet)

- **Windows live Computer Use:** turn on *Settings → Computer Use* (or `octet computer on`), open a simple app such as Notepad, and ask a thread to inspect and type into it. Confirm the per-app approval card appears first, Octet itself and password managers never appear in `octet computer windows`, the live **Computer** pane streams frames and supports **Take over** / **Hand back** / **Pause** / **Emergency stop**, moving the mouse or pressing Escape pauses/stops AI control, and the display stays awake while active.
- **Sentinel high-privilege warnings:** ask a thread to interact with a terminal or File Explorer (even in *Full auto*) and confirm Octet always prompts with the Sentinel warning.
- **Virtual desktop & sandbox modes:** test *Isolated virtual desktop* (`CreateDesktopW` on Windows, `Xvfb` on Linux) and *Sandboxed desktop* (Windows Sandbox `.wsb` or Docker Desktop with network off by default) from *Settings → Computer Use* or `octet computer sandbox start`.
- **macOS & Linux live readiness:** verify *Settings → Computer Use* readiness diagnostics and permissions hints on a physical Mac (Accessibility & Screen Recording prompts) and on Linux (`Xvfb`, `wmctrl`, `xdotool`, `scrot`/`import`/`grim`, `pyatspi`).
- **Remote watching & opt-in remote control over Connect:** from a phone or second computer, verify a look-only device can watch the live **Computer** pane without control buttons, a full-rights device sees the top Active Control Banner with **Pause** / **Emergency stop**, and remote takeover works only after enabling *Allow remote control through Octet Connect* locally on the host computer.

**With your own domain**

- **The Cloudflare sign-in:** on the server, `octet connect publish <your name>`, open the address it prints and choose your domain: it should end with "Connect is published: your devices reach it at wss://<your name>."
- **Joining at that name:** `octet connect pair` on the server and the link on the PC: the PC should wait with a code, and the server ask about it with the same code.

**On the real server (Ubuntu)**

- **Installing:** `install.sh`, then `octet version`: it should print 1.9.4.
- **Set up from `sudo -iu octet`, new in 1.4.1:** with the user and lingering as in [Getting started in a terminal](#getting-started-in-a-terminal-linux-or-windows-without-the-app), `octet connect setup` in that shell should no longer say "Failed to connect to bus". After a restart of the server, `octet connect status` and `octet engine status` should both say they run. If it still cannot, it should name `sudo loginctl enable-linger octet` and what to type afterwards.
- **Connect through Tailscale:** `octet connect setup`: it should print a `wss://….ts.net` address and a pairing link, and Connect should be running again after a restart of the server (`octet connect status`).
- **`stay-on`:** `octet settings stay-on on`, restart the server: `octet engine status` should say the engine runs.
- **A thread there from the PC:** *Run on* ▸ *Server* under a new thread's box, send a message, switch the PC off: the answer should be there when the PC is back.
- **The browser on Linux:** `octet browser status` should name a browser or say what is missing; a thread asked to open a page should show it in the pane.

**On a real phone**

- **The app:** install `Octet.apk` from the newest release and scan the code of `octet connect pair`: the list should show your computers' threads and "Connected · up to date".
- **Mobile data:** switch Wi-Fi off: the list should stay "Connected · up to date", and a message should still go.
- **Notifications:** switch *Stay connected for notifications* on, close Octet and lock the phone: a thread that runs over 20 seconds should end as "‹computer›: Finished: ‹title›".
- **A maker's battery saver:** leave the phone locked for some hours with its maker's settings as they are: notifications should still come (if not, say which phone it is).

**The first release with the phone app**

- **Installing it from the release page:** download `Octet.apk` from the 1.2.0 release on the phone and open it: Android should install Octet (the release page also has `Octet.apk.sig` beside it).
- **An update over itself:** a phone with the app of an earlier release (1.2.0 to 1.3.0), paired with a Connect whose computer has 1.4.0, should show "Octet 1.4.0 is ready." (once that computer has fetched 1.4.0's phone app: within six hours, or at once with `octet connect app --check` there) and, after *Install*, Android should update the installed app over itself, still paired ([Updates of the phone app](#updates-of-the-phone-app)). This has not happened yet with any release.
- **The key's backup:** keep the backup of the app's signing key somewhere other than this PC. Without that key no later release can update the installed app ([Releases](#releases)).

**Not yet tried for real**

- Only Claude Code and Codex have been tried with the real programs.
  Antigravity, Cursor, OpenCode, GitHub Copilot, Kimi Code, Grok, Kiro,
  Cline, Kilo Code, Hermes, Factory Droid, Mistral Vibe and Pi are
  written from the vendors' documentation and tested against a stand-in. A
  program that differs from its documentation (how it is started, how it
  signs in, what it sends) will not work until Octet is corrected.
- Antigravity over ACP (`agy acp`) was tried against a stand-in, and with
  the real program (1.5.13) only as far as its first answer (`initialize`,
  in empty folders, with nobody signed in), not with a signed-in account:
  how it answers a session and which models and settings it offers over
  ACP are not known yet. Where it offers no model the thread asks for,
  Octet runs it the old way instead and says so. A thread whose Antigravity
  changes from one way to the other does not hand one way's conversation to
  the other: it starts a new one there, which is told what was said, with a
  line in the thread saying so. Over ACP it cannot go back to an earlier point
  of its conversation itself (Octet tells the conversation again, as for
  every ACP program), `/compact` is Octet's own, and a question with fixed
  answers that it asks is only answered in Full auto.
- Claude Code's own ways of going back and forking, the effort picker
  without a restart, Stop emptying its queue, its usage on demand, the
  lines about summarising and another model answering, and the tools taken
  away were built from Claude Code's documentation and from another app's
  code, and tried against a stand-in only, not with the real program. Two
  of them are not in Claude Code's documentation at all: cutting its
  conversation at an answer (`--resume-session-at`) and asking for its
  usage (`get_usage`). Each falls back to what Octet did before when Claude
  Code refuses it (a new conversation that is told what was said, a
  restart with the new effort, a plain stop, no usage shown), but a Claude
  Code that accepts one and then behaves differently from what was read
  would not be noticed. For cutting the conversation that would matter
  most: a Claude Code that took the option and ignored where to cut would
  remember the undone work while the files were put back, and nothing Octet
  can see at that start tells the two apart. That is why it waits behind
  `claude-keeps-memory`, off unless you switch it on, with a way to check
  it ([Going back, and forking](#going-back-and-forking)). Going back
  inside Claude Code's conversation works only for messages sent after
  this was built; for older ones Claude is told what was said, as before.
- Antigravity, over ACP or the old way, is one account per computer: it
  keeps its sign-in in the system's key store under its own name, and
  Octet starts it with its own folders, not pretending it runs anywhere
  else. When it is not signed in, the thread says to sign in again in
  *Settings → Accounts* (or with `octet account add antigravity`); the
  thread itself starts no sign-in.
- Antigravity makes two empty folders, `.gemini/skills` and
  `.agents/skills`, in a project it works in. Octet leaves them.
- Antigravity unpacks itself (about a gigabyte) into its temporary folder
  at every start. Octet gives each start a folder of its own,
  `tmp/agy-XXXXXXXX` in Octet's folder, removed with what is in it when the
  program has stopped; one left by a start that died goes at the next
  start of Antigravity.
- Signing in to Claude Code and Codex without a terminal window was tried
  with the real programs (Claude Code 2.1.326, Codex 0.169.0) as far as it
  goes without a person: the vendor's page and code come up, a made-up
  code is refused in the vendor's own words, giving up leaves nothing
  behind. A whole sign-in through it, approved in the browser, has not
  been done yet. `--terminal` is the way that has.
- Antigravity's followed sign-in (`agy acp --login`) was tried with the
  real program (1.5.17, on Windows) only as far as it goes without a Google
  account: it prints Google's address and opens the browser itself, a
  made-up code is refused in its own words, and closing it ends it. A whole
  sign-in, where Google's page ends with a code that Antigravity takes and
  then keeps the login, has not been done. Whether it opens a browser by
  itself on Linux or a Mac is not known; there the dialog shows the
  address with *Open here*.
- Antigravity's sign-in without a code (1.3.0: Octet asks `agy acp` to
  `authenticate` with `oauth-personal`) has **never been tried with the
  real program**, not even its first step. Everything Octet expects of it
  (that agy opens the browser by itself, the line with Google's address it
  prints, what it answers when it has no browser or an older version
  lacks the method, how long it takes, and that agy then holds the
  sign-in) is taken from reading another app's code (T3 Code's), and was
  tried only against a stand-in for agy. If the real agy differs, the
  dialog should turn into the way with a code, and that is a fault to
  report.
- The sign-in in a terminal inside the dialog (Cursor, OpenCode, GitHub
  Copilot, Kimi Code, Grok, and *Show ‹name›'s own sign-in screen instead*)
  was tried only against stand-ins: in the app's screens against sample
  data, and once in a debug build of the Windows program (Cursor's
  stand-in went through in the dialog's terminal, with no console
  window). It has not been tried with any real program.
- `stay-on` on Linux (the `systemd` service) has not been run on a Linux
  computer yet; only the file it registers is tested. On Windows it was
  tried.
- [Names and suggestions written by a small
  model](#names-and-suggestions-written-by-a-small-model) were tried only
  against a stand-in. The command lines follow the vendors' own `--help`
  (Claude Code 2.1.326, Codex 0.169.0), but no real one-off run has been
  made. It works for Claude Code, Codex and the services reached with an
  API key; Antigravity and the programs reached through ACP (Cursor,
  OpenCode, GitHub Copilot, Kimi Code, Grok) are never asked, and their
  threads keep the first line as their name. Which model is the smallest
  is told by its name alone, from the models the first account of that
  provider listed; a model a service lists but the account may not use
  makes the run fail, and the first line stays.
- [The guard](#a-guard-against-catastrophic-commands) in Claude Code and
  Codex was built from their documentation and Codex's source (0.169.0)
  and tried only against a stand-in: that Claude Code runs the hook in Full
  auto, and that Codex runs it (and trusts it) when Octet starts it as
  `app-server`, has not been seen with the real programs. To check on your
  computer, ask a thread on each to run `octet-guard-test`: it should come
  back refused by Octet's guard. If it runs instead, the guard does not
  reach that program, and the command runs as it did before the guard. A
  Codex that will not start with the guard's setting is started again
  without it, and the thread says *Octet's guard could not be given to this
  Codex*. The same happens when the folder of Octet's program or of its
  home has `%`, `"`, `^` or `!` in its name on Windows (or a line break on
  any computer): Codex runs the hook through a command line those could
  change, so it is not given one. If a version of Claude Code should refuse
  Octet's setting, threads on it fail with Claude Code's own message;
  `octet settings guard off` stops Octet handing it over.
- Octet Connect has been tried on one PC only, with two (for its newest
  parts three) separate Octets on it. Not tried: a real server, two real
  computers, Linux by a person (GitHub's Linux checks run its automated
  tests), the real Tailscale, a Cloudflare account and a domain
  of your own (publishing ran against a stand-in; the real Cloudflare and
  its program `cloudflared` were met once, without an account), the real
  Windows key store, real AI accounts and real GitHub projects through
  Connect. The full lists are
  under
  [Octet Connect: Tried and not tried](#tried-and-not-tried).
- The phone app has been tried in a virtual phone (Android 17) on the
  development PC only, and started in GitHub's virtual phone by the checks:
  never on a real phone, never installed as a release builds and signs it
  (the release's `android` job, with the real key, built and signed it once,
  in a build of 1.2.0 that was not published), never through the real
  Tailscale, through the real Cloudflare only once (a throw-away tunnel
  without an account), and never with a real speech service.
  The full lists are
  under
  [The phone app: tried and not tried](#the-phone-app-tried-and-not-tried).
- Dictation was rebuilt after its first version (another speech engine,
  another list of models, cloud services added; see
  [Dictation](#dictation)). What follows is about the rebuilt one. It was
  tried in a development build of the app with the speech engine in it, a
  scratch Octet home and a pretend microphone that plays a recording, not
  with a person speaking. Three runs, in which every step passed:
  - *This computer, from Off* (an English recording): the first press
    opens Settings → Voice and records nothing; choosing *This computer*
    is kept at once; the next press shows *Set up dictation* with the
    recommended model, which was downloaded from its real address and
    checked (731 MB in 17 seconds); *Start dictating* listened without
    any question from the page engine; the words landed at the cursor;
    throwing away and Esc leave the box alone; the speech helper stopped
    from outside gives a plain sentence and the next dictation works;
    switching to *Off* while listening throws the dictation away; nothing
    of the sound or the words was left in the Octet home.
  - *Swedish*: with Swedish added to *Languages you speak*, the
    recommended model becomes Parakeet Ultra and the button beside the
    microphone says `Auto`; Parakeet Ultra was downloaded from its real
    address and checked (740 MB in 18 seconds); a Swedish sentence, with
    the language worked out, was written word for word; fixing Swedish
    beside the microphone makes Canary 1B v2 *Recommended* and Parakeet
    Ultra *Faster*; the long list shows 58 models and can be searched;
    *Try it* wrote one of the person's own words their way; removing
    Parakeet Ultra deleted its file and its note, and the other
    downloaded model took over.
  - *Cloud*, against **stand-ins on this computer** that pretend to be
    OpenAI, Grok and OpenRouter, with made-up keys: nothing is saved
    before *Use ‹name›*; an account with an address of its own is not
    offered; each stand-in received exactly the fields described above,
    with the sound file last; OpenRouter's list was fetched without a
    key, and *Use OpenRouter* stays disabled until a model is chosen;
    each answer landed in the message box with the person's spelling; a
    refused key gives a plain sentence and writes nothing; *Try it* goes
    to the service and into no message; the key was in no file but the
    scratch key store and not in the page; the words were in no file;
    *Off* again makes the microphone open Settings → Voice.

  The speech helper alone was also run with Parakeet Ultra: English and
  Swedish sentences came back right, five minutes of speech took about 20
  seconds, a model that is not downloaded and an unknown one each answer
  with a sentence, a file with one changed byte is refused as damaged, and
  the second start skips the whole-file check.

  **Not tried:** any of the three real cloud services — no key was used,
  so whether OpenAI, Grok and OpenRouter accept these requests as sent is
  known from their documentation only; what happens when a service takes
  too long; a person speaking into a real microphone; dictation with the
  files of a published release (1.2.0 is the first release with the
  speech engine in it; GitHub's checks build the engine on Windows and
  Linux on every push, with the engine's own build step, and the release
  checks that its files need no library a plain computer lacks, see
  [Releases](#releases), but nobody has dictated with them); how much
  slower the engine is on Linux without
  such a library (it then does those sums with its own code) was not
  measured; dictation on Linux; a
  processor without AVX2; and, inside the app, any model other than
  Parakeet Unified English 0.6B and Parakeet Ultra (Canary 1B v2 was
  measured in the trial only; the other 55 were never run). How it
  compares with Windows' own dictation was not looked at either.
- In one recording spliced together from four different speakers, Parakeet
  Ultra left out a quiet four-second part that lay between two louder
  ones; the same part alone was written correctly, and three other
  spliced recordings came back whole. So a quiet passage among loud ones
  can go missing. Read what was written before you send it.
- [Carrying on by itself](#carrying-on-by-itself) has been tried against
  the stand-in programs and the stand-in service only, never after a real
  limit, a real overload or a real lost connection. What the real programs
  say at those moments is taken from their documentation and from what they
  were seen to say elsewhere; a wording they change may be read as an
  ordinary failure, and then the thread simply stops as before.
- No API-key service has been tried with a real key. The lists of models
  Octet falls back on, and which models take an effort level, are not
  checked against the live services. A refused key is always reported as
  "key not accepted", whatever the service's actual reason.
- Also not tried with the real things: a pull request and a push to GitHub
  from Octet (pushing is tested against a local repository), Codex's use
  of Octet's own tools for sub-agents and skills, Windows notifications,
  dragging files from the desktop and pasting from the real clipboard, and
  the start-with-the-computer entry on a real sign-in.
- What is new in 1.2.1 was tried against stand-ins, and its screens were
  looked at in a browser against sample data (light and dark, wide,
  narrow and the phone's layout). The Windows program was also run with
  it once, on 2026-11-25: a debug build, with a throw-away Octet folder
  and the stand-in programs, driven through the web view's debugging
  connection rather than with a real mouse and keyboard. Seen there: the
  new look (the list, the header, the *Details* card, the message box); a
  first thread without a project folder, offered by itself on a computer
  with no folder yet, answered by the stand-in, its folder made under
  `chats/`; a right-click on a thread's card giving Octet's menu (*Open* …
  *Archive*), and on the background no menu at all; Octet's clipboard
  command returning the real clipboard's text; Antigravity's and Cursor's
  sign-in against the stand-in going through in the dialog, Cursor's in
  the dialog's terminal, with no console window; and the page not
  reloaded by F5, Ctrl+R or Ctrl+P sent through that connection. **Not
  tried:** a real mouse's right-click and real key presses (whether the
  web view's own menu and keys are really gone can only be seen by a
  person), *Paste* chosen from the menu, a release build, and anything
  with a real account. A thread's pull request was tried only with a
  stand-in for `gh`, never with the real `gh`, GitHub or a real pull
  request; what `gh` prints for each state is taken from its
  documentation and its source.
- What is new in 1.3.0 was tried against stand-ins: the app's screens were
  looked at in a browser against sample data (light and dark, wide,
  narrow and the phone's layout), and its rules are covered by automated
  tests. The Windows program was run with the new menus once, in late
  November 2026: a debug build, with a throw-away Octet folder and the
  stand-in programs, driven through the web view's debugging connection,
  with the menus photographed from the screen and keys sent to the
  program's own window. Seen there: Windows' own menus on the thread's
  title and card, the project, the message box, a sent picture and a sent
  file, and their sub-menus; *Copy image* read back from the clipboard
  with PowerShell (the picture and its formats, PNG among them); *Save
  image…* with Windows' save dialog; the picture viewer; the Menu key and
  Shift+F10; and two ways in which the program froze with a second menu,
  fixed and checked again. **Not tried:** the entries that open your own
  programs (*Open in file viewer*, *Open folder*, *Reveal in File
  Explorer*, *Open* on a file, *Open link*, a pull request), a picture
  copied into another program, a real mouse and keyboard, a release build,
  macOS and Linux. The model picker, the message box, the header and the
  browser pane's new bar were looked at only on sample data, never with
  the real browser or a real account. Updating Claude Code and Codex was
  tried only against stand-ins for the programs, their makers' pages and
  the package managers (no test reaches the internet, and no real update
  command was ever run); how a real Codex installed with npm is
  recognised rests on npm's usual layout.
- What is new in 1.4.0 was tried against stand-ins: the app's screens on
  sample data (light and dark, wide and the phone's layout) and automated
  tests for each part, the engine's with the real Edge for the browser's
  new parts. The Windows program was run with it once, on 2026-12-01: a
  debug build, a throw-away Octet folder, the stand-in AI and the real
  Edge, driven through the web view's debugging connection. Seen there:
  deleting a thread with its own copy (the copy gone, its branch still
  there, another thread's records untouched) and a plain one; the browser
  pane's address, zoom to 150%, find, the camera's file and notice, and
  hard reload; the Settings screen. **Not tried:** Windows' own Yes/No
  question, *Copy image* and *Show in folder* from the screenshot's
  notice, Ctrl+F against the window's own find bar, a real mouse and
  keyboard, a release build, and **asking the real Codex and Claude Code
  for their limits without a thread** (the stand-ins answered, stayed
  silent and refused, and were ended each time; whether the real Claude
  Code answers before its first turn, what the real Codex answers for an
  account that is signed out or signed in with a key, how long a cold
  start takes on a slow computer, and whether ending the real programs
  leaves nothing behind on Windows are not known). Changing,
  removing and adding agents, skills and commands, and the working rules
  without the sub-agent point, were tried against the engine's automated
  tests and the stand-in AI only.
- Attachments and tool servers have met stand-ins only, on every service,
  Claude Code and Codex included. Not tried for real: whether Claude Code
  and the other programs accept pictures the way Octet sends them, whether
  Codex reads a picture file and takes a web server's headers the way its
  documentation says, and whether each program passes its environment on
  to a tool server it starts.
- The Linux program was not built or tried on the development computer
  for this release (that includes the part that starts your tool servers
  there, the terminals, the uninstaller, Connect and the browser). GitHub's
  automated checks build it and run every automated test on Linux on every
  push; no person has run it on a Linux computer. The one exception is the
  part that holds commands to the project, which was built for Linux and
  tried there (under WSL, Linux 6.6).
- Removing Octet and the terminal in the app were tried on Windows 11
  only. The *Remove Octet* entry in Windows' own list of apps was checked
  against a scratch copy of that list, not by removing a real install.
- The window has no title bar of Windows' own, so pointing at its maximize button does not show Windows 11's snap layouts (snapping with Win+arrows and by dragging to a screen edge still works).

**Safety**

- For API-key accounts the operating system holds the AI's commands to
  the project (see [What the AI may do without asking](#what-the-ai-may-do-without-asking)).
  What that does not cover: the internet (a held command can still send
  and fetch; blocking that is still to come), reading (it can read
  whatever you can), and the project itself (it can change anything inside
  it, including scripts that you or Git run later). It is a guard against
  mistakes and against an AI that was talked into something by what it
  read, not a cage for a program written to break out.
- On Windows the walls are Windows' own lower level of trust for programs.
  Octet marks the project folder, and the folder Git keeps the repository
  in, as open to such programs. The mark stays on the folder when Octet is
  removed (`icacls <folder>` shows it as a *Mandatory Label*). Programs
  built inside a marked folder inherit that lower trust on Windows (so a
  test or executable run from inside it may not be able to write to your
  normal temporary folder); working in a thread's own copy leaves your main
  project folder unmarked, and you can reset a folder's label at any time
  with `icacls <folder> /setintegritylevel "(OI)(CI)M"`. Windows cannot tell
  one marked folder from another: a command held to one project could change
  another folder that an API-key thread of Octet has worked in. Some
  programs do not work with less trust (anything that writes to the registry
  or to its own folder under your home folder); that is what the question
  about running without the walls is for.
- On Linux the walls are Landlock. They hold back changes to what is in
  files and folders, not changes to a file's permissions and dates. Before
  Linux 6.2 there are no walls at all, and the thread says so.
- The files the AI changes with its own editing tools are checked by
  Octet's rules (the paths, and your yes or no), not by the walls.
- What you type in a terminal of the app is yours and is not held.
- A "read-only" agent: on an API-key account it is not given the tools for
  changing files, and its commands are held to changing nothing (where
  commands can be held at all; otherwise it may only run a short list of
  harmless commands without asking). On Claude it is not given the editing
  tools but can still run commands. On the programs that are not yet tried
  it relies on the program asking Octet for permission.
- A project's tool servers run as you once you have allowed that project,
  and the yes covers later changes to the project's `.mcp.json` too.
- For a tool server on the web, its headers (often a token) are handed to
  the AI's own program. Only servers that are programs keep their tokens
  between your file and the server.
- The install scripts rely on GitHub's secure connection for the download;
  they do not check Octet's own signature (updates from inside Octet do).
- With Octet Connect, the computer Connect runs on is one place from which
  every joined machine can be driven, and it holds a copy of all your
  conversations. Every computer that runs threads can read the API keys
  your computers share. What is done about it, and what is not yet, is
  under
  [Octet Connect: Risks, said plainly](#risks-said-plainly).

**Installing the AI programs (1.5.0)**

- Never run with the makers' real installers; only a stand-in script on
  this PC (Windows PowerShell). The Linux and macOS way (`bash`, `sh`,
  the memory sentence) is built and tested on GitHub's machines only.
- The makers' hosts are a fixed list (`claude.ai`, `downloads.claude.ai`,
  `chatgpt.com`, `releases.openai.com`, `antigravity.google`). A script served from anywhere
  else is refused ("it led to another address") until Octet is corrected.
- Claude Code's installer needs `bash`; without it Octet refuses before
  fetching anything. Where `bash` is not in `/bin` or on the PATH, it is
  not found.
- On a small server the install can be killed for lack of memory (code
  137; Claude Code needs about 512 MB free).
- An older Codex installed with npm, earlier on the PATH, may be found
  instead of the new one.
- A Windows Group Policy on running scripts overrules `-ExecutionPolicy
  Bypass`; the install then fails with PowerShell's own error.
- Codex's installer changes your shell profile or user Path itself; the
  running Octet does not get the new PATH, but looks in the installers'
  folders. Whether Codex's Windows installer keeps `%NAME%` entries in
  the user Path is not known.
- Octet puts a byte-order mark at the start of every Windows script so
  that Windows PowerShell reads it as UTF-8; not tried with the makers'
  real scripts.
- The scripts are believed to ask nothing (Codex is told so); a script
  that still asks reads nothing and may wait until the 10-minute limit.
- An update has no *Stop* in the app (an install has); the engine can
  stop one.
- Only Claude Code, Codex and Antigravity are installed; the others get a
  link.
- Antigravity's installer (Google's, new in 1.6.0) was added without a
  real run, on the owner's word: its scripts were read, never run. Google's
  script then runs `agy install`, a program Octet has not read, which sets
  up the shell; whether it asks anything when nothing is on its input is
  not known (an install that waits ends after 10 minutes). Its host list
  is `antigravity.google` alone. Its version is read once after the
  install, with `agy --version` given 10 seconds; Antigravity unpacks
  itself on a start, so the end may say Octet could not read the version.

**Accounts and services**

- One login per computer for Antigravity, Cursor, OpenCode, GitHub Copilot
  and Grok: their programs have no setting that keeps accounts apart, so
  Octet connects one account of each. (Kimi Code documents one.)
- The list of models of an API-key service comes from the first account's
  key. A second account whose key may use other models still sees that
  list.
- Octet remembers that an account ran out per account, not per model.
  So a limit of one model only (some services keep one for their largest
  model) still counts for the whole account, and a thread waits for it
  even when another model of that account could have gone on.
- Only Claude Code and Codex say when a limit resets. A thread on any other
  service (and on an API key, whose credit does not reset by itself) is not
  [waited for](#carrying-on-by-itself) after a limit: it stops as before.
  Busy services and lost connections are waited for on every service.
- Antigravity over ACP is like the programs below: it asks you for
  permission through Octet, gets skills, tool servers (those that are
  programs), the browser and sub-agents, and Octet's guard covers it.
  Run the old way (an older Antigravity without `agy acp`, one whose
  ACP start failed, or one that does not offer the thread's model over
  ACP; the thread says so in a line), because of how that
  way works: it cannot ask you for permission through Octet, so in "ask"
  mode it skips anything that would need a yes (choose accept edits or
  full auto to let it change files); it cannot be given skills, tool
  servers, the browser or the ability to start sub-agents (it can be one);
  the guard does not reach it; it gets attached pictures as file names
  only. Either way a steered message stops the current answer and is sent
  next.
- Cursor, OpenCode, GitHub Copilot, Kimi Code, Grok and Antigravity over
  ACP: a steered message
  stops the current answer and is sent next. In "ask" mode they may also
  ask before using Octet's own tools (skills, sub-agents). Cursor's program
  is called `agent`, which another program on your computer could also be
  called.
- Costs are shown only where a service reports them; for API keys Octet
  shows tokens, not money.
- The [usage card](#finding-and-keeping) shows this computer's accounts
  only, not those of your other computers. Only Codex, Claude Code and
  Antigravity subscriptions can be asked by *Check now*. A Claude Code
  sign-in that the service refuses is told by the first check too: Claude
  Code then gives its sign-in up itself, and the check looks once more
  before it answers. Only while the service cannot be reached at all does
  the account say *No answer from Claude Code just now…*. The others show
  what their threads reported. An account set aside
  is not asked. A check started in another window does not turn the arrow
  here, though its readings arrive.
- Codex accounts sharing their conversations has been tried against Octet's
  stand-in Codex and, with the real Codex 0.169.0, only without an account
  (that it keeps its databases where it is told, and finds a conversation
  through a linked `sessions` folder). Two real accounts carrying one
  conversation on have not been tried yet, and a later Codex may refuse to
  reopen a conversation another account made: the thread is then told the
  summary, as before. The databases of a Codex account that joined later
  (with conversations of its own) stay in its folder, unused, as they cannot
  be merged with the shared ones; its conversations themselves are all in
  the store. An account in whose folder no link can be made (a file system
  without them, a policy) keeps its conversations apart.

**Attachments and tool servers**

- A picture over 7 MB is sent as an ordinary file, not as a picture; Octet
  does not shrink pictures by default (unless *Resize large pasted images*
  is switched on in Settings). Claude Code gets every picture as a path in
  the thread's pictures folder and opens it with its Read tool; that it
  reads there without asking (the folder is given with `--add-dir`) has
  not been tried with the real program. A picture over 7 MB goes by its
  own path, as before, which Claude Code may ask about in *Ask* mode.
- On an API-key account, any "invalid request" refusal in a conversation
  that has pictures makes Octet drop the pictures and try once more — also
  when the pictures were not the reason.
- API-key accounts cannot use tool servers on the web, and
  `octet mcp test` cannot try them. `sse` entries are ignored.
- Under a subscription program, `${VAR}` in a tool server's entry is filled
  in from the cleaned environment: the vendors' API-key variables are not
  there.
- When a tool server fails to start under a subscription program (a
  missing entry, a variable that is not set), the reason goes to that
  program, which may not show it to you. `octet mcp test <name>` says why.
- A change to your tool servers (on, off, allowed, added) reaches a thread
  only when its AI program is next started.

**Working on code**

- A thread's own copy holds what git tracks. Files git ignores
  (`node_modules`, `.env`, build output) are not in it, except those
  `.worktreeinclude` names; the AI may have to install or build again
  there, unless the project's set-up command does it
  ([a copy that is ready to work in](#its-own-copy-of-the-project)).
- Going back puts the *folder* back. In a folder several threads (or you)
  work in, that also undoes what the others changed since.
- Recording the files takes about half a second per message. The records
  are kept in the repository (hidden from your branches) and are not
  cleaned up yet.
- Skills, commands and memory are read from the project folder, not from a
  thread's own copy: a change to them inside a copy has no effect until it
  is merged.
- A chat brought in from Claude Code or Codex works in the project folder
  itself, and brings the messages and answers only — not the tool calls.
- In the terminal screen, `/search` leaves archived threads out
  (`octet search --all` includes them).
- Deleting a thread can leave its copy's folder under `.octet\worktrees`
  in two rare cases: a copy that was still being made ready more than 15
  seconds after you deleted the thread (nothing waits for it any more),
  and, when you answered *No* to deleting the copy, an archived thread
  whose copy was still about to be put away (deleting cancels that). Such
  a folder can be removed by hand (`git worktree remove` in the project).
- Removing or renaming one of Octet's own agents, skills or commands is for
  this computer only: your other computers of
  [Octet Connect](#one-set-of-settings-for-all-your-computers) keep it, and
  *Bring back the ones Octet came with* acts here only. Your own files
  (new and changed ones) do reach them.
- A command in Codex's prompts folder (`~/.codex/prompts`) named like one
  of Octet's own (`init`) shows as yours and *Changed*, and still wins
  after *Back to Octet's own* or *Delete*: Octet reads that folder but
  never writes it, so remove the file there yourself.

**The app**

- The Windows app is not signed with a paid certificate, so Windows asks
  once before running the downloaded file.
- Dictation shows no text while you speak: the words appear when you have
  finished. On this computer it does not use the graphics card yet, so the
  largest speech models on the list are slow, and it needs a processor
  with AVX2 (about 2013 or later); on an older one, use a cloud service.
  With a cloud service, a recording that is on its way cannot be called
  back. Dictation is in the app only, not in the terminal screen. Windows'
  own dictation (Win+H) still works in the message box.
- Linux has the terminal only. (It can be the meeting point of
  [Octet Connect](#octet-connect) and a machine in it; the limits of that
  are listed there.)
- The phone app is for Android only, works only through Octet Connect,
  and runs nothing itself; its own limits are under
  [Known limits of the phone app](#known-limits-of-the-phone-app).
- The terminals in the app are for you: the AI cannot start something in
  one and read it back yet (a development server it should keep an eye on,
  say).
- The terminal screen (`octet` in a terminal) has no terminals inside it;
  `octet terminals` lists and shows the ones opened in the app.
- Signing in to Cursor, OpenCode, GitHub Copilot, Kimi Code and Grok runs
  that program's own sign-in in a terminal inside the sign-in dialog:
  Octet cannot follow it the way it follows Claude Code, Codex and
  Antigravity. When such a program ends without signing in, the dialog
  cannot tell why; what the program said is in the terminal above.
- The notes under *About this thread* are Antigravity's two, for now. A
  thread from before 1.2.1 has them in its conversation as lines; the app
  shows those under *About this thread* too. The terminal screen shows
  notes as lines in the conversation, old and new alike.
- Going back twice in a row puts both messages' text in the message box.
- The browser pane's find on page does not look inside frames, fields,
  pictures or drawings, and a picture of a page over 12 MB is refused; see
  [Limits of the browser, said plainly](#limits-of-the-browser-said-plainly).

## How it works, in one paragraph

Octet never handles your subscription logins itself. For each subscription
account it runs the vendor's own official command-line tool (Claude Code,
Codex, …), in a private folder for that account where the tool allows it,
and talks to it through the tool's documented automation interface. Signing
in opens the vendor's normal browser page. For an API-key account there is
no such tool: Octet sends the conversation to the service itself and runs
the tools the AI asks for. Either way Octet keeps its own copy of every
conversation, which is what lets a chat continue when you switch model,
account or provider.

Three kinds of process cooperate, all on your machine, none listening on the
network:

| Process | Job |
|---|---|
| window (the desktop app, or `octet` in a terminal) | What you look at. Safe to close at any time. |
| engine | Small background coordinator. Starts by itself. |
| runner (one per working thread) | Owns that thread's AI process and its history file. |

Because threads live in runners, closing the window, losing an SSH
connection or installing an update does not stop running work.

That is the whole picture on a computer where
[Octet Connect](#octet-connect) is not set up. Where it is, two more
appear:

| Process | Job |
|---|---|
| Connect (on one computer, normally your server) | The meeting point. It listens on that computer's own address only (`127.0.0.1`); Tailscale, or the Cloudflare tunnel it runs itself for a name of your own, passes your own devices on to it. Everything after a device's first greeting is sealed by Octet itself. It knows which devices may come in and passes messages between them. It also keeps a copy of every machine's conversations, which it answers from while a machine is off, and the newest version of the settings your computers share (secrets only sealed). |
| link (on every machine that joined) | Connects that machine outward to Connect, and gives each device that comes in an ordinary window connection to the engine there. It checks every request against what that device may do. It also sends Connect what is new in the machine's threads, and keeps the machine's shared settings in step with the others. |

Machines and windows only ever connect outward. Nothing on your PC is
opened for others to connect to.

Everything Octet stores is in the `.octet` folder in your home folder.

## Building from source

Requires Rust (stable); the desktop app also needs Node.js and builds on
Windows only.

```text
cargo build --release                   the `octet` program
cargo test                              everything except the desktop app

cd apps/desktop && npm ci && npm run build      the app's screens (needed before the next line)
cargo build --release -p octet-desktop          the desktop app
```

The program is `target/release/octet` (`octet.exe` on Windows); the app is
`target/release/octet-desktop.exe`. Set `OCTET_EMBED_CLI` to the path of
`octet.exe` while building the app to get the self-installing file that is
published as `Octet-Setup.exe`. `npm run dev` in `apps/desktop` shows the
screens in a browser with sample data.

Dictation's speech engine (transcribe.cpp) is left out unless it is asked
for:

```text
cargo build --release -p octet-cli --features speech
```

That needs cmake and a C++ compiler while building; the finished program
needs nothing extra. It is built for processors with AVX2, not only for
the one that builds it, and with no maths library or OpenMP from the
computer that builds it (`.cargo/config.toml`). Without the switch Octet
builds and runs as usual; dictation on this computer then says that this
build has no speech engine, and dictation through a cloud service works
all the same. The published releases are built with it. (On the computer
this was developed on, the engine's own cmake step did not get through
when cargo ran it, for a reason that was not found; there the engine's
native part is built once by hand and `TRANSCRIBE_DIR` points at it, which
the `transcribe-cpp` library supports. GitHub's machines do not have that
trouble: its checks build the engine through cargo on Windows and Linux.)

**The phone app (Android).** It is built from `apps/mobile`, with the
same screens as the Windows app (`apps/desktop/src`). It needs, besides
Rust and Node.js:

- the Android SDK with the platform `android-37.0`, build-tools `37.0.0`
  and the NDK `29.0.14206865` (the versions GitHub's jobs use);
- a JDK, 17 or newer (GitHub's jobs use 21);
- Rust's Android targets: `rustup target add x86_64-linux-android
  aarch64-linux-android`.

The tools are named for each command, never as a setting of the
computer: `ANDROID_HOME` (or `ANDROID_SDK_ROOT`), `NDK_HOME`, and
`JAVA_HOME` (or `java` on the PATH), set in the terminal you build in.
Then:

```text
cd apps/desktop && npm ci                the screens' packages (the build makes the screens itself)
cd apps/mobile && npm ci
npm run build:debug                      a file for the virtual phone (x86_64), signed with a debug key
npm run build:release                    the file for phones (64-bit ARM), unsigned
```

The files land in
`apps/mobile/src-tauri/gen/android/app/build/outputs/apk/universal/`
(`debug/app-universal-debug.apk`,
`release/app-universal-release-unsigned.apk`). Each is built as the
version in the root `Cargo.toml`. For trying an update, `OCTET_APP_VERSION`
builds a debug file as another version; a release build refuses it ("A
release is always built as the version in Cargo.toml: remove
OCTET_APP_VERSION (it is only for debug builds).") and stops. A debug file
built with `OCTET_UPDATE_PUBLIC_KEY` set trusts that key for updates
instead of Octet's own (a scratch key, for trials); a release build has no
such switch.

Two helper scripts in `apps/mobile/scripts`:

- `node scripts/sign.mjs [unsigned.apk] [Octet.apk]` signs the release file
  with the app's key (by default the file `build:release` makes, into
  `apps/mobile/dist/Octet.apk`), then checks the signature. The keystore
  and its passwords come only from the environment: `ANDROID_KEYSTORE`,
  `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD`
  (and `ANDROID_BUILD_TOOLS` to pick the build-tools).
- `node scripts/smoke.mjs <Octet.apk> [--fresh] [--seconds 90] [--serial
  <device>]` installs a file on a running emulator or a phone on the cable,
  starts it, and passes when the pairing screen shows (`--fresh` removes
  the app first).

The Android program's clippy check needs the NDK's compiler named, or the
build finds no compiler for Android. In PowerShell on Windows:

```powershell
$llvm = "$env:NDK_HOME\toolchains\llvm\prebuilt\windows-x86_64\bin"
$env:CC_x86_64_linux_android = "$llvm\x86_64-linux-android24-clang.cmd"
$env:AR_x86_64_linux_android = "$llvm\llvm-ar.exe"
$env:CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER = $env:CC_x86_64_linux_android
cargo clippy -p octet-mobile --target x86_64-linux-android -- -D warnings
```

(For 64-bit ARM: the same with `aarch64` in place of `x86_64`.)

The tests never use real accounts, keys or the network: they run against
`tests/fake-agent`, one stand-in that plays all eight vendor programs and
the API-key services. No test downloads or loads a real speech model, and
the cloud services are played by a small server inside the test. No test
runs the real `tailscale` or registers anything with the system: the
stand-in plays Tailscale too, and Connect in a test listens on this
computer's own address on a port the system picks.

**No test runs, fetches or signs in to the real `cloudflared`**, and none
reaches Cloudflare or the internet. The stand-in plays Cloudflare's
program too (and Cloudflare's side of the tunnel), and refuses any call
Octet would not make (another environment, no `--config` or
`--origincert`, something on its input); the tests' common set-up points
Octet at it and points the download at a port of this computer where
nothing listens, so a test that forgot the stand-in fails instead of
reaching GitHub. The fetch itself is tested against a small stand-in for
GitHub inside the test. A debug build (never a release) reads these, for
the tests and for trials:

- `OCTET_CLOUDFLARED_BIN`: the program to run in place of Octet's own
  copy of `cloudflared`; nothing is fetched.
- `OCTET_CLOUDFLARED_DOWNLOAD_URL`, `_HOP`, `_SHA256` and `_SIZE`: where
  the fetch goes, where its one redirect must lead, and the checksum and
  size it expects.
- `OCTET_CLOUDFLARE_EDGE`: the address devices are given, and checked
  from outside, in place of `wss://<name>`.
- `OCTET_CLOUDFLARE_LOGIN_SECS`, `_CONNECT_SECS` and `_CHECK_SECS`:
  shorter waits for the sign-in (12 minutes), the tunnel connecting (a
  minute) and the check from outside (3 minutes).
- `OCTET_FAKE_CLOUDFLARED`: the stand-in's own folder, where it notes
  every call and takes its cues.

**Moving the pin of `cloudflared`, at least once a year.** Octet runs one
version of Cloudflare's program (`VERSION` in
`crates/octet-update/src/cloudflared.rs`, 2026.10.7 now), and Cloudflare
supports versions only within a year of its newest release. So, at least
yearly (or for a fix that matters):

1. Pick a release of `cloudflare/cloudflared` at least two weeks old.
2. For each of `cloudflared-windows-amd64.exe`, `cloudflared-linux-amd64`
   and `cloudflared-linux-arm64`, download it from
   `https://github.com/cloudflare/cloudflared/releases/download/<version>/<file>`,
   note its size and work out its SHA-256 yourself. Compare it with the
   checksums in the release notes ("SHA256 Checksums") and with the
   `digest` GitHub's API gives for the file; the release has no checksum
   files of its own.
3. Put the version, sizes and checksums into `VERSION` and `PINNED`, and
   check that GitHub still answers with exactly one redirect, to
   `https://release-assets.githubusercontent.com/` (`HOP`).
4. Read the release notes for changes to `tunnel login`, `create -o
   json`, `route dns`, `run --metrics` or `/ready`.
5. Try `publish` by hand once, against a real domain you can spare.

A copy that is no longer the pinned one is fetched again at the next
`publish`.

**The browser's tests** use a real browser where this computer has one
(Edge or Chrome, as Octet finds them), on pages served by the test itself
on this computer; no test page comes from the internet. Where no browser
is found, each of those tests says so in one line and passes without
running. `OCTET_BROWSER_REQUIRED=1` makes them fail instead; GitHub's runs
set it. They work in folders of their own that have the same name on every
run, `target/tmp/octet-browser/<name>` and
`target/tmp/octet-browser-cli/<name>`: Edge on Windows keeps a value in
the computer's registry for every profile folder it has opened, named by
the folder's path, and folders named afresh would add to it on every run.
(Octet also switches off the two Edge features that write those values.)
A test that finds a browser left running there by an earlier run ends it,
but only the processes that folder's own log names and whose command line
names that folder. No test writes to the registry. The real download of
Google's browser is tried only by hand: `OCTET_BROWSER_TEST_ZIP` names a
downloaded archive for one test, which otherwise passes without running.

A debug build (never a release) also reads these, for the tests and for
trials:

- `OCTET_BROWSER_BIN`: the browser to use (a file that is not there means
  none).
- `OCTET_BROWSER_ARGS`: more switches for the browser, such as one that
  points names ending in `.test` at this computer.
- `OCTET_BROWSER_IGNORE_INSTALLED=1`: look only at the browser Octet
  downloaded.
- `OCTET_BROWSER_DOWNLOAD_URL`, `_SHA256`, `_SIZE` and `_VERSION`:
  download from an address of one's own instead of Google's (the status
  then says so).
- `OCTET_BROWSER_IDLE_SECS`, `OCTET_BROWSER_UNUSED_SECS`,
  `OCTET_BROWSER_ORPHAN_SECS`, `OCTET_BROWSER_HAND_BACK_SECS`: shorter
  times for the browser's helper (ten minutes with no tab, two hours for an
  unused tab, ten minutes with no engine, two minutes to hand back).
- `OCTET_BROWSER_START_SECS`: how long the engine waits for the helper to
  start (20 seconds).
- `OCTET_BROWSER_NO_START=1`: the engine does not start the helper, so a
  test can stand in for it.

The stand-in AI (`tests/fake-agent`) uses the browser tools when a message
holds `[browser:<tool> <json>]`, such as `[browser:open {"port": 3777}]`
(the tool with or without `browser_`, the input may be left out), several
in one message if need be. Likewise, `[computer:<tool> <json>]` exercises
the Computer Use tools against the built-in fake driver (enabled in tests
via `OCTET_COMPUTER_DRIVER=fake` in `.cargo/config.toml`).

## Repository layout

```text
crates/octet-core      shared types: events, thread model, local protocol, paths
crates/octet-backend   one adapter per way of reaching an AI, behind a common interface:
                       Claude Code, Codex, one shared adapter for six more programs
                       (acp/: Antigravity among them, its old way kept beside it),
                       and Octet's own loop for API keys (api/)
crates/octet-runner    per-thread process that owns a backend and the event log
crates/octet-engine    background coordinator and its client library
crates/octet-accounts  account profiles, sign-in, and the key store
crates/octet-routing   model choice: profiles, failover, agents, skills, tool servers
crates/octet-update    release check, signature verification, side-by-side install
crates/octet-workspace git plumbing: per-thread copies, checkpoints, diffs, git actions
crates/octet-sandbox   holding the AI's commands to the project (Windows trust levels, Linux Landlock)
crates/octet-speech    dictation: the list of speech models, fetching them, the speech helper, the cloud services
crates/octet-connect   Octet Connect: the meeting point, the link on each machine, pairing and its QR code, the way to reach another machine, the copy of conversations, the shared settings, the key for sharing secrets, and the phone app Connect keeps
crates/octet-window    a window's side of Octet Connect, shared by the Windows app and the phone app: its connection, each other machine, files and pictures of a thread elsewhere, pairing, fetching the phone app (built for Android too, so it knows no engine, accounts or key store)
crates/octet-browser   the threads' browser: finding or downloading it, starting it on a private connection, its tabs, pictures and pages as text
crates/octet-computer  opt-in desktop Computer Use: hybrid accessibility + window-scoped screenshots, permanent/Sentinel blocklists, hardware kill switch, virtual desktops, and Windows Sandbox / Docker Desktop backends
crates/octet-cli       the `octet` command and the terminal screen
apps/desktop           the Windows app: src-tauri (the program) and src (its screens, which the phone app uses too)
apps/mobile            the Android app: src-tauri (the phone's program; gen/android is the Android project, with the small Kotlin part for the key store, installing updates and leaving the app) and scripts (build, sign, smoke test)
builtin/               the built-in agents (6), skills (10), /init and the working rules
tests/fake-agent       stand-in for the vendor programs and API services, used by the tests
install.sh install.ps1 the two install scripts
docs/                  full user guide (GUIDE.md)
```

## Releases

Pushing a tag such as `v1.0.0` makes GitHub Actions build Octet for Windows
and Linux (and the Windows app), sign each file and publish a GitHub Release.
Octet verifies that signature against a key compiled into it before
installing any update.

**Nothing but the file.** Before a file is signed, the release lists the
shared libraries it needs from the computer it will run on (read from the
file itself, by `.github/check-libraries.sh`) and stops, naming them, if
any is not one every such computer has: on Linux glibc's own libraries,
libgcc and libstdc++; on Windows parts of Windows itself, never the
Visual C++ runtime, OpenMP or a maths library (BLAS). The automated
checks do the same with the `octet` their tests build, on every push.
The check is there so that a published file never needs anything from
the machine that happened to build it: the speech engine links a maths
library when it finds one there. That is what happened to the first build
of 1.2.0, which was never published: its Linux file needed
`libblas.so.3`, the release stopped before publishing anything, and the
1.2.0 that was published is a later build without that fault. The engine
is now told to use no such library, in `.cargo/config.toml`, for every
build. The publishing step then also runs the Linux file on a second
machine (another Ubuntu) before it signs the phone app with it.

**The phone app.** The same tag also builds `Octet.apk` for phones (the
job `android`), when the app's own signing key is in the repository's
secrets. That takes four secrets:

| Secret | What it is |
|---|---|
| `ANDROID_KEYSTORE_BASE64` | the keystore file that holds the app's key, as text (base64) |
| `ANDROID_KEYSTORE_PASSWORD` | the keystore's password |
| `ANDROID_KEY_ALIAS` | the key's name in the keystore (`octet` with the steps below) |
| `ANDROID_KEY_PASSWORD` | the key's password (with the steps below, the same as the keystore's) |

Without all four, the job says "No phone app in this release" and does
nothing more, and the release goes on with the Windows and Linux files as
always. With them it checks that the tag is the version in `Cargo.toml`,
runs the screens' tests, builds the file for phones, and signs it with the
app's key (the keystore exists only for that one step, outside the
checkout, and is removed afterwards). Then the release signs it once more
with Octet's own release key: `Octet.apk` and `Octet.apk.sig` are both
published, and that second signature is what Connect and the phone check
before an update is kept or installed. When the `android` job fails, the
release is published without the phone app, with a warning.

The automated checks (on every push to `main` and every pull request)
also build a debug file (`Octet-debug.apk`, the job `android`) and start
it in GitHub's emulator, Android 15 (`android-smoke`, which passes when
the pairing screen shows). A failure of `android-smoke` does not fail the
checks (`continue-on-error`).

**What has run on GitHub:** the checks' `android` and `android-smoke`
have run on every push since 2026-11-24 and pass there. The app's signing
key was made and its four secrets stored on GitHub on 2026-11-25; the
release's `android` job then ran once, in the first build of 1.2.0 (which
was never published, see above), and built and signed `Octet.apk`. 1.2.0
is the first release with the phone app.

**An app built on your PC is signed with another key.** Android updates an
installed app only with a file signed by the same key. A phone app built
here for trying (`npm run build:debug`) is signed with a debug key, so
Android will not update it with the release's file: remove that app from
the phone once, install the released one, and pair the phone again. From
then on, updates install over each other.

**Making the app's signing key (once).** Android accepts an update only
when it is signed with the same key as the app that is installed. If the
key is lost, phones cannot be updated any more: every phone would have to
remove the app and be paired again. So the key is made once and kept safe
for good. For this repository that was done on 2026-11-25, with the steps
below; they are kept here for making a key again for another repository
(a copy of Octet of your own, for example). The one that matters for good
is step 3: **the backup of the key must be kept somewhere that is not the
PC it was made on.**

1. **Make the key**, on your PC, in PowerShell, with the `keytool` that
   comes with every JDK (in its `bin` folder):

   ```powershell
   keytool -genkeypair `
     -keystore "$HOME\Documents\octet-android.keystore" `
     -storetype PKCS12 -alias octet -keyalg RSA -keysize 4096 -validity 10000 `
     -dname "CN=Octet"
   ```

   It asks for a password for the keystore: choose a long one and write it
   down. (With this kind of keystore the key's password is the same; it is
   not asked for a second time.) `-validity 10000` is about 27 years, so
   the key outlasts any update. `CN=Octet` is only a name inside the key's
   certificate.
2. **Put it into the repository's secrets.** On GitHub: the repository →
   *Settings* → *Secrets and variables* → *Actions* → *New repository
   secret*, four times, with the names in the table above. For
   `ANDROID_KEYSTORE_BASE64`, this copies the keystore as text to the
   clipboard:

   ```powershell
   [Convert]::ToBase64String([IO.File]::ReadAllBytes("$HOME\Documents\octet-android.keystore")) | Set-Clipboard
   ```

   `ANDROID_KEYSTORE_PASSWORD` and `ANDROID_KEY_PASSWORD` are both the
   password from step 1; `ANDROID_KEY_ALIAS` is `octet`.
3. **Back it up — this step must not be skipped.** Keep both the file
   `octet-android.keystore` and its password somewhere safe that is not
   this PC (a password manager that can hold a file, or an encrypted USB
   stick kept elsewhere). GitHub's secrets cannot be read back, so they
   are not a backup.
4. **Afterwards**, every tag builds and signs `Octet.apk`. The computer
   your Connect runs on fetches it by itself (within six hours, or at once
   with `octet connect app --check`), and the phones are offered it.
