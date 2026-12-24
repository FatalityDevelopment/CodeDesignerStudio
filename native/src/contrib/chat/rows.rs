//! What the conversation shows, row by row: messages, folded runs of tool calls, and what comes before and after
//! them. Only the rows in sight are drawn; this is what tells which there are, and which of them changed.

use std::{
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
};

use super::{
    cards, item_parent, item_text, repeats_next_error, session,
    transcript::{ChatItem, ToolStatus},
};

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// What the subagent shown was asked.
    Prompt,
    Welcome,
    /// An item, by its place in the transcript; one of an opened run is set in.
    Item {
        ix: usize,
        indented: bool,
    },
    /// Finished tool calls folded to one line, by their places.
    Group(Vec<usize>),
    CutOff,
    Retry,
    /// What the subagent shown answered.
    Report,
    Status,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub kind: Kind,
    /// Which row this is, whatever it shows now.
    key: u64,
    /// What its height goes by: another one, and it is measured again.
    stamp: u64,
}

fn hash(of: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    of.hash(&mut hasher);
    hasher.finish()
}

impl Row {
    pub fn fixed(kind: Kind) -> Self {
        let key = hash(format!("{kind:?}"));
        Self {
            kind,
            key,
            stamp: 0,
        }
    }
}

/// How the conversation is shown.
pub struct Showing<'a> {
    /// The subagent whose own conversation it is.
    pub agent: Option<&'a str>,
    /// Subagents are cards, their steps not in the chat.
    pub agent_cards: bool,
    /// Runs of finished tool calls fold to one line.
    pub grouping: bool,
    /// Tools with a card of their own do not fold.
    pub kept_cards: bool,
    /// Find in Chat's query, in lower case.
    pub query: Option<&'a str>,
    /// Cards, thinking and runs opened by the user.
    pub open: &'a HashSet<String>,
    pub images: &'a HashMap<String, Vec<String>>,
}

/// A run's key in what the user opened.
pub fn group_key(first: &ChatItem) -> String {
    format!("group-{}", first.id())
}

fn item_row(ix: usize, item: &ChatItem, indented: bool, showing: &Showing) -> Row {
    let id = item.id();
    let open = showing.open.contains(id);
    let stamp = match item {
        ChatItem::Text { text, .. } | ChatItem::Notice { text, .. } => hash(text.len()),
        ChatItem::User { text, queued, .. } => hash((text.len(), queued)),
        ChatItem::Thinking { text, .. } => hash((open, text.len())),
        ChatItem::Tool { status, result, .. } => hash((
            open,
            *status as u8,
            result.as_ref().map(String::len),
            showing.images.get(id).map(Vec::len),
        )),
        ChatItem::Permission { status, .. } => hash(format!("{status:?}")),
        _ => 0,
    };
    Row {
        kind: Kind::Item { ix, indented },
        key: hash(("item", id)),
        stamp,
    }
}

/// The items' rows, and how many items are shown (found, with a query).
pub fn of_items(items: &[ChatItem], showing: &Showing) -> (Vec<Row>, usize) {
    let shown: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, i)| match showing.agent {
            // The subagent's own items, or the chat without its subagents' (they are on their cards).
            Some(agent) => item_parent(i) == Some(agent),
            None => !showing.agent_cards || item_parent(i).is_none(),
        })
        .filter(|(_, i)| {
            showing
                .query
                .is_none_or(|q| item_text(i).to_lowercase().contains(q))
        })
        .map(|(ix, _)| ix)
        .collect();
    let folds = |i: &ChatItem| {
        matches!(i, ChatItem::Tool { name, status, .. }
            if name != "TodoWrite"
                && !(showing.kept_cards && cards::keeps(name))
                && !(showing.agent_cards && session::is_agent_tool(name))
                && *status != ToolStatus::Running)
    };
    let mut rows = Vec::with_capacity(shown.len());
    let mut at = 0;
    while at < shown.len() {
        let ix = shown[at];
        let item = &items[ix];
        if repeats_next_error(item, shown.get(at + 1).map(|n| &items[*n])) {
            at += 1;
            continue;
        }
        // Three or more finished tool calls in a row fold to one line, as Claude shows them.
        if showing.grouping && folds(item) {
            let run: Vec<usize> = shown[at..]
                .iter()
                .copied()
                .take_while(|n| folds(&items[*n]))
                .collect();
            if run.len() >= 3 {
                at += run.len();
                let key = group_key(item);
                let open = showing.open.contains(&key);
                rows.push(Row {
                    key: hash(&key),
                    stamp: 0,
                    kind: Kind::Group(run.clone()),
                });
                if open {
                    rows.extend(run.iter().map(|n| item_row(*n, &items[*n], true, showing)));
                }
                continue;
            }
        }
        rows.push(item_row(ix, item, false, showing));
        at += 1;
    }
    (rows, shown.len())
}

/// What became of the rows: those gone, how many came in their place, and those now of another height.
pub fn changes(old: &[Row], new: &[Row]) -> (Range<usize>, usize, Vec<usize>) {
    let start = old
        .iter()
        .zip(new)
        .take_while(|(a, b)| a.key == b.key)
        .count();
    let end = old[start..]
        .iter()
        .rev()
        .zip(new[start..].iter().rev())
        .take_while(|(a, b)| a.key == b.key)
        .count();
    let shift = new.len() - end;
    let head = (0..start).filter(|i| old[*i].stamp != new[*i].stamp);
    let tail = (0..end)
        .filter(|i| old[old.len() - end + i].stamp != new[shift + i].stamp)
        .map(|i| shift + i);
    let resized = head.chain(tail).collect();
    (start..old.len() - end, shift - start, resized)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(id: &str, parent: Option<&str>) -> ChatItem {
        ChatItem::Text {
            id: id.into(),
            text: format!("says {id}"),
            parent: parent.map(str::to_owned),
        }
    }

    fn tool(id: &str) -> ChatItem {
        ChatItem::Tool {
            id: id.into(),
            name: "Grep".into(),
            input: serde_json::json!({}),
            status: ToolStatus::Done,
            result: None,
            parent: None,
            result_tokens: None,
        }
    }

    fn rows(items: &[ChatItem], open: &[&str], query: Option<&str>) -> Vec<Row> {
        let open = open.iter().map(|o| (*o).to_owned()).collect();
        of_items(
            items,
            &Showing {
                agent: None,
                agent_cards: true,
                grouping: true,
                kept_cards: true,
                query,
                open: &open,
                images: &HashMap::new(),
            },
        )
        .0
    }

    fn places(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|r| match &r.kind {
                Kind::Item { ix, indented } => format!("{ix}{}", if *indented { "+" } else { "" }),
                other => format!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn folds_runs_and_leaves_out_what_a_subagent_did() {
        let items = [
            text("a", None),
            text("b", Some("agent")),
            tool("1"),
            tool("2"),
            tool("3"),
            text("c", None),
            tool("4"),
        ];
        assert_eq!(
            places(&rows(&items, &[], None)),
            ["0", "Group([2, 3, 4])", "5", "6"]
        );
        assert_eq!(
            places(&rows(&items, &["group-1"], None)),
            ["0", "Group([2, 3, 4])", "2+", "3+", "4+", "5", "6"]
        );
        assert_eq!(places(&rows(&items, &[], Some("says c"))), ["5"]);
    }

    #[test]
    fn tells_what_changed() {
        let a = text("a", None);
        let mut longer = a.clone();
        if let ChatItem::Text { text, .. } = &mut longer {
            text.push('!');
        }
        let old = rows(&[a.clone(), tool("1"), text("b", None)], &[], None);
        let same = rows(&[a, tool("1"), text("b", None)], &[], None);
        assert_eq!(changes(&old, &same), (3..3, 0, vec![]));
        let new = rows(
            &[longer, tool("1"), tool("2"), text("b", None)],
            &["1"],
            None,
        );
        assert_eq!(changes(&old, &new), (2..2, 1, vec![0, 1]));
        assert_eq!(changes(&old, &[]), (0..3, 0, vec![]));
        assert_eq!(changes(&[], &new), (0..0, 4, vec![]));
    }
}
