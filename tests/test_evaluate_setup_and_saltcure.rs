#![cfg(not(any(feature = "gen1", feature = "gen2", feature = "gen3")))]

use poke_engine::choices::Choices;
use poke_engine::engine::abilities::Abilities;
use poke_engine::engine::evaluate::evaluate;
use poke_engine::engine::items::Items;
use poke_engine::engine::state::PokemonVolatileStatus;
use poke_engine::pokemon::PokemonName;
use poke_engine::state::{PokemonMoveIndex, PokemonStatus, PokemonType, State};

fn make_neutral_state() -> State {
    let mut state = State::default();
    for side in [&mut state.side_one, &mut state.side_two] {
        let p = side.get_active();
        p.id = PokemonName::GARGANACL;
        p.level = 100;
        p.types = (PokemonType::ROCK, PokemonType::TYPELESS);
        p.base_types = p.types;
        p.hp = 400;
        p.maxhp = 400;
        p.attack = 236;
        p.defense = 297;
        p.special_attack = 113;
        p.special_defense = 306;
        p.speed = 106;
        p.item = Items::LEFTOVERS;
        p.ability = Abilities::PURIFYINGSALT;
    }
    state
}

fn swap_sides(state: &State) -> State {
    let mut swapped = state.clone();
    std::mem::swap(&mut swapped.side_one, &mut swapped.side_two);
    swapped
}

fn make_ndw_vs_garganacl_state() -> State {
    let mut state = make_neutral_state();

    // Side one: Garganacl (100% HP, Salt Cure + Recover)
    let garg = state.side_one.get_active();
    garg.id = PokemonName::GARGANACL;
    garg.types = (PokemonType::ROCK, PokemonType::TYPELESS);
    garg.base_types = garg.types;
    garg.hp = 404;
    garg.maxhp = 404;
    garg.replace_move(PokemonMoveIndex::M0, Choices::SALTCURE);
    garg.replace_move(PokemonMoveIndex::M1, Choices::RECOVER);
    garg.replace_move(PokemonMoveIndex::M2, Choices::PROTECT);
    garg.replace_move(PokemonMoveIndex::M3, Choices::EARTHQUAKE);

    // Side two: Necrozma-Dawn-Wings (Calm Mind + Iron Defense + Moonlight + Photon Geyser)
    let ndw = state.side_two.get_active();
    ndw.id = PokemonName::NECROZMADAWNWINGS;
    ndw.types = (PokemonType::PSYCHIC, PokemonType::GHOST);
    ndw.base_types = ndw.types;
    ndw.hp = 398;
    ndw.maxhp = 398;
    ndw.attack = 235;
    ndw.defense = 254;
    ndw.special_attack = 350;
    ndw.special_defense = 291;
    ndw.speed = 190;
    ndw.ability = Abilities::PRISMARMOR;
    ndw.item = Items::HEAVYDUTYBOOTS;
    ndw.replace_move(PokemonMoveIndex::M0, Choices::CALMMIND);
    ndw.replace_move(PokemonMoveIndex::M1, Choices::IRONDEFENSE);
    ndw.replace_move(PokemonMoveIndex::M2, Choices::MOONLIGHT);
    ndw.replace_move(PokemonMoveIndex::M3, Choices::PHOTONGEYSER);

    state
}

#[test]
fn test_defensive_boost_weights_and_high_stage_marginal_value() {
    let base = make_neutral_state();
    let base_eval = evaluate(&base);
    assert_eq!(base_eval, 0.0);

    // +1 Def and +1 SpD should carry meaningful weight (>= 20.0, up from 15.0)
    let mut s_def1 = base.clone();
    s_def1.side_one.defense_boost = 1;
    let def1_delta = evaluate(&s_def1) - base_eval;
    assert!(
        def1_delta >= 20.0,
        "Expected +1 Def >= 20.0, got {}",
        def1_delta
    );

    let mut s_spd1 = base.clone();
    s_spd1.side_one.special_defense_boost = 1;
    let spd1_delta = evaluate(&s_spd1) - base_eval;
    assert_eq!(def1_delta, spd1_delta);

    // High-stage marginal gains (+2 -> +4 and +4 -> +6) must not flatten to near-zero
    let mut s_def2 = base.clone();
    s_def2.side_one.defense_boost = 2;
    let mut s_def4 = base.clone();
    s_def4.side_one.defense_boost = 4;
    let mut s_def6 = base.clone();
    s_def6.side_one.defense_boost = 6;

    let def_2_to_4 = evaluate(&s_def4) - evaluate(&s_def2);
    let def_4_to_6 = evaluate(&s_def6) - evaluate(&s_def4);
    assert!(
        def_2_to_4 >= 30.0,
        "Expected +2 -> +4 Def >= 30.0, got {}",
        def_2_to_4
    );
    assert!(
        def_4_to_6 >= 20.0,
        "Expected +4 -> +6 Def >= 20.0 (was 4.5), got {}",
        def_4_to_6
    );

    // Same check for offensive high-stage scaling (+4 -> +6 SpA)
    let mut s_spa4 = base.clone();
    s_spa4.side_one.special_attack_boost = 4;
    let mut s_spa6 = base.clone();
    s_spa6.side_one.special_attack_boost = 6;
    let spa_4_to_6 = evaluate(&s_spa6) - evaluate(&s_spa4);
    assert!(
        spa_4_to_6 >= 30.0,
        "Expected +4 -> +6 SpA >= 30.0 (was 9.0), got {}",
        spa_4_to_6
    );

    // Strictly monotonic across -6..=6 for every boostable stat
    for stat_idx in 0..5 {
        let mut prev = f32::NEG_INFINITY;
        for stage in -6..=6 {
            let mut st = base.clone();
            match stat_idx {
                0 => st.side_one.attack_boost = stage,
                1 => st.side_one.defense_boost = stage,
                2 => st.side_one.special_attack_boost = stage,
                3 => st.side_one.special_defense_boost = stage,
                4 => st.side_one.speed_boost = stage,
                _ => unreachable!(),
            }
            let val = evaluate(&st);
            assert!(
                val > prev,
                "Stat {} not strictly monotonic at stage {}: {} <= {}",
                stat_idx,
                stage,
                val,
                prev
            );
            prev = val;
        }
    }
}

#[test]
fn test_ndw_calm_mind_iron_defense_moonlight_outweighs_salt_cure_chip() {
    let mut base = make_ndw_vs_garganacl_state();
    // NDW is already Salt-Cured
    base.side_two
        .volatile_statuses
        .insert(PokemonVolatileStatus::SALTCURE);

    // Unboosted NDW vs +1/+1 CM vs +4/+4/+4 vs +4/+4/+6
    let eval_0 = evaluate(&base);

    let mut s_cm1 = base.clone();
    s_cm1.side_two.special_attack_boost = 1;
    s_cm1.side_two.special_defense_boost = 1;
    let cm1_cost = eval_0 - evaluate(&s_cm1);
    // In this 1v1 fixture vs pure-physical Garganacl (0 special attackers remaining),
    // +1 SpD is discounted to 0.25x while +1 SpA & synergies keep CM threatening (+4/+4/+6 >= 350).
    assert!(
        cm1_cost >= 35.0,
        "Expected +1/+1 CM NDW threat >= 35.0, got {}",
        cm1_cost
    );

    let mut s_444 = base.clone();
    s_444.side_two.special_attack_boost = 4;
    s_444.side_two.special_defense_boost = 4;
    s_444.side_two.defense_boost = 4;

    let mut s_446 = s_444.clone();
    s_446.side_two.defense_boost = 6;

    let ndw_446_threat = eval_0 - evaluate(&s_446);
    assert!(
        ndw_446_threat >= 350.0,
        "Expected +4/+4/+6 Moonlight NDW threat >= 350.0, got {}",
        ndw_446_threat
    );

    // Simulate the live-game bug: Garganacl clicks Recover at 100% HP (no HP gained),
    // NDW clicks Iron Defense (+4 -> +6 Def) and takes 12.5% Salt Cure end-of-turn chip.
    let mut after_passive_recover_vs_id = s_446.clone();
    let salt_cure_dmg = after_passive_recover_vs_id.side_two.get_active().maxhp / 8;
    after_passive_recover_vs_id.side_two.get_active().hp -= salt_cure_dmg;

    let turn_delta_for_garg = evaluate(&after_passive_recover_vs_id) - evaluate(&s_444);
    assert!(
        turn_delta_for_garg < -15.0,
        "Letting NDW go +4 -> +6 Def for 12.5% Salt Cure chip must be clearly bad for Garganacl, got {}",
        turn_delta_for_garg
    );

    // Also simulate NDW clicking Calm Mind from +4/+4/+6 -> +5/+5/+6 while taking 12.5% Salt Cure chip
    let mut after_passive_recover_vs_cm = s_446.clone();
    after_passive_recover_vs_cm.side_two.special_attack_boost = 5;
    after_passive_recover_vs_cm.side_two.special_defense_boost = 5;
    after_passive_recover_vs_cm.side_two.get_active().hp -= salt_cure_dmg;

    let cm_turn_delta_for_garg = evaluate(&after_passive_recover_vs_cm) - evaluate(&s_446);
    assert!(
        cm_turn_delta_for_garg < -30.0,
        "Letting NDW go +4/+4/+6 -> +5/+5/+6 for 12.5% Salt Cure chip must be strongly bad for Garganacl, got {}",
        cm_turn_delta_for_garg
    );
}

#[test]
fn test_multi_stat_and_recovery_synergy() {
    let base = make_neutral_state();

    // Dual-defense synergy: +2 Def / +2 SpD > (+2 Def alone) + (+2 SpD alone)
    let mut s_def2 = base.clone();
    s_def2.side_one.defense_boost = 2;
    let mut s_spd2 = base.clone();
    s_spd2.side_one.special_defense_boost = 2;
    let mut s_both_def = base.clone();
    s_both_def.side_one.defense_boost = 2;
    s_both_def.side_one.special_defense_boost = 2;

    assert!(
        evaluate(&s_both_def) > evaluate(&s_def2) + evaluate(&s_spd2),
        "Dual-defense setup should have positive synergy: {} <= {} + {}",
        evaluate(&s_both_def),
        evaluate(&s_def2),
        evaluate(&s_spd2)
    );

    // Bulky-offense synergy: +2 SpA / +2 SpD > (+2 SpA alone) + (+2 SpD alone)
    let mut s_spa2 = base.clone();
    s_spa2.side_one.special_attack_boost = 2;
    let mut s_cm2 = base.clone();
    s_cm2.side_one.special_attack_boost = 2;
    s_cm2.side_one.special_defense_boost = 2;

    assert!(
        evaluate(&s_cm2) > evaluate(&s_spa2) + evaluate(&s_spd2),
        "Bulky-offense setup should have positive synergy: {} <= {} + {}",
        evaluate(&s_cm2),
        evaluate(&s_spa2),
        evaluate(&s_spd2)
    );

    // Recovery synergy: having Recover/Moonlight/Rest boosts defensive setup value
    let mut s_no_rec = base.clone();
    s_no_rec.side_one.defense_boost = 4;
    s_no_rec.side_one.special_defense_boost = 2;

    let mut s_with_rec = s_no_rec.clone();
    s_with_rec
        .side_one
        .get_active()
        .replace_move(PokemonMoveIndex::M0, Choices::RECOVER);
    assert!(
        evaluate(&s_with_rec) > evaluate(&s_no_rec),
        "Usable recovery move should boost stacked defensive setup eval"
    );

    // Out-of-PP loses recovery synergy AND incurs the -20.0 depleted recovery PP penalty
    let mut s_no_pp = s_with_rec.clone();
    s_no_pp.side_one.get_active().moves.m0.pp = 0;
    assert_eq!(evaluate(&s_no_pp), evaluate(&s_no_rec) - 20.0);

    let mut s_disabled = s_with_rec.clone();
    s_disabled.side_one.get_active().moves.m0.disabled = true;
    assert_eq!(evaluate(&s_disabled), evaluate(&s_no_rec));

    // Negative boosts must never trigger defensive/recovery synergy
    let mut s_neg_with_rec = base.clone();
    s_neg_with_rec
        .side_one
        .get_active()
        .replace_move(PokemonMoveIndex::M0, Choices::RECOVER);
    s_neg_with_rec.side_one.defense_boost = -2;
    s_neg_with_rec.side_one.special_defense_boost = -2;

    let mut s_neg_no_rec = base.clone();
    s_neg_no_rec.side_one.defense_boost = -2;
    s_neg_no_rec.side_one.special_defense_boost = -2;
    assert_eq!(evaluate(&s_neg_with_rec), evaluate(&s_neg_no_rec));
}

#[test]
fn test_curse_rest_dondozo_progression() {
    let mut base = make_neutral_state();
    let dozo = base.side_one.get_active();
    dozo.id = PokemonName::DONDOZO;
    dozo.types = (PokemonType::WATER, PokemonType::TYPELESS);
    dozo.base_types = dozo.types;
    dozo.ability = Abilities::UNAWARE;
    dozo.replace_move(PokemonMoveIndex::M0, Choices::CURSE);
    dozo.replace_move(PokemonMoveIndex::M1, Choices::REST);
    dozo.replace_move(PokemonMoveIndex::M2, Choices::WAVECRASH);
    dozo.replace_move(PokemonMoveIndex::M3, Choices::BODYPRESS);

    let mut prev = evaluate(&base);
    let mut scores = Vec::new();
    for curses in 1..=6 {
        let mut st = base.clone();
        st.side_one.attack_boost = curses;
        st.side_one.defense_boost = curses;
        st.side_one.speed_boost = -curses;
        let val = evaluate(&st);
        assert!(
            val > prev,
            "Curse #{} should strictly improve eval: {} <= {}",
            curses,
            val,
            prev
        );
        scores.push(val);
        prev = val;
    }

    assert!(
        scores[5] >= 180.0,
        "Expected +6/+6/-6 Curse+Rest Dondozo >= 180.0 (was 49.5), got {}",
        scores[5]
    );
}

#[test]
fn test_normal_offensive_boosts_remain_well_calibrated() {
    let base = make_neutral_state();

    // Standard +2 Atk (Swords Dance) and +1 Atk/+1 Spe (Dragon Dance) should stay at 60.0
    let mut s_sd = base.clone();
    s_sd.side_one.attack_boost = 2;
    assert_eq!(evaluate(&s_sd), 60.0);

    let mut s_dd = base.clone();
    s_dd.side_one.attack_boost = 1;
    s_dd.side_one.speed_boost = 1;
    // +1 Atk (30) + +1 Spe (30) + offense/speed sweeper synergy (18) = 78.0
    assert_eq!(evaluate(&s_dd), 78.0);

    // Intimidate (-1 Atk) and Draco Meteor (-2 SpA) remain unchanged
    let mut s_intim = base.clone();
    s_intim.side_one.attack_boost = -1;
    assert_eq!(evaluate(&s_intim), -30.0);

    let mut s_draco = base.clone();
    s_draco.side_one.special_attack_boost = -2;
    assert_eq!(evaluate(&s_draco), -60.0);
}

#[test]
fn test_salt_cure_volatile_status_scoring() {
    let base = make_neutral_state();

    // Neutral typing (Rock) gets standard Salt Cure penalty (-25.0)
    let mut s_neutral = base.clone();
    s_neutral
        .side_one
        .volatile_statuses
        .insert(PokemonVolatileStatus::SALTCURE);
    let neutral_delta = evaluate(&s_neutral) - evaluate(&base);
    assert_eq!(neutral_delta, -25.0);

    // Water typing gets heavier Salt Cure penalty (-40.0)
    let mut s_water_base = base.clone();
    s_water_base.side_one.get_active().types = (PokemonType::WATER, PokemonType::TYPELESS);
    let mut s_water_sc = s_water_base.clone();
    s_water_sc
        .side_one
        .volatile_statuses
        .insert(PokemonVolatileStatus::SALTCURE);
    let water_delta = evaluate(&s_water_sc) - evaluate(&s_water_base);
    assert_eq!(water_delta, -40.0);

    // Steel typing gets heavier Salt Cure penalty (-40.0)
    let mut s_steel_base = base.clone();
    s_steel_base.side_one.get_active().types = (PokemonType::PSYCHIC, PokemonType::STEEL);
    let mut s_steel_sc = s_steel_base.clone();
    s_steel_sc
        .side_one
        .volatile_statuses
        .insert(PokemonVolatileStatus::SALTCURE);
    let steel_delta = evaluate(&s_steel_sc) - evaluate(&s_steel_base);
    assert_eq!(steel_delta, -40.0);

    // Fainted active Pokemon should not be penalized for SALTCURE
    let mut s_fainted_base = s_water_base.clone();
    s_fainted_base.side_one.get_active().hp = 0;
    let mut s_fainted_sc = s_fainted_base.clone();
    s_fainted_sc
        .side_one
        .volatile_statuses
        .insert(PokemonVolatileStatus::SALTCURE);
    assert_eq!(evaluate(&s_fainted_sc), evaluate(&s_fainted_base));
}

#[cfg(feature = "terastallization")]
#[test]
fn test_salt_cure_respects_terastallized_type() {
    let base = make_neutral_state();

    // Water-type that Terastallized to Fairy should take neutral Salt Cure penalty (-25.0)
    let mut s_tera_out = base.clone();
    {
        let p = s_tera_out.side_one.get_active();
        p.types = (PokemonType::WATER, PokemonType::TYPELESS);
        p.tera_type = PokemonType::FAIRY;
        p.terastallized = true;
    }
    let mut s_tera_out_sc = s_tera_out.clone();
    s_tera_out_sc
        .side_one
        .volatile_statuses
        .insert(PokemonVolatileStatus::SALTCURE);
    assert_eq!(evaluate(&s_tera_out_sc) - evaluate(&s_tera_out), -25.0);

    // Rock-type that Terastallized to Water should take boosted Salt Cure penalty (-40.0)
    let mut s_tera_in = base.clone();
    {
        let p = s_tera_in.side_one.get_active();
        p.types = (PokemonType::ROCK, PokemonType::TYPELESS);
        p.tera_type = PokemonType::WATER;
        p.terastallized = true;
    }
    let mut s_tera_in_sc = s_tera_in.clone();
    s_tera_in_sc
        .side_one
        .volatile_statuses
        .insert(PokemonVolatileStatus::SALTCURE);
    assert_eq!(evaluate(&s_tera_in_sc) - evaluate(&s_tera_in), -40.0);
}

#[test]
fn test_evaluate_antisymmetry_on_side_swap() {
    // Rich asymmetric scenario 1: Stacked NDW vs Salt-Cured Water Garganacl
    let mut s1 = make_ndw_vs_garganacl_state();
    s1.side_one.get_active().types = (PokemonType::WATER, PokemonType::TYPELESS);
    s1.side_one.get_active().hp = 310;
    s1.side_one
        .volatile_statuses
        .insert(PokemonVolatileStatus::SALTCURE);
    s1.side_one
        .volatile_statuses
        .insert(PokemonVolatileStatus::LEECHSEED);
    s1.side_two.special_attack_boost = 4;
    s1.side_two.special_defense_boost = 4;
    s1.side_two.defense_boost = 6;
    s1.side_two
        .volatile_statuses
        .insert(PokemonVolatileStatus::SALTCURE);
    s1.side_two
        .volatile_statuses
        .insert(PokemonVolatileStatus::SUBSTITUTE);
    s1.side_one.side_conditions.stealth_rock = 1;
    s1.side_two.side_conditions.reflect = 3;

    let e1 = evaluate(&s1);
    let e1_swapped = evaluate(&swap_sides(&s1));
    assert_ne!(e1, 0.0);
    assert_eq!(
        e1, -e1_swapped,
        "Expected exact antisymmetry: {} vs -({})",
        e1, e1_swapped
    );

    // Rich asymmetric scenario 2: Curse + Rest Dondozo vs Burned/Confused opponent
    let mut s2 = make_neutral_state();
    {
        let p1 = s2.side_one.get_active();
        p1.types = (PokemonType::WATER, PokemonType::TYPELESS);
        p1.hp = 250;
        p1.replace_move(PokemonMoveIndex::M0, Choices::CURSE);
        p1.replace_move(PokemonMoveIndex::M1, Choices::REST);
    }
    s2.side_one.attack_boost = 4;
    s2.side_one.defense_boost = 4;
    s2.side_one.speed_boost = -4;
    s2.side_one
        .volatile_statuses
        .insert(PokemonVolatileStatus::SALTCURE);

    {
        let p2 = s2.side_two.get_active();
        p2.types = (PokemonType::STEEL, PokemonType::FAIRY);
        p2.status = PokemonStatus::BURN;
        p2.terastallized = true;
        p2.tera_type = PokemonType::GHOST;
    }
    s2.side_two.attack_boost = -2;
    s2.side_two.special_attack_boost = 3;
    s2.side_two
        .volatile_statuses
        .insert(PokemonVolatileStatus::CONFUSION);
    s2.side_two
        .volatile_statuses
        .insert(PokemonVolatileStatus::SALTCURE);

    let e2 = evaluate(&s2);
    let e2_swapped = evaluate(&swap_sides(&s2));
    assert_ne!(e2, 0.0);
    assert_eq!(
        e2, -e2_swapped,
        "Expected exact antisymmetry: {} vs -({})",
        e2, e2_swapped
    );
}

#[test]
fn test_recovery_pp_scarcity_below_threshold() {
    // Base mon with no recovery move is completely unaffected
    let no_rec = make_neutral_state();
    let base_no_rec = evaluate(&no_rec);
    assert_eq!(base_no_rec, 0.0);

    // Base mon with Recover at full 8 PP
    let make_recover_state = |pp: i8, disabled: bool| {
        let mut s = make_neutral_state();
        let p1 = s.side_one.get_active();
        p1.replace_move(PokemonMoveIndex::M0, Choices::RECOVER);
        p1.moves[&PokemonMoveIndex::M0].pp = pp;
        p1.moves[&PokemonMoveIndex::M0].disabled = disabled;
        s
    };

    let base_8 = evaluate(&make_recover_state(8, false));
    assert_eq!(base_8, base_no_rec);
    assert_eq!(evaluate(&make_recover_state(5, false)), base_8);

    // Exact linear scarcity step-down of -4.0 per missing PP below 5
    for (pp, expected_delta) in [(4, -4.0), (3, -8.0), (2, -12.0), (1, -16.0), (0, -20.0)] {
        let delta = evaluate(&make_recover_state(pp, false)) - base_8;
        assert_eq!(
            delta, expected_delta,
            "Expected delta {} at pp={}, got {}",
            expected_delta, pp, delta
        );
    }

    // Disabled recovery move still reflects real PP (temporary Encore/Disable != drained PP)
    assert_eq!(evaluate(&make_recover_state(6, true)), base_8);
    assert_eq!(evaluate(&make_recover_state(2, true)) - base_8, -12.0);

    // Multiple recovery moves use the highest PP (no double penalty)
    let mut s_two_rec = make_recover_state(1, false);
    {
        let p1 = s_two_rec.side_one.get_active();
        p1.replace_move(PokemonMoveIndex::M1, Choices::WISH);
        p1.moves[&PokemonMoveIndex::M1].pp = 4;
    }
    assert_eq!(evaluate(&s_two_rec) - base_8, -4.0);

    // Antisymmetry with scarce PP
    let s_low = make_recover_state(1, false);
    assert_eq!(evaluate(&s_low), -evaluate(&swap_sides(&s_low)));
}

#[test]
fn test_offense_speed_synergy_and_unaware_bypass_setup_alarm() {
    let mut base = make_neutral_state();
    // +2/+2 Dragon Dance = 2.0*30 + 2.0*30 + 2*18 = 156.0 (> 1 full mon at 130.0)
    let mut s_dd2 = base.clone();
    s_dd2.side_one.attack_boost = 2;
    s_dd2.side_one.speed_boost = 2;
    assert_eq!(evaluate(&s_dd2), 156.0);

    // Teravolt Kyurem-B vs living Unaware opponent adds +12.0 per offense stage (+24.0 at +2)
    base.side_two.get_active().ability = Abilities::UNAWARE;
    let mut s_kb = base.clone();
    s_kb.side_one.get_active().ability = Abilities::TERAVOLT;
    s_kb.side_one.attack_boost = 2;
    s_kb.side_one.speed_boost = 2;
    assert_eq!(evaluate(&s_kb), 180.0);

    // Exact side-swap antisymmetry
    assert_eq!(evaluate(&s_kb), -evaluate(&swap_sides(&s_kb)));

    // Alarm disappears once opponent Unaware mon has fainted
    let mut s_kb_no_unaware = s_kb.clone();
    s_kb_no_unaware.side_two.get_active().hp = 0;
    let no_unaware_base = {
        let mut b = base.clone();
        b.side_two.get_active().hp = 0;
        b
    };
    assert_eq!(evaluate(&s_kb_no_unaware) - evaluate(&no_unaware_base), 156.0);

    // Signature Unaware-bypass move (Sunsteel Strike) also triggers the alarm while usable
    let mut s_ndm = base.clone();
    s_ndm
        .side_one
        .get_active()
        .replace_move(PokemonMoveIndex::M0, Choices::SUNSTEELSTRIKE);
    s_ndm.side_one.attack_boost = 2;
    s_ndm.side_one.speed_boost = 2;
    assert_eq!(evaluate(&s_ndm), 180.0);
    s_ndm.side_one.get_active().moves.m0.pp = 0;
    let ndm_no_pp_vs_unaware = evaluate(&s_ndm);
    assert!(
        ndm_no_pp_vs_unaware < 156.0,
        "Expected depleted Sunsteel Strike vs active Unaware to be discounted below 156.0, got {}",
        ndm_no_pp_vs_unaware
    );
    s_ndm.side_two.get_active().ability = Abilities::NONE;
    assert_eq!(evaluate(&s_ndm), 156.0);
}

#[test]
fn test_loaded_dice_two_to_five_hits_uses_4_5_expected_damage() {
    use poke_engine::engine::generate_instructions::generate_instructions_from_move_pair;
    use poke_engine::engine::state::MoveChoice;
    use poke_engine::instruction::Instruction;
    use poke_engine::state::SideReference;

    let run_icicle_spear = |item: Items, ability: Abilities| -> i16 {
        let mut st = State::default();
        let p1 = st.side_one.get_active();
        p1.level = 100;
        p1.types = (PokemonType::ICE, PokemonType::TYPELESS);
        p1.attack = 300;
        p1.item = item;
        p1.ability = ability;
        p1.replace_move(PokemonMoveIndex::M0, Choices::ICICLESPEAR);

        let p2 = st.side_two.get_active();
        p2.level = 100;
        p2.types = (PokemonType::NORMAL, PokemonType::TYPELESS);
        p2.hp = 1000;
        p2.maxhp = 1000;
        p2.defense = 250;
        p2.ability = Abilities::NONE;
        p2.replace_move(PokemonMoveIndex::M0, Choices::SPLASH);

        let ins = generate_instructions_from_move_pair(
            &mut st,
            &MoveChoice::Move(PokemonMoveIndex::M0),
            &MoveChoice::Move(PokemonMoveIndex::M0),
            false,
        );
        ins[0]
            .instruction_list
            .iter()
            .filter_map(|i| match i {
                Instruction::Damage(d) if d.side_ref == SideReference::SideTwo => {
                    Some(d.damage_amount)
                }
                _ => None,
            })
            .sum()
    };

    let dmg_none = run_icicle_spear(Items::NONE, Abilities::NONE) as f32;
    let dmg_dice = run_icicle_spear(Items::LOADEDDICE, Abilities::NONE) as f32;
    let dmg_skill_link = run_icicle_spear(Items::NONE, Abilities::SKILLLINK) as f32;

    // Loaded Dice (4.5 expected hits) sits cleanly between 3 hits (none) and 5 hits (Skill Link)
    assert!(
        dmg_dice > dmg_none * 1.4 && dmg_dice < dmg_skill_link,
        "Expected Loaded Dice dmg ({}) to reflect ~4.5 hits between {} (3) and {} (5)",
        dmg_dice,
        dmg_none,
        dmg_skill_link
    );
    let ratio_vs_none = dmg_dice / dmg_none;
    assert!(
        (ratio_vs_none - 1.5).abs() < 0.08,
        "Expected Loaded Dice / None ratio ~1.5 (4.5/3), got {:.3}",
        ratio_vs_none
    );
}

#[test]
#[cfg(any(feature = "gen9", feature = "champions"))]
fn test_population_bomb_widelens_hits_ten_times() {
    use poke_engine::choices::Choices;
    use poke_engine::engine::generate_instructions::generate_instructions_from_move_pair;
    use poke_engine::engine::items::Items;
    use poke_engine::engine::state::MoveChoice;
    use poke_engine::instruction::Instruction;
    use poke_engine::state::{PokemonMoveIndex, SideReference};

    let mut state = State::default();
    let p1 = state.side_one.get_active();
    p1.item = Items::WIDELENS;
    p1.replace_move(PokemonMoveIndex::M0, Choices::POPULATIONBOMB);

    let p2 = state.side_two.get_active();
    p2.maxhp = 500;
    p2.hp = 500;
    p2.replace_move(PokemonMoveIndex::M0, Choices::SPLASH);

    let ins = generate_instructions_from_move_pair(
        &mut state,
        &MoveChoice::Move(PokemonMoveIndex::M0),
        &MoveChoice::Move(PokemonMoveIndex::M0),
        false,
    );
    let max_hit_count = ins
        .iter()
        .map(|si| {
            si.instruction_list
                .iter()
                .filter(|i| {
                    matches!(
                        i,
                        Instruction::Damage(d) if d.side_ref == SideReference::SideTwo
                    )
                })
                .count()
        })
        .max()
        .unwrap_or(0);
    assert_eq!(max_hit_count, 10);
}
