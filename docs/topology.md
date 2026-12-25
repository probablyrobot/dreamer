# Topology

The topology is the daemon's picture of a tmux server: its sessions,
windows, and panes. You need this page if you are writing a client or an
extension that lists panes, follows layout changes, sizes windows, or
shows app panes.

`tmux.topology` returns an endpoint's sessions, windows, and panes as the
daemon last read them from tmux:
- windows have their name, panes, active pane, zoom state, size, and
  whether Dreamer can draw their layout (`layout_supported`, false for
  floating panes);
- panes have their cell rectangle in the window, process, title, and
  process generation; `active` marks the window's active pane and `last`
  the one that was active before it (tmux's last pane);
- a pane tmux has in a mode of its own (copy mode, the choose tree, view
  mode) has `mode`, tmux's name for it. For `view-mode`, in which tmux
  shows the output of `run-shell` or that a hook's command failed
  (`'command' returned 1`), `mode_text` has the end of what tmux shows:
  at most its last 8 lines that are not empty, each cut to 200
  characters (API 1.95). It is read when the daemon re-reads tmux, so a
  line tmux adds to a mode that is already open appears with the next
  change. Typing leaves view mode
  ([input.md](input.md#a-pane-tmux-has-put-in-view-mode)), and both
  fields empty;
- `Session.holding` and `Pane.drawer_of` are reserved: they described
  the harness drawer, which was removed, and are never set;
- a pane whose program is a registered app host (a package started with
  `dream app launch` or `dream app run`) has `app`: the app's `instance`
  and `app_id`, and `live`, false once the host's connection closed;
- a [web pane](web-panes.md) (made by `web.open`) has `web`: the
  page's URL, from the pane's `@dreamer_surface` option. A value that is
  not a page a web pane may show is not reported. `web_scroll_x` and
  `web_scroll_y` are where the page was scrolled to, as the desktop
  drawing it last reported (`web.state`, kept in the pane's
  `@dreamer_web_scroll` option), and the pane's title is the page's.

tmux is authoritative for all of it except `app`, which comes from the
daemon's own registrations; it goes when the pane closes.

## App panes

The host of an app pane publishes its current model to the daemon
(`apps.publish`), which keeps only the newest per pane. The user's own
clients read it with `apps.view` (`pane`, and `after`: wait up to
`wait_ms`, default 20 s, for a revision newer than that one) and send
the host input with `apps.input`: `pane` and exactly one of `key` (by
the app model's key names), `text` (typed or pasted into the focused
input), `select` (a click on a row or field, by index), or `scroll`
(wheel steps); with `select` or `scroll`, `node` names the tree node
they are for (see below). Both are owner only. The input arrives at the host as an
`apps.input` event on its connection and acts there exactly as if it was
made in the pane, so every client, including a plain tmux client, sees
the same app in the same state. When the host stops, `apps.view` keeps
returning its last view with `live: false` until the pane closes.

The host also publishes its view as a tree of components
([termapp.md](termapp.md#view-trees)), as versions numbered from 1
(`apps.publish_tree`, `seq`): the whole tree as JSON (`tree`), or the
changes from the version before (`patch`). The daemon refuses a patch
that does not follow the version it keeps, with a precondition error;
the host then sends the whole tree. The daemon keeps the newest tree
and the changes of the last 64 versions.

A client reads the tree with `apps.tree` (`pane`, `after` as for
`apps.view`, and `seq`, the version it holds, 0 for none). The answer
brings it to the newest version `seq`: the whole `tree` when it held
none or one older than the changes kept, else `patches`, one list of
changes per version, in order. A client whose patches do not lead to
`seq`, or do not apply, asks again with `seq` 0. Owner only, like
`apps.view`, except that an agent at `own` or `elsewhere` may read the
tree of an app pane it launched ([grants.md](grants.md#agents-and-apps)).

App panes exist on the local daemon only: a remote host's daemon marks
its own panes, but the coordinator does not forward their views.

### Images of app panes

The daemon draws nothing, so an image of an app pane as the desktop
draws it comes from a desktop (`dream app preview --png`):

- A desktop process waits for work with `apps.capture_wait` (`wait_ms`,
  default 20 s, at most 60 s) on a connection of its own; the answer is
  a request (`id`, `pane`, `path`, `seq`), or `id` 0 when none came.
  While it waits, and for 5 s after, it counts in `daemon.status` as
  one of `desktops`.
- `apps.capture` (`pane`; `path`, absolute, of the PNG file to write;
  `seq`, the tree version the image must show at least, 0 for whatever
  is drawn; `wait_ms`, default 10 s) hands the request to every desktop
  counted now. With none, it is refused at once with `no Dreamer window
  is running; --png needs one`.
- Each desktop answers with `apps.capture_done` (`id`, and `width` and
  `height` of the image it wrote, or `error`: why not, for example that
  none of its windows shows the pane). The first image written is the
  answer; when every desktop said why not, the caller gets their
  reasons.

All three are owner only, except that an agent at `own` or `elsewhere`
may call `apps.capture` for an app pane it launched
([grants.md](grants.md#agents-and-apps)).

The page methods `web.read`, `web.screenshot`, `web.click`, and
`web.type` ([desktop.md](web-panes.md#agents-and-pages)) travel the same
way: the request also carries `method` and `params` (the method's
parameters as the API's JSON), and the desktop that shows the pane runs
it on the page and answers with `result` (its result as JSON). With no
desktop, they are refused at once with `no Dreamer window is running: a
page is read and driven in the desktop showing it`.

## Following changes

`tmux.watch` returns the same topology with a `revision`. Afterwards the
connection receives a `tmux.topology` event (a `TopologyUpdate`) whenever
the topology changes:
- splits, kills, renames, zoom, window and pane switches, respawns, and new
  sessions;
- changes made by any tmux client, not only through Dreamer.

The daemon re-reads tmux once per burst of structural notifications
(after 30 ms of quiet). It publishes only if the result differs, so one
change gives one event at most.

**Revisions only increase.** A watcher never receives an older topology
after a newer one.

**Coalescing.** Updates go through a latest-value channel. A client that
reads slowly gets the newest topology when it catches up, not every step
in between. The daemon never waits on a watcher.

There is one watch per connection; a second `tmux.watch` only returns the
current topology. The watch ends with the connection.

## Window size

tmux is authoritative for cell geometry. Each tmux window takes its size
from at most one Dreamer client, its **sizing owner**:
- **Asking.** `tmux.size_window {window, cols, rows, client}` asks for a
  window's size. The first client to ask owns it. The daemon applies the
  owner's requests with `refresh-client -C @WINDOW:COLSxROWS` on a control
  client attached to a session that holds the window: tmux counts a
  control client's size for a window only there. That is the daemon's
  main client for its own session, and for any other session the client
  the daemon keeps on it for output (attached with `ignore-size`, which
  is lifted while it sizes a window). A request from any other client is
  answered as a follower (`owner: false`) and changes nothing.
- **The desktop in use.** A request with `claim` takes the window over
  from its owner, and that client then owns every window it asks for,
  until another client claims. The desktop sends it when you turn to its
  window, and with a size it asks for within ten seconds of a key or a
  click there. So a window opened on a large screen and then on a small
  one fits the screen you are at; the other desktop keeps its own size
  and shows the smaller layout.
- **When clients ask.** Clients ask with their own view's size, when it
  changes or the view shows another window, and claim only for a person's
  own action. A size another client gave the window is never a reason to
  ask. That is why two desktops of different sizes cannot make a window
  oscillate.
- **A size tmux lost.** A window can lose its owner's size with no view
  changing: a control client the daemon attaches anew has no window
  sizes, tmux leaves it out until it is given one, and from then on it
  counts for its session's other windows at the default 80x24. Two things
  give the size back, and both act only for the owner:
  - When the daemon attaches to the same tmux server again, it applies
    each window's owner's last size again. Ownership does not change, and
    a follower's size is not applied.
  - A restarted daemon has forgotten who sized what. The desktop whose
    last request for a window was answered as applied (`owner: true`)
    asks for that size again, without `claim`, when the topology shows
    another: a second later, and then as it follows up any request (see
    [desktop.md](desktop.md#workspace)). A desktop answered as a follower does not,
    so it never answers the owner's sizes with its own. If another
    desktop has claimed the window since, the one request is answered as
    a follower and is the last. While the daemon runs, its client holds
    the owner's size, so asking again tells tmux nothing new: a tmux
    client that wins under `window-size` goes on winning. A size lost
    again within a minute is asked for after 2, 4, 8, 16, and then 30
    seconds, so whatever took it is contested at most twice a minute.

  After a daemon restart the windows have no followers on record until
  those desktops ask again, which they do when their own size changes.
- **Handover.** When the owner's connection closes (or it asks with
  `release`, for that window alone), the most recent other requester
  becomes the owner, and its last request is applied once.
- **Leaving.** When the last owner of a window leaves (for example, the
  desktop quits while the daemon keeps running), the daemon clears its size
  for that window (`refresh-client -C @WINDOW:`) if another client that
  counts for sizes, such as your terminal, is attached to the window's
  session. Once Dreamer sizes no window at all, it also marks its control
  client `ignore-size`. tmux then sizes every window from your other
  clients again: your terminal's window goes back to the terminal's size.
  A control client that ever sized a window would otherwise keep counting
  with tmux's default 80x24. The flag is removed before Dreamer next
  applies a size. With no such client attached, the size is not cleared:
  tmux would shrink the window to its `default-size` and squeeze every
  pane, so the window and its panes keep the size they had, and the next
  desktop finds the layout as it was left.
- **Your tmux options are never changed.** `window-size` decides how
  Dreamer's control-client size combines with other clients'. With the
  default `latest`, a normal tmux client you are typing in wins, and
  Dreamer does not fight it. With `largest` or `smallest`, Dreamer's size
  is one of the sizes compared. With `manual`, nothing changes size
  automatically.

The workspace measures its pane area in cells when it paints. It asks for
that size for the window it shows, once the area has been still for
150 ms.

## Evidence

`crates/server/tests/topology.rs`:
- `watchers_follow_changes_made_by_another_tmux_client` makes a split, a
  rename, a zoom, a new window, a window switch, a respawn, and a kill
  with the plain `tmux` command. Each arrives as an event with a higher
  revision, and the last event equals `tmux.topology`.
- `a_burst_of_changes_coalesces_to_the_final_state` makes 30 quick renames.
  Fewer than 30 events arrive, the last carries the final name, and
  nothing older follows.

- `one_client_owns_a_window_s_size_and_ownership_passes_on_disconnect`
  sets `window-size latest` on its isolated tmux. It checks that:
  - the first client owns the window and gets its size;
  - a second client with another size is a follower;
  - the size holds over time;
  - another tmux client attached at 70x20 makes the window settle (at
    70x20) and stay put, also when the owner asks for its size again;
  - when the owner disconnects, the follower's last size is applied.
- `the_desktop_a_person_turns_to_takes_a_window_s_size_over`: a second
  client's claim is applied over the first owner's size, its later
  requests are applied without a claim, the first client's are not, and
  when it disconnects the first client's last size comes back.
- `when_the_last_dreamer_window_goes_the_tmux_window_returns_to_the_terminal_s_size`:
  - a tmux client at 70x20 stands in for your terminal;
  - Dreamer sizes the window to 110x33;
  - after its only client disconnects, the window is 70x20 again.

  Before the fix it stayed at 110x33, and with only the size cleared, at
  80x24.
- `windows_get_their_owner_s_size_back_when_the_daemon_attaches_to_tmux_again`:
  one client owns two windows at 110x33 and tmux drops the daemon's
  clients. The daemon attaches again and the client sizes the second
  window anew; the first stays at 110x33 (it went to 80x24 before), and a
  follower is still a follower.
- `after_a_daemon_restart_the_owner_asking_again_gets_the_window_s_size_back`
  uses two desktop topology feeds. After the restart one sizes its own
  window, the other's window loses its size, and each still holds its old
  answer (applied, follows). The owner's one request without a claim
  brings 110x33 back; the follower's changes nothing.
- `a_view_s_size_request_that_fails_is_known_to_have_failed_and_succeeds_when_made_again`:
  with tmux gone a feed's request is answered as failed; with a tmux
  server back, the same request is applied and the topology shows it.
- The workspace smoke requires tmux to size the shown window to the
  workspace's area when the display refreshes.

Writing that test found that windows always reported `zoomed: false`. The
inventory now reads tmux's `window_zoomed_flag`.
