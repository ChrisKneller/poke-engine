#[cfg(feature = "gen9")]
use poke_engine::choices::Choices;
#[cfg(feature = "gen9")]
use poke_engine::engine::abilities::Abilities;
#[cfg(feature = "gen9")]
use poke_engine::engine::evaluate::evaluate;
#[cfg(feature = "gen9")]
use poke_engine::engine::generate_instructions::generate_instructions_from_move_pair;
#[cfg(feature = "gen9")]
use poke_engine::engine::items::Items;
#[cfg(feature = "gen9")]
use poke_engine::engine::state::{MoveChoice, PokemonVolatileStatus, Weather};
#[cfg(feature = "gen9")]
use poke_engine::instruction::{
    ApplyVolatileStatusInstruction, BoostInstruction, DamageInstruction, HealInstruction,
    Instruction, StateInstructions,
};
#[cfg(feature = "gen9")]
use poke_engine::state::{PokemonIndex, PokemonMoveIndex, SideReference, State};
#[cfg(feature = "terastallization")]
use poke_engine::state::PokemonType;

#[cfg(feature = "gen9")]
fn run_moves(state: &mut State, m1: Choices, m2: Choices) -> Vec<StateInstructions> {
    let serialized_before = state.serialize();
    state
        .side_one
        .get_active()
        .replace_move(PokemonMoveIndex::M0, m1);
    state
        .side_two
        .get_active()
        .replace_move(PokemonMoveIndex::M0, m2);
    let serialized_after_setup = state.serialize();
    let _ = serialized_before;

    let instructions = generate_instructions_from_move_pair(
        state,
        &MoveChoice::Move(PokemonMoveIndex::M0),
        &MoveChoice::Move(PokemonMoveIndex::M0),
        false,
    );
    assert_eq!(
        serialized_after_setup,
        state.serialize(),
        "generate_instructions_from_move_pair must leave state unchanged"
    );
    instructions
}

// ============================================================================
// 1. COVERTCLOAK + TORCHSONG + SALTCURE tests
// ============================================================================

#[test]
#[cfg(feature = "gen9")]
fn test_covertcloak_allows_torchsong_self_spa_boost() {
    let mut state = State::default();
    state.side_one.get_active().speed = 100;
    state.side_two.get_active().speed = 50;
    state.side_two.get_active().hp = 400;
    state.side_two.get_active().maxhp = 400;
    state.side_two.get_active().item = Items::COVERTCLOAK;

    let instructions = run_moves(&mut state, Choices::TORCHSONG, Choices::SPLASH);
    assert_eq!(instructions.len(), 1);
    assert!(
        instructions[0]
            .instruction_list
            .contains(&Instruction::Boost(BoostInstruction {
                side_ref: SideReference::SideOne,
                stat: poke_engine::state::PokemonBoostableStat::SpecialAttack,
                amount: 1,
            })),
        "Covert Cloak must NOT suppress user-targeting Torch Song +1 SpA boost; got {:?}",
        instructions[0]
    );
}

#[test]
#[cfg(feature = "gen9")]
fn test_covertcloak_allows_other_user_targeting_secondaries() {
    for mv in [Choices::RAPIDSPIN, Choices::FLAMECHARGE, Choices::TRAILBLAZE] {
        let mut state = State::default();
        state.side_one.get_active().speed = 100;
        state.side_two.get_active().speed = 50;
        state.side_two.get_active().hp = 400;
        state.side_two.get_active().maxhp = 400;
        state.side_two.get_active().item = Items::COVERTCLOAK;

        let instructions = run_moves(&mut state, mv, Choices::SPLASH);
        assert_eq!(instructions.len(), 1);
        assert!(
            instructions[0]
                .instruction_list
                .contains(&Instruction::Boost(BoostInstruction {
                    side_ref: SideReference::SideOne,
                    stat: poke_engine::state::PokemonBoostableStat::Speed,
                    amount: 1,
                })),
            "Covert Cloak must NOT suppress {:?} self +1 Speed boost; got {:?}",
            mv,
            instructions[0]
        );
    }
}

#[test]
#[cfg(feature = "gen9")]
fn test_covertcloak_allows_lifeorb_recoil_and_defender_stamina() {
    let mut state = State::default();
    state.side_one.get_active().speed = 100;
    state.side_one.get_active().hp = 200;
    state.side_one.get_active().maxhp = 200;
    state.side_one.get_active().item = Items::LIFEORB;
    state.side_two.get_active().speed = 50;
    state.side_two.get_active().hp = 400;
    state.side_two.get_active().maxhp = 400;
    state.side_two.get_active().item = Items::COVERTCLOAK;
    state.side_two.get_active().ability = Abilities::STAMINA;

    let instructions = run_moves(&mut state, Choices::IRONHEAD, Choices::SPLASH);
    assert_eq!(instructions.len(), 1);

    // Flinch (opponent-targeting secondary) MUST be blocked
    assert!(
        !instructions[0]
            .instruction_list
            .iter()
            .any(|ins| matches!(
                ins,
                Instruction::ApplyVolatileStatus(ApplyVolatileStatusInstruction {
                    volatile_status: PokemonVolatileStatus::FLINCH,
                    ..
                })
            )),
        "Covert Cloak must block Iron Head flinch"
    );

    // Life Orb recoil (user-targeting negative Heal) MUST still apply
    assert!(
        instructions[0]
            .instruction_list
            .contains(&Instruction::Heal(HealInstruction {
                side_ref: SideReference::SideOne,
                heal_amount: -20,
            })),
        "Covert Cloak must NOT suppress attacker Life Orb recoil; got {:?}",
        instructions[0]
    );

    // Defender's own Stamina (+1 Def) MUST still trigger
    assert!(
        instructions[0]
            .instruction_list
            .contains(&Instruction::Boost(BoostInstruction {
                side_ref: SideReference::SideTwo,
                stat: poke_engine::state::PokemonBoostableStat::Defense,
                amount: 1,
            })),
        "Covert Cloak must NOT suppress defender's own Stamina boost; got {:?}",
        instructions[0]
    );
}

#[test]
#[cfg(feature = "gen9")]
fn test_saltcure_applies_normally_and_is_blocked_by_covertcloak() {
    // Normal target: Salt Cure applies volatile status
    let mut normal_state = State::default();
    normal_state.side_one.get_active().speed = 100;
    normal_state.side_two.get_active().speed = 50;
    normal_state.side_two.get_active().hp = 400;
    normal_state.side_two.get_active().maxhp = 400;

    let normal_ins = run_moves(&mut normal_state, Choices::SALTCURE, Choices::SPLASH);
    assert_eq!(normal_ins.len(), 1);
    assert!(
        normal_ins[0]
            .instruction_list
            .contains(&Instruction::ApplyVolatileStatus(
                ApplyVolatileStatusInstruction {
                    side_ref: SideReference::SideTwo,
                    volatile_status: PokemonVolatileStatus::SALTCURE,
                }
            )),
        "Salt Cure should apply SALTCURE volatile against normal target; got {:?}",
        normal_ins[0]
    );

    // Covert Cloak target: Salt Cure deals damage but does NOT apply SALTCURE
    let mut cloak_state = State::default();
    cloak_state.side_one.get_active().speed = 100;
    cloak_state.side_two.get_active().speed = 50;
    cloak_state.side_two.get_active().hp = 400;
    cloak_state.side_two.get_active().maxhp = 400;
    cloak_state.side_two.get_active().item = Items::COVERTCLOAK;

    let cloak_ins = run_moves(&mut cloak_state, Choices::SALTCURE, Choices::SPLASH);
    assert_eq!(cloak_ins.len(), 1);
    assert!(
        !cloak_ins[0]
            .instruction_list
            .contains(&Instruction::ApplyVolatileStatus(
                ApplyVolatileStatusInstruction {
                    side_ref: SideReference::SideTwo,
                    volatile_status: PokemonVolatileStatus::SALTCURE,
                }
            )),
        "Covert Cloak MUST block Salt Cure volatile; got {:?}",
        cloak_ins[0]
    );
}

#[test]
#[cfg(feature = "gen9")]
fn test_saltcure_blocked_by_substitute_surviving_and_breaking() {
    // Case A: Substitute survives Salt Cure
    let mut sub_survives = State::default();
    sub_survives.side_one.get_active().speed = 100;
    sub_survives.side_two.get_active().speed = 50;
    sub_survives.side_two.get_active().hp = 400;
    sub_survives.side_two.get_active().maxhp = 400;
    sub_survives
        .side_two
        .volatile_statuses
        .insert(PokemonVolatileStatus::SUBSTITUTE);
    sub_survives.side_two.substitute_health = 100;

    let ins_survives = run_moves(&mut sub_survives, Choices::SALTCURE, Choices::SPLASH);
    assert_eq!(ins_survives.len(), 1);
    assert!(
        !ins_survives[0]
            .instruction_list
            .contains(&Instruction::ApplyVolatileStatus(
                ApplyVolatileStatusInstruction {
                    side_ref: SideReference::SideTwo,
                    volatile_status: PokemonVolatileStatus::SALTCURE,
                }
            )),
        "Salt Cure MUST NOT apply when hitting a surviving Substitute; got {:?}",
        ins_survives[0]
    );

    // Case B: Salt Cure breaks the Substitute (hit_sub == true even though sub is removed)
    let mut sub_breaks = State::default();
    sub_breaks.side_one.get_active().speed = 100;
    sub_breaks.side_two.get_active().speed = 50;
    sub_breaks.side_two.get_active().hp = 400;
    sub_breaks.side_two.get_active().maxhp = 400;
    sub_breaks
        .side_two
        .volatile_statuses
        .insert(PokemonVolatileStatus::SUBSTITUTE);
    sub_breaks.side_two.substitute_health = 1;

    let ins_breaks = run_moves(&mut sub_breaks, Choices::SALTCURE, Choices::SPLASH);
    assert_eq!(ins_breaks.len(), 1);
    assert!(
        !ins_breaks[0]
            .instruction_list
            .contains(&Instruction::ApplyVolatileStatus(
                ApplyVolatileStatusInstruction {
                    side_ref: SideReference::SideTwo,
                    volatile_status: PokemonVolatileStatus::SALTCURE,
                }
            )),
        "Salt Cure MUST NOT apply even when breaking a Substitute; got {:?}",
        ins_breaks[0]
    );

    // Direct check on volatile_status_can_be_applied
    assert!(
        !sub_survives
            .side_two
            .get_active_immutable()
            .volatile_status_can_be_applied(
                &PokemonVolatileStatus::SALTCURE,
                &sub_survives.side_two.volatile_statuses,
                true,
            ),
        "volatile_status_can_be_applied should reject SALTCURE behind Substitute"
    );
}

#[test]
#[cfg(feature = "gen9")]
fn test_saltcure_blocked_by_shielddust() {
    let mut state = State::default();
    state.side_one.get_active().speed = 100;
    state.side_two.get_active().speed = 50;
    state.side_two.get_active().hp = 400;
    state.side_two.get_active().maxhp = 400;
    state.side_two.get_active().ability = Abilities::SHIELDDUST;

    let ins = run_moves(&mut state, Choices::SALTCURE, Choices::SPLASH);
    assert_eq!(ins.len(), 1);
    assert!(
        !ins[0]
            .instruction_list
            .contains(&Instruction::ApplyVolatileStatus(
                ApplyVolatileStatusInstruction {
                    side_ref: SideReference::SideTwo,
                    volatile_status: PokemonVolatileStatus::SALTCURE,
                }
            )),
        "Shield Dust MUST block Salt Cure volatile; got {:?}",
        ins[0]
    );
}

// ============================================================================
// 2. STELLAR Tera has_type() + BLACKSLUDGE / SOLARPOWER clamp bugs
// ============================================================================

#[test]
#[cfg(feature = "terastallization")]
fn test_stellar_tera_preserves_original_types_in_has_type_and_grounded() {
    let mut state = State::default();
    let pkmn = state.side_one.get_active();
    pkmn.types = (PokemonType::FIRE, PokemonType::FLYING);
    pkmn.tera_type = PokemonType::STELLAR;
    pkmn.terastallized = true;

    assert!(pkmn.has_type(&PokemonType::FIRE));
    assert!(pkmn.has_type(&PokemonType::FLYING));
    assert!(!pkmn.has_type(&PokemonType::STELLAR));
    assert!(!pkmn.is_grounded());

    // Non-Stellar Tera still replaces defensive types
    pkmn.tera_type = PokemonType::WATER;
    assert!(pkmn.has_type(&PokemonType::WATER));
    assert!(!pkmn.has_type(&PokemonType::FIRE));
    assert!(!pkmn.has_type(&PokemonType::FLYING));
    assert!(pkmn.is_grounded());
}

#[test]
#[cfg(feature = "terastallization")]
fn test_stellar_tera_preserves_status_immunities_and_saltcure_and_blacksludge() {
    // Stellar-Tera Fire remains immune to Will-O-Wisp
    let mut burn_state = State::default();
    burn_state.side_one.get_active().speed = 100;
    burn_state.side_two.get_active().speed = 50;
    burn_state.side_two.get_active().types = (PokemonType::FIRE, PokemonType::TYPELESS);
    burn_state.side_two.get_active().tera_type = PokemonType::STELLAR;
    burn_state.side_two.get_active().terastallized = true;

    let burn_ins = run_moves(&mut burn_state, Choices::WILLOWISP, Choices::SPLASH);
    for branch in &burn_ins {
        assert!(
            !branch
                .instruction_list
                .iter()
                .any(|i| matches!(i, Instruction::ChangeStatus(_))),
            "Stellar-Tera Fire type must stay immune to Burn; got {:?}",
            branch
        );
    }

    // Stellar-Tera Steel still takes 1/4 Salt Cure residual (25 out of 100 HP)
    let mut sc_state = State::default();
    sc_state.side_two.get_active().types = (PokemonType::STEEL, PokemonType::TYPELESS);
    sc_state.side_two.get_active().tera_type = PokemonType::STELLAR;
    sc_state.side_two.get_active().terastallized = true;
    sc_state
        .side_two
        .volatile_statuses
        .insert(PokemonVolatileStatus::SALTCURE);

    let sc_ins = run_moves(&mut sc_state, Choices::SPLASH, Choices::SPLASH);
    assert_eq!(sc_ins.len(), 1);
    assert!(
        sc_ins[0]
            .instruction_list
            .contains(&Instruction::Damage(DamageInstruction {
                side_ref: SideReference::SideTwo,
                damage_amount: 25,
            })),
        "Stellar-Tera Steel must still take 1/4 Salt Cure damage (25); got {:?}",
        sc_ins[0]
    );

    // Stellar-Tera Poison still heals from Black Sludge
    let mut sludge_state = State::default();
    sludge_state.side_one.get_active().types = (PokemonType::POISON, PokemonType::TYPELESS);
    sludge_state.side_one.get_active().tera_type = PokemonType::STELLAR;
    sludge_state.side_one.get_active().terastallized = true;
    sludge_state.side_one.get_active().item = Items::BLACKSLUDGE;
    sludge_state.side_one.get_active().hp = 50;

    let sludge_ins = run_moves(&mut sludge_state, Choices::SPLASH, Choices::SPLASH);
    assert_eq!(sludge_ins.len(), 1);
    assert!(
        sludge_ins[0]
            .instruction_list
            .iter()
            .any(|i| matches!(i, Instruction::Heal(_))),
        "Stellar-Tera Poison must heal from Black Sludge; got {:?}",
        sludge_ins[0]
    );
}

#[test]
#[cfg(feature = "gen9")]
fn test_solarpower_damage_at_full_hp_and_low_hp_clamp() {
    // Full HP (100/100) in Sun must take 12 damage (NOT 0!)
    let mut full_hp = State::default();
    full_hp.weather.weather_type = Weather::SUN;
    full_hp.side_two.get_active().ability = Abilities::SOLARPOWER;
    full_hp.side_two.get_active().hp = 100;
    full_hp.side_two.get_active().maxhp = 100;

    let full_ins = run_moves(&mut full_hp, Choices::SPLASH, Choices::SPLASH);
    assert_eq!(full_ins.len(), 1);
    assert!(
        full_ins[0]
            .instruction_list
            .contains(&Instruction::Damage(DamageInstruction {
                side_ref: SideReference::SideTwo,
                damage_amount: 12,
            })),
        "Solar Power must deal 1/8 maxhp (12) at full HP; got {:?}",
        full_ins[0]
    );

    // Low HP (5/100) in Sun must clamp damage to 5 (NOT 12 / negative HP!)
    let mut low_hp = State::default();
    low_hp.weather.weather_type = Weather::SUN;
    low_hp.side_two.get_active().ability = Abilities::SOLARPOWER;
    low_hp.side_two.get_active().hp = 5;
    low_hp.side_two.get_active().maxhp = 100;

    let low_ins = run_moves(&mut low_hp, Choices::SPLASH, Choices::SPLASH);
    assert_eq!(low_ins.len(), 1);
    assert!(
        low_ins[0]
            .instruction_list
            .contains(&Instruction::Damage(DamageInstruction {
                side_ref: SideReference::SideTwo,
                damage_amount: 5,
            })),
        "Solar Power must clamp damage to remaining HP (5); got {:?}",
        low_ins[0]
    );
}

#[test]
#[cfg(feature = "gen9")]
fn test_blacksludge_damage_at_full_hp_and_low_hp_clamp() {
    // Non-Poison at full HP (100/100) must take damage (NOT 0!)
    let mut full_hp = State::default();
    full_hp.side_one.get_active().item = Items::BLACKSLUDGE;
    full_hp.side_one.get_active().hp = 100;
    full_hp.side_one.get_active().maxhp = 100;

    let full_ins = run_moves(&mut full_hp, Choices::SPLASH, Choices::SPLASH);
    assert_eq!(full_ins.len(), 1);
    assert!(
        full_ins[0]
            .instruction_list
            .contains(&Instruction::Damage(DamageInstruction {
                side_ref: SideReference::SideOne,
                damage_amount: 6,
            })),
        "Black Sludge must damage non-Poison at full HP; got {:?}",
        full_ins[0]
    );

    // Non-Poison at low HP (3/100) must clamp damage to 3 (NOT 6 / negative HP!)
    let mut low_hp = State::default();
    low_hp.side_one.get_active().item = Items::BLACKSLUDGE;
    low_hp.side_one.get_active().hp = 3;
    low_hp.side_one.get_active().maxhp = 100;

    let low_ins = run_moves(&mut low_hp, Choices::SPLASH, Choices::SPLASH);
    assert_eq!(low_ins.len(), 1);
    assert!(
        low_ins[0]
            .instruction_list
            .contains(&Instruction::Damage(DamageInstruction {
                side_ref: SideReference::SideOne,
                damage_amount: 3,
            })),
        "Black Sludge must clamp damage to remaining HP (3); got {:?}",
        low_ins[0]
    );
}

// ============================================================================
// 3. INTREPIDSWORD / DAUNTLESSSHIELD once-per-battle in Gen 9 + wire format
// ============================================================================

#[test]
#[cfg(feature = "gen9")]
fn test_intrepidsword_activates_only_once_per_battle_in_gen9() {
    let mut state = State::default();
    state
        .side_two
        .get_active()
        .replace_move(PokemonMoveIndex::M0, Choices::SPLASH);
    state.side_one.pokemon[PokemonIndex::P1].ability = Abilities::INTREPIDSWORD;
    state.side_one.pokemon[PokemonIndex::P1].base_ability = Abilities::INTREPIDSWORD;
    let initial_serialized = state.serialize();

    // Turn 1: Switch in P1 (Intrepid Sword triggers: +1 Atk)
    let t1 = generate_instructions_from_move_pair(
        &mut state,
        &MoveChoice::Switch(PokemonIndex::P1),
        &MoveChoice::Move(PokemonMoveIndex::M0),
        false,
    );
    assert_eq!(t1.len(), 1);
    state.apply_instructions(&t1[0].instruction_list);
    assert_eq!(state.side_one.active_index, PokemonIndex::P1);
    assert_eq!(
        state.side_one.attack_boost, 1,
        "First switch-in should grant +1 Attack"
    );

    // Turn 2: Switch back to P0 (clears boost)
    let t2 = generate_instructions_from_move_pair(
        &mut state,
        &MoveChoice::Switch(PokemonIndex::P0),
        &MoveChoice::Move(PokemonMoveIndex::M0),
        false,
    );
    assert_eq!(t2.len(), 1);
    state.apply_instructions(&t2[0].instruction_list);
    assert_eq!(state.side_one.active_index, PokemonIndex::P0);
    assert_eq!(state.side_one.attack_boost, 0);

    // Turn 3: Re-enter P1 (Intrepid Sword must NOT trigger a second time in Gen 9!)
    let t3 = generate_instructions_from_move_pair(
        &mut state,
        &MoveChoice::Switch(PokemonIndex::P1),
        &MoveChoice::Move(PokemonMoveIndex::M0),
        false,
    );
    assert_eq!(t3.len(), 1);
    state.apply_instructions(&t3[0].instruction_list);
    assert_eq!(state.side_one.active_index, PokemonIndex::P1);
    assert_eq!(
        state.side_one.attack_boost, 0,
        "Second switch-in in Gen 9 MUST NOT grant Intrepid Sword boost again"
    );

    // Reverse all 3 turns and verify clean MCTS rollback
    state.reverse_instructions(&t3[0].instruction_list);
    state.reverse_instructions(&t2[0].instruction_list);
    state.reverse_instructions(&t1[0].instruction_list);
    assert_eq!(state.serialize(), initial_serialized);

    // After full rollback, switching in P1 again must trigger Intrepid Sword cleanly
    let t1_again = generate_instructions_from_move_pair(
        &mut state,
        &MoveChoice::Switch(PokemonIndex::P1),
        &MoveChoice::Move(PokemonMoveIndex::M0),
        false,
    );
    state.apply_instructions(&t1_again[0].instruction_list);
    assert_eq!(
        state.side_one.attack_boost, 1,
        "After reversing tree instructions, Intrepid Sword must be available again"
    );
}

#[test]
#[cfg(feature = "gen9")]
fn test_dauntlessshield_activates_only_once_per_battle_in_gen9() {
    let mut state = State::default();
    state
        .side_two
        .get_active()
        .replace_move(PokemonMoveIndex::M0, Choices::SPLASH);
    state.side_one.pokemon[PokemonIndex::P1].ability = Abilities::DAUNTLESSSHIELD;
    state.side_one.pokemon[PokemonIndex::P1].base_ability = Abilities::DAUNTLESSSHIELD;
    let initial_serialized = state.serialize();

    let t1 = generate_instructions_from_move_pair(
        &mut state,
        &MoveChoice::Switch(PokemonIndex::P1),
        &MoveChoice::Move(PokemonMoveIndex::M0),
        false,
    );
    state.apply_instructions(&t1[0].instruction_list);
    assert_eq!(state.side_one.defense_boost, 1);

    let t2 = generate_instructions_from_move_pair(
        &mut state,
        &MoveChoice::Switch(PokemonIndex::P0),
        &MoveChoice::Move(PokemonMoveIndex::M0),
        false,
    );
    state.apply_instructions(&t2[0].instruction_list);
    assert_eq!(state.side_one.defense_boost, 0);

    let t3 = generate_instructions_from_move_pair(
        &mut state,
        &MoveChoice::Switch(PokemonIndex::P1),
        &MoveChoice::Move(PokemonMoveIndex::M0),
        false,
    );
    state.apply_instructions(&t3[0].instruction_list);
    assert_eq!(
        state.side_one.defense_boost, 0,
        "Second switch-in in Gen 9 MUST NOT grant Dauntless Shield boost again"
    );

    state.reverse_instructions(&t3[0].instruction_list);
    state.reverse_instructions(&t2[0].instruction_list);
    state.reverse_instructions(&t1[0].instruction_list);
    assert_eq!(state.serialize(), initial_serialized);
}

#[test]
#[cfg(feature = "gen9")]
fn test_preseeded_once_per_battle_ability_used_blocks_first_switch_boost() {
    let mut state = State::default();
    state
        .side_two
        .get_active()
        .replace_move(PokemonMoveIndex::M0, Choices::SPLASH);

    // P1: Zacian-Crowned whose Intrepid Sword was already spent earlier in battle
    state.side_one.pokemon[PokemonIndex::P1].ability = Abilities::INTREPIDSWORD;
    state.side_one.pokemon[PokemonIndex::P1].base_ability = Abilities::INTREPIDSWORD;
    state.side_one.pokemon[PokemonIndex::P1].once_per_battle_ability_used = true;

    // P2: Zamazenta-Crowned whose Dauntless Shield was already spent earlier in battle
    state.side_one.pokemon[PokemonIndex::P2].ability = Abilities::DAUNTLESSSHIELD;
    state.side_one.pokemon[PokemonIndex::P2].base_ability = Abilities::DAUNTLESSSHIELD;
    state.side_one.pokemon[PokemonIndex::P2].once_per_battle_ability_used = true;

    // P3: Fresh Zacian-Crowned whose Intrepid Sword has NOT been spent yet
    state.side_one.pokemon[PokemonIndex::P3].ability = Abilities::INTREPIDSWORD;
    state.side_one.pokemon[PokemonIndex::P3].base_ability = Abilities::INTREPIDSWORD;
    state.side_one.pokemon[PokemonIndex::P3].once_per_battle_ability_used = false;

    let initial_serialized = state.serialize();

    // Switching in pre-spent Intrepid Sword MUST NOT grant +1 Atk
    let t1 = generate_instructions_from_move_pair(
        &mut state,
        &MoveChoice::Switch(PokemonIndex::P1),
        &MoveChoice::Move(PokemonMoveIndex::M0),
        false,
    );
    state.apply_instructions(&t1[0].instruction_list);
    assert_eq!(state.side_one.attack_boost, 0);
    assert!(state.side_one.pokemon[PokemonIndex::P1].once_per_battle_ability_used);

    // Switching in pre-spent Dauntless Shield MUST NOT grant +1 Def
    let t2 = generate_instructions_from_move_pair(
        &mut state,
        &MoveChoice::Switch(PokemonIndex::P2),
        &MoveChoice::Move(PokemonMoveIndex::M0),
        false,
    );
    state.apply_instructions(&t2[0].instruction_list);
    assert_eq!(state.side_one.defense_boost, 0);
    assert!(state.side_one.pokemon[PokemonIndex::P2].once_per_battle_ability_used);

    // Switching in fresh Intrepid Sword MUST grant +1 Atk and toggle flag to true
    let t3 = generate_instructions_from_move_pair(
        &mut state,
        &MoveChoice::Switch(PokemonIndex::P3),
        &MoveChoice::Move(PokemonMoveIndex::M0),
        false,
    );
    state.apply_instructions(&t3[0].instruction_list);
    assert_eq!(state.side_one.attack_boost, 1);
    assert!(state.side_one.pokemon[PokemonIndex::P3].once_per_battle_ability_used);

    state.reverse_instructions(&t3[0].instruction_list);
    state.reverse_instructions(&t2[0].instruction_list);
    state.reverse_instructions(&t1[0].instruction_list);
    assert_eq!(state.serialize(), initial_serialized);
}

#[test]
#[cfg(feature = "gen9")]
fn test_state_serialize_deserialize_wire_format_unchanged() {
    let state = State::default();
    let pkmn_wire = state.side_one.get_active_immutable().serialize();
    assert_eq!(
        pkmn_wire.split(',').count(),
        29,
        "Pokemon wire format MUST remain exactly 29 comma-separated fields for Foul Play compatibility"
    );

    let full_wire = state.serialize();
    let roundtrip = State::deserialize(&full_wire);
    assert_eq!(roundtrip.serialize(), full_wire);
}

// ============================================================================
// 4. evaluate.rs: USED_TERA rebalance (-35.0) + WISH credit
// ============================================================================

#[test]
#[cfg(feature = "gen9")]
fn test_used_tera_penalty_is_rebalanced_to_minus_35() {
    let base = State::default();
    let mut s1_tera = base.clone();
    s1_tera.side_one.get_active().terastallized = true;

    let mut s2_tera = base.clone();
    s2_tera.side_two.get_active().terastallized = true;

    assert_eq!(evaluate(&s1_tera) - evaluate(&base), -35.0);
    assert_eq!(evaluate(&s2_tera) - evaluate(&base), 35.0);
}

#[test]
#[cfg(feature = "gen9")]
fn test_per_pokemon_tera_penalty_and_sanitization() {
    let base = State::default();

    // Custom penalty on alive side_one mon applies that exact penalty
    let mut s1_custom = base.clone();
    s1_custom.side_one.get_active().terastallized = true;
    s1_custom.side_one.get_active().tera_penalty = Some(-90.0);
    assert_eq!(evaluate(&s1_custom) - evaluate(&base), -90.0);

    // Penalty persists even when the terastallized mon faints (hp = 0)
    let mut base_fainted = base.clone();
    base_fainted.side_one.pokemon[PokemonIndex::P1].hp = 0;
    let mut s1_fainted_tera = base_fainted.clone();
    s1_fainted_tera.side_one.pokemon[PokemonIndex::P1].terastallized = true;
    s1_fainted_tera.side_one.pokemon[PokemonIndex::P1].tera_penalty = Some(-90.0);
    assert_eq!(evaluate(&s1_fainted_tera) - evaluate(&base_fainted), -90.0);

    // None falls back to global default (-35.0)
    let mut s1_none = base.clone();
    s1_none.side_one.get_active().terastallized = true;
    s1_none.side_one.get_active().tera_penalty = None;
    assert_eq!(evaluate(&s1_none) - evaluate(&base), -35.0);

    // Out-of-range values clamp to [-150.0, 0.0], NaN falls back to default (-35.0)
    let mut s1_low = base.clone();
    s1_low.side_one.get_active().terastallized = true;
    s1_low.side_one.get_active().tera_penalty = Some(-250.0);
    assert_eq!(evaluate(&s1_low) - evaluate(&base), -150.0);

    let mut s1_high = base.clone();
    s1_high.side_one.get_active().terastallized = true;
    s1_high.side_one.get_active().tera_penalty = Some(10.0);
    assert_eq!(evaluate(&s1_high) - evaluate(&base), 0.0);

    let mut s1_nan = base.clone();
    s1_nan.side_one.get_active().terastallized = true;
    s1_nan.side_one.get_active().tera_penalty = Some(f32::NAN);
    assert_eq!(evaluate(&s1_nan) - evaluate(&base), -35.0);

    // Setting tera_penalty on side_one does not affect side_two's tera penalty
    let mut both_tera = base.clone();
    both_tera.side_one.get_active().tera_penalty = Some(-90.0);
    both_tera.side_two.get_active().terastallized = true;
    assert_eq!(evaluate(&both_tera) - evaluate(&base), 35.0);

    let mut both_tera_active = base.clone();
    both_tera_active.side_one.get_active().terastallized = true;
    both_tera_active.side_one.get_active().tera_penalty = Some(-90.0);
    both_tera_active.side_two.get_active().terastallized = true;
    assert_eq!(evaluate(&both_tera_active) - evaluate(&base), -90.0 + 35.0);
}

#[test]
#[cfg(feature = "gen9")]
fn test_wire_roundtrip_preserves_once_per_battle_and_tera_penalty() {
    let mut state = State::default();
    assert_eq!(
        state.side_one.get_active_immutable().serialize().split(',').count(),
        29
    );

    // Only once_per_battle_ability_used = true -> 30 fields and roundtrips
    state.side_one.pokemon[PokemonIndex::P1].once_per_battle_ability_used = true;
    assert_eq!(
        state.side_one.pokemon[PokemonIndex::P1].serialize().split(',').count(),
        30
    );

    // Both once_per_battle_ability_used = true and tera_penalty = Some(-85.0) -> 31 fields
    state.side_one.get_active().once_per_battle_ability_used = true;
    state.side_one.get_active().tera_penalty = Some(-85.0);
    assert_eq!(
        state.side_one.get_active_immutable().serialize().split(',').count(),
        31
    );

    // Only tera_penalty set -> 31 fields with false for field 29
    state.side_one.pokemon[PokemonIndex::P2].tera_penalty = Some(-20.0);
    assert_eq!(
        state.side_one.pokemon[PokemonIndex::P2].serialize().split(',').count(),
        31
    );

    let full_wire = state.serialize();
    let roundtrip = State::deserialize(&full_wire);
    assert!(roundtrip.side_one.get_active_immutable().once_per_battle_ability_used);
    assert_eq!(
        roundtrip.side_one.get_active_immutable().tera_penalty,
        Some(-85.0)
    );
    assert!(roundtrip.side_one.pokemon[PokemonIndex::P1].once_per_battle_ability_used);
    assert_eq!(roundtrip.side_one.pokemon[PokemonIndex::P1].tera_penalty, None);
    assert!(!roundtrip.side_one.pokemon[PokemonIndex::P2].once_per_battle_ability_used);
    assert_eq!(
        roundtrip.side_one.pokemon[PokemonIndex::P2].tera_penalty,
        Some(-20.0)
    );
    assert!(!roundtrip.side_one.pokemon[PokemonIndex::P3].once_per_battle_ability_used);
    assert_eq!(roundtrip.side_one.pokemon[PokemonIndex::P3].tera_penalty, None);
    assert_eq!(roundtrip.serialize(), full_wire);
}

#[test]
#[cfg(feature = "gen9")]
fn test_wish_credit_in_evaluate_side() {
    let mut base = State::default();
    base.side_one.get_active().maxhp = 400;
    base.side_one.get_active().hp = 400;
    base.side_two.get_active().maxhp = 400;
    base.side_two.get_active().hp = 400;

    // 1. Expired wish (turns == 0) gives zero credit even if amount > 0 and HP missing
    let mut expired = base.clone();
    expired.side_one.get_active().hp = 200;
    let mut expired_with_amt = expired.clone();
    expired_with_amt.side_one.wish = (0, 200);
    assert_eq!(evaluate(&expired_with_amt), evaluate(&expired));

    // 2. Active wish when all alive Pokemon are at full HP gives zero credit
    let mut full_hp_wish = base.clone();
    full_hp_wish.side_one.wish = (2, 200);
    assert_eq!(evaluate(&full_hp_wish), evaluate(&base));

    // 3. Active wish with only a fainted Pokemon missing HP gives zero credit
    let mut fainted_only = base.clone();
    fainted_only.side_one.pokemon[PokemonIndex::P1].maxhp = 400;
    fainted_only.side_one.pokemon[PokemonIndex::P1].hp = 0;
    let mut fainted_only_wish = fainted_only.clone();
    fainted_only_wish.side_one.wish = (2, 200);
    assert_eq!(evaluate(&fainted_only_wish), evaluate(&fainted_only));

    // 4. Active wish with active Pokemon missing 50% HP (200/400) gives modest credit (25.0)
    let mut half_hp = base.clone();
    half_hp.side_one.get_active().hp = 200;
    let mut half_hp_wish = half_hp.clone();
    half_hp_wish.side_one.wish = (2, 200);
    let half_delta = evaluate(&half_hp_wish) - evaluate(&half_hp);
    assert!(
        (half_delta - 25.0).abs() < 1e-4,
        "Expected +25.0 Wish credit for 50% missing HP, got {}",
        half_delta
    );

    // 5. Partial missing HP (300/400 = 25% missing) gives smaller credit (12.5)
    let mut quarter_missing = base.clone();
    quarter_missing.side_one.get_active().hp = 300;
    let mut quarter_missing_wish = quarter_missing.clone();
    quarter_missing_wish.side_one.wish = (1, 200);
    let quarter_delta = evaluate(&quarter_missing_wish) - evaluate(&quarter_missing);
    assert!(
        (quarter_delta - 12.5).abs() < 1e-4,
        "Expected +12.5 Wish credit for 25% missing HP, got {}",
        quarter_delta
    );
    assert!(quarter_delta < half_delta);

    // 6. Benched teammate missing HP (Wish-pass target) also receives credit, capped at 25.0
    let mut bench_hurt = base.clone();
    bench_hurt.side_one.pokemon[PokemonIndex::P1].maxhp = 300;
    bench_hurt.side_one.pokemon[PokemonIndex::P1].hp = 30;
    let mut bench_hurt_wish = bench_hurt.clone();
    bench_hurt_wish.side_one.wish = (2, 267);
    let bench_delta = evaluate(&bench_hurt_wish) - evaluate(&bench_hurt);
    assert!(
        (bench_delta - 25.0).abs() < 1e-4,
        "Expected capped +25.0 Wish credit for hurt bench teammate, got {}",
        bench_delta
    );

    // 7. Symmetry: side_two getting the same Wish gives -25.0
    let mut s2_half = base.clone();
    s2_half.side_two.get_active().hp = 200;
    let mut s2_half_wish = s2_half.clone();
    s2_half_wish.side_two.wish = (2, 200);
    let s2_delta = evaluate(&s2_half_wish) - evaluate(&s2_half);
    assert!(
        (s2_delta + 25.0).abs() < 1e-4,
        "Expected symmetric -25.0 Wish credit for side_two, got {}",
        s2_delta
    );
}

#[test]
#[cfg(feature = "gen9")]
fn test_walled_by_active_immunity_zeroes_positive_boost_eval() {
    use poke_engine::choices::{Choice, MoveCategory};
    use poke_engine::engine::abilities::Abilities;
    use poke_engine::state::{Move, Pokemon, PokemonType};

    let make_move = |id: Choices, move_type: PokemonType, category: MoveCategory, pp: i8| {
        let mut mv = Move::default();
        mv.id = id;
        mv.pp = pp;
        mv.choice = Choice {
            move_type,
            category,
            ..Default::default()
        };
        mv
    };

    let make_dondozo = |ability: Abilities| {
        let mut p = Pokemon::default();
        p.ability = ability;
        p.types = (PokemonType::WATER, PokemonType::TYPELESS);
        p.hp = 504;
        p.maxhp = 504;
        p.moves.m0 = make_move(Choices::WATERFALL, PokemonType::WATER, MoveCategory::Physical, 24);
        p.moves.m1 = make_move(Choices::CURSE, PokemonType::GHOST, MoveCategory::Status, 16);
        p.moves.m2 = make_move(Choices::REST, PokemonType::PSYCHIC, MoveCategory::Status, 8);
        p.moves.m3 = make_move(Choices::SLEEPTALK, PokemonType::NORMAL, MoveCategory::Status, 16);
        p
    };

    // 1. +6/+6 Dondozo vs Water Absorb Clodsire gets 0.0 boost credit
    let mut base = State::default();
    base.side_one.pokemon[PokemonIndex::P0] = make_dondozo(Abilities::UNAWARE);
    base.side_two.get_active().ability = Abilities::WATERABSORB;
    base.side_two.get_active().types = (PokemonType::POISON, PokemonType::GROUND);
    base.side_two.get_active().hp = 464;
    base.side_two.get_active().maxhp = 464;

    let mut boosted = base.clone();
    boosted.side_one.attack_boost = 6;
    boosted.side_one.defense_boost = 6;
    assert_eq!(evaluate(&boosted) - evaluate(&base), 0.0);

    // 2. Negative stat drops are NOT zeroed out when walled
    let mut dropped = base.clone();
    dropped.side_one.defense_boost = -2;
    assert!(evaluate(&dropped) < evaluate(&base));

    // 3. Same +6/+6 Dondozo vs non-immune, non-Unaware Clodsire keeps full positive boost credit;
    //    vs Unaware Clodsire, boosts are discounted below 150.0.
    let mut neutral_base = base.clone();
    neutral_base.side_two.get_active().ability = Abilities::NONE;
    let mut neutral_boosted = neutral_base.clone();
    neutral_boosted.side_one.attack_boost = 6;
    neutral_boosted.side_one.defense_boost = 6;
    assert!(evaluate(&neutral_boosted) - evaluate(&neutral_base) > 250.0);

    let mut unaware_base = base.clone();
    unaware_base.side_two.get_active().ability = Abilities::UNAWARE;
    let mut unaware_boosted = unaware_base.clone();
    unaware_boosted.side_one.attack_boost = 6;
    unaware_boosted.side_one.defense_boost = 6;
    assert!(evaluate(&unaware_boosted) - evaluate(&unaware_base) < 150.0);

    // 4. Mold Breaker bypasses Water Absorb
    let mut mb_base = base.clone();
    mb_base.side_one.get_active().ability = Abilities::MOLDBREAKER;
    let mut mb_boosted = mb_base.clone();
    mb_boosted.side_one.attack_boost = 6;
    mb_boosted.side_one.defense_boost = 6;
    assert!(evaluate(&mb_boosted) - evaluate(&mb_base) > 250.0);

    // 5. Mono-Fire vs Flash Fire -> 0.0 (all 4 slots known, only Flare Blitz attacks)
    let mut ff_base = State::default();
    ff_base.side_one.get_active().moves.m0 =
        make_move(Choices::FLAREBLITZ, PokemonType::FIRE, MoveCategory::Physical, 24);
    ff_base.side_one.get_active().moves.m1 =
        make_move(Choices::PROTECT, PokemonType::NORMAL, MoveCategory::Status, 16);
    ff_base.side_one.get_active().moves.m2 =
        make_move(Choices::WILLOWISP, PokemonType::FIRE, MoveCategory::Status, 24);
    ff_base.side_one.get_active().moves.m3 =
        make_move(Choices::MORNINGSUN, PokemonType::NORMAL, MoveCategory::Status, 8);
    ff_base.side_two.get_active().ability = Abilities::FLASHFIRE;
    let mut ff_boosted = ff_base.clone();
    ff_boosted.side_one.attack_boost = 4;
    assert_eq!(evaluate(&ff_boosted) - evaluate(&ff_base), 0.0);

    // 6. Mono-Ground vs Levitate -> 0.0; adding Ice Spinner restores credit
    let mut lev_base = State::default();
    lev_base.side_one.get_active().moves.m0 =
        make_move(Choices::EARTHQUAKE, PokemonType::GROUND, MoveCategory::Physical, 16);
    lev_base.side_one.get_active().moves.m1 =
        make_move(Choices::PROTECT, PokemonType::NORMAL, MoveCategory::Status, 16);
    lev_base.side_one.get_active().moves.m2 =
        make_move(Choices::ROOST, PokemonType::FLYING, MoveCategory::Status, 8);
    lev_base.side_one.get_active().moves.m3 =
        make_move(Choices::DRAGONDANCE, PokemonType::DRAGON, MoveCategory::Status, 32);
    lev_base.side_two.get_active().ability = Abilities::LEVITATE;
    let mut lev_boosted = lev_base.clone();
    lev_boosted.side_one.attack_boost = 4;
    assert_eq!(evaluate(&lev_boosted) - evaluate(&lev_base), 0.0);

    lev_base.side_one.get_active().moves.m1 =
        make_move(Choices::ICESPINNER, PokemonType::ICE, MoveCategory::Physical, 16);
    let mut lev_cov_boosted = lev_base.clone();
    lev_cov_boosted.side_one.attack_boost = 4;
    assert!(evaluate(&lev_cov_boosted) - evaluate(&lev_base) > 100.0);

    // 7. Mono-Normal vs Ghost -> 0.0; Scrappy restores credit
    let mut ghost_base = State::default();
    ghost_base.side_one.get_active().moves.m0 =
        make_move(Choices::EXTREMESPEED, PokemonType::NORMAL, MoveCategory::Physical, 8);
    ghost_base.side_one.get_active().moves.m1 =
        make_move(Choices::PROTECT, PokemonType::NORMAL, MoveCategory::Status, 16);
    ghost_base.side_one.get_active().moves.m2 =
        make_move(Choices::ROOST, PokemonType::FLYING, MoveCategory::Status, 8);
    ghost_base.side_one.get_active().moves.m3 =
        make_move(Choices::DRAGONDANCE, PokemonType::DRAGON, MoveCategory::Status, 32);
    ghost_base.side_two.get_active().types = (PokemonType::GHOST, PokemonType::TYPELESS);
    let mut ghost_boosted = ghost_base.clone();
    ghost_boosted.side_one.attack_boost = 4;
    assert_eq!(evaluate(&ghost_boosted) - evaluate(&ghost_base), 0.0);

    ghost_base.side_one.get_active().ability = Abilities::SCRAPPY;
    let mut scrappy_boosted = ghost_base.clone();
    scrappy_boosted.side_one.attack_boost = 4;
    assert!(evaluate(&scrappy_boosted) - evaluate(&ghost_base) > 100.0);
}

#[test]
#[cfg(feature = "gen9")]
fn test_walled_by_active_immunity_stays_walled_at_zero_pp() {
    use poke_engine::choices::{Choice, MoveCategory};
    use poke_engine::engine::abilities::Abilities;
    use poke_engine::state::{Move, Pokemon, PokemonType};

    let make_move = |id: Choices, move_type: PokemonType, category: MoveCategory, pp: i8| {
        let mut mv = Move::default();
        mv.id = id;
        mv.pp = pp;
        mv.choice = Choice {
            move_type,
            category,
            ..Default::default()
        };
        mv
    };

    let make_dozo = |wf_pp: i8| {
        let mut p = Pokemon::default();
        p.ability = Abilities::UNAWARE;
        p.types = (PokemonType::WATER, PokemonType::TYPELESS);
        p.hp = 190;
        p.maxhp = 504;
        p.moves.m0 = make_move(Choices::WATERFALL, PokemonType::WATER, MoveCategory::Physical, wf_pp);
        p.moves.m1 = make_move(Choices::CURSE, PokemonType::GHOST, MoveCategory::Status, 6);
        p.moves.m2 = make_move(Choices::REST, PokemonType::PSYCHIC, MoveCategory::Status, 0);
        p.moves.m2.disabled = true;
        p.moves.m3 = make_move(Choices::SLEEPTALK, PokemonType::NORMAL, MoveCategory::Status, 6);
        p
    };

    for wf_pp in [7_i8, 1_i8, 0_i8] {
        let mut base = State::default();
        base.side_one.pokemon[PokemonIndex::P0] = make_dozo(wf_pp);
        base.side_two.get_active().ability = Abilities::WATERABSORB;
        base.side_two.get_active().types = (PokemonType::WATER, PokemonType::FIGHTING);
        base.side_two.get_active().hp = 321;
        base.side_two.get_active().maxhp = 321;

        let mut boosted = base.clone();
        boosted.side_one.attack_boost = 2;
        boosted.side_one.defense_boost = 2;
        assert_eq!(
            evaluate(&boosted) - evaluate(&base),
            0.0,
            "Dondozo boost delta must stay 0.0 when Waterfall has pp={wf_pp} vs Water Absorb"
        );
    }
}

#[test]
#[cfg(feature = "gen9")]
fn test_struggle_when_all_moves_zero_pp_and_recoil_vs_water_absorb() {
    use poke_engine::choices::MOVES;
    use poke_engine::engine::abilities::Abilities;
    use poke_engine::engine::generate_instructions::generate_instructions_from_move_pair;
    use poke_engine::engine::state::MoveChoice;
    use poke_engine::mcts::perform_mcts;
    use poke_engine::pokemon::PokemonName;
    use poke_engine::state::{Move, Pokemon, PokemonType};
    use std::time::Duration;

    let make_mv = |id: Choices, pp: i8, disabled: bool| Move {
        id,
        pp,
        disabled,
        choice: MOVES.get(&id).unwrap().clone(),
    };

    // 1. All 4 moves at 0 PP -> offers MoveChoice::Struggle (both 1v1 and with bench alive)
    let mut poli = Pokemon::default();
    poli.id = PokemonName::POLIWRATH;
    poli.types = (PokemonType::WATER, PokemonType::FIGHTING);
    poli.ability = Abilities::WATERABSORB;
    poli.hp = 321;
    poli.maxhp = 321;
    poli.attack = 317;
    poli.defense = 226;
    poli.special_attack = 158;
    poli.special_defense = 217;
    poli.speed = 239;
    poli.moves.m0 = make_mv(Choices::BULKUP, 0, false);
    poli.moves.m1 = make_mv(Choices::DRAINPUNCH, 0, false);
    poli.moves.m2 = make_mv(Choices::KNOCKOFF, 0, false);
    poli.moves.m3 = make_mv(Choices::LIQUIDATION, 0, false);

    let mut ghost = Pokemon::default();
    ghost.types = (PokemonType::GHOST, PokemonType::TYPELESS);
    ghost.hp = 300;
    ghost.maxhp = 300;
    ghost.defense = 200;
    ghost.speed = 100;
    ghost.moves.m0 = make_mv(Choices::SHADOWBALL, 10, false);

    let mut st = State::default();
    st.side_one.pokemon[PokemonIndex::P0] = poli.clone();
    st.side_two.pokemon[PokemonIndex::P0] = ghost.clone();
    let (s1_opts, _) = st.get_all_options();
    assert!(s1_opts.contains(&MoveChoice::Struggle), "got {:?}", s1_opts);
    assert!(!s1_opts.contains(&MoveChoice::None), "got {:?}", s1_opts);

    // With healthy bench mon alive, Struggle is offered alongside Switch
    let mut bench = Pokemon::default();
    bench.hp = 200;
    bench.maxhp = 200;
    st.side_one.pokemon[PokemonIndex::P1] = bench;
    let (s1_opts_bench, _) = st.get_all_options();
    assert!(s1_opts_bench.contains(&MoveChoice::Struggle));
    assert!(s1_opts_bench.contains(&MoveChoice::Switch(PokemonIndex::P1)));

    // 2. Struggle hits Ghost (typeless 1x), deals round(maxhp/4) recoil even with Magic Guard, and keeps m0.pp == 0
    let mut mg_st = State::default();
    let mut mg_poli = poli.clone();
    mg_poli.ability = Abilities::MAGICGUARD;
    mg_st.side_one.pokemon[PokemonIndex::P0] = mg_poli;
    mg_st.side_two.pokemon[PokemonIndex::P0] = ghost;
    let ins_vec = generate_instructions_from_move_pair(
        &mut mg_st,
        &MoveChoice::Struggle,
        &MoveChoice::None,
        false,
    );
    let mut hit_ghost = false;
    let mut took_recoil = false;
    for si in &ins_vec {
        let mut s = mg_st.clone();
        s.apply_instructions(&si.instruction_list);
        if s.side_two.get_active_immutable().hp < 300 {
            hit_ghost = true;
        }
        let dmg_self = 321 - s.side_one.get_active_immutable().hp;
        if dmg_self == (321 + 2) / 4 {
            took_recoil = true;
        }
        assert_eq!(s.side_one.get_active_immutable().moves.m0.pp, 0);
    }
    assert!(hit_ghost, "Gen 9 Struggle must be typeless and hit Ghost");
    assert!(took_recoil, "Gen 9 Struggle must deal round(maxhp/4) recoil bypassing Magic Guard");

    // 3. Exact 2732539766 T137 1v1 repro: Dondozo must NOT pick Waterfall top-1
    let mut dozo = Pokemon::default();
    dozo.id = PokemonName::DONDOZO;
    dozo.types = (PokemonType::WATER, PokemonType::TYPELESS);
    dozo.ability = Abilities::UNAWARE;
    dozo.hp = 190;
    dozo.maxhp = 504;
    dozo.attack = 236;
    dozo.defense = 361;
    dozo.special_attack = 149;
    dozo.special_defense = 167;
    dozo.speed = 106;
    dozo.tera_type = PokemonType::STEEL;
    dozo.moves.m0 = make_mv(Choices::WATERFALL, 7, false);
    dozo.moves.m1 = make_mv(Choices::CURSE, 6, false);
    dozo.moves.m2 = make_mv(Choices::REST, 0, true);
    dozo.moves.m3 = make_mv(Choices::SLEEPTALK, 6, false);

    let mut dirge_dead = Pokemon::default();
    dirge_dead.id = PokemonName::SKELEDIRGE;
    dirge_dead.hp = 0;
    dirge_dead.maxhp = 411;
    dirge_dead.tera_type = PokemonType::FAIRY;
    dirge_dead.terastallized = true;

    let mut t137 = State::default();
    for idx in [
        PokemonIndex::P0,
        PokemonIndex::P1,
        PokemonIndex::P2,
        PokemonIndex::P3,
        PokemonIndex::P4,
        PokemonIndex::P5,
    ] {
        t137.side_one.pokemon[idx].hp = 0;
        t137.side_two.pokemon[idx].hp = 0;
    }
    t137.side_one.pokemon[PokemonIndex::P0] = dozo;
    t137.side_one.pokemon[PokemonIndex::P1] = dirge_dead;
    t137.side_one.attack_boost = 2;
    t137.side_one.defense_boost = 2;
    t137.side_one.speed_boost = -2;
    t137.side_two.pokemon[PokemonIndex::P0] = poli;
    let (t137_s1, t137_s2) = t137.get_all_options();
    let res = perform_mcts(&mut t137, t137_s1, t137_s2, Duration::from_millis(250), 0);
    let summary: Vec<(String, u32, f32)> = res
        .s1
        .iter()
        .map(|o| {
            (
                o.move_choice.to_string(&t137.side_one),
                o.visits,
                o.total_score / (o.visits.max(1) as f32),
            )
        })
        .collect();
    println!("T137 MCTS (fixed): {:?}", summary);
    let top = res
        .s1
        .iter()
        .max_by_key(|o| o.visits)
        .expect("MCTS returned options");
    let top_name = top.move_choice.to_string(&t137.side_one);
    assert_ne!(
        top_name, "waterfall",
        "Dondozo must not spam Waterfall into Water Absorb Struggle Poliwrath: {:?}",
        summary
    );
}

#[test]
#[cfg(feature = "gen9")]
fn test_rest_fails_at_full_hp_even_when_statused() {
    use poke_engine::choices::MOVES;
    use poke_engine::engine::generate_instructions::generate_instructions_from_move_pair;
    use poke_engine::engine::state::MoveChoice;
    use poke_engine::state::{Move, PokemonStatus};

    let mut st = State::default();
    st.side_one.get_active().hp = st.side_one.get_active().maxhp;
    st.side_one.get_active().status = PokemonStatus::TOXIC;
    st.side_one.get_active().moves.m0 = Move {
        id: Choices::REST,
        pp: 8,
        disabled: false,
        choice: MOVES.get(&Choices::REST).unwrap().clone(),
    };
    st.side_two.get_active().moves.m0 = Move {
        id: Choices::SPLASH,
        pp: 40,
        disabled: false,
        choice: MOVES.get(&Choices::SPLASH).unwrap().clone(),
    };
    let ins_vec = generate_instructions_from_move_pair(
        &mut st,
        &MoveChoice::Move(PokemonMoveIndex::M0),
        &MoveChoice::Move(PokemonMoveIndex::M0),
        false,
    );
    for si in &ins_vec {
        let mut s = st.clone();
        s.apply_instructions(&si.instruction_list);
        assert_eq!(
            s.side_one.get_active_immutable().status,
            PokemonStatus::TOXIC,
            "Rest at 100% HP must fail even when statused"
        );
        assert_eq!(s.side_one.get_active_immutable().rest_turns, 0);
    }
}

#[test]
#[cfg(feature = "gen9")]
fn test_rest_terrain_grounded_rules() {
    use poke_engine::choices::MOVES;
    use poke_engine::engine::generate_instructions::generate_instructions_from_move_pair;
    use poke_engine::engine::state::{MoveChoice, Terrain};
    use poke_engine::state::{Move, PokemonStatus, PokemonType};

    let run_rest = |types: (PokemonType, PokemonType), terrain: Terrain| -> PokemonStatus {
        let mut st = State::default();
        st.terrain.terrain_type = terrain;
        st.terrain.turns_remaining = 5;
        let a = st.side_one.get_active();
        a.types = types;
        a.hp = a.maxhp - 20;
        a.moves.m0 = Move {
            id: Choices::REST,
            pp: 8,
            disabled: false,
            choice: MOVES.get(&Choices::REST).unwrap().clone(),
        };
        st.side_two.get_active().moves.m0 = Move {
            id: Choices::SPLASH,
            pp: 40,
            disabled: false,
            choice: MOVES.get(&Choices::SPLASH).unwrap().clone(),
        };
        let ins_vec = generate_instructions_from_move_pair(
            &mut st,
            &MoveChoice::Move(PokemonMoveIndex::M0),
            &MoveChoice::Move(PokemonMoveIndex::M0),
            false,
        );
        let mut s = st.clone();
        s.apply_instructions(&ins_vec[0].instruction_list);
        s.side_one.get_active_immutable().status
    };

    assert_eq!(
        run_rest((PokemonType::NORMAL, PokemonType::TYPELESS), Terrain::ELECTRICTERRAIN),
        PokemonStatus::NONE,
        "Grounded mon cannot Rest in Electric Terrain"
    );
    assert_eq!(
        run_rest((PokemonType::NORMAL, PokemonType::TYPELESS), Terrain::MISTYTERRAIN),
        PokemonStatus::NONE,
        "Grounded mon cannot Rest in Misty Terrain"
    );
    assert_eq!(
        run_rest((PokemonType::NORMAL, PokemonType::FLYING), Terrain::ELECTRICTERRAIN),
        PokemonStatus::SLEEP,
        "Flying mon CAN Rest in Electric Terrain"
    );
}

#[test]
#[cfg(feature = "gen9")]
fn test_rage_fist_base_power_scaling_and_cap() {
    use poke_engine::choices::MOVES;
    use poke_engine::engine::choice_effects::modify_choice;
    use poke_engine::state::Move;

    for (hits, expected_bp) in [(0u8, 50.0f32), (1, 100.0), (2, 150.0), (6, 350.0), (9, 350.0)] {
        let mut st = State::default();
        st.side_one.get_active().times_attacked = hits;
        let mut mv = Move {
            id: Choices::RAGEFIST,
            pp: 16,
            disabled: false,
            choice: MOVES.get(&Choices::RAGEFIST).unwrap().clone(),
        };
        let def_choice = st.side_two.get_active_immutable().moves.m0.choice.clone();
        modify_choice(&st, &mut mv.choice, &def_choice, &SideReference::SideOne);
        assert_eq!(mv.choice.base_power, expected_bp, "hits={}", hits);
    }
}

#[test]
#[cfg(feature = "gen9")]
fn test_rage_fist_times_attacked_increments_on_direct_hit_and_reverses_not_on_sub() {
    use poke_engine::choices::MOVES;
    use poke_engine::engine::generate_instructions::generate_instructions_from_move_pair;
    use poke_engine::engine::state::{MoveChoice, PokemonVolatileStatus};
    use poke_engine::state::Move;

    let mut st = State::default();
    st.side_one.get_active().moves.m0 = Move {
        id: Choices::TACKLE,
        pp: 35,
        disabled: false,
        choice: MOVES.get(&Choices::TACKLE).unwrap().clone(),
    };
    st.side_two.get_active().hp = 500;
    st.side_two.get_active().maxhp = 500;
    st.side_two.get_active().moves.m0 = Move {
        id: Choices::RAGEFIST,
        pp: 16,
        disabled: false,
        choice: MOVES.get(&Choices::RAGEFIST).unwrap().clone(),
    };

    let ser_before = st.serialize();
    let ins_direct = generate_instructions_from_move_pair(
        &mut st,
        &MoveChoice::Move(PokemonMoveIndex::M0),
        &MoveChoice::None,
        false,
    );
    assert_eq!(
        ser_before,
        st.serialize(),
        "times_attacked must reverse cleanly after instruction generation"
    );
    assert_eq!(st.side_two.get_active_immutable().times_attacked, 0);
    let mut s_hit = st.clone();
    s_hit.apply_instructions(&ins_direct[0].instruction_list);
    assert_eq!(s_hit.side_two.get_active_immutable().times_attacked, 1);

    // Substitute blocks times_attacked increment
    let mut st_sub = st.clone();
    st_sub
        .side_two
        .volatile_statuses
        .insert(PokemonVolatileStatus::SUBSTITUTE);
    st_sub.side_two.substitute_health = 125;
    let ins_sub = generate_instructions_from_move_pair(
        &mut st_sub,
        &MoveChoice::Move(PokemonMoveIndex::M0),
        &MoveChoice::None,
        false,
    );
    let mut s_sub_after = st_sub.clone();
    s_sub_after.apply_instructions(&ins_sub[0].instruction_list);
    assert_eq!(
        s_sub_after.side_two.get_active_immutable().times_attacked,
        0,
        "Hit against Substitute must not increment times_attacked"
    );
}

#[test]
#[cfg(feature = "gen9")]
fn test_pokemon_serialize_roundtrip_times_attacked() {
    use poke_engine::state::Pokemon;

    let mut p = Pokemon::default();
    p.once_per_battle_ability_used = false;
    p.tera_penalty = None;
    p.times_attacked = 4;
    let p2 = Pokemon::deserialize(&p.serialize());
    assert_eq!(p2.times_attacked, 4);
    assert_eq!(p2.tera_penalty, None);
    assert!(!p2.once_per_battle_ability_used);

    p.once_per_battle_ability_used = true;
    p.tera_penalty = Some(-15.0);
    p.times_attacked = 6;
    let p3 = Pokemon::deserialize(&p.serialize());
    assert_eq!(p3.times_attacked, 6);
    assert_eq!(p3.tera_penalty, Some(-15.0));
    assert!(p3.once_per_battle_ability_used);
}

#[test]
#[cfg(feature = "gen9")]
fn test_rage_fist_2732614832_t42_t43_mcts_repro() {
    use poke_engine::choices::MOVES;
    use poke_engine::engine::abilities::Abilities;
    use poke_engine::engine::items::Items;
    use poke_engine::engine::state::PokemonVolatileStatus;
    use poke_engine::mcts::perform_mcts;
    use poke_engine::pokemon::PokemonName;
    use poke_engine::state::{Move, Pokemon, PokemonStatus, PokemonType};
    use std::time::Duration;

    let make_mv = |id: Choices, pp: i8, disabled: bool| Move {
        id,
        pp,
        disabled,
        choice: MOVES.get(&id).unwrap().clone(),
    };

    let build_state = |hits: u8, t43: bool| -> State {
        let mut st = State::default();
        for idx in [
            PokemonIndex::P0,
            PokemonIndex::P1,
            PokemonIndex::P2,
            PokemonIndex::P3,
            PokemonIndex::P4,
            PokemonIndex::P5,
        ] {
            st.side_one.pokemon[idx].hp = 0;
            st.side_two.pokemon[idx].hp = 0;
        }

        // Our team: Skeledirge (alive on T42, dead on T43), Alomomola (534/534 brn), Clodsire (135/464)
        let mut dirge = Pokemon::default();
        dirge.id = PokemonName::SKELEDIRGE;
        dirge.types = (PokemonType::FIRE, PokemonType::GHOST);
        dirge.ability = Abilities::UNAWARE;
        dirge.item = Items::HEAVYDUTYBOOTS;
        dirge.hp = if t43 { 0 } else { 159 };
        dirge.maxhp = 411;
        dirge.attack = 167;
        dirge.defense = 328;
        dirge.special_attack = 256;
        dirge.special_defense = 186;
        dirge.speed = 168;
        dirge.moves.m0 = make_mv(Choices::TORCHSONG, 14, false);
        dirge.moves.m1 = make_mv(Choices::SLACKOFF, 8, false);
        dirge.moves.m2 = make_mv(Choices::WILLOWISP, 24, false);
        dirge.moves.m3 = make_mv(Choices::HEX, 15, false);

        let mut mola = Pokemon::default();
        mola.id = PokemonName::ALOMOMOLA;
        mola.types = (PokemonType::WATER, PokemonType::TYPELESS);
        mola.ability = Abilities::REGENERATOR;
        mola.item = Items::HEAVYDUTYBOOTS;
        mola.hp = 534;
        mola.maxhp = 534;
        mola.attack = 186;
        mola.defense = 284;
        mola.special_attack = 116;
        mola.special_defense = 127;
        mola.speed = 121;
        mola.status = PokemonStatus::BURN;
        mola.moves.m0 = make_mv(Choices::WISH, 16, false);
        mola.moves.m1 = make_mv(Choices::PROTECT, 16, false);
        mola.moves.m2 = make_mv(Choices::FLIPTURN, 30, false);
        mola.moves.m3 = make_mv(Choices::SCALD, 24, false);

        let mut clod = Pokemon::default();
        clod.id = PokemonName::CLODSIRE;
        clod.types = (PokemonType::POISON, PokemonType::GROUND);
        clod.ability = Abilities::UNAWARE;
        clod.item = Items::HEAVYDUTYBOOTS;
        clod.hp = 135;
        clod.maxhp = 464;
        clod.attack = 186;
        clod.defense = 156;
        clod.special_attack = 113;
        clod.special_defense = 328;
        clod.speed = 76;
        clod.moves.m0 = make_mv(Choices::RECOVER, 8, false);
        clod.moves.m1 = make_mv(Choices::TOXIC, 16, false);
        clod.moves.m2 = make_mv(Choices::HAZE, 32, false);
        clod.moves.m3 = make_mv(Choices::EARTHQUAKE, 16, false);

        if t43 {
            st.side_one.pokemon[PokemonIndex::P0] = mola;
            st.side_one.pokemon[PokemonIndex::P1] = clod;
            st.side_one.pokemon[PokemonIndex::P2] = dirge;
        } else {
            st.side_one.pokemon[PokemonIndex::P0] = dirge;
            st.side_one.pokemon[PokemonIndex::P1] = mola;
            st.side_one.pokemon[PokemonIndex::P2] = clod;
            st.side_one.volatile_statuses.insert(PokemonVolatileStatus::TAUNT);
            st.side_one.volatile_status_durations.taunt = 1;
            st.side_one.special_attack_boost = 1;
        }

        // Opp: +1 Atk / +1 Def Annihilape (Leftovers, max HP/SpD bulky spread ~424 HP)
        let mut ape = Pokemon::default();
        ape.id = PokemonName::ANNIHILAPE;
        ape.types = (PokemonType::FIGHTING, PokemonType::GHOST);
        ape.ability = Abilities::DEFIANT;
        ape.item = Items::LEFTOVERS;
        ape.maxhp = 424;
        ape.hp = if t43 { 153 } else { 127 }; // 36% T43 / 30% T42
        ape.attack = 266;
        ape.defense = 196;
        ape.special_attack = 122;
        ape.special_defense = 282;
        ape.speed = 216;
        ape.times_attacked = hits;
        ape.moves.m0 = make_mv(Choices::TAUNT, 20, false);
        ape.moves.m1 = make_mv(Choices::BULKUP, 20, false);
        ape.moves.m2 = make_mv(Choices::RAGEFIST, 16, false);
        ape.moves.m3 = make_mv(Choices::DRAINPUNCH, 16, false);
        st.side_two.pokemon[PokemonIndex::P0] = ape;
        st.side_two.attack_boost = 1;
        st.side_two.defense_boost = 1;
        st
    };

    let run = |label: &str, hits: u8, t43: bool| -> (String, f32) {
        let mut st = build_state(hits, t43);
        let (s1, s2) = st.get_all_options();
        let res = perform_mcts(&mut st, s1, s2, Duration::from_millis(400), 0);
        let mut summary: Vec<(String, u32, f32)> = res
            .s1
            .iter()
            .map(|o| {
                (
                    o.move_choice.to_string(&st.side_one),
                    o.visits,
                    o.total_score / (o.visits.max(1) as f32),
                )
            })
            .collect();
        summary.sort_by(|a, b| b.1.cmp(&a.1));
        let top = summary[0].clone();
        println!("{} (hits={}): {:?}", label, hits, summary);
        (top.0, top.2)
    };

    let (_, ev_t42_bug) = run("2732614832 T42 BUG", 0, false);
    let (_, ev_t42_fix) = run("2732614832 T42 FIX", 2, false);
    let (_, ev_t43_bug) = run("2732614832 T43 BUG", 0, true);
    let (_, ev_t43_fix2) = run("2732614832 T43 FIX_HITS2", 2, true);
    let (_, ev_t43_fix) = run("2732614832 T43 FIX_HITS3", 3, true);
    assert!(
        ev_t42_fix < ev_t42_bug - 0.15,
        "T42 EV must drop sharply once Rage Fist hits=2 (150 BP) is modeled: bug={} fix={}",
        ev_t42_bug,
        ev_t42_fix
    );
    assert!(
        ev_t43_fix2 < ev_t43_bug,
        "T43 EV must be lower with Rage Fist hits=2 (150 BP): bug={} fix2={}",
        ev_t43_bug,
        ev_t43_fix2
    );
    assert!(
        ev_t43_fix < ev_t43_bug,
        "T43 EV must be lower with Rage Fist hits=3 (200 BP): bug={} fix={}",
        ev_t43_bug,
        ev_t43_fix
    );
}

#[test]
#[cfg(feature = "gen9")]
fn test_get_all_options_never_empty_on_terminal_or_last_mon_force_switch() {
    // All mons fainted on side 1
    let mut s1_dead = State::default();
    for idx in [
        PokemonIndex::P0,
        PokemonIndex::P1,
        PokemonIndex::P2,
        PokemonIndex::P3,
        PokemonIndex::P4,
        PokemonIndex::P5,
    ] {
        s1_dead.side_one.pokemon[idx].hp = 0;
    }
    let (s1, s2) = s1_dead.get_all_options();
    assert!(!s1.is_empty() && !s2.is_empty());

    // Both sides completely fainted
    let mut both_dead = s1_dead.clone();
    for idx in [
        PokemonIndex::P0,
        PokemonIndex::P1,
        PokemonIndex::P2,
        PokemonIndex::P3,
        PokemonIndex::P4,
        PokemonIndex::P5,
    ] {
        both_dead.side_two.pokemon[idx].hp = 0;
    }
    let (s1, s2) = both_dead.get_all_options();
    assert!(!s1.is_empty() && !s2.is_empty());

    // side_one.force_switch = true with no alive bench mon
    let mut last_fs = State::default();
    for idx in [
        PokemonIndex::P1,
        PokemonIndex::P2,
        PokemonIndex::P3,
        PokemonIndex::P4,
        PokemonIndex::P5,
    ] {
        last_fs.side_one.pokemon[idx].hp = 0;
    }
    last_fs.side_one.force_switch = true;
    let (s1, s2) = last_fs.get_all_options();
    assert!(!s1.is_empty() && !s2.is_empty());
}

#[test]
#[cfg(feature = "gen9")]
fn test_mcts_and_threaded_do_not_panic_on_terminal_faint_node() {
    use poke_engine::choices::MOVES;
    use poke_engine::mcts::perform_mcts;
    use poke_engine::mcts_threaded::perform_mcts_shared_tree;
    use poke_engine::state::Move;
    use std::time::Duration;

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
    st.side_one.get_active().hp = 1;
    st.side_two.get_active().hp = 1;
    st.side_one.get_active().moves.m0 = Move {
        id: Choices::TACKLE,
        pp: 10,
        disabled: false,
        choice: MOVES.get(&Choices::TACKLE).unwrap().clone(),
    };
    st.side_two.get_active().moves.m0 = Move {
        id: Choices::TACKLE,
        pp: 10,
        disabled: false,
        choice: MOVES.get(&Choices::TACKLE).unwrap().clone(),
    };

    let (s1, s2) = st.get_all_options();
    let res1 = perform_mcts(
        &mut st.clone(),
        s1.clone(),
        s2.clone(),
        Duration::from_millis(200),
        2000,
    );
    assert!(res1.iteration_count > 0);

    let res2 = perform_mcts_shared_tree(
        &mut st.clone(),
        s1,
        s2,
        Duration::from_millis(200),
        2000,
        2,
    );
    assert!(res2.iteration_count > 0);
}

#[test]
#[cfg(feature = "gen9")]
fn test_cant_sleep_does_not_decrement_pp() {
    use poke_engine::state::PokemonStatus;
    let mut state = State::default();
    state.side_one.get_active().status = PokemonStatus::SLEEP;
    state.side_one.get_active().rest_turns = 2;
    state
        .side_one
        .get_active()
        .replace_move(PokemonMoveIndex::M0, Choices::WATERFALL);
    state.side_one.get_active().moves.m0.pp = 5;
    state
        .side_two
        .get_active()
        .replace_move(PokemonMoveIndex::M0, Choices::SPLASH);

    let ins = generate_instructions_from_move_pair(
        &mut state,
        &MoveChoice::Move(PokemonMoveIndex::M0),
        &MoveChoice::Move(PokemonMoveIndex::M0),
        false,
    );
    assert!(!ins.is_empty());
    for branch in &ins {
        assert!(
            !branch
                .instruction_list
                .iter()
                .any(|i| matches!(i, Instruction::DecrementPP(_))),
            "cant|slp must not decrement PP; got {:?}",
            branch.instruction_list
        );
        let mut after = state.clone();
        after.apply_instructions(&branch.instruction_list);
        assert_eq!(after.side_one.get_active_immutable().moves.m0.pp, 5);
    }
}

#[test]
#[cfg(feature = "gen9")]
fn test_sleep_talk_decrements_only_sleep_talk_pp_not_called_move() {
    use poke_engine::state::PokemonStatus;
    let mut state = State::default();
    state.side_one.get_active().status = PokemonStatus::SLEEP;
    state.side_one.get_active().rest_turns = 2;
    state
        .side_one
        .get_active()
        .replace_move(PokemonMoveIndex::M0, Choices::SLEEPTALK);
    state.side_one.get_active().moves.m0.pp = 5;
    state
        .side_one
        .get_active()
        .replace_move(PokemonMoveIndex::M1, Choices::WATERFALL);
    state.side_one.get_active().moves.m1.pp = 5;
    state
        .side_one
        .get_active()
        .replace_move(PokemonMoveIndex::M2, Choices::NONE);
    state
        .side_one
        .get_active()
        .replace_move(PokemonMoveIndex::M3, Choices::NONE);
    state
        .side_two
        .get_active()
        .replace_move(PokemonMoveIndex::M0, Choices::SPLASH);

    let ins = generate_instructions_from_move_pair(
        &mut state,
        &MoveChoice::Move(PokemonMoveIndex::M0),
        &MoveChoice::Move(PokemonMoveIndex::M0),
        false,
    );
    assert!(!ins.is_empty());
    for branch in &ins {
        let mut after = state.clone();
        after.apply_instructions(&branch.instruction_list);
        assert_eq!(
            after.side_one.get_active_immutable().moves.m0.pp,
            4,
            "Sleep Talk PP must decrement 5 -> 4; got {:?}",
            branch.instruction_list
        );
        assert_eq!(
            after.side_one.get_active_immutable().moves.m1.pp,
            5,
            "Sleep Talk-called Waterfall PP must remain 5; got {:?}",
            branch.instruction_list
        );
    }
}

#[test]
#[cfg(feature = "gen9")]
fn test_eval_weight_wire_roundtrip_and_scaling() {
    use poke_engine::engine::evaluate::evaluate;
    use poke_engine::state::Pokemon;

    let mut state = State::default();
    for idx in [
        PokemonIndex::P1,
        PokemonIndex::P2,
        PokemonIndex::P3,
        PokemonIndex::P4,
        PokemonIndex::P5,
    ] {
        state.side_one.pokemon[idx].hp = 0;
        state.side_two.pokemon[idx].hp = 0;
    }
    state.side_one.get_active().hp = 400;
    state.side_one.get_active().maxhp = 400;
    state.side_two.get_active().hp = 400;
    state.side_two.get_active().maxhp = 400;

    // None and 1.0 omit field 32 (wire format unchanged)
    let base_ser = state.side_one.get_active().serialize();
    assert_eq!(base_ser.split(',').count(), 29, "base_ser={}", base_ser);
    state.side_one.get_active().eval_weight = Some(1.0);
    assert_eq!(state.side_one.get_active().serialize(), base_ser);

    // NaN omitted on serialize
    state.side_one.get_active().eval_weight = Some(f32::NAN);
    assert_eq!(state.side_one.get_active().serialize(), base_ser);

    // Clamped to 2.0 and round-tripped through State serialize/deserialize
    state.side_one.get_active().eval_weight = Some(5.0);
    let rt_clamped = Pokemon::deserialize(&state.side_one.get_active().serialize());
    assert_eq!(rt_clamped.eval_weight, Some(2.0));

    // Exact positive scaling in evaluate()
    state.side_one.get_active().eval_weight = None;
    let base_eval = evaluate(&state);
    state.side_one.get_active().eval_weight = Some(1.4);
    let ser = state.serialize();
    let rt = State::deserialize(&ser);
    assert_eq!(rt.side_one.get_active_immutable().eval_weight, Some(1.4));
    let weighted_eval = evaluate(&rt);
    assert!(
        weighted_eval > base_eval + 30.0,
        "expected weighted_eval ({}) > base_eval ({}) + 30",
        weighted_eval,
        base_eval
    );
}
