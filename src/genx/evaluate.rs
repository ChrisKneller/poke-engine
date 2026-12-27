use super::abilities::Abilities;
use super::damage_calc::type_effectiveness_modifier;
use super::items::Items;
use super::state::PokemonVolatileStatus;
use crate::choices::{Choices, MoveCategory};
use crate::state::{LastUsedMove, Pokemon, PokemonBoostableStat, PokemonStatus, PokemonType, Side, State};
use std::sync::OnceLock;

const POKEMON_ALIVE: f32 = 30.0;
const POKEMON_HP: f32 = 100.0;
const USED_TERA: f32 = -35.0;

const POKEMON_ATTACK_BOOST: f32 = 30.0;
const POKEMON_DEFENSE_BOOST: f32 = 22.0;
const POKEMON_SPECIAL_ATTACK_BOOST: f32 = 30.0;
const POKEMON_SPECIAL_DEFENSE_BOOST: f32 = 22.0;
const POKEMON_SPEED_BOOST: f32 = 30.0;

// Positive multipliers keep meaningful marginal weight through +6 so MCTS does not
// treat high-stage setup (+3..+6) as nearly free. Negative multipliers stay gentler
// at -3..-6 because stat drops are cleared on switch-out.
const POKEMON_BOOST_MULTIPLIER_6: f32 = 4.6;
const POKEMON_BOOST_MULTIPLIER_5: f32 = 4.1;
const POKEMON_BOOST_MULTIPLIER_4: f32 = 3.5;
const POKEMON_BOOST_MULTIPLIER_3: f32 = 2.8;
const POKEMON_BOOST_MULTIPLIER_2: f32 = 2.0;
const POKEMON_BOOST_MULTIPLIER_1: f32 = 1.0;
const POKEMON_BOOST_MULTIPLIER_0: f32 = 0.0;
const POKEMON_BOOST_MULTIPLIER_NEG_1: f32 = -1.0;
const POKEMON_BOOST_MULTIPLIER_NEG_2: f32 = -2.0;
const POKEMON_BOOST_MULTIPLIER_NEG_3: f32 = -2.5;
const POKEMON_BOOST_MULTIPLIER_NEG_4: f32 = -3.0;
const POKEMON_BOOST_MULTIPLIER_NEG_5: f32 = -3.15;
const POKEMON_BOOST_MULTIPLIER_NEG_6: f32 = -3.3;

// Synergy bonuses for stacked defensive / multi-stat win-condition setup
const DUAL_DEFENSE_SYNERGY_PER_STAGE: f32 = 12.0;
const BULKY_OFFENSE_SYNERGY_PER_STAGE: f32 = 12.0;
const RECOVERY_DEFENSE_SYNERGY_PER_STAGE: f32 = 6.0;
const OFFENSE_SPEED_SYNERGY_PER_STAGE: f32 = 18.0;
const UNAWARE_BYPASS_SETUP_PER_STAGE: f32 = 12.0;

// Penalize scarce recovery PP (< 5) so stall/balance lines account for PP attrition
// (especially vs Pressure) instead of valuing 1 PP Recover the same as 8 PP.
const RECOVERY_PP_SCARCITY_THRESHOLD: i8 = 5;
const RECOVERY_PP_SCARCITY_PER_MISSING: f32 = -4.0;

const POKEMON_FROZEN: f32 = -40.0;
const POKEMON_ASLEEP: f32 = -25.0;
const POKEMON_PARALYZED: f32 = -25.0;
const POKEMON_TOXIC: f32 = -30.0;
const POKEMON_POISONED: f32 = -10.0;
const POKEMON_BURNED: f32 = -25.0;
const BURN_BASE_CHIP: f32 = -8.0;
const BURN_PHYSICAL_PER_MOVE: f32 = -18.0;
const BURN_MAX_PHYS_WEIGHT: f32 = 2.0;

const LEECH_SEED: f32 = -30.0;
const SALT_CURE: f32 = -25.0;
const SALT_CURE_WATER_STEEL: f32 = -40.0;
const SUBSTITUTE: f32 = 75.0;
const CONFUSION: f32 = -20.0;

const REFLECT: f32 = 25.0;
const LIGHT_SCREEN: f32 = 25.0;
const AURORA_VEIL: f32 = 40.0;
const SAFE_GUARD: f32 = 5.0;
const TAILWIND: f32 = 20.0;
const HEALING_WISH: f32 = 30.0;
const WISH: f32 = 25.0;

const STEALTH_ROCK: f32 = -10.0;
const SPIKES: f32 = -7.0;
const TOXIC_SPIKES: f32 = -7.0;
const STICKY_WEB: f32 = -25.0;

fn evaluate_poison(pokemon: &Pokemon, base_score: f32) -> f32 {
    match pokemon.ability {
        Abilities::POISONHEAL => 15.0,
        Abilities::GUTS
        | Abilities::MARVELSCALE
        | Abilities::QUICKFEET
        | Abilities::TOXICBOOST
        | Abilities::MAGICGUARD => 10.0,
        _ => base_score,
    }
}

pub(crate) fn burn_special_chip() -> f32 {
    static W: OnceLock<f32> = OnceLock::new();
    *W.get_or_init(|| {
        std::env::var("POKE_ENGINE_BURN_SPECIAL_CHIP")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(-25.0, 0.0))
            .unwrap_or(BURN_BASE_CHIP)
    })
}

fn evaluate_burned_with_special_chip(pokemon: &Pokemon, special_chip: f32) -> f32 {
    // burn is not as punishing in certain situations

    // guts, marvel scale, quick feet will result in a positive evaluation
    match pokemon.ability {
        Abilities::GUTS | Abilities::MARVELSCALE | Abilities::QUICKFEET => {
            return -2.0 * POKEMON_BURNED
        }
        _ => {}
    }

    let mut phys_weight: f32 = 0.0;
    for mv in pokemon.moves.into_iter() {
        if mv.pp <= 0 {
            continue;
        }
        if mv.choice.category == MoveCategory::Physical
            && !matches!(
                mv.id,
                Choices::SEISMICTOSS
                    | Choices::NIGHTSHADE
                    | Choices::SUPERFANG
                    | Choices::RUINATION
                    | Choices::NATURESMADNESS
                    | Choices::ENDEAVOR
                    | Choices::FINALGAMBIT
                    | Choices::FACADE
                    | Choices::FOULPLAY
            )
        {
            if matches!(
                mv.id,
                Choices::FLIPTURN
                    | Choices::UTURN
                    | Choices::RAPIDSPIN
                    | Choices::MORTALSPIN
                    | Choices::SALTCURE
                    | Choices::FAKEOUT
            ) {
                phys_weight += 0.25;
            } else {
                phys_weight += 1.0;
            }
        }
    }

    let base_chip = if pokemon.ability == Abilities::MAGICGUARD {
        0.0
    } else if phys_weight == 0.0 {
        special_chip
    } else {
        BURN_BASE_CHIP
    };

    let mut phys_weight = phys_weight.min(BURN_MAX_PHYS_WEIGHT);

    // don't make burn as punishing for special attackers
    if pokemon.special_attack > pokemon.attack {
        phys_weight *= 0.5;
    }

    base_chip + phys_weight * BURN_PHYSICAL_PER_MOVE
}

fn evaluate_burned(pokemon: &Pokemon) -> f32 {
    evaluate_burned_with_special_chip(pokemon, burn_special_chip())
}

pub(crate) fn sleep_talk_discount() -> f32 {
    static W: OnceLock<f32> = OnceLock::new();
    *W.get_or_init(|| {
        std::env::var("POKE_ENGINE_SLEEP_TALK_DISCOUNT")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 0.8))
            .unwrap_or(0.0)
    })
}

pub(crate) fn full_hp_shield_eval() -> f32 {
    static W: OnceLock<f32> = OnceLock::new();
    *W.get_or_init(|| {
        std::env::var("POKE_ENGINE_FULL_HP_SHIELD_EVAL")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 30.0))
            .unwrap_or(0.0)
    })
}

pub(crate) fn sole_immunity_eval() -> f32 {
    static W: OnceLock<f32> = OnceLock::new();
    *W.get_or_init(|| {
        std::env::var("POKE_ENGINE_SOLE_IMMUNITY_EVAL")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 40.0))
            .unwrap_or(0.0)
    })
}

pub(crate) fn slow_speed_scale() -> f32 {
    static W: OnceLock<f32> = OnceLock::new();
    *W.get_or_init(|| {
        std::env::var("POKE_ENGINE_SLOW_SPEED_SCALE")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
            .unwrap_or(0.0)
    })
}

pub(crate) fn paradox_boost_scale() -> f32 {
    static W: OnceLock<f32> = OnceLock::new();
    *W.get_or_init(|| {
        std::env::var("POKE_ENGINE_PARADOX_BOOST_SCALE")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 2.0))
            .unwrap_or(0.0)
    })
}

pub(crate) fn taunt_eval_weight() -> f32 {
    static W: OnceLock<f32> = OnceLock::new();
    *W.get_or_init(|| {
        std::env::var("POKE_ENGINE_TAUNT_EVAL")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(-40.0, 0.0))
            .unwrap_or(0.0)
    })
}

pub(crate) fn encore_eval_weight() -> f32 {
    static W: OnceLock<f32> = OnceLock::new();
    *W.get_or_init(|| {
        std::env::var("POKE_ENGINE_ENCORE_EVAL")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(-40.0, 0.0))
            .unwrap_or(0.0)
    })
}

pub(crate) fn hp_concavity() -> f32 {
    static C: OnceLock<f32> = OnceLock::new();
    *C.get_or_init(|| {
        std::env::var("POKE_ENGINE_HP_CONCAVITY")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
            .unwrap_or(0.0)
    })
}

pub(crate) fn alive_bonus() -> f32 {
    static B: OnceLock<f32> = OnceLock::new();
    *B.get_or_init(|| {
        std::env::var("POKE_ENGINE_ALIVE_BONUS")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(10.0, 100.0))
            .unwrap_or(POKEMON_ALIVE)
    })
}

pub(crate) fn regenerator_eval_weight() -> f32 {
    static W: OnceLock<f32> = OnceLock::new();
    *W.get_or_init(|| {
        std::env::var("POKE_ENGINE_REGENERATOR_EVAL")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 30.0))
            .unwrap_or(0.0)
    })
}

pub fn evaluate_regenerator_bonus(pokemon: &Pokemon, has_switch: bool, weight: f32) -> f32 {
    if weight > 0.0 && has_switch && pokemon.ability == Abilities::REGENERATOR {
        weight
    } else {
        0.0
    }
}

pub fn evaluate_hp_with_concavity(hp_frac: f32, concavity: f32) -> f32 {
    let f = hp_frac.clamp(0.0, 1.0);
    let c = concavity.clamp(0.0, 1.0);
    if c <= 0.0 {
        POKEMON_HP * f
    } else {
        POKEMON_HP * ((1.0 - c) * f + c * f.sqrt())
    }
}

pub fn evaluate_paradox_boost_with_scale(
    side: &Side,
    opp_side: &Side,
    pokemon: &Pokemon,
    scale: f32,
) -> f32 {
    if scale <= 0.0 {
        return 0.0;
    }
    let opp_active = opp_side.get_active_immutable();
    let walled = if walled_by_active_immunity(pokemon, opp_active) {
        0.0
    } else {
        1.0
    };
    let (uses_atk, uses_spa) = attacking_category_usage(pokemon, side);
    let (off_unaware_scale, def_unaware_scale) =
        active_unaware_boost_scales(side, pokemon, opp_side);
    let mut bonus = 0.0;
    if side
        .volatile_statuses
        .contains(&PokemonVolatileStatus::PROTOSYNTHESISATK)
        || side
            .volatile_statuses
            .contains(&PokemonVolatileStatus::QUARKDRIVEATK)
    {
        if uses_atk {
            bonus += 0.60 * POKEMON_ATTACK_BOOST * walled * off_unaware_scale;
        }
    }
    if side
        .volatile_statuses
        .contains(&PokemonVolatileStatus::PROTOSYNTHESISSPA)
        || side
            .volatile_statuses
            .contains(&PokemonVolatileStatus::QUARKDRIVESPA)
    {
        if uses_spa {
            bonus += 0.60 * POKEMON_SPECIAL_ATTACK_BOOST * walled * off_unaware_scale;
        }
    }
    if side
        .volatile_statuses
        .contains(&PokemonVolatileStatus::PROTOSYNTHESISDEF)
        || side
            .volatile_statuses
            .contains(&PokemonVolatileStatus::QUARKDRIVEDEF)
    {
        let ignore_mult = if opp_ignores_def_boosts(opp_active, pokemon) {
            0.25
        } else {
            1.0
        };
        bonus += 0.60 * POKEMON_DEFENSE_BOOST * walled * def_unaware_scale * ignore_mult;
    }
    if side
        .volatile_statuses
        .contains(&PokemonVolatileStatus::PROTOSYNTHESISSPD)
        || side
            .volatile_statuses
            .contains(&PokemonVolatileStatus::QUARKDRIVESPD)
    {
        let ignore_mult = if opp_ignores_spd_boosts(opp_active, pokemon) {
            0.25
        } else {
            1.0
        };
        bonus += 0.60 * POKEMON_SPECIAL_DEFENSE_BOOST * walled * def_unaware_scale * ignore_mult;
    }
    if side
        .volatile_statuses
        .contains(&PokemonVolatileStatus::PROTOSYNTHESISSPE)
        || side
            .volatile_statuses
            .contains(&PokemonVolatileStatus::QUARKDRIVESPE)
    {
        bonus += 1.00 * POKEMON_SPEED_BOOST * walled;
    }
    scale * bonus
}

pub fn evaluate_taunt_with_weight(side: &Side, pokemon: &Pokemon, weight: f32) -> f32 {
    if weight >= 0.0 || !side.volatile_statuses.contains(&PokemonVolatileStatus::TAUNT) {
        return 0.0;
    }
    let mut total: i32 = 0;
    let mut status_w: f32 = 0.0;
    for mv in pokemon.moves.into_iter() {
        if mv.id == Choices::NONE || mv.pp <= 0 {
            continue;
        }
        total += 1;
        if is_recovery_move(mv.id) && pokemon.hp < pokemon.maxhp {
            status_w += 1.5;
        } else if mv.choice.category == MoveCategory::Status {
            status_w += 1.0;
        }
    }
    if total == 0 {
        return 0.0;
    }
    weight * (status_w / total as f32).clamp(0.0, 1.0)
}

pub fn evaluate_encore_with_weight(
    side: &Side,
    opp_side: &Side,
    pokemon: &Pokemon,
    weight: f32,
) -> f32 {
    if weight >= 0.0 || !side.volatile_statuses.contains(&PokemonVolatileStatus::ENCORE) {
        return 0.0;
    }
    match &side.last_used_move {
        LastUsedMove::Move(mv_idx) => {
            let mv = &pokemon.moves[mv_idx];
            if mv.id == Choices::NONE
                || mv.pp <= 0
                || mv.choice.category == MoveCategory::Status
                || !move_hits_defender(pokemon, opp_side.get_active_immutable(), mv)
            {
                weight
            } else {
                0.35 * weight
            }
        }
        _ => 0.5 * weight,
    }
}

pub fn speed_relevance_with_scale(pokemon: &Pokemon, scale: f32) -> f32 {
    if scale <= 0.0 {
        return 1.0;
    }
    let raw_rel = ((pokemon.speed as f32 - 120.0) / 140.0).clamp(0.15, 1.0);
    1.0 - scale * (1.0 - raw_rel)
}

pub fn evaluate_sleep_with_params(pokemon: &Pokemon, discount: f32, rest_scale: f32) -> f32 {
    let base = match pokemon.rest_turns {
        1 => 0.0,
        2 => POKEMON_ASLEEP * 0.5 * rest_scale,
        3 => POKEMON_ASLEEP * rest_scale,
        _ => POKEMON_ASLEEP,
    };
    if discount > 0.0
        && pokemon
            .moves
            .into_iter()
            .any(|mv| mv.id == Choices::SLEEPTALK && !mv.disabled && mv.pp > 0)
    {
        base * (1.0 - discount.clamp(0.0, 0.8))
    } else {
        base
    }
}

pub fn evaluate_sleep_with_discount(pokemon: &Pokemon, discount: f32) -> f32 {
    evaluate_sleep_with_params(pokemon, discount, 1.0)
}

pub(crate) fn rest_sleep_scale() -> f32 {
    static W: OnceLock<f32> = OnceLock::new();
    *W.get_or_init(|| {
        std::env::var("POKE_ENGINE_REST_SLEEP_SCALE")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.5, 3.0))
            .unwrap_or(1.0)
    })
}

pub(crate) fn paralyze_recovery_surcharge() -> f32 {
    static W: OnceLock<f32> = OnceLock::new();
    *W.get_or_init(|| {
        std::env::var("POKE_ENGINE_PARALYZE_RECOVERY_SURCHARGE")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(-40.0, 0.0))
            .unwrap_or(0.0)
    })
}

pub fn evaluate_paralyzed_with_surcharge(
    pokemon: &Pokemon,
    slow_scale: f32,
    rec_surcharge: f32,
) -> f32 {
    let base = POKEMON_PARALYZED * (0.5 + 0.5 * speed_relevance_with_scale(pokemon, slow_scale));
    if rec_surcharge < 0.0 && has_recovery_move(pokemon) {
        base + rec_surcharge
    } else {
        base
    }
}

fn evaluate_sleep(pokemon: &Pokemon) -> f32 {
    evaluate_sleep_with_params(pokemon, sleep_talk_discount(), rest_sleep_scale())
}

pub fn evaluate_full_hp_shield_with_bonus(
    side: &Side,
    opp_side: &Side,
    pkmn: &Pokemon,
    is_active: bool,
    bonus: f32,
) -> f32 {
    if bonus <= 0.0
        || pkmn.hp <= 0
        || pkmn.hp != pkmn.maxhp
        || !matches!(
            pkmn.ability,
            Abilities::MULTISCALE | Abilities::SHADOWSHIELD | Abilities::TERASHELL
        )
    {
        return 0.0;
    }
    if matches!(
        pkmn.status,
        PokemonStatus::BURN | PokemonStatus::POISON | PokemonStatus::TOXIC
    ) {
        return 0.0;
    }
    if is_active
        && (side
            .volatile_statuses
            .contains(&PokemonVolatileStatus::LEECHSEED)
            || side
                .volatile_statuses
                .contains(&PokemonVolatileStatus::SALTCURE))
    {
        return 0.0;
    }
    if is_active {
        let opp_active = opp_side.get_active_immutable();
        if opp_active.hp > 0 {
            if opp_active.ability == Abilities::NEUTRALIZINGGAS {
                return 0.0;
            }
            if matches!(pkmn.ability, Abilities::MULTISCALE | Abilities::TERASHELL)
                && bypasses_unaware(opp_active)
            {
                return 0.0;
            }
        }
    }
    bonus
}

fn get_boost_multiplier(boost: i8) -> f32 {
    match boost {
        6 => POKEMON_BOOST_MULTIPLIER_6,
        5 => POKEMON_BOOST_MULTIPLIER_5,
        4 => POKEMON_BOOST_MULTIPLIER_4,
        3 => POKEMON_BOOST_MULTIPLIER_3,
        2 => POKEMON_BOOST_MULTIPLIER_2,
        1 => POKEMON_BOOST_MULTIPLIER_1,
        0 => POKEMON_BOOST_MULTIPLIER_0,
        -1 => POKEMON_BOOST_MULTIPLIER_NEG_1,
        -2 => POKEMON_BOOST_MULTIPLIER_NEG_2,
        -3 => POKEMON_BOOST_MULTIPLIER_NEG_3,
        -4 => POKEMON_BOOST_MULTIPLIER_NEG_4,
        -5 => POKEMON_BOOST_MULTIPLIER_NEG_5,
        -6 => POKEMON_BOOST_MULTIPLIER_NEG_6,
        _ => panic!("Invalid boost value: {}", boost),
    }
}

fn evaluate_hazards(pokemon: &Pokemon, side: &Side, has_switch: bool) -> f32 {
    if !has_switch || pokemon.item == Items::HEAVYDUTYBOOTS {
        return 0.0;
    }

    let mut score = 0.0;
    let pkmn_is_grounded = pokemon.is_grounded();
    if pokemon.ability != Abilities::MAGICGUARD {
        if side.side_conditions.stealth_rock > 0 {
            let sr_mult = type_effectiveness_modifier(&PokemonType::ROCK, pokemon).clamp(0.25, 3.0);
            score += side.side_conditions.stealth_rock as f32 * STEALTH_ROCK * sr_mult;
        }
        if pkmn_is_grounded {
            score += side.side_conditions.spikes as f32 * SPIKES;
            if side.side_conditions.toxic_spikes > 0 {
                let tspikes_immune = pokemon.has_type(&PokemonType::POISON)
                    || pokemon.has_type(&PokemonType::STEEL)
                    || pokemon.status != PokemonStatus::NONE
                    || matches!(
                        pokemon.ability,
                        Abilities::PURIFYINGSALT
                            | Abilities::IMMUNITY
                            | Abilities::COMATOSE
                            | Abilities::POISONHEAL
                    );
                if !tspikes_immune {
                    score += side.side_conditions.toxic_spikes as f32 * TOXIC_SPIKES;
                }
            }
        }
    }
    if pkmn_is_grounded && side.side_conditions.sticky_web > 0 {
        let web_immune = pokemon.item == Items::CLEARAMULET
            || matches!(
                pokemon.ability,
                Abilities::CLEARBODY
                    | Abilities::FULLMETALBODY
                    | Abilities::WHITESMOKE
                    | Abilities::DEFIANT
                    | Abilities::COMPETITIVE
                    | Abilities::CONTRARY
            );
        if !web_immune {
            score += side.side_conditions.sticky_web as f32
                * STICKY_WEB
                * speed_relevance_with_scale(pokemon, slow_speed_scale());
        }
    }

    score
}

pub(crate) fn pp_eval_scale() -> f32 {
    static W: OnceLock<f32> = OnceLock::new();
    *W.get_or_init(|| {
        std::env::var("POKE_ENGINE_PP_EVAL_SCALE")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 3.0))
            .unwrap_or(0.0)
    })
}

pub(crate) fn low_rec_pp_cliff() -> f32 {
    static W: OnceLock<f32> = OnceLock::new();
    *W.get_or_init(|| {
        std::env::var("POKE_ENGINE_LOW_REC_PP_CLIFF")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 3.0))
            .unwrap_or(0.0)
    })
}

fn regen_cushion_scale() -> f32 {
    static W: OnceLock<f32> = OnceLock::new();
    *W.get_or_init(|| {
        std::env::var("POKE_ENGINE_REGEN_CUSHION")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 0.75))
            .unwrap_or(0.0)
    })
}

fn haze_boost_scale() -> f32 {
    static W: OnceLock<f32> = OnceLock::new();
    *W.get_or_init(|| {
        std::env::var("POKE_ENGINE_HAZE_BOOST_SCALE")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.1, 1.0))
            .unwrap_or(1.0)
    })
}

pub fn evaluate_move_pp_with_params(pokemon: &Pokemon, scale: f32, low_rec_cliff: f32) -> f32 {
    if scale <= 0.0 && low_rec_cliff <= 0.0 {
        return evaluate_recovery_pp(pokemon);
    }
    let mut best_rec_pp: Option<i8> = None;
    let mut total_atk_pp: i32 = 0;
    let mut has_damaging = false;
    let mut total_pp: i32 = 0;
    for mv in pokemon.moves.into_iter() {
        if mv.id == Choices::NONE {
            continue;
        }
        let pp = mv.pp.max(0);
        total_pp += pp as i32;
        if is_recovery_move(mv.id) {
            let rpp = pp.min(6);
            best_rec_pp = Some(match best_rec_pp {
                Some(cur) => cur.max(rpp),
                None => rpp,
            });
        }
        if mv.choice.category != MoveCategory::Status {
            has_damaging = true;
            total_atk_pp += pp as i32;
        }
    }
    let rec_deficit = match best_rec_pp {
        Some(pp) => 18.0 * ((1.0 + pp as f32).ln() - 7.0_f32.ln()),
        None => 0.0,
    };
    let atk_deficit = if has_damaging {
        20.0 * ((1.0 + total_atk_pp.min(12) as f32).ln() - 13.0_f32.ln())
    } else {
        0.0
    };
    let tot_deficit = 8.0 * ((1.0 + total_pp.min(12) as f32).ln() - 13.0_f32.ln());
    let cliff_penalty = if low_rec_cliff > 0.0 {
        match best_rec_pp {
            Some(2) => -6.0 * low_rec_cliff,
            Some(1) => -22.0 * low_rec_cliff,
            Some(0) => -46.0 * low_rec_cliff,
            _ => 0.0,
        }
    } else {
        0.0
    };
    scale * (rec_deficit + atk_deficit + tot_deficit) + cliff_penalty
}

pub fn evaluate_move_pp_with_scale(pokemon: &Pokemon, scale: f32) -> f32 {
    evaluate_move_pp_with_params(pokemon, scale, 0.0)
}

fn evaluate_pokemon(pokemon: &Pokemon, has_switch: bool) -> f32 {
    let mut score = 0.0;
    let hp_frac = (pokemon.hp as f32 / pokemon.maxhp.max(1) as f32).clamp(0.0, 1.0);
    score += evaluate_hp_with_concavity(hp_frac, hp_concavity());

    let mut status_score = match pokemon.status {
        PokemonStatus::BURN => evaluate_burned(pokemon),
        PokemonStatus::FREEZE => POKEMON_FROZEN,
        PokemonStatus::SLEEP => evaluate_sleep(pokemon),
        PokemonStatus::PARALYZE => evaluate_paralyzed_with_surcharge(
            pokemon,
            slow_speed_scale(),
            paralyze_recovery_surcharge(),
        ),
        PokemonStatus::TOXIC => evaluate_poison(pokemon, POKEMON_TOXIC),
        PokemonStatus::POISON => evaluate_poison(pokemon, POKEMON_POISONED),
        PokemonStatus::NONE => 0.0,
    };
    if status_score < 0.0 && pokemon.ability == Abilities::NATURALCURE && has_switch {
        status_score *= 0.25;
    }
    score += status_score;

    if pokemon.item != Items::NONE
        && !(pokemon.item == Items::FOCUSSASH && pokemon.hp < pokemon.maxhp)
    {
        score += 10.0;
    }

    let pp_scale = pp_eval_scale();
    let rec_cliff = low_rec_pp_cliff();
    if pp_scale <= 0.0 && rec_cliff <= 0.0 {
        score += evaluate_recovery_pp(pokemon);
    }

    // without this a low hp pokemon could get a negative score and incentivize the other side
    // to keep it alive
    if score < 0.0 {
        score = 0.0;
    }

    score += alive_bonus();
    score += evaluate_regenerator_bonus(pokemon, has_switch, regenerator_eval_weight());

    if pp_scale > 0.0 || rec_cliff > 0.0 {
        // Apply zero-anchored PP deficit post-clamp so full-PP mons are unchanged
        // and low-HP living mons never score below 0.0.
        score = (score + evaluate_move_pp_with_params(pokemon, pp_scale, rec_cliff)).max(0.0);
    }

    score
}

fn is_recovery_move(id: Choices) -> bool {
    matches!(
        id,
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
            | Choices::REST
            | Choices::STRENGTHSAP
            | Choices::WISH
            | Choices::JUNGLEHEALING
            | Choices::LIFEDEW
            | Choices::LUNARBLESSING
    )
}

fn evaluate_recovery_pp(pokemon: &Pokemon) -> f32 {
    let mut best_pp: Option<i8> = None;
    for mv in pokemon.moves.into_iter() {
        if is_recovery_move(mv.id) {
            let pp = mv.pp.max(0);
            best_pp = Some(match best_pp {
                Some(cur) => cur.max(pp),
                None => pp,
            });
        }
    }
    match best_pp {
        Some(pp) if pp < RECOVERY_PP_SCARCITY_THRESHOLD => {
            (RECOVERY_PP_SCARCITY_THRESHOLD - pp) as f32 * RECOVERY_PP_SCARCITY_PER_MISSING
        }
        _ => 0.0,
    }
}

fn has_recovery_move(pokemon: &Pokemon) -> bool {
    for mv in pokemon.moves.into_iter() {
        if mv.disabled || mv.pp <= 0 {
            continue;
        }
        if is_recovery_move(mv.id) {
            return true;
        }
    }
    false
}

#[cfg(test)]
fn evaluate_salt_cure(pokemon: &Pokemon) -> f32 {
    evaluate_salt_cure_with_gas(pokemon, false)
}

fn evaluate_salt_cure_with_gas(pokemon: &Pokemon, gas_active: bool) -> f32 {
    if !gas_active && pokemon.ability == Abilities::MAGICGUARD {
        return 0.0;
    }
    let base = if pokemon.has_type(&PokemonType::WATER) || pokemon.has_type(&PokemonType::STEEL) {
        SALT_CURE_WATER_STEEL
    } else {
        SALT_CURE
    };
    if !gas_active
        && pokemon.ability == Abilities::POISONHEAL
        && matches!(pokemon.status, PokemonStatus::POISON | PokemonStatus::TOXIC)
    {
        base * 0.25
    } else {
        base
    }
}

fn side_has_living_unaware(side: &Side) -> bool {
    side.pokemon
        .into_iter()
        .any(|pkmn| pkmn.hp > 0 && pkmn.ability == Abilities::UNAWARE)
}

fn bypasses_unaware(pokemon: &Pokemon) -> bool {
    if matches!(
        pokemon.ability,
        Abilities::TERAVOLT | Abilities::TURBOBLAZE | Abilities::MOLDBREAKER
    ) {
        return true;
    }
    pokemon.moves.into_iter().any(|mv| {
        !mv.disabled
            && mv.pp > 0
            && matches!(
                mv.id,
                Choices::SUNSTEELSTRIKE | Choices::PHOTONGEYSER | Choices::MOONGEISTBEAM
            )
    })
}

fn opp_ignores_def_boosts(opp_pokemon: &Pokemon, our_pokemon: &Pokemon) -> bool {
    if opp_pokemon.hp <= 0 {
        return false;
    }
    let armor_blocks_crit = matches!(
        our_pokemon.ability,
        Abilities::BATTLEARMOR | Abilities::SHELLARMOR
    );
    opp_pokemon.moves.into_iter().any(|mv| {
        if mv.disabled || mv.pp <= 0 {
            return false;
        }
        matches!(
            mv.id,
            Choices::SACREDSWORD | Choices::DARKESTLARIAT | Choices::CHIPAWAY
        ) || (!armor_blocks_crit
            && matches!(
                mv.id,
                Choices::WICKEDBLOW
                    | Choices::SURGINGSTRIKES
                    | Choices::FLOWERTRICK
                    | Choices::STORMTHROW
            ))
    })
}

fn opp_ignores_spd_boosts(opp_pokemon: &Pokemon, our_pokemon: &Pokemon) -> bool {
    if opp_pokemon.hp <= 0
        || matches!(
            our_pokemon.ability,
            Abilities::BATTLEARMOR | Abilities::SHELLARMOR
        )
    {
        return false;
    }
    opp_pokemon
        .moves
        .into_iter()
        .any(|mv| !mv.disabled && mv.pp > 0 && mv.id == Choices::FROSTBREATH)
}

fn opp_has_haze(opp_pokemon: &Pokemon) -> bool {
    if opp_pokemon.hp <= 0 {
        return false;
    }
    opp_pokemon.moves.into_iter().any(|mv| {
        !mv.disabled && mv.pp > 0 && matches!(mv.id, Choices::HAZE | Choices::CLEARSMOG)
    })
}

fn move_hits_defender(attacker: &Pokemon, defender: &Pokemon, mv: &crate::state::Move) -> bool {
    let gas_active = attacker.ability == Abilities::NEUTRALIZINGGAS
        || defender.ability == Abilities::NEUTRALIZINGGAS;
    let attacker_ignores_ability = matches!(
        attacker.ability,
        Abilities::MOLDBREAKER | Abilities::TERAVOLT | Abilities::TURBOBLAZE
    );
    let move_type = if mv.id == Choices::TERABLAST && attacker.terastallized {
        attacker.tera_type
    } else {
        mv.choice.move_type
    };
    let eff = type_effectiveness_modifier(&move_type, defender);
    let scrappy_bypass = !gas_active
        && matches!(attacker.ability, Abilities::SCRAPPY | Abilities::MINDSEYE)
        && matches!(move_type, PokemonType::NORMAL | PokemonType::FIGHTING)
        && defender.has_type(&PokemonType::GHOST);
    if eff == 0.0 && !scrappy_bypass {
        return false;
    }
    let move_ignores_ability = matches!(
        mv.id,
        Choices::SUNSTEELSTRIKE | Choices::PHOTONGEYSER | Choices::MOONGEISTBEAM
    );
    let check_def_ability = !gas_active && !attacker_ignores_ability && !move_ignores_ability;
    if check_def_ability {
        let ability_immune = match defender.ability {
            Abilities::WATERABSORB | Abilities::STORMDRAIN | Abilities::DRYSKIN => {
                move_type == PokemonType::WATER
            }
            Abilities::VOLTABSORB | Abilities::LIGHTNINGROD | Abilities::MOTORDRIVE => {
                move_type == PokemonType::ELECTRIC
            }
            Abilities::FLASHFIRE | Abilities::WELLBAKEDBODY => move_type == PokemonType::FIRE,
            Abilities::LEVITATE | Abilities::EARTHEATER => {
                move_type == PokemonType::GROUND
                    && mv.id != Choices::THOUSANDARROWS
                    && defender.item != Items::IRONBALL
            }
            Abilities::SAPSIPPER => move_type == PokemonType::GRASS,
            Abilities::WONDERGUARD => eff <= 1.0,
            _ => false,
        };
        if ability_immune {
            return false;
        }
    }
    true
}

fn walled_by_active_immunity(attacker: &Pokemon, defender: &Pokemon) -> bool {
    if defender.hp <= 0 {
        return false;
    }
    let mut has_any_damaging = false;
    for mv in attacker.moves.into_iter() {
        if mv.id == Choices::NONE {
            return false;
        }
        if mv.choice.category == MoveCategory::Status {
            continue;
        }
        has_any_damaging = true;
        if !mv.disabled && mv.pp > 0 && move_hits_defender(attacker, defender, mv) {
            return false;
        }
    }
    has_any_damaging
}

fn attacking_category_usage(pokemon: &Pokemon, side: &Side) -> (bool, bool) {
    let mut has_unknown_slot = false;
    let mut has_any_damaging = false;
    let mut uses_atk = false;
    let mut uses_spa = false;
    for mv in pokemon.moves.into_iter() {
        if mv.id == Choices::NONE {
            has_unknown_slot = true;
            continue;
        }
        if mv.choice.category == MoveCategory::Status {
            continue;
        }
        has_any_damaging = true;
        if matches!(
            mv.id,
            Choices::SEISMICTOSS
                | Choices::NIGHTSHADE
                | Choices::SUPERFANG
                | Choices::RUINATION
                | Choices::NATURESMADNESS
                | Choices::ENDEAVOR
                | Choices::FINALGAMBIT
                | Choices::BODYPRESS
                | Choices::FOULPLAY
        ) {
            continue;
        }
        if matches!(mv.id, Choices::PHOTONGEYSER | Choices::SHELLSIDEARM)
            || (mv.id == Choices::TERABLAST && pokemon.terastallized)
        {
            if side.calculate_boosted_stat(PokemonBoostableStat::Attack)
                > side.calculate_boosted_stat(PokemonBoostableStat::SpecialAttack)
            {
                uses_atk = true;
            } else {
                uses_spa = true;
            }
        } else if mv.choice.category == MoveCategory::Physical {
            uses_atk = true;
        } else if mv.choice.category == MoveCategory::Special {
            uses_spa = true;
        }
    }
    if has_unknown_slot && !has_any_damaging {
        (true, true)
    } else {
        (uses_atk, uses_spa)
    }
}

fn defensive_category_threat(pokemon: &Pokemon, side: &Side) -> (bool, bool) {
    let mut has_unknown_slot = false;
    let mut has_any_damaging = false;
    let mut hits_def = false;
    let mut hits_spd = false;
    for mv in pokemon.moves.into_iter() {
        if mv.id == Choices::NONE {
            has_unknown_slot = true;
            continue;
        }
        if mv.choice.category == MoveCategory::Status {
            continue;
        }
        has_any_damaging = true;
        if matches!(
            mv.id,
            Choices::SEISMICTOSS
                | Choices::NIGHTSHADE
                | Choices::SUPERFANG
                | Choices::RUINATION
                | Choices::NATURESMADNESS
                | Choices::ENDEAVOR
                | Choices::FINALGAMBIT
        ) {
            continue;
        }
        if matches!(
            mv.id,
            Choices::PSYSTRIKE
                | Choices::PSYSHOCK
                | Choices::SECRETSWORD
                | Choices::BODYPRESS
                | Choices::FOULPLAY
        ) {
            hits_def = true;
        } else if matches!(mv.id, Choices::PHOTONGEYSER | Choices::SHELLSIDEARM)
            || (mv.id == Choices::TERABLAST && pokemon.terastallized)
        {
            if side.calculate_boosted_stat(PokemonBoostableStat::Attack)
                > side.calculate_boosted_stat(PokemonBoostableStat::SpecialAttack)
            {
                hits_def = true;
            } else {
                hits_spd = true;
            }
        } else if mv.choice.category == MoveCategory::Physical {
            hits_def = true;
        } else if mv.choice.category == MoveCategory::Special {
            hits_spd = true;
        }
    }
    if has_unknown_slot && !has_any_damaging {
        (true, true)
    } else {
        (hits_def, hits_spd)
    }
}

fn active_unaware_boost_scales(side: &Side, pokemon: &Pokemon, opp_side: &Side) -> (f32, f32) {
    let opp_active = opp_side.get_active_immutable();
    let gas_active = pokemon.ability == Abilities::NEUTRALIZINGGAS
        || opp_active.ability == Abilities::NEUTRALIZINGGAS;
    if opp_active.hp <= 0 || opp_active.ability != Abilities::UNAWARE || gas_active {
        return (1.0, 1.0);
    }
    let hp_frac = (opp_active.hp as f32 / opp_active.maxhp.max(1) as f32).clamp(0.0, 1.0);
    let mut iter = opp_side.pokemon.into_iter();
    let mut has_non_unaware_bench = false;
    while let Some(p) = iter.next() {
        if iter.pokemon_index != opp_side.active_index
            && p.hp > 0
            && p.ability != Abilities::UNAWARE
        {
            has_non_unaware_bench = true;
            break;
        }
    }
    let residual = if has_non_unaware_bench { 0.25 } else { 0.0 };
    let disc = 1.0 - (1.0 - residual) * hp_frac;
    let has_boost_bp_move = pokemon.moves.into_iter().any(|mv| {
        !mv.disabled
            && mv.pp > 0
            && matches!(mv.id, Choices::STOREDPOWER | Choices::POWERTRIP)
    });
    let has_unknown_slot = pokemon.moves.into_iter().any(|mv| mv.id == Choices::NONE);
    let can_learn_boost_bp = pokemon.id.can_learn_boost_bp_move();
    let pos_boost_sum = side.attack_boost.max(0)
        + side.defense_boost.max(0)
        + side.special_attack_boost.max(0)
        + side.special_defense_boost.max(0)
        + side.speed_boost.max(0);
    let off_scale = if bypasses_unaware(pokemon) || has_boost_bp_move {
        1.0
    } else if has_unknown_slot && can_learn_boost_bp && pos_boost_sum >= 6 {
        disc.max(0.75)
    } else if has_unknown_slot && can_learn_boost_bp && pos_boost_sum >= 4 {
        disc.max(0.50)
    } else {
        disc
    };
    (off_scale, disc)
}

fn evaluate_substitute(side: &Side, opp_side: &Side, pkmn: &Pokemon) -> f32 {
    let hp_scale = if side.substitute_health > 0 && pkmn.maxhp > 0 {
        0.4 + 0.6 * (side.substitute_health as f32 / (pkmn.maxhp as f32 * 0.25)).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let opp_active = opp_side.get_active_immutable();
    let gas_active = pkmn.ability == Abilities::NEUTRALIZINGGAS
        || opp_active.ability == Abilities::NEUTRALIZINGGAS;
    let opp_bypasses_sub = opp_active.hp > 0
        && ((!gas_active && opp_active.ability == Abilities::INFILTRATOR)
            || opp_active.moves.into_iter().any(|mv| {
                !mv.disabled
                    && mv.pp > 0
                    && mv.choice.category != MoveCategory::Status
                    && mv.choice.flags.sound
                    && move_hits_defender(opp_active, pkmn, mv)
            }));
    let bypass_scale = if opp_bypasses_sub {
        let opp_hp_frac = (opp_active.hp as f32 / opp_active.maxhp.max(1) as f32).clamp(0.0, 1.0);
        1.0 - 0.70 * opp_hp_frac
    } else {
        1.0
    };
    SUBSTITUTE * hp_scale * bypass_scale
}

fn side_has_living_category(side: &Side, check_hits_def: bool) -> bool {
    let mut iter = side.pokemon.into_iter();
    while let Some(p) = iter.next() {
        if iter.pokemon_index != side.active_index && p.hp > 0 {
            let (hits_def, hits_spd) = defensive_category_threat(p, side);
            if (check_hits_def && hits_def) || (!check_hits_def && hits_spd) {
                return true;
            }
        }
    }
    false
}

fn evaluate_active_boosts_with_haze_scale(
    side: &Side,
    opp_side: &Side,
    pokemon: &Pokemon,
    haze_scale: f32,
) -> f32 {
    let opp_active = opp_side.get_active_immutable();
    let hz = if haze_scale < 1.0 && opp_has_haze(opp_active) {
        haze_scale
    } else {
        1.0
    };
    let walled = if walled_by_active_immunity(pokemon, opp_active) {
        0.0
    } else {
        1.0
    };
    let (uses_atk, uses_spa) = attacking_category_usage(pokemon, side);
    let (opp_hits_def, opp_hits_spd) = defensive_category_threat(opp_active, opp_side);
    let atk_cat = if uses_atk { 1.0 } else { 0.0 };
    let spa_cat = if uses_spa { 1.0 } else { 0.0 };
    let (off_unaware_scale, def_unaware_scale) =
        active_unaware_boost_scales(side, pokemon, opp_side);

    let opp_pure_special = opp_hits_spd && !opp_hits_def;
    let opp_pure_physical = opp_hits_def && !opp_hits_spd;

    let mut def_mult: f32 = 1.0;
    if side.defense_boost > 0 {
        if opp_pure_special {
            def_mult = def_mult.min(if side_has_living_category(opp_side, true) {
                0.50
            } else {
                0.25
            });
        }
        if opp_ignores_def_boosts(opp_active, pokemon) {
            def_mult = def_mult.min(0.25);
        }
    }
    let def_scale = def_mult
        * if side.defense_boost > 0 {
            hz * walled * def_unaware_scale
        } else {
            1.0
        };

    let mut spd_mult: f32 = 1.0;
    if side.special_defense_boost > 0 {
        if opp_pure_physical {
            spd_mult = spd_mult.min(if side_has_living_category(opp_side, false) {
                0.50
            } else {
                0.25
            });
        }
        if opp_ignores_spd_boosts(opp_active, pokemon) {
            spd_mult = spd_mult.min(0.25);
        }
    }
    let spd_scale = spd_mult
        * if side.special_defense_boost > 0 {
            hz * walled * def_unaware_scale
        } else {
            1.0
        };
    let atk_scale = atk_cat
        * if side.attack_boost > 0 {
            hz * walled * off_unaware_scale
        } else {
            1.0
        };
    let spa_scale = spa_cat
        * if side.special_attack_boost > 0 {
            hz * walled * off_unaware_scale
        } else {
            1.0
        };
    let spe_scale = if side.speed_boost > 0 {
        hz * walled
    } else if side.speed_boost < 0 {
        speed_relevance_with_scale(pokemon, slow_speed_scale())
    } else {
        1.0
    };

    let mut score = 0.0;
    score += get_boost_multiplier(side.attack_boost) * POKEMON_ATTACK_BOOST * atk_scale;
    score += get_boost_multiplier(side.defense_boost) * POKEMON_DEFENSE_BOOST * def_scale;
    score +=
        get_boost_multiplier(side.special_attack_boost) * POKEMON_SPECIAL_ATTACK_BOOST * spa_scale;
    score += get_boost_multiplier(side.special_defense_boost)
        * POKEMON_SPECIAL_DEFENSE_BOOST
        * spd_scale;
    score += get_boost_multiplier(side.speed_boost) * POKEMON_SPEED_BOOST * spe_scale;

    let eff_atk_pos = if side.attack_boost > 0 {
        side.attack_boost as f32 * atk_cat
    } else {
        0.0
    };
    let eff_spa_pos = if side.special_attack_boost > 0 {
        side.special_attack_boost as f32 * spa_cat
    } else {
        0.0
    };
    let off_stage = eff_atk_pos.max(eff_spa_pos) * hz * walled * off_unaware_scale;
    let spe_stage = (side.speed_boost.max(0) as f32) * hz * walled;
    let def_stage = (side.defense_boost.max(0) as f32) * def_scale;
    let spd_stage = (side.special_defense_boost.max(0) as f32) * spd_scale;
    let total_def_stages = def_stage + spd_stage;

    if off_stage > 0.0 {
        let off_spe_stages = off_stage.min(spe_stage);
        if off_spe_stages > 0.0 {
            score += off_spe_stages * OFFENSE_SPEED_SYNERGY_PER_STAGE;
        }
        if bypasses_unaware(pokemon) && side_has_living_unaware(opp_side) {
            score += off_stage * UNAWARE_BYPASS_SETUP_PER_STAGE;
        }
    }

    if total_def_stages > 0.0 {
        let dual_def_stages = def_stage.min(spd_stage);
        if dual_def_stages > 0.0 {
            score += dual_def_stages * DUAL_DEFENSE_SYNERGY_PER_STAGE;
        }

        let bulky_off_stages = def_stage.max(spd_stage).min(off_stage);
        if bulky_off_stages > 0.0 {
            score += bulky_off_stages * BULKY_OFFENSE_SYNERGY_PER_STAGE;
        }

        if total_def_stages >= 2.0 && has_recovery_move(pokemon) {
            score += (total_def_stages - 1.0) * RECOVERY_DEFENSE_SYNERGY_PER_STAGE;
        }
    }

    score
}

fn evaluate_active_boosts(side: &Side, opp_side: &Side, pokemon: &Pokemon) -> f32 {
    evaluate_active_boosts_with_haze_scale(side, opp_side, pokemon, haze_boost_scale())
}

fn parse_used_tera_penalty(raw: &str) -> Option<f32> {
    raw.parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(-150.0, 0.0))
}

fn used_tera_penalty() -> f32 {
    static W: OnceLock<f32> = OnceLock::new();
    *W.get_or_init(|| {
        std::env::var("POKE_ENGINE_USED_TERA_PENALTY")
            .ok()
            .and_then(|v| parse_used_tera_penalty(&v))
            .unwrap_or(USED_TERA)
    })
}

pub(crate) fn tera_alive_scale() -> f32 {
    static W: OnceLock<f32> = OnceLock::new();
    *W.get_or_init(|| {
        std::env::var("POKE_ENGINE_TERA_ALIVE_SCALE")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
            .unwrap_or(0.0)
    })
}

pub fn scale_tera_penalty_by_alive(
    base_pen: f32,
    our_alive: i8,
    opp_alive: i8,
    alive_scale: f32,
) -> f32 {
    let pen = base_pen.clamp(-150.0, 0.0);
    let scale = alive_scale.clamp(0.0, 1.0);
    if scale <= 0.0 || pen >= 0.0 {
        return pen;
    }
    let avg_alive = 0.5 * (our_alive.clamp(0, 6) as f32 + opp_alive.clamp(0, 6) as f32);
    let mult = (1.0 + scale * ((avg_alive - 3.5) / 2.5)).max(0.25);
    (pen * mult).clamp(-150.0, 0.0)
}

fn wish_eval_weight() -> f32 {
    static W: OnceLock<f32> = OnceLock::new();
    *W.get_or_init(|| {
        std::env::var("POKE_ENGINE_WISH_EVAL")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 50.0))
            .unwrap_or(WISH)
    })
}

pub fn evaluate_wish_with_weight(side: &Side, wish_weight: f32) -> f32 {
    if wish_weight <= 0.0 || side.wish.0 <= 0 || side.wish.1 <= 0 {
        return 0.0;
    }

    let wish_amount = side.wish.1 as f32;
    let mut best_heal_fraction: f32 = 0.0;
    let mut iter = side.pokemon.into_iter();
    while let Some(pkmn) = iter.next() {
        if pkmn.hp > 0 && pkmn.hp < pkmn.maxhp && pkmn.maxhp > 0 {
            let missing = (pkmn.maxhp - pkmn.hp) as f32;
            let mut entry_dmg = 0.0;
            if iter.pokemon_index != side.active_index
                && pkmn.item != Items::HEAVYDUTYBOOTS
                && pkmn.ability != Abilities::MAGICGUARD
            {
                let sr_frac = if side.side_conditions.stealth_rock > 0 {
                    type_effectiveness_modifier(&PokemonType::ROCK, pkmn) * 0.125
                } else {
                    0.0
                };
                let spikes_frac = if pkmn.is_grounded() && side.side_conditions.spikes > 0 {
                    match side.side_conditions.spikes {
                        1 => 1.0 / 8.0,
                        2 => 1.0 / 6.0,
                        _ => 1.0 / 4.0,
                    }
                } else {
                    0.0
                };
                entry_dmg = (sr_frac + spikes_frac) * pkmn.maxhp as f32;
            }
            let effective_heal = (wish_amount.min(missing) - entry_dmg).max(0.0);
            let heal_fraction = effective_heal / pkmn.maxhp as f32;
            if heal_fraction > best_heal_fraction {
                best_heal_fraction = heal_fraction;
            }
        }
    }

    if best_heal_fraction > 0.0 {
        wish_weight * (best_heal_fraction * 2.0).min(1.0)
    } else {
        0.0
    }
}

fn evaluate_wish(side: &Side) -> f32 {
    evaluate_wish_with_weight(side, wish_eval_weight())
}

fn regen_pivot_eval_scale() -> f32 {
    static S: OnceLock<f32> = OnceLock::new();
    *S.get_or_init(|| {
        std::env::var("POKE_ENGINE_REGEN_PIVOT_EVAL")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.5))
            .unwrap_or(1.0)
    })
}

pub fn evaluate_regen_pivot_with_scale(side: &Side, opp_side: &Side, scale: f32) -> f32 {
    if scale <= 0.0 || !side.force_switch || side.visible_alive_pkmn() <= 1 {
        return 0.0;
    }
    let active = side.get_active_immutable();
    if active.hp <= 0
        || active.hp >= active.maxhp
        || active.maxhp <= 0
        || active.ability != Abilities::REGENERATOR
    {
        return 0.0;
    }
    let opp_active = opp_side.get_active_immutable();
    if opp_active.hp > 0 && opp_active.ability == Abilities::NEUTRALIZINGGAS {
        return 0.0;
    }
    let regen_heal = (active.maxhp / 3).min(active.maxhp - active.hp) as f32;
    scale * POKEMON_HP * (regen_heal / active.maxhp as f32)
}

pub fn evaluate_regen_cushion_with_scale(side: &Side, opp_side: &Side, cushion: f32) -> f32 {
    if cushion <= 0.0 || side.force_switch || side.visible_alive_pkmn() <= 1 {
        return 0.0;
    }
    let active = side.get_active_immutable();
    if active.hp <= 0
        || active.hp >= active.maxhp
        || active.maxhp <= 0
        || active.ability != Abilities::REGENERATOR
    {
        return 0.0;
    }
    let opp_active = opp_side.get_active_immutable();
    if (opp_active.hp > 0 && opp_active.ability == Abilities::NEUTRALIZINGGAS)
        || side.trapped(opp_active)
    {
        return 0.0;
    }
    let regen_heal = (active.maxhp / 3).min(active.maxhp - active.hp) as f32;
    cushion * POKEMON_HP * (regen_heal / active.maxhp as f32)
}

pub fn evaluate_sole_immunity_bonus(side: &Side, opp_side: &Side, bonus: f32) -> f32 {
    if bonus <= 0.0 {
        return 0.0;
    }
    let opp_has_threat = |t: PokemonType| -> bool {
        opp_side.pokemon.into_iter().any(|o| {
            o.hp > 0
                && o.has_type(&t)
                && !matches!(
                    o.ability,
                    Abilities::MOLDBREAKER | Abilities::TERAVOLT | Abilities::TURBOBLAZE
                )
                && (o.special_attack >= 260 || o.attack >= 260)
        })
    };
    let our_has_absorb = |pred: fn(Abilities) -> bool| -> bool {
        side.pokemon
            .into_iter()
            .any(|p| p.hp > 0 && pred(p.ability))
    };

    let mut total = 0.0;
    if our_has_absorb(|a| {
        matches!(
            a,
            Abilities::WATERABSORB | Abilities::STORMDRAIN | Abilities::DRYSKIN
        )
    }) && opp_has_threat(PokemonType::WATER)
    {
        total += bonus;
    }
    if our_has_absorb(|a| matches!(a, Abilities::FLASHFIRE | Abilities::WELLBAKEDBODY))
        && opp_has_threat(PokemonType::FIRE)
    {
        total += bonus;
    }
    if our_has_absorb(|a| a == Abilities::EARTHEATER) && opp_has_threat(PokemonType::GROUND) {
        total += bonus;
    }
    if our_has_absorb(|a| {
        matches!(
            a,
            Abilities::VOLTABSORB | Abilities::LIGHTNINGROD | Abilities::MOTORDRIVE
        )
    }) && opp_has_threat(PokemonType::ELECTRIC)
    {
        total += bonus;
    }
    total
}

fn evaluate_side(side: &Side, opp_side: &Side) -> f32 {
    let mut score = 0.0;
    let has_switch = side.visible_alive_pkmn() > 1;

    let mut iter = side.pokemon.into_iter();
    let mut used_tera_pen: Option<f32> = None;
    while let Some(pkmn) = iter.next() {
        if pkmn.hp > 0 {
            let is_active = iter.pokemon_index == side.active_index;
            let mon_weight = pkmn
                .eval_weight
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(0.5, 2.0))
                .unwrap_or(1.0);
            let mon_score = mon_weight
                * ((evaluate_pokemon(pkmn, has_switch)
                    + evaluate_hazards(pkmn, side, has_switch))
                .max(alive_bonus())
                    + evaluate_full_hp_shield_with_bonus(
                        side,
                        opp_side,
                        pkmn,
                        is_active,
                        full_hp_shield_eval(),
                    ));
            score += mon_score;
            if is_active {
                if side
                    .volatile_statuses
                    .contains(&PokemonVolatileStatus::LEECHSEED)
                {
                    score += LEECH_SEED;
                }
                if side
                    .volatile_statuses
                    .contains(&PokemonVolatileStatus::SALTCURE)
                {
                    let gas_active = pkmn.ability == Abilities::NEUTRALIZINGGAS
                        || opp_side.get_active_immutable().ability == Abilities::NEUTRALIZINGGAS;
                    score += evaluate_salt_cure_with_gas(pkmn, gas_active);
                }
                if side
                    .volatile_statuses
                    .contains(&PokemonVolatileStatus::SUBSTITUTE)
                {
                    score += evaluate_substitute(side, opp_side, pkmn);
                }
                if side
                    .volatile_statuses
                    .contains(&PokemonVolatileStatus::CONFUSION)
                {
                    score += CONFUSION;
                }

                score += evaluate_active_boosts(side, opp_side, pkmn);
                score += evaluate_paradox_boost_with_scale(
                    side,
                    opp_side,
                    pkmn,
                    paradox_boost_scale(),
                );
                score += evaluate_taunt_with_weight(side, pkmn, taunt_eval_weight());
                score += evaluate_encore_with_weight(side, opp_side, pkmn, encore_eval_weight());
            }
        }
        if pkmn.terastallized {
            used_tera_pen = Some(
                pkmn.tera_penalty
                    .filter(|v| v.is_finite())
                    .map(|v| v.clamp(-150.0, 0.0))
                    .unwrap_or_else(used_tera_penalty),
            );
        }
    }
    if let Some(pen) = used_tera_pen {
        score += scale_tera_penalty_by_alive(
            pen,
            side.visible_alive_pkmn(),
            opp_side.visible_alive_pkmn(),
            tera_alive_scale(),
        );
    }
    score += evaluate_sole_immunity_bonus(side, opp_side, sole_immunity_eval());

    if side.side_conditions.reflect > 0 {
        score += REFLECT;
    }
    if side.side_conditions.light_screen > 0 {
        score += LIGHT_SCREEN;
    }
    if side.side_conditions.aurora_veil > 0 {
        score += AURORA_VEIL;
    }
    score += side.side_conditions.safeguard as f32 * SAFE_GUARD;
    if side.side_conditions.tailwind > 0 {
        score += TAILWIND;
    }
    score += side.side_conditions.healing_wish as f32 * HEALING_WISH;
    score += evaluate_wish(side);
    score += evaluate_regen_pivot_with_scale(side, opp_side, regen_pivot_eval_scale());
    score += evaluate_regen_cushion_with_scale(side, opp_side, regen_cushion_scale());

    score
}

pub fn evaluate(state: &State) -> f32 {
    let h = evaluate_side(&state.side_one, &state.side_two)
        - evaluate_side(&state.side_two, &state.side_one);
    let blend = super::nnue::nnue_blend();
    if blend > 0.0 {
        if let Some(nn_logit) = super::nnue::nnue_eval(state) {
            return (1.0 - blend) * h + blend * (80.0 * nn_logit);
        }
    }
    h
}

#[cfg(test)]
mod wish_weight_tests {
    use super::*;

    #[test]
    fn wish_eval_scales_with_configured_weight() {
        let mut side = Side::default();
        side.wish = (1, 250);
        // Active/teammate missing 40% HP (300/500 -> effective_heal = 200 -> 0.4 * 2 = 0.8)
        side.get_active().maxhp = 500;
        side.get_active().hp = 300;

        for (w, expected) in [(0.0, 0.0), (5.0, 4.0), (15.0, 12.0), (25.0, 20.0)] {
            let got = evaluate_wish_with_weight(&side, w);
            assert!(
                (got - expected).abs() < 1e-4,
                "w={}: expected {}, got {}",
                w,
                expected,
                got
            );
        }

        // Full-HP team yields 0.0 regardless of weight
        side.get_active().hp = 500;
        assert_eq!(evaluate_wish_with_weight(&side, 25.0), 0.0);
    }

    #[test]
    fn regen_pivot_credit_applies_only_on_valid_force_switch() {
        let mut side = Side::default();
        let opp = Side::default();
        side.force_switch = true;
        // Make active Alomomola injured (267/534 -> regen_heal = 178 -> +33.33)
        // and ensure >= 2 alive Pokémon on side (Side::default() has 6 alive or set p1).
        side.pokemon.pkmn[1].maxhp = 500;
        side.pokemon.pkmn[1].hp = 500;
        let active = side.get_active();
        active.maxhp = 534;
        active.hp = 267;
        active.ability = Abilities::REGENERATOR;

        let got = evaluate_regen_pivot_with_scale(&side, &opp, 1.0);
        assert!(
            (got - (100.0 * 178.0 / 534.0)).abs() < 1e-4,
            "expected ~33.333, got {}",
            got
        );
        assert_eq!(evaluate_regen_pivot_with_scale(&side, &opp, 0.0), 0.0);

        // Partial missing HP caps at (maxhp - hp)
        side.get_active().hp = 480;
        let partial = evaluate_regen_pivot_with_scale(&side, &opp, 1.0);
        assert!(
            (partial - (100.0 * 54.0 / 534.0)).abs() < 1e-4,
            "expected ~10.112, got {}",
            partial
        );

        // Disabled when not force_switch, full HP, fainted, Neutralizing Gas, or last mon
        side.get_active().hp = 267;
        side.force_switch = false;
        assert_eq!(evaluate_regen_pivot_with_scale(&side, &opp, 1.0), 0.0);
        side.force_switch = true;

        side.get_active().hp = 534;
        assert_eq!(evaluate_regen_pivot_with_scale(&side, &opp, 1.0), 0.0);

        side.get_active().hp = 0;
        assert_eq!(evaluate_regen_pivot_with_scale(&side, &opp, 1.0), 0.0);

        side.get_active().hp = 267;
        let mut opp_ngas = Side::default();
        opp_ngas.get_active().hp = 100;
        opp_ngas.get_active().ability = Abilities::NEUTRALIZINGGAS;
        assert_eq!(evaluate_regen_pivot_with_scale(&side, &opp_ngas, 1.0), 0.0);

        for idx in 1..6 {
            side.pokemon.pkmn[idx].hp = 0;
        }
        assert_eq!(evaluate_regen_pivot_with_scale(&side, &opp, 1.0), 0.0);
    }

    #[test]
    fn def_boost_discounted_vs_wicked_blow_and_sacred_sword() {
        let mut side = Side::default();
        side.attack_boost = 2;
        side.defense_boost = 2;
        let active = side.get_active();
        active.hp = 400;
        active.maxhp = 504;
        active.ability = Abilities::UNAWARE;
        active.moves.m0.id = Choices::REST;
        active.moves.m0.pp = 8;

        let make_opp = |move_id: Choices, pp: i8, hp: i16| {
            let mut o = Side::default();
            let oa = o.get_active();
            oa.hp = hp;
            oa.maxhp = 341;
            oa.moves.m0.id = move_id;
            oa.moves.m0.pp = pp;
            o
        };

        let normal_opp = make_opp(Choices::EARTHQUAKE, 16, 341);
        let wb_opp = make_opp(Choices::WICKEDBLOW, 8, 341);
        let ss_opp = make_opp(Choices::SACREDSWORD, 24, 341);
        let wb_empty_opp = make_opp(Choices::WICKEDBLOW, 0, 341);
        let wb_fainted_opp = make_opp(Choices::WICKEDBLOW, 8, 0);

        let our_pkmn = side.get_active_immutable();
        let normal_score = evaluate_active_boosts(&side, &normal_opp, our_pkmn);
        let wb_score = evaluate_active_boosts(&side, &wb_opp, our_pkmn);
        let ss_score = evaluate_active_boosts(&side, &ss_opp, our_pkmn);
        let wb_empty_score = evaluate_active_boosts(&side, &wb_empty_opp, our_pkmn);
        let wb_fainted_score = evaluate_active_boosts(&side, &wb_fainted_opp, our_pkmn);

        assert!(
            wb_score < normal_score,
            "expected Wicked Blow ({}) < Earthquake ({})",
            wb_score,
            normal_score
        );
        assert!(
            ss_score < normal_score,
            "expected Sacred Sword ({}) < Earthquake ({})",
            ss_score,
            normal_score
        );
        assert_eq!(wb_empty_score, normal_score);
        assert_eq!(wb_fainted_score, normal_score);

        // Shell Armor blocks guaranteed-crit Wicked Blow, but NOT Sacred Sword.
        side.get_active().ability = Abilities::SHELLARMOR;
        let armor_pkmn = side.get_active_immutable();
        let armor_normal = evaluate_active_boosts(&side, &normal_opp, armor_pkmn);
        let armor_wb = evaluate_active_boosts(&side, &wb_opp, armor_pkmn);
        let armor_ss = evaluate_active_boosts(&side, &ss_opp, armor_pkmn);
        assert_eq!(armor_wb, armor_normal);
        assert!(
            armor_ss < armor_normal,
            "expected Sacred Sword ({}) < Earthquake ({}) even with Shell Armor",
            armor_ss,
            armor_normal
        );
    }

    #[test]
    fn used_tera_penalty_parsing_and_clamping() {
        assert_eq!(USED_TERA, -35.0);
        assert_eq!(parse_used_tera_penalty("-60.0"), Some(-60.0));
        assert_eq!(parse_used_tera_penalty("-85"), Some(-85.0));
        assert_eq!(parse_used_tera_penalty("-250.0"), Some(-150.0));
        assert_eq!(parse_used_tera_penalty("12.5"), Some(0.0));
        assert_eq!(parse_used_tera_penalty("NaN"), None);
        assert_eq!(parse_used_tera_penalty("inf"), None);
        assert_eq!(parse_used_tera_penalty("abc"), None);
    }

    #[test]
    fn hazards_cannot_push_living_mon_below_alive_floor() {
        let mut side = Side::default();
        let opp = Side::default();
        side.side_conditions.stealth_rock = 1;
        side.side_conditions.spikes = 3;
        side.side_conditions.toxic_spikes = 2;
        let p = side.get_active();
        p.maxhp = 404;
        p.hp = 102;
        p.item = Items::NONE;
        p.types = (PokemonType::ROCK, PokemonType::TYPELESS);
        p.moves[&crate::state::PokemonMoveIndex::M0].id = Choices::RECOVER;
        p.moves[&crate::state::PokemonMoveIndex::M0].pp = 0;

        let got = evaluate_side(&side, &opp);
        assert!(
            got >= POKEMON_ALIVE,
            "expected living mon with SR+3 Spikes+2 TSpikes >= {}, got {}",
            POKEMON_ALIVE,
            got
        );
    }

    #[test]
    fn natural_cure_seismic_toss_and_salt_cure_ability_fixes() {
        let mut blissey = Pokemon::default();
        blissey.ability = Abilities::NATURALCURE;
        blissey.moves[&crate::state::PokemonMoveIndex::M0].id = Choices::SEISMICTOSS;
        blissey.moves[&crate::state::PokemonMoveIndex::M0].choice =
            crate::choices::MOVES.get(&Choices::SEISMICTOSS).unwrap().clone();
        assert_eq!(evaluate_burned(&blissey), BURN_BASE_CHIP);

        blissey.status = PokemonStatus::TOXIC;
        let with_switch = evaluate_pokemon(&blissey, true);
        let no_switch = evaluate_pokemon(&blissey, false);
        assert!(
            with_switch > no_switch,
            "expected Natural Cure Toxic penalty to be discounted with switch ({} vs {})",
            with_switch,
            no_switch
        );

        let mut gliscor = Pokemon::default();
        gliscor.ability = Abilities::POISONHEAL;
        gliscor.status = PokemonStatus::TOXIC;
        assert_eq!(evaluate_salt_cure(&gliscor), SALT_CURE * 0.25);

        let mut mg = Pokemon::default();
        mg.ability = Abilities::MAGICGUARD;
        assert_eq!(evaluate_salt_cure(&mg), 0.0);
    }

    #[test]
    fn wish_discounts_entry_hazards_on_non_boots_bench() {
        let mut side = Side::default();
        side.wish = (1, 267);
        side.side_conditions.stealth_rock = 1;
        side.side_conditions.spikes = 3;
        side.get_active().maxhp = 534;
        side.get_active().hp = 534;

        let bench = &mut side.pokemon[crate::state::PokemonIndex::P1];
        bench.maxhp = 355;
        bench.hp = 168;
        bench.types = (PokemonType::STEEL, PokemonType::TYPELESS);
        bench.item = Items::NONE;
        let non_boots = evaluate_wish_with_weight(&side, 5.0);

        side.pokemon[crate::state::PokemonIndex::P1].item = Items::HEAVYDUTYBOOTS;
        let boots = evaluate_wish_with_weight(&side, 5.0);
        assert!(
            boots > non_boots,
            "expected Boots bench Wish ({}) > non-Boots SR+3Spikes bench Wish ({})",
            boots,
            non_boots
        );
    }

    #[test]
    fn concave_move_pp_asset_and_regen_haze_hooks() {
        let mut p = Pokemon::default();
        p.moves[&crate::state::PokemonMoveIndex::M0].id = Choices::RECOVER;
        p.moves[&crate::state::PokemonMoveIndex::M0].choice.category = MoveCategory::Status;
        p.moves[&crate::state::PokemonMoveIndex::M0].pp = 8;
        p.moves[&crate::state::PokemonMoveIndex::M1].id = Choices::WATERFALL;
        p.moves[&crate::state::PokemonMoveIndex::M1].choice.category = MoveCategory::Physical;
        p.moves[&crate::state::PokemonMoveIndex::M1].pp = 24;
        p.moves[&crate::state::PokemonMoveIndex::M2].id = Choices::CURSE;
        p.moves[&crate::state::PokemonMoveIndex::M2].choice.category = MoveCategory::Status;
        p.moves[&crate::state::PokemonMoveIndex::M2].pp = 16;
        let base = evaluate_move_pp_with_scale(&p, 1.0);
        assert_eq!(base, 0.0);

        p.moves[&crate::state::PokemonMoveIndex::M1].pp = 23;
        let drop_high = base - evaluate_move_pp_with_scale(&p, 1.0);
        assert_eq!(drop_high, 0.0);

        p.moves[&crate::state::PokemonMoveIndex::M1].pp = 12;
        let at_12 = evaluate_move_pp_with_scale(&p, 1.0);
        p.moves[&crate::state::PokemonMoveIndex::M1].pp = 11;
        let drop_mid = at_12 - evaluate_move_pp_with_scale(&p, 1.0);

        p.moves[&crate::state::PokemonMoveIndex::M1].pp = 2;
        let at_2 = evaluate_move_pp_with_scale(&p, 1.0);
        p.moves[&crate::state::PokemonMoveIndex::M1].pp = 1;
        let drop_2_to_1 = at_2 - evaluate_move_pp_with_scale(&p, 1.0);
        p.moves[&crate::state::PokemonMoveIndex::M1].pp = 0;
        let drop_1_to_0 = at_2 - drop_2_to_1 - evaluate_move_pp_with_scale(&p, 1.0);
        assert!(drop_mid < drop_2_to_1 && drop_2_to_1 < drop_1_to_0);

        // Recovery PP drop (6->5) > attacking PP drop (12->11)
        p.moves[&crate::state::PokemonMoveIndex::M1].pp = 24;
        p.moves[&crate::state::PokemonMoveIndex::M0].pp = 6;
        let rec_6 = evaluate_move_pp_with_scale(&p, 1.0);
        p.moves[&crate::state::PokemonMoveIndex::M0].pp = 5;
        let rec_drop = rec_6 - evaluate_move_pp_with_scale(&p, 1.0);
        assert!(rec_drop > drop_mid);

        // At 6->5 PP with CURSE=6 (total_pp>=12), spending mono-attacker Waterfall costs strictly more than Curse (0.0)
        p.moves[&crate::state::PokemonMoveIndex::M0].pp = 8;
        p.moves[&crate::state::PokemonMoveIndex::M1].pp = 6;
        p.moves[&crate::state::PokemonMoveIndex::M2].pp = 6;
        let s_66 = evaluate_move_pp_with_scale(&p, 1.0);
        p.moves[&crate::state::PokemonMoveIndex::M1].pp = 5;
        let atk_drop_6_to_5 = s_66 - evaluate_move_pp_with_scale(&p, 1.0);
        p.moves[&crate::state::PokemonMoveIndex::M1].pp = 6;
        p.moves[&crate::state::PokemonMoveIndex::M2].pp = 5;
        let status_drop_6_to_5 = s_66 - evaluate_move_pp_with_scale(&p, 1.0);
        assert_eq!(status_drop_6_to_5, 0.0);
        assert!(atk_drop_6_to_5 > status_drop_6_to_5);

        // With a second attacking move (combined attack PP = 24 >= 12), spending 1 Waterfall costs 0.0
        p.moves[&crate::state::PokemonMoveIndex::M1].pp = 12;
        p.moves[&crate::state::PokemonMoveIndex::M2].pp = 16;
        p.moves[&crate::state::PokemonMoveIndex::M3].id = Choices::EARTHQUAKE;
        p.moves[&crate::state::PokemonMoveIndex::M3].choice.category = MoveCategory::Physical;
        p.moves[&crate::state::PokemonMoveIndex::M3].pp = 12;
        let multi_base = evaluate_move_pp_with_scale(&p, 1.0);
        p.moves[&crate::state::PokemonMoveIndex::M1].pp = 11;
        let multi_drop = multi_base - evaluate_move_pp_with_scale(&p, 1.0);
        assert_eq!(multi_drop, 0.0);

        // Regenerator cushion
        let mut side = Side::default();
        let opp = Side::default();
        side.get_active().ability = Abilities::REGENERATOR;
        side.get_active().maxhp = 300;
        side.get_active().hp = 200;
        side.pokemon[crate::state::PokemonIndex::P1].hp = 100;
        assert!(evaluate_regen_cushion_with_scale(&side, &opp, 0.5) > 0.0);
        assert_eq!(evaluate_regen_cushion_with_scale(&side, &opp, 0.0), 0.0);

        // Haze boost discount
        let mut h_side = Side::default();
        let mut h_opp = Side::default();
        h_side.attack_boost = 1;
        h_side.defense_boost = 1;
        h_side.speed_boost = -1;
        h_opp.get_active().hp = 400;
        h_opp.get_active().moves[&crate::state::PokemonMoveIndex::M0].id = Choices::HAZE;
        h_opp.get_active().moves[&crate::state::PokemonMoveIndex::M0].pp = 48;
        let full = evaluate_active_boosts_with_haze_scale(&h_side, &h_opp, h_side.get_active_immutable(), 1.0);
        let disc = evaluate_active_boosts_with_haze_scale(&h_side, &h_opp, h_side.get_active_immutable(), 0.35);
        assert!(disc < full, "expected haze discount ({}) < full ({})", disc, full);
    }
}

#[cfg(test)]
mod bucket_a_evaluate_tests {
    use super::*;
    use crate::choices::{Choice, Flags, MoveCategory};
    use crate::pokemon::PokemonName;
    use crate::state::{Move, PokemonIndex, PokemonMoveIndex};

    fn make_mv(id: Choices, move_type: PokemonType, category: MoveCategory, sound: bool) -> Move {
        let mut mv = Move::default();
        mv.id = id;
        mv.pp = 16;
        let mut flags = Flags::default();
        flags.sound = sound;
        mv.choice = Choice {
            move_type,
            category,
            flags,
            ..Default::default()
        };
        mv
    }

    #[test]
    fn active_unaware_discounts_boosts_with_hp_and_bench_guards() {
        let mut base = State::default();
        // Side 1: +2 Atk / +2 Def / +2 Spe sweeper
        base.side_one.get_active().ability = Abilities::NONE;
        base.side_one.get_active().hp = 350;
        base.side_one.get_active().maxhp = 350;
        base.side_one.get_active().moves.m0 =
            make_mv(Choices::EARTHQUAKE, PokemonType::GROUND, MoveCategory::Physical, false);
        // Side 2: full-HP Unaware wall + non-Unaware living bench mon
        base.side_two.get_active().ability = Abilities::UNAWARE;
        base.side_two.get_active().hp = 500;
        base.side_two.get_active().maxhp = 500;
        base.side_two.pokemon[PokemonIndex::P1].ability = Abilities::NONE;
        base.side_two.pokemon[PokemonIndex::P1].hp = 300;
        base.side_two.pokemon[PokemonIndex::P1].maxhp = 300;

        let (off_full, def_full) = active_unaware_boost_scales(
            &base.side_one,
            base.side_one.get_active_immutable(),
            &base.side_two,
        );
        assert!((off_full - 0.25).abs() < 1e-4);
        assert!((def_full - 0.25).abs() < 1e-4);

        // Low-HP Unaware wall scales smoothly between 0.25 and 1.0
        let mut low_hp = base.clone();
        low_hp.side_two.get_active().hp = 100; // 20% HP -> 1 - 0.75 * 0.2 = 0.85
        let (off_low, def_low) = active_unaware_boost_scales(
            &low_hp.side_one,
            low_hp.side_one.get_active_immutable(),
            &low_hp.side_two,
        );
        assert!((off_low - 0.85).abs() < 1e-4);
        assert!((def_low - 0.85).abs() < 1e-4);

        // No living non-Unaware bench -> residual 0.0
        let mut solo_unaware = base.clone();
        for idx in 1..6 {
            solo_unaware.side_two.pokemon.pkmn[idx].hp = 0;
        }
        let (off_solo, def_solo) = active_unaware_boost_scales(
            &solo_unaware.side_one,
            solo_unaware.side_one.get_active_immutable(),
            &solo_unaware.side_two,
        );
        assert_eq!(off_solo, 0.0);
        assert_eq!(def_solo, 0.0);

        // Speed boost untouched by Unaware
        let mut spe_only = base.clone();
        spe_only.side_one.speed_boost = 2;
        assert_eq!(evaluate(&spe_only) - evaluate(&base), 60.0);

        // Stored Power / bypasses_unaware keep off_scale = 1.0 while def_scale stays discounted
        let mut sp = base.clone();
        sp.side_one.get_active().moves.m0 =
            make_mv(Choices::STOREDPOWER, PokemonType::PSYCHIC, MoveCategory::Special, false);
        let (off_sp, def_sp) = active_unaware_boost_scales(
            &sp.side_one,
            sp.side_one.get_active_immutable(),
            &sp.side_two,
        );
        assert_eq!(off_sp, 1.0);
        assert!((def_sp - 0.25).abs() < 1e-4);

        // Unrevealed 4th move slot + high boosts (+4 -> 0.50, +6 -> 0.75) respects Stored Power/Power Trip risk
        // only for species that can legally learn them in Gen 9 (e.g. Umbreon, Corviknight).
        assert!(PokemonName::CORVIKNIGHT.can_learn_boost_bp_move());
        assert!(!PokemonName::KYOGRE.can_learn_boost_bp_move());
        let mut unk_hi = base.clone();
        unk_hi.side_one.get_active().id = PokemonName::UMBREON;
        unk_hi.side_one.get_active().moves.m3.id = Choices::NONE;
        unk_hi.side_one.special_attack_boost = 2;
        unk_hi.side_one.special_defense_boost = 2;
        let (off_u4, _) = active_unaware_boost_scales(
            &unk_hi.side_one,
            unk_hi.side_one.get_active_immutable(),
            &unk_hi.side_two,
        );
        assert!((off_u4 - 0.50).abs() < 1e-4);
        unk_hi.side_one.special_attack_boost = 3;
        unk_hi.side_one.special_defense_boost = 3;
        let (off_u6, _) = active_unaware_boost_scales(
            &unk_hi.side_one,
            unk_hi.side_one.get_active_immutable(),
            &unk_hi.side_two,
        );
        assert!((off_u6 - 0.75).abs() < 1e-4);

        // Non-learners with an unrevealed slot keep the full Unaware discount even at +6.
        for non_learner in [
            PokemonName::KYOGRE,
            PokemonName::ZACIANCROWNED,
            PokemonName::ETERNATUS,
        ] {
            let mut nl = unk_hi.clone();
            nl.side_one.get_active().id = non_learner;
            let (off_nl, _) = active_unaware_boost_scales(
                &nl.side_one,
                nl.side_one.get_active_immutable(),
                &nl.side_two,
            );
            assert!((off_nl - 0.25).abs() < 1e-4);
        }

        // Neutralizing Gas disables Unaware discount
        let mut ngas = base.clone();
        ngas.side_one.get_active().ability = Abilities::NEUTRALIZINGGAS;
        let (off_ng, def_ng) = active_unaware_boost_scales(
            &ngas.side_one,
            ngas.side_one.get_active_immutable(),
            &ngas.side_two,
        );
        assert_eq!(off_ng, 1.0);
        assert_eq!(def_ng, 1.0);

        // Exact side-swap antisymmetry
        let mut asym = base.clone();
        asym.side_one.attack_boost = 3;
        asym.side_one.defense_boost = 2;
        asym.side_one.speed_boost = 1;
        let mut swapped = asym.clone();
        std::mem::swap(&mut swapped.side_one, &mut swapped.side_two);
        assert_eq!(evaluate(&asym), -evaluate(&swapped));
    }

    #[test]
    fn burn_eval_fixes_special_chip_utility_pivots_and_clamp_dead_zone() {
        // Pure special attacker -> default -8.0, tunable via POKE_ENGINE_BURN_SPECIAL_CHIP; Magic Guard -> 0.0
        let mut kyogre = Pokemon::default();
        kyogre.attack = 200;
        kyogre.special_attack = 400;
        kyogre.moves.m0 =
            make_mv(Choices::WATERSPOUT, PokemonType::WATER, MoveCategory::Special, false);
        assert_eq!(evaluate_burned(&kyogre), BURN_BASE_CHIP);
        assert_eq!(evaluate_burned_with_special_chip(&kyogre, -4.0), -4.0);
        assert_eq!(evaluate_burned_with_special_chip(&kyogre, 0.0), 0.0);

        kyogre.ability = Abilities::MAGICGUARD;
        assert_eq!(evaluate_burned(&kyogre), 0.0);
        assert_eq!(evaluate_burned_with_special_chip(&kyogre, -4.0), 0.0);

        // Physical attacker is unaffected by special_chip=0.0
        let mut koraidon = Pokemon::default();
        koraidon.attack = 369;
        koraidon.special_attack = 185;
        koraidon.moves.m0 =
            make_mv(Choices::COLLISIONCOURSE, PokemonType::FIGHTING, MoveCategory::Physical, false);
        koraidon.moves.m1 =
            make_mv(Choices::FLAREBLITZ, PokemonType::FIRE, MoveCategory::Physical, false);
        assert!((evaluate_burned_with_special_chip(&koraidon, 0.0) - (-44.0)).abs() < 1e-4);

        // Alomomola with only Flip Turn -> -8.0 + 0.25 * -18.0 = -12.5
        let mut alo = Pokemon::default();
        alo.attack = 186;
        alo.special_attack = 116;
        alo.moves.m0 = make_mv(Choices::FLIPTURN, PokemonType::WATER, MoveCategory::Physical, false);
        alo.moves.m1 = make_mv(Choices::WISH, PokemonType::NORMAL, MoveCategory::Status, false);
        assert!((evaluate_burned(&alo) - (-12.5)).abs() < 1e-4);

        // Facade is ignored
        let mut facade_mon = Pokemon::default();
        facade_mon.moves.m0 =
            make_mv(Choices::FACADE, PokemonType::NORMAL, MoveCategory::Physical, false);
        assert_eq!(evaluate_burned(&facade_mon), BURN_BASE_CHIP);

        // 3-4 physical moves cap at -8 + 2 * -18 = -44.0 so Roost 15%->65% on Dragonite is positive
        let mut dnite = Pokemon::default();
        dnite.maxhp = 355;
        dnite.hp = 53; // ~15%
        dnite.item = Items::HEAVYDUTYBOOTS;
        dnite.status = PokemonStatus::BURN;
        dnite.moves.m0 =
            make_mv(Choices::EARTHQUAKE, PokemonType::GROUND, MoveCategory::Physical, false);
        dnite.moves.m1 =
            make_mv(Choices::ICESPINNER, PokemonType::ICE, MoveCategory::Physical, false);
        dnite.moves.m2 =
            make_mv(Choices::STONEEDGE, PokemonType::ROCK, MoveCategory::Physical, false);
        dnite.moves.m3 = make_mv(Choices::ROOST, PokemonType::FLYING, MoveCategory::Status, false);
        assert!((evaluate_burned(&dnite) - (-44.0)).abs() < 1e-4);
        let low = evaluate_pokemon(&dnite, true);
        dnite.hp = 231; // ~65%
        let healed = evaluate_pokemon(&dnite, true);
        assert!(
            healed > low + 25.0,
            "Expected Roost on burned Dragonite to yield strong positive eval: {} vs {}",
            healed,
            low
        );
    }

    #[test]
    fn hazard_eval_handles_sr_effectiveness_tspikes_web_immunities_and_last_mon() {
        let mut side = Side::default();
        side.side_conditions.stealth_rock = 1;

        // 0.25x, 0.5x, 1x, 2x, 4x (clamped to 3x)
        let mut p = Pokemon::default();
        p.item = Items::NONE;
        p.types = (PokemonType::STEEL, PokemonType::GROUND); // 0.25x Rock
        assert!((evaluate_hazards(&p, &side, true) - (-2.5)).abs() < 1e-4);

        p.types = (PokemonType::STEEL, PokemonType::TYPELESS); // 0.5x Rock
        assert!((evaluate_hazards(&p, &side, true) - (-5.0)).abs() < 1e-4);

        p.types = (PokemonType::NORMAL, PokemonType::TYPELESS); // 1x Rock
        assert!((evaluate_hazards(&p, &side, true) - (-10.0)).abs() < 1e-4);

        p.types = (PokemonType::FIRE, PokemonType::TYPELESS); // 2x Rock
        assert!((evaluate_hazards(&p, &side, true) - (-20.0)).abs() < 1e-4);

        p.types = (PokemonType::FIRE, PokemonType::FLYING); // 4x Rock -> clamped to 3x
        assert!((evaluate_hazards(&p, &side, true) - (-30.0)).abs() < 1e-4);

        // Last mon (!has_switch) ignores all hazards
        assert_eq!(evaluate_hazards(&p, &side, false), 0.0);

        // Toxic Spikes immunities
        let mut tsp = Side::default();
        tsp.side_conditions.toxic_spikes = 2;
        for (types, ability, status) in [
            ((PokemonType::POISON, PokemonType::GROUND), Abilities::NONE, PokemonStatus::NONE),
            ((PokemonType::STEEL, PokemonType::FAIRY), Abilities::NONE, PokemonStatus::NONE),
            ((PokemonType::ROCK, PokemonType::TYPELESS), Abilities::PURIFYINGSALT, PokemonStatus::NONE),
            ((PokemonType::NORMAL, PokemonType::TYPELESS), Abilities::IMMUNITY, PokemonStatus::NONE),
            ((PokemonType::NORMAL, PokemonType::TYPELESS), Abilities::COMATOSE, PokemonStatus::NONE),
            ((PokemonType::GROUND, PokemonType::TYPELESS), Abilities::POISONHEAL, PokemonStatus::NONE),
            ((PokemonType::NORMAL, PokemonType::TYPELESS), Abilities::NONE, PokemonStatus::BURN),
        ] {
            let mut m = Pokemon::default();
            m.types = types;
            m.ability = ability;
            m.status = status;
            assert_eq!(evaluate_hazards(&m, &tsp, true), 0.0);
        }
        let mut vuln = Pokemon::default();
        assert_eq!(evaluate_hazards(&vuln, &tsp, true), -14.0);

        // Sticky Web immunities
        let mut web = Side::default();
        web.side_conditions.sticky_web = 1;
        for (ability, item) in [
            (Abilities::CLEARBODY, Items::NONE),
            (Abilities::FULLMETALBODY, Items::NONE),
            (Abilities::WHITESMOKE, Items::NONE),
            (Abilities::DEFIANT, Items::NONE),
            (Abilities::COMPETITIVE, Items::NONE),
            (Abilities::CONTRARY, Items::NONE),
            (Abilities::NONE, Items::CLEARAMULET),
        ] {
            let mut m = Pokemon::default();
            m.ability = ability;
            m.item = item;
            assert_eq!(evaluate_hazards(&m, &web, true), 0.0);
        }
        vuln.ability = Abilities::NONE;
        vuln.item = Items::NONE;
        assert_eq!(evaluate_hazards(&vuln, &web, true), STICKY_WEB);
    }

    #[test]
    fn mono_category_filters_irrelevant_offensive_boosts_and_drops() {
        let mut base = State::default();

        // Clodsire: only Earthquake (physical) -> -1 SpA Moonblast drop = 0.0
        let clod = base.side_one.get_active();
        clod.moves.m0 =
            make_mv(Choices::EARTHQUAKE, PokemonType::GROUND, MoveCategory::Physical, false);
        clod.moves.m1 = make_mv(Choices::RECOVER, PokemonType::NORMAL, MoveCategory::Status, false);
        clod.moves.m2 = make_mv(Choices::TOXIC, PokemonType::POISON, MoveCategory::Status, false);
        clod.moves.m3 = make_mv(Choices::HAZE, PokemonType::ICE, MoveCategory::Status, false);
        let mut clod_drop = base.clone();
        clod_drop.side_one.special_attack_boost = -1;
        assert_eq!(evaluate(&clod_drop) - evaluate(&base), 0.0);
        let mut clod_atk = base.clone();
        clod_atk.side_one.attack_boost = 1;
        assert_eq!(evaluate(&clod_atk) - evaluate(&base), 30.0);

        // Skeledirge: only Torch Song & Hex (special) -> -1 Atk Intimidate = 0.0
        let mut dirge_base = State::default();
        let dirge = dirge_base.side_one.get_active();
        dirge.moves.m0 =
            make_mv(Choices::TORCHSONG, PokemonType::FIRE, MoveCategory::Special, true);
        dirge.moves.m1 = make_mv(Choices::HEX, PokemonType::GHOST, MoveCategory::Special, false);
        dirge.moves.m2 =
            make_mv(Choices::WILLOWISP, PokemonType::FIRE, MoveCategory::Status, false);
        dirge.moves.m3 =
            make_mv(Choices::SLACKOFF, PokemonType::NORMAL, MoveCategory::Status, false);
        let mut dirge_drop = dirge_base.clone();
        dirge_drop.side_one.attack_boost = -1;
        assert_eq!(evaluate(&dirge_drop) - evaluate(&dirge_base), 0.0);

        // Body Press / Foul Play / Seismic Toss do not mark uses_atk
        let mut bp = Pokemon::default();
        bp.moves.m0 =
            make_mv(Choices::BODYPRESS, PokemonType::FIGHTING, MoveCategory::Physical, false);
        bp.moves.m1 = make_mv(Choices::FOULPLAY, PokemonType::DARK, MoveCategory::Physical, false);
        bp.moves.m2 =
            make_mv(Choices::SEISMICTOSS, PokemonType::FIGHTING, MoveCategory::Physical, false);
        bp.moves.m3 = make_mv(Choices::RECOVER, PokemonType::NORMAL, MoveCategory::Status, false);
        assert_eq!(attacking_category_usage(&bp, &Side::default()), (false, false));

        // Tera Blast respects terastallized + higher offensive stat
        let mut tb_side = Side::default();
        {
            let tb = tb_side.get_active();
            tb.attack = 300;
            tb.special_attack = 150;
            tb.terastallized = true;
            tb.moves.m0 =
                make_mv(Choices::TERABLAST, PokemonType::NORMAL, MoveCategory::Special, false);
            tb.moves.m1 = make_mv(Choices::RECOVER, PokemonType::NORMAL, MoveCategory::Status, false);
            tb.moves.m2 = make_mv(Choices::PROTECT, PokemonType::NORMAL, MoveCategory::Status, false);
            tb.moves.m3 = make_mv(Choices::TOXIC, PokemonType::POISON, MoveCategory::Status, false);
        }
        assert_eq!(
            attacking_category_usage(tb_side.get_active_immutable(), &tb_side),
            (true, false)
        );

        // Photon Geyser uses boosted stats (equal raw stats, +2 Atk -> physical)
        let mut pg_side = Side::default();
        pg_side.attack_boost = 2;
        {
            let pg = pg_side.get_active();
            pg.attack = 200;
            pg.special_attack = 200;
            pg.moves.m0 =
                make_mv(Choices::PHOTONGEYSER, PokemonType::PSYCHIC, MoveCategory::Special, false);
            pg.moves.m1 = make_mv(Choices::RECOVER, PokemonType::NORMAL, MoveCategory::Status, false);
            pg.moves.m2 = make_mv(Choices::PROTECT, PokemonType::NORMAL, MoveCategory::Status, false);
            pg.moves.m3 = make_mv(Choices::CALMMIND, PokemonType::PSYCHIC, MoveCategory::Status, false);
        }
        assert_eq!(
            attacking_category_usage(pg_side.get_active_immutable(), &pg_side),
            (true, false)
        );

        // evaluate_burned skips PP-depleted physical moves
        let mut empty_phys = Pokemon::default();
        empty_phys.moves.m0 =
            make_mv(Choices::WATERFALL, PokemonType::WATER, MoveCategory::Physical, false);
        empty_phys.moves.m0.pp = 0;
        assert_eq!(evaluate_burned(&empty_phys), BURN_BASE_CHIP);

        // All NONE / unknown slots preserve both (true, true)
        let mut unknown = Pokemon::default();
        unknown.moves[&PokemonMoveIndex::M0].id = Choices::NONE;
        assert_eq!(attacking_category_usage(&unknown, &Side::default()), (true, true));
    }

    #[test]
    fn rest_countdown_dead_focus_sash_and_substitute_sound_bypass() {
        // Rest countdown
        let mut m = Pokemon::default();
        m.status = PokemonStatus::SLEEP;
        m.rest_turns = 3;
        assert_eq!(evaluate_sleep(&m), -25.0);
        m.rest_turns = 2;
        assert_eq!(evaluate_sleep(&m), -12.5);
        m.rest_turns = 1;
        assert_eq!(evaluate_sleep(&m), 0.0);
        m.rest_turns = 0; // regular sleep
        assert_eq!(evaluate_sleep(&m), -25.0);

        // Dead Focus Sash
        let mut sash = Pokemon::default();
        sash.item = Items::FOCUSSASH;
        sash.maxhp = 300;
        sash.hp = 300;
        let full_score = evaluate_pokemon(&sash, true);
        sash.hp = 299;
        let chip_score = evaluate_pokemon(&sash, true);
        assert!(
            full_score - chip_score > 10.0,
            "Expected dead Focus Sash to lose +10.0 item credit: {} -> {}",
            full_score,
            chip_score
        );

        // Substitute health scaling & Torch Song sound bypass
        let mut base = State::default();
        base.side_one.get_active().maxhp = 400;
        base.side_one.get_active().hp = 300;
        base.side_one
            .volatile_statuses
            .insert(PokemonVolatileStatus::SUBSTITUTE);
        base.side_one.substitute_health = 100; // full 25% sub

        let sub_full = evaluate_substitute(&base.side_one, &base.side_two, base.side_one.get_active_immutable());
        assert!((sub_full - 75.0).abs() < 1e-4);

        let mut low_sub = base.clone();
        low_sub.side_one.substitute_health = 1;
        let sub_low = evaluate_substitute(&low_sub.side_one, &low_sub.side_two, low_sub.side_one.get_active_immutable());
        assert!(sub_low < 35.0 && sub_low >= 29.0);

        // Opponent Skeledirge with Torch Song (sound move) at full HP -> 0.30x
        let mut dirge = base.clone();
        dirge.side_two.get_active().hp = 400;
        dirge.side_two.get_active().maxhp = 400;
        dirge.side_two.get_active().moves.m0 =
            make_mv(Choices::TORCHSONG, PokemonType::FIRE, MoveCategory::Special, true);
        let sub_vs_dirge = evaluate_substitute(&dirge.side_one, &dirge.side_two, dirge.side_one.get_active_immutable());
        assert!((sub_vs_dirge - 22.5).abs() < 1e-4);

        // Exact side-swap antisymmetry
        let mut swapped = dirge.clone();
        std::mem::swap(&mut swapped.side_one, &mut swapped.side_two);
        assert_eq!(evaluate(&dirge), -evaluate(&swapped));
    }
}

#[cfg(test)]
mod bucket_b_lever_tests {
    use super::*;
    use crate::state::PokemonMoveIndex;

    #[test]
    fn defaults_are_zero_no_op() {
        assert_eq!(sleep_talk_discount(), 0.0);
        assert_eq!(full_hp_shield_eval(), 0.0);
        assert_eq!(slow_speed_scale(), 0.0);
        assert_eq!(low_rec_pp_cliff(), 0.0);
        assert_eq!(rest_sleep_scale(), 1.0);

        let mut p = Pokemon::default();
        p.speed = 106;
        assert_eq!(speed_relevance_with_scale(&p, 0.0), 1.0);
    }

    #[test]
    fn low_rec_pp_cliff_and_rest_sleep_scale_behave_cleanly() {
        let mut p = Pokemon::default();
        p.moves[&PokemonMoveIndex::M0].id = Choices::SLACKOFF;
        p.moves[&PokemonMoveIndex::M0].choice.category = MoveCategory::Status;
        p.moves[&PokemonMoveIndex::M0].pp = 3;
        let base3 = evaluate_move_pp_with_params(&p, 1.5, 0.0);
        assert!((evaluate_move_pp_with_params(&p, 1.5, 1.0) - base3).abs() < 1e-4);
        p.moves[&PokemonMoveIndex::M0].pp = 2;
        let base2 = evaluate_move_pp_with_params(&p, 1.5, 0.0);
        assert!((evaluate_move_pp_with_params(&p, 1.5, 1.0) - (base2 - 6.0)).abs() < 1e-4);
        p.moves[&PokemonMoveIndex::M0].pp = 1;
        let base1 = evaluate_move_pp_with_params(&p, 1.5, 0.0);
        assert!((evaluate_move_pp_with_params(&p, 1.5, 1.0) - (base1 - 22.0)).abs() < 1e-4);
        p.moves[&PokemonMoveIndex::M0].pp = 0;
        let base0 = evaluate_move_pp_with_params(&p, 1.5, 0.0);
        assert!((evaluate_move_pp_with_params(&p, 1.5, 1.0) - (base0 - 46.0)).abs() < 1e-4);

        let mut s = Pokemon::default();
        s.status = PokemonStatus::SLEEP;
        s.rest_turns = 3;
        assert!((evaluate_sleep_with_params(&s, 0.0, 1.5) - (-37.5)).abs() < 1e-4);
        s.rest_turns = 2;
        assert!((evaluate_sleep_with_params(&s, 0.0, 1.5) - (-18.75)).abs() < 1e-4);
        s.rest_turns = 1;
        assert_eq!(evaluate_sleep_with_params(&s, 0.0, 1.5), 0.0);
        s.rest_turns = 0;
        assert_eq!(evaluate_sleep_with_params(&s, 0.0, 1.5), -25.0);
    }

    #[test]
    fn sleep_talk_discount_scales_rest_monotonically_and_requires_pp() {
        let mut p = Pokemon::default();
        p.status = PokemonStatus::SLEEP;
        p.rest_turns = 3;
        p.moves[&PokemonMoveIndex::M0].id = Choices::SLEEPTALK;
        p.moves[&PokemonMoveIndex::M0].pp = 16;

        assert_eq!(evaluate_sleep_with_discount(&p, 0.0), -25.0);
        assert!((evaluate_sleep_with_discount(&p, 0.4) - (-15.0)).abs() < 1e-4);
        assert!((evaluate_sleep_with_discount(&p, 0.6) - (-10.0)).abs() < 1e-4);

        p.rest_turns = 2;
        assert!((evaluate_sleep_with_discount(&p, 0.4) - (-7.5)).abs() < 1e-4);
        p.rest_turns = 1;
        assert_eq!(evaluate_sleep_with_discount(&p, 0.4), 0.0);

        // No PP -> no discount
        p.rest_turns = 3;
        p.moves[&PokemonMoveIndex::M0].pp = 0;
        assert_eq!(evaluate_sleep_with_discount(&p, 0.6), -25.0);
    }

    #[test]
    fn full_hp_shield_bonus_guards_chip_status_eot_and_bypass() {
        let mut side = Side::default();
        let mut opp = Side::default();
        let d = side.get_active();
        d.ability = Abilities::MULTISCALE;
        d.maxhp = 355;
        d.hp = 355;

        assert_eq!(
            evaluate_full_hp_shield_with_bonus(&side, &opp, side.get_active_immutable(), true, 15.0),
            15.0
        );
        // Chipped
        side.get_active().hp = 354;
        assert_eq!(
            evaluate_full_hp_shield_with_bonus(&side, &opp, side.get_active_immutable(), true, 15.0),
            0.0
        );
        // Status EoT chip
        side.get_active().hp = 355;
        side.get_active().status = PokemonStatus::BURN;
        assert_eq!(
            evaluate_full_hp_shield_with_bonus(&side, &opp, side.get_active_immutable(), true, 15.0),
            0.0
        );
        // Active Salt Cure volatile
        side.get_active().status = PokemonStatus::NONE;
        side.volatile_statuses.insert(PokemonVolatileStatus::SALTCURE);
        assert_eq!(
            evaluate_full_hp_shield_with_bonus(&side, &opp, side.get_active_immutable(), true, 15.0),
            0.0
        );
        side.volatile_statuses.remove(&PokemonVolatileStatus::SALTCURE);

        // Mold Breaker cancels Multiscale/Tera Shell, NOT Shadow Shield
        opp.get_active().hp = 300;
        opp.get_active().ability = Abilities::MOLDBREAKER;
        assert_eq!(
            evaluate_full_hp_shield_with_bonus(&side, &opp, side.get_active_immutable(), true, 15.0),
            0.0
        );
        side.get_active().ability = Abilities::TERASHELL;
        assert_eq!(
            evaluate_full_hp_shield_with_bonus(&side, &opp, side.get_active_immutable(), true, 15.0),
            0.0
        );
        side.get_active().ability = Abilities::SHADOWSHIELD;
        assert_eq!(
            evaluate_full_hp_shield_with_bonus(&side, &opp, side.get_active_immutable(), true, 15.0),
            15.0
        );
        // Neutralizing Gas cancels Shadow Shield too
        opp.get_active().ability = Abilities::NEUTRALIZINGGAS;
        assert_eq!(
            evaluate_full_hp_shield_with_bonus(&side, &opp, side.get_active_immutable(), true, 15.0),
            0.0
        );
    }

    #[test]
    fn slow_speed_relevance_ramps_smoothly() {
        let mut p = Pokemon::default();
        p.speed = 106;
        assert!((speed_relevance_with_scale(&p, 1.0) - 0.15).abs() < 1e-4);
        assert!((speed_relevance_with_scale(&p, 0.5) - 0.575).abs() < 1e-4);
        p.speed = 190;
        assert!((speed_relevance_with_scale(&p, 1.0) - 0.5).abs() < 1e-4);
        p.speed = 260;
        assert!((speed_relevance_with_scale(&p, 1.0) - 1.0).abs() < 1e-4);
        p.speed = 400;
        assert!((speed_relevance_with_scale(&p, 1.0) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn paradox_boost_eval_respects_category_unaware_and_speed() {
        let mut side = Side::default();
        let mut opp = Side::default();
        opp.get_active().hp = 300;
        opp.get_active().maxhp = 300;
        let a = side.get_active();
        a.hp = 300;
        a.maxhp = 300;
        a.moves.m0.id = Choices::EARTHQUAKE;
        a.moves.m0.choice.category = MoveCategory::Physical;
        a.moves.m0.choice.move_type = PokemonType::GROUND;
        a.moves.m0.pp = 16;

        // Off-category SpA paradox boost yields 0 for a physical attacker
        side.volatile_statuses
            .insert(PokemonVolatileStatus::PROTOSYNTHESISSPA);
        assert_eq!(
            evaluate_paradox_boost_with_scale(&side, &opp, side.get_active_immutable(), 1.0),
            0.0
        );
        side.volatile_statuses
            .remove(&PokemonVolatileStatus::PROTOSYNTHESISSPA);

        // Matching Atk paradox boost gives 0.60 * 30.0 = 18.0
        side.volatile_statuses
            .insert(PokemonVolatileStatus::PROTOSYNTHESISATK);
        let atk_score =
            evaluate_paradox_boost_with_scale(&side, &opp, side.get_active_immutable(), 1.0);
        assert!((atk_score - 18.0).abs() < 1e-4, "got {}", atk_score);
        assert_eq!(
            evaluate_paradox_boost_with_scale(&side, &opp, side.get_active_immutable(), 0.0),
            0.0
        );

        // Unaware opponent discounts offensive paradox boost
        opp.get_active().ability = Abilities::UNAWARE;
        let unaware_score =
            evaluate_paradox_boost_with_scale(&side, &opp, side.get_active_immutable(), 1.0);
        assert!(unaware_score < atk_score, "got {}", unaware_score);

        // Speed paradox boost is full 1.00 * 30.0 = 30.0 (not Unaware-discounted)
        side.volatile_statuses
            .remove(&PokemonVolatileStatus::PROTOSYNTHESISATK);
        side.volatile_statuses
            .insert(PokemonVolatileStatus::QUARKDRIVESPE);
        let spe_score =
            evaluate_paradox_boost_with_scale(&side, &opp, side.get_active_immutable(), 1.0);
        assert!((spe_score - 30.0).abs() < 1e-4, "got {}", spe_score);
    }

    #[test]
    fn taunt_eval_scales_with_status_move_fraction() {
        let mut side = Side::default();
        let a = side.get_active();
        a.hp = 200;
        a.maxhp = 400;
        a.moves.m0.id = Choices::RECOVER;
        a.moves.m0.choice.category = MoveCategory::Status;
        a.moves.m0.pp = 8;
        a.moves.m1.id = Choices::TOXIC;
        a.moves.m1.choice.category = MoveCategory::Status;
        a.moves.m1.pp = 16;
        a.moves.m2.id = Choices::EARTHQUAKE;
        a.moves.m2.choice.category = MoveCategory::Physical;
        a.moves.m2.pp = 16;
        a.moves.m3.id = Choices::HAZE;
        a.moves.m3.choice.category = MoveCategory::Status;
        a.moves.m3.pp = 32;

        // Without TAUNT volatile => 0.0
        assert_eq!(
            evaluate_taunt_with_weight(&side, side.get_active_immutable(), -18.0),
            0.0
        );
        // With TAUNT: (1.5 + 1.0 + 0.0 + 1.0) / 4 = 0.875 * -18.0 = -15.75
        side.volatile_statuses.insert(PokemonVolatileStatus::TAUNT);
        let got = evaluate_taunt_with_weight(&side, side.get_active_immutable(), -18.0);
        assert!((got - (-15.75)).abs() < 1e-4, "got {}", got);
        assert_eq!(
            evaluate_taunt_with_weight(&side, side.get_active_immutable(), 0.0),
            0.0
        );
    }

    #[test]
    fn encore_eval_penalizes_status_and_immune_locks_more_than_attacks() {
        use crate::state::PokemonMoveIndex;

        let mut side = Side::default();
        let mut opp = Side::default();
        opp.get_active().hp = 300;
        opp.get_active().maxhp = 300;
        opp.get_active().types = (PokemonType::FLYING, PokemonType::TYPELESS);
        let a = side.get_active();
        a.hp = 300;
        a.maxhp = 300;
        a.moves.m0.id = Choices::CURSE;
        a.moves.m0.choice.category = MoveCategory::Status;
        a.moves.m0.pp = 16;
        a.moves.m1.id = Choices::EARTHQUAKE;
        a.moves.m1.choice.category = MoveCategory::Physical;
        a.moves.m1.choice.move_type = PokemonType::GROUND;
        a.moves.m1.pp = 16;
        a.moves.m2.id = Choices::WATERFALL;
        a.moves.m2.choice.category = MoveCategory::Physical;
        a.moves.m2.choice.move_type = PokemonType::WATER;
        a.moves.m2.pp = 16;

        // Without ENCORE => 0.0
        side.last_used_move = LastUsedMove::Move(PokemonMoveIndex::M0);
        assert_eq!(
            evaluate_encore_with_weight(&side, &opp, side.get_active_immutable(), -15.0),
            0.0
        );
        side.volatile_statuses.insert(PokemonVolatileStatus::ENCORE);

        // Status lock => full weight (-15.0)
        assert_eq!(
            evaluate_encore_with_weight(&side, &opp, side.get_active_immutable(), -15.0),
            -15.0
        );
        // Immune attack lock (EQ vs Flying) => full weight (-15.0)
        side.last_used_move = LastUsedMove::Move(PokemonMoveIndex::M1);
        assert_eq!(
            evaluate_encore_with_weight(&side, &opp, side.get_active_immutable(), -15.0),
            -15.0
        );
        // Hitting attack lock (Waterfall vs Flying) => 0.35 * -15.0 = -5.25
        side.last_used_move = LastUsedMove::Move(PokemonMoveIndex::M2);
        let hit_pen = evaluate_encore_with_weight(&side, &opp, side.get_active_immutable(), -15.0);
        assert!((hit_pen - (-5.25)).abs() < 1e-4, "got {}", hit_pen);
        // Non-move last used => 0.5 * -15.0 = -7.5
        side.last_used_move = LastUsedMove::None;
        let none_pen = evaluate_encore_with_weight(&side, &opp, side.get_active_immutable(), -15.0);
        assert!((none_pen - (-7.5)).abs() < 1e-4, "got {}", none_pen);
    }

    #[test]
    fn concave_hp_and_alive_bonus_defaults_and_curve() {
        assert_eq!(hp_concavity(), 0.0);
        assert_eq!(alive_bonus(), POKEMON_ALIVE);

        // c = 0.0 is an exact linear no-op
        for &f in &[0.0_f32, 0.05, 0.15, 0.5, 0.85, 1.0] {
            assert!((evaluate_hp_with_concavity(f, 0.0) - POKEMON_HP * f).abs() < 1e-5);
        }

        // c = 0.35 anchors 0% -> 0.0 and 100% -> 100.0 while lifting low-HP marginal value
        let c = 0.35;
        assert_eq!(evaluate_hp_with_concavity(0.0, c), 0.0);
        assert!((evaluate_hp_with_concavity(1.0, c) - POKEMON_HP).abs() < 1e-5);
        let s05 = evaluate_hp_with_concavity(0.05, c);
        let s15 = evaluate_hp_with_concavity(0.15, c);
        let s50 = evaluate_hp_with_concavity(0.50, c);
        assert!(s05 > 5.0 && (s05 - 11.076).abs() < 0.05, "s05={}", s05);
        assert!(s15 > 15.0 && (s15 - 23.305).abs() < 0.05, "s15={}", s15);
        assert!(s05 < s15 && s15 < s50 && s50 < POKEMON_HP);
        // Finishing a 15% mon yields strictly higher swing than linear
        assert!(s15 > 15.0);
    }

    #[test]
    fn test_regenerator_eval_bonus() {
        assert_eq!(regenerator_eval_weight(), 0.0);
        let mut p = Pokemon::default();
        p.ability = Abilities::REGENERATOR;
        assert_eq!(evaluate_regenerator_bonus(&p, true, 12.0), 12.0);
        assert_eq!(evaluate_regenerator_bonus(&p, false, 12.0), 0.0);
        assert_eq!(evaluate_regenerator_bonus(&p, true, 0.0), 0.0);
        p.ability = Abilities::UNAWARE;
        assert_eq!(evaluate_regenerator_bonus(&p, true, 12.0), 0.0);
    }

    #[test]
    fn def_boost_discounted_vs_pure_special_attacker() {
        use crate::choices::Choice;
        use crate::pokemon::PokemonName;
        use crate::state::Move;
        let mk_mv = |id: Choices, move_type: PokemonType, category: MoveCategory| {
            let mut mv = Move::default();
            mv.id = id;
            mv.pp = 16;
            mv.choice = Choice {
                move_type,
                category,
                ..Default::default()
            };
            mv
        };
        let mut side = Side::default();
        side.defense_boost = 1;
        side.attack_boost = 1;
        let me = side.get_active();
        me.id = PokemonName::DONDOZO;
        me.moves.m1 = mk_mv(Choices::WATERFALL, PokemonType::WATER, MoveCategory::Physical);
        me.moves.m2 = mk_mv(Choices::REST, PokemonType::PSYCHIC, MoveCategory::Status);

        let mut opp_phys = Side::default();
        for i in 1..6 {
            opp_phys.pokemon.pkmn[i].hp = 0;
        }
        opp_phys.get_active().moves.m1 =
            mk_mv(Choices::EARTHQUAKE, PokemonType::GROUND, MoveCategory::Physical);

        let mut opp_spec = Side::default();
        for i in 1..6 {
            opp_spec.pokemon.pkmn[i].hp = 0;
        }
        opp_spec.get_active().moves.m1 =
            mk_mv(Choices::TERASTARSTORM, PokemonType::NORMAL, MoveCategory::Special);

        let vs_phys = evaluate_active_boosts(&side, &opp_phys, side.get_active_immutable());
        let vs_spec = evaluate_active_boosts(&side, &opp_spec, side.get_active_immutable());
        assert!(
            vs_spec < vs_phys * 0.70,
            "expected +1/+1 Curse discounted vs pure special: vs_phys={} vs_spec={}",
            vs_phys,
            vs_spec
        );

        // Living physical attacker on bench lifts discount from 0.25 -> 0.50
        let mut opp_spec_with_phys_bench = opp_spec.clone();
        opp_spec_with_phys_bench.pokemon.pkmn[1].hp = 300;
        opp_spec_with_phys_bench.pokemon.pkmn[1].maxhp = 300;
        opp_spec_with_phys_bench.pokemon.pkmn[1].moves.m1 =
            mk_mv(Choices::EARTHQUAKE, PokemonType::GROUND, MoveCategory::Physical);
        let vs_spec_bench = evaluate_active_boosts(
            &side,
            &opp_spec_with_phys_bench,
            side.get_active_immutable(),
        );
        assert!(
            vs_spec_bench > vs_spec && vs_spec_bench < vs_phys,
            "expected bench phys attacker 0.50 between 0.25 and 1.0: spec={} bench={} phys={}",
            vs_spec,
            vs_spec_bench,
            vs_phys
        );
    }

    #[test]
    fn spd_boost_discounted_vs_pure_physical_attacker() {
        use crate::choices::Choice;
        use crate::pokemon::PokemonName;
        use crate::state::Move;
        let mk_mv = |id: Choices, move_type: PokemonType, category: MoveCategory| {
            let mut mv = Move::default();
            mv.id = id;
            mv.pp = 16;
            mv.choice = Choice {
                move_type,
                category,
                ..Default::default()
            };
            mv
        };
        let mut side = Side::default();
        side.special_defense_boost = 1;
        side.special_attack_boost = 1;
        let me = side.get_active();
        me.id = PokemonName::CLODSIRE;
        me.moves.m1 = mk_mv(Choices::FLAMETHROWER, PokemonType::FIRE, MoveCategory::Special);

        let mut opp_spec = Side::default();
        for i in 1..6 {
            opp_spec.pokemon.pkmn[i].hp = 0;
        }
        opp_spec.get_active().moves.m1 =
            mk_mv(Choices::ICEBEAM, PokemonType::ICE, MoveCategory::Special);

        let mut opp_phys = Side::default();
        for i in 1..6 {
            opp_phys.pokemon.pkmn[i].hp = 0;
        }
        opp_phys.get_active().moves.m1 =
            mk_mv(Choices::EARTHQUAKE, PokemonType::GROUND, MoveCategory::Physical);

        let vs_spec = evaluate_active_boosts(&side, &opp_spec, side.get_active_immutable());
        let vs_phys = evaluate_active_boosts(&side, &opp_phys, side.get_active_immutable());
        assert!(
            vs_phys < vs_spec * 0.70,
            "expected +1/+1 CM discounted vs pure physical: vs_spec={} vs_phys={}",
            vs_spec,
            vs_phys
        );
    }

    #[test]
    fn mixed_attacker_keeps_full_def_and_spd_boost_value() {
        use crate::choices::Choice;
        use crate::pokemon::PokemonName;
        use crate::state::Move;
        let mk_mv = |id: Choices, move_type: PokemonType, category: MoveCategory| {
            let mut mv = Move::default();
            mv.id = id;
            mv.pp = 16;
            mv.choice = Choice {
                move_type,
                category,
                ..Default::default()
            };
            mv
        };
        let mut side = Side::default();
        side.defense_boost = 1;
        side.special_defense_boost = 1;
        let me = side.get_active();
        me.id = PokemonName::DONDOZO;

        let mut opp_mixed = Side::default();
        opp_mixed.get_active().moves.m1 =
            mk_mv(Choices::EARTHQUAKE, PokemonType::GROUND, MoveCategory::Physical);
        opp_mixed.get_active().moves.m2 =
            mk_mv(Choices::ICEBEAM, PokemonType::ICE, MoveCategory::Special);

        let opp_none = Side::default();
        let vs_mixed = evaluate_active_boosts(&side, &opp_mixed, side.get_active_immutable());
        let vs_none = evaluate_active_boosts(&side, &opp_none, side.get_active_immutable());
        assert!((vs_mixed - vs_none).abs() < 1e-4, "mixed={} none={}", vs_mixed, vs_none);
    }

    #[test]
    fn test_def_boost_not_discounted_vs_psystrike_special_attacker() {
        use crate::choices::Choice;
        use crate::pokemon::PokemonName;
        use crate::state::Move;
        let mk_mv = |id: Choices, move_type: PokemonType, category: MoveCategory| {
            let mut mv = Move::default();
            mv.id = id;
            mv.pp = 16;
            mv.choice = Choice {
                move_type,
                category,
                ..Default::default()
            };
            mv
        };
        let mut side = Side::default();
        side.defense_boost = 2;
        side.get_active().id = PokemonName::DONDOZO;

        let mut opp_pure_spec = Side::default();
        for i in 1..6 {
            opp_pure_spec.pokemon.pkmn[i].hp = 0;
        }
        opp_pure_spec.get_active().moves.m1 =
            mk_mv(Choices::THUNDERBOLT, PokemonType::ELECTRIC, MoveCategory::Special);
        opp_pure_spec.get_active().moves.m2 =
            mk_mv(Choices::ICEBEAM, PokemonType::ICE, MoveCategory::Special);

        let mut opp_psystrike = opp_pure_spec.clone();
        opp_psystrike.get_active().moves.m3 =
            mk_mv(Choices::PSYSTRIKE, PokemonType::PSYCHIC, MoveCategory::Special);

        let opp_none = Side::default();
        let vs_none = evaluate_active_boosts(&side, &opp_none, side.get_active_immutable());
        let vs_spec = evaluate_active_boosts(&side, &opp_pure_spec, side.get_active_immutable());
        let vs_psy = evaluate_active_boosts(&side, &opp_psystrike, side.get_active_immutable());
        assert!(
            vs_spec < vs_none * 0.5,
            "expected pure special discount: vs_spec={} vs_none={}",
            vs_spec,
            vs_none
        );
        assert!(
            (vs_psy - vs_none).abs() < 1e-4,
            "expected Psystrike to keep full +2 Def value: vs_psy={} vs_none={}",
            vs_psy,
            vs_none
        );
    }

    #[test]
    fn test_def_boost_not_discounted_vs_body_press_wall() {
        use crate::choices::Choice;
        use crate::pokemon::PokemonName;
        use crate::state::Move;
        let mk_mv = |id: Choices, move_type: PokemonType, category: MoveCategory| {
            let mut mv = Move::default();
            mv.id = id;
            mv.pp = 16;
            mv.choice = Choice {
                move_type,
                category,
                ..Default::default()
            };
            mv
        };
        let mut side = Side::default();
        side.defense_boost = 2;
        side.get_active().id = PokemonName::DONDOZO;

        let mut opp_bp = Side::default();
        for i in 1..6 {
            opp_bp.pokemon.pkmn[i].hp = 0;
        }
        opp_bp.get_active().moves.m1 =
            mk_mv(Choices::BODYPRESS, PokemonType::FIGHTING, MoveCategory::Physical);

        let opp_none = Side::default();
        let vs_none = evaluate_active_boosts(&side, &opp_none, side.get_active_immutable());
        let vs_bp = evaluate_active_boosts(&side, &opp_bp, side.get_active_immutable());
        assert!(
            (vs_bp - vs_none).abs() < 1e-4,
            "expected Body Press to keep full +2 Def value: vs_bp={} vs_none={}",
            vs_bp,
            vs_none
        );
    }

    #[test]
    fn sole_immunity_bonus_protects_water_absorb_vs_alive_kyogre() {
        let mut side = Side::default();
        let mut opp = Side::default();
        for i in 1..6 {
            side.pokemon.pkmn[i].hp = 0;
            opp.pokemon.pkmn[i].hp = 0;
        }
        // Even low-HP & frozen Water Absorb mon keeps full +15.0 bonus vs alive Water threat.
        side.get_active().ability = Abilities::WATERABSORB;
        side.get_active().hp = 50;
        side.get_active().maxhp = 464;
        side.get_active().status = PokemonStatus::FREEZE;
        opp.get_active().types = (PokemonType::WATER, PokemonType::TYPELESS);
        opp.get_active().special_attack = 399;

        assert_eq!(evaluate_sole_immunity_bonus(&side, &opp, 15.0), 15.0);

        // Drops to 0 when Water threat is passive or Mold Breaker.
        opp.get_active().special_attack = 120;
        opp.get_active().attack = 150;
        assert_eq!(evaluate_sole_immunity_bonus(&side, &opp, 15.0), 0.0);

        opp.get_active().special_attack = 399;
        opp.get_active().ability = Abilities::MOLDBREAKER;
        assert_eq!(evaluate_sole_immunity_bonus(&side, &opp, 15.0), 0.0);

        // Drops to 0 when Water threat faints or Water Absorb mon faints.
        opp.get_active().ability = Abilities::NONE;
        opp.get_active().hp = 0;
        assert_eq!(evaluate_sole_immunity_bonus(&side, &opp, 15.0), 0.0);

        opp.get_active().hp = 300;
        side.get_active().hp = 0;
        assert_eq!(evaluate_sole_immunity_bonus(&side, &opp, 15.0), 0.0);
    }

    #[test]
    fn tera_alive_scale_adjusts_early_vs_endgame_penalty() {
        assert_eq!(scale_tera_penalty_by_alive(-30.0, 6, 6, 0.0), -30.0);
        assert_eq!(scale_tera_penalty_by_alive(-30.0, 1, 1, 0.0), -30.0);

        assert!((scale_tera_penalty_by_alive(-30.0, 6, 6, 0.6) - -48.0).abs() < 1e-4);
        assert!((scale_tera_penalty_by_alive(-30.0, 5, 5, 0.6) - -40.8).abs() < 1e-4);
        assert!((scale_tera_penalty_by_alive(-30.0, 4, 3, 0.6) - -30.0).abs() < 1e-4);
        assert!((scale_tera_penalty_by_alive(-30.0, 1, 1, 0.6) - -12.0).abs() < 1e-4);

        assert_eq!(scale_tera_penalty_by_alive(-120.0, 6, 6, 0.6), -150.0);
    }

    #[test]
    fn paralyze_recovery_surcharge_targets_recovery_pivots_only() {
        let mut p = Pokemon::default();
        p.speed = 216;
        p.status = PokemonStatus::PARALYZE;

        let base = evaluate_paralyzed_with_surcharge(&p, 0.5, 0.0);
        // Without a recovery move, surcharge has no effect.
        assert_eq!(evaluate_paralyzed_with_surcharge(&p, 0.5, -15.0), base);

        // With an active recovery move (PP > 0), surcharge applies.
        p.moves.m0.id = Choices::RECOVER;
        p.moves.m0.pp = 8;
        assert_eq!(evaluate_paralyzed_with_surcharge(&p, 0.5, 0.0), base);
        assert!((evaluate_paralyzed_with_surcharge(&p, 0.5, -15.0) - (base - 15.0)).abs() < 1e-4);

        // With 0 PP left on recovery, surcharge does not apply.
        p.moves.m0.pp = 0;
        assert_eq!(evaluate_paralyzed_with_surcharge(&p, 0.5, -15.0), base);
    }
}
