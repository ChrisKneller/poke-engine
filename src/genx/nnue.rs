//! Zero-allocation, exact-antisymmetric Siamese NNUE leaf evaluator (format `NNUEV3`).
//!
//! Opt-in via `POKE_ENGINE_NNUE_BLEND` (`0.0..=1.0`, default `0.0`) and
//! `POKE_ENGINE_NNUE_PATH` (default `/app/models/value_nnue_v3.bin`).

use super::state::{PokemonVolatileStatus, Terrain, Weather};
use crate::choices::Choices;
use crate::pokemon::PokemonName;
use crate::state::{PokemonStatus, PokemonType, Side, State};
use std::str::FromStr;
use std::sync::OnceLock;

const MAGIC_V3: &[u8; 8] = b"NNUEV3\0\0";
pub const MON_DENSE: usize = 24;
pub const SIDE_COND: usize = 13;
pub const FIELD_DIM: usize = 9;

#[derive(Clone, Debug)]
pub struct V3RawFeatures {
    pub s1_sp: [i16; 6],
    pub s2_sp: [i16; 6],
    pub s1_tera: [u8; 6],
    pub s2_tera: [u8; 6],
    pub s1_num: [[f32; MON_DENSE]; 6],
    pub s2_num: [[f32; MON_DENSE]; 6],
    pub s1_cond: [f32; SIDE_COND],
    pub s2_cond: [f32; SIDE_COND],
    pub field: [f32; FIELD_DIM],
}

#[inline]
fn extract_side_raw(
    side: &Side,
    sp_out: &mut [i16; 6],
    tera_out: &mut [u8; 6],
    nums: &mut [[f32; MON_DENSE]; 6],
    cond: &mut [f32; SIDE_COND],
) {
    let act_idx = side.active_index as usize;
    let mut any_tera = false;
    let mut alive_cnt = 0.0f32;
    let mut hp_sum = 0.0f32;
    let mut act_hp = 0.0f32;

    let vols = &side.volatile_statuses;
    let has_sub = vols.contains(&PokemonVolatileStatus::SUBSTITUTE);
    let has_taunt = vols.contains(&PokemonVolatileStatus::TAUNT);
    let has_encore = vols.contains(&PokemonVolatileStatus::ENCORE);
    let has_trapped = vols.contains(&PokemonVolatileStatus::PARTIALLYTRAPPED)
        || vols.contains(&PokemonVolatileStatus::TRAPPED);
    let has_seed = vols.contains(&PokemonVolatileStatus::LEECHSEED);
    let has_salt = vols.contains(&PokemonVolatileStatus::SALTCURE);

    let atk_b = side.attack_boost as f32 / 6.0;
    let def_b = side.defense_boost as f32 / 6.0;
    let spa_b = side.special_attack_boost as f32 / 6.0;
    let spd_b = side.special_defense_boost as f32 / 6.0;
    let spe_b = side.speed_boost as f32 / 6.0;
    let acc_b = side.accuracy_boost as f32 / 6.0;

    for (slot, pkmn) in side.pokemon.pkmn.iter().enumerate() {
        let hp_f = if pkmn.maxhp > 0 && pkmn.hp > 0 {
            (pkmn.hp as f32 / pkmn.maxhp as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let alive = hp_f > 0.0;
        let is_act = slot == act_idx;
        if pkmn.terastallized {
            any_tera = true;
        }
        if alive {
            alive_cnt += 1.0;
        }
        hp_sum += hp_f;
        if is_act {
            act_hp = hp_f;
        }

        sp_out[slot] = pkmn.id as i16;
        tera_out[slot] = if pkmn.terastallized {
            pkmn.tera_type as u8
        } else {
            0
        };

        let mut rec_spent = 0i8;
        for mv in pkmn.moves.into_iter() {
            let base_pp = recovery_base_pp(mv.id);
            if base_pp > 0 {
                let spent = (base_pp - mv.pp).max(0);
                if spent > rec_spent {
                    rec_spent = spent;
                }
            }
        }

        let n = &mut nums[slot];
        n[0] = hp_f;
        n[1] = hp_f * hp_f;
        n[2] = if alive { 1.0 } else { 0.0 };
        n[3] = if is_act { 1.0 } else { 0.0 };
        n[4] = if pkmn.terastallized { 1.0 } else { 0.0 };
        match pkmn.status {
            PokemonStatus::BURN => n[5] = 1.0,
            PokemonStatus::PARALYZE => n[6] = 1.0,
            PokemonStatus::SLEEP => n[7] = 1.0,
            PokemonStatus::POISON => n[8] = 1.0,
            PokemonStatus::TOXIC => n[9] = 1.0,
            PokemonStatus::FREEZE => n[10] = 1.0,
            PokemonStatus::NONE => {}
        }
        if is_act {
            n[11] = atk_b;
            n[12] = def_b;
            n[13] = spa_b;
            n[14] = spd_b;
            n[15] = spe_b;
            n[16] = acc_b;
            n[17] = if has_sub { 1.0 } else { 0.0 };
            n[18] = if has_taunt { 1.0 } else { 0.0 };
            n[19] = if has_encore { 1.0 } else { 0.0 };
            n[20] = if has_trapped { 1.0 } else { 0.0 };
            n[21] = if has_seed { 1.0 } else { 0.0 };
            n[22] = if has_salt { 1.0 } else { 0.0 };
        }
        n[23] = (rec_spent as f32 / 8.0).min(1.0);
    }

    let sc = &side.side_conditions;
    *cond = [
        if sc.stealth_rock > 0 { 1.0 } else { 0.0 },
        (sc.spikes.clamp(0, 3) as f32) / 3.0,
        (sc.toxic_spikes.clamp(0, 2) as f32) / 2.0,
        if sc.sticky_web > 0 { 1.0 } else { 0.0 },
        if sc.reflect > 0 { 1.0 } else { 0.0 },
        if sc.light_screen > 0 { 1.0 } else { 0.0 },
        if sc.aurora_veil > 0 { 1.0 } else { 0.0 },
        if any_tera { 0.0 } else { 1.0 },
        alive_cnt / 6.0,
        hp_sum / 6.0,
        act_hp,
        if side.wish.0 > 0 && side.wish.1 > 0 { 1.0 } else { 0.0 },
        if sc.tailwind > 0 { 1.0 } else { 0.0 },
    ];
}

#[inline]
fn extract_field_raw(state: &State, field: &mut [f32; FIELD_DIM]) {
    match state.get_weather() {
        Weather::SUN | Weather::HARSHSUN => field[0] = 1.0,
        Weather::RAIN | Weather::HEAVYRAIN => field[1] = 1.0,
        Weather::SAND => field[2] = 1.0,
        Weather::SNOW | Weather::HAIL => field[3] = 1.0,
        _ => {}
    }
    match state.get_terrain() {
        Terrain::ELECTRICTERRAIN => field[4] = 1.0,
        Terrain::GRASSYTERRAIN => field[5] = 1.0,
        Terrain::MISTYTERRAIN => field[6] = 1.0,
        Terrain::PSYCHICTERRAIN => field[7] = 1.0,
        Terrain::NONE => {}
    }
    if state.trick_room.active {
        field[8] = 1.0;
    }
}

pub fn extract_v3_features(state: &State) -> V3RawFeatures {
    let mut f = V3RawFeatures {
        s1_sp: [0; 6],
        s2_sp: [0; 6],
        s1_tera: [0; 6],
        s2_tera: [0; 6],
        s1_num: [[0.0; MON_DENSE]; 6],
        s2_num: [[0.0; MON_DENSE]; 6],
        s1_cond: [0.0; SIDE_COND],
        s2_cond: [0.0; SIDE_COND],
        field: [0.0; FIELD_DIM],
    };
    extract_side_raw(&state.side_one, &mut f.s1_sp, &mut f.s1_tera, &mut f.s1_num, &mut f.s1_cond);
    extract_side_raw(&state.side_two, &mut f.s2_sp, &mut f.s2_tera, &mut f.s2_num, &mut f.s2_cond);
    extract_field_raw(state, &mut f.field);
    f
}

const MAX_MON_IN: usize = 64;
const MAX_MON_H: usize = 64;
const MAX_SIDE_IN: usize = MAX_MON_H * 2 + SIDE_COND;
const MAX_SIDE_H: usize = 64;
const MAX_HEAD_IN: usize = MAX_SIDE_H * 2 + FIELD_DIM;
const MAX_HEAD_H: usize = 64;

pub struct NnueModel {
    n_species: usize,
    n_types: usize,
    emb_sp_dim: usize,
    emb_tera_dim: usize,
    mon_in: usize,
    mon_h: usize,
    side_in: usize,
    side_h: usize,
    head_in: usize,
    head_h: usize,

    lut_species: Vec<u16>,
    lut_type: [u16; 32],

    emb_species: Vec<f32>,
    emb_tera: Vec<f32>,
    mon_w: Vec<f32>,
    mon_b: Vec<f32>,
    side_w: Vec<f32>,
    side_b: Vec<f32>,
    head1_w: Vec<f32>,
    head1_b: Vec<f32>,
    head2_w: Vec<f32>,
    head2_b: f32,
}

#[inline]
fn clamped_relu(x: f32) -> f32 {
    if x <= 0.0 {
        0.0
    } else if x >= 1.0 {
        1.0
    } else {
        x
    }
}

#[inline]
fn read_u32(bytes: &[u8], off: &mut usize) -> Option<u32> {
    if *off + 4 > bytes.len() {
        return None;
    }
    let arr = [bytes[*off], bytes[*off + 1], bytes[*off + 2], bytes[*off + 3]];
    *off += 4;
    Some(u32::from_le_bytes(arr))
}

fn read_table(bytes: &[u8], off: &mut usize) -> Option<Vec<String>> {
    let len = read_u32(bytes, off)? as usize;
    if *off + len > bytes.len() {
        return None;
    }
    let s = std::str::from_utf8(&bytes[*off..*off + len]).ok()?;
    *off += len;
    Some(s.split('\n').map(|x| x.to_string()).collect())
}

fn read_f32_vec(bytes: &[u8], off: &mut usize, count: usize) -> Option<Vec<f32>> {
    let nbytes = count.checked_mul(4)?;
    if *off + nbytes > bytes.len() {
        return None;
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let p = *off + i * 4;
        out.push(f32::from_le_bytes([bytes[p], bytes[p + 1], bytes[p + 2], bytes[p + 3]]));
    }
    *off += nbytes;
    Some(out)
}

#[inline]
fn recovery_base_pp(id: Choices) -> i8 {
    match id {
        Choices::RECOVER
        | Choices::MOONLIGHT
        | Choices::SOFTBOILED
        | Choices::SLACKOFF
        | Choices::ROOST
        | Choices::SYNTHESIS
        | Choices::MORNINGSUN
        | Choices::SHOREUP
        | Choices::MILKDRINK
        | Choices::HEALORDER
        | Choices::REST => 8,
        Choices::WISH
        | Choices::STRENGTHSAP
        | Choices::JUNGLEHEALING
        | Choices::LIFEDEW
        | Choices::LUNARBLESSING => 16,
        _ => 0,
    }
}

impl NnueModel {
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 8 + 10 * 4 || &bytes[..8] != MAGIC_V3 {
            return None;
        }
        let mut off = 8;
        let n_species = read_u32(bytes, &mut off)? as usize;
        let n_types = read_u32(bytes, &mut off)? as usize;
        let emb_sp_dim = read_u32(bytes, &mut off)? as usize;
        let emb_tera_dim = read_u32(bytes, &mut off)? as usize;
        let mon_h = read_u32(bytes, &mut off)? as usize;
        let side_h = read_u32(bytes, &mut off)? as usize;
        let head_h = read_u32(bytes, &mut off)? as usize;
        let mon_dense = read_u32(bytes, &mut off)? as usize;
        let side_cond = read_u32(bytes, &mut off)? as usize;
        let field_dim = read_u32(bytes, &mut off)? as usize;

        if mon_dense != MON_DENSE || side_cond != SIDE_COND || field_dim != FIELD_DIM {
            return None;
        }
        let mon_in = emb_sp_dim + emb_tera_dim + MON_DENSE;
        let side_in = mon_h * 2 + SIDE_COND;
        let head_in = side_h * 2 + FIELD_DIM;
        if mon_in > MAX_MON_IN
            || mon_h > MAX_MON_H
            || side_in > MAX_SIDE_IN
            || side_h > MAX_SIDE_H
            || head_in > MAX_HEAD_IN
            || head_h > MAX_HEAD_H
        {
            return None;
        }

        let sp_names = read_table(bytes, &mut off)?;
        let tp_names = read_table(bytes, &mut off)?;

        let emb_species = read_f32_vec(bytes, &mut off, n_species * emb_sp_dim)?;
        let emb_tera = read_f32_vec(bytes, &mut off, n_types * emb_tera_dim)?;
        let mon_w = read_f32_vec(bytes, &mut off, mon_h * mon_in)?;
        let mon_b = read_f32_vec(bytes, &mut off, mon_h)?;
        let side_w = read_f32_vec(bytes, &mut off, side_h * side_in)?;
        let side_b = read_f32_vec(bytes, &mut off, side_h)?;
        let head1_w = read_f32_vec(bytes, &mut off, head_h * head_in)?;
        let head1_b = read_f32_vec(bytes, &mut off, head_h)?;
        let head2_w = read_f32_vec(bytes, &mut off, head_h)?;
        let head2_b = read_f32_vec(bytes, &mut off, 1)?[0];

        let mut lut_species = vec![0u16; 2048];
        for (i, nm) in sp_names.iter().enumerate() {
            if i == 0 || nm.is_empty() || nm == "<unk>" || nm == "none" {
                continue;
            }
            if let Ok(pk) = PokemonName::from_str(nm) {
                if pk != PokemonName::NONE {
                    let idx = pk as i16 as usize;
                    if idx < lut_species.len() {
                        lut_species[idx] = i as u16;
                    }
                }
            }
        }
        let mut lut_type = [0u16; 32];
        for (i, nm) in tp_names.iter().enumerate() {
            if i == 0 || nm.is_empty() || nm == "<unk>" || nm == "typeless" {
                continue;
            }
            if let Ok(tp) = PokemonType::from_str(nm) {
                if tp != PokemonType::TYPELESS {
                    let idx = tp as u8 as usize;
                    if idx < lut_type.len() {
                        lut_type[idx] = i as u16;
                    }
                }
            }
        }

        Some(Self {
            n_species,
            n_types,
            emb_sp_dim,
            emb_tera_dim,
            mon_in,
            mon_h,
            side_in,
            side_h,
            head_in,
            head_h,
            lut_species,
            lut_type,
            emb_species,
            emb_tera,
            mon_w,
            mon_b,
            side_w,
            side_b,
            head1_w,
            head1_b,
            head2_w,
            head2_b,
        })
    }

    pub fn from_file(path: &str) -> Option<Self> {
        let bytes = std::fs::read(path).ok()?;
        Self::from_bytes(&bytes)
    }

    #[inline]
    fn linear_clamped(
        input: &[f32],
        w: &[f32],
        b: &[f32],
        in_dim: usize,
        out_dim: usize,
        out: &mut [f32],
    ) {
        for o in 0..out_dim {
            let row = &w[o * in_dim..(o + 1) * in_dim];
            let mut lanes = [0.0f32; 8];
            let mut r_chunks = row.chunks_exact(8);
            let mut i_chunks = input.chunks_exact(8);
            for (rc, ic) in r_chunks.by_ref().zip(i_chunks.by_ref()) {
                lanes[0] += rc[0] * ic[0];
                lanes[1] += rc[1] * ic[1];
                lanes[2] += rc[2] * ic[2];
                lanes[3] += rc[3] * ic[3];
                lanes[4] += rc[4] * ic[4];
                lanes[5] += rc[5] * ic[5];
                lanes[6] += rc[6] * ic[6];
                lanes[7] += rc[7] * ic[7];
            }
            let mut acc = b[o]
                + (lanes[0] + lanes[1])
                + (lanes[2] + lanes[3])
                + (lanes[4] + lanes[5])
                + (lanes[6] + lanes[7]);
            for (&rv, &iv) in r_chunks.remainder().iter().zip(i_chunks.remainder().iter()) {
                acc += rv * iv;
            }
            out[o] = clamped_relu(acc);
        }
    }

    #[cfg(test)]
    #[inline]
    fn eval_raw_tensors(
        &self,
        s1_sp: &[usize; 6],
        s1_tera: &[usize; 6],
        s1_num: &[[f32; MON_DENSE]; 6],
        s1_cond: &[f32; SIDE_COND],
        s2_sp: &[usize; 6],
        s2_tera: &[usize; 6],
        s2_num: &[[f32; MON_DENSE]; 6],
        s2_cond: &[f32; SIDE_COND],
        field: &[f32; FIELD_DIM],
    ) -> f32 {
        let mut h1 = [0.0f32; MAX_SIDE_H];
        let mut h2 = [0.0f32; MAX_SIDE_H];
        self.encode_side_raw(s1_sp, s1_tera, s1_num, s1_cond, &mut h1);
        self.encode_side_raw(s2_sp, s2_tera, s2_num, s2_cond, &mut h2);
        0.5 * (self.score_dir(&h1, &h2, field) - self.score_dir(&h2, &h1, field))
    }

    #[inline]
    fn encode_side_raw(
        &self,
        sps: &[usize; 6],
        teras: &[usize; 6],
        nums: &[[f32; MON_DENSE]; 6],
        cond: &[f32; SIDE_COND],
        out: &mut [f32; MAX_SIDE_H],
    ) {
        let mut h_act = [0.0f32; MAX_MON_H];
        let mut h_pool = [0.0f32; MAX_MON_H];
        let mut mon_in_buf = [0.0f32; MAX_MON_IN];
        let mut m_out = [0.0f32; MAX_MON_H];

        for slot in 0..6 {
            let alive = nums[slot][2];
            let is_act = nums[slot][3];
            if alive == 0.0 && is_act == 0.0 {
                continue;
            }
            let sp_id = sps[slot].min(self.n_species - 1);
            let tp_id = teras[slot].min(self.n_types - 1);
            let sp_sl = &self.emb_species[sp_id * self.emb_sp_dim..(sp_id + 1) * self.emb_sp_dim];
            let tp_sl = &self.emb_tera[tp_id * self.emb_tera_dim..(tp_id + 1) * self.emb_tera_dim];
            mon_in_buf[..self.emb_sp_dim].copy_from_slice(sp_sl);
            mon_in_buf[self.emb_sp_dim..self.emb_sp_dim + self.emb_tera_dim].copy_from_slice(tp_sl);
            let num_off = self.emb_sp_dim + self.emb_tera_dim;
            mon_in_buf[num_off..num_off + MON_DENSE].copy_from_slice(&nums[slot]);

            Self::linear_clamped(
                &mon_in_buf[..self.mon_in],
                &self.mon_w,
                &self.mon_b,
                self.mon_in,
                self.mon_h,
                &mut m_out[..self.mon_h],
            );
            for j in 0..self.mon_h {
                let v = m_out[j];
                h_act[j] += v * is_act;
                h_pool[j] += v * alive;
            }
        }

        let inv6 = 1.0 / 6.0;
        let mut s_in = [0.0f32; MAX_SIDE_IN];
        s_in[..self.mon_h].copy_from_slice(&h_act[..self.mon_h]);
        for j in 0..self.mon_h {
            s_in[self.mon_h + j] = h_pool[j] * inv6;
        }
        s_in[self.mon_h * 2..self.mon_h * 2 + SIDE_COND].copy_from_slice(cond);
        Self::linear_clamped(
            &s_in[..self.side_in],
            &self.side_w,
            &self.side_b,
            self.side_in,
            self.side_h,
            &mut out[..self.side_h],
        );
    }

    #[inline]
    fn score_dir(&self, h1: &[f32; MAX_SIDE_H], h2: &[f32; MAX_SIDE_H], field: &[f32; FIELD_DIM]) -> f32 {
        let mut x = [0.0f32; MAX_HEAD_IN];
        x[..self.side_h].copy_from_slice(&h1[..self.side_h]);
        x[self.side_h..self.side_h * 2].copy_from_slice(&h2[..self.side_h]);
        x[self.side_h * 2..self.side_h * 2 + FIELD_DIM].copy_from_slice(field);

        let mut z = [0.0f32; MAX_HEAD_H];
        Self::linear_clamped(
            &x[..self.head_in],
            &self.head1_w,
            &self.head1_b,
            self.head_in,
            self.head_h,
            &mut z[..self.head_h],
        );
        let mut acc = self.head2_b;
        for j in 0..self.head_h {
            acc += self.head2_w[j] * z[j];
        }
        acc
    }

    #[inline]
    fn extract_side(&self, side: &Side, out: &mut [f32; MAX_SIDE_H]) {
        let mut raw_sp = [0i16; 6];
        let mut raw_tera = [0u8; 6];
        let mut nums = [[0.0f32; MON_DENSE]; 6];
        let mut cond = [0.0f32; SIDE_COND];
        extract_side_raw(side, &mut raw_sp, &mut raw_tera, &mut nums, &mut cond);

        let mut sps = [0usize; 6];
        let mut teras = [0usize; 6];
        for slot in 0..6 {
            let sp_k = raw_sp[slot] as usize;
            sps[slot] = self.lut_species.get(sp_k).copied().unwrap_or(0) as usize;
            if raw_tera[slot] != 0 {
                teras[slot] = self.lut_type[(raw_tera[slot] as usize).min(31)] as usize;
            }
        }
        self.encode_side_raw(&sps, &teras, &nums, &cond, out);
    }

    #[inline]
    pub fn evaluate_state(&self, state: &State) -> f32 {
        let mut h1 = [0.0f32; MAX_SIDE_H];
        let mut h2 = [0.0f32; MAX_SIDE_H];
        self.extract_side(&state.side_one, &mut h1);
        self.extract_side(&state.side_two, &mut h2);

        let mut field = [0.0f32; FIELD_DIM];
        extract_field_raw(state, &mut field);
        0.5 * (self.score_dir(&h1, &h2, &field) - self.score_dir(&h2, &h1, &field))
    }
}

pub fn nnue_blend() -> f32 {
    static B: OnceLock<f32> = OnceLock::new();
    *B.get_or_init(|| {
        std::env::var("POKE_ENGINE_NNUE_BLEND")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
            .unwrap_or(0.0)
    })
}

pub fn nnue_model() -> Option<&'static NnueModel> {
    static M: OnceLock<Option<NnueModel>> = OnceLock::new();
    M.get_or_init(|| {
        let path = std::env::var("POKE_ENGINE_NNUE_PATH")
            .unwrap_or_else(|_| "/app/models/value_nnue_v3.bin".to_string());
        NnueModel::from_file(&path)
    })
    .as_ref()
}

#[inline]
pub fn nnue_eval(state: &State) -> Option<f32> {
    nnue_model().map(|m| m.evaluate_state(state))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_f32_array(s: &str) -> Vec<f32> {
        s.split(',').filter_map(|tok| tok.trim().parse::<f32>().ok()).collect()
    }

    fn parse_usize_arr6(s: &str) -> [usize; 6] {
        let vals: Vec<usize> = s.split(',').filter_map(|tok| tok.trim().parse::<usize>().ok()).collect();
        assert_eq!(vals.len(), 6);
        [vals[0], vals[1], vals[2], vals[3], vals[4], vals[5]]
    }

    fn find_field_slice<'a>(obj: &'a str, key: &str) -> &'a str {
        let pat = format!("\"{}\":", key);
        let start = obj.find(&pat).unwrap() + pat.len();
        let rest = obj[start..].trim_start();
        if let Some(after) = rest.strip_prefix('[') {
            let mut depth = 1i32;
            for (i, ch) in after.char_indices() {
                if ch == '[' { depth += 1; }
                else if ch == ']' {
                    depth -= 1;
                    if depth == 0 { return &after[..i]; }
                }
            }
            panic!("unclosed array for {}", key);
        } else {
            let end = rest.find(|c| c == ',' || c == '}').unwrap_or(rest.len());
            rest[..end].trim()
        }
    }

    fn parse_num6(s: &str) -> [[f32; MON_DENSE]; 6] {
        let mut out = [[0.0f32; MON_DENSE]; 6];
        for (i, row) in s.split("],").enumerate().take(6) {
            let clean = row.replace(['[', ']'], "");
            let vals = parse_f32_array(&clean);
            assert_eq!(vals.len(), MON_DENSE);
            out[i].copy_from_slice(&vals);
        }
        out
    }

    fn parse_arr<const N: usize>(s: &str) -> [f32; N] {
        let vals = parse_f32_array(s);
        assert_eq!(vals.len(), N);
        let mut out = [0.0f32; N];
        out.copy_from_slice(&vals);
        out
    }

    #[test]
    fn golden_parity_and_antisymmetry_v3() {
        let bin_path = "value_nnue_v3.bin";
        let gold_path = "value_nnue_v3_golden.json";
        if !std::path::Path::new(bin_path).exists() || !std::path::Path::new(gold_path).exists() {
            return;
        }
        let model = NnueModel::from_file(bin_path).expect("failed to load value_nnue_v3.bin");
        let raw = std::fs::read_to_string(gold_path).unwrap();
        let trimmed = raw.trim().strip_prefix('[').unwrap().strip_suffix(']').unwrap();
        let mut max_diff = 0.0f32;
        let mut max_asym = 0.0f32;
        let mut count = 0usize;
        for chunk in trimmed.split("},") {
            let obj = if chunk.ends_with('}') { chunk.to_string() } else { format!("{}}}", chunk) };
            let s1_sp = parse_usize_arr6(find_field_slice(&obj, "s1_sp"));
            let s1_tera = parse_usize_arr6(find_field_slice(&obj, "s1_tera"));
            let s1_num = parse_num6(find_field_slice(&obj, "s1_num"));
            let s1_cond = parse_arr::<SIDE_COND>(find_field_slice(&obj, "s1_cond"));
            let s2_sp = parse_usize_arr6(find_field_slice(&obj, "s2_sp"));
            let s2_tera = parse_usize_arr6(find_field_slice(&obj, "s2_tera"));
            let s2_num = parse_num6(find_field_slice(&obj, "s2_num"));
            let s2_cond = parse_arr::<SIDE_COND>(find_field_slice(&obj, "s2_cond"));
            let field = parse_arr::<FIELD_DIM>(find_field_slice(&obj, "field"));
            let expected: f32 = find_field_slice(&obj, "logit").parse().unwrap();

            let fwd = model.eval_raw_tensors(&s1_sp, &s1_tera, &s1_num, &s1_cond, &s2_sp, &s2_tera, &s2_num, &s2_cond, &field);
            let rev = model.eval_raw_tensors(&s2_sp, &s2_tera, &s2_num, &s2_cond, &s1_sp, &s1_tera, &s1_num, &s1_cond, &field);
            max_diff = max_diff.max((fwd - expected).abs());
            max_asym = max_asym.max((fwd + rev).abs());
            count += 1;
        }
        assert_eq!(count, 32);
        assert!(max_diff < 1e-5, "golden parity max_diff={} >= 1e-5", max_diff);
        assert!(max_asym < 1e-6, "antisymmetry max_asym={} >= 1e-6", max_asym);
    }

    #[test]
    fn nnue_v3_state_eval_and_speed() {
        let mut st = State::default();
        st.side_one.pokemon.pkmn[0].id = PokemonName::HOOH;
        st.side_one.pokemon.pkmn[0].hp = 350;
        st.side_one.pokemon.pkmn[0].maxhp = 416;
        st.side_one.wish = (1, 200);
        st.side_two.pokemon.pkmn[0].id = PokemonName::KORAIDON;
        st.side_two.pokemon.pkmn[0].hp = 200;
        st.side_two.pokemon.pkmn[0].maxhp = 341;
        st.side_two.pokemon.pkmn[0].terastallized = true;
        st.side_two.pokemon.pkmn[0].tera_type = PokemonType::FIRE;

        let mut swapped = st.clone();
        std::mem::swap(&mut swapped.side_one, &mut swapped.side_two);

        if let Some(m) = NnueModel::from_file("value_nnue_v3.bin") {
            let v1 = m.evaluate_state(&st);
            let v2 = m.evaluate_state(&swapped);
            assert!((v1 + v2).abs() < 1e-6, "state antisym err: {}", (v1 + v2).abs());

            let t0 = std::time::Instant::now();
            let mut acc = 0.0f32;
            for _ in 0..100_000 {
                acc += m.evaluate_state(&st);
            }
            let us = t0.elapsed().as_secs_f64() * 1e6 / 100_000.0;
            println!("NNUEv3 leaf eval (100k avg): {:.3} us/eval (sink={})", us, acc);
        }
        let _ = super::super::evaluate::evaluate(&st);
    }
}
