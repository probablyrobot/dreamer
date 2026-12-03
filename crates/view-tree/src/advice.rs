//! Design advice for a view: the rules of `docs/app-design.md` that can be
//! seen in a tree. Advice never fails a check; it names a node and says
//! what would read better, so whoever wrote the view (often an agent) can
//! put it right before a person sees it.

use serde::{Deserialize, Serialize};

use crate::{Frame, Kind, Node, Tone};

/// One piece of advice: the node's key and what to change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Advice {
    /// The key of the node it is about; empty for the view as a whole.
    pub node: String,
    pub message: String,
}

impl std::fmt::Display for Advice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.node.is_empty() {
            write!(f, "{}", self.message)
        } else {
            write!(f, "`{}`: {}", self.node, self.message)
        }
    }
}

/// The most tabs a `tabs` node should hold.
pub const MAX_TABS: usize = 6;
/// The most panes a `split` should hold.
pub const MAX_SPLIT: usize = 3;
/// The most series a line chart should draw.
pub const MAX_SERIES: usize = 4;
/// The most columns a table should show.
pub const MAX_COLUMNS: usize = 8;
/// The most buttons one view should show at once.
pub const MAX_BUTTONS: usize = 3;

/// Labels that do not say what a button does.
const VAGUE_BUTTONS: [&str; 7] = ["ok", "okay", "yes", "no", "submit", "click here", "go"];
/// Text that says nothing about what is happening or what went wrong.
const VAGUE_TEXT: [&str; 6] = [
    "loading",
    "loading...",
    "loading…",
    "error",
    "please wait",
    "please wait...",
];

/// Advice for the view as it is drawn now: what is on a hidden tab is
/// looked at too, as the reader will get to it.
pub fn advice(frame: &Frame) -> Vec<Advice> {
    let mut out = Vec::new();
    let mut buttons = 0;
    walk(&frame.root, &mut out, &mut buttons);
    out
}

fn say(out: &mut Vec<Advice>, node: &Node, message: impl Into<String>) {
    out.push(Advice {
        node: node.key.clone(),
        message: message.into(),
    });
}

fn titled(node: &Node) -> bool {
    node.title.as_deref().is_some_and(|t| !t.trim().is_empty())
}

/// Whether `text` says something in words or digits, not only in signs.
fn worded(text: &str) -> bool {
    text.chars().any(char::is_alphanumeric)
}

/// A line drawn with characters: eight or more of the same sign.
fn ruled(text: &str) -> bool {
    text.lines().any(|l| {
        let l = l.trim();
        let mut chars = l.chars();
        match chars.next() {
            Some(c) if "-=_*~#─━═".contains(c) => {
                l.chars().count() >= 8 && chars.all(|d| d == c)
            }
            _ => false,
        }
    })
}

fn prose(out: &mut Vec<Advice>, node: &Node, text: &str) {
    if text.contains('\u{1b}') {
        say(
            out,
            node,
            "the text holds an escape sequence; colour comes from tones (`badge`, `status`), never from the text",
        );
    }
    if ruled(text) {
        say(
            out,
            node,
            "a rule drawn with characters; give the group a `title` instead",
        );
    }
    if VAGUE_TEXT.contains(&text.trim().to_lowercase().as_str()) {
        say(
            out,
            node,
            format!(
                "`{}` says too little; say what is loading, or what went wrong and what to do",
                text.trim()
            ),
        );
    }
}

fn walk(node: &Node, out: &mut Vec<Advice>, buttons: &mut usize) {
    if let Some(t) = node.title.as_deref()
        && t.chars().next().is_some_and(char::is_lowercase)
    {
        say(
            out,
            node,
            format!("the title `{t}` starts in lower case; titles use title case"),
        );
    }
    match &node.kind {
        Kind::Tabs { .. } => {
            if node.children.len() > MAX_TABS {
                say(
                    out,
                    node,
                    format!(
                        "{} tabs; keep to {MAX_TABS} or fewer, and give the rest a view of their own",
                        node.children.len()
                    ),
                );
            }
            for child in node.children.iter().filter(|c| !titled(c)) {
                say(
                    out,
                    child,
                    "a tab with no `title`; its key is shown as its name",
                );
            }
        }
        Kind::Split { .. } if node.children.len() > MAX_SPLIT => say(
            out,
            node,
            format!(
                "a split of {} panes; keep to {MAX_SPLIT} or fewer",
                node.children.len()
            ),
        ),
        Kind::Table { columns, .. } if columns.len() > MAX_COLUMNS => say(
            out,
            node,
            format!(
                "{} columns; show the {MAX_COLUMNS} or fewer that are compared, and the rest in a detail pane",
                columns.len()
            ),
        ),
        Kind::Chart {
            series,
            y_label,
            legend,
            ..
        } if !series.is_empty() => {
            if !titled(node) {
                say(out, node, "a chart with no `title`; say what it shows");
            }
            if y_label.trim().is_empty() {
                say(
                    out,
                    node,
                    "a chart with no `yLabel`; name the axis, with its unit",
                );
            }
            if series.len() > MAX_SERIES {
                say(
                    out,
                    node,
                    format!(
                        "{} series in one chart; keep to {MAX_SERIES} or fewer, and chart the rest apart",
                        series.len()
                    ),
                );
            }
            if series.len() > 1
                && (series.iter().any(|s| s.name.trim().is_empty()) || *legend == Some(false))
            {
                say(
                    out,
                    node,
                    "several series must be told apart without colour; name each and keep the legend",
                );
            }
        }
        Kind::Gauge { label, .. } if !worded(label) => say(
            out,
            node,
            "a gauge with no `label`; say the value and what full means",
        ),
        Kind::Progress { label, .. } if !worded(label) => say(
            out,
            node,
            "a progress bar with no `label`; say what is in progress",
        ),
        Kind::Input { label, .. } if label.trim().is_empty() => say(
            out,
            node,
            "an input with no `label`; a placeholder is not a label, it goes when typing starts",
        ),
        Kind::Select { label, options, .. } => {
            if label.trim().is_empty() {
                say(out, node, "a select with no `label`");
            }
            if options.len() > 12 {
                say(
                    out,
                    node,
                    format!(
                        "a select of {} options; use a `list` for a long choice",
                        options.len()
                    ),
                );
            }
        }
        Kind::Button { label } => {
            *buttons += 1;
            if *buttons == MAX_BUTTONS + 1 {
                say(
                    out,
                    node,
                    format!(
                        "more than {MAX_BUTTONS} buttons in the view; keep the usual one or two, and put the rest on keys or in a `select`"
                    ),
                );
            }
            let l = label.trim();
            if VAGUE_BUTTONS.contains(&l.to_lowercase().as_str()) {
                say(
                    out,
                    node,
                    format!("the button `{l}` does not say what it does; label it with the verb"),
                );
            } else if l.ends_with('.') && !l.ends_with("...") {
                say(
                    out,
                    node,
                    format!("the button `{l}` ends in a full stop; a label is not a sentence"),
                );
            }
        }
        Kind::Badge { text, tone } if *tone != Tone::Neutral && !worded(text) => say(
            out,
            node,
            "a badge that says its state by tone alone; give it the word too",
        ),
        Kind::Status { items }
            if items
                .iter()
                .any(|i| i.tone != Tone::Neutral && !worded(&i.text)) =>
        {
            say(
                out,
                node,
                "a status item that says its state by tone alone; give it the word too",
            );
        }
        Kind::Text { text } | Kind::Markdown { text } => prose(out, node, text),
        _ => {}
    }
    for child in &node.children {
        walk(child, out, buttons);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::Series;

    fn node(key: &str, title: Option<&str>, kind: Kind, children: Vec<Node>) -> Node {
        Node {
            key: key.into(),
            title: title.map(Into::into),
            kind,
            bind: None,
            children,
        }
    }

    fn of(root: Node) -> Vec<String> {
        advice(&Frame {
            title: "t".into(),
            status: String::new(),
            focus: None,
            root,
        })
        .iter()
        .map(ToString::to_string)
        .collect()
    }

    fn line_chart(series: usize, named: bool, y_label: &str) -> Kind {
        Kind::Chart {
            values: Vec::new(),
            series: (0..series)
                .map(|i| Series {
                    name: if named {
                        format!("s{i}")
                    } else {
                        String::new()
                    },
                    points: vec![[0.0, 1.0]],
                })
                .collect(),
            x: crate::chart::XAxis::default(),
            x_label: String::new(),
            y_label: y_label.into(),
            y_min: None,
            y_max: None,
            legend: None,
            limit: None,
        }
    }

    /// A view that follows the guide gets no advice, and each rule the
    /// check can see names the node that breaks it.
    #[test]
    fn a_clear_view_gets_none_and_each_rule_names_its_node() {
        let good = node(
            "root",
            None,
            Kind::Column,
            vec![
                node(
                    "state",
                    None,
                    Kind::Status {
                        items: vec![crate::StatusItem {
                            text: "running".into(),
                            tone: Tone::Success,
                        }],
                    },
                    vec![],
                ),
                node("loss", Some("Loss"), line_chart(2, true, "loss"), vec![]),
                node(
                    "mem",
                    None,
                    Kind::Gauge {
                        ratio: 0.5,
                        label: "GPU memory 12 of 24 GB".into(),
                    },
                    vec![],
                ),
                node(
                    "open",
                    None,
                    Kind::Button {
                        label: "Open Log…".into(),
                    },
                    vec![],
                ),
            ],
        );
        assert_eq!(of(good), Vec::<String>::new());

        let tabs = node(
            "tabs",
            None,
            Kind::Tabs { active: 0 },
            (0..7)
                .map(|i| {
                    node(
                        &format!("t{i}"),
                        (i > 0).then_some("Tab"),
                        Kind::Text { text: "x".into() },
                        vec![],
                    )
                })
                .collect(),
        );
        let said = of(tabs);
        assert!(said[0].starts_with("`tabs`: 7 tabs"), "{said:?}");
        assert!(
            said[1].starts_with("`t0`: a tab with no `title`"),
            "{said:?}"
        );
        assert_eq!(said.len(), 2, "{said:?}");

        let said = of(node("c", None, line_chart(5, false, ""), vec![]));
        assert_eq!(said.len(), 4, "{said:?}");
        assert!(said.iter().all(|s| s.starts_with("`c`: ")), "{said:?}");

        // A sparkline is not a line chart: it needs no axes.
        let spark = Kind::Chart {
            values: vec![1.0, 2.0],
            series: Vec::new(),
            x: crate::chart::XAxis::default(),
            x_label: String::new(),
            y_label: String::new(),
            y_min: None,
            y_max: None,
            legend: None,
            limit: None,
        };
        assert!(of(node("s", None, spark, vec![])).is_empty());

        for (kind, says) in [
            (
                Kind::Button { label: "OK".into() },
                "does not say what it does",
            ),
            (
                Kind::Button {
                    label: "Save it.".into(),
                },
                "full stop",
            ),
            (
                Kind::Badge {
                    text: "●".into(),
                    tone: Tone::Danger,
                },
                "tone alone",
            ),
            (
                Kind::Text {
                    text: "\u{1b}[31mfailed".into(),
                },
                "escape sequence",
            ),
            (
                Kind::Text {
                    text: "Runs\n────────────".into(),
                },
                "rule drawn",
            ),
            (
                Kind::Text {
                    text: "Loading...".into(),
                },
                "says too little",
            ),
            (
                Kind::Input {
                    label: String::new(),
                    value: String::new(),
                    placeholder: "name".into(),
                },
                "no `label`",
            ),
            (
                Kind::Gauge {
                    ratio: 0.2,
                    label: String::new(),
                },
                "no `label`",
            ),
        ] {
            let said = of(node("n", None, kind, vec![]));
            assert!(
                said.len() == 1 && said[0].contains(says),
                "{says}: {said:?}"
            );
        }
        let said = of(node("n", Some("runs"), Kind::Log, vec![]));
        assert!(said[0].contains("title case"), "{said:?}");
    }
}
