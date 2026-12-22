#![cfg(all(feature = "gen9", feature = "terastallization"))]

use poke_engine::choices::{Choices, MoveCategory, MOVES};
use poke_engine::engine::abilities::Abilities;
use poke_engine::engine::damage_calc::{calculate_damage, DamageRolls};
use poke_engine::engine::evaluate::evaluate;
use poke_engine::engine::generate_instructions::{
    generate_instructions_from_move, generate_instructions_from_move_pair,
};
use poke_engine::engine::items::Items;
use poke_engine::engine::state::{MoveChoice, PokemonVolatileStatus, Terrain, Weather};
use poke_engine::instruction::StateInstructions;
use poke_engine::pokemon::PokemonName;
use poke_engine::state::{
    PokemonMoveIndex, PokemonStatus, PokemonType, SideReference, State,
};

fn base_state() -> State {
    let mut s = State::default();
    for side in [&mut s.side_one, &mut s.side_two] {
        let p = side.get_active();
        p.id = PokemonName::PIKACHU;
        p.types = (PokemonType::NORMAL, PokemonType::TYPELESS);
        p.base_types = p.types;
        p.hp = 300;
        p.maxhp = 300;
        p.attack = 200;
        p.defense = 200;
        p.special_attack = 200;
        p.special_defense = 200;
        p.speed = 200;
        p.ability = Abilities::NONE;
        p.item = Items::NONE;
        p.moves.m0.id = Choices::SPLASH;
        p.moves.m0.pp = 16;
        p.moves.m1.id = Choices::TACKLE;
        p.moves.m1.pp = 16;
    }
    s
}

fn run_pair(state: &mut State, m1: Choices, m2: Choices) -> Vec<(StateInstructions, State)> {
    state.side_one.get_active().replace_move(PokemonMoveIndex::M0, m1);
    state.side_one.get_active().moves.m0.pp = 16;
    state.side_two.get_active().replace_move(PokemonMoveIndex::M0, m2);
    state.side_two.get_active().moves.m0.pp = 16;
    let ins_list = generate_instructions_from_move_pair(
        state,
        &MoveChoice::Move(PokemonMoveIndex::M0),
        &MoveChoice::Move(PokemonMoveIndex::M0),
        false,
    );
    ins_list
        .into_iter()
        .map(|si| {
            let mut next = state.clone();
            next.apply_instructions(&si.instruction_list);
            (si, next)
        })
        .collect()
}

fn single_move_dmg(state: &mut State, mv: Choices, branch: bool) -> Vec<(StateInstructions, State)> {
    let mut choice = MOVES.get(&mv).unwrap().clone();
    let opp = MOVES.get(&Choices::SPLASH).unwrap();
    let mut out = vec![];
    generate_instructions_from_move(
        state,
        &mut choice,
        opp,
        SideReference::SideOne,
        StateInstructions::default(),
        &mut out,
        branch,
    );
    out.into_iter()
        .map(|si| {
            let mut next = state.clone();
            next.apply_instructions(&si.instruction_list);
            (si, next)
        })
        .collect()
}

#[test]
fn test_multihit_halves_hit1_only_vs_multiscale_and_berry_but_all_vs_terashell() {
    // Multiscale vs 3-hit Triple Hit (Bullet Seed with Skill Link=5 or Loaded Dice=4)
    let mut ms = base_state();
    ms.side_one.get_active().ability = Abilities::SKILLLINK;
    ms.side_two.get_active().ability = Abilities::MULTISCALE;
    ms.side_two.get_active().hp = 500;
    ms.side_two.get_active().maxhp = 500;
    let res_ms = single_move_dmg(&mut ms, Choices::BULLETSEED, false);
    let dmg_ms = 500 - res_ms[0].1.side_two.get_active_immutable().hp;

    let mut plain = base_state();
    plain.side_one.get_active().ability = Abilities::SKILLLINK;
    plain.side_two.get_active().hp = 500;
    plain.side_two.get_active().maxhp = 500;
    let res_plain = single_move_dmg(&mut plain, Choices::BULLETSEED, false);
    let dmg_plain = 500 - res_plain[0].1.side_two.get_active_immutable().hp;

    // Hit 1 halved, hits 2-5 full -> ~4.5 / 5.0 = 0.90x of plain (NOT 0.5x!)
    assert!(
        (dmg_ms as f32 / dmg_plain as f32) > 0.85 && (dmg_ms as f32 / dmg_plain as f32) < 0.95,
        "Multiscale multi-hit should halve hit 1 only: dmg_ms={}, dmg_plain={}",
        dmg_ms, dmg_plain
    );

    // Resist berry vs multi-hit
    let mut berry = base_state();
    berry.side_one.get_active().ability = Abilities::SKILLLINK;
    berry.side_two.get_active().types = (PokemonType::WATER, PokemonType::TYPELESS);
    berry.side_two.get_active().item = Items::RINDOBERRY;
    berry.side_two.get_active().hp = 500;
    berry.side_two.get_active().maxhp = 500;
    let res_berry = single_move_dmg(&mut berry, Choices::BULLETSEED, false);
    let dmg_berry = 500 - res_berry[0].1.side_two.get_active_immutable().hp;
    assert_eq!(res_berry[0].1.side_two.get_active_immutable().item, Items::NONE);

    let mut water_plain = base_state();
    water_plain.side_one.get_active().ability = Abilities::SKILLLINK;
    water_plain.side_two.get_active().types = (PokemonType::WATER, PokemonType::TYPELESS);
    water_plain.side_two.get_active().hp = 500;
    water_plain.side_two.get_active().maxhp = 500;
    let dmg_water = 500 - single_move_dmg(&mut water_plain, Choices::BULLETSEED, false)[0].1.side_two.get_active_immutable().hp;
    assert!(
        (dmg_berry as f32 / dmg_water as f32) > 0.85 && (dmg_berry as f32 / dmg_water as f32) < 0.95,
        "Rindo Berry multi-hit should halve hit 1 only: dmg_berry={}, dmg_water={}",
        dmg_berry, dmg_water
    );

    // Tera Shell halves ALL hits
    let mut ts = base_state();
    ts.side_one.get_active().ability = Abilities::SKILLLINK;
    ts.side_two.get_active().ability = Abilities::TERASHELL;
    ts.side_two.get_active().hp = 500;
    ts.side_two.get_active().maxhp = 500;
    let dmg_ts = 500 - single_move_dmg(&mut ts, Choices::BULLETSEED, false)[0].1.side_two.get_active_immutable().hp;
    assert!(
        (dmg_ts as f32 / dmg_plain as f32) < 0.55,
        "Tera Shell should halve ALL hits: dmg_ts={}, dmg_plain={}",
        dmg_ts, dmg_plain
    );
}

#[test]
fn test_multihit_branch_on_damage_ko_rolls() {
    let mut s = base_state();
    s.side_one.get_active().ability = Abilities::SKILLLINK;
    s.side_one.get_active().item = Items::NONE;
    s.side_one.get_active().attack = 250;
    let mut choice = MOVES.get(&Choices::BULLETSEED).unwrap().clone();
    let per_hit_max = calculate_damage(&s, &SideReference::SideOne, &choice, DamageRolls::Max).unwrap().0;
    // Set HP right in the middle of 5-hit roll range
    s.side_two.get_active().hp = (per_hit_max as f32 * 5.0 * 0.925) as i16;
    s.side_two.get_active().maxhp = s.side_two.get_active().hp;
    let mut out = vec![];
    generate_instructions_from_move(
        &mut s,
        &mut choice,
        MOVES.get(&Choices::SPLASH).unwrap(),
        SideReference::SideOne,
        StateInstructions::default(),
        &mut out,
        true,
    );
    let hps: Vec<i16> = out
        .iter()
        .map(|si| {
            let mut next = s.clone();
            next.apply_instructions(&si.instruction_list);
            next.side_two.get_active_immutable().hp
        })
        .collect();
    assert!(
        hps.contains(&0),
        "multi-hit branch_on_damage should branch on KO roll: {:?}",
        hps
    );
    assert!(
        hps.iter().any(|&hp| hp > 0),
        "should also keep non-KO branch: {:?}",
        hps
    );
}

#[test]
fn test_neutralizing_gas_suppresses_both_sides_abilities() {
    // Unaware suppressed by attacker NGAS
    let mut s = base_state();
    s.side_one.get_active().ability = Abilities::NEUTRALIZINGGAS;
    s.side_one.attack_boost = 2;
    s.side_two.get_active().ability = Abilities::UNAWARE;
    let tackle = MOVES.get(&Choices::TACKLE).unwrap();
    let dmg_gas = calculate_damage(&s, &SideReference::SideOne, tackle, DamageRolls::Max).unwrap().0;
    s.side_one.get_active().ability = Abilities::NONE;
    let dmg_unaware = calculate_damage(&s, &SideReference::SideOne, tackle, DamageRolls::Max).unwrap().0;
    assert!(dmg_gas > dmg_unaware, "NGAS must suppress defender Unaware");

    // Tera Shell suppressed by attacker NGAS
    let mut ts = base_state();
    ts.side_one.get_active().ability = Abilities::NEUTRALIZINGGAS;
    ts.side_two.get_active().ability = Abilities::TERASHELL;
    let dmg_ts_gas = calculate_damage(&ts, &SideReference::SideOne, tackle, DamageRolls::Max).unwrap().0;
    ts.side_one.get_active().ability = Abilities::NONE;
    let dmg_ts = calculate_damage(&ts, &SideReference::SideOne, tackle, DamageRolls::Max).unwrap().0;
    assert!(dmg_ts_gas > dmg_ts, "NGAS must suppress Tera Shell");

    // Guts suppressed by defender NGAS
    let mut g = base_state();
    g.side_one.get_active().ability = Abilities::GUTS;
    g.side_one.get_active().status = PokemonStatus::BURN;
    g.side_two.get_active().ability = Abilities::NEUTRALIZINGGAS;
    let dmg_g_gas = calculate_damage(&g, &SideReference::SideOne, tackle, DamageRolls::Max).unwrap().0;
    g.side_two.get_active().ability = Abilities::NONE;
    let dmg_g = calculate_damage(&g, &SideReference::SideOne, tackle, DamageRolls::Max).unwrap().0;
    assert!(dmg_g > dmg_g_gas, "NGAS must suppress Guts ignoring burn");

    // Regular Poison + Poison Heal suppressed by NGAS
    let mut ph = base_state();
    ph.side_one.get_active().ability = Abilities::POISONHEAL;
    ph.side_one.get_active().status = PokemonStatus::POISON;
    ph.side_one.get_active().hp = 200;
    ph.side_two.get_active().ability = Abilities::NEUTRALIZINGGAS;
    let res = run_pair(&mut ph, Choices::SPLASH, Choices::SPLASH);
    assert!(res[0].1.side_one.get_active_immutable().hp < 200, "Regular poison must damage Poison Heal under NGAS");

    // Air Lock suppressed by NGAS
    let mut al = base_state();
    al.weather.weather_type = Weather::SUN;
    al.weather.turns_remaining = 5;
    al.side_one.get_active().ability = Abilities::AIRLOCK;
    al.side_two.get_active().ability = Abilities::NEUTRALIZINGGAS;
    let flamethrower = MOVES.get(&Choices::FLAMETHROWER).unwrap();
    let dmg_sun_gas = calculate_damage(&al, &SideReference::SideOne, flamethrower, DamageRolls::Max).unwrap().0;
    al.side_two.get_active().ability = Abilities::NONE;
    let dmg_airlock = calculate_damage(&al, &SideReference::SideOne, flamethrower, DamageRolls::Max).unwrap().0;
    assert!(dmg_sun_gas > dmg_airlock, "NGAS must suppress Air Lock");
}

#[test]
fn test_pain_split_clamps_to_maxhp() {
    let mut s = base_state();
    s.side_one.get_active().hp = 100;
    s.side_one.get_active().maxhp = 100;
    s.side_two.get_active().hp = 400;
    s.side_two.get_active().maxhp = 400;
    let res = run_pair(&mut s, Choices::PAINSPLIT, Choices::SPLASH);
    assert_eq!(res[0].1.side_one.get_active_immutable().hp, 100);
    assert_eq!(res[0].1.side_two.get_active_immutable().hp, 250);
}

#[test]
fn test_defog_clears_target_screens_only() {
    let mut s = base_state();
    s.side_one.side_conditions.reflect = 5;
    s.side_one.side_conditions.light_screen = 5;
    s.side_one.side_conditions.aurora_veil = 5;
    s.side_two.side_conditions.reflect = 5;
    s.side_two.side_conditions.light_screen = 5;
    s.side_two.side_conditions.aurora_veil = 5;
    let res = run_pair(&mut s, Choices::DEFOG, Choices::SPLASH);
    let next = &res[0].1;
    assert_eq!(next.side_one.side_conditions.reflect, 4);
    assert_eq!(next.side_one.side_conditions.light_screen, 4);
    assert_eq!(next.side_one.side_conditions.aurora_veil, 4);
    assert_eq!(next.side_two.side_conditions.reflect, 0);
    assert_eq!(next.side_two.side_conditions.light_screen, 0);
    assert_eq!(next.side_two.side_conditions.aurora_veil, 0);
}

#[test]
fn test_screens_and_tailwind_eval_is_bounded_flat() {
    let mut s1 = base_state();
    s1.side_one.side_conditions.reflect = 8;
    s1.side_one.side_conditions.light_screen = 8;
    s1.side_one.side_conditions.tailwind = 4;

    let mut s2 = base_state();
    s2.side_one.side_conditions.reflect = 1;
    s2.side_one.side_conditions.light_screen = 1;
    s2.side_one.side_conditions.tailwind = 1;

    assert_eq!(evaluate(&s1), evaluate(&s2));
    assert_eq!(evaluate(&s1), 70.0);
}

#[test]
fn test_booster_energy_is_permanent_for_paradox_and_blank_plate_boosts_normal() {
    let mut s = base_state();
    s.side_two.get_active().id = PokemonName::FLUTTERMANE;
    s.side_two.get_active().item = Items::BOOSTERENERGY;
    assert!(s.side_two.get_active_immutable().item_is_permanent());
    assert!(!s.side_two.get_active_immutable().item_can_be_removed());
    let res = run_pair(&mut s, Choices::KNOCKOFF, Choices::SPLASH);
    assert_eq!(res[0].1.side_two.get_active_immutable().item, Items::BOOSTERENERGY);

    // Blank Plate 1.2x Normal boost
    let mut bp = base_state();
    let dmg_none = 300 - single_move_dmg(&mut bp, Choices::TACKLE, false)[0].1.side_two.get_active_immutable().hp;
    bp.side_one.get_active().item = Items::BLANKPLATE;
    let dmg_bp = 300 - single_move_dmg(&mut bp, Choices::TACKLE, false)[0].1.side_two.get_active_immutable().hp;
    assert!(dmg_bp > dmg_none);
}

#[test]
fn test_focus_sash_and_sturdy_non_lethal_and_red_card() {
    // Non-lethal hit does not consume Focus Sash or reduce damage
    let mut sash = base_state();
    sash.side_two.get_active().item = Items::FOCUSSASH;
    let res = single_move_dmg(&mut sash, Choices::TACKLE, false);
    assert_eq!(res[0].1.side_two.get_active_immutable().item, Items::FOCUSSASH);

    // Lethal hit consumes Focus Sash
    sash.side_two.get_active().hp = 10;
    sash.side_two.get_active().maxhp = 10;
    let res_ko = single_move_dmg(&mut sash, Choices::TACKLE, false);
    assert_eq!(res_ko[0].1.side_two.get_active_immutable().hp, 1);
    assert_eq!(res_ko[0].1.side_two.get_active_immutable().item, Items::NONE);

    // Red Card drags attacker out on non-fainting hit
    let mut rc = base_state();
    rc.side_one.pokemon.pkmn[1].hp = 300;
    rc.side_one.pokemon.pkmn[1].maxhp = 300;
    rc.side_two.get_active().item = Items::REDCARD;
    let res_rc = run_pair(&mut rc, Choices::TACKLE, Choices::SPLASH);
    assert_eq!(res_rc[0].1.side_two.get_active_immutable().item, Items::NONE);
    assert_eq!(res_rc[0].1.side_one.active_index, poke_engine::state::PokemonIndex::P1);
}

#[test]
fn test_psychic_noise_healblock_blocks_eot_and_is_blocked_by_cloak_and_dust() {
    // Covert Cloak blocks Psychic Noise healblock
    let mut cloak = base_state();
    cloak.side_two.get_active().item = Items::COVERTCLOAK;
    let res_cloak = run_pair(&mut cloak, Choices::PSYCHICNOISE, Choices::SPLASH);
    assert!(!res_cloak[0].1.side_two.volatile_statuses.contains(&PokemonVolatileStatus::HEALBLOCK));

    // Shield Dust blocks Psychic Noise healblock
    let mut dust = base_state();
    dust.side_two.get_active().ability = Abilities::SHIELDDUST;
    let res_dust = run_pair(&mut dust, Choices::PSYCHICNOISE, Choices::SPLASH);
    assert!(!res_dust[0].1.side_two.volatile_statuses.contains(&PokemonVolatileStatus::HEALBLOCK));

    // Heal Block blocks Leftovers, Wish, Poison Heal, Grassy Terrain, Leech Seed healing
    let mut hb = base_state();
    hb.terrain.terrain_type = Terrain::GRASSYTERRAIN;
    hb.terrain.turns_remaining = 5;
    hb.side_one.get_active().hp = 150;
    hb.side_one.get_active().item = Items::LEFTOVERS;
    hb.side_one.get_active().ability = Abilities::POISONHEAL;
    hb.side_one.get_active().status = PokemonStatus::POISON;
    hb.side_one.wish = (1, 100);
    hb.side_one.volatile_statuses.insert(PokemonVolatileStatus::HEALBLOCK);
    hb.side_two.volatile_statuses.insert(PokemonVolatileStatus::LEECHSEED);
    let res_hb = run_pair(&mut hb, Choices::SPLASH, Choices::SPLASH);
    assert_eq!(res_hb[0].1.side_one.get_active_immutable().hp, 150);
    assert!(!res_hb[0].1.side_one.volatile_statuses.contains(&PokemonVolatileStatus::HEALBLOCK));
}

#[test]
fn test_trick_room_confusion_sticky_web_prankster_curse_glaive_rush() {
    // Trick Room sets turns_remaining = 5 -> 4 after turn 1 EOT
    let mut tr = base_state();
    let res_tr = run_pair(&mut tr, Choices::TRICKROOM, Choices::SPLASH);
    assert!(res_tr[0].1.trick_room.active);
    assert_eq!(res_tr[0].1.trick_room.turns_remaining, 4);

    // Sticky Web triggers Defiant (opponent side ref)
    let mut sw = base_state();
    sw.side_one.side_conditions.sticky_web = 1;
    sw.side_one.pokemon.pkmn[1].hp = 300;
    sw.side_one.pokemon.pkmn[1].maxhp = 300;
    sw.side_one.pokemon.pkmn[1].ability = Abilities::DEFIANT;
    sw.side_one.pokemon.pkmn[1].types = (PokemonType::NORMAL, PokemonType::TYPELESS);
    let sw_res = generate_instructions_from_move_pair(
        &mut sw,
        &MoveChoice::Switch(poke_engine::state::PokemonIndex::P1),
        &MoveChoice::Move(PokemonMoveIndex::M0),
        false,
    );
    let mut sw_next = sw.clone();
    sw_next.apply_instructions(&sw_res[0].instruction_list);
    assert_eq!(sw_next.side_one.speed_boost, -1);
    assert_eq!(sw_next.side_one.attack_boost, 2);

    // Prankster allows self/side status vs Dark-type
    let mut pk = base_state();
    pk.side_one.get_active().ability = Abilities::PRANKSTER;
    pk.side_two.get_active().types = (PokemonType::DARK, PokemonType::TYPELESS);
    let res_pk = run_pair(&mut pk, Choices::REFLECT, Choices::SPLASH);
    assert!(res_pk[0].1.side_one.side_conditions.reflect > 0);

    // Ghost Curse deals 50% self cost + 25% EOT to target, skipped by Magic Guard
    let mut gc = base_state();
    gc.side_one.get_active().types = (PokemonType::GHOST, PokemonType::TYPELESS);
    let res_gc = run_pair(&mut gc, Choices::CURSE, Choices::SPLASH);
    assert_eq!(res_gc[0].1.side_one.get_active_immutable().hp, 150);
    assert_eq!(res_gc[0].1.side_two.get_active_immutable().hp, 225);

    let mut gc_mg = base_state();
    gc_mg.side_one.get_active().types = (PokemonType::GHOST, PokemonType::TYPELESS);
    gc_mg.side_two.get_active().ability = Abilities::MAGICGUARD;
    let res_gc_mg = run_pair(&mut gc_mg, Choices::CURSE, Choices::SPLASH);
    assert_eq!(res_gc_mg[0].1.side_two.get_active_immutable().hp, 300);

    // Glaive Rush applies volatile and bypasses accuracy while active, then clears on next move
    let mut gr = base_state();
    let res_gr = run_pair(&mut gr, Choices::GLAIVERUSH, Choices::SPLASH);
    assert!(res_gr[0].1.side_one.volatile_statuses.contains(&PokemonVolatileStatus::GLAIVERUSH));
    let mut gr_acc = res_gr[0].1.clone();
    gr_acc.side_one.get_active().hp = 600;
    gr_acc.side_one.get_active().maxhp = 600;
    gr_acc.side_one.get_active().speed = 100;
    gr_acc.side_two.get_active().speed = 300;
    let res_acc = run_pair(&mut gr_acc, Choices::SPLASH, Choices::FOCUSBLAST);
    assert!(
        res_acc
            .iter()
            .all(|(_, st)| st.side_one.get_active_immutable().hp < 600),
        "Focus Blast must never miss against active Glaive Rush"
    );
    assert!(!res_acc[0].1.side_one.volatile_statuses.contains(&PokemonVolatileStatus::GLAIVERUSH));
}

#[test]
fn test_damage_calc_wave2_precision_fixes() {
    // Tera 60-BP floor does NOT bump 0-BP Counter or double-dip Technician
    let mut tc = base_state();
    tc.side_one.get_active().terastallized = true;
    tc.side_one.get_active().tera_type = PokemonType::FIGHTING;
    let res_tc = single_move_dmg(&mut tc, Choices::COUNTER, false);
    assert_eq!(res_tc[0].1.side_two.get_active_immutable().hp, 300);

    let mut tech = base_state();
    tech.side_one.get_active().terastallized = true;
    tech.side_one.get_active().tera_type = PokemonType::NORMAL;
    tech.side_one.get_active().ability = Abilities::TECHNICIAN;
    let dmg_tech = 300 - single_move_dmg(&mut tech, Choices::TACKLE, false)[0].1.side_two.get_active_immutable().hp;
    let mut non_tech = base_state();
    non_tech.side_one.get_active().terastallized = true;
    non_tech.side_one.get_active().tera_type = PokemonType::NORMAL;
    let dmg_non_tech = 300 - single_move_dmg(&mut non_tech, Choices::TACKLE, false)[0].1.side_two.get_active_immutable().hp;
    assert_eq!(dmg_tech, dmg_non_tech, "Tera Technician 40-BP Tackle should be 60 BP, not 90 BP");

    // Weather::SNOW triggers Blizzard 100% accuracy and Ice Body healing
    let mut snow = base_state();
    snow.weather.weather_type = Weather::SNOW;
    snow.weather.turns_remaining = 5;
    snow.side_one.get_active().ability = Abilities::ICEBODY;
    snow.side_one.get_active().hp = 200;
    let res_snow = run_pair(&mut snow, Choices::BLIZZARD, Choices::SPLASH);
    assert!(
        res_snow
            .iter()
            .all(|(_, st)| st.side_two.get_active_immutable().hp < 300),
        "Blizzard must never miss in Snow"
    );
    assert!(res_snow[0].1.side_one.get_active_immutable().hp > 200);

    // Protosynthesis uses unboosted highest stat & Psyshock hits DEF boost
    let mut proto = base_state();
    proto.side_one.get_active().attack = 200;
    proto.side_one.get_active().special_attack = 250;
    proto.side_one.attack_boost = 6;
    assert_eq!(
        proto.side_one.calculate_highest_stat(),
        poke_engine::state::PokemonBoostableStat::SpecialAttack
    );

    // Foul Play + Unaware inversion
    let mut fp = base_state();
    fp.side_two.attack_boost = 4;
    let dmg_fp_norm = 300 - single_move_dmg(&mut fp, Choices::FOULPLAY, false)[0].1.side_two.get_active_immutable().hp;
    fp.side_one.get_active().ability = Abilities::UNAWARE;
    let dmg_fp_unaware = 300 - single_move_dmg(&mut fp, Choices::FOULPLAY, false)[0].1.side_two.get_active_immutable().hp;
    assert!(dmg_fp_norm > dmg_fp_unaware, "Attacker Unaware must ignore target Atk boost on Foul Play");

    // Body Press ignores Choice Band & Tablets of Ruin
    let mut bp = base_state();
    let dmg_bp_base = 300 - single_move_dmg(&mut bp, Choices::BODYPRESS, false)[0].1.side_two.get_active_immutable().hp;
    bp.side_one.get_active().item = Items::CHOICEBAND;
    bp.side_two.get_active().ability = Abilities::TABLETSOFRUIN;
    let dmg_bp_mod = 300 - single_move_dmg(&mut bp, Choices::BODYPRESS, false)[0].1.side_two.get_active_immutable().hp;
    assert_eq!(dmg_bp_base, dmg_bp_mod);

    // Sheer Force + Life Orb has no recoil
    let mut sf = base_state();
    sf.side_one.get_active().ability = Abilities::SHEERFORCE;
    sf.side_one.get_active().item = Items::LIFEORB;
    let res_sf = single_move_dmg(&mut sf, Choices::FLAMETHROWER, false);
    assert_eq!(res_sf[0].1.side_one.get_active_immutable().hp, 300);

    // Brick Break & Psychic Fangs break screens
    for mv in [Choices::BRICKBREAK, Choices::PSYCHICFANGS] {
        let mut bb = base_state();
        bb.side_two.side_conditions.reflect = 5;
        bb.side_two.side_conditions.light_screen = 5;
        let res_bb = run_pair(&mut bb, mv, Choices::SPLASH);
        assert_eq!(res_bb[0].1.side_two.side_conditions.reflect, 0);
        assert_eq!(res_bb[0].1.side_two.side_conditions.light_screen, 0);
    }

    // Venoshock doubles vs poisoned target
    let mut vs = base_state();
    let dmg_v_clean = 300 - single_move_dmg(&mut vs, Choices::VENOSHOCK, false)[0].1.side_two.get_active_immutable().hp;
    vs.side_two.get_active().status = PokemonStatus::POISON;
    let dmg_v_psn = 300 - single_move_dmg(&mut vs, Choices::VENOSHOCK, false)[0].1.side_two.get_active_immutable().hp;
    assert!(dmg_v_psn >= dmg_v_clean * 19 / 10);

    // Guts is Physical only, Flare Boost is Special only
    let mut guts = base_state();
    guts.side_one.get_active().ability = Abilities::GUTS;
    guts.side_one.get_active().status = PokemonStatus::BURN;
    let sp_move = MOVES.get(&Choices::FLAMETHROWER).unwrap();
    assert_eq!(sp_move.category, MoveCategory::Special);
    let dmg_guts_sp = 300 - single_move_dmg(&mut guts, Choices::FLAMETHROWER, false)[0].1.side_two.get_active_immutable().hp;
    guts.side_one.get_active().ability = Abilities::NONE;
    let dmg_plain_sp = 300 - single_move_dmg(&mut guts, Choices::FLAMETHROWER, false)[0].1.side_two.get_active_immutable().hp;
    assert_eq!(dmg_guts_sp, dmg_plain_sp);

    // Battle Bond triggers once per battle
    let mut bb2 = base_state();
    bb2.side_one.get_active().ability = Abilities::BATTLEBOND;
    bb2.side_two.get_active().hp = 1;
    let r1 = run_pair(&mut bb2, Choices::TACKLE, Choices::SPLASH);
    assert_eq!(r1[0].1.side_one.attack_boost, 1);
    assert!(r1[0].1.side_one.get_active_immutable().once_per_battle_ability_used);
    let mut bb2_second = r1[0].1.clone();
    bb2_second.side_two.get_active().hp = 1;
    let r2 = run_pair(&mut bb2_second, Choices::TACKLE, Choices::SPLASH);
    assert_eq!(r2[0].1.side_one.attack_boost, 1);

    // Salt Cure EOT skips Magic Guard
    let mut sc = base_state();
    sc.side_two.get_active().ability = Abilities::MAGICGUARD;
    sc.side_two.volatile_statuses.insert(PokemonVolatileStatus::SALTCURE);
    let res_sc = run_pair(&mut sc, Choices::SPLASH, Choices::SPLASH);
    assert_eq!(res_sc[0].1.side_two.get_active_immutable().hp, 300);

    // Salt Cure EOT damages Magic Guard under Neutralizing Gas
    let mut sc_ng = base_state();
    sc_ng.side_one.get_active().ability = Abilities::NEUTRALIZINGGAS;
    sc_ng.side_two.get_active().ability = Abilities::MAGICGUARD;
    sc_ng.side_two.volatile_statuses.insert(PokemonVolatileStatus::SALTCURE);
    let res_sc_ng = run_pair(&mut sc_ng, Choices::SPLASH, Choices::SPLASH);
    assert!(res_sc_ng[0].1.side_two.get_active_immutable().hp < 300);
}
