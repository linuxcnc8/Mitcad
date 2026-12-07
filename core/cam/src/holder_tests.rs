// SPDX-License-Identifier: MIT
use super::*;

#[test]
fn a_bt40_er32_holder_is_its_nut_a_cone_and_the_flange() {
    let h = make_holder("BT40", "ER32", 70.0).unwrap();
    assert_eq!(h.name, "BT40-ER32-70");
    assert_eq!(h.kind, HolderKind::ColletChuck);
    assert_eq!(h.grips, [2.0, 20.0]);
    // Nut Ø50 up to the 45° cone, which meets the Ø63 flange 27 mm below
    // the gauge line.
    assert_eq!(
        h.profile,
        vec![
            [0.0, 0.0],
            [25.0, 0.0],
            [25.0, 36.5],
            [31.5, 43.0],
            [31.5, 70.0],
            [0.0, 70.0]
        ]
    );
    assert_eq!(h.radius(), 31.5);
}

#[test]
fn every_outline_starts_and_ends_on_the_axis_and_never_goes_down() {
    for h in standard_holders() {
        let p = &h.profile;
        assert_eq!(p.first(), Some(&[0.0, 0.0]), "{}", h.name);
        assert_eq!(p.last(), Some(&[0.0, h.gauge_length]), "{}", h.name);
        assert!(
            p.windows(2).all(|w| w[1][1] >= w[0][1] - 1e-9),
            "{}: {p:?}",
            h.name
        );
        // Never narrower than the nut anywhere below the flange.
        let s = SYSTEMS.iter().find(|s| s.name == h.system).unwrap();
        assert!(h.radius() >= s.nose_diameter / 2.0 - 1e-9, "{}", h.name);
    }
}

#[test]
fn the_standard_list_has_the_shops_holders_once_each_by_taper() {
    let list = standard_holders();
    let names: Vec<&str> = list.iter().map(|h| h.name.as_str()).collect();
    for wanted in [
        "BT40-ER16-70",
        "BT40-ER25-70",
        "BT40-ER32-70",
        "BT40-ER40-70",
        "BT40-DC16-82",
        "BT40-APU13-110",
        "BT50-ER40-100",
        "BT50-APU16-140",
        "BT30-ER20-60",
        "TTS-ER20-52",
    ] {
        assert!(names.contains(&wanted), "{wanted} in {names:?}");
    }
    let mut unique = names.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), names.len());
    assert!(names[0].starts_with("BT30") && names.last().unwrap().starts_with("TTS"));
}

#[test]
fn a_nut_wider_than_the_flange_steps_in_at_the_flange() {
    let h = make_holder("BT30", "ER32", 60.0).unwrap();
    assert_eq!(
        h.profile,
        vec![
            [0.0, 0.0],
            [25.0, 0.0],
            [25.0, 38.0],
            [23.0, 38.0],
            [23.0, 60.0],
            [0.0, 60.0]
        ]
    );
}

#[test]
fn the_shops_dc16_is_32_mm_straight_up_to_the_flange() {
    let h = make_holder("BT40", "DC16", 82.0).unwrap();
    assert_eq!(
        h.profile,
        vec![
            [0.0, 0.0],
            [16.0, 0.0],
            [16.0, 55.0],
            [31.5, 55.0],
            [31.5, 82.0],
            [0.0, 82.0]
        ]
    );
    assert_eq!(
        library_holder("BT40 DC16").unwrap().unwrap().name,
        "BT40-DC16-82"
    );
    assert!(make_holder("BT40", "DC16", 81.0).is_err());
}

#[test]
fn a_tts_holder_is_as_wide_as_its_nut_all_the_way() {
    let h = make_holder("TTS", "ER20", 52.0).unwrap();
    assert_eq!(
        h.profile,
        vec![[0.0, 0.0], [17.5, 0.0], [17.5, 52.0], [0.0, 52.0]]
    );
}

#[test]
fn names_are_read_in_any_spelling_and_other_names_are_not_library_holders() {
    let read = |n: &str| library_holder(n).unwrap().unwrap().name;
    assert_eq!(read("BT40-ER32-70"), "BT40-ER32-70");
    assert_eq!(read("bt40 er32 70mm"), "BT40-ER32-70");
    assert_eq!(read("BT 40 ER 32 85"), "BT40-ER32-85");
    // No gauge length: the common one, else the shortest rounded up.
    assert_eq!(read("BT50 ER40"), "BT50-ER40-100");
    assert_eq!(read("BT30-ER11"), "BT30-ER11-60");
}

#[test]
fn names_in_other_words_are_not_library_holders() {
    for free in [
        "",
        "ER32",
        "BT40",
        "BT40 shell mill arbor",
        "Shrink fit",
        "CAT40-ER32-70",
        "BT40-ER32-70 Haimer",
        "BT40-ER32-long",
    ] {
        assert!(library_holder(free).is_none(), "{free}");
    }
}

#[test]
fn a_library_name_the_library_cannot_make_is_refused_in_words() {
    let refused = |n: &str| library_holder(n).unwrap().unwrap_err();
    assert_eq!(
        refused("BT30-ER50-100"),
        "The holder library has no ER50 on BT30: it has ER11, ER16, ER20, ER25, ER32, APU13."
    );
    assert_eq!(
        refused("BT40-ER32-50"),
        "A BT40 ER32 holder needs a gauge length of 63.5 to 400 mm."
    );
    // No gauge length on a taper the system is not on: still the system's
    // refusal.
    assert!(refused("TTS ER40").starts_with("The holder library has no ER40 on TTS"));
}

#[test]
fn a_shank_outside_the_collet_range_is_said() {
    let h = make_holder("BT40", "ER32", 70.0).unwrap();
    assert_eq!(h.fit(12.0), None);
    assert_eq!(h.fit(20.0), None);
    assert_eq!(
        h.fit(25.0).as_deref(),
        Some("BT40-ER32-70 grips shanks of 2 to 20 mm, not 25 mm.")
    );
}
