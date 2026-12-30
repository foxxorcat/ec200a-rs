//! Stack on direct call paths. Neither a whole-program bound nor a runtime measurement.
use super::{
    Frame,
    branch::{self, Branch},
};
use anyhow::{Result, ensure};
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};

const NOTE: &str = "Static observable lower bounds only. -> adds a frame, => tail replaces it. Flags cover all reachable branches. No indirect targets, OSLO internals, interrupt stack or repeated recursion. Branch feasibility and dynamic stack use are unknown. Not a stack budget.";
const INDIRECT: u8 = 1;
const FFI: u8 = 2;
const CYCLE: u8 = 4;
const UNKNOWN: u8 = 8;

#[derive(Default)]
pub(super) struct Inputs<'a> {
    pub code: BTreeMap<u32, &'a [u8]>,
    pub mapping: BTreeMap<u32, char>,
    pub veneers: BTreeMap<u32, u32>,
    pub names: BTreeMap<String, u32>,
}
#[derive(Clone, Copy)]
struct Edge {
    to: usize,
    at: u32,
    tail: bool,
}
#[derive(Default)]
struct Node {
    frame: u64,
    flags: u8,
    edges: Vec<Edge>,
    peak: u64,
    next: Option<Edge>,
}

// Executable ranges only. See OSLO_SEGMENTS in ec200a-sys/src/addr.rs.
fn oslo(addr: u32) -> bool {
    matches!(addr,
        0x0600_2000..0x0626_9834 | 0x062a_a000..0x0653_93b8 |
        0x0657_0000..0x0670_b830 | 0x0672_0000..0x069e_23d4 |
        0x069f_0000..0x06b0_2f58
    )
}
impl Inputs<'_> {
    fn nodes(&self, frames: &[Frame]) -> Vec<Node> {
        let ids: BTreeMap<_, _> = frames
            .iter()
            .enumerate()
            .map(|(i, f)| (f.address, i))
            .collect();
        frames
            .iter()
            .map(|f| {
                let code = self.code[&f.address];
                let end = f.address + code.len() as u32;
                let mut node = Node {
                    frame: f.bytes,
                    peak: f.bytes,
                    ..Default::default()
                };
                let mut add = |at, op| {
                    let tail = matches!(op, Branch::Tail(_));
                    let target = match op {
                        Branch::Tail(dst) if (f.address..end).contains(&dst) => return, // local loop or conditional branch
                        Branch::Tail(dst) | Branch::Call(dst) => dst,
                        Branch::Indirect => {
                            node.flags |= INDIRECT;
                            return;
                        }
                    };
                    // A zero-size STT_FUNC is opaque unless its machine code is a known veneer.
                    let dst = self.veneers.get(&target).copied().unwrap_or(target);
                    if oslo(dst) {
                        node.flags |= FFI;
                    } else if let Some(&to) = ids.get(&dst) {
                        node.edges.push(Edge { to, at, tail });
                    } else {
                        node.flags |= UNKNOWN;
                    }
                };
                if let Some(dst) = branch::veneer(code, f.thumb) {
                    let bx = if !f.thumb && crate::word(code, 0) == 0xe59f_c000 {
                        4
                    } else {
                        8
                    };
                    add(f.address + bx, Branch::Tail(dst));
                } else {
                    branch::scan(
                        f.address,
                        code,
                        if f.thumb { 't' } else { 'a' },
                        &self.mapping,
                        add,
                    );
                }
                node
            })
            .collect()
    }
}

// Postorder on the graph with DFS back edges cut. A vector, not the host
// call stack, bounds traversal even for a very long chain. Never memoize a
// recursive edge as a finite bound. Process an explicit entry first.
fn solve(nodes: &mut [Node], first: Option<usize>) {
    let mut state = vec![0; nodes.len()];
    let mut parents = vec![Vec::new(); nodes.len()];
    for root in first.into_iter().chain(0..nodes.len()) {
        if state[root] != 0 {
            continue;
        }
        state[root] = 1;
        let mut stack = vec![(root, 0)];
        while let Some(&mut (i, ref mut index)) = stack.last_mut() {
            let Some(&edge) = nodes[i].edges.get(*index) else {
                state[i] = 2;
                stack.pop();
                continue;
            };
            let j = edge.to;
            if state[j] == 0 {
                state[j] = 1;
                stack.push((j, 0));
                continue;
            }
            *index += 1;
            parents[j].push(i);
            if state[j] == 1 {
                nodes[i].flags |= CYCLE;
                continue;
            }
            let peak = if edge.tail {
                nodes[i].frame.max(nodes[j].peak)
            } else {
                nodes[i].frame + nodes[j].peak
            };
            if peak > nodes[i].peak {
                nodes[i].peak = peak;
                nodes[i].next = Some(edge);
            }
        }
    }
    // Propagate flags along ALL paths, including siblings and cycles.
    let mut queue: VecDeque<_> = (0..nodes.len()).filter(|&i| nodes[i].flags != 0).collect();
    while let Some(i) = queue.pop_front() {
        for &parent in &parents[i] {
            if nodes[i].flags & !nodes[parent].flags != 0 {
                nodes[parent].flags |= nodes[i].flags;
                queue.push_back(parent);
            }
        }
    }
}

#[derive(Serialize)]
struct Step {
    name: String,
    address: u32,
    bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    via: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    call_site: Option<u32>,
}
#[derive(Serialize)]
struct Chain {
    total_bytes: u64,
    flags: Vec<&'static str>,
    path: Vec<Step>,
}
#[derive(Serialize)]
pub(super) struct Graph {
    note: &'static str,
    entries: Vec<Chain>,
    deepest: Vec<Chain>,
    max_chain_bytes: Option<u64>,
    max_chain_flags: Vec<&'static str>,
}

impl Graph {
    pub(super) fn build(
        input: Inputs<'_>,
        frames: &[Frame],
        entry: Option<&str>,
        top: usize,
    ) -> Result<Self> {
        let mut nodes = input.nodes(frames);
        let selected = if let Some(name) = entry {
            let addr = name
                .strip_prefix("0x")
                .and_then(|n| u32::from_str_radix(n, 16).ok())
                .or_else(|| input.names.get(name).copied());
            let mut matches = frames
                .iter()
                .enumerate()
                .filter(|(_, f)| Some(f.address) == addr || f.name == name);
            let hit = matches.next();
            ensure!(
                hit.is_some(),
                "no sized function for --entry {name:?} (use an exact symbol or 0x address)"
            );
            ensure!(
                matches.next().is_none(),
                "ambiguous --entry {name:?}, use a 0x address"
            );
            hit.map(|(i, _)| i)
        } else {
            None
        };
        solve(&mut nodes, selected);
        let chain = |mut i: usize| {
            let total_bytes = nodes[i].peak;
            let flags = [
                (INDIRECT, "+indirect"),
                (FFI, "+ffi"),
                (CYCLE, "+cycle"),
                (UNKNOWN, "+unresolved"),
            ]
            .into_iter()
            .filter_map(|(bit, name)| (nodes[i].flags & bit != 0).then_some(name))
            .collect();
            let mut path = vec![];
            let mut edge: Option<Edge> = None;
            loop {
                let f = &frames[i];
                path.push(Step {
                    name: f.name.clone(),
                    address: f.address,
                    bytes: f.bytes,
                    via: edge.map(|e| if e.tail { "tail" } else { "call" }),
                    call_site: edge.map(|e| e.at),
                });
                edge = nodes[i].next;
                if let Some(e) = edge {
                    i = e.to;
                } else {
                    break;
                }
            }
            Chain {
                total_bytes,
                flags,
                path,
            }
        };
        let mut entries = vec![];
        let mut deepest = vec![];
        if let Some(i) = selected {
            entries.push(chain(i));
        } else {
            let mut ids: Vec<_> = (0..nodes.len()).collect();
            ids.sort_by_key(|&i| (std::cmp::Reverse(nodes[i].peak), frames[i].address));
            for &i in &ids {
                let name = &frames[i].name;
                if name == "rust_main"
                    || name == "net_bg_worker"
                    || name.ends_with("_entry")
                    || name.contains("__ec200a_trampoline")
                    // Embassy polls through a function pointer. Report the
                    // main task separately without inventing a direct edge.
                    || (name.contains("TaskStorage") && name.contains("embassy_main_task")
                        && (name.ends_with("::poll") || name.contains("E4poll")))
                {
                    entries.push(chain(i));
                }
            }
            deepest.extend(ids.into_iter().take(top.max(1)).map(chain));
        }
        let longest = deepest.first().or_else(|| entries.first());
        let max_chain_bytes = longest.map(|c| c.total_bytes);
        let max_chain_flags = longest.map(|c| c.flags.clone()).unwrap_or_default();
        deepest.truncate(top);
        Ok(Self {
            max_chain_bytes,
            max_chain_flags,
            note: NOTE,
            entries,
            deepest,
        })
    }
    pub(super) fn print(&self) {
        println!("\nStatic call graph. {NOTE}");
        for (label, chains) in [("Entry", &self.entries), ("Top", &self.deepest)] {
            for c in chains {
                print!("{label} {:#010x}  ", c.path[0].address);
                for step in &c.path {
                    let arrow = match step.via {
                        None => "",
                        Some("tail") => " => ",
                        _ => " -> ",
                    };
                    print!("{arrow}{} ({} B)", step.name.escape_debug(), step.bytes);
                }
                println!(" = {} B {}", c.total_bytes, c.flags.join(" "));
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn node(frame: u64, children: &[usize]) -> Node {
        Node {
            frame,
            peak: frame,
            edges: children
                .iter()
                .map(|&to| Edge {
                    to,
                    tail: false,
                    at: 0,
                })
                .collect(),
            ..Default::default()
        }
    }
    #[test]
    fn through_zero_length_oslo_veneer() {
        let mut input = Inputs::default();
        let stub = [0x45, 0xf6, 0xa5, 0x1c, 0xc0, 0xf2, 0xab, 0x6c, 0x60, 0x47];
        let code = 0xfa000000u32.to_le_bytes();
        input
            .veneers
            .insert(8, branch::veneer(&stub, true).unwrap());
        input.code.insert(0, &code);
        let frame = Frame {
            name: "rust_main".into(),
            address: 0,
            thumb: false,
            bytes: 0,
            warn: false,
        };
        let graph = Graph::build(input, &[frame], None, 1).unwrap();
        assert_eq!(graph.entries[0].flags, ["+ffi"]);
    }
    #[test]
    fn diamond_and_tail() {
        let mut nodes = [
            node(8, &[1, 2]),
            node(12, &[3]),
            node(28, &[3]),
            node(32, &[]),
        ];
        nodes[1].flags = INDIRECT;
        solve(&mut nodes, None);
        assert_eq!(nodes[0].peak, 68);
        assert_eq!(nodes[0].next.unwrap().to, 2);
        assert_eq!(nodes[0].flags, INDIRECT);
        let mut nodes = [node(8, &[1]), node(28, &[2]), node(32, &[])];
        nodes[1].edges[0].tail = true;
        solve(&mut nodes, None);
        assert_eq!(nodes[0].peak, 40);
    }
    #[test]
    fn recursive_and_unknown_paths() {
        let mut nodes = [node(8, &[1]), node(12, &[0, 2]), node(28, &[2])];
        nodes[0].flags = FFI;
        nodes[2].flags = UNKNOWN;
        solve(&mut nodes, None);
        assert_eq!(nodes[0].peak, 48);
        assert_eq!(nodes[1].flags, FFI | UNKNOWN | CYCLE);
        assert!(nodes[2].next.is_none());
    }
}
