#![cfg(not(any(feature = "gen1", feature = "gen2", feature = "gen3")))]

use poke_engine::choices::{Choices, MOVES};
use poke_engine::engine::abilities::Abilities;
use poke_engine::engine::damage_calc::{calculate_damage, DamageRolls};
use poke_engine::engine::generate_instructions::{
    calculate_both_damage_rolls, generate_instructions_from_move_pair,
};
use poke_engine::engine::items::Items;
use poke_engine::engine::state::{MoveChoice, PokemonVolatileStatus, Terrain, Weather};
use poke_engine::instruction::Instruction;
use poke_engine::pokemon::PokemonName;
use poke_engine::state::{PokemonIndex, PokemonMoveIndex, PokemonType, SideReference, State};

fn make_terapagos_defender_state(hp: i16) -> State {
    let mut state = State::default();
    let p1 = state.side_one.get_active();
    p1.level = 100;
    p1.types = (PokemonType::NORMAL, PokemonType::TYPELESS);
    p1.hp = 400;
    p1.maxhp = 400;
    p1.attack = 300;
    p1.defense = 250;
    p1.special_attack = 300;
    p1.special_defense = 250;
    p1.speed = 300;

    let p2 = state.side_two.get_active();
    p2.id = PokemonName::TERAPAGOSTERASTAL;
    p2.level = 100;
    p2.types = (PokemonType::NORMAL, PokemonType::TYPELESS);
    p2.hp = hp;
    p2.maxhp = 332;
    p2.attack = 203;
    p2.defense = 256;
    p2.special_attack = 339;
    p2.special_defense = 256;
    p2.speed = 269;
    p2.ability = Abilities::TERASHELL;
    p2.base_ability = Abilities::TERASHELL;
    p2.tera_type = PokemonType::STELLAR;
    p2.terastallized = false;
    state
}

fn s1_max_damage(state: &State, move_id: Choices) -> i16 {
    let s1_choice = MOVES.get(&move_id).unwrap().clone();
    let s2_choice = MOVES.get(&Choices::SPLASH).unwrap().clone();
    let (s1_rolls, _) = calculate_both_damage_rolls(state, s1_choice, s2_choice, true);
    s1_rolls.map(|r| r[0]).unwrap_or(0)
}

#[test]
fn test_terashell_halves_super_effective_and_neutral_and_preserves_immunity() {
    let mut full = make_terapagos_defender_state(332);
    let mut chipped = make_terapagos_defender_state(331);

    // Fighting (2.0x -> 0.5x = 4x reduction)
    let cc_full = s1_max_damage(&full, Choices::CLOSECOMBAT);
    let cc_chipped = s1_max_damage(&chipped, Choices::CLOSECOMBAT);
    assert!(
        cc_full > 0 && cc_chipped >= cc_full * 3,
        "Tera Shell should turn 2x Fighting into 0.5x at full HP ({} vs chipped {})",
        cc_full,
        cc_chipped
    );

    // Neutral Normal/Water (1.0x -> 0.5x = 2x reduction)
    let surf_full = s1_max_damage(&full, Choices::SURF);
    let surf_chipped = s1_max_damage(&chipped, Choices::SURF);
    assert!(
        surf_full > 0 && (surf_chipped as f32 / surf_full as f32 - 2.0).abs() < 0.12,
        "Tera Shell should turn 1x Surf into 0.5x at full HP ({} vs chipped {})",
        surf_full,
        surf_chipped
    );

    // Ghost immunity stays 0x
    let sb_full = s1_max_damage(&full, Choices::SHADOWBALL);
    assert_eq!(sb_full, 0, "Tera Shell must preserve Ghost immunity");

    // Substitute disables Tera Shell
    full.side_two
        .volatile_statuses
        .insert(PokemonVolatileStatus::SUBSTITUTE);
    let cc_sub = s1_max_damage(&full, Choices::CLOSECOMBAT);
    assert!(
        cc_sub >= cc_full * 3,
        "Tera Shell must not trigger behind Substitute ({} vs {})",
        cc_sub,
        cc_full
    );

    // Chipped raw calculate_damage check ensures helper is also unaffected
    chipped.side_two.get_active().ability = Abilities::NONE;
    let choice = MOVES.get(&Choices::CLOSECOMBAT).unwrap().clone();
    let dmg_none = calculate_damage(&chipped, &SideReference::SideOne, &choice, DamageRolls::Average)
        .unwrap()
        .0;
    assert!(dmg_none >= cc_full * 3);
}

#[test]
fn test_terashell_ignored_by_mold_breaker_and_signature_moves() {
    let base_full = make_terapagos_defender_state(332);
    let mut base_no_ability = make_terapagos_defender_state(332);
    base_no_ability.side_two.get_active().ability = Abilities::NONE;

    for ability in [
        Abilities::MOLDBREAKER,
        Abilities::TERAVOLT,
        Abilities::TURBOBLAZE,
    ] {
        let mut s_full = base_full.clone();
        s_full.side_one.get_active().ability = ability;
        let mut s_none = base_no_ability.clone();
        s_none.side_one.get_active().ability = ability;
        assert_eq!(
            s1_max_damage(&s_full, Choices::CLOSECOMBAT),
            s1_max_damage(&s_none, Choices::CLOSECOMBAT),
            "Tera Shell must be ignored by {:?}",
            ability
        );
    }

    for mv in [
        Choices::SUNSTEELSTRIKE,
        Choices::MOONGEISTBEAM,
        Choices::PHOTONGEYSER,
    ] {
        assert_eq!(
            s1_max_damage(&base_full, mv),
            s1_max_damage(&base_no_ability, mv),
            "Tera Shell must be ignored by {:?}",
            mv
        );
    }
}

#[test]
fn test_terashell_effectiveness_interactions_and_stealth_rock() {
    // 1. Collision Course must NOT get 1.3x super-effective boost vs full-HP Tera Shell
    let mut cc_base = make_terapagos_defender_state(332);
    cc_base.side_one.get_active().types = (PokemonType::NORMAL, PokemonType::TYPELESS);
    let cc_dmg = s1_max_damage(&cc_base, Choices::COLLISIONCOURSE);
    let mut cc_raw = cc_base.clone();
    cc_raw.side_two.get_active().ability = Abilities::NONE;
    let mut cc_100 = MOVES.get(&Choices::COLLISIONCOURSE).unwrap().clone();
    cc_100.base_power = 100.0;
    let plain_resisted = calculate_damage(
        &cc_raw,
        &SideReference::SideOne,
        &{
            let mut c = cc_100.clone();
            c.move_type = PokemonType::WATER; // neutral into Normal -> 1.0x vs 2.0x Fighting
            c
        },
        DamageRolls::Max,
    )
    .unwrap()
    .0;
    // Tera Shell makes Collision Course 0.5x without 1.3x boost, so half of plain neutral damage
    assert!(
        (cc_dmg as f32 - plain_resisted as f32 * 0.5).abs() <= 2.0,
        "Collision Course vs Tera Shell should not get 1.3x boost ({} vs ~{})",
        cc_dmg,
        plain_resisted as f32 * 0.5
    );

    // 2. Expert Belt must NOT boost Fighting move into full-HP Tera Shell
    let base_cc = s1_max_damage(&cc_base, Choices::CLOSECOMBAT);
    let mut ebelt = cc_base.clone();
    ebelt.side_one.get_active().item = Items::EXPERTBELT;
    assert_eq!(
        base_cc,
        s1_max_damage(&ebelt, Choices::CLOSECOMBAT),
        "Expert Belt must not boost into full-HP Tera Shell"
    );

    // 3. Neuroforce must NOT boost Fighting move into full-HP Tera Shell
    let mut neuro = cc_base.clone();
    neuro.side_one.get_active().ability = Abilities::NEUROFORCE;
    assert_eq!(
        base_cc,
        s1_max_damage(&neuro, Choices::CLOSECOMBAT),
        "Neuroforce must not boost into full-HP Tera Shell"
    );

    // 4. Tinted Lens MUST double 0.5x move into full-HP Tera Shell
    let mut tinted = cc_base.clone();
    tinted.side_one.get_active().ability = Abilities::TINTEDLENS;
    let tinted_cc = s1_max_damage(&tinted, Choices::CLOSECOMBAT);
    assert!(
        (tinted_cc as f32 / base_cc as f32 - 2.0).abs() < 0.12,
        "Tinted Lens must double Tera Shell-resisted move ({} vs {})",
        tinted_cc,
        base_cc
    );

    // 5. Weakness Policy and Chople Berry must NOT trigger vs full-HP Tera Shell
    let mut wp = make_terapagos_defender_state(332);
    wp.side_one
        .get_active()
        .replace_move(PokemonMoveIndex::M0, Choices::CLOSECOMBAT);
    wp.side_two
        .get_active()
        .replace_move(PokemonMoveIndex::M0, Choices::SPLASH);
    wp.side_two.get_active().item = Items::WEAKNESSPOLICY;
    let wp_ins = generate_instructions_from_move_pair(
        &mut wp,
        &MoveChoice::Move(PokemonMoveIndex::M0),
        &MoveChoice::Move(PokemonMoveIndex::M0),
        false,
    );
    assert!(
        !wp_ins[0]
            .instruction_list
            .iter()
            .any(|i| matches!(i, Instruction::Boost(b) if b.side_ref == SideReference::SideTwo)),
        "Weakness Policy must not trigger through full-HP Tera Shell"
    );

    let mut chople = make_terapagos_defender_state(332);
    chople
        .side_one
        .get_active()
        .replace_move(PokemonMoveIndex::M0, Choices::CLOSECOMBAT);
    chople
        .side_two
        .get_active()
        .replace_move(PokemonMoveIndex::M0, Choices::SPLASH);
    chople.side_two.get_active().item = Items::CHOPLEBERRY;
    let chople_ins = generate_instructions_from_move_pair(
        &mut chople,
        &MoveChoice::Move(PokemonMoveIndex::M0),
        &MoveChoice::Move(PokemonMoveIndex::M0),
        false,
    );
    assert!(
        !chople_ins[0].instruction_list.iter().any(|i| matches!(
            i,
            Instruction::ChangeItem(c) if c.side_ref == SideReference::SideTwo && c.current_item == Items::CHOPLEBERRY
        )),
        "Chople Berry must not be consumed through full-HP Tera Shell"
    );

    // 6. Stealth Rock switch-in damage must NOT be reduced by Tera Shell
    let mut sr = State::default();
    sr.side_two.side_conditions.stealth_rock = 1;
    let mut p_shell = sr.side_two.pokemon[PokemonIndex::P1].clone();
    p_shell.hp = 332;
    p_shell.maxhp = 332;
    p_shell.types = (PokemonType::NORMAL, PokemonType::TYPELESS);
    p_shell.item = Items::NONE;
    p_shell.ability = Abilities::TERASHELL;
    p_shell.base_ability = Abilities::TERASHELL;
    sr.side_two.pokemon[PokemonIndex::P1] = p_shell;
    sr.side_one
        .get_active()
        .replace_move(PokemonMoveIndex::M0, Choices::SPLASH);
    let sr_shell_ins = generate_instructions_from_move_pair(
        &mut sr,
        &MoveChoice::Move(PokemonMoveIndex::M0),
        &MoveChoice::Switch(PokemonIndex::P1),
        false,
    );
    let shell_sr_dmg: i16 = sr_shell_ins[0]
        .instruction_list
        .iter()
        .filter_map(|i| match i {
            Instruction::Damage(d) if d.side_ref == SideReference::SideTwo => Some(d.damage_amount),
            _ => None,
        })
        .sum();
    assert_eq!(
        shell_sr_dmg,
        332 / 8,
        "Stealth Rock damage must remain 1/8 max HP with Tera Shell"
    );
}

#[test]
#[cfg(feature = "terastallization")]
fn test_terraformzero_on_movetera_clears_weather_terrain_and_reverses_cleanly() {
    let mut state = make_terapagos_defender_state(332);
    state
        .side_two
        .get_active()
        .replace_move(PokemonMoveIndex::M0, Choices::TERASTARSTORM);
    state
        .side_one
        .get_active()
        .replace_move(PokemonMoveIndex::M0, Choices::SPLASH);
    state.side_one.get_active().ability = Abilities::PROTOSYNTHESIS;
    state
        .side_one
        .volatile_statuses
        .insert(PokemonVolatileStatus::PROTOSYNTHESISATK);
    state.side_one.get_active().item = Items::NONE;
    state.weather.weather_type = Weather::SUN;
    state.weather.turns_remaining = 5;
    state.terrain.terrain_type = Terrain::ELECTRICTERRAIN;
    state.terrain.turns_remaining = 5;

    let before = state.clone();
    let ins_list = generate_instructions_from_move_pair(
        &mut state,
        &MoveChoice::Move(PokemonMoveIndex::M0),
        &MoveChoice::MoveTera(PokemonMoveIndex::M0),
        false,
    );
    assert_eq!(
        state.serialize(),
        before.serialize(),
        "generate_instructions_from_move_pair must leave input State completely unchanged"
    );
    assert!(!state.side_two.get_active_immutable().terastallized);
    assert_eq!(
        state.side_two.get_active_immutable().id,
        PokemonName::TERAPAGOSTERASTAL
    );
    assert_eq!(
        state.side_two.get_active_immutable().ability,
        Abilities::TERASHELL
    );
    assert_eq!(
        state.side_two.get_active_immutable().base_ability,
        Abilities::TERASHELL
    );
    assert!(!state
        .side_two
        .get_active_immutable()
        .once_per_battle_ability_used);
    assert_eq!(state.weather.weather_type, Weather::SUN);
    assert_eq!(state.weather.turns_remaining, 5);
    assert_eq!(state.terrain.terrain_type, Terrain::ELECTRICTERRAIN);
    assert_eq!(state.terrain.turns_remaining, 5);
    assert!(state
        .side_one
        .volatile_statuses
        .contains(&PokemonVolatileStatus::PROTOSYNTHESISATK));

    assert_eq!(ins_list.len(), 1);
    let mut after = before.clone();
    after.apply_instructions(&ins_list[0].instruction_list);
    assert!(after.side_two.get_active_immutable().terastallized);
    assert_eq!(
        after.side_two.get_active_immutable().id,
        PokemonName::TERAPAGOSSTELLAR
    );
    assert_eq!(
        after.side_two.get_active_immutable().ability,
        Abilities::TERAFORMZERO
    );
    assert_eq!(
        after.side_two.get_active_immutable().base_ability,
        Abilities::TERAFORMZERO
    );
    assert!(after
        .side_two
        .get_active_immutable()
        .once_per_battle_ability_used);
    assert_eq!(after.weather.weather_type, Weather::NONE);
    assert_eq!(after.terrain.terrain_type, Terrain::NONE);
    assert!(!after
        .side_one
        .volatile_statuses
        .contains(&PokemonVolatileStatus::PROTOSYNTHESISATK));

    // Also clears Electric Terrain Quark Drive volatile
    let mut qd = make_terapagos_defender_state(332);
    qd.side_two
        .get_active()
        .replace_move(PokemonMoveIndex::M0, Choices::TERASTARSTORM);
    qd.side_one
        .get_active()
        .replace_move(PokemonMoveIndex::M0, Choices::SPLASH);
    qd.side_one.get_active().ability = Abilities::QUARKDRIVE;
    qd.side_one
        .volatile_statuses
        .insert(PokemonVolatileStatus::QUARKDRIVESPE);
    qd.side_one.get_active().item = Items::NONE;
    qd.terrain.terrain_type = Terrain::ELECTRICTERRAIN;
    qd.terrain.turns_remaining = 5;
    let qd_ins = generate_instructions_from_move_pair(
        &mut qd,
        &MoveChoice::Move(PokemonMoveIndex::M0),
        &MoveChoice::MoveTera(PokemonMoveIndex::M0),
        false,
    );
    let mut qd_after = qd.clone();
    qd_after.apply_instructions(&qd_ins[0].instruction_list);
    assert_eq!(qd_after.terrain.terrain_type, Terrain::NONE);
    assert!(!qd_after
        .side_one
        .volatile_statuses
        .contains(&PokemonVolatileStatus::QUARKDRIVESPE));

    // Blocked by Neutralizing Gas
    let mut ngas = make_terapagos_defender_state(332);
    ngas.side_two
        .get_active()
        .replace_move(PokemonMoveIndex::M0, Choices::TERASTARSTORM);
    ngas.side_one
        .get_active()
        .replace_move(PokemonMoveIndex::M0, Choices::SPLASH);
    ngas.side_one.get_active().ability = Abilities::NEUTRALIZINGGAS;
    ngas.weather.weather_type = Weather::RAIN;
    ngas.weather.turns_remaining = 5;
    ngas.terrain.terrain_type = Terrain::GRASSYTERRAIN;
    ngas.terrain.turns_remaining = 5;
    let ngas_ins = generate_instructions_from_move_pair(
        &mut ngas,
        &MoveChoice::Move(PokemonMoveIndex::M0),
        &MoveChoice::MoveTera(PokemonMoveIndex::M0),
        false,
    );
    let mut ngas_after = ngas.clone();
    ngas_after.apply_instructions(&ngas_ins[0].instruction_list);
    assert_eq!(ngas_after.weather.weather_type, Weather::RAIN);
    assert_eq!(ngas_after.terrain.terrain_type, Terrain::GRASSYTERRAIN);
    assert!(!ngas_after
        .side_two
        .get_active_immutable()
        .once_per_battle_ability_used);

    // Triggers at most once per battle
    let mut already = make_terapagos_defender_state(332);
    already
        .side_two
        .get_active()
        .replace_move(PokemonMoveIndex::M0, Choices::TERASTARSTORM);
    already
        .side_one
        .get_active()
        .replace_move(PokemonMoveIndex::M0, Choices::SPLASH);
    already.side_two.get_active().once_per_battle_ability_used = true;
    already.weather.weather_type = Weather::SAND;
    already.weather.turns_remaining = 5;
    let already_ins = generate_instructions_from_move_pair(
        &mut already,
        &MoveChoice::Move(PokemonMoveIndex::M0),
        &MoveChoice::MoveTera(PokemonMoveIndex::M0),
        false,
    );
    let mut already_after = already.clone();
    already_after.apply_instructions(&already_ins[0].instruction_list);
    assert_eq!(already_after.weather.weather_type, Weather::SAND);
}
