#![cfg(not(any(feature = "gen1", feature = "gen2", feature = "gen3")))]

use poke_engine::choices::{Choices, MOVES};
use poke_engine::engine::abilities::Abilities;
use poke_engine::engine::generate_instructions::{
    calculate_both_damage_rolls, generate_instructions_from_move_pair,
};
use poke_engine::engine::items::Items;
use poke_engine::engine::state::{MoveChoice, PokemonVolatileStatus};
use poke_engine::state::{
    PokemonMoveIndex, PokemonSideCondition, PokemonStatus, PokemonType, State,
};

fn make_neutral_state() -> State {
    let mut state = State::default();
    let p1 = state.side_one.get_active();
    p1.types = (PokemonType::TYPELESS, PokemonType::TYPELESS);
    p1.hp = 400;
    p1.maxhp = 400;
    p1.attack = 200;
    p1.defense = 200;
    p1.special_attack = 200;
    p1.special_defense = 200;
    p1.speed = 200;

    let p2 = state.side_two.get_active();
    p2.types = (PokemonType::TYPELESS, PokemonType::TYPELESS);
    p2.hp = 400;
    p2.maxhp = 400;
    p2.attack = 200;
    p2.defense = 200;
    p2.special_attack = 200;
    p2.special_defense = 200;
    p2.speed = 100;
    state
}

fn s1_max_damage(state: &State, move_id: Choices) -> i16 {
    let s1_choice = MOVES.get(&move_id).unwrap().clone();
    let s2_choice = MOVES.get(&Choices::SPLASH).unwrap().clone();
    let (s1_rolls, _) = calculate_both_damage_rolls(state, s1_choice, s2_choice, true);
    s1_rolls.expect("expected damaging roll")[0]
}

fn run_turn_move(state: &mut State, s1_move: Choices, s2_move: Choices) -> Vec<State> {
    state
        .side_one
        .get_active()
        .replace_move(PokemonMoveIndex::M0, s1_move);
    state
        .side_two
        .get_active()
        .replace_move(PokemonMoveIndex::M0, s2_move);
    let ins_list = generate_instructions_from_move_pair(
        state,
        &MoveChoice::Move(PokemonMoveIndex::M0),
        &MoveChoice::Move(PokemonMoveIndex::M0),
        false,
    );
    ins_list
        .iter()
        .map(|si| {
            let mut next = state.clone();
            next.apply_instructions(&si.instruction_list);
            next
        })
        .collect()
}

// ---------------------------------------------------------------------------
// 1. Unaware vs Mold Breaker / Teravolt / Turboblaze / Photon Geyser /
//    Sunsteel Strike / Moongeist Beam
// ---------------------------------------------------------------------------

#[test]
fn test_physical_ability_ignorers_ignore_defender_unaware_boosts() {
    let cases = [
        (Abilities::MOLDBREAKER, Choices::EARTHQUAKE, false),
        (Abilities::TERAVOLT, Choices::FUSIONBOLT, false),
        (Abilities::TURBOBLAZE, Choices::EARTHQUAKE, false),
        (Abilities::NONE, Choices::SUNSTEELSTRIKE, false),
        (Abilities::NONE, Choices::PHOTONGEYSER, true), // physical Photon Geyser (Atk > SpA)
    ];

    for (atk_ability, move_id, physical_photon) in cases {
        for (atk_boost, def_boost) in [(2, 2), (2, 0), (-2, 0)] {
            let mut vs_unaware = make_neutral_state();
            if physical_photon {
                vs_unaware.side_one.get_active().attack = 250;
                vs_unaware.side_one.get_active().special_attack = 150;
            }
            vs_unaware.side_one.get_active().ability = atk_ability;
            vs_unaware.side_one.attack_boost = atk_boost;
            vs_unaware.side_two.get_active().ability = Abilities::UNAWARE;
            vs_unaware.side_two.defense_boost = def_boost;

            let mut vs_none = vs_unaware.clone();
            vs_none.side_two.get_active().ability = Abilities::NONE;

            let dmg_unaware = s1_max_damage(&vs_unaware, move_id);
            let dmg_none = s1_max_damage(&vs_none, move_id);
            assert_eq!(
                dmg_none, dmg_unaware,
                "Physical {:?} ({:?}) at atk={} def={} should ignore Unaware",
                move_id, atk_ability, atk_boost, def_boost
            );

            // Also verify vs_unaware differs from a non-ignoring baseline at def_boost == 0
            if def_boost == 0 {
                let mut baseline = vs_unaware.clone();
                baseline.side_one.get_active().ability = Abilities::NONE;
                let baseline_move = Choices::EARTHQUAKE;
                let mut baseline_unboosted = baseline.clone();
                baseline_unboosted.side_one.attack_boost = 0;
                assert_eq!(
                    s1_max_damage(&baseline, baseline_move),
                    s1_max_damage(&baseline_unboosted, baseline_move),
                    "Sanity check: normal attacker should have atk_boost ignored by Unaware"
                );

                let mut unboosted_ignorer = vs_unaware.clone();
                unboosted_ignorer.side_one.attack_boost = 0;
                let dmg_unboosted = s1_max_damage(&unboosted_ignorer, move_id);
                if atk_boost > 0 {
                    assert!(
                        dmg_unaware > dmg_unboosted,
                        "{:?} ({:?}) +2 Atk should deal MORE than 0 Atk vs Unaware",
                        move_id,
                        atk_ability
                    );
                } else {
                    assert!(
                        dmg_unaware < dmg_unboosted,
                        "{:?} ({:?}) -2 Atk should deal LESS than 0 Atk vs Unaware",
                        move_id,
                        atk_ability
                    );
                }
            }
        }
    }
}

#[test]
fn test_special_ability_ignorers_ignore_defender_unaware_boosts() {
    let cases = [
        (Abilities::MOLDBREAKER, Choices::SHADOWBALL, false),
        (Abilities::TERAVOLT, Choices::SHADOWBALL, false),
        (Abilities::TURBOBLAZE, Choices::BLUEFLARE, false),
        (Abilities::NONE, Choices::MOONGEISTBEAM, false),
        (Abilities::NONE, Choices::PHOTONGEYSER, true), // special Photon Geyser (SpA >= Atk)
    ];

    for (atk_ability, move_id, special_photon) in cases {
        for (spa_boost, spd_boost) in [(2, 2), (2, 0), (-2, 0)] {
            let mut vs_unaware = make_neutral_state();
            if special_photon {
                vs_unaware.side_one.get_active().attack = 150;
                vs_unaware.side_one.get_active().special_attack = 250;
            }
            vs_unaware.side_one.get_active().ability = atk_ability;
            vs_unaware.side_one.special_attack_boost = spa_boost;
            vs_unaware.side_two.get_active().ability = Abilities::UNAWARE;
            vs_unaware.side_two.special_defense_boost = spd_boost;

            let mut vs_none = vs_unaware.clone();
            vs_none.side_two.get_active().ability = Abilities::NONE;

            let dmg_unaware = s1_max_damage(&vs_unaware, move_id);
            let dmg_none = s1_max_damage(&vs_none, move_id);
            assert_eq!(
                dmg_none, dmg_unaware,
                "Special {:?} ({:?}) at spa={} spd={} should ignore Unaware",
                move_id, atk_ability, spa_boost, spd_boost
            );

            if spd_boost == 0 {
                let mut unboosted_ignorer = vs_unaware.clone();
                unboosted_ignorer.side_one.special_attack_boost = 0;
                let dmg_unboosted = s1_max_damage(&unboosted_ignorer, move_id);
                if spa_boost > 0 {
                    assert!(
                        dmg_unaware > dmg_unboosted,
                        "{:?} ({:?}) +2 SpA should deal MORE than 0 SpA vs Unaware",
                        move_id,
                        atk_ability
                    );
                } else {
                    assert!(
                        dmg_unaware < dmg_unboosted,
                        "{:?} ({:?}) -2 SpA should deal LESS than 0 SpA vs Unaware",
                        move_id,
                        atk_ability
                    );
                }
            }
        }
    }
}

#[test]
fn test_unaware_directionality_defender_moldbreaker_teravolt_turboblaze_cannot_ignore_attackers_unaware(
) {
    for def_ability in [
        Abilities::MOLDBREAKER,
        Abilities::TERAVOLT,
        Abilities::TURBOBLAZE,
    ] {
        // Physical
        let mut state_phys = make_neutral_state();
        state_phys.side_one.get_active().ability = Abilities::UNAWARE;
        state_phys.side_two.get_active().ability = def_ability;
        state_phys.side_two.defense_boost = 2;

        let mut unboosted_phys = state_phys.clone();
        unboosted_phys.side_two.defense_boost = 0;
        assert_eq!(
            s1_max_damage(&unboosted_phys, Choices::EARTHQUAKE),
            s1_max_damage(&state_phys, Choices::EARTHQUAKE),
            "Defender {:?} must NOT ignore attacker's Unaware (+2 Def)",
            def_ability
        );

        // Special
        let mut state_spec = make_neutral_state();
        state_spec.side_one.get_active().ability = Abilities::UNAWARE;
        state_spec.side_two.get_active().ability = def_ability;
        state_spec.side_two.special_defense_boost = 2;

        let mut unboosted_spec = state_spec.clone();
        unboosted_spec.side_two.special_defense_boost = 0;
        assert_eq!(
            s1_max_damage(&unboosted_spec, Choices::SHADOWBALL),
            s1_max_damage(&state_spec, Choices::SHADOWBALL),
            "Defender {:?} must NOT ignore attacker's Unaware (+2 SpD)",
            def_ability
        );
    }
}

// ---------------------------------------------------------------------------
// 2. Ignorable defensive abilities: Multiscale, Levitate, Purifying Salt,
//    Water Absorb, Thick Fat, Filter, Solid Rock, Fur Coat, Ice Scales
// ---------------------------------------------------------------------------

#[test]
fn test_ignorable_defensive_abilities_matrix() {
    // Multiscale (full HP)
    for (atk_ability, move_id) in [
        (Abilities::MOLDBREAKER, Choices::EARTHQUAKE),
        (Abilities::TERAVOLT, Choices::FUSIONBOLT),
        (Abilities::TURBOBLAZE, Choices::BLUEFLARE),
        (Abilities::NONE, Choices::SUNSTEELSTRIKE),
        (Abilities::NONE, Choices::MOONGEISTBEAM),
        (Abilities::NONE, Choices::PHOTONGEYSER),
    ] {
        let mut s = make_neutral_state();
        s.side_one.get_active().ability = atk_ability;
        s.side_two.get_active().ability = Abilities::MULTISCALE;
        let mut s_none = s.clone();
        s_none.side_two.get_active().ability = Abilities::NONE;
        assert_eq!(
            s1_max_damage(&s_none, move_id),
            s1_max_damage(&s, move_id),
            "Multiscale must be ignored by {:?} / {:?}",
            atk_ability,
            move_id
        );
    }

    // Levitate (Ground)
    for atk_ability in [
        Abilities::MOLDBREAKER,
        Abilities::TERAVOLT,
        Abilities::TURBOBLAZE,
    ] {
        let mut s = make_neutral_state();
        s.side_one.get_active().ability = atk_ability;
        s.side_two.get_active().ability = Abilities::LEVITATE;
        let mut s_none = s.clone();
        s_none.side_two.get_active().ability = Abilities::NONE;
        assert_eq!(
            s1_max_damage(&s_none, Choices::EARTHQUAKE),
            s1_max_damage(&s, Choices::EARTHQUAKE),
            "Levitate must be ignored by {:?}",
            atk_ability
        );
    }

    // Purifying Salt (Ghost damage)
    for (atk_ability, move_id) in [
        (Abilities::MOLDBREAKER, Choices::SHADOWBALL),
        (Abilities::TERAVOLT, Choices::SHADOWBALL),
        (Abilities::TURBOBLAZE, Choices::SHADOWBALL),
        (Abilities::NONE, Choices::MOONGEISTBEAM),
    ] {
        let mut s = make_neutral_state();
        s.side_one.get_active().ability = atk_ability;
        s.side_two.get_active().ability = Abilities::PURIFYINGSALT;
        let mut s_none = s.clone();
        s_none.side_two.get_active().ability = Abilities::NONE;
        assert_eq!(
            s1_max_damage(&s_none, move_id),
            s1_max_damage(&s, move_id),
            "Purifying Salt (Ghost damage) must be ignored by {:?} / {:?}",
            atk_ability,
            move_id
        );
    }

    // Water Absorb (Water)
    for atk_ability in [
        Abilities::MOLDBREAKER,
        Abilities::TERAVOLT,
        Abilities::TURBOBLAZE,
    ] {
        let mut s = make_neutral_state();
        s.side_one.get_active().ability = atk_ability;
        s.side_two.get_active().ability = Abilities::WATERABSORB;
        let mut s_none = s.clone();
        s_none.side_two.get_active().ability = Abilities::NONE;
        assert_eq!(
            s1_max_damage(&s_none, Choices::SURF),
            s1_max_damage(&s, Choices::SURF),
            "Water Absorb must be ignored by {:?}",
            atk_ability
        );
    }

    // Thick Fat (Fire/Ice)
    for (atk_ability, move_id) in [
        (Abilities::MOLDBREAKER, Choices::FLAMETHROWER),
        (Abilities::TERAVOLT, Choices::ICEBEAM),
        (Abilities::TURBOBLAZE, Choices::BLUEFLARE),
    ] {
        let mut s = make_neutral_state();
        s.side_one.get_active().ability = atk_ability;
        s.side_two.get_active().ability = Abilities::THICKFAT;
        let mut s_none = s.clone();
        s_none.side_two.get_active().ability = Abilities::NONE;
        assert_eq!(
            s1_max_damage(&s_none, move_id),
            s1_max_damage(&s, move_id),
            "Thick Fat must be ignored by {:?} / {:?}",
            atk_ability,
            move_id
        );
    }

    // Filter & Solid Rock (super-effective)
    for def_ability in [Abilities::FILTER, Abilities::SOLIDROCK] {
        for (atk_ability, move_id, def_type) in [
            (Abilities::MOLDBREAKER, Choices::EARTHQUAKE, PokemonType::ROCK),
            (Abilities::TERAVOLT, Choices::FUSIONBOLT, PokemonType::WATER),
            (Abilities::TURBOBLAZE, Choices::BLUEFLARE, PokemonType::STEEL),
            (Abilities::NONE, Choices::SUNSTEELSTRIKE, PokemonType::ROCK),
            (Abilities::NONE, Choices::MOONGEISTBEAM, PokemonType::PSYCHIC),
            (Abilities::NONE, Choices::PHOTONGEYSER, PokemonType::FIGHTING),
        ] {
            let mut s = make_neutral_state();
            s.side_one.get_active().ability = atk_ability;
            s.side_two.get_active().types = (def_type, PokemonType::TYPELESS);
            s.side_two.get_active().ability = def_ability;
            let mut s_none = s.clone();
            s_none.side_two.get_active().ability = Abilities::NONE;
            assert_eq!(
                s1_max_damage(&s_none, move_id),
                s1_max_damage(&s, move_id),
                "{:?} must be ignored by {:?} / {:?}",
                def_ability,
                atk_ability,
                move_id
            );
        }
    }

    // Fur Coat & Ice Scales
    for (atk_ability, move_id, def_ability, phys_photon) in [
        (Abilities::MOLDBREAKER, Choices::EARTHQUAKE, Abilities::FURCOAT, false),
        (Abilities::TERAVOLT, Choices::FUSIONBOLT, Abilities::FURCOAT, false),
        (Abilities::NONE, Choices::SUNSTEELSTRIKE, Abilities::FURCOAT, false),
        (Abilities::NONE, Choices::PHOTONGEYSER, Abilities::FURCOAT, true),
        (Abilities::TURBOBLAZE, Choices::BLUEFLARE, Abilities::ICESCALES, false),
        (Abilities::NONE, Choices::MOONGEISTBEAM, Abilities::ICESCALES, false),
        (Abilities::NONE, Choices::PHOTONGEYSER, Abilities::ICESCALES, false),
    ] {
        let mut s = make_neutral_state();
        if phys_photon {
            s.side_one.get_active().attack = 250;
            s.side_one.get_active().special_attack = 150;
        }
        s.side_one.get_active().ability = atk_ability;
        s.side_two.get_active().ability = def_ability;
        let mut s_none = s.clone();
        s_none.side_two.get_active().ability = Abilities::NONE;
        assert_eq!(
            s1_max_damage(&s_none, move_id),
            s1_max_damage(&s, move_id),
            "{:?} must be ignored by {:?} / {:?}",
            def_ability,
            atk_ability,
            move_id
        );
    }
}

// ---------------------------------------------------------------------------
// 3. Negative controls: Shadow Shield & Prism Armor MUST NOT be ignored
// ---------------------------------------------------------------------------

#[test]
fn test_shadow_shield_is_never_ignored() {
    for (atk_ability, move_id) in [
        (Abilities::MOLDBREAKER, Choices::EARTHQUAKE),
        (Abilities::TERAVOLT, Choices::FUSIONBOLT),
        (Abilities::TURBOBLAZE, Choices::BLUEFLARE),
        (Abilities::NONE, Choices::SUNSTEELSTRIKE),
        (Abilities::NONE, Choices::MOONGEISTBEAM),
        (Abilities::NONE, Choices::PHOTONGEYSER),
    ] {
        let mut s_shield = make_neutral_state();
        s_shield.side_one.get_active().ability = atk_ability;
        s_shield.side_two.get_active().types = (PokemonType::DRAGON, PokemonType::TYPELESS);
        s_shield.side_two.get_active().ability = Abilities::SHADOWSHIELD;

        let mut s_none = s_shield.clone();
        s_none.side_two.get_active().ability = Abilities::NONE;

        let dmg_shield = s1_max_damage(&s_shield, move_id);
        let dmg_none = s1_max_damage(&s_none, move_id);
        assert!(
            dmg_shield > 0 && dmg_shield < dmg_none,
            "Shadow Shield MUST NOT be ignored by {:?} / {:?} (got {}, none={})",
            atk_ability,
            move_id,
            dmg_shield,
            dmg_none
        );
    }
}

#[test]
fn test_prism_armor_is_never_ignored() {
    for (atk_ability, move_id, def_type) in [
        (Abilities::MOLDBREAKER, Choices::EARTHQUAKE, PokemonType::ROCK),
        (Abilities::TERAVOLT, Choices::FUSIONBOLT, PokemonType::WATER),
        (Abilities::TURBOBLAZE, Choices::BLUEFLARE, PokemonType::STEEL),
        (Abilities::NONE, Choices::SUNSTEELSTRIKE, PokemonType::ROCK),
        (Abilities::NONE, Choices::MOONGEISTBEAM, PokemonType::PSYCHIC),
        (Abilities::NONE, Choices::PHOTONGEYSER, PokemonType::FIGHTING),
    ] {
        let mut s_prism = make_neutral_state();
        s_prism.side_one.get_active().ability = atk_ability;
        s_prism.side_two.get_active().types = (def_type, PokemonType::TYPELESS);
        s_prism.side_two.get_active().ability = Abilities::PRISMARMOR;

        let mut s_none = s_prism.clone();
        s_none.side_two.get_active().ability = Abilities::NONE;

        let dmg_prism = s1_max_damage(&s_prism, move_id);
        let dmg_none = s1_max_damage(&s_none, move_id);
        assert!(
            dmg_prism > 0 && dmg_prism < dmg_none,
            "Prism Armor MUST NOT be ignored by {:?} / {:?} (got {}, none={})",
            atk_ability,
            move_id,
            dmg_prism,
            dmg_none
        );
    }
}

// ---------------------------------------------------------------------------
// 4. Sibling bugs on upstream main: Sturdy, Battle Armor / Shell Armor,
//    Status-immunity abilities (Purifying Salt, Water Veil, Limber, Insomnia,
//    Immunity, Yawn), Good as Gold (Defog), Damp (Explosion)
// ---------------------------------------------------------------------------

#[test]
fn test_sturdy_is_ignored_by_ability_ignorers_but_focus_sash_is_not() {
    for (atk_ability, move_id) in [
        (Abilities::MOLDBREAKER, Choices::EARTHQUAKE),
        (Abilities::TERAVOLT, Choices::FUSIONBOLT),
        (Abilities::TURBOBLAZE, Choices::BLUEFLARE),
        (Abilities::NONE, Choices::SUNSTEELSTRIKE),
        (Abilities::NONE, Choices::MOONGEISTBEAM),
        (Abilities::NONE, Choices::PHOTONGEYSER),
    ] {
        let mut state = make_neutral_state();
        state.side_one.get_active().ability = atk_ability;
        state.side_one.get_active().attack = 400;
        state.side_one.get_active().special_attack = 400;
        state.side_two.get_active().ability = Abilities::STURDY;
        state.side_two.get_active().hp = 50;
        state.side_two.get_active().maxhp = 50;

        let next_states = run_turn_move(&mut state, move_id, Choices::SPLASH);
        let hps: Vec<i16> = next_states
            .iter()
            .map(|s| s.side_two.get_active_immutable().hp)
            .collect();
        assert!(
            hps.contains(&0) && !hps.contains(&1),
            "Sturdy MUST be ignored and OHKO'd on hit by {:?} / {:?}, got hps={:?}",
            atk_ability,
            move_id,
            hps
        );
    }

    // Negative control: Focus Sash MUST NOT be ignored by Mold Breaker
    let mut sash_state = make_neutral_state();
    sash_state.side_one.get_active().ability = Abilities::MOLDBREAKER;
    sash_state.side_one.get_active().attack = 400;
    sash_state.side_two.get_active().item = Items::FOCUSSASH;
    sash_state.side_two.get_active().hp = 50;
    sash_state.side_two.get_active().maxhp = 50;

    let sash_next = run_turn_move(&mut sash_state, Choices::EARTHQUAKE, Choices::SPLASH);
    assert!(
        sash_next
            .iter()
            .all(|s| s.side_two.get_active_immutable().hp == 1),
        "Focus Sash must NOT be ignored by Mold Breaker"
    );
}

#[test]
fn test_battle_armor_and_shell_armor_are_ignored_by_ability_ignorers() {
    for def_ability in [Abilities::BATTLEARMOR, Abilities::SHELLARMOR] {
        for (atk_ability, move_id) in [
            (Abilities::MOLDBREAKER, Choices::WICKEDBLOW),
            (Abilities::TERAVOLT, Choices::WICKEDBLOW),
            (Abilities::TURBOBLAZE, Choices::FROSTBREATH),
        ] {
            let mut s_armor = make_neutral_state();
            s_armor.side_one.get_active().ability = atk_ability;
            s_armor.side_two.get_active().ability = def_ability;
            let next_armor = run_turn_move(&mut s_armor, move_id, Choices::SPLASH);

            let mut s_none = make_neutral_state();
            s_none.side_one.get_active().ability = atk_ability;
            s_none.side_two.get_active().ability = Abilities::NONE;
            let next_none = run_turn_move(&mut s_none, move_id, Choices::SPLASH);

            assert_eq!(
                next_none[0].side_two.get_active_immutable().hp,
                next_armor[0].side_two.get_active_immutable().hp,
                "{:?} should be ignored by {:?} using guaranteed-crit {:?}",
                def_ability,
                atk_ability,
                move_id
            );
        }
    }
}

#[test]
fn test_status_immunity_abilities_are_ignored_by_mold_breaker_and_mycelium_might() {
    let cases = [
        (Abilities::MOLDBREAKER, Choices::WILLOWISP, Abilities::PURIFYINGSALT, PokemonStatus::BURN),
        (Abilities::MYCELIUMMIGHT, Choices::WILLOWISP, Abilities::PURIFYINGSALT, PokemonStatus::BURN),
        (Abilities::TURBOBLAZE, Choices::WILLOWISP, Abilities::WATERVEIL, PokemonStatus::BURN),
        (Abilities::TERAVOLT, Choices::THUNDERWAVE, Abilities::LIMBER, PokemonStatus::PARALYZE),
        (Abilities::MYCELIUMMIGHT, Choices::SPORE, Abilities::INSOMNIA, PokemonStatus::SLEEP),
        (Abilities::MOLDBREAKER, Choices::SPORE, Abilities::VITALSPIRIT, PokemonStatus::SLEEP),
        (Abilities::MOLDBREAKER, Choices::TOXIC, Abilities::IMMUNITY, PokemonStatus::TOXIC),
    ];

    for (atk_ability, move_id, def_ability, expected_status) in cases {
        let mut state = make_neutral_state();
        state.side_one.get_active().ability = atk_ability;
        state.side_two.get_active().ability = def_ability;

        let next_states = run_turn_move(&mut state, move_id, Choices::SPLASH);
        assert!(
            next_states
                .iter()
                .any(|s| s.side_two.get_active_immutable().status == expected_status),
            "{:?} with {:?} MUST bypass {:?} and inflict {:?}",
            move_id,
            atk_ability,
            def_ability,
            expected_status
        );
    }

    // Yawn vs Insomnia with Mycelium Might
    let mut yawn_state = make_neutral_state();
    yawn_state.side_one.get_active().ability = Abilities::MYCELIUMMIGHT;
    yawn_state.side_two.get_active().ability = Abilities::INSOMNIA;
    let yawn_next = run_turn_move(&mut yawn_state, Choices::YAWN, Choices::SPLASH);
    assert!(
        yawn_next
            .iter()
            .any(|s| s.side_two.volatile_statuses.contains(&PokemonVolatileStatus::YAWN)),
        "Mycelium Might Yawn MUST bypass Insomnia"
    );

    // Negative control: Comatose MUST NOT be ignored by Mold Breaker or Mycelium Might
    for atk_ability in [Abilities::MOLDBREAKER, Abilities::MYCELIUMMIGHT] {
        let mut comatose_state = make_neutral_state();
        comatose_state.side_one.get_active().ability = atk_ability;
        comatose_state.side_two.get_active().ability = Abilities::COMATOSE;
        let next = run_turn_move(&mut comatose_state, Choices::WILLOWISP, Choices::SPLASH);
        assert!(
            next.iter()
                .all(|s| s.side_two.get_active_immutable().status == PokemonStatus::NONE),
            "Comatose MUST NOT be ignored by {:?}",
            atk_ability
        );
    }
}

#[test]
fn test_good_as_gold_defog_and_damp_explosion_are_ignored() {
    // Good as Gold vs Mold Breaker / Mycelium Might Defog
    for atk_ability in [Abilities::MOLDBREAKER, Abilities::MYCELIUMMIGHT] {
        let mut state = make_neutral_state();
        state.side_one.get_active().ability = atk_ability;
        state.side_two.get_active().ability = Abilities::GOODASGOLD;
        state.side_one.side_conditions.stealth_rock = 1;

        let next = run_turn_move(&mut state, Choices::DEFOG, Choices::SPLASH);
        assert!(
            next.iter()
                .all(|s| s.side_one.get_side_condition(PokemonSideCondition::Stealthrock) == 0),
            "{:?} Defog MUST bypass Good as Gold and clear Stealth Rock",
            atk_ability
        );
    }

    // Damp vs Mold Breaker / Teravolt / Turboblaze Explosion
    for atk_ability in [
        Abilities::MOLDBREAKER,
        Abilities::TERAVOLT,
        Abilities::TURBOBLAZE,
    ] {
        let mut state = make_neutral_state();
        state.side_one.get_active().ability = atk_ability;
        state.side_two.get_active().ability = Abilities::DAMP;

        let next = run_turn_move(&mut state, Choices::EXPLOSION, Choices::SPLASH);
        assert!(
            next.iter()
                .all(|s| s.side_one.get_active_immutable().hp == 0
                    && s.side_two.get_active_immutable().hp < 400),
            "{:?} Explosion MUST bypass Damp (user faints and target takes damage)",
            atk_ability
        );
    }
}
