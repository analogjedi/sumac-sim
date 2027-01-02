/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Single-trajectory coulomb charge accounting and conductive variation bounds
//! for recorded source currents in transient analyses (`docs/modes.md`).
//!
//! Built lazily when a transient analysis with undrawn steps records at least one
//! voltage-imposing source current, at zero extra linear solves or device evaluations.
//! All voltage-imposing branches are classified in one linear-time `O(N + E)` Tarjan
//! bridge-finding pass over the non-steady current branch graph (voltage-imposing
//! sources and coupled `k = 1` ideal-transformer windings; resistors are excluded),
//! and per-step cut balances are accumulated in `O(N + S)` additive tree passes:
//!
//! 1. **Current sources (`I`, `G`, `F` and behavioural current sources `@b[i]`)**:
//!    impose current directly (`F = I`, `r = 0`).
//! 2. **Ground-tied voltage sources (`V`, `E`, `H` and behavioural voltage sources)**:
//!    removing the branch isolates a unique non-ground node cut `S`, where nodal
//!    balance gives conductive current `F_S = I_u - sign * sum_{n in S} current[n]`
//!    and stored charge `Q_S = sum_{n in S} q[n]`.
//! 3. **Floating bridge voltage sources**:
//!    removing the branch splits a floating voltage-imposing tree component into two
//!    non-ground node sets `S_+` and `S_-`; both full-run bounds are accumulated
//!    independently without switching sides mid-run, reporting the side with smaller
//!    bound at the end of the analysis.
//! 4. **Loops of voltage-imposing unknowns**:
//!    no node cut crosses the source alone (including parallel voltage sources or a
//!    source across a coupled `k = 1` ideal-transformer winding), so `q_mismatch_c`
//!    and `undrawn_bound_c` are `None` (`null` in JSON).

use sumac_circuit::{Circuit, DeviceId, Kind};
use sumac_device::{System, Unknown};
use std::collections::HashMap;

/// Fast `O(N + S)` flat mask of unknowns that are voltage-imposing source branches.
pub(crate) fn vsource_unknown_mask(circuit: &Circuit, sys: &System) -> Vec<bool> {
    let mut mask = vec![false; sys.len()];
    for (&dev_id, &u) in &sys.branch {
        let Some(dev) = circuit.devices.get(dev_id as usize) else { continue };
        if dev.nodes.len() >= 2
            && matches!(dev.kind, Kind::VSource | Kind::Vcvs | Kind::Ccvs | Kind::BehavioralV)
            && (u as usize) < mask.len()
        {
            mask[u as usize] = true;
        }
    }
    mask
}

/// Public classification of a voltage-imposing source branch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SourceCut {
    /// Current-imposing source (`F = I`, `r = 0`).
    Current,
    /// Ground-rooted tree voltage-imposing branch (`subtree(child)` in `SourceGraph` forest).
    GroundTree { child: usize, sign: f64 },
    /// Floating tree bridge (`subtree(child)` vs `component \ subtree(child)`).
    FloatingBridge { child: usize, plus_is_sub: bool },
    /// Cycle of voltage-imposing branches: no unique nodal cut (`null`).
    Loop,
}

#[derive(Clone, Copy, Debug, Default)]
struct CutAcc {
    cond_var_c: f64,
    known_q_c: f64,
    line_q_c: f64,
}

impl CutAcc {
    #[inline]
    fn mismatch(self, row_charge_c: Option<f64>) -> f64 {
        self.known_q_c - row_charge_c.unwrap_or(self.line_q_c)
    }
    #[inline]
    fn bound(self, row_charge_c: Option<f64>) -> f64 {
        self.cond_var_c + self.mismatch(row_charge_c).abs()
    }
}

#[derive(Clone, Debug)]
struct TrackedSource {
    unknown: Unknown,
    device: DeviceId,
    cut: SourceCut,
    undrawn_steps: u64,
    straddled_drawn: bool,
    acc_plus: CutAcc,
    acc_minus: CutAcc,
}

/// Summary for one recorded source current over the recorded transient window.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceChargeSummary {
    pub unknown: Unknown,
    pub device: DeviceId,
    pub undrawn_steps: u64,
    /// Exact signed cut-conservation and restart discrepancy (`None` on loops or when no undrawn step ran).
    pub q_mismatch_c: Option<f64>,
    /// Monotone-envelope single-trajectory reconstruction bound (`None` on loops or when no undrawn step ran).
    pub undrawn_bound_c: Option<f64>,
}

impl SourceChargeSummary {
    /// Finalize `q_mismatch_c` and `undrawn_bound_c` against `charge_c` integrated
    /// along the emitted output rows when every recorded step was undrawn (so any
    /// post-jump `AFTER` row or `--points-only` omission is accounted for identically).
    /// When no undrawn step was measured, both fields are `None` (`null` in JSON).
    fn from_tracked(t: &TrackedSource, emitted_charge_c: Option<f64>) -> Self {
        if t.undrawn_steps == 0 {
            return SourceChargeSummary {
                unknown: t.unknown,
                device: t.device,
                undrawn_steps: 0,
                q_mismatch_c: None,
                undrawn_bound_c: None,
            };
        }
        let row_q = emitted_charge_c.filter(|_| !t.straddled_drawn);
        let (q_mismatch_c, undrawn_bound_c) = match t.cut {
            SourceCut::Loop => (None, None),
            SourceCut::Current | SourceCut::GroundTree { .. } => {
                (Some(t.acc_plus.mismatch(row_q)), Some(t.acc_plus.bound(row_q)))
            }
            SourceCut::FloatingBridge { .. } => {
                let bp = t.acc_plus.bound(row_q);
                let bm = t.acc_minus.bound(row_q);
                if bp <= bm {
                    (Some(t.acc_plus.mismatch(row_q)), Some(bp))
                } else {
                    (Some(t.acc_minus.mismatch(row_q)), Some(bm))
                }
            }
        };
        SourceChargeSummary {
            unknown: t.unknown,
            device: t.device,
            undrawn_steps: t.undrawn_steps,
            q_mismatch_c,
            undrawn_bound_c,
        }
    }

    /// Summary for a directly recorded current source (`F = I`, `r = 0`).
    pub fn for_current_source(
        device: DeviceId,
        undrawn_steps: u64,
        cond_var_c: f64,
        known_q_c: f64,
        emitted_charge_c: f64,
    ) -> Self {
        if undrawn_steps == 0 {
            return SourceChargeSummary {
                unknown: 0,
                device,
                undrawn_steps: 0,
                q_mismatch_c: None,
                undrawn_bound_c: None,
            };
        }
        let q_mismatch_c = known_q_c - emitted_charge_c;
        SourceChargeSummary {
            unknown: 0,
            device,
            undrawn_steps,
            q_mismatch_c: Some(q_mismatch_c),
            undrawn_bound_c: Some(cond_var_c + q_mismatch_c.abs()),
        }
    }
}

/// Compact DFS spanning forest over active voltage-imposing branch nodes for `O(N + S)` additive cut sums.
#[derive(Clone, Default)]
pub(crate) struct ForestPlan {
    /// Circuit node index (`0` for ground, `1..n_nodes` for non-ground) of each compact tree vertex `0..m`.
    nodes: Vec<usize>,
    /// Pre-order DFS tree children ranges into `children` for each compact vertex `0..m`.
    child_range: Vec<(usize, usize)>,
    children: Vec<usize>,
    /// Post-order `(vertex, parent_opt)` pairs for bottom-up subtree accumulation.
    post_order: Vec<(usize, Option<usize>)>,
    /// Pre-order floating-component vertices (roots have `up = 0`) for top-down complement accumulation.
    floating_pre_order: Vec<usize>,
}

/// Linear-time `O(N + E)` voltage-imposing branch classifier built lazily on demand.
#[derive(Clone, Default)]
pub(crate) struct SourceGraph {
    forest: ForestPlan,
    classifications: HashMap<Unknown, (DeviceId, SourceCut)>,
}

impl SourceGraph {
    pub fn new(circuit: &Circuit, sys: &System, steady: &[bool]) -> Self {
        let n_nodes = sys.n_nodes();
        let mut source_device = HashMap::new();
        let mut vbranches: Vec<(Unknown, usize, usize)> = Vec::new();
        for (&dev_id, &u) in &sys.branch {
            let Some(dev) = circuit.devices.get(dev_id as usize) else { continue };
            if dev.nodes.len() < 2 {
                continue;
            }
            let is_steady = steady.get(u as usize).copied().unwrap_or(false);
            let is_vsource = matches!(dev.kind, Kind::VSource | Kind::Vcvs | Kind::Ccvs | Kind::BehavioralV);
            if is_vsource {
                source_device.insert(u, dev_id);
            }
            if (!is_steady && dev.kind != Kind::Resistor) || is_vsource {
                vbranches.push((u, dev.nodes[0] as usize, dev.nodes[1] as usize));
            }
        }
        if source_device.is_empty() || n_nodes == 0 {
            return SourceGraph::default();
        }
        vbranches.sort_by_key(|b| b.0);

        // Build adjacency lists only for nodes touched by `vbranches` (plus ground `0`).
        let mut adj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n_nodes];
        for (e_idx, &(_, bp, bn)) in vbranches.iter().enumerate() {
            if bp != bn && bp < n_nodes && bn < n_nodes {
                adj[bp].push((bn, e_idx));
                adj[bn].push((bp, e_idx));
            }
        }

        let mut tin = vec![usize::MAX; n_nodes];
        let mut low = vec![usize::MAX; n_nodes];
        let mut parent_edge = vec![usize::MAX; n_nodes];
        // Compact index `0..m` in `forest.nodes` for each visited circuit node.
        let mut compact = vec![usize::MAX; n_nodes];
        let mut forest_nodes: Vec<usize> = Vec::new();
        let mut tree_children_raw: Vec<Vec<usize>> = Vec::new();
        let mut post_order: Vec<(usize, Option<usize>)> = Vec::new();
        let mut floating_pre_order: Vec<usize> = Vec::new();
        // For each edge `e_idx` traversed as a DFS tree edge: `(par_node, ch_node, ch_compact, is_ground_comp)`.
        let mut tree_edge_info: Vec<Option<(usize, usize, usize, bool)>> = vec![None; vbranches.len()];
        let mut stack: Vec<(usize, Option<usize>, usize)> = Vec::new();

        // Visit ground (`0`) first, then any active floating components (`!adj[root].is_empty()`).
        for root in 0..n_nodes {
            if tin[root] != usize::MAX || (root != 0 && adj[root].is_empty()) {
                continue;
            }
            let is_ground = root == 0;
            let c_root = forest_nodes.len();
            compact[root] = c_root;
            tin[root] = c_root;
            low[root] = c_root;
            forest_nodes.push(root);
            tree_children_raw.push(Vec::new());
            if !is_ground {
                floating_pre_order.push(c_root);
            }
            stack.push((root, None, 0));

            while let Some((v_cur, par_c_opt, next_i)) = stack.last_mut() {
                let v = *v_cur;
                let par_c = *par_c_opt;
                let i = *next_i;
                if i < adj[v].len() {
                    *next_i += 1;
                    let (nxt, e_idx) = adj[v][i];
                    if e_idx == parent_edge[v] {
                        continue;
                    }
                    if tin[nxt] == usize::MAX {
                        let v_c = compact[v];
                        let nxt_c = forest_nodes.len();
                        compact[nxt] = nxt_c;
                        tin[nxt] = nxt_c;
                        low[nxt] = nxt_c;
                        parent_edge[nxt] = e_idx;
                        forest_nodes.push(nxt);
                        tree_children_raw.push(Vec::new());
                        tree_children_raw[v_c].push(nxt_c);
                        if !is_ground {
                            floating_pre_order.push(nxt_c);
                        }
                        tree_edge_info[e_idx] = Some((v, nxt, nxt_c, is_ground));
                        stack.push((nxt, Some(v_c), 0));
                    } else {
                        low[v] = low[v].min(tin[nxt]);
                    }
                } else {
                    let v_c = compact[v];
                    post_order.push((v_c, par_c));
                    stack.pop();
                    if let Some(&(par_v, _, _)) = stack.last() {
                        low[par_v] = low[par_v].min(low[v]);
                    }
                }
            }
        }

        let mut child_range = Vec::with_capacity(tree_children_raw.len());
        let mut children = Vec::new();
        for list in tree_children_raw {
            let start = children.len();
            children.extend(list);
            child_range.push((start, children.len()));
        }

        let mut classifications = HashMap::with_capacity(source_device.len());
        for (e_idx, &(u, bp, _bn)) in vbranches.iter().enumerate() {
            let Some(&dev_id) = source_device.get(&u) else { continue };
            let cut = match tree_edge_info[e_idx] {
                Some((par, ch, ch_c, is_ground)) if low[ch] > tin[par] => {
                    if is_ground {
                        let sign = if bp == ch { 1.0 } else { -1.0 };
                        SourceCut::GroundTree { child: ch_c, sign }
                    } else {
                        SourceCut::FloatingBridge { child: ch_c, plus_is_sub: bp == ch }
                    }
                }
                _ => SourceCut::Loop,
            };
            classifications.insert(u, (dev_id, cut));
        }

        SourceGraph {
            forest: ForestPlan {
                nodes: forest_nodes,
                child_range,
                children,
                post_order,
                floating_pre_order,
            },
            classifications,
        }
    }

    #[cfg(test)]
    #[inline]
    pub fn is_source_branch(&self, u: Unknown) -> bool {
        self.classifications.contains_key(&u)
    }

    #[inline]
    pub fn classify(&self, u: Unknown) -> Option<&(DeviceId, SourceCut)> {
        self.classifications.get(&u)
    }
}

#[derive(Clone)]
pub(crate) struct SourceTrackerSnapshot {
    tracked: Vec<TrackedSource>,
    last_current: Vec<f64>,
    has_last: bool,
    checkpoint: Option<(Vec<TrackedSource>, Vec<f64>, bool)>,
}

#[derive(Clone, Default)]
pub(crate) struct SourceTracker {
    initial_current: Vec<f64>,
    forest: ForestPlan,
    has_cut_sources: bool,
    has_floating_bridges: bool,
    tracked: Vec<TrackedSource>,
    last_current: Vec<f64>,
    has_last: bool,
    record_start: f64,
    sub_c0: Vec<f64>,
    sub_c1: Vec<f64>,
    sub_dq: Vec<f64>,
    up_c0: Vec<f64>,
    up_c1: Vec<f64>,
    up_dq: Vec<f64>,
    pref_scratch: Vec<[f64; 3]>,
    checkpoint: Option<(Vec<TrackedSource>, Vec<f64>, bool)>,
}

impl SourceTracker {
    pub fn new(initial_current: &[f64]) -> Self {
        SourceTracker {
            initial_current: initial_current.to_vec(),
            ..SourceTracker::default()
        }
    }

    pub fn clear(&mut self) {
        self.tracked.clear();
        self.has_cut_sources = false;
        self.has_floating_bridges = false;
        self.checkpoint = None;
    }

    pub fn set_initial_currents(&mut self, cur0: &[f64]) {
        self.initial_current.clear();
        self.initial_current.extend_from_slice(cur0);
        if !self.tracked.is_empty() {
            self.last_current.clear();
            self.last_current.extend_from_slice(cur0);
            self.has_last = true;
        }
    }

    pub fn prepare(
        &mut self,
        graph: &SourceGraph,
        n_eq: usize,
        wanted: &[Unknown],
        record_start: f64,
        committed_current: Option<&[f64]>,
    ) {
        self.tracked.clear();
        self.has_cut_sources = false;
        self.has_floating_bridges = false;
        let mut seen = vec![false; n_eq];
        for &u in wanted {
            let idx = u as usize;
            if idx >= n_eq || std::mem::replace(&mut seen[idx], true) {
                continue;
            }
            if let Some(&(device, cut)) = graph.classify(u) {
                self.has_cut_sources |= matches!(cut, SourceCut::GroundTree { .. } | SourceCut::FloatingBridge { .. });
                self.has_floating_bridges |= matches!(cut, SourceCut::FloatingBridge { .. });
                self.tracked.push(TrackedSource {
                    unknown: u,
                    device,
                    cut,
                    undrawn_steps: 0,
                    straddled_drawn: false,
                    acc_plus: CutAcc::default(),
                    acc_minus: CutAcc::default(),
                });
            }
        }
        if self.has_cut_sources {
            self.forest = graph.forest.clone();
            let m = self.forest.nodes.len();
            self.sub_c0.resize(m, 0.0);
            self.sub_c1.resize(m, 0.0);
            self.sub_dq.resize(m, 0.0);
            if self.has_floating_bridges {
                self.up_c0.resize(m, 0.0);
                self.up_c1.resize(m, 0.0);
                self.up_dq.resize(m, 0.0);
            }
        } else {
            self.forest = ForestPlan::default();
        }
        let seed = committed_current.unwrap_or(&self.initial_current);
        self.last_current.clear();
        if !self.tracked.is_empty() {
            self.last_current.extend_from_slice(seed);
        }
        self.has_last = !self.last_current.is_empty();
        self.record_start = record_start;
        self.checkpoint = None;
    }

    #[inline]
    pub fn is_active(&self) -> bool {
        !self.tracked.is_empty()
    }

    pub fn save_checkpoint(&mut self) {
        if !self.tracked.is_empty() {
            self.checkpoint = Some((self.tracked.clone(), self.last_current.clone(), self.has_last));
        }
    }

    pub fn rollback_checkpoint(&mut self) {
        if let Some((t, lc, hl)) = self.checkpoint.clone() {
            self.tracked = t;
            self.last_current = lc;
            self.has_last = hl;
        }
    }

    pub fn snapshot(&self) -> SourceTrackerSnapshot {
        SourceTrackerSnapshot {
            tracked: self.tracked.clone(),
            last_current: self.last_current.clone(),
            has_last: self.has_last,
            checkpoint: self.checkpoint.clone(),
        }
    }

    pub fn restore(&mut self, snap: SourceTrackerSnapshot) {
        self.tracked = snap.tracked;
        self.last_current = snap.last_current;
        self.has_last = snap.has_last;
        self.checkpoint = snap.checkpoint;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn on_commit(
        &mut self,
        t0: f64,
        t1: f64,
        drawn: bool,
        x0: &[f64],
        x1: &[f64],
        q0: &[f64],
        q1: &[f64],
        cur1: &[f64],
    ) {
        if self.tracked.is_empty() {
            return;
        }
        let h = t1 - t0;
        if drawn && t0 < self.record_start && t1 > self.record_start {
            for src in &mut self.tracked {
                src.straddled_drawn = true;
            }
        }
        if h > 0.0 && t0 >= self.record_start && self.has_last {
            if self.has_cut_sources {
                for (c, &nd) in self.forest.nodes.iter().enumerate() {
                    if nd == 0 {
                        self.sub_c0[c] = 0.0;
                        self.sub_c1[c] = 0.0;
                        self.sub_dq[c] = 0.0;
                    } else {
                        self.sub_c0[c] = self.last_current[nd];
                        self.sub_c1[c] = cur1[nd];
                        self.sub_dq[c] = q1[nd] - q0[nd];
                    }
                }
                for &(v, par_opt) in &self.forest.post_order {
                    if let Some(par) = par_opt {
                        let (c0, c1, dq) = (self.sub_c0[v], self.sub_c1[v], self.sub_dq[v]);
                        self.sub_c0[par] += c0;
                        self.sub_c1[par] += c1;
                        self.sub_dq[par] += dq;
                    }
                }
                if self.has_floating_bridges {
                    self.up_c0.fill(0.0);
                    self.up_c1.fill(0.0);
                    self.up_dq.fill(0.0);
                    for &v in &self.forest.floating_pre_order {
                        let (start, end) = self.forest.child_range[v];
                        let deg = end - start;
                        if deg == 0 {
                            continue;
                        }
                        let nd = self.forest.nodes[v];
                        let base0 = self.up_c0[v] + self.last_current[nd];
                        let base1 = self.up_c1[v] + cur1[nd];
                        let basedq = self.up_dq[v] + (q1[nd] - q0[nd]);
                        if deg == 1 {
                            let ch = self.forest.children[start];
                            self.up_c0[ch] = base0;
                            self.up_c1[ch] = base1;
                            self.up_dq[ch] = basedq;
                        } else {
                            self.pref_scratch.resize(deg + 1, [0.0; 3]);
                            self.pref_scratch[0] = [0.0; 3];
                            for i in 0..deg {
                                let ch = self.forest.children[start + i];
                                let p = self.pref_scratch[i];
                                self.pref_scratch[i + 1] = [
                                    p[0] + self.sub_c0[ch],
                                    p[1] + self.sub_c1[ch],
                                    p[2] + self.sub_dq[ch],
                                ];
                            }
                            let mut suf = [0.0; 3];
                            for i in (0..deg).rev() {
                                let ch = self.forest.children[start + i];
                                let p = self.pref_scratch[i];
                                self.up_c0[ch] = base0 + p[0] + suf[0];
                                self.up_c1[ch] = base1 + p[1] + suf[1];
                                self.up_dq[ch] = basedq + p[2] + suf[2];
                                suf[0] += self.sub_c0[ch];
                                suf[1] += self.sub_c1[ch];
                                suf[2] += self.sub_dq[ch];
                            }
                        }
                    }
                }
            }

            for src in &mut self.tracked {
                if !drawn {
                    src.undrawn_steps += 1;
                }
                let u = src.unknown as usize;
                let (i0, i1) = (x0[u], x1[u]);
                let line_q = 0.5 * h * (i0 + i1);
                match src.cut {
                    SourceCut::Current => {
                        if !drawn {
                            src.acc_plus.cond_var_c += 0.5 * h * (i1 - i0).abs();
                        }
                        src.acc_plus.known_q_c += line_q;
                        src.acc_plus.line_q_c += line_q;
                    }
                    SourceCut::GroundTree { child, sign } => {
                        let c0 = self.sub_c0[child];
                        let c1 = self.sub_c1[child];
                        let dq = self.sub_dq[child];
                        let f0 = i0 - sign * c0;
                        let f1 = i1 - sign * c1;
                        if !drawn {
                            src.acc_plus.cond_var_c += 0.5 * h * (f1 - f0).abs();
                        }
                        src.acc_plus.known_q_c += 0.5 * h * (f0 + f1) - sign * dq;
                        src.acc_plus.line_q_c += line_q;
                    }
                    SourceCut::FloatingBridge { child, plus_is_sub } => {
                        let (c0p, c1p, dqp, c0m, c1m, dqm) = if plus_is_sub {
                            (
                                self.sub_c0[child],
                                self.sub_c1[child],
                                self.sub_dq[child],
                                self.up_c0[child],
                                self.up_c1[child],
                                self.up_dq[child],
                            )
                        } else {
                            (
                                self.up_c0[child],
                                self.up_c1[child],
                                self.up_dq[child],
                                self.sub_c0[child],
                                self.sub_c1[child],
                                self.sub_dq[child],
                            )
                        };
                        let f0p = i0 - c0p;
                        let f1p = i1 - c1p;
                        if !drawn {
                            src.acc_plus.cond_var_c += 0.5 * h * (f1p - f0p).abs();
                        }
                        src.acc_plus.known_q_c += 0.5 * h * (f0p + f1p) - dqp;
                        src.acc_plus.line_q_c += line_q;

                        let f0m = i0 + c0m;
                        let f1m = i1 + c1m;
                        if !drawn {
                            src.acc_minus.cond_var_c += 0.5 * h * (f1m - f0m).abs();
                        }
                        src.acc_minus.known_q_c += 0.5 * h * (f0m + f1m) + dqm;
                        src.acc_minus.line_q_c += line_q;
                    }
                    SourceCut::Loop => {}
                }
            }
        }
        self.last_current.clear();
        self.last_current.extend_from_slice(cur1);
        self.has_last = true;
    }

    pub fn summaries(&self, emitted_charges: &HashMap<Unknown, f64>) -> Vec<SourceChargeSummary> {
        self.tracked
            .iter()
            .map(|t| SourceChargeSummary::from_tracked(t, emitted_charges.get(&t.unknown).copied()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::equations::Equations;
    use crate::{Simulator, TranSpec};
    use sumac_circuit::{Device, Options, Preset, Source, Wave};
    use sumac_device::lower;

    /// Verifies the four source classes (including `k = 1` ideal-transformer loops and deep
    /// linear-time bridge chains) and real `preset=fast` transient runs exhibiting the worked
    /// mechanisms in `docs/modes.md`.
    #[test]
    fn four_classes_linear_bridge_chain_and_real_fast_runs() {
        // 1. Four-class graph classification (including `k = 1.0` coupled ideal transformer
        //    and a floating bridge hanging off a floating voltage-source loop):
        let mut c = Circuit::new("four_classes");
        let n_a = c.node("a");
        let n_m = c.node("mid");
        let n_cap = c.node("cap");
        let n_l = c.node("loopn");
        let n_p = c.node("pri");
        let n_s = c.node("sec");
        let n_fl1 = c.node("fl1");
        let n_fl2 = c.node("fl2");
        let n_fl3 = c.node("fl3");
        let vgnd = c.add(Device::new("vgnd", Kind::VSource, &[n_a, 0]).with_source(Source::dc(1.0))).unwrap();
        c.add(Device::new("ra", Kind::Resistor, &[n_a, n_m]).with("r", 100.0)).unwrap();
        let vsense = c.add(Device::new("vsense", Kind::VSource, &[n_m, n_cap]).with_source(Source::dc(0.0))).unwrap();
        c.add(Device::new("ccap", Kind::Capacitor, &[n_cap, 0]).with("c", 1e-9)).unwrap();
        let vl1 = c.add(Device::new("vl1", Kind::VSource, &[n_l, 0]).with_source(Source::dc(2.0))).unwrap();
        let vl2 = c.add(Device::new("vl2", Kind::VSource, &[n_l, 0]).with_source(Source::dc(2.0))).unwrap();
        let vxfmr = c.add(Device::new("vxfmr", Kind::VSource, &[n_p, 0]).with_source(Source::dc(0.0))).unwrap();
        let lp = c.add(Device::new("lp", Kind::Inductor, &[n_p, 0]).with("l", 1e-6)).unwrap();
        let ls = c.add(Device::new("ls", Kind::Inductor, &[n_s, 0]).with("l", 1e-6)).unwrap();
        let mut k1 = Device::new("k1", Kind::Mutual, &[]).with("k", 1.0);
        k1.controls.extend([lp, ls]);
        c.add(k1).unwrap();
        c.add(Device::new("rsec", Kind::Resistor, &[n_s, 0]).with("r", 50.0)).unwrap();
        // Floating loop `{fl1, fl2}` with bridge `vfl_br` hanging off `fl2 -> fl3`:
        c.add(Device::new("rfl", Kind::Resistor, &[n_fl1, 0]).with("r", 1e3)).unwrap();
        let vfl_a = c.add(Device::new("vfl_a", Kind::VSource, &[n_fl1, n_fl2]).with_source(Source::dc(1.0))).unwrap();
        let vfl_b = c.add(Device::new("vfl_b", Kind::VSource, &[n_fl1, n_fl2]).with_source(Source::dc(1.0))).unwrap();
        let vfl_br = c.add(Device::new("vfl_br", Kind::VSource, &[n_fl2, n_fl3]).with_source(Source::dc(0.0))).unwrap();
        c.add(Device::new("cfl3", Kind::Capacitor, &[n_fl3, 0]).with("c", 1e-9)).unwrap();

        let builders = sumac_models::builders();
        let sys = lower(&c, &builders).unwrap();
        let eq = Equations::new(sys, Vec::new(), &Options::default());
        let steady = eq.steady_currents();
        let graph = SourceGraph::new(&c, &eq.sys, &steady);
        assert!(matches!(graph.classify(eq.sys.branch[&vgnd]), Some((_, SourceCut::GroundTree { .. }))));
        assert!(matches!(graph.classify(eq.sys.branch[&vsense]), Some((_, SourceCut::FloatingBridge { .. }))));
        assert!(matches!(graph.classify(eq.sys.branch[&vl1]), Some((_, SourceCut::Loop))));
        assert!(matches!(graph.classify(eq.sys.branch[&vl2]), Some((_, SourceCut::Loop))));
        assert!(matches!(graph.classify(eq.sys.branch[&vxfmr]), Some((_, SourceCut::Loop))));
        assert!(matches!(graph.classify(eq.sys.branch[&vfl_a]), Some((_, SourceCut::Loop))));
        assert!(matches!(graph.classify(eq.sys.branch[&vfl_b]), Some((_, SourceCut::Loop))));
        assert!(matches!(graph.classify(eq.sys.branch[&vfl_br]), Some((_, SourceCut::FloatingBridge { .. }))));
        assert!(!graph.is_source_branch(eq.sys.branch[&lp]));

        // 2. When `undrawn_steps == 0` (no undrawn step ran), `q_mismatch_c` and `undrawn_bound_c` are `None` (`null`),
        //    never a false `0.0` proof.
        let sum_zero = SourceChargeSummary::for_current_source(0, 0, 0.0, 0.0, 500e-12);
        assert_eq!((sum_zero.q_mismatch_c, sum_zero.undrawn_bound_c), (None, None));
        let sum_one = SourceChargeSummary::for_current_source(0, 1, 0.5 * 100e-9 * 10e-3, 500e-12, 500e-12);
        assert_eq!(sum_one.q_mismatch_c, Some(0.0));
        assert!((sum_one.undrawn_bound_c.unwrap() - 500e-12).abs() < 1e-24);

        // 3a. Real `preset=fast` transient run on a directly-driven capacitor (`c1` inside `vin`'s cut
        //     `S = {in}`): across the two-stage L-stable corner restart at `1 ns`, `emitted_q` differs
        //     from `-1 nC`, and `emitted_q + q_mismatch_c` recovers `-1 nC` to floating-point rounding.
        let mut cap_cut = Circuit::new("fast_cap_cut");
        let nc_in = cap_cut.node("in");
        let vcap = cap_cut
            .add(
                Device::new("vin", Kind::VSource, &[nc_in, 0]).with_source(Source::wave(Wave::Pulse {
                    v1: 0.0,
                    v2: 1.0,
                    delay: 0.0,
                    rise: 1e-9,
                    fall: 1e-9,
                    width: 10e-6,
                    period: 20e-6,
                    cycles: 0.0,
                })),
            )
            .unwrap();
        cap_cut.add(Device::new("c1", Kind::Capacitor, &[nc_in, 0]).with("c", 1e-9)).unwrap();
        cap_cut.options.preset = Preset::Fast;
        let mut sim_cap = Simulator::new(cap_cut, &builders).unwrap();
        let u_vcap = sim_cap.branch(vcap).unwrap();
        sim_cap.start_transient(&TranSpec { step: 1e-6, stop: 4e-6, max_step: Some(1e-6), uic: false }).unwrap();
        sim_cap.keep_rows_from(&[u_vcap], 0.0);
        while sim_cap.time() < 4e-6 {
            sim_cap.propose(4e-6).unwrap();
            sim_cap.commit(false);
        }
        let mut cap_rows = sim_cap.take_rows();
        cap_rows.extend(sim_cap.last_rows());
        let mut cap_emitted_q = 0.0;
        for w in cap_rows.windows(2) {
            cap_emitted_q += 0.5 * (w[1].time - w[0].time) * (w[0].x[u_vcap as usize] + w[1].x[u_vcap as usize]);
        }
        let mut cap_map = HashMap::new();
        cap_map.insert(u_vcap, cap_emitted_q);
        let cap_sum = &sim_cap.source_charge_summaries(&cap_map)[0];
        assert!(cap_sum.undrawn_steps > 0);
        let cap_true_q = -1e-9 * sim_cap.committed()[nc_in as usize];
        assert!(
            (cap_emitted_q + cap_sum.q_mismatch_c.unwrap() - cap_true_q).abs() <= 1e-22,
            "{cap_sum:?} emitted={cap_emitted_q:e} true={cap_true_q:e}"
        );
        assert!((cap_emitted_q - cap_true_q).abs() <= cap_sum.undrawn_bound_c.unwrap() + 1e-22, "{cap_sum:?}");

        // 3b. Real `preset=fast` transient run on a fast RC charging edge (`tau = 1 ns << TMAX = 1 us`
        //     moving `1 nC` through conductive `r1` onto `c1`): verifies `undrawn_bound_c` covers the
        //     sub-step conductive quadrature discrepancy of the emitted straight-line rows.
        let mut rc = Circuit::new("fast_rc_edge");
        let n_in = rc.node("in");
        let n_out = rc.node("out");
        let vin = rc
            .add(
                Device::new("vin", Kind::VSource, &[n_in, 0]).with_source(Source::wave(Wave::Pulse {
                    v1: 0.0,
                    v2: 1.0,
                    delay: 0.0,
                    rise: 1e-9,
                    fall: 1e-9,
                    width: 10e-6,
                    period: 20e-6,
                    cycles: 0.0,
                })),
            )
            .unwrap();
        rc.add(Device::new("r1", Kind::Resistor, &[n_in, n_out]).with("r", 1.0)).unwrap();
        rc.add(Device::new("c1", Kind::Capacitor, &[n_out, 0]).with("c", 1e-9)).unwrap();
        rc.options.preset = Preset::Fast;
        let mut sim = Simulator::new(rc, &builders).unwrap();
        let u_vin = sim.branch(vin).unwrap();
        sim.start_transient(&TranSpec { step: 1e-6, stop: 4e-6, max_step: Some(1e-6), uic: false }).unwrap();
        sim.keep_rows_from(&[u_vin], 0.0);
        while sim.time() < 4e-6 {
            sim.propose(4e-6).unwrap();
            sim.commit(false);
        }
        let mut rows = sim.take_rows();
        rows.extend(sim.last_rows());
        let mut emitted_q = 0.0;
        for w in rows.windows(2) {
            emitted_q += 0.5 * (w[1].time - w[0].time) * (w[0].x[u_vin as usize] + w[1].x[u_vin as usize]);
        }
        let mut map = HashMap::new();
        map.insert(u_vin, emitted_q);
        let summaries = sim.source_charge_summaries(&map);
        assert_eq!(summaries.len(), 1);
        let s = &summaries[0];
        assert!(s.undrawn_steps > 0);
        let true_q = -1e-9 * sim.committed()[n_out as usize];
        assert!((emitted_q - true_q).abs() <= s.undrawn_bound_c.unwrap() + 1e-18, "{s:?} emitted={emitted_q:e} true={true_q:e}");
    }

    #[test]
    fn tracker_checkpoint_snapshot_rollback_and_straddling_host_start_hold() {
        // Circuit: `vin` (node `a`) -> `r1 = 100` -> `c1 = 1 nF` (node `a` also has `c0 = 1 nF` to ground).
        let mut c = Circuit::new("tracker_rollback");
        let n_a = c.node("a");
        let vin = c.add(Device::new("vin", Kind::VSource, &[n_a, 0]).with_source(Source::dc(0.0))).unwrap();
        c.add(Device::new("r1", Kind::Resistor, &[n_a, 0]).with("r", 100.0)).unwrap();
        c.add(Device::new("c0", Kind::Capacitor, &[n_a, 0]).with("c", 1e-9)).unwrap();
        let builders = sumac_models::builders();
        let sys = lower(&c, &builders).unwrap();
        let eq = Equations::new(sys, Vec::new(), &Options::default());
        let graph = SourceGraph::new(&c, &eq.sys, &eq.steady_currents());
        let u_vin = eq.sys.branch[&vin];
        let n_eq = eq.len();

        // Start recording at `record_start = 1.0e-6`, while a host steps `[0, 0.7e-6]`, `[0.7e-6, 1.3e-6]`
        // (straddling `record_start` without landing on it: `t0 = 0.7e-6 < 1.0e-6`), and then `[1.3e-6, 2.3e-6]`.
        let mut tracker = SourceTracker::new(&vec![0.0; n_eq]);
        tracker.prepare(&graph, n_eq, &[u_vin], 1.0e-6, Some(&vec![0.0; n_eq]));

        let mk = |va: f64, iv: f64| {
            let mut x = vec![0.0; n_eq];
            let mut q = vec![0.0; n_eq];
            let mut cur = vec![0.0; n_eq];
            x[n_a as usize] = va;
            x[u_vin as usize] = iv;
            q[n_a as usize] = 1e-9 * va;
            cur[n_a as usize] = va / 100.0 + iv;
            (x, q, cur)
        };
        let (x0, q0, _) = mk(0.0, 0.0);
        let (x1, q1, cur1) = mk(0.5, -0.010);
        let (x2, q2, cur2) = mk(1.0, -0.015);
        let (x3, q3, cur3) = mk(2.0, -0.030);

        // Step 1 (`0 -> 0.7 us`, before `record_start`) and Step 2 (`0.7 us -> 1.3 us`, straddling `record_start`):
        // neither counts as an emitted `[>= record_start]` step, while `last_current` updates to `cur2` at `1.3 us`!
        tracker.on_commit(0.0, 0.7e-6, false, &x0, &x1, &q0, &q1, &cur1);
        tracker.on_commit(0.7e-6, 1.3e-6, false, &x1, &x2, &q1, &q2, &cur2);
        assert_eq!(tracker.summaries(&HashMap::new())[0].undrawn_steps, 0);

        // Simulate a jump crossing (`save_checkpoint`) + speculative step (`snapshot`) that gets discarded (`restore`)
        // and rolled back (`rollback_checkpoint`), verifying zero residue from rolled-back commits:
        tracker.save_checkpoint();
        let (xb, qb, curb) = mk(99.0, -9.9);
        tracker.on_commit(1.3e-6, 1.4e-6, false, &x2, &xb, &q2, &qb, &curb);
        let snap = tracker.snapshot();
        tracker.on_commit(1.4e-6, 1.5e-6, false, &xb, &xb, &qb, &qb, &curb);
        tracker.restore(snap);
        assert_eq!(tracker.summaries(&HashMap::new())[0].undrawn_steps, 1);
        tracker.rollback_checkpoint();
        assert_eq!(tracker.summaries(&HashMap::new())[0].undrawn_steps, 0);

        // Now commit the real step `[1.3 us, 2.3 us]` (`h = 1 us`, `t0 = 1.3e-6 >= record_start`):
        tracker.on_commit(1.3e-6, 2.3e-6, false, &x2, &x3, &q2, &q3, &cur3);
        let emitted_q = 0.5 * 1.0e-6 * (x2[u_vin as usize] + x3[u_vin as usize]);
        let mut map = HashMap::new();
        map.insert(u_vin, emitted_q);
        let sum = &tracker.summaries(&map)[0];
        assert_eq!(sum.undrawn_steps, 1);
        let true_cut_q = -0.5 * 1.0e-6 * (x2[n_a as usize] / 100.0 + x3[n_a as usize] / 100.0)
            - (q3[n_a as usize] - q2[n_a as usize]);
        assert!((emitted_q + sum.q_mismatch_c.unwrap() - true_cut_q).abs() <= 1e-22, "{sum:?}");
    }
}
