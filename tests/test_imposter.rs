#![cfg(not(any(feature = "gen1", feature = "gen2", feature = "gen3")))]

use poke_engine::choices::{Choices, MOVES};
use poke_engine::engine::abilities::Abilities;
use poke_engine::engine::generate_instructions::generate_instructions_from_move_pair;
use poke_engine::engine::state::{MoveChoice, PokemonVolatileStatus, Weather};
use poke_engine::engine::items::Items;
use poke_engine::pokemon::PokemonName;
use poke_engine::state::{
    Pokemon, PokemonIndex, PokemonMoveIndex, PokemonStatus, PokemonType, SideReference, State,
};

fn set_move(pkmn: &mut Pokemon, slot: PokemonMoveIndex, id: Choices, pp: i8) {
    pkmn.moves[&slot].id = id;
    pkmn.moves[&slot].pp = pp;
    pkmn.moves[&slot].disabled = false;
    pkmn.moves[&slot].choice = MOVES.get(&id).unwrap().clone();
}

fn make_ditto() -> Pokemon {
    let mut ditto = Pokemon::default();
    ditto.id = PokemonName::DITTO;
    ditto.level = 100;
    ditto.types = (PokemonType::NORMAL, PokemonType::TYPELESS);
    ditto.base_types = (PokemonType::NORMAL, PokemonType::TYPELESS);
    ditto.hp = 237;
    ditto.maxhp = 300;
    ditto.ability = Abilities::IMPOSTER;
    ditto.base_ability = Abilities::IMPOSTER;
    ditto.item = Items::CHOICESCARF;
    ditto.attack = 132;
    ditto.defense = 132;
    ditto.special_attack = 132;
    ditto.special_defense = 132;
    ditto.speed = 132;
    ditto.status = PokemonStatus::BURN;
    ditto.tera_type = PokemonType::GHOST;
    ditto.terastallized = true;
    set_move(&mut ditto, PokemonMoveIndex::M0, Choices::TRANSFORM, 16);
    set_move(&mut ditto, PokemonMoveIndex::M1, Choices::NONE, 0);
    set_move(&mut ditto, PokemonMoveIndex::M2, Choices::NONE, 0);
    set_move(&mut ditto, PokemonMoveIndex::M3, Choices::NONE, 0);
    ditto
}

fn make_garchomp() -> Pokemon {
    let mut chomp = Pokemon::default();
    chomp.id = PokemonName::GARCHOMP;
    chomp.level = 100;
    chomp.types = (PokemonType::DRAGON, PokemonType::GROUND);
    chomp.base_types = (PokemonType::DRAGON, PokemonType::GROUND);
    chomp.hp = 357;
    chomp.maxhp = 357;
    chomp.ability = Abilities::ROUGHSKIN;
    chomp.base_ability = Abilities::ROUGHSKIN;
    chomp.item = Items::ROCKYHELMET;
    chomp.attack = 359;
    chomp.defense = 226;
    chomp.special_attack = 176;
    chomp.special_defense = 207;
    chomp.speed = 333;
    chomp.status = PokemonStatus::NONE;
    chomp.tera_type = PokemonType::STEEL;
    chomp.terastallized = false;
    set_move(&mut chomp, PokemonMoveIndex::M0, Choices::EARTHQUAKE, 16);
    set_move(&mut chomp, PokemonMoveIndex::M1, Choices::OUTRAGE, 16);
    set_move(&mut chomp, PokemonMoveIndex::M2, Choices::SWORDSDANCE, 32);
    set_move(&mut chomp, PokemonMoveIndex::M3, Choices::STEALTHROCK, 32);
    chomp
}

fn make_base_state() -> State {
    let mut state = State::default();

    let mut lead = Pokemon::default();
    lead.id = PokemonName::CORVIKNIGHT;
    lead.hp = 300;
    lead.maxhp = 300;
    lead.types = (PokemonType::FLYING, PokemonType::STEEL);
    lead.base_types = (PokemonType::FLYING, PokemonType::STEEL);
    lead.speed = 150;
    set_move(&mut lead, PokemonMoveIndex::M0, Choices::SPLASH, 40);

    state.side_one.pokemon.pkmn[0] = lead;
    state.side_one.pokemon.pkmn[1] = make_ditto();
    state.side_one.active_index = PokemonIndex::P0;

    state.side_two.pokemon.pkmn[0] = make_garchomp();
    state.side_two.active_index = PokemonIndex::P0;
    state.side_two.attack_boost = 2;
    state.side_two.speed_boost = 1;
    state.side_two.defense_boost = -1;
    state.side_two.special_attack_boost = 3;
    state.side_two.special_defense_boost = 1;
    state.side_two.accuracy_boost = 1;
    state.side_two.evasion_boost = -2;

    // Ensure Splash exists on side 2 too if needed
    state
}

fn find_branch(mut state: State, s1: MoveChoice, s2: MoveChoice) -> (State, Vec<poke_engine::instruction::Instruction>, String) {
    let before = state.serialize();
    let branches = generate_instructions_from_move_pair(&mut state, &s1, &s2, true);
    assert!(!branches.is_empty(), "expected at least one instruction branch");
    let chosen = branches.into_iter().next().unwrap();
    // generate_instructions_from_move_pair leaves state equal to before; apply chosen branch
    assert_eq!(state.serialize(), before, "generate_instructions_from_move_pair must leave state unchanged");
    let mut after = state;
    after.apply_instructions(&chosen.instruction_list);
    (after, chosen.instruction_list, before)
}

#[test]
fn test_imposter_copies_target_and_keeps_ditto_identity() {
    let state = make_base_state();
    let (after, _ins, _before) = find_branch(
        state,
        MoveChoice::Switch(PokemonIndex::P1),
        MoveChoice::None,
    );

    let ditto = after.side_one.get_active_immutable();
    assert!(
        after
            .side_one
            .volatile_statuses
            .contains(&PokemonVolatileStatus::TRANSFORM),
        "TRANSFORM volatile must be applied"
    );

    // Copied non-HP stats
    assert_eq!(ditto.attack, 359);
    assert_eq!(ditto.defense, 226);
    assert_eq!(ditto.special_attack, 176);
    assert_eq!(ditto.special_defense, 207);
    assert_eq!(ditto.speed, 333);

    // Copied types and ability (base_ability preserved!)
    assert_eq!(ditto.types, (PokemonType::DRAGON, PokemonType::GROUND));
    assert_eq!(ditto.ability, Abilities::ROUGHSKIN);
    assert_eq!(ditto.base_ability, Abilities::IMPOSTER);

    // Copied boosts
    assert_eq!(after.side_one.attack_boost, 2);
    assert_eq!(after.side_one.defense_boost, -1);
    assert_eq!(after.side_one.special_attack_boost, 3);
    assert_eq!(after.side_one.special_defense_boost, 1);
    assert_eq!(after.side_one.speed_boost, 1);
    assert_eq!(after.side_one.accuracy_boost, 1);
    assert_eq!(after.side_one.evasion_boost, -2);

    // Copied moves with pp = 5
    for (slot, expected_id) in [
        (PokemonMoveIndex::M0, Choices::EARTHQUAKE),
        (PokemonMoveIndex::M1, Choices::OUTRAGE),
        (PokemonMoveIndex::M2, Choices::SWORDSDANCE),
        (PokemonMoveIndex::M3, Choices::STEALTHROCK),
    ] {
        assert_eq!(ditto.moves[&slot].id, expected_id);
        assert_eq!(ditto.moves[&slot].choice.move_id, expected_id);
        assert_eq!(ditto.moves[&slot].pp, 5);
    }

    // Preserved Ditto fields (end-of-turn burn tick subtracts maxhp / 16 = 18 from 237)
    assert_eq!(ditto.id, PokemonName::DITTO);
    assert_eq!(ditto.maxhp, 300);
    assert_eq!(ditto.hp, 237 - 300 / 16);
    assert_eq!(ditto.item, Items::CHOICESCARF);
    assert_eq!(ditto.tera_type, PokemonType::GHOST);
    assert!(ditto.terastallized);
    assert_eq!(ditto.status, PokemonStatus::BURN);
}

#[test]
fn test_imposter_blocked_by_substitute_ngas_transformed_and_fainted() {
    // 1. Substitute
    let mut sub_state = make_base_state();
    sub_state
        .side_two
        .volatile_statuses
        .insert(PokemonVolatileStatus::SUBSTITUTE);
    let (after_sub, _, _) = find_branch(
        sub_state,
        MoveChoice::Switch(PokemonIndex::P1),
        MoveChoice::None,
    );
    let ditto = after_sub.side_one.get_active_immutable();
    assert!(!after_sub
        .side_one
        .volatile_statuses
        .contains(&PokemonVolatileStatus::TRANSFORM));
    assert_eq!(ditto.ability, Abilities::IMPOSTER);
    assert_eq!(ditto.moves.m0.id, Choices::TRANSFORM);
    assert_eq!(ditto.attack, 132);

    // 2. Neutralizing Gas
    let mut ngas_state = make_base_state();
    ngas_state.side_two.get_active().ability = Abilities::NEUTRALIZINGGAS;
    let (after_ngas, _, _) = find_branch(
        ngas_state,
        MoveChoice::Switch(PokemonIndex::P1),
        MoveChoice::None,
    );
    let ditto = after_ngas.side_one.get_active_immutable();
    assert!(!after_ngas
        .side_one
        .volatile_statuses
        .contains(&PokemonVolatileStatus::TRANSFORM));
    assert_eq!(ditto.ability, Abilities::IMPOSTER);
    assert_eq!(ditto.moves.m0.id, Choices::TRANSFORM);

    // 3. Already transformed target
    let mut trans_state = make_base_state();
    trans_state
        .side_two
        .volatile_statuses
        .insert(PokemonVolatileStatus::TRANSFORM);
    let (after_trans, _, _) = find_branch(
        trans_state,
        MoveChoice::Switch(PokemonIndex::P1),
        MoveChoice::None,
    );
    let ditto = after_trans.side_one.get_active_immutable();
    assert!(!after_trans
        .side_one
        .volatile_statuses
        .contains(&PokemonVolatileStatus::TRANSFORM));
    assert_eq!(ditto.ability, Abilities::IMPOSTER);
    assert_eq!(ditto.moves.m0.id, Choices::TRANSFORM);

    // 4. Fainted target (hp == 0)
    let mut faint_state = make_base_state();
    faint_state.side_two.get_active().hp = 0;
    let (after_faint, _, _) = find_branch(
        faint_state,
        MoveChoice::Switch(PokemonIndex::P1),
        MoveChoice::None,
    );
    let ditto = after_faint.side_one.get_active_immutable();
    assert!(!after_faint
        .side_one
        .volatile_statuses
        .contains(&PokemonVolatileStatus::TRANSFORM));
    assert_eq!(ditto.ability, Abilities::IMPOSTER);
    assert_eq!(ditto.moves.m0.id, Choices::TRANSFORM);
}

#[test]
fn test_imposter_triggers_copied_switch_in_ability_without_recursing() {
    // Copying Drizzle sets Rain
    let mut rain_state = make_base_state();
    rain_state.side_two.get_active().ability = Abilities::DRIZZLE;
    let (after_rain, _, _) = find_branch(
        rain_state,
        MoveChoice::Switch(PokemonIndex::P1),
        MoveChoice::None,
    );
    assert_eq!(after_rain.weather.weather_type, Weather::RAIN);
    assert_eq!(after_rain.side_one.get_active_immutable().ability, Abilities::DRIZZLE);
    assert_eq!(
        after_rain.side_one.get_active_immutable().base_ability,
        Abilities::IMPOSTER
    );

    // Copying Intimidate lowers opponent Attack
    let mut intim_state = make_base_state();
    intim_state.side_two.get_active().ability = Abilities::INTIMIDATE;
    intim_state.side_two.attack_boost = 0;
    let (after_intim, _, _) = find_branch(
        intim_state,
        MoveChoice::Switch(PokemonIndex::P1),
        MoveChoice::None,
    );
    assert_eq!(after_intim.side_one.attack_boost, 0);
    assert_eq!(after_intim.side_two.attack_boost, -1);

    // Copying Imposter / Trace / Illusion does not loop or re-trigger
    for blocked_ability in [Abilities::IMPOSTER, Abilities::TRACE, Abilities::ILLUSION] {
        let mut s = make_base_state();
        s.side_two.get_active().ability = blocked_ability;
        let (after, _, _) = find_branch(
            s,
            MoveChoice::Switch(PokemonIndex::P1),
            MoveChoice::None,
        );
        assert!(after
            .side_one
            .volatile_statuses
            .contains(&PokemonVolatileStatus::TRANSFORM));
        assert_eq!(
            after.side_one.get_active_immutable().ability,
            blocked_ability
        );
        assert_eq!(
            after.side_one.get_active_immutable().base_ability,
            Abilities::IMPOSTER
        );
    }
}

#[test]
fn test_imposter_reverts_cleanly_on_switch_out_and_is_reversible() {
    let initial = make_base_state();
    let (mut transformed, switch_in_ins, before_in_ser) = find_branch(
        initial.clone(),
        MoveChoice::Switch(PokemonIndex::P1),
        MoveChoice::None,
    );

    // Verify exact reversibility of switch-in (transform)
    let mut rev_in = transformed.clone();
    rev_in.reverse_instructions(&switch_in_ins);
    assert_eq!(rev_in.serialize(), before_in_ser);
    let rev_ditto = &rev_in.side_one.pokemon.pkmn[1];
    assert_eq!(rev_ditto.ability, Abilities::IMPOSTER);
    assert_eq!(rev_ditto.base_ability, Abilities::IMPOSTER);
    assert_eq!(rev_ditto.types, (PokemonType::NORMAL, PokemonType::TYPELESS));
    assert_eq!(rev_ditto.attack, 132);
    assert_eq!(rev_ditto.defense, 132);
    assert_eq!(rev_ditto.special_attack, 132);
    assert_eq!(rev_ditto.special_defense, 132);
    assert_eq!(rev_ditto.speed, 132);
    assert_eq!(rev_ditto.moves.m0.id, Choices::TRANSFORM);
    assert_eq!(rev_ditto.moves.m0.choice.move_id, Choices::TRANSFORM);
    assert_eq!(rev_ditto.moves.m0.pp, 16);
    assert_eq!(rev_ditto.moves.m1.id, Choices::NONE);
    assert_eq!(rev_ditto.moves.m2.id, Choices::NONE);
    assert_eq!(rev_ditto.moves.m3.id, Choices::NONE);

    // Now switch Ditto back OUT to Corviknight
    let before_out_ser = transformed.serialize();
    let (after_out, switch_out_ins, _) = find_branch(
        transformed.clone(),
        MoveChoice::Switch(PokemonIndex::P0),
        MoveChoice::None,
    );
    assert!(!after_out
        .side_one
        .volatile_statuses
        .contains(&PokemonVolatileStatus::TRANSFORM));

    let ditto_benched = &after_out.side_one.pokemon.pkmn[1];
    assert_eq!(ditto_benched.ability, Abilities::IMPOSTER);
    assert_eq!(ditto_benched.base_ability, Abilities::IMPOSTER);
    assert_eq!(
        ditto_benched.types,
        (PokemonType::NORMAL, PokemonType::TYPELESS)
    );
    assert_eq!(ditto_benched.attack, 132);
    assert_eq!(ditto_benched.defense, 132);
    assert_eq!(ditto_benched.special_attack, 132);
    assert_eq!(ditto_benched.special_defense, 132);
    assert_eq!(ditto_benched.speed, 132);
    assert_eq!(ditto_benched.moves.m0.id, Choices::TRANSFORM);
    assert_eq!(ditto_benched.moves.m0.choice.move_id, Choices::TRANSFORM);
    assert_eq!(ditto_benched.moves.m0.pp, 16);
    assert_eq!(ditto_benched.moves.m1.id, Choices::NONE);
    assert_eq!(ditto_benched.moves.m1.pp, 0);
    assert_eq!(ditto_benched.moves.m2.id, Choices::NONE);
    assert_eq!(ditto_benched.moves.m2.pp, 0);
    assert_eq!(ditto_benched.moves.m3.id, Choices::NONE);
    assert_eq!(ditto_benched.moves.m3.pp, 0);

    // Reverse switch-out and verify transformed state is restored identically
    let mut rev_out = after_out.clone();
    rev_out.reverse_instructions(&switch_out_ins);
    assert_eq!(rev_out.serialize(), before_out_ser);
    assert!(rev_out
        .side_one
        .volatile_statuses
        .contains(&PokemonVolatileStatus::TRANSFORM));
    assert_eq!(
        rev_out.side_one.get_active_immutable().ability,
        Abilities::ROUGHSKIN
    );
    assert_eq!(
        rev_out.side_one.get_active_immutable().moves.m0.id,
        Choices::EARTHQUAKE
    );
    assert_eq!(
        rev_out.side_one.get_active_immutable().moves.m0.choice.move_id,
        Choices::EARTHQUAKE
    );
    assert_eq!(rev_out.side_one.get_active_immutable().moves.m0.pp, 5);

    // Also verify switching out against Neutralizing Gas still reverts cleanly
    transformed.side_two.get_active().ability = Abilities::NEUTRALIZINGGAS;
    let (after_ngas_out, _, _) = find_branch(
        transformed,
        MoveChoice::Switch(PokemonIndex::P0),
        MoveChoice::None,
    );
    let ditto_ngas = &after_ngas_out.side_one.pokemon.pkmn[1];
    assert_eq!(ditto_ngas.ability, Abilities::IMPOSTER);
    assert_eq!(ditto_ngas.moves.m0.id, Choices::TRANSFORM);
    assert_eq!(ditto_ngas.moves.m0.pp, 16);
    assert_eq!(ditto_ngas.attack, 132);
    assert_eq!(ditto_ngas.types, (PokemonType::NORMAL, PokemonType::TYPELESS));
}

#[test]
fn test_imposter_direct_ability_on_switch_in_and_out_and_wire_format() {
    let mut state = make_base_state();
    state.side_one.active_index = PokemonIndex::P1;
    let before = state.serialize();

    // Round-trip wire format unchanged
    assert_eq!(State::deserialize(&before).serialize(), before);

    // Direct ability_on_switch_in + reverse
    let mut ins = poke_engine::instruction::StateInstructions::default();
    poke_engine::engine::abilities::ability_on_switch_in(
        &mut state,
        &SideReference::SideOne,
        &mut ins,
    );
    assert!(state
        .side_one
        .volatile_statuses
        .contains(&PokemonVolatileStatus::TRANSFORM));

    let after_transform_ser = state.serialize();
    // Wire format preserves TRANSFORM without touching serialize format
    // (Note: Side::deserialize yields a trailing empty segment -> NONE on existing format.)
    let deser = State::deserialize(&after_transform_ser);
    assert!(deser
        .side_one
        .volatile_statuses
        .contains(&PokemonVolatileStatus::TRANSFORM));
    assert_eq!(deser.side_one.get_active_immutable().hp, 237);
    assert_eq!(deser.side_one.get_active_immutable().maxhp, 300);
    assert_eq!(
        deser.side_one.get_active_immutable().base_ability,
        Abilities::IMPOSTER
    );
    assert_eq!(
        deser.side_one.get_active_immutable().ability,
        Abilities::ROUGHSKIN
    );
    assert_eq!(
        deser.side_one.get_active_immutable().moves.m0.id,
        Choices::EARTHQUAKE
    );
    assert_eq!(deser.side_one.get_active_immutable().moves.m0.pp, 5);
    assert_eq!(state.side_one.get_active_immutable().hp, 237);

    // Direct ability_on_switch_out + reverse
    let mut out_ins = poke_engine::instruction::StateInstructions::default();
    poke_engine::engine::abilities::ability_on_switch_out(
        &mut state,
        &SideReference::SideOne,
        &mut out_ins,
    );
    assert!(!state
        .side_one
        .volatile_statuses
        .contains(&PokemonVolatileStatus::TRANSFORM));
    assert_eq!(
        state.side_one.get_active_immutable().ability,
        Abilities::IMPOSTER
    );
    assert_eq!(
        state.side_one.get_active_immutable().moves.m0.id,
        Choices::TRANSFORM
    );
    assert_eq!(state.side_one.get_active_immutable().moves.m0.pp, 16);

    state.reverse_instructions(&out_ins.instruction_list);
    assert_eq!(state.serialize(), after_transform_ser);
    state.reverse_instructions(&ins.instruction_list);
    assert_eq!(state.serialize(), before);
}

#[test]
fn test_pretransformed_ditto_switch_out_does_not_panic_and_reverts_stats() {
    let mut state = State::default();
    let ditto = state.side_one.get_active();
    ditto.id = PokemonName::DITTO;
    ditto.level = 100;
    ditto.evs = (252, 0, 0, 0, 0, 0);
    ditto.nature = poke_engine::state::PokemonNature::SERIOUS;
    ditto.base_ability = Abilities::IMPOSTER;
    ditto.ability = Abilities::ORICHALCUMPULSE;
    ditto.base_types = (PokemonType::NORMAL, PokemonType::TYPELESS);
    ditto.types = (PokemonType::FIGHTING, PokemonType::DRAGON);
    ditto.attack = 369;
    ditto.defense = 266;
    ditto.special_attack = 206;
    ditto.special_defense = 236;
    ditto.speed = 405;
    ditto.transform_backup = None;
    state
        .side_one
        .volatile_statuses
        .insert(PokemonVolatileStatus::TRANSFORM);

    let mut out_ins = poke_engine::instruction::StateInstructions::default();
    poke_engine::engine::abilities::ability_on_switch_out(
        &mut state,
        &SideReference::SideOne,
        &mut out_ins,
    );

    let reverted = state.side_one.get_active_immutable();
    assert!(!state
        .side_one
        .volatile_statuses
        .contains(&PokemonVolatileStatus::TRANSFORM));
    assert_eq!(reverted.ability, Abilities::IMPOSTER);
    assert_eq!(reverted.moves.m0.id, Choices::TRANSFORM);
    // Base 48 stat at level 100 with 31 IV / 0 EV / neutral nature = 132
    assert_eq!(reverted.attack, 132);
    assert_eq!(reverted.speed, 132);
    assert_eq!(reverted.types, (PokemonType::NORMAL, PokemonType::TYPELESS));
}

#[test]
fn test_pretransformed_non_ditto_without_base_stats_switch_out_does_not_panic() {
    let mut state = State::default();
    let mon = state.side_one.get_active();
    mon.id = PokemonName::MEW;
    mon.base_ability = Abilities::SYNCHRONIZE;
    mon.ability = Abilities::ORICHALCUMPULSE;
    mon.attack = 300;
    mon.speed = 350;
    mon.transform_backup = None;
    state
        .side_one
        .volatile_statuses
        .insert(PokemonVolatileStatus::TRANSFORM);

    let mut out_ins = poke_engine::instruction::StateInstructions::default();
    poke_engine::engine::abilities::ability_on_switch_out(
        &mut state,
        &SideReference::SideOne,
        &mut out_ins,
    );

    let reverted = state.side_one.get_active_immutable();
    assert!(!state
        .side_one
        .volatile_statuses
        .contains(&PokemonVolatileStatus::TRANSFORM));
    assert_eq!(reverted.ability, Abilities::SYNCHRONIZE);
    assert_eq!(reverted.moves.m0.id, Choices::TRANSFORM);
    assert_eq!(reverted.attack, 300);
    assert_eq!(reverted.speed, 350);
}
