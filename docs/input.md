# Input

How keys, text, pastes, and the mouse reach a program in a pane, and how
selection, copy mode, scrolling, and links work in the desktop app. For
the keys themselves, start at [In the desktop app](#in-the-desktop-app).

Clients never encode terminal input themselves. They send semantic events
with `terminal.input`, and the daemon encodes each one on the pane's
mirror worker against the pane's current state. That state
includes the cursor-key and keypad modes,
modifyOtherKeys, focus reporting, mouse tracking, and bracketed paste, so the bytes match
what the application asked for at that moment.

Kitty keyboard flags are never used. Every pane is behind tmux, and tmux
3.8 keeps no Kitty flags, so a program reads keys as tmux sends them even
after it pushed flags. Nothing answers the flags query (`CSI ? u`).
Claude Code, for example, pushes flags, finds no answer, and expects
Ctrl-C as `0x03`. See
[terminal-compatibility.md](terminal-compatibility.md#input-what-the-program-receives).

| Event | Fields | Encoded as |
| --- | --- | --- |
| `key` | `key` (W3C `KeyboardEvent.code`: `KeyA`, `Digit1`, `ArrowUp`, `Enter`, `F5`, …), `text`, `mods` (1 shift, 2 ctrl, 4 alt, 8 super), `held` | Ghostty's key encoder with the terminal's modes. For example `ArrowUp` is `ESC [ A`, or `ESC O A` in application cursor mode |
| `text` | `text` | The committed text, as typed (keyboard or IME commit; never IME preedit) |
| `paste` | `data`, `more`, `id` | Bracketed exactly once when the application enabled bracketed paste (mode 2004). Control sequences inside the pasted text are neutralized, so the text cannot close the bracket early |
| `focus` | `gained` | `ESC [ I` or `ESC [ O`, only if the application enabled focus reports (mode 1004); otherwise nothing |
| `mouse` | `action` (press, release, motion), `button` (none, left, middle, right, wheel_up, wheel_down), `col`, `row`, `mods`, `buttons_held` | Ghostty's mouse encoder with the application's tracking mode (X10 9, normal 1000, button-event 1002, any-event 1003) and format (X10, UTF-8 1005, SGR 1006, urxvt 1015, SGR-pixels 1016). Nothing is sent when the application does not track that kind of event |

Mouse positions are cells of the pane's canonical grid, 0-based and
clamped to it. The daemon gives the encoder the centre of that cell in
canonical pixels (10×20 per cell), so SGR-pixels reports do not depend on
the font or window of whichever client sent the event. A wheel step is one
press of `wheel_up` or `wheel_down`.

## In the desktop app

Every key press in the window goes through one policy:

1. **Copy and paste:** Cmd-C and Cmd-V on macOS, Ctrl-Shift-C and
   Ctrl-Shift-V on Linux. Copy takes the selection; the clipboard text is
   sent as a `paste`.
2. **App shortcuts:** other Cmd shortcuts on macOS stay with the
   application (Cmd-Q quits). See
   [desktop.md](desktop.md#menus-and-shortcuts) for Dreamer's own.
3. **Key events:** special keys (arrows, Enter, Tab, Escape, F-keys, Home,
   End, Page Up and Down, Insert, Delete) and anything with Ctrl or Alt.
4. **Text:** everything else goes to the platform's text input. Plain
   typing and IME composition both arrive there:
   - composition (preedit) is drawn, underlined, at the terminal cursor
     and never sent;
   - committed text is sent as `text`;
   - the IME candidate window opens at the terminal cursor.

Input leaves the window through the pane's feed. A separate task, with its
own daemon connection, sends each event with the pane generation the feed
last saw, so input never waits for the follow loop. If the daemon is
unreachable, the input is dropped and counted, never queued for replay.

`dreamer --smoke-input --expect TEXT --attach %PANE` checks this end to
end, and the macOS gate runs it as the `input` step:
- it types `echo hi` through GPUI's own keystroke dispatch;
- it plays an IME composition ("日" composed, then "日本" committed) and
  presses Enter;
- it requires the pane to print exactly `hi日本`. Sending the preedit as
  well would print `hi日日本`.

The composition is fed to the app's input handler directly. Composing with
a real input method on each platform is checked by hand.

Mouse events over the grid become cells using the painted cell size:
- a press inside the grid, and its release wherever it happens;
- motion only when the pointer enters a new cell. While a button is held,
  motion keeps reporting outside the grid, clamped to its edge;
- wheel steps, one per line. Trackpad pixel deltas are added up and sent
  as whole rows (at most 32 steps per event); the remainder carries over.

Left-button presses go to the application only when it tracks the mouse
and Shift is not held. Otherwise they make a selection (below).

## Selection and copy

Selection is local view state on the window's replica, made with
Ghostty's selection gestures. It never changes the terminal, and selecting
needs no daemon round trip.

| Gesture | Selects |
| --- | --- |
| Drag | The cells between press and pointer. Which half of a cell the pointer is on decides whether that cell is included |
| Double-click | A word |
| Triple-click | A line |
| Drag held above or below the grid | Scrolls history one row every 50 ms and keeps extending the selection |
| Shift with any of these | Selects even when the application tracks the mouse |

- **Copy:** Cmd-C on macOS, Ctrl-Shift-C on Linux (Ctrl-C still goes to
  the program). The text comes from the replica on the window's own feed
  thread. Wrapped lines are joined and trailing blanks are trimmed. It goes
  to the system clipboard and, as in tmux, becomes tmux's newest paste
  buffer.
- **Paste:** Cmd-V on macOS, Ctrl-Shift-V on Linux: the system clipboard,
  as a bracketed paste when the program asked for one.
- **Marking text, as in tmux:** a finished mouse selection becomes tmux's
  newest paste buffer, so tmux's own paste (and any other tmux client)
  has it. On Linux it is also the primary selection. With
  `clipboard.copy_on_select: true` it goes to the system clipboard too.
- **Middle click:** pastes tmux's newest buffer, as tmux does
  (`clipboard.middle_click: off` turns it off). Like the left button, it
  goes to the program instead when the program tracks the mouse, unless
  Shift is held.
- **Painting:** the highlight is drawn over cell backgrounds and under the
  text. Frames carry the selected columns per row, apart from the shared
  rows.
- **Lifetime:** Ghostty tracks the selection's ends. It survives new output
  while its rows exist and goes when they are evicted or the screen is
  reset. A single click without a drag clears it.

The input smoke ends with a selection. It clears the screen, prints
`SELECT-ME`, drags across it through GPUI's event dispatch, and requires
both the highlighted columns and the replica's selected text to match
exactly. It does not use the system clipboard.

## tmux's prefix and copy mode

Dreamer sends keys to panes as bytes, so tmux's key tables never see
them. In a workspace window, Dreamer watches for the tmux server's own
prefix and handles the key after it. It follows the server's other key
tables too: a key bound without a prefix, a repeating key, and a mode
entered by a key
([below](#keys-without-a-prefix-repeating-keys-and-modes)). In a window
that shows a host, the server is the host's: its prefix, its bindings,
and its buffers ([below](#in-a-hosts-window)).

| After the prefix | Does |
| --- | --- |
| `[` | Enters Dreamer's copy mode on the focused pane |
| `]` | Pastes tmux's newest paste buffer, as a paste (bracketed when the program asked for that) |
| `=` | Opens a list of tmux's buffers, newest first. Up and Down (or `j`, `k`) choose, Enter pastes, Escape or `q` closes |
| Any other key | Goes to tmux, which runs its binding for it: tmux's defaults (prefix `c` makes a window) and your own |

Some bindings need more than a key press. What happens with those:

| The binding | For example | In Dreamer |
| --- | --- | --- |
| Asks for a line of text (`command-prompt`) | prefix `:` (a tmux command), `,` (rename the window), `$` (rename the session), `.` (move the window), `'` (go to a window), `f` (find a window), `T` (the pane's title) | The question shows [across the bottom of the window](#where-tmuxs-question-is-asked), starting from the text tmux would start from. Type, then Enter; Escape cancels. tmux runs the binding with your answer |
| Asks for one key (`command-prompt -k`) | prefix `/` (what a key does) | The question shows; the next key answers it |
| Asks to confirm (`confirm-before`) | prefix `x` (kill the pane), `&` (kill the window) | The question shows; `y` does it, any other key does not |
| Opens a mode tmux draws | prefix `w` and `s` (choose a window or session), `q`, `t`, `C`, `D` | Nothing to see: the mode is closed again and a notice names it. Prefix PageUp opens Dreamer's copy mode instead |
| Opens a menu or a popup (`display-menu`, `display-popup`) | prefix `<`, `>` | The key is not passed on, and a notice says so |
| Makes a floating pane (tmux 3.8) | prefix `*`, Tab, Shift-Tab, `@` | The key is not passed on, and a notice says so. A window with a floating pane is one Dreamer [does not lay out](desktop.md#what-the-workspace-does-not-draw), so it would hide the window's panes |

Every other key of tmux's default table works as it does in tmux: the
windows (`c`, `n`, `p`, `l`, `0` to `9`), the panes (`"`, `%`, `o`, `;`,
`z`, `!`, `{`, `}`, the arrows), the layouts (Space, `E`, Alt-1 to Alt-7),
and resizing (Ctrl and Alt with the arrows). What tmux says about a
binding, such as the answer of prefix `i` or of a command typed at
prefix `:`, shows for four seconds in the window's line where the
question was ([below](#where-tmuxs-question-is-asked)); so does the
reason a typed command was refused.

- **Which prefix:** `prefix` and `prefix2`, read from tmux with
  `tmux.key_options` (with `mode-keys` and `mode-style`). They are read
  when the window opens, whenever it becomes active, after each key that
  went to tmux, and once a second for ten seconds after a key is typed;
  Dreamer never changes them. A small `prefix` label shows while the
  next key is awaited, and after half a second it lists what that key
  can do ([below](#the-hint-after-the-prefix)).
- **How other keys reach tmux:** `tmux.prefix_key` types the prefix and
  the key with `send-keys -K` on a short-lived control client of the
  daemon's, attached to the pane with `ignore-size,no-output`. The
  binding runs on that pane's session, as it would for a person at a
  terminal attached there. tmux sees that client attach and detach, so
  `client-attached` and `client-detached` hooks run. A binding that acts
  on its client (detach) affects only that client.
- **How a question is asked:** the daemon reads the key's binding first
  (`list-keys -T prefix KEY`). For one that asks, it types nothing and
  returns the question: its kind, its text, and the text it starts with,
  with tmux's formats filled in for the pane. The desktop asks it. With
  the answer, the daemon types the key, tmux opens its own prompt on the
  short-lived client, and a second such client types the answer into
  that prompt. So tmux itself puts the answer into the binding and runs
  it, with whatever characters the answer has. Your own
  `command-prompt` and `confirm-before` bindings work the same way. A
  prompt with several questions (`-p "a,b"`) is not asked: a notice
  says so.
- **Typing ahead:** `tmux.key_options` also lists the keys that ask
  (`asking`), so the pane takes the keys that follow such a key at once,
  before the question has come back from the daemon, and answers it with
  them in order. Prefix `,` and a name typed without a pause renames
  the window; none of it reaches the program.
- **Windows by number:** the prefix and a digit shows the tab that has
  that number in the strip ([below](#windows-by-number)).
- **In an app pane,** the prefix works as in a terminal pane: a
  binding that asks is asked by the window, and what tmux says shows
  in the pane ([below](#in-an-app-pane)).
- **In a web pane,** the prefix works while the page has the keys
  ([below](#in-a-web-pane)).
- **A binding that never finishes** (one that waits for something only a
  tmux client shows, which the list above does not catch) ends after
  three seconds with a notice, and nothing else waits on it.
- **Modes tmux would draw:** if a binding leaves the pane in a mode
  (`choose-tree`, a `view-mode` listing), the mode is cancelled again and
  a notice names it, because tmux draws modes only for ordinary clients.
  A binding that opens tmux's copy mode (prefix PageUp) opens Dreamer's
  instead.

- **A key scheme** ([`dream keys`](key-schemes.md)) changes the
  server's bindings, and the same rules hold for it: its keys after the
  prefix, its keys bound without one, its repeating keys and its modes
  are followed as the next section says.

### Windows by number

The number beside a tab in the [bottom strip](desktop.md#workspace)
is the digit that selects it after the prefix.

| The strip shows | Prefix and a digit | Prefix `n`, `p` |
| --- | --- | --- |
| One session's windows, each with its tmux number | tmux runs its binding, `select-window -t :=N`, as for any key | tmux's next and previous window |
| The windows of several sessions, numbered along the strip | The tab with that number is shown, in whichever session its window is | The next and previous tab of the strip, around at the ends, as Next Tab and Previous Tab go |

tmux counts the windows of one session, and the strip lists every
window of the machine. With several sessions the two disagree: the
strip's tab 2 may be window 0 of another session, and tmux itself has
no window 2 to select. So there the desktop answers the key from the
strip, and tmux is asked only to select the window in its own session,
as for a click on the tab.

- **Whose keys:** only a key whose whole binding is tmux's own
  `select-window -t :=N` (or `-t :N`), `next-window`, or
  `previous-window`. `tmux.key_options` lists them (`windows`). A key
  you bound to anything else, or to one of these and more, runs your
  binding on tmux as before, and so do prefix `l` (the last window of
  the session), prefix `'` (a window by its tmux number, asked), and
  prefix Alt-n and Alt-p.
- **No such tab:** the window says `there is no window N` for four
  seconds, where it shows what tmux says
  ([below](#where-tmuxs-question-is-asked)), in every kind of pane, and
  nothing moves. With one session tmux says it
  (`can't find window: N`), in the same place.
- **Counting from 1:** the strip counts on from the first tab's tmux
  number, so with tmux's `base-index 1` the tabs are 1, 2, 3 and digit
  0 has no tab.
- **A host's window** follows the host's bindings and the host's
  sessions. A host whose daemon is older than API 1.100 does not list
  these keys, and a digit is then tmux's there.

### Keys without a prefix, repeating keys, and modes

A tmux client looks every key up in a key table. Dreamer's windows
follow the server's tables the same way:

| The binding | In tmux | In a Dreamer window |
| --- | --- | --- |
| A key bound without a prefix | `bind-key -n KEY`, the `root` table | The key runs its binding and the program is not sent it, in terminal panes and app panes |
| A repeating key | `bind-key -r KEY` | After it, the keys of the same table that repeat run without the prefix, for tmux's `repeat-time` (500 ms unless you set it; `initial-repeat-time` for the first, when that is set). Another key, or the time passing, ends it |
| A mode entered by a key | A binding that runs `switch-client -T TABLE` | The next key is looked up in that table, and so on for as long as bindings switch back to it. A binding that does not, or a key the table does not bind, ends the mode; tmux drops such a key, and so does Dreamer |

While a mode holds, its name (the key table's) shows where the `prefix`
label does, in the pane that has the keys. While a repeating key holds
the prefix table, the label reads `prefix`, and a mode's label is its
name alone: the list of what the next key can do
([below](#the-hint-after-the-prefix)) is the prefix's, since Dreamer
does not read a mode's bindings.

tmux's own defaults bind only the mouse without a prefix. So with a
tmux configuration that binds no key that way, no key is taken from the
programs and nothing is different. A key you bind in the `root` table is
taken from the program in every pane, exactly as in tmux. Dreamer's own
shortcuts come first, and while the find bar is open the keys are the
bar's.

- **Which keys are taken:** `tmux.key_options` lists the keys bound
  without a prefix (`root`): the keys of tmux's `root` table, or of the
  table a session's `key-table` option names in its place. The window
  checks each key press against that list and asks nobody, so typing is
  as fast as before. The list is read when the prefix is: a binding made
  by a command typed in a pane (`dream keys use`, `tmux bind-key`, a
  saved `tmux.conf`) is known within about a second. One made from
  elsewhere while the window is idle is read after the next key press,
  so the first press of a newly bound key can still reach the program.
- **How a key reaches tmux:** tmux keeps a client's key table on the
  client, and the daemon's client lives for one key. So the window keeps
  the table and gives it back with each key: `tmux.prefix_key` with
  `table` (`root`, or the table the last answer named) puts its
  short-lived client in that table with `switch-client -T` and types the
  key with `send-keys -K`. tmux itself looks the key up, runs the
  binding, and leaves the table for a key it does not bind. The answer
  names the table the binding left the person in (`table`), and for a
  repeating binding for how long (`repeat_ms`).
- **Order:** a key that is not bound goes to the program at once. While
  a key is at tmux, the keys typed after it wait for its answer (some
  milliseconds), because what it does decides where they are looked up;
  they are then handled in the order typed. A key the list named that
  tmux no longer binds comes back as the program's and reaches it
  before the keys typed after it. If no answer comes in six seconds the
  keys go on without it.
- **Which pane:** a binding that moves the focus (`select-pane`) leaves
  tmux's active pane elsewhere before the window has followed. A key
  typed in that moment is typed on the pane tmux made active.
- **Questions:** a binding of the root table or of a mode that asks
  (`command-prompt`, `confirm-before`) is asked by the window as one
  after the prefix is, from a terminal pane and from an app pane. A binding that opens tmux's copy mode opens Dreamer's.
- **The prefix comes first:** in a mode, the prefix starts the prefix
  layer and ends the mode, as in tmux.
- **One keyboard:** the mode belongs to the tmux server, for this
  desktop: it carries to another pane when the focus moves, and to
  another window on the same server. It ends when the focus moves into
  a web pane.
- **A session with its own default table:** a session whose `key-table`
  option names another table (a lock, for one) has that table's keys as
  the ones bound without a prefix, and a key of the `root` table is the
  program's there. The window may still send such a key to the daemon,
  which finds it unbound and hands it back.
- **Turning it off:** `tmux.key_tables: false` in `dreamer.yaml`
  ([settings](settings.md#tmux-server)) keeps to the prefix and one key
  after it: keys bound without a prefix go to the program, a repeating
  key acts once for each prefix, and a mode is not followed.

What is not followed:

- **The mouse bindings of the root table.** Dreamer handles the mouse
  itself: selection, clicks, the wheel, and reporting to programs.
- **A binding of the `Any` key in the root table.** It would take every
  key from every program.
- **In a web pane** the page has the keys. The prefix and one key
  after it work there ([above](#tmuxs-prefix-and-copy-mode)), and that is all: a key
  bound without a prefix is the page's, a repeating key acts once, and
  a mode is not entered from a page. A mode ends when a web pane takes
  the focus.
- **tmux's status line** is not drawn, so a configuration that shows the
  keys of a mode there shows them only in a plain tmux client. The
  mode's name in the pane is what a Dreamer window shows.

### In a web pane

A page that has the keys gets every key except Dreamer's shortcuts and
tmux's prefix. The prefix is Dreamer's there as it is in a terminal
pane, so the keys you move around with keep working inside a page:

- **The prefix and a key.** The page lets go of the keys, a `prefix`
  label shows in a strip over the top of the pane (after half a second
  it lists what the next key can do, as in a terminal pane), and the
  next key runs
  tmux's binding for it on the page's pane: prefix `z` zooms the pane,
  prefix and an arrow moves to the pane on that side, prefix `c` makes a
  window, and so on. The page has the keys again once that key is done,
  unless focus moved to another pane. Neither key reaches the page.
- **A binding that asks** (prefix `x`, `&`, `,`, `:`) is asked
  [by the window](#where-tmuxs-question-is-asked) and answered as from
  a terminal pane; the page has the keys again once it is answered or
  cancelled. What tmux says about a binding shows in the same place
  for four seconds.
- **The prefix twice** gives the page one prefix key, as tmux's
  `send-prefix` (`C-b C-b`) gives a program one. A page that uses the
  same key (Ctrl-B is bold in many editors) gets it that way.
- **Prefix `]`** types tmux's newest buffer into the page's focused
  field, at the caret, as an input method commits text. It does not use
  the system clipboard. A page with no field focused takes nothing.
- **Prefix `[` and prefix `=`** do nothing in a web pane, and a line
  says so: a page has no history for copy mode to move through, and the
  buffer list is drawn only in a terminal pane. Select in a page with
  the mouse and copy with Cmd+C (Ctrl+Shift+C on Linux). A binding that
  opens tmux's copy mode (prefix PageUp) says the same.
- **A page of an app** ([App pages](web-panes.md#app-pages)) has the
  same layer; the binding runs on the app's pane.
- **`web.tmux_prefix: false`** ([settings.md](settings.md#tmuxs-prefix-in-web-panes))
  leaves the prefix to pages: a web pane then takes no key for tmux.

Where it works:

- **macOS:** a prefix pressed with Control, such as tmux's default
  `C-b`. The window is offered such a key before the page; a prefix
  that is a key alone (a backtick, say) goes to the page as typing does,
  and is not taken from it.
- **Linux, Wayland:** any prefix. The pane passes keys on to the page,
  and keeps the prefix and the key after it.
- **Linux, X11:** not while the page has the keys. The page's own
  window takes them from the X server, as it does Dreamer's shortcuts
  (#907). The prefix works again once another pane has the focus.

### Where tmux's question is asked

tmux asks a binding's question in its status line: one line that
belongs to the window, not to a pane. A Dreamer window does the same.
The question of prefix `:`, `,`, `$`, `.`, `'`, `f`, `T`, `/`, and of
the confirmations of `x` and `&`, shows across the
[strip at the bottom](desktop.md#workspace) in place of the tabs, as
tmux's prompt takes the place of its status line, and the tabs are back
when it is answered or cancelled.

- **The same place from every pane.** A terminal pane, a harness, an
  app pane, and a web pane all ask there. Nothing is drawn in the pane.
- **At the top with `status-position top`.** The place follows the tmux
  server's global `status-position`: with `top`, the question shows
  across the strip at the top of the window. The window's own strips do
  not move.
- **The keys are the question's** until it is answered (Enter, the one
  key a `command-prompt -k` waits for, or `y`) or cancelled (Escape,
  Ctrl-c, Ctrl-g, or any other key than `y` for a confirmation). The
  program, the app, or the page gets none of them.
- **The pane that had the keys answers it,** and the binding runs on
  that pane. When the keys leave that pane before the question is
  answered (a click in another pane, another tab, `select-pane` from
  another client) the question is over, unanswered, as after Escape.
- **What tmux says is there too.** The answer of a command typed at
  prefix `:`, an error of tmux's for a key, and why a key did nothing
  (a menu Dreamer does not draw, a mode that was closed again, a key
  that could not be sent) show in the same line for four seconds, in
  muted text, as tmux shows its messages in its status line. A
  question comes first.
- **A host that does not say** (its daemon is older than API 1.101) is
  asked at the bottom.

### In an app pane

An app pane the desktop draws
([desktop.md](desktop.md#app-panes)) takes the prefix as a terminal
pane does, whatever has the app's own focus: a table, a form's field,
a composer.

- **The prefix and a key** runs tmux's binding for it on the app's
  pane. The app gets neither key, and a focused input is not typed
  into.
- **A binding that asks** (prefix `,`, `:`, `x`, `&`) is asked
  [by the window](#where-tmuxs-question-is-asked) and answered as from
  a terminal pane. Keys
  typed before the question is back from the daemon answer it in
  order, so prefix `,` and a name typed without a pause renames the
  window. The app gets none of them.
- **What tmux says** about a key shows in the window's same place for
  four seconds: the answer of a command typed at prefix `:`, why a
  menu or a chooser is not drawn, and why a key could not be sent.
- **The prefix twice** gives the app one prefix key. tmux's own binding
  for it (`send-prefix`) types the key into the pane, and the app's
  host reads it there as it reads a key typed in a plain tmux client.
  An app that uses the same key (Ctrl-b as a command's key) gets it
  that way. If you bound the prefix after the prefix to something
  else, that runs instead, as in a terminal pane.
- **Prefix `]`** pastes tmux's newest buffer into the focused input.
- **Prefix `[` and prefix `=`** do nothing in an app pane, and a notice
  says so: an app pane has no history for copy mode to move through,
  and the buffer list is drawn only in a terminal pane. Select an
  app's lines with the mouse. A binding that opens tmux's copy mode
  (prefix PageUp) says the same.
- **A page in an app pane**
  ([App pages](web-panes.md#app-pages)) has the keys while it is
  focused, and then the [web pane's layer](#in-a-web-pane) is the one
  that takes the prefix.

### Where the prefix is not taken

The prefix is Dreamer's in every kind of pane: a terminal, a harness, an
app, a web page. What is left:

| Where | What happens | Why |
| --- | --- | --- |
| A page has the keys, on macOS, and the prefix is a key pressed without Control (a backtick, say) | The page gets the key | The window is offered a key before the page only when Control or Command is held; any other key goes to the page as typing does. Click another pane first, or use a prefix with Control |
| A page has the keys, on Linux under X11 | The page gets every key | The page's own window takes the keys from the X server, as it takes Dreamer's shortcuts (#907). It works on Wayland |
| `web.tmux_prefix: false` | Pages get the prefix | Your setting ([settings.md](settings.md#tmuxs-prefix-in-web-panes)), for a page that needs the key more than you need tmux there |
| An input method is composing in a terminal pane or an app pane (marked text shows) | The key goes to the input method first; one it does not use is the prefix | A composition may use any key. Commit or cancel it, and the prefix is yours again |
| One of Dreamer's own fields has the keys: the palette, the find bar, a name being edited in the strip | The field gets the key | It is a text field, and what is typed there is its own. Escape leaves the field |
| The window shows a host that is not connected yet | No key is taken | The prefix is the host's own, read from its tmux once the host answers |

A program, a page, or an app that uses the prefix key itself is not a
reason to give the key up: the prefix twice sends it one prefix key, in
every kind of pane, as tmux's `send-prefix` does for a program in a
plain tmux client. Ctrl-b is bold in many editors and moves the caret
back in a text field; both get it from Ctrl-b Ctrl-b.

### The hint after the prefix

Press the prefix and wait: half a second later the `prefix` label at the
bottom right of the pane grows into a line of keys, for example

```
prefix  ← → ↑ ↓ move  ·  z zoom  ·  c new tab  ·  % " split  ·  x close  ·  , rename  ·  [ copy mode
```

- **What it lists:** the keys for moving to the pane on a side, zooming
  the pane, a new tab (a tmux window), splitting right and down, closing
  the pane, renaming the window, and copy mode. Every other binding
  works as before and is not listed.
- **Whose keys:** the tmux server's own. The daemon reads the prefix
  table with the options (`tmux.key_options`, its `everyday` list) and
  names the keys bound to those commands, so a key you bound shows as
  your key (`|` in place of `%`, `h l k j` in place of the arrows), and a
  command you unbound is left out. Of several keys for one command the
  first in tmux's list shows. The table is read again after each prefix
  key, so a change to your bindings shows the next time.
- **When:** only if no key follows within half a second. A key pressed
  sooner runs its binding and the label goes as it always did, so
  typing the prefix and a key at speed shows nothing new. Any key ends
  the hint; one that tmux has no binding for does nothing else.
- **Where:** in a terminal pane, in an app pane, and in the strip over a
  web pane, and in a host's window with the host's bindings. A host whose daemon is older than
  API 1.97 does not list the keys, and the label stays `prefix` there.
- **Turning it off:** `window.prefix_hint: false`
  ([settings.md](settings.md#the-hint-after-tmuxs-prefix)) keeps the
  label alone.

Nothing is drawn by tmux for this, and nothing is added to its key
tables or your configuration. `crates/tmux-backend/tests/keys.rs` reads
the list from a private tmux with its default table, then with a key
rebound and one unbound.

### In a host's window

A window that shows a host reached over SSH has the same layer, on the
host's tmux server:

- **The prefix is the host's.** `prefix` and `prefix2` are read from the
  host's tmux (`tmux.key_options`, through `hosts.call`), so a host whose
  prefix is `C-a` is driven with `C-a` in its window while this machine's
  windows keep `C-b`. Each tmux server's options are kept apart.
- **Keys run on the host.** The key after the prefix goes to the host's
  daemon (`tmux.prefix_key`), which types it on the host's tmux. A
  binding that asks is asked in the window here and answered there:
  prefix `,` renames the host's window. The question is at the top when
  the host's `status-position` is `top`.
- **Copy mode and buffers are the host's.** Prefix `[` uses the host's
  `mode-keys`; a copy made there becomes the host's newest buffer; prefix
  `]`, prefix `=`, and the middle button paste the host's buffers. A copy
  made in tmux on a host by another client does not reach this machine's
  clipboard: only the local tmux's buffers are followed.
- **Key tables are the host's.** The keys the host's tmux binds without
  a prefix, its repeating keys and its modes are followed in the host's
  window, with the host's `repeat-time`; this machine's tmux binds none
  of them. A host whose daemon is older than API 1.98 lists no such keys
  and names no table, so its window keeps to the prefix and one key.
- **Until the host answers,** its prefix is not known and the layer is
  off: keys go to the program, as before the host connected. The options
  are asked for again while you type, at most every two seconds, so the
  layer comes on by itself once the host is connected. A host whose
  daemon is too old to have `tmux.key_options` stays without the layer.

`crates/server/tests/hosts.rs` drives this through a stand-in SSH: a
host whose prefix is `C-a` has a window made and renamed and a buffer
written, a key the host binds without a prefix enters a mode there, and
the local tmux is unchanged.

`crates/tmux-backend/tests/keys.rs` types every key of tmux's default
prefix table this way, on a private tmux: none may fail or leave tmux
waiting, and each of the keys above must come back as a question or as
not drawn. The same file binds keys without a prefix, a repeating key
and a mode, and requires that each runs, that a mode holds and is left
by its exit key and by a key it does not bind, that none of them is
sent to the program, and that tmux's default tables list no key.
`crates/cli/tests/keys.rs` does the same through `dream keys use zellij`
and the daemon's API. The order of keys typed around a bound key is
held by tests in `crates/app/src/prefix.rs`, and on screen by the
clipboard smoke.

### Copy mode

Copy mode works on the pane's local history and screen, as the replica
holds them; it never asks the daemon. It uses tmux's key table for the
server's `mode-keys`:

| Action | vi | emacs |
| --- | --- | --- |
| Cell, line | `h` `j` `k` `l`, arrows | `C-b` `C-n` `C-p` `C-f`, arrows |
| Word start, end, back | `w` `e` `b` (`W` `E` `B` by blanks only) | `M-f` (past the word), `M-b` |
| Line start, first non-blank, end | `0` `^` `$`, Home, End | `C-a` `M-m` `C-e`, Home, End |
| History top, bottom | `g` `G` | `M-<` `M->` |
| Screen top, middle, bottom | `H` `M` `L` | |
| Half page, page | `C-u` `C-d`, `C-b` `C-f`, PageUp, PageDown | `M-v` `C-v`, PageUp, PageDown |
| Scroll a line | `C-y` `C-e`, `C-Up` `C-Down` | `C-Up` `C-Down` |
| Search down, up | `/`, `?` | `C-s`, `C-r` |
| Repeat search, reversed | `n`, `N` | `n`, `N` |
| Begin selection | `v` or Space | `C-Space` |
| Rectangle on or off | `C-v` | `R` |
| Swap selection ends | `o` | |
| Copy and leave | `y` or Enter | `M-w` or `C-w` |
| Clear selection | Escape | `C-g` |
| Leave | `q`, Escape with no selection, `C-c` | `q`, Escape, `C-c` |

- **Copying:** the text becomes tmux's newest paste buffer, and goes to
  the system clipboard when `clipboard.tmux` brings tmux's copies there
  (and `clipboard.write` is not `deny`). Trailing blanks are trimmed from
  each row. Copying with no selection just leaves.
- **Drawing:** Dreamer draws copy mode over the pane: the selection in
  `mode-style`'s background (translucent over the text; the theme's
  accent if the style has no background), the cursor as a box, and
  tmux's position indicator `[rows back/history rows]` at the top right.
  The search prompt, `(search down)` or `(search up)`, and messages such
  as `Search failed` show at the bottom.
- **Search:** plain text, typed at the prompt and run on Enter; an empty
  prompt repeats the last search. Case is ignored unless the text has a
  capital letter. It wraps past either end of history.

What differs from tmux's own copy mode:
- The pane keeps updating underneath. Copy mode's text is read again
  when history grows, and positions keep their rows from the top of
  history; once history is full and its oldest rows are dropped, the
  cursor and selection can drift by those rows.
- Search is plain text, not a regular expression, and is not
  incremental. Matches other than the one jumped to are not highlighted.
- Words follow vi's classes (letters, digits, and `_`; other symbols;
  blanks), not tmux's `word-separators` option.
- Soft-wrapped lines are rows of their own: a selection across a wrap
  copies a newline there.
- `mode-style`'s foreground and attributes are not applied, and copy-mode
  bindings changed with `bind-key -T copy-mode` or `copy-mode-vi` are not
  followed: only tmux's default tables are.
- After the prefix, one key is handled. tmux's repeat time (bindings made
  with `bind-key -r`) does not keep the prefix table active for more.
- A single-pane window (`dreamer --attach`) does not have the prefix
  layer.

## Scrolling

Scrolling is local view state on the window's replica. It is never sent to
the daemon and never changes the terminal. Each frame
carries the viewport position, whether the application tracks the mouse,
and whether the alternate screen is active, so the window decides locally.
A pane shown from screen frames
([desktop-internals.md](desktop-internals.md#screen-frames)) takes these
from the modes the daemon's frame carries. It has no local history: a
wheel step that scrolls back, like a selection, first brings the pane
back to records from a checkpoint, and then scrolls the restored view by
the same amount. The frame stays on screen until then.

| Input | Application tracks the mouse | Alternate screen, no tracking | Otherwise |
| --- | --- | --- | --- |
| Wheel or trackpad | Sent as wheel buttons | One Up or Down arrow key per step | Scrolls history, one row per step |

Shift-PageUp and Shift-PageDown scroll history by a page, and Shift-Home
and Shift-End go to its top or bottom. On the alternate screen, which has
no history, they are sent to the program as keys instead.

- **New output while scrolled back:** the view keeps showing the same rows.
  A note at the top right says how many lines below the view there are.
- **Typing returns to the bottom:** sending a key, text, or a paste
  scrolls a scrolled-back view down first.
- **History depth:** what the pane's mirror keeps, which is tmux's
  `history-limit` ([mirrors.md](mirrors.md)). A restored checkpoint
  starts at the bottom again.

The input smoke checks the wheel path too. After the mouse probe it prints
200 lines, scrolls up five lines with the wheel through GPUI's event
dispatch, and requires a frame five rows back from the bottom.

The input smoke continues after `hi日本`: it runs a probe that turns on SGR
mouse reporting, clicks and releases at cell (3, 1), sends one wheel step
down, and requires the pane to read exactly `ESC[<0;4;2M ESC[<0;4;2m
ESC[<65;4;2M`. The events go through GPUI's own event dispatch to the
window's mouse listeners.

## Hyperlinks

OSC 8 links are hit-tested on the replica. A link is never opened because
of terminal output alone.

- **Hover:** with the open modifier held (Cmd on macOS, Ctrl on Linux),
  the link under the pointer is underlined across all its cells,
  including where it wraps onto the next row. The pointer becomes a hand.
- **Open:** a modifier-click opens the link. A plain click never does:
  it selects, or goes to a program that tracks the mouse.
- **Schemes:** only allowed schemes open: `http`, `https`, and `mailto`
  unless `links.schemes` says otherwise ([settings.md](settings.md#links)). Any
  other scheme is refused, and a notice at the bottom of the grid shows
  the refused link for four seconds.

The input smoke checks this after the selection step:
- it prints an OSC 8 link;
- it clicks the link plainly and requires nothing to open;
- it hovers with the open modifier and requires the underline to cover
  exactly the link's cells;
- it modifier-clicks and requires exactly that URI to open.

In smoke mode, an open is recorded instead of launching a browser.

## Delivery

Encoded bytes reach the pane through tmux's literal-byte path
(`send-keys -H`):
- in batches of 8 commands of 256 bytes (2 KiB per batch);
- each batch acknowledged before the next is sent.

tmux runs a batch without yielding, so input to every other pane waits
for the one under way. A batch is kept small for that reason: see
[daemon.md](daemon.md#under-pressure).

Large input is never one unbounded command line and is never reordered.
The daemon delivers one input event at a time, so a paste cannot
interleave with other input.

A paste larger than one request (the protocol's frames are at most 1 MiB)
is sent in parts with the same `id`, with `more` set on all but the last.
The daemon reassembles it, at most 64 MiB, and encodes it once. A paste
whose sender stops before the last part is dropped after 60 s without a
new part, and all unfinished pastes together hold at most 128 MiB: a part
beyond that is refused (`UNAVAILABLE`) until others finish.
`client::paste` does the splitting.

With `generation` set, input is refused (`-32002`) if the pane's process
was replaced since the client read that generation. Typed text can never
reach a respawned program by accident.

### A pane tmux has put in view mode

tmux shows some messages of its own in a pane, in its view mode: the
output of `run-shell`, and `'command' returned 1` when a command it ran
for a hook failed. While a pane is in a mode, tmux gives the pane's keys
to the mode and not to the program. Dreamer draws the program's screen,
not the mode's, so such a pane would look as usual and take no typing.

So before a key, text, or a paste is delivered, the daemon asks tmux for
the pane's mode, and leaves the mode if it is `view-mode`. The input then
reaches the program. What tmux was showing is written to the daemon's
log ([daemon.md](daemon.md)), up to its last eight lines, because leaving
the mode discards it. The `send_input` and `send_keys` actions leave view mode the
same way, without the log line.

Until then the message is not lost on the person at the desktop: the
topology has the pane's `mode` and, for view mode, the same last lines
as `mode_text` ([topology.md](topology.md)), and the desktop shows them
in a banner over the pane, then the last of them in the tab strip for
half a minute after the mode has ended
([desktop.md](desktop.md#what-the-workspace-does-not-draw)).

Only view mode is left. Copy mode, or a chooser, that another tmux client
started on the pane stays, also when view mode was opened on top of it,
and keys sent to the pane go to that mode, as tmux has it.

Focus reports and the mouse do not leave a mode, and do not reach it
either: while the topology has a pane in any mode, `terminal.input`
sends nothing for a focus or mouse event and answers with 0 bytes. tmux
would read a report's bytes as keys of the mode (its first, Escape,
leaves a mode with tmux's emacs keys), and the program would not get the
report in any case. A program that asked for focus reports is not told
of a focus change made while its pane was in a mode.

## Automation and interaction leases

Automation that types into a pane (an agent, a script acting for one)
holds the pane's interaction lease and sends every input with it:
- `leases.acquire {pane, ttl_ms}` returns a lease (`id`, `generation`,
  expiry). One connection holds a pane's lease at a time. It expires after
  `ttl_ms` without use (default 30 s, at most 10 min), and each use starts
  that time again. It ends with its connection, or with `leases.release`.
- `terminal.input` and the `send_input` and `send_keys` actions take the
  lease in `lease`. It is checked in the pane's input lane, right before
  sending, so input queued behind a person's keystroke is refused, not sent
  after it.
- Typed input without a lease from the user's own clients is a person
  typing: it revokes the pane's lease. The lease's later input fails
  (`-32002`, "a person typed into the pane"), and a new lease has a new
  generation. Focus and mouse events do not count as typing.
- While a pane is leased, input without the lease from an app, extension,
  or narrowed connection is refused.

Bytes already sent cannot be taken back, and nothing is replayed. A
connection that may send input to a pane (`terminal.input` or
`actions.submit` in its grant) may lease it.
