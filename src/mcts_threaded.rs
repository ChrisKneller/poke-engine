use crate::engine::evaluate::evaluate;
use crate::engine::generate_instructions::generate_instructions_from_move_pair;
use crate::engine::state::MoveChoice;
use crate::instruction::StateInstructions;
use crate::mcts::{MctsResult, MctsSideResult};
use crate::state::State;
use dashmap::DashMap;
use rand::prelude::*;
use rand::rng;
use std::sync::atomic::{AtomicI8, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

const MCTS_MAX_ITERATIONS_PER_TREE: u32 = 10_000_000;
const MCTS_DAMAGE_BRANCH_DEPTH: u8 = 2;
const SCORE_SCALE: f32 = 400.0;
const VIRTUAL_LOSS_VISITS: u32 = 3;

// Node map type alias for clarity.
// key: (parent node address, s1_move_index, s2_move_index)
// value: the branch (weighted list of outcome nodes for that move pair)
type ChildMap = DashMap<(usize, usize, usize), SharedBranch>;

fn sigmoid(x: f32) -> f32 {
    // Tuned so that ~200 points is very close to 1.0
    1.0 / (1.0 + (-0.0125 * x).exp())
}

pub struct MoveNode {
    move_choice: MoveChoice,
    total_score: AtomicU32,
    visits: AtomicU32,
}

impl MoveNode {
    fn new(move_choice: MoveChoice) -> Self {
        Self {
            move_choice,
            total_score: AtomicU32::new(0),
            visits: AtomicU32::new(0),
        }
    }

    fn add_virtual_loss(&self) {
        self.visits.fetch_add(VIRTUAL_LOSS_VISITS, Ordering::AcqRel);
    }

    fn remove_virtual_loss(&self) {
        self.visits.fetch_sub(VIRTUAL_LOSS_VISITS, Ordering::AcqRel);
    }

    fn add_result(&self, score: f32) {
        self.total_score
            .fetch_add((score * SCORE_SCALE).round() as u32, Ordering::AcqRel);
        self.visits.fetch_add(1, Ordering::AcqRel);
    }

    fn total_score_f32(&self) -> f32 {
        self.total_score.load(Ordering::Acquire) as f32 / SCORE_SCALE
    }

    fn ucb1(&self, parent_visits: u32) -> f32 {
        let visits = self.visits.load(Ordering::Acquire);
        if visits == 0 {
            return f32::INFINITY;
        }
        let average_score = self.total_score_f32() / visits as f32;
        let c = crate::mcts::ucb_exploration_c();
        average_score + c * ((parent_visits as f32).ln().max(0.0) / visits as f32).sqrt()
    }
}

pub struct SharedNodeOptions {
    s1: Vec<MoveNode>,
    s2: Vec<MoveNode>,
}

impl SharedNodeOptions {
    fn new(s1_options: Vec<MoveChoice>, s2_options: Vec<MoveChoice>) -> Self {
        Self {
            s1: s1_options.into_iter().map(MoveNode::new).collect(),
            s2: s2_options.into_iter().map(MoveNode::new).collect(),
        }
    }
}

pub struct SharedBranch {
    nodes: Arc<[Node]>,
    total_weight: f32,
}

impl SharedBranch {
    fn sample<R: Rng + ?Sized>(&self, rng: &mut R) -> *const Node {
        if self.nodes.len() <= 1 || self.total_weight <= 0.0 {
            return &self.nodes[0];
        }
        let mut threshold = rng.random_range(0.0..self.total_weight);
        for node in self.nodes.iter() {
            threshold -= node.instructions.percentage.max(0.0);
            if threshold <= 0.0 {
                return node;
            }
        }
        &self.nodes[self.nodes.len() - 1]
    }
}

struct PathStep {
    parent: *const Node,
    child: *const Node,
    s1_index: usize,
    s2_index: usize,
}

pub(crate) struct SharedRootPairMatrix {
    s1_len: usize,
    s2_len: usize,
    pair_scores: Vec<AtomicU32>,
    pair_visits: Vec<AtomicU32>,
    warmup_counter: AtomicU32,
}

impl SharedRootPairMatrix {
    fn new(s1_len: usize, s2_len: usize) -> Self {
        let len = s1_len * s2_len;
        Self {
            s1_len,
            s2_len,
            pair_scores: (0..len).map(|_| AtomicU32::new(0)).collect(),
            pair_visits: (0..len).map(|_| AtomicU32::new(0)).collect(),
            warmup_counter: AtomicU32::new(0),
        }
    }

    fn record(&self, s1_idx: usize, s2_idx: usize, score: f32) {
        if s1_idx < self.s1_len && s2_idx < self.s2_len {
            let idx = s1_idx * self.s2_len + s2_idx;
            self.pair_scores[idx]
                .fetch_add((score * SCORE_SCALE).round() as u32, Ordering::Relaxed);
            self.pair_visits[idx].fetch_add(1, Ordering::Relaxed);
        }
    }

    fn worst_s1_score(&self, s1_idx: usize, fallback_mean: f32) -> f32 {
        let base = s1_idx * self.s2_len;
        let prior_n = crate::mcts::ROOT_PAIR_PRIOR_N;
        let mut worst: Option<f32> = None;
        for j in 0..self.s2_len {
            let v = self.pair_visits[base + j].load(Ordering::Relaxed);
            if v == 0 {
                continue;
            }
            let s = self.pair_scores[base + j].load(Ordering::Relaxed) as f32 / SCORE_SCALE;
            let shrunk = (s + prior_n * fallback_mean) / (v as f32 + prior_n);
            worst = Some(match worst {
                Some(cur) => cur.min(shrunk),
                None => shrunk,
            });
        }
        worst.unwrap_or(fallback_mean)
    }

    fn best_counter_s2_ucb(&self, s1_idx: usize, parent_s1_visits: u32) -> usize {
        let base = s1_idx * self.s2_len;
        let c = crate::mcts::ucb_exploration_c();
        let pv = parent_s1_visits.max(1);
        let mut best_idx = 0;
        let mut best_val = f32::MIN;
        for j in 0..self.s2_len {
            let v = self.pair_visits[base + j].load(Ordering::Relaxed);
            let s = self.pair_scores[base + j].load(Ordering::Relaxed) as f32 / SCORE_SCALE;
            let s2_total = (v as f32 - s).max(0.0);
            let val = crate::mcts::ucb1_with_c(s2_total, v, pv, c);
            if val > best_val {
                best_val = val;
                best_idx = j;
            }
        }
        best_idx
    }
}

pub struct Node {
    root: bool,
    instructions: StateInstructions,
    depth: u8,
    times_visited: AtomicU32,
    virtual_losses: AtomicI8,
    options: OnceLock<SharedNodeOptions>,
}

impl Node {
    fn new_root(s1_options: Vec<MoveChoice>, s2_options: Vec<MoveChoice>) -> Arc<Self> {
        let node = Arc::new(Self {
            root: true,
            instructions: StateInstructions::default(),
            depth: 0,
            times_visited: AtomicU32::new(0),
            virtual_losses: AtomicI8::new(0),
            options: OnceLock::new(),
        });
        let _ = node
            .options
            .set(SharedNodeOptions::new(s1_options, s2_options));
        node
    }

    fn new_child(instructions: StateInstructions, depth: u8) -> Self {
        Self {
            root: false,
            instructions,
            depth,
            times_visited: AtomicU32::new(0),
            virtual_losses: AtomicI8::new(0),
            options: OnceLock::new(),
        }
    }

    fn as_key(&self) -> usize {
        self as *const Node as usize
    }

    fn ensure_options(&self, state: &State) -> &SharedNodeOptions {
        self.options.get_or_init(|| {
            let (s1, s2) = state.get_all_options();
            SharedNodeOptions::new(s1, s2)
        })
    }

    fn select_move_pair<R: Rng + ?Sized>(
        &self,
        state: &State,
        rng: &mut R,
        opp_stay_floor: f32,
        minimax_alpha: f32,
        gamma_eff: f32,
        root_pairs: Option<&SharedRootPairMatrix>,
        s1_priors: &[f32],
        s2_priors: &[f32],
        s1_puct_c: f32,
        s2_puct_c: f32,
        root_s1_guards: Option<&crate::mcts::RootS1Guards>,
    ) -> (usize, usize) {
        let options = self.ensure_options(state);
        let parent_visits = self
            .times_visited
            .load(Ordering::Acquire)
            .saturating_add(self.virtual_losses.load(Ordering::Acquire).max(0) as u32)
            .max(1);
        let (s2_sw_share, s2_heal_punish_avg) = if self.root {
            root_s1_guards
                .filter(|g| g.active)
                .map(|g| {
                    let mut total: u32 = 0;
                    let mut sw_v: u32 = 0;
                    let mut punish_sum: f32 = 0.0;
                    for (j, n) in options.s2.iter().enumerate() {
                        let v = n.visits.load(Ordering::Acquire);
                        total = total.saturating_add(v);
                        if g.s2_is_switch.get(j).copied().unwrap_or(false) {
                            sw_v = sw_v.saturating_add(v);
                        }
                        punish_sum += (v as f32) * g.s2_heal_punish.get(j).copied().unwrap_or(0.0);
                    }
                    if total >= 16 {
                        (sw_v as f32 / total as f32, punish_sum / total as f32)
                    } else {
                        (1.0, 0.0)
                    }
                })
                .unwrap_or((1.0, 0.0))
        } else {
            (1.0, 0.0)
        };
        let s1_guard_pen = |i: usize| -> f32 {
            if self.root {
                root_s1_guards
                    .map(|g| crate::mcts::root_s1_guard_penalty(g, i, s2_sw_share, s2_heal_punish_avg))
                    .unwrap_or(0.0)
            } else {
                0.0
            }
        };
        if let (true, Some(rp)) = (self.root, root_pairs) {
            let total_pairs = rp.s1_len * rp.s2_len;
            let warmup_cap = (total_pairs as u32).saturating_mul(crate::mcts::ROOT_PAIR_WARMUP_VISITS);
            if minimax_alpha > 0.0 && total_pairs > 0 {
                let w = rp.warmup_counter.load(Ordering::Relaxed);
                if w < warmup_cap {
                    let ticket = rp.warmup_counter.fetch_add(1, Ordering::Relaxed);
                    if ticket < warmup_cap {
                        let idx = (ticket as usize) % total_pairs;
                        return (idx / rp.s2_len, idx % rp.s2_len);
                    }
                }
                let best_mean = options
                    .s1
                    .iter()
                    .filter_map(|n| {
                        let v = n.visits.load(Ordering::Acquire);
                        if v == 0 {
                            None
                        } else {
                            Some(n.total_score_f32() / v as f32)
                        }
                    })
                    .fold(None::<f32>, |acc, v| Some(acc.map_or(v, |c| c.max(v))))
                    .unwrap_or(0.5);
                let best_mean_prob = crate::mcts::inv_cara_utility(best_mean, gamma_eff);
                let alpha_eff = crate::mcts::effective_minimax_alpha(minimax_alpha, best_mean_prob);
                let c = crate::mcts::ucb_exploration_c();
                let mut chosen_s1 = 0;
                let mut best_ucb = f32::MIN;
                for (i, node) in options.s1.iter().enumerate() {
                    let v = node.visits.load(Ordering::Acquire);
                    let val = if v == 0 {
                        f32::INFINITY
                    } else {
                        let mean = node.total_score_f32() / v as f32;
                        let worst = rp.worst_s1_score(i, mean);
                        let blended = (1.0 - alpha_eff) * mean + alpha_eff * worst;
                        blended + c * ((parent_visits as f32).ln().max(0.0) / v as f32).sqrt()
                            + crate::mcts::root_prior_bonus(
                                s1_priors.get(i).copied().unwrap_or(0.0),
                                v,
                                parent_visits,
                                s1_puct_c,
                                false,
                            )
                            - s1_guard_pen(i)
                    };
                    if val > best_ucb {
                        best_ucb = val;
                        chosen_s1 = i;
                    }
                }
                let s1_v = options.s1[chosen_s1].visits.load(Ordering::Acquire).max(1);
                let chosen_s2 = if rng.random::<f32>() < crate::mcts::ROOT_S2_COUNTER_PROB {
                    rp.best_counter_s2_ucb(chosen_s1, s1_v)
                } else if opp_stay_floor > 0.0
                    && options
                        .s2
                        .iter()
                        .any(|n| matches!(n.move_choice, MoveChoice::Switch(_)))
                    && rng.random::<f32>() < opp_stay_floor
                {
                    self.maximize_ucb_for_side_stay_only_with_puct(&options.s2, parent_visits, s2_priors, s2_puct_c, true)
                        .unwrap_or_else(|| self.maximize_ucb_for_side_with_puct(&options.s2, parent_visits, s2_priors, s2_puct_c, true))
                } else {
                    self.maximize_ucb_for_side_with_puct(&options.s2, parent_visits, s2_priors, s2_puct_c, true)
                };
                return (chosen_s1, chosen_s2);
            }
        }
        let s1_index = if self.root && root_s1_guards.is_some_and(|g| g.active) {
            let mut choice = 0;
            let mut best = f32::MIN;
            for (i, node) in options.s1.iter().enumerate() {
                let v = node.visits.load(Ordering::Acquire);
                let val = node.ucb1(parent_visits)
                    + crate::mcts::root_prior_bonus(
                        s1_priors.get(i).copied().unwrap_or(0.0),
                        v,
                        parent_visits,
                        s1_puct_c,
                        false,
                    )
                    - s1_guard_pen(i);
                if val > best {
                    best = val;
                    choice = i;
                }
            }
            choice
        } else {
            self.maximize_ucb_for_side_with_puct(&options.s1, parent_visits, s1_priors, s1_puct_c, false)
        };
        let s2_index = if self.root
            && opp_stay_floor > 0.0
            && options
                .s2
                .iter()
                .any(|n| matches!(n.move_choice, MoveChoice::Switch(_)))
            && rng.random::<f32>() < opp_stay_floor
        {
            self.maximize_ucb_for_side_stay_only_with_puct(&options.s2, parent_visits, s2_priors, s2_puct_c, true)
                .unwrap_or_else(|| self.maximize_ucb_for_side_with_puct(&options.s2, parent_visits, s2_priors, s2_puct_c, true))
        } else {
            self.maximize_ucb_for_side_with_puct(&options.s2, parent_visits, s2_priors, s2_puct_c, true)
        };
        (s1_index, s2_index)
    }

    fn selection<R: Rng + ?Sized>(
        root: &Arc<Node>,
        state: &mut State,
        rng: &mut R,
        children: &ChildMap,
        path: &mut Vec<PathStep>,
        opp_stay_floor: f32,
        minimax_alpha: f32,
        gamma_eff: f32,
        root_pairs: Option<&SharedRootPairMatrix>,
        s1_priors: &[f32],
        s2_priors: &[f32],
        s1_puct_c: f32,
        s2_puct_c: f32,
        root_s1_guards: Option<&crate::mcts::RootS1Guards>,
    ) -> (*const Node, usize, usize) {
        // raw pointers walk both the root (a standalone Arc<Node>) and children
        // (Nodes living inside a branch's Arc<[Node]>) uniformly. every node is
        // owned by children/root for the whole search, so the pointers stay
        // valid
        let mut current: *const Node = Arc::as_ptr(root);
        loop {
            let node = unsafe { &*current };
            let (s1_index, s2_index) = if node.root {
                node.select_move_pair(
                    state,
                    rng,
                    opp_stay_floor,
                    minimax_alpha,
                    gamma_eff,
                    root_pairs,
                    s1_priors,
                    s2_priors,
                    s1_puct_c,
                    s2_puct_c,
                    root_s1_guards,
                )
            } else {
                node.select_move_pair(state, rng, 0.0, 0.0, gamma_eff, None, &[], &[], 0.0, 0.0, None)
            };
            let options = node.options.get().expect("options set during selection");

            let key = (node.as_key(), s1_index, s2_index);
            match children.get(&key) {
                Some(branch) => {
                    let child = branch.sample(rng);

                    // drop the DashMap ref before mutating state to avoid
                    // holding the lock any longer than necessary. the sampled
                    // node stays alive via the branch's Arc<[Node]> in the
                    // ChildMap
                    drop(branch);

                    let child_ref = unsafe { &*child };
                    options.s1[s1_index].add_virtual_loss();
                    options.s2[s2_index].add_virtual_loss();
                    child_ref.virtual_losses.fetch_add(1, Ordering::AcqRel);
                    state.apply_instructions(&child_ref.instructions.instruction_list);
                    path.push(PathStep {
                        parent: current,
                        child,
                        s1_index,
                        s2_index,
                    });
                    current = child;
                }
                None => {
                    // this is the leaf, stop selection
                    return (current, s1_index, s2_index);
                }
            }
        }
    }

    fn maximize_ucb_for_side(&self, side_options: &[MoveNode], parent_visits: u32) -> usize {
        self.maximize_ucb_for_side_with_priors(side_options, parent_visits, &[])
    }

    fn maximize_ucb_for_side_with_priors(
        &self,
        side_options: &[MoveNode],
        parent_visits: u32,
        priors: &[f32],
    ) -> usize {
        self.maximize_ucb_for_side_with_puct(side_options, parent_visits, priors, 0.0, true)
    }

    fn maximize_ucb_for_side_with_puct(
        &self,
        side_options: &[MoveNode],
        parent_visits: u32,
        priors: &[f32],
        puct_c: f32,
        legacy_s2: bool,
    ) -> usize {
        let mut choice = 0;
        let mut best_ucb1 = f32::MIN;
        for (index, node) in side_options.iter().enumerate() {
            let p = if self.root { priors.get(index).copied().unwrap_or(0.0) } else { 0.0 };
            let v = node.visits.load(Ordering::Acquire);
            let this_ucb1 = node.ucb1(parent_visits)
                + crate::mcts::root_prior_bonus(p, v, parent_visits, puct_c, legacy_s2);
            if this_ucb1 > best_ucb1 {
                best_ucb1 = this_ucb1;
                choice = index;
            }
        }
        choice
    }

    fn maximize_ucb_for_side_stay_only(
        &self,
        side_options: &[MoveNode],
        parent_visits: u32,
    ) -> Option<usize> {
        self.maximize_ucb_for_side_stay_only_with_priors(side_options, parent_visits, &[])
    }

    fn maximize_ucb_for_side_stay_only_with_priors(
        &self,
        side_options: &[MoveNode],
        parent_visits: u32,
        priors: &[f32],
    ) -> Option<usize> {
        self.maximize_ucb_for_side_stay_only_with_puct(side_options, parent_visits, priors, 0.0, true)
    }

    fn maximize_ucb_for_side_stay_only_with_puct(
        &self,
        side_options: &[MoveNode],
        parent_visits: u32,
        priors: &[f32],
        puct_c: f32,
        legacy_s2: bool,
    ) -> Option<usize> {
        let mut choice: Option<usize> = None;
        let mut best_ucb1 = f32::MIN;
        for (index, node) in side_options.iter().enumerate() {
            if !crate::mcts::is_stay_in_move(&node.move_choice) {
                continue;
            }
            let p = if self.root { priors.get(index).copied().unwrap_or(0.0) } else { 0.0 };
            let v = node.visits.load(Ordering::Acquire);
            let this_ucb1 = node.ucb1(parent_visits)
                + crate::mcts::root_prior_bonus(p, v, parent_visits, puct_c, legacy_s2);
            if choice.is_none() || this_ucb1 > best_ucb1 {
                best_ucb1 = this_ucb1;
                choice = Some(index);
            }
        }
        choice
    }

    /// looks up or creates the child branch for `(s1_index, s2_index)` and
    /// returns one sampled child, applying virtual loss bookkeeping.  Returns
    /// `None` when the node should not be expanded (battle over, both-None).
    fn expand<R: Rng + ?Sized>(
        &self,
        state: &mut State,
        s1_index: usize,
        s2_index: usize,
        rng: &mut R,
        children: &ChildMap,
    ) -> Option<*const Node> {
        let options = self
            .options
            .get()
            .expect("options initialised before expand");
        if (state.battle_is_over() != 0.0 && !self.root)
            || options.s1.is_empty()
            || options.s2.is_empty()
        {
            return None;
        }
        let s1_move = &options.s1[s1_index].move_choice;
        let s2_move = &options.s2[s2_index].move_choice;
        if s1_move == &MoveChoice::None && s2_move == &MoveChoice::None {
            return None;
        }

        let should_branch_on_damage = self.depth < MCTS_DAMAGE_BRANCH_DEPTH;
        let instructions =
            generate_instructions_from_move_pair(state, s1_move, s2_move, should_branch_on_damage);

        let mut total_weight = 0.0f32;
        let nodes = instructions
            .into_iter()
            .map(|instr| {
                total_weight += instr.percentage.max(0.0);
                Node::new_child(instr, self.depth.saturating_add(1))
            })
            .collect::<Arc<[Node]>>();
        let branch = SharedBranch {
            nodes,
            total_weight,
        };

        let key = (self.as_key(), s1_index, s2_index);
        // entry() on DashMap is atomic per-shard: only one thread will
        // construct the branch; all others get the winner's branch.
        let branch_ref = children.entry(key).or_insert(branch);

        Some(branch_ref.sample(rng))
    }

    fn rollout(&self, state: &State, root_eval: f32) -> f32 {
        let battle_is_over = state.battle_is_over();
        if battle_is_over == 0.0 {
            let blended = crate::mcts::blend_rollout_eval(
                evaluate(state),
                root_eval,
                crate::mcts::eval_abs_weight(),
            );
            sigmoid(blended)
        } else if battle_is_over == -1.0 {
            0.0
        } else {
            battle_is_over
        }
    }

    // walk `path` in reverse, updating visit counts and scores,
    // removes virtual losses, and reverse-applying instructions to restore `state` to how it
    // was in the root
    fn backpropagate(
        path: &[PathStep],
        leaf: &Node,
        score: f32,
        gamma_eff: f32,
        state: &mut State,
        root_pairs: Option<&SharedRootPairMatrix>,
    ) {
        leaf.times_visited.fetch_add(1, Ordering::AcqRel);
        let s1_score = crate::mcts::cara_utility(score, gamma_eff);
        let s2_score = 1.0 - score;

        for step in path.iter().rev() {
            let (parent, child) = unsafe { (&*step.parent, &*step.child) };
            let options = parent.options.get().expect("path parent has options");
            options.s1[step.s1_index].add_result(s1_score);
            options.s1[step.s1_index].remove_virtual_loss();
            options.s2[step.s2_index].add_result(s2_score);
            options.s2[step.s2_index].remove_virtual_loss();
            if parent.root {
                if let Some(rp) = root_pairs {
                    rp.record(step.s1_index, step.s2_index, s1_score);
                }
            }
            parent.times_visited.fetch_add(1, Ordering::AcqRel);
            child.virtual_losses.fetch_sub(1, Ordering::AcqRel);
            state.reverse_instructions(&child.instructions.instruction_list);
        }
    }
}

fn mcts_iteration<R: Rng + ?Sized>(
    root: &Arc<Node>,
    state: &mut State,
    root_eval: f32,
    rng: &mut R,
    children: &ChildMap,
    path: &mut Vec<PathStep>,
    opp_stay_floor: f32,
    minimax_alpha: f32,
    gamma_eff: f32,
    root_pairs: Option<&SharedRootPairMatrix>,
    s1_priors: &[f32],
    s2_priors: &[f32],
    s1_puct_c: f32,
    s2_puct_c: f32,
    root_s1_guards: Option<&crate::mcts::RootS1Guards>,
) {
    path.clear();

    let (leaf, s1_index, s2_index) = Node::selection(
        root,
        state,
        rng,
        children,
        path,
        opp_stay_floor,
        minimax_alpha,
        gamma_eff,
        root_pairs,
        s1_priors,
        s2_priors,
        s1_puct_c,
        s2_puct_c,
        root_s1_guards,
    );
    let leaf = unsafe { &*leaf };

    let options = leaf.options.get().expect("options set during selection");
    options.s1[s1_index].add_virtual_loss();
    options.s2[s2_index].add_virtual_loss();
    let expanded = leaf.expand(state, s1_index, s2_index, rng, children);
    match expanded {
        Some(child) => {
            let child = unsafe { &*child };
            child.virtual_losses.fetch_add(1, Ordering::AcqRel);
            state.apply_instructions(&child.instructions.instruction_list);
            path.push(PathStep {
                parent: leaf,
                child,
                s1_index,
                s2_index,
            });

            let score = child.rollout(state, root_eval);

            Node::backpropagate(path, child, score, gamma_eff, state, root_pairs);
        }

        // if expansion returns None,
        // the battle is either over or both sides have no valid moves
        // so no child is added to the tree
        // we do a rollout on the leaf and backpropagate without adding a child to the tree
        None => {
            // remove the virtual loss we added before expansion, since we're not actually expanding
            options.s1[s1_index].remove_virtual_loss();
            options.s2[s2_index].remove_virtual_loss();

            let score = leaf.rollout(state, root_eval);

            Node::backpropagate(path, leaf, score, gamma_eff, state, root_pairs);
        }
    }
}

enum SearchLimit {
    Time,
    Iterations(u32),
}

fn run_mcts_loop(
    root: &Arc<Node>,
    root_eval: f32,
    children: Arc<ChildMap>,
    worker_state: &mut State,
    started_iterations: Arc<AtomicU32>,
    deadline: Instant,
    search_limit: SearchLimit,
    opp_stay_floor: f32,
    minimax_alpha: f32,
    gamma_eff: f32,
    root_pairs: Option<Arc<SharedRootPairMatrix>>,
    s1_priors: &[f32],
    s2_priors: &[f32],
    s1_puct_c: f32,
    s2_puct_c: f32,
    root_s1_guards: Option<&crate::mcts::RootS1Guards>,
) {
    let mut rng = rng();
    let mut path = Vec::with_capacity(16);
    let mut current_iterations = started_iterations.load(Ordering::Acquire);
    let rp_ref = root_pairs.as_deref();
    loop {
        for _ in 0..1000 {
            mcts_iteration(
                &root,
                worker_state,
                root_eval,
                &mut rng,
                &children,
                &mut path,
                opp_stay_floor,
                minimax_alpha,
                gamma_eff,
                rp_ref,
                s1_priors,
                s2_priors,
                s1_puct_c,
                s2_puct_c,
                root_s1_guards,
            );
            current_iterations = started_iterations.fetch_add(1, Ordering::AcqRel);
        }
        if current_iterations >= MCTS_MAX_ITERATIONS_PER_TREE {
            break;
        }
        match search_limit {
            SearchLimit::Time => {
                if Instant::now() >= deadline {
                    break;
                }
            }
            SearchLimit::Iterations(max_iterations) => {
                if current_iterations >= max_iterations {
                    break;
                }
            }
        }
    }
}

pub fn perform_mcts_shared_tree(
    state: &mut State,
    side_one_options: Vec<MoveChoice>,
    side_two_options: Vec<MoveChoice>,
    max_time: Duration,
    max_iterations: u32,
    worker_count: usize,
) -> MctsResult {
    perform_mcts_shared_tree_with_stay_floor(
        state,
        side_one_options,
        side_two_options,
        max_time,
        max_iterations,
        worker_count,
        0.0,
    )
}

pub fn perform_mcts_shared_tree_with_stay_floor(
    state: &mut State,
    side_one_options: Vec<MoveChoice>,
    side_two_options: Vec<MoveChoice>,
    max_time: Duration,
    max_iterations: u32,
    worker_count: usize,
    opp_stay_floor: f32,
) -> MctsResult {
    perform_mcts_shared_tree_with_options(
        state,
        side_one_options,
        side_two_options,
        max_time,
        max_iterations,
        worker_count,
        opp_stay_floor,
        crate::mcts::root_minimax_alpha(),
    )
}

pub fn perform_mcts_shared_tree_with_options(
    state: &mut State,
    side_one_options: Vec<MoveChoice>,
    side_two_options: Vec<MoveChoice>,
    max_time: Duration,
    max_iterations: u32,
    worker_count: usize,
    opp_stay_floor: f32,
    minimax_alpha: f32,
) -> MctsResult {
    perform_mcts_shared_tree_with_priors(
        state,
        side_one_options,
        side_two_options,
        max_time,
        max_iterations,
        worker_count,
        opp_stay_floor,
        minimax_alpha,
        &[],
    )
}

pub fn perform_mcts_shared_tree_with_priors(
    state: &mut State,
    side_one_options: Vec<MoveChoice>,
    side_two_options: Vec<MoveChoice>,
    max_time: Duration,
    max_iterations: u32,
    worker_count: usize,
    opp_stay_floor: f32,
    minimax_alpha: f32,
    opp_move_priors: &[(String, f32)],
) -> MctsResult {
    perform_mcts_shared_tree_with_side_priors(
        state,
        side_one_options,
        side_two_options,
        max_time,
        max_iterations,
        worker_count,
        opp_stay_floor,
        minimax_alpha,
        &[],
        opp_move_priors,
        crate::mcts::root_s1_prior_c(),
        crate::mcts::root_s2_prior_c(),
    )
}

pub fn perform_mcts_shared_tree_with_side_priors(
    state: &mut State,
    side_one_options: Vec<MoveChoice>,
    side_two_options: Vec<MoveChoice>,
    max_time: Duration,
    max_iterations: u32,
    worker_count: usize,
    opp_stay_floor: f32,
    minimax_alpha: f32,
    our_move_priors: &[(String, f32)],
    opp_move_priors: &[(String, f32)],
    s1_puct_c: f32,
    s2_puct_c: f32,
) -> MctsResult {
    let opp_stay_floor = crate::mcts::sanitize_opp_stay_floor(opp_stay_floor);
    let minimax_alpha = crate::mcts::sanitize_root_minimax_alpha(minimax_alpha);
    let opp_can_switch = side_two_options
        .iter()
        .any(|mc| matches!(mc, MoveChoice::Switch(_)));
    let side_one_options =
        crate::mcts::filter_root_noop_moves(state, side_one_options, opp_can_switch);
    let s1_priors = Arc::new(crate::mcts::align_side_move_priors(
        &state.side_one,
        &side_one_options,
        our_move_priors,
    ));
    let s2_priors = Arc::new(crate::mcts::align_side_move_priors(
        &state.side_two,
        &side_two_options,
        opp_move_priors,
    ));
    let root_s1_guards = Arc::new(crate::mcts::build_root_s1_guards(
        state,
        &side_one_options,
        &side_two_options,
    ));
    let s1_len = side_one_options.len();
    let s2_len = side_two_options.len();
    let root_pairs = if minimax_alpha > 0.0 && s1_len > 1 && s2_len > 1 {
        Some(Arc::new(SharedRootPairMatrix::new(s1_len, s2_len)))
    } else {
        None
    };
    let root_eval = evaluate(state);
    let root_v = sigmoid(root_eval);
    let gamma_eff = crate::mcts::effective_risk_gamma(crate::mcts::risk_gamma(), root_v);
    let deadline = Instant::now() + max_time;
    let root = Node::new_root(side_one_options, side_two_options);
    let started_iterations = Arc::new(AtomicU32::new(0));

    // global map shared by all threads.
    let children: Arc<ChildMap> = Arc::new(DashMap::with_capacity(1 << 16));

    thread::scope(|scope| {
        for _ in 0..worker_count {
            let root = root.clone();
            let started_iterations = started_iterations.clone();
            let children = children.clone();
            let root_pairs = root_pairs.clone();
            let s1_priors = s1_priors.clone();
            let s2_priors = s2_priors.clone();
            let root_s1_guards = root_s1_guards.clone();
            let mut worker_state = state.clone();
            let search_limit = if max_iterations > 0 {
                SearchLimit::Iterations(max_iterations)
            } else {
                SearchLimit::Time
            };
            scope.spawn(move || {
                run_mcts_loop(
                    &root,
                    root_eval,
                    children,
                    &mut worker_state,
                    started_iterations,
                    deadline,
                    search_limit,
                    opp_stay_floor,
                    minimax_alpha,
                    gamma_eff,
                    root_pairs,
                    &s1_priors,
                    &s2_priors,
                    s1_puct_c,
                    s2_puct_c,
                    Some(&root_s1_guards),
                );
            });
        }
    });

    let options = root.options.get().expect("root options initialized");
    MctsResult {
        s1: options
            .s1
            .iter()
            .map(|v| {
                let visits = v.visits.load(Ordering::Acquire);
                let raw_total = v.total_score_f32();
                let total_score = if gamma_eff > 1e-4 && visits > 0 {
                    let mean_u = raw_total / visits as f32;
                    crate::mcts::inv_cara_utility(mean_u, gamma_eff) * visits as f32
                } else {
                    raw_total
                };
                MctsSideResult {
                    move_choice: v.move_choice,
                    total_score,
                    visits,
                }
            })
            .collect(),
        s2: options
            .s2
            .iter()
            .map(|v| MctsSideResult {
                move_choice: v.move_choice,
                total_score: v.total_score_f32(),
                visits: v.visits.load(Ordering::Acquire),
            })
            .collect(),
        iteration_count: root.times_visited.load(Ordering::Acquire),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maximize_ucb_breaks_ties_by_first_index() {
        use crate::state::{PokemonIndex, PokemonMoveIndex};

        let s1 = vec![
            MoveChoice::Move(PokemonMoveIndex::M0),
            MoveChoice::Move(PokemonMoveIndex::M1),
            MoveChoice::Switch(PokemonIndex::P1),
        ];
        let s2 = vec![
            MoveChoice::Switch(PokemonIndex::P1),
            MoveChoice::Move(PokemonMoveIndex::M0),
            MoveChoice::Move(PokemonMoveIndex::M1),
        ];
        let root = Node::new_root(s1, s2);
        let opts = root.options.get().unwrap();

        // All unvisited (f32::INFINITY tie): must match mcts.rs and pick index 0 (not Switch at end).
        assert_eq!(root.maximize_ucb_for_side(&opts.s1, 1), 0);

        // Stay-only skips leading Switch(P1) and picks first unvisited non-switch move (index 1).
        assert_eq!(root.maximize_ucb_for_side_stay_only(&opts.s2, 1), Some(1));

        // When all moves are switches, stay-only returns None.
        let switches_only = vec![
            MoveNode::new(MoveChoice::Switch(PokemonIndex::P1)),
            MoveNode::new(MoveChoice::Switch(PokemonIndex::P2)),
        ];
        assert_eq!(root.maximize_ucb_for_side_stay_only(&switches_only, 1), None);
    }
}
