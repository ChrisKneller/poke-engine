//! Fast pure-Rust MCTS self-play generator writing fixed-size `SPV3` training records.
//!
//! Each turn records `(state_v3_features, mcts_root_q, final_outcome_z)` using a single
//! shared MCTS search tree for both sides. Zero Python/Node/WebSocket overhead.

use clap::Parser;
use poke_engine::engine::abilities::ability_on_switch_in;
use poke_engine::engine::evaluate::evaluate;
use poke_engine::engine::generate_instructions::generate_instructions_from_move_pair;
use poke_engine::engine::nnue::{extract_v3_features, V3RawFeatures, FIELD_DIM, MON_DENSE, SIDE_COND};
use poke_engine::engine::state::MoveChoice;
use poke_engine::instruction::StateInstructions;
use poke_engine::mcts::{perform_mcts, MctsSideResult};
use poke_engine::state::{PokemonIndex, Side, SideReference, State};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const MAGIC_SPV3: &[u8; 8] = b"SPV3\0\0\0\0";
const SPV3_VERSION: u32 = 1;
const RECORD_BYTES: usize = 4 + 2 + 2 + 4 + 4 + (6 * 2 * 2) + (6 * 2) + (6 * MON_DENSE * 4 * 2)
    + (SIDE_COND * 4 * 2) + (FIELD_DIM * 4);

#[derive(Parser, Debug)]
struct Args {
    /// TSV file with `team_name<TAB>serialized_poke_engine_side` lines.
    #[arg(long)]
    teams: String,
    /// Output SPV3 binary file path.
    #[arg(long)]
    out: String,
    /// Total self-play games to generate.
    #[arg(long, default_value_t = 40)]
    games: u32,
    /// Worker threads (1 game per thread).
    #[arg(long, default_value_t = 4)]
    threads: usize,
    /// MCTS iterations per decision turn.
    #[arg(long, default_value_t = 15000)]
    iters: u32,
    /// Hard turn cap per game.
    #[arg(long, default_value_t = 120)]
    max_turns: u16,
    /// Proportional-visit sampling turns at game start (diversity).
    #[arg(long, default_value_t = 6)]
    temp_turns: u16,
    /// Optional team name to oversample (e.g. `ubers_v1`).
    #[arg(long)]
    focus_team: Option<String>,
    /// Probability that one side uses `--focus-team` when set.
    #[arg(long, default_value_t = 0.4)]
    focus_prob: f64,
    /// Base RNG seed.
    #[arg(long, default_value_t = 42)]
    seed: u64,
}

#[derive(Clone)]
struct TeamEntry {
    name: String,
    side: Side,
}

struct PendingPos {
    turn: u16,
    mcts_q: f32,
    feat: V3RawFeatures,
}

#[derive(Default)]
struct Stats {
    games: AtomicU32,
    positions: AtomicU64,
    total_turns: AtomicU64,
    decisive: AtomicU32,
    capped: AtomicU32,
    tera_games: AtomicU32,
    focus_games: AtomicU32,
    focus_wins: AtomicU32,
}

fn load_teams(path: &str) -> Vec<TeamEntry> {
    let f = File::open(path).unwrap_or_else(|e| panic!("failed to open {}: {}", path, e));
    let mut teams = Vec::new();
    for (idx, line_res) in BufReader::new(f).lines().enumerate() {
        let line = line_res.expect("read line");
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.splitn(2, '\t');
        let name = parts.next().expect("team name").trim().to_string();
        let raw = parts
            .next()
            .unwrap_or_else(|| panic!("line {} missing tab delimiter", idx + 1))
            .trim();
        let side = Side::deserialize(raw);
        teams.push(TeamEntry { name, side });
    }
    assert!(!teams.is_empty(), "no teams loaded from {}", path);
    teams
}

#[inline]
fn sigmoid_mcts(eval_val: f32) -> f32 {
    let x = (-0.0125f32 * eval_val).clamp(-40.0, 40.0);
    1.0 / (1.0 + x.exp())
}

#[inline]
fn pokemon_index_from_usize(i: usize) -> PokemonIndex {
    match i {
        0 => PokemonIndex::P0,
        1 => PokemonIndex::P1,
        2 => PokemonIndex::P2,
        3 => PokemonIndex::P3,
        4 => PokemonIndex::P4,
        _ => PokemonIndex::P5,
    }
}

fn init_game_state(s1_base: &Side, s2_base: &Side, rng: &mut StdRng) -> State {
    let mut s1 = s1_base.clone();
    let mut s2 = s2_base.clone();
    s1.active_index = pokemon_index_from_usize(rng.random_range(0..6));
    s2.active_index = pokemon_index_from_usize(rng.random_range(0..6));

    let mut state = State::default();
    state.side_one = s1;
    state.side_two = s2;
    state.team_preview = false;
    state.set_conditional_mechanics();

    let spe1 = state.side_one.get_active_immutable().speed;
    let spe2 = state.side_two.get_active_immutable().speed;
    let first_s1 = if spe1 == spe2 {
        rng.random_bool(0.5)
    } else {
        spe1 > spe2
    };
    let mut ins = StateInstructions::default();
    if first_s1 {
        ability_on_switch_in(&mut state, &SideReference::SideOne, &mut ins);
        state.apply_instructions(&ins.instruction_list);
        let mut ins2 = StateInstructions::default();
        ability_on_switch_in(&mut state, &SideReference::SideTwo, &mut ins2);
        state.apply_instructions(&ins2.instruction_list);
    } else {
        ability_on_switch_in(&mut state, &SideReference::SideTwo, &mut ins);
        state.apply_instructions(&ins.instruction_list);
        let mut ins2 = StateInstructions::default();
        ability_on_switch_in(&mut state, &SideReference::SideOne, &mut ins2);
        state.apply_instructions(&ins2.instruction_list);
    }
    state
}

fn pick_move(results: &[MctsSideResult], sample_temp: bool, rng: &mut StdRng) -> MoveChoice {
    if results.len() == 1 {
        return results[0].move_choice;
    }
    if sample_temp {
        let total: u64 = results.iter().map(|r| r.visits as u64).sum();
        if total > 0 {
            let mut draw = rng.random_range(0..total);
            for r in results {
                let v = r.visits as u64;
                if draw < v {
                    return r.move_choice;
                }
                draw -= v;
            }
        }
    }
    results
        .iter()
        .max_by_key(|r| r.visits)
        .expect("non-empty mcts results")
        .move_choice
}

fn root_q_s1(results: &[MctsSideResult]) -> f32 {
    let mut tot_v: f64 = 0.0;
    let mut tot_s: f64 = 0.0;
    for r in results {
        tot_v += r.visits as f64;
        tot_s += r.total_score as f64;
    }
    if tot_v > 0.0 {
        (tot_s / tot_v).clamp(0.0, 1.0) as f32
    } else {
        0.5
    }
}

fn encode_record(
    buf: &mut Vec<u8>,
    game_id: u32,
    pos: &PendingPos,
    flags: u16,
    outcome_z: f32,
) {
    buf.extend_from_slice(&game_id.to_le_bytes());
    buf.extend_from_slice(&pos.turn.to_le_bytes());
    buf.extend_from_slice(&flags.to_le_bytes());
    buf.extend_from_slice(&pos.mcts_q.to_le_bytes());
    buf.extend_from_slice(&outcome_z.to_le_bytes());
    for v in &pos.feat.s1_sp {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    for v in &pos.feat.s2_sp {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    buf.extend_from_slice(&pos.feat.s1_tera);
    buf.extend_from_slice(&pos.feat.s2_tera);
    for slot in &pos.feat.s1_num {
        for v in slot {
            buf.extend_from_slice(&v.to_le_bytes());
        }
    }
    for slot in &pos.feat.s2_num {
        for v in slot {
            buf.extend_from_slice(&v.to_le_bytes());
        }
    }
    for v in &pos.feat.s1_cond {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    for v in &pos.feat.s2_cond {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    for v in &pos.feat.field {
        buf.extend_from_slice(&v.to_le_bytes());
    }
}

fn main() {
    let args = Args::parse();
    let teams = Arc::new(load_teams(&args.teams));
    let focus_idx = args
        .focus_team
        .as_ref()
        .and_then(|name| teams.iter().position(|t| &t.name == name));
    if let Some(ref name) = args.focus_team {
        assert!(focus_idx.is_some(), "focus_team '{}' not found in {}", name, args.teams);
    }

    let out_file = File::create(&args.out)
        .unwrap_or_else(|e| panic!("failed to create {}: {}", args.out, e));
    let mut writer = BufWriter::with_capacity(1 << 20, out_file);
    writer.write_all(MAGIC_SPV3).unwrap();
    writer.write_all(&(RECORD_BYTES as u32).to_le_bytes()).unwrap();
    writer.write_all(&SPV3_VERSION.to_le_bytes()).unwrap();
    let writer = Arc::new(Mutex::new(writer));

    let next_game = Arc::new(AtomicU32::new(0));
    let stats = Arc::new(Stats::default());
    let t_start = Instant::now();
    let n_threads = args.threads.max(1);
    let max_time = Duration::from_secs(60);

    let mut handles = Vec::with_capacity(n_threads);
    for tid in 0..n_threads {
        let teams = Arc::clone(&teams);
        let writer = Arc::clone(&writer);
        let next_game = Arc::clone(&next_game);
        let stats = Arc::clone(&stats);
        let total_games = args.games;
        let iters = args.iters;
        let max_turns = args.max_turns;
        let temp_turns = args.temp_turns;
        let focus_prob = args.focus_prob;
        let seed = args.seed ^ ((tid as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15));

        handles.push(thread::spawn(move || {
            let mut rng = StdRng::seed_from_u64(seed);
            let mut game_buf = Vec::with_capacity(RECORD_BYTES * 80);

            loop {
                let game_id = next_game.fetch_add(1, Ordering::Relaxed);
                if game_id >= total_games {
                    break;
                }

                let n_teams = teams.len();
                let (i1, i2) = if let Some(fi) = focus_idx {
                    if n_teams > 1 && rng.random_bool(focus_prob.clamp(0.0, 1.0)) {
                        let mut other = rng.random_range(0..n_teams - 1);
                        if other >= fi {
                            other += 1;
                        }
                        if rng.random_bool(0.5) {
                            (fi, other)
                        } else {
                            (other, fi)
                        }
                    } else if n_teams > 1 {
                        let a = rng.random_range(0..n_teams);
                        let mut b = rng.random_range(0..n_teams - 1);
                        if b >= a {
                            b += 1;
                        }
                        (a, b)
                    } else {
                        (0, 0)
                    }
                } else if n_teams > 1 {
                    let a = rng.random_range(0..n_teams);
                    let mut b = rng.random_range(0..n_teams - 1);
                    if b >= a {
                        b += 1;
                    }
                    (a, b)
                } else {
                    (0, 0)
                };

                let mut state = init_game_state(&teams[i1].side, &teams[i2].side, &mut rng);
                let mut positions: Vec<PendingPos> = Vec::with_capacity(64);
                let mut turns_played: u16 = 0;
                let mut over = 0.0f32;
                let mut tera_used = false;

                for turn in 1..=max_turns {
                    over = state.battle_is_over();
                    if over != 0.0 {
                        break;
                    }
                    let (s1_opts, s2_opts) = state.get_all_options();
                    if s1_opts.is_empty() || s2_opts.is_empty() {
                        break;
                    }

                    let res = perform_mcts(&mut state, s1_opts.clone(), s2_opts.clone(), max_time, iters);
                    if res.s1.is_empty() || res.s2.is_empty() {
                        break;
                    }
                    let q1 = root_q_s1(&res.s1);
                    if !state.side_one.force_switch
                        && !state.side_two.force_switch
                        && (s1_opts.len() > 1 || s2_opts.len() > 1)
                    {
                        positions.push(PendingPos {
                            turn,
                            mcts_q: q1,
                            feat: extract_v3_features(&state),
                        });
                    }

                    let use_temp = turn <= temp_turns;
                    let s1_mv = pick_move(&res.s1, use_temp, &mut rng);
                    let s2_mv = pick_move(&res.s2, use_temp, &mut rng);
                    if matches!(s1_mv, MoveChoice::MoveTera(_))
                        || matches!(s2_mv, MoveChoice::MoveTera(_))
                    {
                        tera_used = true;
                    }

                    let branches = generate_instructions_from_move_pair(
                        &mut state,
                        &s1_mv,
                        &s2_mv,
                        true,
                    );
                    if branches.is_empty() {
                        break;
                    }
                    let total_pct: f32 = branches.iter().map(|b| b.percentage).sum();
                    let mut chosen_idx = branches.len() - 1;
                    if total_pct > 0.0 {
                        let mut r = rng.random::<f32>() * total_pct;
                        for (idx, br) in branches.iter().enumerate() {
                            if r <= br.percentage {
                                chosen_idx = idx;
                                break;
                            }
                            r -= br.percentage;
                        }
                    }
                    state.apply_instructions(&branches[chosen_idx].instruction_list);
                    turns_played = turn;
                }

                let is_capped = over == 0.0;
                let outcome_z = if over > 0.0 {
                    1.0
                } else if over < 0.0 {
                    0.0
                } else {
                    sigmoid_mcts(evaluate(&state))
                };

                let mut flags: u16 = 0;
                if is_capped {
                    flags |= 1;
                }
                let f1 = focus_idx == Some(i1);
                let f2 = focus_idx == Some(i2);
                if f1 {
                    flags |= 2;
                }
                if f2 {
                    flags |= 4;
                }
                if tera_used {
                    flags |= 8;
                }

                game_buf.clear();
                for p in &positions {
                    encode_record(&mut game_buf, game_id, p, flags, outcome_z);
                }
                if !game_buf.is_empty() {
                    let mut w = writer.lock().unwrap();
                    w.write_all(&game_buf).unwrap();
                }

                stats.games.fetch_add(1, Ordering::Relaxed);
                stats.positions.fetch_add(positions.len() as u64, Ordering::Relaxed);
                stats.total_turns.fetch_add(turns_played as u64, Ordering::Relaxed);
                if is_capped {
                    stats.capped.fetch_add(1, Ordering::Relaxed);
                } else {
                    stats.decisive.fetch_add(1, Ordering::Relaxed);
                }
                if tera_used {
                    stats.tera_games.fetch_add(1, Ordering::Relaxed);
                }
                if f1 ^ f2 {
                    stats.focus_games.fetch_add(1, Ordering::Relaxed);
                    if (f1 && outcome_z > 0.5) || (f2 && outcome_z < 0.5) {
                        stats.focus_wins.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        }));
    }

    for h in handles {
        h.join().expect("worker thread panicked");
    }
    writer.lock().unwrap().flush().unwrap();

    let elapsed_s = t_start.elapsed().as_secs_f64();
    let vcpu_hrs = (elapsed_s * n_threads as f64) / 3600.0;
    let games = stats.games.load(Ordering::Relaxed);
    let pos = stats.positions.load(Ordering::Relaxed);
    let turns = stats.total_turns.load(Ordering::Relaxed);
    let decisive = stats.decisive.load(Ordering::Relaxed);
    let capped = stats.capped.load(Ordering::Relaxed);
    let tera_g = stats.tera_games.load(Ordering::Relaxed);
    let f_games = stats.focus_games.load(Ordering::Relaxed);
    let f_wins = stats.focus_wins.load(Ordering::Relaxed);
    let fbytes = std::fs::metadata(&args.out).map(|m| m.len()).unwrap_or(0);

    println!("=== SELFPLAY SUMMARY ===");
    println!("teams={} games={} positions={} iters={} threads={} record_bytes={}",
        teams.len(), games, pos, args.iters, n_threads, RECORD_BYTES);
    println!("wall_s={:.2} vcpu_hrs={:.5} games_per_vcpu_hr={:.1} pos_per_vcpu_hr={:.0}",
        elapsed_s, vcpu_hrs, games as f64 / vcpu_hrs.max(1e-9), pos as f64 / vcpu_hrs.max(1e-9));
    println!("avg_turns={:.1} decisive={}/{} ({:.1}%) capped={} tera_games={}/{} ({:.1}%)",
        turns as f64 / games.max(1) as f64,
        decisive, games, 100.0 * decisive as f64 / games.max(1) as f64,
        capped,
        tera_g, games, 100.0 * tera_g as f64 / games.max(1) as f64);
    if f_games > 0 {
        println!("focus_wr={}/{} ({:.1}%)", f_wins, f_games, 100.0 * f_wins as f64 / f_games as f64);
    }
    println!("out={} bytes={} ({:.1} KB/game)",
        args.out, fbytes, (fbytes as f64 / 1024.0) / games.max(1) as f64);
}
