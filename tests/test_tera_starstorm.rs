#![cfg(not(any(feature = "gen1", feature = "gen2", feature = "gen3")))]

use poke_engine::choices::{Choices, MOVES};
use poke_engine::engine::abilities::Abilities;
use poke_engine::engine::generate_instructions::{
    calculate_both_damage_rolls, generate_instructions_from_move_pair,
};
use poke_engine::engine::state::MoveChoice;
use poke_engine::instruction::Instruction;
use poke_engine::pokemon::PokemonName;
use poke_engine::state::{PokemonMoveIndex, PokemonType, SideReference, State};

fn make_terapagos_stellar_state() -> State {
    let mut state = State::default();
    let p1 = state.side_one.get_active();
    p1.id = PokemonName::TERAPAGOSSTELLAR;
    p1.level = 100;
    p1.types = (PokemonType::NORMAL, PokemonType::TYPELESS);
    p1.hp = 462;
    p1.maxhp = 462;
    p1.attack = 221;
    p1.defense = 256;
    p1.special_attack = 394;
    p1.special_defense = 256;
    p1.speed = 269;
    p1.ability = Abilities::TERAFORMZERO;
    p1.tera_type = PokemonType::STELLAR;
    p1.terastallized = true;
    state
}

fn make_terapagos_terastal_state() -> State {
    let mut state = State::default();
    let p1 = state.side_one.get_active();
    p1.id = PokemonName::TERAPAGOSTERASTAL;
    p1.level = 100;
    p1.types = (PokemonType::NORMAL, PokemonType::TYPELESS);
    p1.hp = 332;
    p1.maxhp = 332;
    p1.attack = 203;
    p1.defense = 256;
    p1.special_attack = 339;
    p1.special_defense = 256;
    p1.speed = 269;
    p1.ability = Abilities::TERASHELL;
    p1.tera_type = PokemonType::STELLAR;
    p1.terastallized = false;
    state
}

fn set_skeledirge_defender(state: &mut State, tera_fairy: bool) {
    let p2 = state.side_two.get_active();
    p2.level = 100;
    p2.types = (PokemonType::FIRE, PokemonType::GHOST);
    p2.hp = 411;
    p2.maxhp = 411;
    p2.attack = 167;
    p2.defense = 328;
    p2.special_attack = 256;
    p2.special_defense = 188;
    p2.speed = 168;
    p2.ability = Abilities::UNAWARE;
    p2.tera_type = PokemonType::FAIRY;
    p2.terastallized = tera_fairy;
}

fn set_garganacl_defender(state: &mut State, terastallized: bool) {
    let p2 = state.side_two.get_active();
    p2.level = 100;
    p2.types = (PokemonType::ROCK, PokemonType::TYPELESS);
    p2.hp = 404;
    p2.maxhp = 404;
    p2.attack = 236;
    p2.defense = 297;
    p2.special_attack = 113;
    p2.special_defense = 306;
    p2.speed = 106;
    p2.ability = Abilities::PURIFYINGSALT;
    p2.tera_type = PokemonType::WATER;
    p2.terastallized = terastallized;
}

fn s1_max_damage(state: &State, move_id: Choices) -> i16 {
    let s1_choice = MOVES.get(&move_id).unwrap().clone();
    let s2_choice = MOVES.get(&Choices::SPLASH).unwrap().clone();
    let (s1_rolls, _) = calculate_both_damage_rolls(state, s1_choice, s2_choice, true);
    s1_rolls.map(|r| r[0]).unwrap_or(0)
}

fn s1_avg_damage_and_instructions(
    state: &mut State,
    move_id: Choices,
    use_tera: bool,
) -> (i16, Vec<Instruction>) {
    // Give defender high HP so average damage isn't clamped by fainting
    state.side_two.get_active().hp = 1000;
    state.side_two.get_active().maxhp = 1000;
    state
        .side_one
        .get_active()
        .replace_move(PokemonMoveIndex::M0, move_id);
    state
        .side_two
        .get_active()
        .replace_move(PokemonMoveIndex::M0, Choices::SPLASH);
    let s1_choice = if use_tera {
        MoveChoice::MoveTera(PokemonMoveIndex::M0)
    } else {
        MoveChoice::Move(PokemonMoveIndex::M0)
    };
    let ins_list = generate_instructions_from_move_pair(
        state,
        &s1_choice,
        &MoveChoice::Move(PokemonMoveIndex::M0),
        false,
    );
    assert_eq!(ins_list.len(), 1);
    let instructions = ins_list[0].instruction_list.clone();
    let dmg = instructions
        .iter()
        .find_map(|ins| match ins {
            Instruction::Damage(d) if d.side_ref == SideReference::SideTwo => Some(d.damage_amount),
            _ => None,
        })
        .unwrap_or(0);
    (dmg, instructions)
}

#[test]
fn test_terapagos_stellar_tera_starstorm_super_effective_vs_terastallized_skeledirge() {
    // Official Gen 9 Showdown / @smogon/calc:
    // 252+ SpA Terapagos-Stellar (Stellar) Tera Starstorm vs. 248 HP / 8 SpD Tera Fairy Skeledirge:
    // 434 - 512 (avg 471.9) [2x super effective, 4915/4096 Stellar boost]
    let mut state = make_terapagos_stellar_state();
    set_skeledirge_defender(&mut state, true);

    let max_dmg = s1_max_damage(&state, Choices::TERASTARSTORM);
    assert!(
        (max_dmg - 512).abs() <= 2,
        "Expected max roll ~512 (±2 HP), got {}",
        max_dmg
    );

    let (avg_dmg, instructions) =
        s1_avg_damage_and_instructions(&mut state, Choices::TERASTARSTORM, false);
    assert!(
        (avg_dmg - 472).abs() <= 2,
        "Expected avg roll ~472 (±2 HP), got {}",
        avg_dmg
    );

    // Must NOT drop user's Atk or SpA (unlike Stellar Tera Blast)
    assert!(
        !instructions.iter().any(
            |ins| matches!(ins, Instruction::Boost(b) if b.side_ref == SideReference::SideOne)
        ),
        "Tera Starstorm must not drop attacker stats, got instructions: {:?}",
        instructions
    );
}

#[test]
fn test_terapagos_stellar_tera_starstorm_neutral_vs_un_tera_ghost_skeledirge() {
    // Official Gen 9 Showdown / @smogon/calc:
    // 252+ SpA Terapagos-Stellar (Stellar) Tera Starstorm vs. 248 HP / 8 SpD Skeledirge (Fire/Ghost):
    // 217 - 256 (avg 235.9) [1x neutral, NOT immune!]
    let mut state = make_terapagos_stellar_state();
    set_skeledirge_defender(&mut state, false);

    let max_dmg = s1_max_damage(&state, Choices::TERASTARSTORM);
    assert!(
        (max_dmg - 256).abs() <= 2,
        "Expected max roll ~256 (±2 HP) vs Ghost defender (not immune!), got {}",
        max_dmg
    );

    let (avg_dmg, _) = s1_avg_damage_and_instructions(&mut state, Choices::TERASTARSTORM, false);
    assert!(
        (avg_dmg - 236).abs() <= 2,
        "Expected avg roll ~236 (±2 HP) vs Ghost defender, got {}",
        avg_dmg
    );
}

#[test]
fn test_terapagos_stellar_tera_starstorm_neutral_vs_un_tera_rock_and_steel() {
    // Official Gen 9 Showdown / @smogon/calc:
    // 252+ SpA Terapagos-Stellar (Stellar) Tera Starstorm vs. 252 HP / 252+ SpD Garganacl (Rock):
    // 133 - 157 (avg 144.8) [1x neutral, NOT 0.5x resisted!]
    let mut state = make_terapagos_stellar_state();
    set_garganacl_defender(&mut state, false);

    let max_dmg = s1_max_damage(&state, Choices::TERASTARSTORM);
    assert!(
        (max_dmg - 157).abs() <= 2,
        "Expected max roll ~157 (±2 HP) vs Rock defender (not resisted!), got {}",
        max_dmg
    );

    let (avg_dmg, _) = s1_avg_damage_and_instructions(&mut state, Choices::TERASTARSTORM, false);
    assert!(
        (avg_dmg - 145).abs() <= 2,
        "Expected avg roll ~145 (±2 HP) vs Rock defender, got {}",
        avg_dmg
    );

    // Same stats as Steel-type defender should also take identical 1x neutral damage
    state.side_two.get_active().types = (PokemonType::STEEL, PokemonType::TYPELESS);
    let steel_max = s1_max_damage(&state, Choices::TERASTARSTORM);
    assert_eq!(
        max_dmg, steel_max,
        "Stellar Tera Starstorm should deal identical neutral damage to Steel and Rock"
    );
}

#[test]
fn test_terapagos_stellar_tera_starstorm_becomes_physical_when_boosted_atk_gt_spa() {
    // Official Gen 9 Showdown:
    // 252+ Atk (339 Atk, 266 SpA) Terapagos-Stellar Tera Starstorm vs. 252 HP / 4 Def Garganacl (297 Def, 306 SpD):
    // 119 - 140 (avg 129.2) [Physical!]
    let mut state = make_terapagos_stellar_state();
    state.side_one.get_active().attack = 339;
    state.side_one.get_active().special_attack = 266;
    set_garganacl_defender(&mut state, false);

    let max_dmg = s1_max_damage(&state, Choices::TERASTARSTORM);
    assert!(
        (max_dmg - 140).abs() <= 2,
        "Expected Physical max roll ~140 (±2 HP), got {}",
        max_dmg
    );

    let (avg_dmg, _) = s1_avg_damage_and_instructions(&mut state, Choices::TERASTARSTORM, false);
    assert!(
        (avg_dmg - 129).abs() <= 2,
        "Expected Physical avg roll ~129 (±2 HP), got {}",
        avg_dmg
    );

    // Also verify boosted Attack > boosted Special Attack switches to Physical even if raw Atk < raw SpA
    let mut boosted = make_terapagos_stellar_state();
    // Raw Atk 221 < Raw SpA 394, but at +2 Atk -> 442 > 394 SpA!
    boosted.side_one.attack_boost = 2;
    set_garganacl_defender(&mut boosted, false);
    // Give defender wildly different Def vs SpD so Physical vs Special is unmistakable
    boosted.side_two.get_active().defense = 100;
    boosted.side_two.get_active().special_defense = 500;
    boosted.side_two.get_active().ability = Abilities::NONE;

    let dmg_boosted_atk = s1_max_damage(&boosted, Choices::TERASTARSTORM);
    boosted.side_one.attack_boost = 0; // Now 221 Atk < 394 SpA -> Special into 500 SpD
    let dmg_unboosted_spa = s1_max_damage(&boosted, Choices::TERASTARSTORM);
    assert!(
        dmg_boosted_atk > dmg_unboosted_spa * 3,
        "Expected +2 Atk Stellar Tera Starstorm ({}) to hit 100 Def physically >> Special into 500 SpD ({})",
        dmg_boosted_atk,
        dmg_unboosted_spa
    );
}

#[test]
fn test_terapagos_un_tera_tera_starstorm_stays_normal_special() {
    // Official Gen 9 Showdown / @smogon/calc:
    // Un-Terastallized Terapagos-Terastal (339 SpA, Normal-type):
    // - vs un-Tera Garganacl (Rock, 306 SpD): 72 - 84 (avg 77.6) [0.5x resisted, 1.5x Normal STAB]
    // - vs un-Tera Skeledirge (Fire/Ghost): 0 [Normal immune vs Ghost]
    // - vs Tera Fairy Skeledirge (188 SpD): 232 - 274 (avg 253.0) [1.0x neutral, 1.5x Normal STAB]
    let mut state = make_terapagos_terastal_state();
    set_garganacl_defender(&mut state, false);
    let vs_rock = s1_max_damage(&state, Choices::TERASTARSTORM);
    assert!(
        (vs_rock - 84).abs() <= 2,
        "Expected un-Tera Normal max roll ~84 (±2 HP) vs Rock, got {}",
        vs_rock
    );

    set_skeledirge_defender(&mut state, false);
    let vs_ghost = s1_max_damage(&state, Choices::TERASTARSTORM);
    assert_eq!(
        vs_ghost, 0,
        "Un-Tera Tera Starstorm must remain Normal-type and deal 0 to Ghost"
    );

    set_skeledirge_defender(&mut state, true);
    let vs_tera_fairy = s1_max_damage(&state, Choices::TERASTARSTORM);
    assert!(
        (vs_tera_fairy - 274).abs() <= 2,
        "Expected un-Tera Normal max roll ~274 (±2 HP) vs Tera Fairy Skeledirge, got {}",
        vs_tera_fairy
    );

    // Even when Atk > SpA, un-Terastallized Tera Starstorm MUST remain Special!
    let mut phys_un_tera = make_terapagos_terastal_state();
    phys_un_tera.side_one.get_active().attack = 400;
    phys_un_tera.side_one.get_active().special_attack = 100;
    set_garganacl_defender(&mut phys_un_tera, false);
    phys_un_tera.side_two.get_active().defense = 100;
    phys_un_tera.side_two.get_active().special_defense = 400;
    let dmg_un_tera = s1_max_damage(&phys_un_tera, Choices::TERASTARSTORM);
    // Special 100 SpA vs 400 SpD Normal 0.5x Rock 1.5x STAB => ~17 max, whereas Physical 400 vs 100 would be >200
    assert!(
        dmg_un_tera < 30,
        "Un-Tera Tera Starstorm must stay Special even if Atk > SpA, got {}",
        dmg_un_tera
    );
}

#[test]
#[cfg(feature = "terastallization")]
fn test_move_tera_stellar_activates_tera_starstorm_same_turn() {
    // When Terapagos Terastallizes Stellar on the same turn it clicks Tera Starstorm (MoveTera),
    // it must immediately deal Stellar damage (2x vs Terastallized defender) without stat drops.
    let mut state = make_terapagos_stellar_state();
    state.side_one.get_active().terastallized = false; // Not yet Tera'd before choosing MoveTera
    set_skeledirge_defender(&mut state, true);

    let (avg_dmg, instructions) =
        s1_avg_damage_and_instructions(&mut state, Choices::TERASTARSTORM, true);
    assert!(
        (avg_dmg - 472).abs() <= 2,
        "MoveTera Stellar Tera Starstorm should deal ~472 avg damage vs Tera Fairy Skeledirge, got {}",
        avg_dmg
    );
    assert!(
        !instructions.iter().any(
            |ins| matches!(ins, Instruction::Boost(b) if b.side_ref == SideReference::SideOne)
        ),
        "MoveTera Stellar Tera Starstorm must not drop attacker stats"
    );
}

#[test]
#[cfg(feature = "terastallization")]
fn test_stellar_type_effectiveness_modifier_and_super_effective_triggers() {
    use poke_engine::engine::damage_calc::type_effectiveness_modifier;
    use poke_engine::engine::items::Items;

    let mut state = make_terapagos_stellar_state();
    set_skeledirge_defender(&mut state, true);
    assert_eq!(
        type_effectiveness_modifier(&PokemonType::STELLAR, state.side_two.get_active_immutable()),
        2.0,
        "Stellar must be 2.0x effective vs Terastallized defender"
    );

    // Terastallized Stellar defender keeps base types (Normal -> weak to Fighting, immune to Ghost)
    assert_eq!(
        type_effectiveness_modifier(
            &PokemonType::FIGHTING,
            state.side_one.get_active_immutable()
        ),
        2.0,
        "Stellar Terastallized Normal defender must remain weak to Fighting"
    );
    assert_eq!(
        type_effectiveness_modifier(&PokemonType::GHOST, state.side_one.get_active_immutable()),
        0.0,
        "Stellar Terastallized Normal defender must remain immune to Ghost"
    );

    // Prism Armor / Expert Belt should recognize Stellar vs Terastallized as super-effective
    let base_max = s1_max_damage(&state, Choices::TERASTARSTORM);
    state.side_one.get_active().item = Items::EXPERTBELT;
    let ebelt_max = s1_max_damage(&state, Choices::TERASTARSTORM);
    assert!(
        ebelt_max > base_max,
        "Expert Belt should boost Stellar Tera Starstorm vs Terastallized defender ({} vs {})",
        ebelt_max,
        base_max
    );
}

#[test]
fn test_terapagos_terastal_move_tera_recalculates_stellar_stats_and_reverses() {
    use poke_engine::state::PokemonNature;

    let mut state = State::default();
    let p1 = state.side_one.get_active();
    p1.id = PokemonName::TERAPAGOSTERASTAL;
    p1.level = 100;
    p1.types = (PokemonType::NORMAL, PokemonType::TYPELESS);
    p1.base_types = (PokemonType::NORMAL, PokemonType::TYPELESS);
    p1.nature = PokemonNature::IMPISH;
    p1.evs = (252, 0, 252, 0, 0, 4);
    let base_stats = p1.calculate_stats_from_base_stats();
    p1.maxhp = base_stats.0;
    p1.hp = base_stats.0;
    p1.attack = base_stats.1;
    p1.defense = base_stats.2;
    p1.special_attack = base_stats.3;
    p1.special_defense = base_stats.4;
    p1.speed = base_stats.5;
    p1.ability = Abilities::TERASHELL;
    p1.base_ability = Abilities::TERASHELL;
    p1.tera_type = PokemonType::STELLAR;
    p1.terastallized = false;
    p1.moves[&PokemonMoveIndex::M0].id = Choices::TERASTARSTORM;
    p1.moves[&PokemonMoveIndex::M0].choice = MOVES.get(&Choices::TERASTARSTORM).unwrap().clone();
    p1.moves[&PokemonMoveIndex::M0].pp = 16;
    p1.moves[&PokemonMoveIndex::M0].disabled = false;

    // Pre-Tera Impish Terapagos-Terastal has Atk (226) > SpA (221) and maxhp 394.
    assert_eq!(p1.maxhp, 394);
    assert!(p1.attack > p1.special_attack);

    let orig_id = p1.id;
    let orig_hp = p1.hp;
    let orig_maxhp = p1.maxhp;
    let orig_atk = p1.attack;
    let orig_spa = p1.special_attack;
    let orig_ability = p1.ability;
    let orig_tera = p1.terastallized;

    set_skeledirge_defender(&mut state, true);
    state.side_two.get_active().hp = 267;
    state.side_two.get_active().moves[&PokemonMoveIndex::M0].id = Choices::SPLASH;
    state.side_two.get_active().moves[&PokemonMoveIndex::M0].choice =
        MOVES.get(&Choices::SPLASH).unwrap().clone();
    state.side_two.get_active().moves[&PokemonMoveIndex::M0].pp = 40;
    state.side_two.get_active().moves[&PokemonMoveIndex::M0].disabled = false;

    let mut ins_list = generate_instructions_from_move_pair(
        &mut state,
        &MoveChoice::MoveTera(PokemonMoveIndex::M0),
        &MoveChoice::Move(PokemonMoveIndex::M0),
        false,
    );
    let ins = ins_list.pop().expect("expected instructions");
    let dmg_to_dirge: i16 = ins
        .instruction_list
        .iter()
        .filter_map(|i| match i {
            Instruction::Damage(d) if d.side_ref == SideReference::SideTwo => Some(d.damage_amount),
            _ => None,
        })
        .sum();
    // Must hit Specially (Stellar SpA 266 > Atk 246) and KO 267 HP Tera Fairy Skeledirge.
    assert!(
        dmg_to_dirge >= 267,
        "Expected Impish Terapagos-Terastal MoveTera Tera Starstorm to hit Specially and OHKO 267 HP Tera Fairy Skeledirge, got dmg={}",
        dmg_to_dirge
    );

    // Apply then reverse to verify exact reversibility.
    state.apply_instructions(&ins.instruction_list);
    {
        let a = state.side_one.get_active_immutable();
        assert_eq!(a.id, PokemonName::TERAPAGOSSTELLAR);
        assert_eq!(a.maxhp, orig_maxhp + 130);
        assert_eq!(a.hp, orig_hp + 130);
        assert!(
            a.special_attack > a.attack,
            "Expected Stellar SpA ({}) > Atk ({})",
            a.special_attack,
            a.attack
        );
        assert_eq!(a.ability, Abilities::TERAFORMZERO);
        assert!(a.terastallized);
    }

    state.reverse_instructions(&ins.instruction_list);
    {
        let a = state.side_one.get_active_immutable();
        assert_eq!(a.id, orig_id);
        assert_eq!(a.hp, orig_hp);
        assert_eq!(a.maxhp, orig_maxhp);
        assert_eq!(a.attack, orig_atk);
        assert_eq!(a.special_attack, orig_spa);
        assert_eq!(a.ability, orig_ability);
        assert_eq!(a.terastallized, orig_tera);
    }
}
