//! What the window shows of agents (record 099): the status bar's chip, the sidebar's Agents
//! section, and the text edits an agent makes to a tab's draft. Pure, so it is tested on the host.

use std::collections::BTreeMap;

use protocol::mcp::{McpCall, McpLive, McpOutcome, McpState, McpTextEdit};

/// How long an agent counts as with us after its last call: the chip's count.
pub const RECENT_MS: u64 = 10 * 60 * 1000;
/// The calls each agent row shows; the shell keeps more, the history keeps everything.
pub const CALLS_PER_AGENT: usize = 20;
/// The name a call without a client name is shown under.
pub const UNNAMED_AGENT: &str = "An agent";
const SECOND_MS: u64 = 1000;
const MINUTE_MS: u64 = 60 * SECOND_MS;
const HOUR_MS: u64 = 60 * MINUTE_MS;
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

/// The chip's look: grey while nobody calls, ink once an agent did, the dot full while one is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChipTone {
    Idle,
    Recent,
    Running,
    Failed,
}

impl ChipTone {
    pub fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Recent => "recent",
            Self::Running => "running",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chip {
    pub label: String,
    pub tone: ChipTone,
    pub title: String,
}

/// The chip, or `None` while the server is off: a switched-off feature says nothing in the chrome.
pub fn chip(live: &McpLive, now: u64) -> Option<Chip> {
    match &live.state {
        McpState::Off => None,
        McpState::Failed { message } => Some(Chip {
            label: "MCP".to_owned(),
            tone: ChipTone::Failed,
            title: format!("MCP server stopped: {message}"),
        }),
        McpState::Listening { url } => {
            if let Some(call) = live.calls.iter().find(|call| call.running()) {
                return Some(Chip {
                    label: format!("MCP · {}", call.tool),
                    tone: ChipTone::Running,
                    title: format!("{} is calling {}", agent_name(call), call.tool),
                });
            }
            let recent = recent_agents(live, now);
            if recent == 0 {
                return Some(Chip {
                    label: "MCP".to_owned(),
                    tone: ChipTone::Idle,
                    title: format!("MCP server listening on {url}"),
                });
            }
            let noun = if recent == 1 { "agent" } else { "agents" };
            Some(Chip {
                label: format!("MCP · {recent} {noun}"),
                tone: ChipTone::Recent,
                title: format!("{recent} {noun} called in the last 10 minutes"),
            })
        }
    }
}

fn recent_agents(live: &McpLive, now: u64) -> usize {
    let mut names: Vec<&str> = live
        .calls
        .iter()
        .filter(|call| call.running() || now.saturating_sub(call.at) <= RECENT_MS)
        .map(agent_name)
        .collect();
    names.sort_unstable();
    names.dedup();
    names.len()
}

pub fn agent_name(call: &McpCall) -> &str {
    call.client.as_deref().unwrap_or(UNNAMED_AGENT)
}

/// One row of the Agents section and the calls under it, newest first.
#[derive(Debug, Clone, PartialEq)]
pub struct Agent {
    pub name: String,
    pub last_at: u64,
    pub running: bool,
    pub calls: Vec<McpCall>,
}

/// Agents by name, the one that called last first. A reconnect is the same agent: the name is
/// the only identity a stateless server has.
pub fn agents(live: &McpLive) -> Vec<Agent> {
    let mut by_name: BTreeMap<&str, Agent> = BTreeMap::new();
    for call in &live.calls {
        let name = agent_name(call);
        let agent = by_name.entry(name).or_insert_with(|| Agent {
            name: name.to_owned(),
            last_at: 0,
            running: false,
            calls: Vec::new(),
        });
        agent.last_at = agent.last_at.max(call.at);
        agent.running |= call.running();
        if agent.calls.len() < CALLS_PER_AGENT {
            agent.calls.push(call.clone());
        }
    }
    let mut agents: Vec<Agent> = by_name.into_values().collect();
    agents.sort_by(|a, b| b.running.cmp(&a.running).then(b.last_at.cmp(&a.last_at)));
    agents
}

/// An agent's calls on one request, or on the workspace as a whole, newest first.
#[derive(Debug, Clone, PartialEq)]
pub struct Topic {
    /// The request's node id, else what the agent named, else empty for the workspace.
    pub key: String,
    pub label: String,
    /// The request in the window's tree the calls were about, when it is there.
    pub node_id: Option<String>,
    pub running: bool,
    /// How many of its calls were refused.
    pub failed: usize,
    pub calls: Vec<McpCall>,
}

/// The topic of calls that name no request: listing, searching, choosing an environment.
pub const WORKSPACE_TOPIC: &str = "Workspace";
/// Tools whose target is not a request: an environment, a variable, a query or a run id under
/// its own row would read as a request.
const WORKSPACE_TOOLS: [&str; 9] = [
    "select_environment",
    "set_variable",
    "search",
    "wait_run",
    "cancel_run",
    "read_body",
    "read_history",
    "read_flow_run",
    "read_mock_call",
];

/// An agent's calls by the request they were about, the one touched last first. `place` finds a
/// call's request in the window's tree, `(node id, name)`: an agent names one request by its
/// id, its path or its name, and all three are the same topic.
pub fn topics(calls: &[McpCall], place: impl Fn(&McpCall) -> Option<(String, String)>) -> Vec<Topic> {
    let mut topics: Vec<Topic> = Vec::new();
    for call in calls {
        let about_request = !WORKSPACE_TOOLS.contains(&call.tool.as_str());
        let named = call
            .target
            .as_deref()
            .filter(|target| about_request && !target.is_empty());
        let placed = if about_request { place(call) } else { None };
        let (key, label, node_id) = match (placed, named) {
            (Some((node_id, name)), _) => (node_id.clone(), name, Some(node_id)),
            (None, Some(target)) => (target.to_owned(), target.to_owned(), None),
            (None, None) => (String::new(), WORKSPACE_TOPIC.to_owned(), None),
        };
        let index = match topics.iter().position(|topic| topic.key == key) {
            Some(index) => index,
            None => {
                topics.push(Topic {
                    key,
                    label,
                    node_id,
                    running: false,
                    failed: 0,
                    calls: Vec::new(),
                });
                topics.len() - 1
            }
        };
        let topic = &mut topics[index];
        topic.running |= call.running();
        topic.failed += usize::from(refused(call));
        topic.calls.push(call.clone());
    }
    topics
}

/// What a folded request says of its calls: how many, and how many failed.
pub fn tally(topic: &Topic) -> (String, Option<String>) {
    let count = topic.calls.len();
    let calls = if count == 1 {
        "1 call".to_owned()
    } else {
        format!("{count} calls")
    };
    let failed = (topic.failed > 0).then(|| format!("{} failed", topic.failed));
    (calls, failed)
}

/// A call row: the newest call of a run of identical ones, and how many the run holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Repeat {
    pub call: McpCall,
    pub times: usize,
}

/// Calls in order with each run of the same finished tool and outcome in one row: an agent that
/// polls `list_workspaces` five times reads as one row, not five.
pub fn repeats(calls: &[McpCall]) -> Vec<Repeat> {
    let mut rows: Vec<Repeat> = Vec::new();
    for call in calls {
        if let Some(last) = rows.last_mut()
            && !call.running()
            && !last.call.running()
            && last.call.tool == call.tool
            && last.call.target == call.target
            && refused(&last.call) == refused(call)
        {
            last.times += 1;
            continue;
        }
        rows.push(Repeat {
            call: call.clone(),
            times: 1,
        });
    }
    rows
}

/// What a call row names: the request or thing it was about, else the tool.
pub fn subject(call: &McpCall) -> &str {
    call.target
        .as_deref()
        .filter(|target| !target.is_empty())
        .unwrap_or(&call.tool)
}

/// A call's time: how long it took, or how long it has been running.
pub fn duration(call: &McpCall, now: u64) -> String {
    let ms = call.duration_ms.unwrap_or_else(|| now.saturating_sub(call.at));
    if ms < SECOND_MS {
        format!("{ms} ms")
    } else if ms < MINUTE_MS {
        format!("{:.1} s", ms as f64 / SECOND_MS as f64)
    } else {
        format!("{} min", ms / MINUTE_MS)
    }
}

/// When an agent last called, the way a person says it.
pub fn ago(at: u64, now: u64) -> String {
    let ms = now.saturating_sub(at);
    if ms < MINUTE_MS {
        "now".to_owned()
    } else if ms < HOUR_MS {
        format!("{} min ago", ms / MINUTE_MS)
    } else {
        format!("{} h ago", ms / HOUR_MS)
    }
}

pub fn refused(call: &McpCall) -> bool {
    matches!(call.outcome, Some(McpOutcome::Refused | McpOutcome::Unauthorized))
}

/// A short fingerprint of a draft's text, so an agent's edit can say which text it read.
pub fn revision(text: &str) -> String {
    let hash = text.bytes().fold(FNV_OFFSET, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(FNV_PRIME)
    });
    format!("{hash:016x}")
}

/// Why an agent's edits were not applied: the message and the lines that say what to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditRefusal {
    pub message: String,
    pub details: Vec<String>,
}

/// `text` with every edit applied in order. Each `old_text` must occur exactly once in the text
/// as the edits before it left it: a guess at which of two places was meant is a wrong edit.
pub fn apply_edits(text: &str, edits: &[McpTextEdit]) -> Result<String, EditRefusal> {
    if edits.is_empty() {
        return Err(EditRefusal {
            message: "no edits given".to_owned(),
            details: vec!["give at least one { oldText, newText }".to_owned()],
        });
    }
    let mut current = text.to_owned();
    for (index, edit) in edits.iter().enumerate() {
        let number = index + 1;
        if edit.old_text.is_empty() {
            return Err(EditRefusal {
                message: format!("edit {number} has an empty oldText"),
                details: vec!["oldText must quote text the tab holds; read_tab shows it".to_owned()],
            });
        }
        let found = current.matches(edit.old_text.as_str()).count();
        if found == 0 {
            return Err(EditRefusal {
                message: format!("edit {number}: oldText is not in the tab"),
                details: vec!["read_tab shows the text as it is now".to_owned()],
            });
        }
        if found > 1 {
            return Err(EditRefusal {
                message: format!("edit {number}: oldText occurs {found} times"),
                details: vec!["quote more of the text around it so it occurs once".to_owned()],
            });
        }
        current = current.replacen(edit.old_text.as_str(), &edit.new_text, 1);
    }
    Ok(current)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(id: u64, client: Option<&str>, tool: &str, at: u64, done: bool) -> McpCall {
        McpCall {
            id,
            client: client.map(str::to_owned),
            tool: tool.to_owned(),
            root: None,
            target: Some(format!("target {id}")),
            at,
            outcome: done.then_some(McpOutcome::Ok),
            duration_ms: done.then_some(120),
        }
    }

    fn listening(calls: Vec<McpCall>) -> McpLive {
        McpLive {
            state: McpState::Listening {
                url: "http://127.0.0.1:47825/mcp".to_owned(),
            },
            calls,
        }
    }

    #[test]
    fn given_the_server_off_when_the_chip_is_drawn_then_there_is_none() {
        assert_eq!(chip(&McpLive::default(), 0), None);
    }

    #[test]
    fn given_a_failed_server_when_the_chip_is_drawn_then_it_says_so_in_danger() {
        let live = McpLive {
            state: McpState::Failed {
                message: "port in use".to_owned(),
            },
            calls: Vec::new(),
        };
        let chip = chip(&live, 0).unwrap();
        assert_eq!((chip.label.as_str(), chip.tone), ("MCP", ChipTone::Failed));
        assert!(chip.title.contains("port in use"));
    }

    #[test]
    fn given_a_call_in_flight_when_the_chip_is_drawn_then_it_names_the_tool() {
        let live = listening(vec![
            call(2, Some("Claude Code"), "run", 50, false),
            call(1, None, "list_requests", 10, true),
        ]);
        let chip = chip(&live, 60).unwrap();
        assert_eq!((chip.label.as_str(), chip.tone), ("MCP · run", ChipTone::Running));
    }

    #[test]
    fn given_agents_seen_lately_when_the_chip_is_drawn_then_it_counts_them() {
        let live = listening(vec![
            call(3, Some("Claude Code"), "run", 1000, true),
            call(2, Some("OpenCode"), "read_request", 900, true),
            call(1, Some("Claude Code"), "list_requests", 800, true),
        ]);
        let chip = chip(&live, 2000).unwrap();
        assert_eq!((chip.label.as_str(), chip.tone), ("MCP · 2 agents", ChipTone::Recent));
        let later = super::chip(&live, 1000 + RECENT_MS + 1).unwrap();
        assert_eq!((later.label.as_str(), later.tone), ("MCP", ChipTone::Idle));
    }

    #[test]
    fn given_calls_from_two_agents_when_grouped_then_the_latest_comes_first_with_its_calls() {
        let live = listening(vec![
            call(3, Some("OpenCode"), "run", 300, true),
            call(2, None, "read_request", 200, true),
            call(1, Some("OpenCode"), "list_requests", 100, true),
        ]);
        let agents = agents(&live);
        let names: Vec<&str> = agents.iter().map(|agent| agent.name.as_str()).collect();
        assert_eq!(names, ["OpenCode", UNNAMED_AGENT]);
        assert_eq!(agents[0].calls.len(), 2);
        assert_eq!(agents[0].last_at, 300);
    }

    #[test]
    fn given_a_running_agent_when_grouped_then_it_leads_whatever_called_last() {
        let live = listening(vec![
            call(2, Some("B"), "read_request", 500, true),
            call(1, Some("A"), "run", 100, false),
        ]);
        assert_eq!(agents(&live)[0].name, "A");
    }

    #[test]
    fn given_calls_naming_one_request_three_ways_when_grouped_then_they_are_one_topic() {
        let mut calls = vec![
            call(4, Some("A"), "run", 400, true),
            call(3, Some("A"), "read_request", 300, true),
            call(2, Some("A"), "list_requests", 200, false),
            call(1, Some("A"), "open_request", 100, true),
        ];
        calls[0].target = Some("Shop/Orders/Create".to_owned());
        calls[1].target = Some("elsewhere".to_owned());
        calls[2].target = None;
        calls[3].target = Some("Create".to_owned());
        let topics = topics(&calls, |call| {
            matches!(call.target.as_deref(), Some("Shop/Orders/Create" | "Create"))
                .then(|| ("shop/orders/Create.request.yaml".to_owned(), "Create".to_owned()))
        });
        let shape: Vec<(&str, &str, usize, bool)> = topics
            .iter()
            .map(|topic| {
                (
                    topic.key.as_str(),
                    topic.label.as_str(),
                    topic.calls.len(),
                    topic.running,
                )
            })
            .collect();
        assert_eq!(
            shape,
            [
                ("shop/orders/Create.request.yaml", "Create", 2, false),
                ("elsewhere", "elsewhere", 1, false),
                ("", WORKSPACE_TOPIC, 1, true),
            ]
        );
        assert_eq!(topics[0].node_id.as_deref(), Some("shop/orders/Create.request.yaml"));
        assert_eq!(topics[1].node_id, None);
    }

    #[test]
    fn given_many_calls_when_grouped_then_each_agent_keeps_the_newest_few() {
        let calls = (0..CALLS_PER_AGENT as u64 + 5)
            .rev()
            .map(|id| call(id, Some("A"), "read_request", id, true))
            .collect();
        let agents = agents(&listening(calls));
        assert_eq!(agents[0].calls.len(), CALLS_PER_AGENT);
        assert_eq!(agents[0].calls[0].id, CALLS_PER_AGENT as u64 + 4);
    }

    #[test]
    fn given_times_when_written_then_they_read_as_people_say_them() {
        assert_eq!(ago(1000, 1500), "now");
        assert_eq!(ago(0, 8 * MINUTE_MS), "8 min ago");
        assert_eq!(ago(0, 3 * HOUR_MS), "3 h ago");
        let mut done = call(1, None, "run", 0, true);
        assert_eq!(duration(&done, 0), "120 ms");
        done.duration_ms = Some(2500);
        assert_eq!(duration(&done, 0), "2.5 s");
        assert_eq!(duration(&call(2, None, "run", 0, false), 90 * SECOND_MS), "1 min");
    }

    #[test]
    fn given_an_environment_switch_when_grouped_then_it_sits_under_the_workspace() {
        let mut switch = call(1, Some("A"), "select_environment", 100, true);
        switch.target = Some("LOCAL".to_owned());
        let topics = topics(&[switch], |_| Some(("LOCAL".to_owned(), "LOCAL".to_owned())));
        assert_eq!(topics[0].label, WORKSPACE_TOPIC);
        assert_eq!(topics[0].node_id, None);
    }

    #[test]
    fn given_a_request_with_a_refused_call_when_tallied_then_the_failures_are_counted_apart() {
        let mut calls = vec![
            call(2, Some("A"), "read_tab", 200, true),
            call(1, Some("A"), "edit_tab", 100, true),
        ];
        calls[0].target = Some("Echo".to_owned());
        calls[1].target = Some("Echo".to_owned());
        calls[1].outcome = Some(McpOutcome::Refused);
        let topics = topics(&calls, |_| None);
        assert_eq!(tally(&topics[0]), ("2 calls".to_owned(), Some("1 failed".to_owned())));
        assert_eq!(
            tally(&Topic {
                calls: vec![calls[0].clone()],
                failed: 0,
                ..topics[0].clone()
            })
            .1,
            None
        );
    }

    #[test]
    fn given_the_same_call_in_a_row_when_listed_then_it_is_one_row_with_a_count() {
        let mut calls = vec![
            call(5, None, "list_workspaces", 500, true),
            call(4, None, "list_workspaces", 400, true),
            call(3, None, "list_workspaces", 300, true),
            call(2, None, "read_tab", 200, true),
            call(1, None, "list_workspaces", 100, true),
        ];
        for call in &mut calls {
            call.target = None;
        }
        let rows = repeats(&calls);
        let shape: Vec<(u64, usize)> = rows.iter().map(|row| (row.call.id, row.times)).collect();
        assert_eq!(shape, [(5, 3), (2, 1), (1, 1)]);
        calls[1].outcome = Some(McpOutcome::Refused);
        assert_eq!(repeats(&calls).len(), 5);
    }

    fn edit(old: &str, new: &str) -> McpTextEdit {
        McpTextEdit {
            old_text: old.to_owned(),
            new_text: new.to_owned(),
        }
    }

    #[test]
    fn given_edits_that_each_quote_one_place_when_applied_then_they_apply_in_order() {
        let text = "method: GET\nurl: http://a\n";
        let next = apply_edits(text, &[edit("GET", "POST"), edit("http://a", "http://b")]).unwrap();
        assert_eq!(next, "method: POST\nurl: http://b\n");
    }

    #[test]
    fn given_an_edit_that_quotes_two_places_when_applied_then_it_is_refused_whole() {
        let refusal = apply_edits("a: x\nb: x\n", &[edit("x", "y")]).unwrap_err();
        assert_eq!(refusal.message, "edit 1: oldText occurs 2 times");
        let missing = apply_edits("a: x\n", &[edit("a", "b"), edit("zzz", "y")]).unwrap_err();
        assert_eq!(missing.message, "edit 2: oldText is not in the tab");
        assert!(apply_edits("a", &[]).is_err());
        assert!(apply_edits("a", &[edit("", "b")]).is_err());
    }

    #[test]
    fn given_two_texts_when_fingerprinted_then_only_equal_texts_match() {
        assert_eq!(revision("a"), revision("a"));
        assert_ne!(revision("a"), revision("b"));
        assert_eq!(revision("").len(), 16);
    }
}
