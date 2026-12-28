//! The command palette: every pane and window action by
//! keyboard. Destructive actions are named as such and need a second
//! Enter; "Close view" closes only this window and never kills anything.

use terminal_ghostty::core::schemes::Scheme;

/// A workspace command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Command {
    /// Version the configuration directory; the only environment entry
    /// until that is done.
    EnvSetup,
    /// Save the environment, with a message.
    EnvSave,
    /// What changed since the last save.
    EnvChanges,
    /// Bring the files back to a save.
    EnvRestore,
    /// Approve what arrived with a restore, a pull or a clone; listed
    /// while something waits.
    EnvApprove,
    /// Answer the agent action that waits for approval; listed only
    /// while one waits.
    AllowApproval,
    AlwaysApproval,
    DenyApproval,
    SplitRight,
    SplitDown,
    NewWindow,
    RenameWindow,
    RenameSession,
    NextWindow,
    PreviousWindow,
    NextPane,
    /// Focus the pane on that side of the focused one.
    PaneLeft,
    PaneRight,
    PaneUp,
    PaneDown,
    Zoom,
    CloseView,
    KillPane,
    KillWindow,
    ToggleSidebar,
    /// Start the configured harness in a pane beside the focused one.
    OpenHarness,
    /// Start the configured harness in a new window of the session.
    OpenHarnessWindow,
    OpenHost,
    /// Show a host (or `local`) in this window.
    ShowHost,
    NextPlace,
    PreviousPlace,
    ReconnectHost,
    VerifyHost,
    InstallOnHost,
    DisconnectHost,
    AddHost,
    EditHost,
    RemoveHost,
    ToggleDecorations,
    OpenPanel,
    ClosePanel,
    OpenWebPage,
    /// Pin an installed pane app to every new window (`pinned:`).
    PinApp,
    /// Pin a command, typed into a shell, to every new window.
    PinProgram,
    /// Show a pin's pane in this window again.
    ShowPin,
    /// Close a pin's pane in this window.
    HidePin,
    /// Open an installed window app's window.
    OpenWindowApp,
    /// Show an app instance's view in a pane beside this one.
    ShowView,
    /// Add Dreamer Web, the Chromium component web panes need.
    AddWeb,
    Theme,
    /// Another OS window, on a new tmux session.
    NewOsWindow,
    Settings,
    About,
    Copy,
    Paste,
    Find,
    FontBigger,
    FontSmaller,
    FontReset,
    FullScreen,
    Minimize,
    ZoomOsWindow,
    BringAllToFront,
    Quit,
    /// An installed package's contributed command, by its place in the
    /// palette's `contributed` labels.
    Contributed(u16),
}

pub(crate) const ALL: [Command; 64] = [
    Command::AllowApproval,
    Command::AlwaysApproval,
    Command::DenyApproval,
    Command::SplitRight,
    Command::SplitDown,
    Command::NewWindow,
    Command::RenameWindow,
    Command::RenameSession,
    Command::NextWindow,
    Command::PreviousWindow,
    Command::NextPane,
    Command::PaneLeft,
    Command::PaneRight,
    Command::PaneUp,
    Command::PaneDown,
    Command::Zoom,
    Command::CloseView,
    Command::KillPane,
    Command::KillWindow,
    Command::ToggleSidebar,
    Command::OpenHarness,
    Command::OpenHarnessWindow,
    Command::OpenHost,
    Command::ShowHost,
    Command::NextPlace,
    Command::PreviousPlace,
    Command::ReconnectHost,
    Command::VerifyHost,
    Command::InstallOnHost,
    Command::DisconnectHost,
    Command::AddHost,
    Command::EditHost,
    Command::RemoveHost,
    Command::ToggleDecorations,
    Command::OpenPanel,
    Command::ClosePanel,
    Command::OpenWebPage,
    Command::PinApp,
    Command::PinProgram,
    Command::ShowPin,
    Command::HidePin,
    Command::OpenWindowApp,
    Command::ShowView,
    Command::AddWeb,
    Command::Theme,
    Command::NewOsWindow,
    Command::Settings,
    Command::About,
    Command::Copy,
    Command::Paste,
    Command::Find,
    Command::FontBigger,
    Command::FontSmaller,
    Command::FontReset,
    Command::FullScreen,
    Command::Minimize,
    Command::ZoomOsWindow,
    Command::EnvSave,
    Command::EnvChanges,
    Command::EnvRestore,
    Command::EnvApprove,
    Command::EnvSetup,
    Command::BringAllToFront,
    Command::Quit,
];

/// An answer's label with the question it answers: "Allow: pi asks to
/// close window @1".
fn approval_label(answer: &str) -> String {
    match crate::approvals::waiting().first() {
        Some(a) => format!("{answer}: {}", crate::approvals::question(a)),
        None => answer.to_owned(),
    }
}

impl Command {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Command::AllowApproval => "Allow what the agent asks",
            Command::AlwaysApproval => {
                "Allow what the agent asks, and later actions in the same panes"
            }
            Command::DenyApproval => "Deny what the agent asks",
            Command::EnvSetup => "Set up environment versioning",
            Command::EnvSave => "Save environment…",
            Command::EnvChanges => "Environment changes",
            Command::EnvRestore => "Restore environment…",
            Command::EnvApprove => "Approve what arrived…",
            Command::SplitRight => "Split pane right",
            Command::SplitDown => "Split pane down",
            Command::NewWindow => "New tab (tmux window)",
            Command::RenameWindow => "Rename window…",
            Command::RenameSession => "Rename session…",
            Command::NextWindow => "Next tab (tmux window)",
            Command::PreviousWindow => "Previous tab (tmux window)",
            Command::NextPane => "Focus next pane",
            Command::PaneLeft => "Focus the pane to the left",
            Command::PaneRight => "Focus the pane to the right",
            Command::PaneUp => "Focus the pane above",
            Command::PaneDown => "Focus the pane below",
            Command::Zoom => "Zoom or unzoom pane",
            Command::CloseView => "Close view (programs keep running)",
            Command::KillPane => "Kill pane (ends its program)…",
            Command::KillWindow => "Kill window (ends its programs)…",
            Command::ToggleSidebar => "Toggle sidebar (hosts and apps)",
            Command::OpenHarness => "Open harness beside this pane",
            Command::OpenHarnessWindow => "Open harness in a new window",
            Command::OpenHost => "Open host in a new window…",
            Command::ShowHost => "Show host here… (or local)",
            Command::NextPlace => "Next host (or this machine)",
            Command::PreviousPlace => "Previous host (or this machine)",
            Command::ReconnectHost => "Reconnect host…",
            Command::AddHost => "Add a host profile…",
            Command::EditHost => "Edit a host profile…",
            Command::RemoveHost => "Remove a host profile… (the host is not touched)",
            Command::InstallOnHost => "Install or update the server on a host…",
            Command::VerifyHost => "Verify host in a terminal (host key, passphrase)…",
            Command::DisconnectHost => "Disconnect host… (its programs keep running)",
            Command::ToggleDecorations => "Show or hide decorations in this pane (filter marks)",
            Command::OpenPanel => "Open an app package as a panel… (its manifest's path)",
            Command::ClosePanel => "Close the app panel",
            Command::OpenWebPage => "Open a web page… (its URL, in a pane beside this one)",
            Command::PinApp => "Pin an app… (its installed name; in every new window)",
            Command::PinProgram => "Pin a program… (a command; in every new window)",
            Command::ShowPin => "Show pinned pane… (by pin name, in this tab)",
            Command::HidePin => "Hide pinned pane… (by pin name, in this tab)",
            Command::OpenWindowApp => "Open window app… (its installed name)",
            Command::ShowView => "Show view… (INSTANCE [VIEW], beside this pane)",
            Command::AddWeb => "Add Dreamer Web (Chromium for web panes, about 150 MB)",
            Command::Theme => "Theme… (colors of the terminals and the window)",
            Command::NewOsWindow => "New Dreamer window (on a new session)",
            Command::Settings => "Settings… (open dreamer.yaml)",
            Command::About => "About Dreamer",
            Command::Copy => "Copy",
            Command::Paste => "Paste",
            Command::Find => "Find in pane…",
            Command::FontBigger => "Bigger text",
            Command::FontSmaller => "Smaller text",
            Command::FontReset => "Actual text size",
            Command::FullScreen => "Full screen",
            Command::Minimize => "Minimize window",
            Command::ZoomOsWindow => "Zoom window (fill the screen)",
            Command::BringAllToFront => "Bring all windows to front",
            Command::Quit => "Quit Dreamer (programs keep running)",
            Command::Contributed(_) => "",
        }
    }

    /// The app command this runs, for those that are the menus' own.
    pub(crate) fn app_action(self) -> Option<Box<dyn gpui::Action>> {
        use crate::keymap as k;
        let a: Box<dyn gpui::Action> = match self {
            Command::NewOsWindow => Box::new(k::NewWindow),
            Command::Settings => Box::new(k::OpenSettings),
            Command::About => Box::new(k::About),
            Command::Copy => Box::new(k::Copy),
            Command::Paste => Box::new(k::Paste),
            Command::Find => Box::new(k::Find),
            Command::FontBigger => Box::new(k::FontBigger),
            Command::FontSmaller => Box::new(k::FontSmaller),
            Command::FontReset => Box::new(k::FontReset),
            Command::FullScreen => Box::new(k::ToggleFullScreen),
            Command::Minimize => Box::new(k::Minimize),
            Command::ZoomOsWindow => Box::new(k::ZoomWindow),
            Command::BringAllToFront => Box::new(k::BringAllToFront),
            Command::Quit => Box::new(k::Quit),
            _ => return None,
        };
        Some(a)
    }

    /// Ends programs: asks for a second Enter.
    pub(crate) fn destructive(self) -> bool {
        matches!(self, Command::KillPane | Command::KillWindow)
    }

    /// Needs a name typed before it runs.
    pub(crate) fn needs_name(self) -> bool {
        matches!(
            self,
            Command::EnvSave
                | Command::OpenHost
                | Command::ShowHost
                | Command::ReconnectHost
                | Command::VerifyHost
                | Command::InstallOnHost
                | Command::DisconnectHost
                | Command::EditHost
                | Command::RemoveHost
                | Command::OpenPanel
                | Command::OpenWebPage
                | Command::PinApp
                | Command::PinProgram
                | Command::ShowPin
                | Command::HidePin
                | Command::OpenWindowApp
                | Command::ShowView
        )
    }
}

/// Every character of `filter`, in order, somewhere in `label`
/// (case-insensitive): "spr" finds "Split pane right".
pub(crate) fn matches(filter: &str, label: &str) -> bool {
    let mut label = label.chars().flat_map(char::to_lowercase);
    filter
        .chars()
        .flat_map(char::to_lowercase)
        .filter(|c| !c.is_whitespace())
        .all(|c| label.any(|l| l == c))
}

/// Where the palette is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Stage {
    /// Picking a command by typing a filter.
    Choose,
    /// A destructive command waits for a second Enter.
    Confirm(Command),
    /// A command waits for a name.
    Name(Command, String),
    /// A command waits for several values, one field at a time.
    Form(Form),
    /// Choosing a theme; the highlighted one is previewed.
    Theme(Pick),
    /// A list of the environment's: changes, saves, or what is held.
    List(List),
}

/// What Enter does in a [`List`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ListEnter {
    /// Nothing to choose: the list was the answer.
    Close,
    /// The row is a save: show what restoring it would change.
    Preview,
    /// Restore this save.
    Restore(String),
    /// The row is something held (or, first, all of them): approve it.
    Approve,
}

/// Rows to read or choose from, with the id each stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct List {
    pub title: String,
    /// (label, id)
    pub rows: Vec<(String, String)>,
    pub selected: usize,
    pub enter: ListEnter,
}

impl List {
    /// What changed since the last save.
    fn changes() -> List {
        let s = crate::envview::shown();
        let changes = s.status.map(|s| s.changes).unwrap_or_default();
        List {
            title: match changes.len() {
                0 => "No changes since the last save.".to_owned(),
                _ => "Changed since the last save. Enter or Escape closes.".to_owned(),
            },
            rows: changes
                .iter()
                .map(|c| (crate::envview::change_row(c), c.path.clone()))
                .collect(),
            selected: 0,
            enter: ListEnter::Close,
        }
    }

    /// The saves, newest first.
    fn saves() -> List {
        let saves = crate::envview::shown().saves;
        List {
            title: "Restore the environment to a save. Enter shows what would change.".to_owned(),
            rows: saves
                .iter()
                .map(|s| (crate::envview::save_row(s), s.short.clone()))
                .collect(),
            selected: 0,
            enter: ListEnter::Preview,
        }
    }

    /// What restoring `revision` (shown as `label`) would change, once
    /// the daemon has said.
    fn restore(revision: &str, label: &str) -> List {
        List {
            title: format!("Restore {label}?"),
            rows: Vec::new(),
            selected: 0,
            enter: ListEnter::Restore(revision.to_owned()),
        }
    }

    /// What waits for approval, after a row for all of it.
    fn held() -> List {
        let held = crate::envview::shown().held;
        let mut rows = Vec::new();
        if held.len() > 1 {
            rows.push((format!("Approve all {}", held.len()), String::new()));
        }
        rows.extend(
            held.iter()
                .map(|i| (crate::envview::held_row(i), i.name.clone())),
        );
        List {
            title: "Arrived with the environment, and off until approved. Enter approves."
                .to_owned(),
            rows,
            selected: 0,
            enter: ListEnter::Approve,
        }
    }

    /// The title and rows to draw now. The confirmation of a restore
    /// reads what the daemon has worked out so far.
    pub(crate) fn drawn(&self) -> (String, Vec<String>) {
        let ListEnter::Restore(revision) = &self.enter else {
            return (
                self.title.clone(),
                self.rows.iter().map(|(l, _)| l.clone()).collect(),
            );
        };
        match crate::envview::shown().preview {
            Some((r, Ok(changes))) if &r == revision => (
                match changes.len() {
                    0 => format!("{} The files already match it. Escape closes.", self.title),
                    _ => format!(
                        "{} It would change these; what is here is saved first. Enter restores, Backspace goes back.",
                        self.title
                    ),
                },
                changes.iter().map(crate::envview::change_row).collect(),
            ),
            Some((r, Err(why))) if &r == revision => (
                format!("{} It cannot be restored: {why}", self.title),
                Vec::new(),
            ),
            _ => (
                format!("{} Working out what would change…", self.title),
                Vec::new(),
            ),
        }
    }

    /// Whether Enter restores now: the daemon said what would change,
    /// and something would.
    fn ready(&self) -> bool {
        match (&self.enter, crate::envview::shown().preview) {
            (ListEnter::Restore(revision), Some((r, Ok(changes)))) => {
                &r == revision && !changes.is_empty()
            }
            (ListEnter::Restore(_), _) => false,
            _ => true,
        }
    }
}

/// Themes to choose from, narrowed by what is typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pick {
    pub filter: String,
    pub selected: usize,
    pub choices: Vec<&'static Scheme>,
}

impl Pick {
    /// The themes the filter leaves, matched on the title or the name.
    pub(crate) fn shown(&self) -> Vec<&'static Scheme> {
        self.choices
            .iter()
            .copied()
            .filter(|s| matches(&self.filter, s.title) || matches(&self.filter, s.name))
            .collect()
    }

    pub(crate) fn highlighted(&self) -> Option<&'static Scheme> {
        self.shown().get(self.selected).copied()
    }
}

/// Fields typed one after another: Enter moves to the next, and the last
/// Enter submits. Up and Down move between fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Form {
    pub command: Command,
    /// (label, value, required)
    pub fields: Vec<(&'static str, String, bool)>,
    pub at: usize,
    /// Why the last submit was refused, shown until the next edit.
    pub error: Option<String>,
    /// For an edit: the profile name being replaced.
    pub replacing: Option<String>,
}

/// The fields of a host profile form, in order.
pub(crate) const HOST_FIELDS: [(&str, bool); 5] = [
    ("Name", true),
    ("SSH destination (host alias or user@host)", true),
    ("Remote dream path (blank: installed, else PATH)", false),
    ("Remote tmux socket name (blank: default)", false),
    ("Tags, comma separated", false),
];

impl Form {
    pub(crate) fn host(command: Command, values: [String; 5], replacing: Option<String>) -> Form {
        Form {
            command,
            fields: HOST_FIELDS
                .iter()
                .zip(values)
                .map(|((label, required), v)| (*label, v, *required))
                .collect(),
            at: 0,
            error: None,
            replacing,
        }
    }
}

/// What Enter decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Decision {
    /// Run this command (with a name, for those that need one).
    Run(Command, Option<String>),
    /// Submit a form's values.
    Submit(Form),
    /// Keep this theme.
    Theme(&'static Scheme),
    /// Show what restoring this save would change.
    EnvPreview(String),
    /// Restore this save.
    EnvRestore(String),
    /// Approve this held thing, or with `None` all of them.
    EnvApprove(Option<String>),
    /// Close: there was nothing to choose.
    Close,
    /// Stay open: confirm or name next, or nothing matches.
    Stay,
}

#[derive(Debug, Clone)]
pub(crate) struct Palette {
    pub filter: String,
    pub selected: usize,
    pub stage: Stage,
    /// Labels of installed packages' commands, after the built-in ones.
    pub contributed: Vec<String>,
    /// Every theme, for "Theme…", and the one in force.
    pub themes: Vec<&'static Scheme>,
    pub current: Option<&'static Scheme>,
    /// The window shows the local daemon: the environment is its.
    pub local: bool,
}

impl Palette {
    pub(crate) fn new() -> Palette {
        Palette {
            filter: String::new(),
            selected: 0,
            stage: Stage::Choose,
            contributed: Vec::new(),
            themes: Vec::new(),
            current: None,
            local: true,
        }
    }

    /// With the themes "Theme…" offers, starting at `current`.
    pub(crate) fn with_themes(
        mut self,
        themes: Vec<&'static Scheme>,
        current: Option<&'static Scheme>,
    ) -> Palette {
        self.themes = themes;
        self.current = current;
        self
    }

    /// The theme to preview: the highlighted one while choosing a theme.
    pub(crate) fn previewed(&self) -> Option<&'static Scheme> {
        match &self.stage {
            Stage::Theme(p) => p.highlighted(),
            _ => None,
        }
    }

    /// With installed packages' commands, labelled as shown.
    pub(crate) fn with_contributed(mut self, labels: Vec<String>) -> Palette {
        self.contributed = labels;
        self
    }

    /// A command's label as shown.
    pub(crate) fn label_of(&self, c: Command) -> String {
        match c {
            Command::Contributed(i) => self
                .contributed
                .get(usize::from(i))
                .cloned()
                .unwrap_or_default(),
            Command::AllowApproval => approval_label("Allow"),
            Command::AlwaysApproval => approval_label("Always allow here"),
            Command::DenyApproval => approval_label("Deny"),
            c => c.label().to_owned(),
        }
    }

    /// The commands the filter leaves, in order: built-in ones first.
    pub(crate) fn shown(&self) -> Vec<Command> {
        let waiting = crate::approvals::waiting().first().map(|a| a.closing);
        let shown = crate::envview::shown();
        let env = shown
            .status
            .as_ref()
            .filter(|_| self.local)
            .map(|s| s.initialized);
        let held = !shown.held.is_empty();
        let contributed = (0..self.contributed.len())
            .filter_map(|i| u16::try_from(i).ok())
            .map(Command::Contributed);
        ALL.into_iter()
            .chain(contributed)
            // Only a build with a web engine can add its component.
            .filter(|c| *c != Command::AddWeb || crate::webcomp::can_add())
            // The environment: one entry to set it up until it is
            // versioned, then the rest; none while the daemon has not
            // said (or the window shows another host).
            .filter(|c| match c {
                Command::EnvSetup => env == Some(false),
                Command::EnvSave | Command::EnvChanges | Command::EnvRestore => env == Some(true),
                Command::EnvApprove => env == Some(true) && held,
                _ => true,
            })
            // The answers to a waiting approval, while one waits.
            .filter(|c| match c {
                Command::AllowApproval | Command::DenyApproval => waiting.is_some(),
                // Closing always asks: nothing to remember for it.
                Command::AlwaysApproval => waiting == Some(false),
                _ => true,
            })
            .filter(|c| matches(&self.filter, &self.label_of(*c)))
            .collect()
    }

    pub(crate) fn type_char(&mut self, c: char) {
        match &mut self.stage {
            Stage::Choose => {
                self.filter.push(c);
                self.selected = 0;
            }
            Stage::Name(_, name) => name.push(c),
            Stage::Theme(p) => {
                p.filter.push(c);
                p.selected = 0;
            }
            Stage::Confirm(_) | Stage::List(_) => {}
            Stage::Form(f) => {
                f.fields[f.at].1.push(c);
                f.error = None;
            }
        }
    }

    pub(crate) fn backspace(&mut self) {
        match &mut self.stage {
            Stage::Choose => {
                self.filter.pop();
                self.selected = 0;
            }
            Stage::Name(_, name) => {
                name.pop();
            }
            Stage::Theme(p) => {
                p.filter.pop();
                p.selected = 0;
            }
            Stage::Confirm(_) => self.stage = Stage::Choose,
            // From the confirmation of a restore, back to the saves.
            Stage::List(l) if matches!(l.enter, ListEnter::Restore(_)) => {
                self.stage = Stage::List(List::saves());
            }
            Stage::List(_) => self.stage = Stage::Choose,
            Stage::Form(f) => {
                f.fields[f.at].1.pop();
                f.error = None;
            }
        }
    }

    pub(crate) fn move_selection(&mut self, down: bool) {
        if let Stage::Form(f) = &mut self.stage {
            let n = f.fields.len();
            f.at = if down {
                (f.at + 1) % n
            } else {
                (f.at + n - 1) % n
            };
            return;
        }
        let (n, selected) = match &mut self.stage {
            Stage::Theme(p) => (p.shown().len(), &mut p.selected),
            Stage::List(l) => (l.rows.len(), &mut l.selected),
            _ => (self.shown().len(), &mut self.selected),
        };
        if n == 0 {
            return;
        }
        *selected = if down {
            (*selected + 1) % n
        } else {
            (*selected + n - 1) % n
        };
    }

    pub(crate) fn enter(&mut self) -> Decision {
        match self.stage.clone() {
            Stage::Choose => {
                let Some(c) = self.shown().get(self.selected).copied() else {
                    return Decision::Stay;
                };
                if c.destructive() {
                    self.stage = Stage::Confirm(c);
                    Decision::Stay
                } else if c.needs_name() {
                    self.stage = Stage::Name(c, String::new());
                    Decision::Stay
                } else if c == Command::Theme {
                    let selected = self
                        .current
                        .and_then(|now| self.themes.iter().position(|s| s.name == now.name))
                        .unwrap_or(0);
                    self.stage = Stage::Theme(Pick {
                        filter: String::new(),
                        selected,
                        choices: self.themes.clone(),
                    });
                    Decision::Stay
                } else if c == Command::EnvChanges {
                    self.stage = Stage::List(List::changes());
                    Decision::Stay
                } else if c == Command::EnvRestore {
                    self.stage = Stage::List(List::saves());
                    Decision::Stay
                } else if c == Command::EnvApprove {
                    self.stage = Stage::List(List::held());
                    Decision::Stay
                } else if c == Command::AddHost {
                    self.stage = Stage::Form(Form::host(c, Default::default(), None));
                    Decision::Stay
                } else {
                    Decision::Run(c, None)
                }
            }
            Stage::Confirm(c) => Decision::Run(c, None),
            Stage::Name(c, name) if !name.trim().is_empty() => {
                Decision::Run(c, Some(name.trim().to_owned()))
            }
            Stage::Name(..) => Decision::Stay,
            Stage::Theme(p) => p.highlighted().map_or(Decision::Stay, Decision::Theme),
            Stage::List(l) => {
                let row = l.rows.get(l.selected).cloned();
                match (&l.enter, row) {
                    (ListEnter::Close, _) => Decision::Close,
                    (ListEnter::Preview, Some((label, revision))) => {
                        self.stage = Stage::List(List::restore(&revision, &label));
                        Decision::EnvPreview(revision)
                    }
                    (ListEnter::Restore(revision), _) if l.ready() => {
                        Decision::EnvRestore(revision.clone())
                    }
                    (ListEnter::Approve, Some((_, name))) => {
                        Decision::EnvApprove((!name.is_empty()).then_some(name))
                    }
                    _ => Decision::Stay,
                }
            }
            Stage::Form(mut f) => {
                let (label, value, required) = &f.fields[f.at];
                if *required && value.trim().is_empty() {
                    f.error = Some(format!("{label} is required"));
                } else if f.at + 1 < f.fields.len() {
                    f.at += 1;
                } else if let Some(i) = f
                    .fields
                    .iter()
                    .position(|(_, v, required)| *required && v.trim().is_empty())
                {
                    f.at = i;
                    f.error = Some(format!("{} is required", f.fields[i].0));
                } else {
                    return Decision::Submit(f);
                }
                self.stage = Stage::Form(f);
                Decision::Stay
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filtering_finds_commands_by_letters_in_order() {
        assert!(matches("spr", "Split pane right"));
        assert!(matches("SPLIT DOWN", "Split pane down"));
        assert!(!matches("xyz", "Split pane right"));
        let mut p = Palette::new();
        for c in "kill".chars() {
            p.type_char(c);
        }
        assert_eq!(p.shown(), vec![Command::KillPane, Command::KillWindow]);
    }

    #[test]
    fn contributed_commands_follow_the_built_in_ones() {
        let mut p = Palette::new().with_contributed(vec![
            "Windows: rename the first".into(),
            "Kill nothing (a package's)".into(),
        ]);
        "kill".chars().for_each(|c| p.type_char(c));
        assert_eq!(
            p.shown(),
            vec![
                Command::KillPane,
                Command::KillWindow,
                Command::Contributed(1)
            ]
        );
        assert_eq!(
            p.label_of(Command::Contributed(1)),
            "Kill nothing (a package's)"
        );
    }

    #[test]
    fn a_host_form_takes_fields_in_turn_and_insists_on_required_ones() {
        let mut p = Palette::new();
        "add a host".chars().for_each(|c| p.type_char(c));
        assert_eq!(p.shown()[0], Command::AddHost);
        assert_eq!(p.enter(), Decision::Stay);
        // Name is required.
        assert_eq!(p.enter(), Decision::Stay);
        let Stage::Form(f) = &p.stage else {
            panic!("form")
        };
        assert_eq!(f.at, 0);
        assert!(f.error.is_some());
        "devbox".chars().for_each(|c| p.type_char(c));
        assert_eq!(p.enter(), Decision::Stay);
        "me@devbox".chars().for_each(|c| p.type_char(c));
        for _ in 0..3 {
            assert_eq!(p.enter(), Decision::Stay);
        }
        let Decision::Submit(f) = p.enter() else {
            panic!("submit")
        };
        assert_eq!(f.fields[0].1, "devbox");
        assert_eq!(f.fields[1].1, "me@devbox");
        assert!(f.fields[2..].iter().all(|(_, v, _)| v.is_empty()));
    }

    #[test]
    fn kills_need_a_second_enter_and_close_view_kills_nothing() {
        let mut p = Palette::new();
        for c in "kill pane".chars() {
            p.type_char(c);
        }
        assert_eq!(p.enter(), Decision::Stay, "the first Enter only asks");
        assert_eq!(p.stage, Stage::Confirm(Command::KillPane));
        p.backspace();
        assert_eq!(p.stage, Stage::Choose, "backing out cancels the kill");
        assert_eq!(p.enter(), Decision::Stay);
        assert_eq!(p.enter(), Decision::Run(Command::KillPane, None));

        let mut p = Palette::new();
        for c in "close".chars() {
            p.type_char(c);
        }
        assert_eq!(p.enter(), Decision::Run(Command::CloseView, None));
        assert!(!Command::CloseView.destructive());
        assert!(
            ALL.iter()
                .filter(|c| c.destructive())
                .all(|c| c.label().contains("ends")),
            "a destructive command says what it ends"
        );
    }

    #[test]
    fn theme_starts_at_the_one_in_force_and_narrows_by_typing() {
        use terminal_ghostty::core::schemes;
        let all: Vec<_> = schemes::all().collect();
        let nord = schemes::find("nord").expect("ok");
        let mut p = Palette::new().with_themes(all, Some(nord));
        "theme".chars().for_each(|c| p.type_char(c));
        assert_eq!(p.shown()[0], Command::Theme);
        assert_eq!(p.previewed(), None);
        assert_eq!(p.enter(), Decision::Stay);
        assert_eq!(p.previewed(), Some(nord), "the one in force first");
        "rose pine dawn".chars().for_each(|c| p.type_char(c));
        let dawn = p.previewed().expect("ok");
        assert_eq!(dawn.name, "rose-pine-dawn");
        p.move_selection(true);
        p.move_selection(false);
        assert_eq!(p.enter(), Decision::Theme(dawn));
        "zzzz".chars().for_each(|c| p.type_char(c));
        assert_eq!(p.enter(), Decision::Stay, "nothing left to choose");
    }

    #[test]
    fn tabs_are_tmux_windows_and_a_new_os_window_is_its_own_command() {
        let first = |filter: &str| {
            let mut p = Palette::new();
            filter.chars().for_each(|c| p.type_char(c));
            p.shown().first().copied()
        };
        assert_eq!(first("new tab"), Some(Command::NewWindow));
        assert_eq!(first("new window"), Some(Command::NewWindow));
        assert_eq!(first("next window"), Some(Command::NextWindow));
        assert_eq!(first("new dreamer window"), Some(Command::NewOsWindow));
        assert!(Command::NewOsWindow.app_action().is_some());
        assert!(Command::NewWindow.app_action().is_none());
    }

    #[test]
    fn rename_is_typed_where_the_name_is_and_other_names_in_the_palette() {
        // Renaming asks nothing here: the name is edited in its place.
        let mut p = Palette::new();
        for c in "rename".chars() {
            p.type_char(c);
        }
        assert_eq!(p.enter(), Decision::Run(Command::RenameWindow, None));

        let mut p = Palette::new();
        p.stage = Stage::Name(Command::OpenPanel, String::new());
        assert_eq!(p.enter(), Decision::Stay, "an empty name runs nothing");
        for c in "logs".chars() {
            p.type_char(c);
        }
        assert_eq!(
            p.enter(),
            Decision::Run(Command::OpenPanel, Some("logs".into()))
        );
    }
}
