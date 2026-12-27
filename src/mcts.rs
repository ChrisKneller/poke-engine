use crate::choices::{Choices, MoveCategory, MoveTarget};
use crate::engine::abilities::Abilities;
use crate::engine::damage_calc::type_effectiveness_modifier;
use crate::engine::evaluate::evaluate;
use crate::engine::generate_instructions::{
    generate_instructions_from_move_pair, get_effective_speed,
};
use crate::engine::items::Items;
use crate::engine::state::MoveChoice;
use crate::instruction::StateInstructions;
use crate::state::{PokemonStatus, PokemonType, SideReference, State};
use rand::prelude::*;
use rand::rng;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

#[cfg(target_arch = "wasm32")]
use web_time::Instant;

#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;

fn sigmoid(x: f32) -> f32 {
    // Tuned so that ~200 points is very close to 1.0
    1.0 / (1.0 + (-0.0125 * x).exp())
}

pub(crate) fn ucb_exploration_c() -> f32 {
    static C: OnceLock<f32> = OnceLock::new();
    *C.get_or_init(|| {
        std::env::var("POKE_ENGINE_UCB_C")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.1, 5.0))
            .unwrap_or(std::f32::consts::SQRT_2)
    })
}

pub(crate) fn eval_abs_weight() -> f32 {
    static W: OnceLock<f32> = OnceLock::new();
    *W.get_or_init(|| {
        std::env::var("POKE_ENGINE_EVAL_ABS_WEIGHT")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
            .unwrap_or(0.0)
    })
}

pub(crate) fn is_stay_in_move(mc: &MoveChoice) -> bool {
    !matches!(mc, MoveChoice::Switch(_) | MoveChoice::None)
}

pub(crate) fn sanitize_opp_stay_floor(opp_stay_floor: f32) -> f32 {
    if opp_stay_floor.is_nan() {
        0.0
    } else {
        opp_stay_floor.clamp(0.0, 0.95)
    }
}

pub(crate) fn align_side_move_priors(
    side: &crate::state::Side,
    options: &[MoveChoice],
    priors: &[(String, f32)],
) -> Vec<f32> {
    if priors.is_empty() || options.is_empty() {
        return Vec::new();
    }
    let mut aligned = vec![0.0_f32; options.len()];
    let mut sum = 0.0_f32;
    for (raw, p) in priors {
        if !p.is_finite() || *p <= 0.0 {
            continue;
        }
        let key = raw.trim().strip_prefix("switch ").unwrap_or(raw.trim());
        if let Some(mc) = MoveChoice::from_string(key, side) {
            if let Some(idx) = options.iter().position(|opt| *opt == mc) {
                let w = p.clamp(0.0, 1.0);
                aligned[idx] += w;
                sum += w;
            }
        }
    }
    if sum > 1.0 {
        for v in &mut aligned {
            *v /= sum;
        }
    }
    if sum > 0.0 { aligned } else { Vec::new() }
}

pub(crate) fn align_opp_move_priors(
    state: &State,
    s2_options: &[MoveChoice],
    priors: &[(String, f32)],
) -> Vec<f32> {
    align_side_move_priors(&state.side_two, s2_options, priors)
}

pub fn root_s1_prior_c() -> f32 {
    static C: OnceLock<f32> = OnceLock::new();
    *C.get_or_init(|| {
        std::env::var("POKE_ENGINE_ROOT_S1_PRIOR_C")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 2.0))
            .unwrap_or(0.0)
    })
}

pub fn root_s2_prior_c() -> f32 {
    static C: OnceLock<f32> = OnceLock::new();
    *C.get_or_init(|| {
        std::env::var("POKE_ENGINE_ROOT_S2_PRIOR_C")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 2.0))
            .unwrap_or(0.0)
    })
}

#[inline]
pub(crate) fn opp_prior_bonus(prior: f32, visits: u32) -> f32 {
    if prior > 0.0 {
        0.35 * prior / (1.0 + (visits as f32) / 40.0)
    } else {
        0.0
    }
}

#[inline]
pub(crate) fn root_prior_bonus(
    prior: f32,
    visits: u32,
    parent_visits: u32,
    puct_c: f32,
    legacy_s2: bool,
) -> f32 {
    if prior <= 0.0 {
        return 0.0;
    }
    if puct_c > 0.0 {
        puct_c * prior * (parent_visits.max(1) as f32).sqrt() / (1.0 + visits as f32)
    } else if legacy_s2 {
        opp_prior_bonus(prior, visits)
    } else {
        0.0
    }
}

pub(crate) fn blend_rollout_eval(eval: f32, root_eval: f32, abs_weight: f32) -> f32 {
    let delta = eval - root_eval;
    if abs_weight == 0.0 {
        delta
    } else {
        (1.0 - abs_weight) * delta + abs_weight * eval
    }
}

pub(crate) const ROOT_PAIR_WARMUP_VISITS: u32 = 12;
pub(crate) const ROOT_PAIR_PRIOR_N: f32 = 8.0;
pub(crate) const ROOT_S2_COUNTER_PROB: f32 = 0.20;

pub fn root_minimax_alpha() -> f32 {
    static A: OnceLock<f32> = OnceLock::new();
    *A.get_or_init(|| {
        std::env::var("POKE_ENGINE_ROOT_MINIMAX_ALPHA")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 0.50))
            .unwrap_or(0.0)
    })
}

pub(crate) fn sanitize_root_minimax_alpha(alpha: f32) -> f32 {
    if alpha.is_nan() || !alpha.is_finite() {
        0.0
    } else {
        alpha.clamp(0.0, 0.50)
    }
}

pub(crate) fn effective_minimax_alpha(base_alpha: f32, best_mean: f32) -> f32 {
    let taper = ((best_mean - 0.25) / 0.35).clamp(0.25, 1.25);
    (base_alpha * taper).clamp(0.0, 0.625)
}

pub(crate) fn risk_gamma() -> f32 {
    static G: OnceLock<f32> = OnceLock::new();
    *G.get_or_init(|| {
        std::env::var("POKE_ENGINE_RISK_GAMMA")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 6.0))
            .unwrap_or(0.0)
    })
}

pub(crate) fn sanitize_risk_gamma(gamma: f32) -> f32 {
    if gamma.is_nan() || !gamma.is_finite() {
        0.0
    } else {
        gamma.clamp(0.0, 6.0)
    }
}

pub(crate) fn effective_risk_gamma(base_gamma: f32, root_v: f32) -> f32 {
    let g = sanitize_risk_gamma(base_gamma);
    if g <= 0.0 {
        return 0.0;
    }
    let taper = ((root_v - 0.30) / 0.20).clamp(0.0, 1.0);
    (g * taper).clamp(0.0, 6.0)
}

pub(crate) fn cara_utility(v: f32, gamma: f32) -> f32 {
    let vc = v.clamp(0.0, 1.0);
    if gamma <= 1e-4 {
        return vc;
    }
    let denom = 1.0 - (-gamma).exp();
    if denom <= 1e-6 {
        return vc;
    }
    ((1.0 - (-gamma * vc).exp()) / denom).clamp(0.0, 1.0)
}

pub(crate) fn inv_cara_utility(u: f32, gamma: f32) -> f32 {
    let uc = u.clamp(0.0, 1.0);
    if gamma <= 1e-4 {
        return uc;
    }
    let denom = 1.0 - (-gamma).exp();
    let inner = (1.0 - uc * denom).max(1e-7);
    (-inner.ln() / gamma).clamp(0.0, 1.0)
}

pub(crate) fn ucb1_with_c(total_score: f32, visits: u32, parent_visits: u32, c: f32) -> f32 {
    if visits == 0 {
        return f32::INFINITY;
    }
    (total_score / visits as f32) + c * ((parent_visits as f32).ln().max(0.0) / visits as f32).sqrt()
}

pub struct RootPairMatrix {
    pub s1_len: usize,
    pub s2_len: usize,
    pub total_scores: Vec<f32>,
    pub visits: Vec<u32>,
}

impl RootPairMatrix {
    pub(crate) fn new(s1_len: usize, s2_len: usize) -> Self {
        let len = s1_len * s2_len;
        Self {
            s1_len,
            s2_len,
            total_scores: vec![0.0; len],
            visits: vec![0; len],
        }
    }

    pub(crate) fn record(&mut self, s1_idx: usize, s2_idx: usize, score: f32) {
        if s1_idx < self.s1_len && s2_idx < self.s2_len {
            let idx = s1_idx * self.s2_len + s2_idx;
            self.total_scores[idx] += score;
            self.visits[idx] += 1;
        }
    }

    pub(crate) fn worst_s1_score(&self, s1_idx: usize, fallback_mean: f32) -> f32 {
        let base = s1_idx * self.s2_len;
        let mut worst: Option<f32> = None;
        for j in 0..self.s2_len {
            let v = self.visits[base + j];
            if v == 0 {
                continue;
            }
            let shrunk = (self.total_scores[base + j] + ROOT_PAIR_PRIOR_N * fallback_mean)
                / (v as f32 + ROOT_PAIR_PRIOR_N);
            worst = Some(match worst {
                Some(cur) => cur.min(shrunk),
                None => shrunk,
            });
        }
        worst.unwrap_or(fallback_mean)
    }

    pub(crate) fn best_counter_s2_ucb(&self, s1_idx: usize, parent_s1_visits: u32) -> usize {
        let base = s1_idx * self.s2_len;
        let c = ucb_exploration_c();
        let pv = parent_s1_visits.max(1);
        let mut best_idx = 0;
        let mut best_val = f32::MIN;
        for j in 0..self.s2_len {
            let v = self.visits[base + j];
            let s2_total = (v as f32 - self.total_scores[base + j]).max(0.0);
            let val = ucb1_with_c(s2_total, v, pv, c);
            if val > best_val {
                best_val = val;
                best_idx = j;
            }
        }
        best_idx
    }
}

#[derive(Debug)]
pub struct Node {
    pub root: bool,
    pub parent: *mut Node,
    pub times_visited: u32,

    // represents the instructions & s1/s2 moves that led to this node from the parent
    pub instructions: StateInstructions,
    pub s1_choice: u8,
    pub s2_choice: u8,

    // represents the total score and number of visits for this node
    // de-coupled for s1 and s2
    pub s1_options: Option<Vec<MoveNode>>,
    pub s2_options: Option<Vec<MoveNode>>,
}

impl Node {
    fn new() -> Node {
        Node {
            root: false,
            parent: std::ptr::null_mut(),
            instructions: StateInstructions::default(),
            times_visited: 0,
            s1_choice: 0,
            s2_choice: 0,
            s1_options: None,
            s2_options: None,
        }
    }
    unsafe fn populate(&mut self, s1_options: Vec<MoveChoice>, s2_options: Vec<MoveChoice>) {
        let s1_options_vec: Vec<MoveNode> = s1_options
            .iter()
            .map(|x| MoveNode {
                move_choice: x.clone(),
                total_score: 0.0,
                visits: 0,
            })
            .collect();
        let s2_options_vec: Vec<MoveNode> = s2_options
            .iter()
            .map(|x| MoveNode {
                move_choice: x.clone(),
                total_score: 0.0,
                visits: 0,
            })
            .collect();

        self.s1_options = Some(s1_options_vec);
        self.s2_options = Some(s2_options_vec);
    }

    pub fn maximize_ucb_for_side(&self, side_map: &[MoveNode]) -> usize {
        self.maximize_ucb_for_side_with_priors(side_map, &[])
    }

    pub fn maximize_ucb_for_side_with_priors(&self, side_map: &[MoveNode], priors: &[f32]) -> usize {
        self.maximize_ucb_for_side_with_puct(side_map, priors, 0.0, true)
    }

    pub fn maximize_ucb_for_side_with_puct(
        &self,
        side_map: &[MoveNode],
        priors: &[f32],
        puct_c: f32,
        legacy_s2: bool,
    ) -> usize {
        let mut choice = 0;
        let mut best_ucb1 = f32::MIN;
        for (index, node) in side_map.iter().enumerate() {
            let p = if self.root { priors.get(index).copied().unwrap_or(0.0) } else { 0.0 };
            let this_ucb1 = node.ucb1(self.times_visited)
                + root_prior_bonus(p, node.visits, self.times_visited, puct_c, legacy_s2);
            if this_ucb1 > best_ucb1 {
                best_ucb1 = this_ucb1;
                choice = index;
            }
        }
        choice
    }

    pub fn maximize_ucb_for_side_stay_only(&self, side_map: &[MoveNode]) -> Option<usize> {
        self.maximize_ucb_for_side_stay_only_with_priors(side_map, &[])
    }

    pub fn maximize_ucb_for_side_stay_only_with_priors(
        &self,
        side_map: &[MoveNode],
        priors: &[f32],
    ) -> Option<usize> {
        self.maximize_ucb_for_side_stay_only_with_puct(side_map, priors, 0.0, true)
    }

    pub fn maximize_ucb_for_side_stay_only_with_puct(
        &self,
        side_map: &[MoveNode],
        priors: &[f32],
        puct_c: f32,
        legacy_s2: bool,
    ) -> Option<usize> {
        let mut choice: Option<usize> = None;
        let mut best_ucb1 = f32::MIN;
        for (index, node) in side_map.iter().enumerate() {
            if !is_stay_in_move(&node.move_choice) {
                continue;
            }
            let p = if self.root { priors.get(index).copied().unwrap_or(0.0) } else { 0.0 };
            let this_ucb1 = node.ucb1(self.times_visited)
                + root_prior_bonus(p, node.visits, self.times_visited, puct_c, legacy_s2);
            if choice.is_none() || this_ucb1 > best_ucb1 {
                best_ucb1 = this_ucb1;
                choice = Some(index);
            }
        }
        choice
    }

    pub unsafe fn selection(
        &mut self,
        state: &mut State,
        children: &mut HashMap<(usize, usize, usize), Box<[Node]>>,
        rng: &mut impl Rng,
        opp_stay_floor: f32,
        minimax_alpha: f32,
        gamma_eff: f32,
        root_pairs: Option<&RootPairMatrix>,
        s1_priors: &[f32],
        s2_priors: &[f32],
        s1_puct_c: f32,
        s2_puct_c: f32,
        root_s1_guards: Option<&RootS1Guards>,
    ) -> (*mut Node, usize, usize) {
        if self.s1_options.is_none() {
            let (s1_options, s2_options) = state.get_all_options();
            self.populate(s1_options, s2_options);
        }

        let s1_opts = self.s1_options.as_ref().unwrap();
        let s2_opts = self.s2_options.as_ref().unwrap();
        let (s2_sw_share, s2_heal_punish_avg) = if self.root {
            root_s1_guards
                .filter(|g| g.active)
                .map(|g| {
                    let mut total: u32 = 0;
                    let mut sw_v: u32 = 0;
                    let mut punish_sum: f32 = 0.0;
                    for (j, n) in s2_opts.iter().enumerate() {
                        total = total.saturating_add(n.visits);
                        if g.s2_is_switch.get(j).copied().unwrap_or(false) {
                            sw_v = sw_v.saturating_add(n.visits);
                        }
                        punish_sum +=
                            (n.visits as f32) * g.s2_heal_punish.get(j).copied().unwrap_or(0.0);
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
                    .map(|g| root_s1_guard_penalty(g, i, s2_sw_share, s2_heal_punish_avg))
                    .unwrap_or(0.0)
            } else {
                0.0
            }
        };
        let (s1_mc_index, s2_mc_index) = if let (true, Some(rp)) = (self.root, root_pairs) {
            let total_pairs = rp.s1_len * rp.s2_len;
            if minimax_alpha > 0.0
                && total_pairs > 0
                && self.times_visited < (total_pairs as u32).saturating_mul(ROOT_PAIR_WARMUP_VISITS)
            {
                let idx = (self.times_visited as usize) % total_pairs;
                (idx / rp.s2_len, idx % rp.s2_len)
            } else if minimax_alpha > 0.0 {
                let best_mean = s1_opts
                    .iter()
                    .filter(|n| n.visits > 0)
                    .map(|n| n.total_score / n.visits as f32)
                    .fold(None::<f32>, |acc, v| Some(acc.map_or(v, |c| c.max(v))))
                    .unwrap_or(0.5);
                let best_mean_prob = inv_cara_utility(best_mean, gamma_eff);
                let alpha_eff = effective_minimax_alpha(minimax_alpha, best_mean_prob);
                let c = ucb_exploration_c();
                let pv = self.times_visited.max(1);
                let mut chosen_s1 = 0;
                let mut best_ucb = f32::MIN;
                for (i, node) in s1_opts.iter().enumerate() {
                    let val = if node.visits == 0 {
                        f32::INFINITY
                    } else {
                        let mean = node.total_score / node.visits as f32;
                        let worst = rp.worst_s1_score(i, mean);
                        let blended = (1.0 - alpha_eff) * mean + alpha_eff * worst;
                        blended + c * ((pv as f32).ln().max(0.0) / node.visits as f32).sqrt()
                            + root_prior_bonus(
                                s1_priors.get(i).copied().unwrap_or(0.0),
                                node.visits,
                                pv,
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
                let chosen_s2 = if rng.random::<f32>() < ROOT_S2_COUNTER_PROB {
                    rp.best_counter_s2_ucb(chosen_s1, s1_opts[chosen_s1].visits.max(1))
                } else if opp_stay_floor > 0.0
                    && s2_opts
                        .iter()
                        .any(|n| matches!(n.move_choice, MoveChoice::Switch(_)))
                    && rng.random::<f32>() < opp_stay_floor
                {
                    self.maximize_ucb_for_side_stay_only_with_puct(s2_opts, s2_priors, s2_puct_c, true)
                        .unwrap_or_else(|| self.maximize_ucb_for_side_with_puct(s2_opts, s2_priors, s2_puct_c, true))
                } else {
                    self.maximize_ucb_for_side_with_puct(s2_opts, s2_priors, s2_puct_c, true)
                };
                (chosen_s1, chosen_s2)
            } else {
                let s1_i = if self.root && root_s1_guards.is_some_and(|g| g.active) {
                    let mut choice = 0;
                    let mut best = f32::MIN;
                    for (i, node) in s1_opts.iter().enumerate() {
                        let val = node.ucb1(self.times_visited)
                            + root_prior_bonus(
                                s1_priors.get(i).copied().unwrap_or(0.0),
                                node.visits,
                                self.times_visited,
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
                    self.maximize_ucb_for_side_with_puct(s1_opts, s1_priors, s1_puct_c, false)
                };
                let s2_i = if opp_stay_floor > 0.0
                    && s2_opts
                        .iter()
                        .any(|n| matches!(n.move_choice, MoveChoice::Switch(_)))
                    && rng.random::<f32>() < opp_stay_floor
                {
                    self.maximize_ucb_for_side_stay_only_with_puct(s2_opts, s2_priors, s2_puct_c, true)
                        .unwrap_or_else(|| self.maximize_ucb_for_side_with_puct(s2_opts, s2_priors, s2_puct_c, true))
                } else {
                    self.maximize_ucb_for_side_with_puct(s2_opts, s2_priors, s2_puct_c, true)
                };
                (s1_i, s2_i)
            }
        } else {
            let s1_i = if self.root && root_s1_guards.is_some_and(|g| g.active) {
                let mut choice = 0;
                let mut best = f32::MIN;
                for (i, node) in s1_opts.iter().enumerate() {
                    let val = node.ucb1(self.times_visited)
                        + root_prior_bonus(
                            s1_priors.get(i).copied().unwrap_or(0.0),
                            node.visits,
                            self.times_visited,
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
                self.maximize_ucb_for_side_with_puct(s1_opts, s1_priors, s1_puct_c, false)
            };
            let s2_i = if self.root
                && opp_stay_floor > 0.0
                && s2_opts
                    .iter()
                    .any(|n| matches!(n.move_choice, MoveChoice::Switch(_)))
                && rng.random::<f32>() < opp_stay_floor
            {
                self.maximize_ucb_for_side_stay_only_with_puct(s2_opts, s2_priors, s2_puct_c, true)
                    .unwrap_or_else(|| self.maximize_ucb_for_side_with_puct(s2_opts, s2_priors, s2_puct_c, true))
            } else {
                self.maximize_ucb_for_side_with_puct(s2_opts, s2_priors, s2_puct_c, true)
            };
            (s1_i, s2_i)
        };
        let key = (self as *mut Node as usize, s1_mc_index, s2_mc_index);
        match children.get_mut(&key) {
            Some(child_vector) => {
                let child_vec_ptr = child_vector as *mut Box<[Node]>;
                let chosen_child = self.sample_node(child_vec_ptr, rng);
                state.apply_instructions(&(*chosen_child).instructions.instruction_list);
                (*chosen_child).selection(state, children, rng, 0.0, 0.0, gamma_eff, None, &[], &[], 0.0, 0.0, None)
            }
            None => (self as *mut Node, s1_mc_index, s2_mc_index),
        }
    }

    unsafe fn sample_node(&self, move_vector: *mut Box<[Node]>, rng: &mut impl Rng) -> *mut Node {
        let nodes = &mut **move_vector;

        let total_weight: f32 = nodes
            .iter()
            .map(|n| n.instructions.percentage.max(0.0))
            .sum();

        let mut threshold = rng.random_range(0.0..total_weight);

        for node in nodes.iter_mut() {
            threshold -= node.instructions.percentage.max(0.0);
            if threshold <= 0.0 {
                return node as *mut Node;
            }
        }

        // fallback: return last node (handles float rounding issues that can come up)
        &mut nodes[nodes.len() - 1] as *mut Node
    }

    pub unsafe fn expand(
        &mut self,
        state: &mut State,
        s1_move_index: usize,
        s2_move_index: usize,
        children: &mut HashMap<(usize, usize, usize), Box<[Node]>>,
        rng: &mut impl Rng,
    ) -> *mut Node {
        let s1_opts = self.s1_options.as_ref().unwrap();
        let s2_opts = self.s2_options.as_ref().unwrap();
        // if the battle is over or either side has no legal options there is no need to expand
        if (state.battle_is_over() != 0.0 && !self.root)
            || s1_opts.is_empty()
            || s2_opts.is_empty()
        {
            return self as *mut Node;
        }
        let s1_move = &s1_opts[s1_move_index].move_choice;
        let s2_move = &s2_opts[s2_move_index].move_choice;
        if s1_move == &MoveChoice::None && s2_move == &MoveChoice::None {
            return self as *mut Node;
        }
        let should_branch_on_damage = self.root || (*self.parent).root;
        let mut new_instructions =
            generate_instructions_from_move_pair(state, s1_move, s2_move, should_branch_on_damage);
        let mut this_pair_vec = Vec::with_capacity(new_instructions.len());
        for state_instructions in new_instructions.drain(..) {
            let mut new_node = Node::new();
            new_node.parent = self;
            new_node.instructions = state_instructions;
            new_node.s1_choice = s1_move_index as u8;
            new_node.s2_choice = s2_move_index as u8;
            this_pair_vec.push(new_node);
        }

        // sample a node from the new instruction list.
        // this is the node that the rollout will be done on.
        // into_boxed_slice drops the Vec's spare capacity and, more importantly,
        // makes it a type that cannot be resized, which ensures the node
        // addresses are stable for the children map keys
        let mut boxed = this_pair_vec.into_boxed_slice();
        let new_node_ptr = self.sample_node(&mut boxed, rng);
        state.apply_instructions(&(*new_node_ptr).instructions.instruction_list);

        let key = (self as *mut Node as usize, s1_move_index, s2_move_index);
        children.insert(key, boxed);
        new_node_ptr
    }

    pub unsafe fn backpropagate(
        &mut self,
        score: f32,
        gamma_eff: f32,
        state: &mut State,
        root_pairs: Option<&mut RootPairMatrix>,
    ) {
        self.times_visited += 1;
        if self.root {
            return;
        }

        let s1_score = cara_utility(score, gamma_eff);
        let s2_score = 1.0 - score;

        let parent_s1_movenode =
            &mut (*self.parent).s1_options.as_mut().unwrap()[self.s1_choice as usize];
        parent_s1_movenode.total_score += s1_score;
        parent_s1_movenode.visits += 1;

        let parent_s2_movenode =
            &mut (*self.parent).s2_options.as_mut().unwrap()[self.s2_choice as usize];
        parent_s2_movenode.total_score += s2_score;
        parent_s2_movenode.visits += 1;

        let mut rp = root_pairs;
        if (*self.parent).root {
            if let Some(m) = rp.as_deref_mut() {
                m.record(self.s1_choice as usize, self.s2_choice as usize, s1_score);
            }
        }

        state.reverse_instructions(&self.instructions.instruction_list);
        (*self.parent).backpropagate(score, gamma_eff, state, rp);
    }

    pub fn rollout(&mut self, state: &mut State, root_eval: &f32) -> f32 {
        let battle_is_over = state.battle_is_over();
        if battle_is_over == 0.0 {
            let eval = evaluate(state);
            sigmoid(blend_rollout_eval(eval, *root_eval, eval_abs_weight()))
        } else {
            if battle_is_over == -1.0 {
                0.0
            } else {
                battle_is_over
            }
        }
    }
}

#[derive(Debug)]
pub struct MoveNode {
    pub move_choice: MoveChoice,
    pub total_score: f32,
    pub visits: u32,
}

impl MoveNode {
    pub fn ucb1(&self, parent_visits: u32) -> f32 {
        ucb1_with_c(
            self.total_score,
            self.visits,
            parent_visits,
            ucb_exploration_c(),
        )
    }
    pub fn average_score(&self) -> f32 {
        let score = self.total_score / self.visits as f32;
        score
    }
}

#[derive(Clone)]
pub struct MctsSideResult {
    pub move_choice: MoveChoice,
    pub total_score: f32,
    pub visits: u32,
}

impl MctsSideResult {
    pub fn average_score(&self) -> f32 {
        if self.visits == 0 {
            return 0.0;
        }
        let score = self.total_score / self.visits as f32;
        score
    }
}

pub struct MctsResult {
    pub s1: Vec<MctsSideResult>,
    pub s2: Vec<MctsSideResult>,
    pub iteration_count: u32,
}

fn mcts_iteration(
    root_node: &mut Node,
    state: &mut State,
    root_eval: &f32,
    children: &mut HashMap<(usize, usize, usize), Box<[Node]>>,
    rng: &mut impl Rng,
    opp_stay_floor: f32,
    minimax_alpha: f32,
    gamma_eff: f32,
    root_pairs: &mut Option<RootPairMatrix>,
    s1_priors: &[f32],
    s2_priors: &[f32],
    s1_puct_c: f32,
    s2_puct_c: f32,
    root_s1_guards: Option<&RootS1Guards>,
) {
    let (mut new_node, s1_move, s2_move) = unsafe {
        root_node.selection(
            state,
            children,
            rng,
            opp_stay_floor,
            minimax_alpha,
            gamma_eff,
            root_pairs.as_ref(),
            s1_priors,
            s2_priors,
            s1_puct_c,
            s2_puct_c,
            root_s1_guards,
        )
    };
    new_node = unsafe { (*new_node).expand(state, s1_move, s2_move, children, rng) };
    let rollout_result = unsafe { (*new_node).rollout(state, root_eval) };
    unsafe { (*new_node).backpropagate(rollout_result, gamma_eff, state, root_pairs.as_mut()) }
}

enum SearchLimit {
    Time(Duration),
    Iterations(u32),
}

fn run_mcts_loop(
    root_node: &mut Node,
    state: &mut State,
    root_eval: &f32,
    children: &mut HashMap<(usize, usize, usize), Box<[Node]>>,
    limit: SearchLimit,
    opp_stay_floor: f32,
    minimax_alpha: f32,
    gamma_eff: f32,
    root_pairs: &mut Option<RootPairMatrix>,
    s1_priors: &[f32],
    s2_priors: &[f32],
    s1_puct_c: f32,
    s2_puct_c: f32,
    root_s1_guards: Option<&RootS1Guards>,
) {
    let mut rng = rng();
    let start_time = Instant::now();
    loop {
        for _ in 0..1000 {
            mcts_iteration(
                root_node,
                state,
                root_eval,
                children,
                &mut rng,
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
        }
        if root_node.times_visited >= 10_000_000 {
            break;
        }
        match limit {
            SearchLimit::Time(max_time) => {
                if start_time.elapsed() >= max_time {
                    break;
                }
            }
            SearchLimit::Iterations(n) => {
                if root_node.times_visited >= n {
                    break;
                }
            }
        }
    }
}

pub fn perform_mcts(
    state: &mut State,
    side_one_options: Vec<MoveChoice>,
    side_two_options: Vec<MoveChoice>,
    max_time: Duration,
    max_iterations: u32,
) -> MctsResult {
    perform_mcts_with_stay_floor(
        state,
        side_one_options,
        side_two_options,
        max_time,
        max_iterations,
        0.0,
    )
}

pub fn perform_mcts_with_stay_floor(
    state: &mut State,
    side_one_options: Vec<MoveChoice>,
    side_two_options: Vec<MoveChoice>,
    max_time: Duration,
    max_iterations: u32,
    opp_stay_floor: f32,
) -> MctsResult {
    perform_mcts_with_options(
        state,
        side_one_options,
        side_two_options,
        max_time,
        max_iterations,
        opp_stay_floor,
        root_minimax_alpha(),
    )
}

pub fn perform_mcts_with_options(
    state: &mut State,
    side_one_options: Vec<MoveChoice>,
    side_two_options: Vec<MoveChoice>,
    max_time: Duration,
    max_iterations: u32,
    opp_stay_floor: f32,
    minimax_alpha: f32,
) -> MctsResult {
    perform_mcts_with_priors(
        state,
        side_one_options,
        side_two_options,
        max_time,
        max_iterations,
        opp_stay_floor,
        minimax_alpha,
        &[],
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RootS1GuardKind {
    None,
    ImmuneSoft,
    ImmuneBackfire,
    SlowerFullHpHeal,
}

#[derive(Debug, Clone)]
pub(crate) struct RootS1Guards {
    pub active: bool,
    pub s1_kinds: Vec<RootS1GuardKind>,
    pub s2_is_switch: Vec<bool>,
    pub s2_heal_punish: Vec<f32>,
}

fn is_direct_heal(id: Choices) -> bool {
    matches!(
        id,
        Choices::RECOVER
            | Choices::ROOST
            | Choices::SLACKOFF
            | Choices::SOFTBOILED
            | Choices::MILKDRINK
            | Choices::HEALORDER
            | Choices::SYNTHESIS
            | Choices::MOONLIGHT
            | Choices::MORNINGSUN
            | Choices::SHOREUP
    )
}

fn is_pp_stall_state(state: &State) -> bool {
    let active = state.side_one.get_active_immutable();
    let slots = [
        &active.moves.m0,
        &active.moves.m1,
        &active.moves.m2,
        &active.moves.m3,
    ];
    let mut total_pp: i32 = 0;
    for m in slots {
        if m.id == Choices::NONE {
            continue;
        }
        if (is_direct_heal(m.id) || m.id == Choices::REST) && m.pp <= 3 {
            return true;
        }
        total_pp += m.pp.max(0) as i32;
    }
    total_pp <= 10
}

fn s1_outspeeds_s2(state: &State) -> bool {
    let s1_spe = get_effective_speed(state, &SideReference::SideOne);
    let s2_spe = get_effective_speed(state, &SideReference::SideTwo);
    if state.trick_room.active {
        s1_spe < s2_spe
    } else {
        s1_spe > s2_spe
    }
}

fn classify_s1_root_guard(state: &State, mc: &MoveChoice, s1_faster: bool) -> RootS1GuardKind {
    let idx = match mc {
        MoveChoice::Move(i) | MoveChoice::MoveTera(i) | MoveChoice::MoveMega(i) => i,
        _ => return RootS1GuardKind::None,
    };
    let att = state.side_one.get_active_immutable();
    let def = state.side_two.get_active_immutable();
    let gas =
        att.ability == Abilities::NEUTRALIZINGGAS || def.ability == Abilities::NEUTRALIZINGGAS;
    let mold = !gas
        && matches!(
            att.ability,
            Abilities::MOLDBREAKER | Abilities::TERAVOLT | Abilities::TURBOBLAZE
        );
    let def_ab = if gas || mold {
        Abilities::NONE
    } else {
        def.ability
    };
    let def_has = |t: PokemonType| def.types.0 == t || def.types.1 == t;
    let mv = &att.moves[idx];
    let id = mv.id;
    let ch = &mv.choice;

    if ch.category != MoveCategory::Status {
        let backfire = (ch.move_type == PokemonType::FIRE
            && matches!(def_ab, Abilities::WELLBAKEDBODY | Abilities::FLASHFIRE))
            || (ch.move_type == PokemonType::WATER
                && matches!(
                    def_ab,
                    Abilities::WATERABSORB | Abilities::STORMDRAIN | Abilities::DRYSKIN
                ))
            || (ch.move_type == PokemonType::ELECTRIC
                && matches!(
                    def_ab,
                    Abilities::VOLTABSORB | Abilities::LIGHTNINGROD | Abilities::MOTORDRIVE
                ))
            || (ch.move_type == PokemonType::GROUND && def_ab == Abilities::EARTHEATER)
            || (ch.move_type == PokemonType::GRASS && def_ab == Abilities::SAPSIPPER);
        if backfire {
            return RootS1GuardKind::ImmuneBackfire;
        }
        if id != Choices::THOUSANDARROWS && type_effectiveness_modifier(&ch.move_type, def) == 0.0 {
            return RootS1GuardKind::ImmuneSoft;
        }
        if ch.move_type == PokemonType::GROUND
            && id != Choices::THOUSANDARROWS
            && (def_ab == Abilities::LEVITATE || def.item == Items::AIRBALLOON)
        {
            return RootS1GuardKind::ImmuneSoft;
        }
        return RootS1GuardKind::None;
    }

    if def_ab == Abilities::MAGICBOUNCE
        && matches!(
            id,
            Choices::TOXIC
                | Choices::POISONPOWDER
                | Choices::POISONGAS
                | Choices::WILLOWISP
                | Choices::THUNDERWAVE
                | Choices::GLARE
                | Choices::YAWN
                | Choices::SPORE
                | Choices::SLEEPPOWDER
                | Choices::HYPNOSIS
                | Choices::DARKVOID
                | Choices::TAUNT
                | Choices::ENCORE
                | Choices::WHIRLWIND
                | Choices::ROAR
                | Choices::STEALTHROCK
                | Choices::SPIKES
                | Choices::TOXICSPIKES
                | Choices::STICKYWEB
                | Choices::LEECHSEED
                | Choices::PARTINGSHOT
                | Choices::MEMENTO
        )
    {
        return RootS1GuardKind::ImmuneBackfire;
    }

    if def_ab == Abilities::GOODASGOLD
        && matches!(
            id,
            Choices::TOXIC
                | Choices::POISONPOWDER
                | Choices::POISONGAS
                | Choices::WILLOWISP
                | Choices::THUNDERWAVE
                | Choices::GLARE
                | Choices::YAWN
                | Choices::SPORE
                | Choices::SLEEPPOWDER
                | Choices::HYPNOSIS
                | Choices::DARKVOID
                | Choices::TAUNT
                | Choices::ENCORE
                | Choices::WHIRLWIND
                | Choices::ROAR
                | Choices::LEECHSEED
                | Choices::PARTINGSHOT
                | Choices::MEMENTO
                | Choices::DEFOG
        )
    {
        return RootS1GuardKind::ImmuneSoft;
    }

    if matches!(
        id,
        Choices::TOXIC | Choices::POISONPOWDER | Choices::POISONGAS
    ) {
        if def_ab == Abilities::POISONHEAL && def.status == PokemonStatus::NONE {
            return RootS1GuardKind::ImmuneBackfire;
        }
        if def.status != PokemonStatus::NONE
            || ((!matches!(att.ability, Abilities::CORROSION) || gas)
                && (def_has(PokemonType::STEEL) || def_has(PokemonType::POISON)))
            || matches!(
                def_ab,
                Abilities::IMMUNITY | Abilities::COMATOSE | Abilities::PURIFYINGSALT
            )
        {
            return RootS1GuardKind::ImmuneSoft;
        }
    }

    if id == Choices::WILLOWISP {
        if matches!(
            def_ab,
            Abilities::WELLBAKEDBODY | Abilities::FLASHFIRE | Abilities::THERMALEXCHANGE
        ) {
            return RootS1GuardKind::ImmuneBackfire;
        }
        if def.status != PokemonStatus::NONE
            || def_has(PokemonType::FIRE)
            || matches!(
                def_ab,
                Abilities::WATERBUBBLE | Abilities::COMATOSE | Abilities::PURIFYINGSALT
            )
        {
            return RootS1GuardKind::ImmuneSoft;
        }
    }

    if id == Choices::THUNDERWAVE {
        if matches!(
            def_ab,
            Abilities::VOLTABSORB | Abilities::LIGHTNINGROD | Abilities::MOTORDRIVE
        ) {
            return RootS1GuardKind::ImmuneBackfire;
        }
        if def.status != PokemonStatus::NONE
            || def_has(PokemonType::GROUND)
            || def_has(PokemonType::ELECTRIC)
            || matches!(def_ab, Abilities::COMATOSE | Abilities::PURIFYINGSALT)
        {
            return RootS1GuardKind::ImmuneSoft;
        }
    }

    if matches!(
        id,
        Choices::SPORE
            | Choices::SLEEPPOWDER
            | Choices::YAWN
            | Choices::HYPNOSIS
            | Choices::DARKVOID
            | Choices::GLARE
    ) && (def.status != PokemonStatus::NONE
        || matches!(def_ab, Abilities::COMATOSE | Abilities::PURIFYINGSALT)
        || (matches!(id, Choices::SPORE | Choices::SLEEPPOWDER) && def_has(PokemonType::GRASS)))
    {
        return RootS1GuardKind::ImmuneSoft;
    }

    if is_direct_heal(id)
        && !s1_faster
        && att.hp >= att.maxhp
        && !matches!(
            att.ability,
            Abilities::MULTISCALE | Abilities::SHADOWSHIELD | Abilities::TERASHELL
        )
    {
        return RootS1GuardKind::SlowerFullHpHeal;
    }

    RootS1GuardKind::None
}

pub(crate) fn build_root_s1_guards(
    state: &State,
    s1_options: &[MoveChoice],
    s2_options: &[MoveChoice],
) -> RootS1Guards {
    let s1_faster = s1_outspeeds_s2(state);
    let s1_kinds: Vec<RootS1GuardKind> = s1_options
        .iter()
        .map(|mc| classify_s1_root_guard(state, mc, s1_faster))
        .collect();
    let att = state.side_one.get_active_immutable();
    let has_healthy_unflagged_stay = s1_options.iter().zip(s1_kinds.iter()).any(|(mc, kind)| {
        *kind == RootS1GuardKind::None
            && match mc {
                MoveChoice::Move(i) | MoveChoice::MoveTera(i) | MoveChoice::MoveMega(i) => {
                    att.moves[i].pp > 4
                }
                MoveChoice::Struggle => true,
                _ => false,
            }
    });
    let active = !is_pp_stall_state(state)
        && s1_kinds.iter().any(|k| *k != RootS1GuardKind::None)
        && has_healthy_unflagged_stay;

    let def = state.side_two.get_active_immutable();
    let s1_sc = &state.side_one.side_conditions;
    let mut s2_is_switch = Vec::with_capacity(s2_options.len());
    let mut s2_heal_punish = Vec::with_capacity(s2_options.len());
    for mc in s2_options {
        match mc {
            MoveChoice::Switch(_) => {
                s2_is_switch.push(true);
                s2_heal_punish.push(1.0);
            }
            MoveChoice::Move(i) | MoveChoice::MoveTera(i) | MoveChoice::MoveMega(i) => {
                s2_is_switch.push(false);
                let mv = &def.moves[i];
                let ch = &mv.choice;
                if ch.category != MoveCategory::Status {
                    s2_heal_punish.push(0.0);
                } else {
                    let is_setup = ch
                        .boost
                        .as_ref()
                        .is_some_and(|b| matches!(b.target, MoveTarget::User));
                    let is_unmaxed_hazard = (mv.id == Choices::STEALTHROCK
                        && s1_sc.stealth_rock == 0)
                        || (mv.id == Choices::SPIKES && s1_sc.spikes < 3)
                        || (mv.id == Choices::TOXICSPIKES && s1_sc.toxic_spikes < 2)
                        || (mv.id == Choices::STICKYWEB && s1_sc.sticky_web == 0);
                    let high_punish = is_setup
                        || is_unmaxed_hazard
                        || matches!(
                            mv.id,
                            Choices::SUBSTITUTE | Choices::ENCORE | Choices::TAUNT
                        );
                    s2_heal_punish.push(if high_punish { 1.8 } else { 1.0 });
                }
            }
            _ => {
                s2_is_switch.push(false);
                s2_heal_punish.push(0.0);
            }
        }
    }

    RootS1Guards {
        active,
        s1_kinds,
        s2_is_switch,
        s2_heal_punish,
    }
}

pub(crate) fn root_s1_guard_penalty(
    guards: &RootS1Guards,
    s1_idx: usize,
    s2_sw_share: f32,
    s2_heal_punish_avg: f32,
) -> f32 {
    if !guards.active {
        return 0.0;
    }
    match guards
        .s1_kinds
        .get(s1_idx)
        .copied()
        .unwrap_or(RootS1GuardKind::None)
    {
        RootS1GuardKind::None => 0.0,
        RootS1GuardKind::ImmuneSoft => {
            if s2_sw_share >= 0.45 {
                0.0
            } else {
                0.18 * (1.0 - s2_sw_share / 0.45)
            }
        }
        RootS1GuardKind::ImmuneBackfire => {
            if s2_sw_share >= 0.65 {
                0.0
            } else {
                0.28 * (1.0 - s2_sw_share / 0.65)
            }
        }
        RootS1GuardKind::SlowerFullHpHeal => {
            if s2_heal_punish_avg <= 0.15 {
                0.0
            } else {
                0.14 * (s2_heal_punish_avg - 0.15).min(1.5)
            }
        }
    }
}

pub(crate) fn filter_root_noop_moves(
    state: &State,
    options: Vec<MoveChoice>,
    opp_can_switch: bool,
) -> Vec<MoveChoice> {
    if options.len() <= 1 || is_pp_stall_state(state) {
        return options;
    }
    let s1 = &state.side_one;
    let active = s1.get_active_immutable();
    let s1_faster = s1_outspeeds_s2(state);
    let is_ghost =
        active.types.0 == PokemonType::GHOST || active.types.1 == PokemonType::GHOST;

    let is_noop = |mc: &MoveChoice| {
        let idx = match mc {
            MoveChoice::Move(i) | MoveChoice::MoveTera(i) | MoveChoice::MoveMega(i) => i,
            _ => return false,
        };
        let id = active.moves[idx].id;
        if id == Choices::SLEEPTALK && active.status != PokemonStatus::SLEEP {
            return true;
        }
        let capped_boost = match id {
            Choices::CURSE => !is_ghost && s1.attack_boost >= 6 && s1.defense_boost >= 6,
            Choices::SWORDSDANCE => s1.attack_boost >= 6,
            Choices::BULKUP => s1.attack_boost >= 6 && s1.defense_boost >= 6,
            Choices::IRONDEFENSE
            | Choices::ACIDARMOR
            | Choices::BARRIER
            | Choices::COTTONGUARD => s1.defense_boost >= 6,
            Choices::AMNESIA => s1.special_defense_boost >= 6,
            Choices::CALMMIND => s1.special_attack_boost >= 6 && s1.special_defense_boost >= 6,
            Choices::NASTYPLOT | Choices::TAILGLOW => s1.special_attack_boost >= 6,
            Choices::DRAGONDANCE => s1.attack_boost >= 6 && s1.speed_boost >= 6,
            Choices::QUIVERDANCE => {
                s1.special_attack_boost >= 6
                    && s1.special_defense_boost >= 6
                    && s1.speed_boost >= 6
            }
            Choices::AGILITY | Choices::ROCKPOLISH | Choices::AUTOTOMIZE => s1.speed_boost >= 6,
            Choices::COSMICPOWER => s1.defense_boost >= 6 && s1.special_defense_boost >= 6,
            _ => false,
        };
        if capped_boost {
            return true;
        }
        if is_direct_heal(id) && active.hp >= active.maxhp && s1_faster {
            return true;
        }
        !opp_can_switch
            && matches!(
                classify_s1_root_guard(state, mc, s1_faster),
                RootS1GuardKind::ImmuneSoft | RootS1GuardKind::ImmuneBackfire
            )
    };

    let kept: Vec<MoveChoice> = options.iter().copied().filter(|mc| !is_noop(mc)).collect();
    if kept.len() == options.len() {
        return options;
    }
    // Never force a switch or leave only low-PP stay moves.
    let has_healthy_stay = kept.iter().any(|mc| match mc {
        MoveChoice::Move(i) | MoveChoice::MoveTera(i) | MoveChoice::MoveMega(i) => {
            active.moves[i].pp > 4
        }
        MoveChoice::Struggle => true,
        _ => false,
    });
    if has_healthy_stay {
        kept
    } else {
        options
    }
}

pub fn perform_mcts_with_priors(
    state: &mut State,
    side_one_options: Vec<MoveChoice>,
    side_two_options: Vec<MoveChoice>,
    max_time: Duration,
    max_iterations: u32,
    opp_stay_floor: f32,
    minimax_alpha: f32,
    opp_move_priors: &[(String, f32)],
) -> MctsResult {
    perform_mcts_with_side_priors(
        state,
        side_one_options,
        side_two_options,
        max_time,
        max_iterations,
        opp_stay_floor,
        minimax_alpha,
        &[],
        opp_move_priors,
        root_s1_prior_c(),
        root_s2_prior_c(),
    )
}

pub fn perform_mcts_with_side_priors(
    state: &mut State,
    side_one_options: Vec<MoveChoice>,
    side_two_options: Vec<MoveChoice>,
    max_time: Duration,
    max_iterations: u32,
    opp_stay_floor: f32,
    minimax_alpha: f32,
    our_move_priors: &[(String, f32)],
    opp_move_priors: &[(String, f32)],
    s1_puct_c: f32,
    s2_puct_c: f32,
) -> MctsResult {
    let opp_can_switch = side_two_options
        .iter()
        .any(|mc| matches!(mc, MoveChoice::Switch(_)));
    let side_one_options = filter_root_noop_moves(state, side_one_options, opp_can_switch);
    let root_s1_guards = build_root_s1_guards(state, &side_one_options, &side_two_options);
    let opp_stay_floor = sanitize_opp_stay_floor(opp_stay_floor);
    let minimax_alpha = sanitize_root_minimax_alpha(minimax_alpha);
    let s1_priors = align_side_move_priors(&state.side_one, &side_one_options, our_move_priors);
    let s2_priors = align_side_move_priors(&state.side_two, &side_two_options, opp_move_priors);
    let s1_len = side_one_options.len();
    let s2_len = side_two_options.len();
    let mut root_pairs = if minimax_alpha > 0.0 && s1_len > 1 && s2_len > 1 {
        Some(RootPairMatrix::new(s1_len, s2_len))
    } else {
        None
    };
    let mut root_node = Node::new();
    unsafe {
        root_node.populate(side_one_options, side_two_options);
    }
    root_node.root = true;
    let mut children: HashMap<(usize, usize, usize), Box<[Node]>> = HashMap::new();

    let root_eval = evaluate(state);
    let root_v = sigmoid(root_eval);
    let gamma_eff = effective_risk_gamma(risk_gamma(), root_v);
    let search_limit = if max_iterations > 0 {
        SearchLimit::Iterations(max_iterations)
    } else {
        SearchLimit::Time(max_time)
    };
    run_mcts_loop(
        &mut root_node,
        state,
        &root_eval,
        &mut children,
        search_limit,
        opp_stay_floor,
        minimax_alpha,
        gamma_eff,
        &mut root_pairs,
        &s1_priors,
        &s2_priors,
        s1_puct_c,
        s2_puct_c,
        Some(&root_s1_guards),
    );

    let result = MctsResult {
        s1: root_node
            .s1_options
            .as_ref()
            .unwrap()
            .iter()
            .map(|v| {
                let total_score = if gamma_eff > 1e-4 && v.visits > 0 {
                    let mean_u = v.total_score / v.visits as f32;
                    inv_cara_utility(mean_u, gamma_eff) * v.visits as f32
                } else {
                    v.total_score
                };
                MctsSideResult {
                    move_choice: v.move_choice.clone(),
                    total_score,
                    visits: v.visits,
                }
            })
            .collect(),
        s2: root_node
            .s2_options
            .as_ref()
            .unwrap()
            .iter()
            .map(|v| MctsSideResult {
                move_choice: v.move_choice.clone(),
                total_score: v.total_score,
                visits: v.visits,
            })
            .collect(),
        iteration_count: root_node.times_visited,
    };

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ucb1_default_matches_original_formula() {
        let total = 12.5_f32;
        let visits = 25_u32;
        let parent_visits = 400_u32;
        let original = (total / visits as f32)
            + (2.0 * (parent_visits as f32).ln() / visits as f32).sqrt();
        let got = ucb1_with_c(total, visits, parent_visits, std::f32::consts::SQRT_2);
        assert!(
            (got - original).abs() < 1e-5,
            "got={} expected={}",
            got,
            original
        );
    }

    #[test]
    fn ucb1_lower_c_reduces_exploration_term() {
        let default_val = ucb1_with_c(10.0, 20, 500, std::f32::consts::SQRT_2);
        let lower_val = ucb1_with_c(10.0, 20, 500, 0.85);
        assert!(
            lower_val < default_val,
            "expected lower_val ({}) < default_val ({})",
            lower_val,
            default_val
        );
        assert_eq!(ucb1_with_c(0.0, 0, 100, 0.85), f32::INFINITY);
    }

    #[test]
    fn blend_rollout_eval_default_is_pure_delta() {
        assert_eq!(blend_rollout_eval(175.0, 120.0, 0.0), 55.0);
        assert_eq!(blend_rollout_eval(-80.0, 20.0, 0.0), -100.0);
    }

    #[test]
    fn blend_rollout_eval_rewards_holding_winning_position() {
        let win_hold = blend_rollout_eval(200.0, 200.0, 0.3);
        let lose_hold = blend_rollout_eval(-200.0, -200.0, 0.3);
        assert!((win_hold - 60.0).abs() < 1e-5, "got={}", win_hold);
        assert!((lose_hold + 60.0).abs() < 1e-5, "got={}", lose_hold);
        assert!(sigmoid(win_hold) > 0.5);
        assert!(sigmoid(lose_hold) < 0.5);
    }

    #[test]
    fn sanitize_opp_stay_floor_clamps_and_handles_nan() {
        assert_eq!(sanitize_opp_stay_floor(f32::NAN), 0.0);
        assert_eq!(sanitize_opp_stay_floor(-0.5), 0.0);
        assert_eq!(sanitize_opp_stay_floor(0.45), 0.45);
        assert_eq!(sanitize_opp_stay_floor(1.5), 0.95);
    }

    #[test]
    fn opp_stay_floor_enforces_root_stay_in_visits() {
        use crate::choices::{Choices, MOVES};
        use crate::mcts_threaded::perform_mcts_shared_tree_with_stay_floor;
        use crate::state::{Move, PokemonIndex};

        let mut st = State::default();
        for idx in [
            PokemonIndex::P2,
            PokemonIndex::P3,
            PokemonIndex::P4,
            PokemonIndex::P5,
        ] {
            st.side_one.pokemon[idx].hp = 0;
            st.side_two.pokemon[idx].hp = 0;
        }
        st.side_one.pokemon[PokemonIndex::P1].hp = 0;
        st.side_one.pokemon[PokemonIndex::P0].hp = 400;
        st.side_one.pokemon[PokemonIndex::P0].maxhp = 400;
        st.side_one.pokemon[PokemonIndex::P0].attack = 250;
        st.side_one.pokemon[PokemonIndex::P0].speed = 300;
        st.side_one.pokemon[PokemonIndex::P0].moves.m0 = Move {
            id: Choices::EARTHQUAKE,
            pp: 10,
            disabled: false,
            choice: MOVES.get(&Choices::EARTHQUAKE).unwrap().clone(),
        };

        // s2 active is weak and nearly KO'd; s2 bench P1 is healthy and bulky.
        st.side_two.pokemon[PokemonIndex::P0].hp = 10;
        st.side_two.pokemon[PokemonIndex::P0].maxhp = 300;
        st.side_two.pokemon[PokemonIndex::P0].speed = 50;
        st.side_two.pokemon[PokemonIndex::P0].moves.m0 = Move {
            id: Choices::SPLASH,
            pp: 40,
            disabled: false,
            choice: MOVES.get(&Choices::SPLASH).unwrap().clone(),
        };
        st.side_two.pokemon[PokemonIndex::P1].hp = 500;
        st.side_two.pokemon[PokemonIndex::P1].maxhp = 500;
        st.side_two.pokemon[PokemonIndex::P1].defense = 300;
        st.side_two.pokemon[PokemonIndex::P1].attack = 200;
        st.side_two.pokemon[PokemonIndex::P1].speed = 100;
        st.side_two.pokemon[PokemonIndex::P1].moves.m0 = Move {
            id: Choices::TACKLE,
            pp: 35,
            disabled: false,
            choice: MOVES.get(&Choices::TACKLE).unwrap().clone(),
        };

        let (s1, s2) = st.get_all_options();
        assert!(s2.iter().any(is_stay_in_move));
        assert!(s2.iter().any(|m| matches!(m, MoveChoice::Switch(_))));

        let stay_share = |res: &MctsResult| -> f32 {
            let total: u32 = res.s2.iter().map(|r| r.visits).sum();
            let stay: u32 = res
                .s2
                .iter()
                .filter(|r| is_stay_in_move(&r.move_choice))
                .map(|r| r.visits)
                .sum();
            stay as f32 / total.max(1) as f32
        };

        let base_single = perform_mcts_with_stay_floor(
            &mut st.clone(),
            s1.clone(),
            s2.clone(),
            Duration::from_millis(500),
            4000,
            0.0,
        );
        assert!(base_single.iteration_count >= 4000);

        let floor_single = perform_mcts_with_stay_floor(
            &mut st.clone(),
            s1.clone(),
            s2.clone(),
            Duration::from_millis(500),
            4000,
            0.5,
        );
        let single_share = stay_share(&floor_single);
        assert!(
            single_share >= 0.40,
            "single-thread stay_share={} (base={})",
            single_share,
            stay_share(&base_single)
        );

        let base_shared = perform_mcts_shared_tree_with_stay_floor(
            &mut st.clone(),
            s1.clone(),
            s2.clone(),
            Duration::from_millis(500),
            4000,
            2,
            0.0,
        );
        assert!(base_shared.iteration_count >= 4000);

        let floor_shared = perform_mcts_shared_tree_with_stay_floor(
            &mut st.clone(),
            s1,
            s2,
            Duration::from_millis(500),
            4000,
            2,
            0.5,
        );
        let shared_share = stay_share(&floor_shared);
        assert!(
            shared_share >= 0.40,
            "shared-tree stay_share={} (base={})",
            shared_share,
            stay_share(&base_shared)
        );
    }

    #[test]
    fn sanitize_and_taper_root_minimax_alpha() {
        assert_eq!(sanitize_root_minimax_alpha(f32::NAN), 0.0);
        assert_eq!(sanitize_root_minimax_alpha(f32::INFINITY), 0.0);
        assert_eq!(sanitize_root_minimax_alpha(-0.2), 0.0);
        assert_eq!(sanitize_root_minimax_alpha(0.25), 0.25);
        assert_eq!(sanitize_root_minimax_alpha(0.95), 0.50);

        let behind = effective_minimax_alpha(0.25, 0.20);
        let even = effective_minimax_alpha(0.25, 0.50);
        let ahead = effective_minimax_alpha(0.25, 0.80);
        assert!(behind < even && even < ahead, "{} < {} < {}", behind, even, ahead);
        assert!((behind - 0.0625).abs() < 1e-5);
        assert!((ahead - 0.3125).abs() < 1e-5);
    }

    #[test]
    fn root_pair_matrix_tracks_worst_case_and_counter() {
        let mut m = RootPairMatrix::new(2, 2);
        // s1=0 beats s2=0 (1.0) but loses hard to s2=1 (0.0)
        for _ in 0..40 {
            m.record(0, 0, 1.0);
            m.record(0, 1, 0.0);
            // s1=1 gets 0.6 vs both s2 moves
            m.record(1, 0, 0.6);
            m.record(1, 1, 0.6);
        }
        let w0 = m.worst_s1_score(0, 0.5);
        let w1 = m.worst_s1_score(1, 0.6);
        assert!(w0 < 0.20 && w1 > 0.55, "w0={} w1={}", w0, w1);
        assert_eq!(m.best_counter_s2_ucb(0, 80), 1);
    }

    #[test]
    fn cara_utility_roundtrip_and_taper() {
        for &g in &[0.0_f32, 1.0, 1.5, 2.5, 4.0] {
            for &v in &[0.0_f32, 0.1, 0.3, 0.5, 0.75, 0.9, 1.0] {
                let u = cara_utility(v, g);
                let rt = inv_cara_utility(u, g);
                assert!((rt - v).abs() < 1e-4, "g={} v={} u={} rt={}", g, v, u, rt);
            }
        }
        // Concavity: risk-averse player strictly prefers certain 0.5 over 50/50 (0.0 vs 1.0)
        let cert = cara_utility(0.5, 2.0);
        let gamble = 0.5 * (cara_utility(0.0, 2.0) + cara_utility(1.0, 2.0));
        assert!(cert > gamble + 0.05, "cert={} gamble={}", cert, gamble);

        // Underdog taper
        assert_eq!(effective_risk_gamma(2.0, 0.25), 0.0);
        assert_eq!(effective_risk_gamma(2.0, 0.30), 0.0);
        assert!((effective_risk_gamma(2.0, 0.40) - 1.0).abs() < 1e-5);
        assert!((effective_risk_gamma(2.0, 0.60) - 2.0).abs() < 1e-5);
    }

    #[test]
    fn opp_move_priors_steers_root_visits_proportionally() {
        use crate::choices::{Choices, MOVES};
        use crate::state::{Move, PokemonIndex};

        let mut st = State::default();
        for idx in [
            PokemonIndex::P1,
            PokemonIndex::P2,
            PokemonIndex::P3,
            PokemonIndex::P4,
            PokemonIndex::P5,
        ] {
            st.side_one.pokemon[idx].hp = 0;
            st.side_two.pokemon[idx].hp = 0;
        }
        st.side_one.pokemon[PokemonIndex::P0].hp = 300;
        st.side_one.pokemon[PokemonIndex::P0].maxhp = 300;
        st.side_one.pokemon[PokemonIndex::P0].moves.m0 = Move {
            id: Choices::SPLASH,
            pp: 40,
            disabled: false,
            choice: MOVES.get(&Choices::SPLASH).unwrap().clone(),
        };
        st.side_two.pokemon[PokemonIndex::P0].hp = 300;
        st.side_two.pokemon[PokemonIndex::P0].maxhp = 300;
        st.side_two.pokemon[PokemonIndex::P0].moves.m0 = Move {
            id: Choices::SPLASH,
            pp: 40,
            disabled: false,
            choice: MOVES.get(&Choices::SPLASH).unwrap().clone(),
        };
        st.side_two.pokemon[PokemonIndex::P0].moves.m1 = Move {
            id: Choices::CELEBRATE,
            pp: 40,
            disabled: false,
            choice: MOVES.get(&Choices::CELEBRATE).unwrap().clone(),
        };

        let (s1, s2) = st.root_get_all_options();
        let priors = vec![("celebrate".to_string(), 0.9_f32)];
        let res = perform_mcts_with_priors(
            &mut st,
            s1,
            s2,
            Duration::from_millis(50),
            80,
            0.0,
            0.0,
            &priors,
        );
        let v_splash = res
            .s2
            .iter()
            .find(|r| r.move_choice.to_string(&st.side_two) == "splash")
            .unwrap()
            .visits;
        let v_celeb = res
            .s2
            .iter()
            .find(|r| r.move_choice.to_string(&st.side_two) == "celebrate")
            .unwrap()
            .visits;
        assert!(
            v_celeb > v_splash,
            "expected celebrate ({}) > splash ({})",
            v_celeb,
            v_splash
        );
    }

    #[test]
    fn our_move_priors_steers_s1_when_puct_c_positive_and_noop_when_zero() {
        use crate::choices::{Choices, MOVES};
        use crate::state::{Move, PokemonIndex};

        let mut st = State::default();
        for idx in [
            PokemonIndex::P1,
            PokemonIndex::P2,
            PokemonIndex::P3,
            PokemonIndex::P4,
            PokemonIndex::P5,
        ] {
            st.side_one.pokemon[idx].hp = 0;
            st.side_two.pokemon[idx].hp = 0;
        }
        st.side_one.pokemon[PokemonIndex::P0].hp = 300;
        st.side_one.pokemon[PokemonIndex::P0].maxhp = 300;
        st.side_one.pokemon[PokemonIndex::P0].moves.m0 = Move {
            id: Choices::SPLASH,
            pp: 40,
            disabled: false,
            choice: MOVES.get(&Choices::SPLASH).unwrap().clone(),
        };
        st.side_one.pokemon[PokemonIndex::P0].moves.m1 = Move {
            id: Choices::CELEBRATE,
            pp: 40,
            disabled: false,
            choice: MOVES.get(&Choices::CELEBRATE).unwrap().clone(),
        };
        st.side_two.pokemon[PokemonIndex::P0].hp = 300;
        st.side_two.pokemon[PokemonIndex::P0].maxhp = 300;
        st.side_two.pokemon[PokemonIndex::P0].moves.m0 = Move {
            id: Choices::SPLASH,
            pp: 40,
            disabled: false,
            choice: MOVES.get(&Choices::SPLASH).unwrap().clone(),
        };

        let (s1, s2) = st.root_get_all_options();
        let priors = vec![("celebrate".to_string(), 0.95_f32)];
        assert_eq!(root_prior_bonus(0.95, 5, 100, 0.0, false), 0.0);
        assert!(root_prior_bonus(0.95, 5, 100, 0.5, false) > 0.5);
        let res = perform_mcts_with_side_priors(
            &mut st,
            s1,
            s2,
            Duration::from_millis(50),
            80,
            0.0,
            0.0,
            &priors,
            &[],
            0.8,
            0.0,
        );
        let v_splash = res
            .s1
            .iter()
            .find(|r| r.move_choice.to_string(&st.side_one) == "splash")
            .unwrap()
            .visits;
        let v_celeb = res
            .s1
            .iter()
            .find(|r| r.move_choice.to_string(&st.side_one) == "celebrate")
            .unwrap()
            .visits;
        assert!(
            v_celeb > v_splash,
            "expected s1 celebrate ({}) > splash ({})",
            v_celeb,
            v_splash
        );
    }

    #[test]
    fn filter_root_noop_moves_prunes_noops_and_respects_guards() {
        use crate::choices::{Choices, MOVES};
        use crate::state::{Move, PokemonIndex, PokemonMoveIndex, PokemonStatus, PokemonType};

        let mv = |id: Choices, pp: i8| Move {
            id,
            pp,
            disabled: false,
            choice: MOVES.get(&id).unwrap().clone(),
        };
        let base_state = || {
            let mut st = State::default();
            for idx in [
                PokemonIndex::P1,
                PokemonIndex::P2,
                PokemonIndex::P3,
                PokemonIndex::P4,
                PokemonIndex::P5,
            ] {
                st.side_one.pokemon[idx].hp = 0;
                st.side_two.pokemon[idx].hp = 0;
            }
            let p1 = &mut st.side_one.pokemon[PokemonIndex::P0];
            p1.hp = 300;
            p1.maxhp = 300;
            p1.speed = 200;
            p1.types = (PokemonType::WATER, PokemonType::TYPELESS);
            p1.moves.m0 = mv(Choices::WATERFALL, 16);
            p1.moves.m1 = mv(Choices::SLEEPTALK, 16);
            p1.moves.m2 = mv(Choices::CURSE, 16);
            p1.moves.m3 = mv(Choices::RECOVER, 8);
            st.side_one.attack_boost = 6;
            st.side_one.defense_boost = 6;
            st.side_two.pokemon[PokemonIndex::P0].hp = 300;
            st.side_two.pokemon[PokemonIndex::P0].maxhp = 300;
            st.side_two.pokemon[PokemonIndex::P0].speed = 100;
            st
        };
        let all_opts = vec![
            MoveChoice::Move(PokemonMoveIndex::M0),
            MoveChoice::Move(PokemonMoveIndex::M1),
            MoveChoice::Move(PokemonMoveIndex::M2),
            MoveChoice::Move(PokemonMoveIndex::M3),
        ];

        // 1. All 3 no-ops pruned when healthy stay move exists.
        let st = base_state();
        let kept = filter_root_noop_moves(&st, all_opts.clone(), true);
        assert_eq!(kept, vec![MoveChoice::Move(PokemonMoveIndex::M0)]);

        // 2. Sleep Talk kept while asleep.
        let mut st_slp = base_state();
        st_slp.side_one.pokemon[PokemonIndex::P0].status = PokemonStatus::SLEEP;
        let kept = filter_root_noop_moves(&st_slp, all_opts.clone(), true);
        assert!(kept.contains(&MoveChoice::Move(PokemonMoveIndex::M1)));

        // 3. Recover kept when slower or below max HP.
        let mut st_slow = base_state();
        st_slow.side_two.pokemon[PokemonIndex::P0].speed = 300;
        assert!(filter_root_noop_moves(&st_slow, all_opts.clone(), true)
            .contains(&MoveChoice::Move(PokemonMoveIndex::M3)));
        let mut st_hurt = base_state();
        st_hurt.side_one.pokemon[PokemonIndex::P0].hp = 299;
        assert!(filter_root_noop_moves(&st_hurt, all_opts.clone(), true)
            .contains(&MoveChoice::Move(PokemonMoveIndex::M3)));

        // 4. Curse kept when Ghost-type or below +6.
        let mut st_ghost = base_state();
        st_ghost.side_one.pokemon[PokemonIndex::P0].types =
            (PokemonType::GHOST, PokemonType::TYPELESS);
        assert!(filter_root_noop_moves(&st_ghost, all_opts.clone(), true)
            .contains(&MoveChoice::Move(PokemonMoveIndex::M2)));
        let mut st_low_boost = base_state();
        st_low_boost.side_one.attack_boost = 5;
        assert!(filter_root_noop_moves(&st_low_boost, all_opts.clone(), true)
            .contains(&MoveChoice::Move(PokemonMoveIndex::M2)));

        // 5. PP-stall guard: keep all options when heal PP <= 3 or stay move PP <= 4.
        let mut st_low_heal = base_state();
        st_low_heal.side_one.pokemon[PokemonIndex::P0].moves.m3.pp = 3;
        assert_eq!(filter_root_noop_moves(&st_low_heal, all_opts.clone(), true).len(), 4);
        let mut st_low_stay = base_state();
        st_low_stay.side_one.pokemon[PokemonIndex::P0].moves.m0.pp = 4;
        assert_eq!(filter_root_noop_moves(&st_low_stay, all_opts.clone(), true).len(), 4);

        // 6. No-forced-switch guard: keep all options if only Switch would remain.
        let st_sw = base_state();
        let sw_opts = vec![
            MoveChoice::Move(PokemonMoveIndex::M1),
            MoveChoice::Switch(PokemonIndex::P1),
        ];
        assert_eq!(filter_root_noop_moves(&st_sw, sw_opts.clone(), true), sw_opts);
    }

    #[test]
    fn root_s1_guards_penalize_immune_stay_but_allow_switch_catch() {
        use crate::choices::{Choices, MOVES};
        use crate::state::{Move, PokemonIndex, PokemonMoveIndex, PokemonType};

        let mv = |id: Choices, pp: i8| Move {
            id,
            pp,
            disabled: false,
            choice: MOVES.get(&id).unwrap().clone(),
        };
        let mut st = State::default();
        for idx in [
            PokemonIndex::P2,
            PokemonIndex::P3,
            PokemonIndex::P4,
            PokemonIndex::P5,
        ] {
            st.side_one.pokemon[idx].hp = 0;
            st.side_two.pokemon[idx].hp = 0;
        }
        st.side_one.pokemon[PokemonIndex::P1].hp = 0;
        st.side_one.pokemon[PokemonIndex::P0].moves.m0 = mv(Choices::EARTHQUAKE, 16);
        st.side_one.pokemon[PokemonIndex::P0].moves.m1 = mv(Choices::TOXIC, 16);
        st.side_two.pokemon[PokemonIndex::P0].types = (PokemonType::POISON, PokemonType::DRAGON);
        st.side_two.pokemon[PokemonIndex::P0].moves.m0 = mv(Choices::RECOVER, 8);

        let s1 = vec![
            MoveChoice::Move(PokemonMoveIndex::M0),
            MoveChoice::Move(PokemonMoveIndex::M1),
        ];
        let s2_with_sw = vec![
            MoveChoice::Move(PokemonMoveIndex::M0),
            MoveChoice::Switch(PokemonIndex::P1),
        ];
        let g = build_root_s1_guards(&st, &s1, &s2_with_sw);
        assert!(g.active);
        assert_eq!(g.s1_kinds[1], RootS1GuardKind::ImmuneSoft);
        // Stay-in -> penalized; likely switch -> zero penalty.
        assert!(root_s1_guard_penalty(&g, 1, 0.10, 0.0) > 0.10);
        assert_eq!(root_s1_guard_penalty(&g, 1, 0.55, 0.0), 0.0);

        // No switch available -> hard-pruned by filter_root_noop_moves.
        let pruned = filter_root_noop_moves(&st, s1.clone(), false);
        assert_eq!(pruned, vec![MoveChoice::Move(PokemonMoveIndex::M0)]);
    }

    #[test]
    fn root_s1_guards_penalize_slower_full_hp_heal_vs_setup_and_hazards_but_exempt_multiscale() {
        use crate::choices::{Choices, MOVES};
        use crate::engine::abilities::Abilities;
        use crate::state::{Move, PokemonIndex, PokemonMoveIndex};

        let mv = |id: Choices, pp: i8| Move {
            id,
            pp,
            disabled: false,
            choice: MOVES.get(&id).unwrap().clone(),
        };
        let mut st = State::default();
        for idx in [
            PokemonIndex::P1,
            PokemonIndex::P2,
            PokemonIndex::P3,
            PokemonIndex::P4,
            PokemonIndex::P5,
        ] {
            st.side_one.pokemon[idx].hp = 0;
            st.side_two.pokemon[idx].hp = 0;
        }
        st.side_one.pokemon[PokemonIndex::P0].hp = 300;
        st.side_one.pokemon[PokemonIndex::P0].maxhp = 300;
        st.side_one.pokemon[PokemonIndex::P0].speed = 100;
        st.side_one.pokemon[PokemonIndex::P0].moves.m0 = mv(Choices::SALTCURE, 16);
        st.side_one.pokemon[PokemonIndex::P0].moves.m1 = mv(Choices::RECOVER, 8);
        st.side_two.pokemon[PokemonIndex::P0].speed = 250;
        st.side_two.pokemon[PokemonIndex::P0].moves.m0 = mv(Choices::CALMMIND, 16);
        st.side_two.pokemon[PokemonIndex::P0].moves.m1 = mv(Choices::MOONGEISTBEAM, 8);

        let s1 = vec![
            MoveChoice::Move(PokemonMoveIndex::M0),
            MoveChoice::Move(PokemonMoveIndex::M1),
        ];
        let s2 = vec![
            MoveChoice::Move(PokemonMoveIndex::M0),
            MoveChoice::Move(PokemonMoveIndex::M1),
        ];
        let g = build_root_s1_guards(&st, &s1, &s2);
        assert!(g.active);
        assert_eq!(g.s1_kinds[1], RootS1GuardKind::SlowerFullHpHeal);
        assert_eq!(g.s2_heal_punish, vec![1.8, 0.0]);
        assert!(root_s1_guard_penalty(&g, 1, 0.0, 0.9) > 0.05);
        assert_eq!(root_s1_guard_penalty(&g, 1, 0.0, 0.1), 0.0);

        // Multiscale exempts slower full-HP Roost/Recover.
        st.side_one.pokemon[PokemonIndex::P0].ability = Abilities::MULTISCALE;
        let g_ms = build_root_s1_guards(&st, &s1, &s2);
        assert!(!g_ms.active);
        assert_eq!(g_ms.s1_kinds[1], RootS1GuardKind::None);
    }
}
