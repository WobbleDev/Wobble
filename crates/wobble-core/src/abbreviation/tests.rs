#[test]
fn expanding_initials_still_fit() {
    let name = "ﬃrst ﬃrst ﬃrst ﬃrst";
    assert!(candidates(lists_for("en"), name, &[])
        .iter()
        .all(|s| fits(s)));
}

use super::*;
use crate::abbreviation_lists::Lists;

static FIXTURE: Lists = Lists {
    language: "xx",
    words: &[
        ("maintenance", "maint."),
        ("service", "svc."),
        ("customer", "cust."),
        ("warehouse", "whse"),
        ("night", "ngt"),
        ("administración", "admón."),
    ],
    connectors: &["of", "the"],
    qualifiers: &["north", "night", "temporary"],
    acronyms: &[],
};

fn gen(name: &str) -> String {
    generate_with(&FIXTURE, name, &[], &[])
}

static ACRONYM_FIXTURE: Lists = Lists {
    language: "xx",
    words: &[("maintenance", "maint."), ("resources", "res.")],
    connectors: &["of"],
    qualifiers: &[],
    acronyms: &[
        ("back of house", "BOH"),
        ("front of house", "FOH"),
        ("human resources", "HR"),
        ("public relations", "PR"),
        ("payroll", "PR"),
    ],
};

fn gen_acr(name: &str) -> String {
    generate_with(&ACRONYM_FIXTURE, name, &[], &[])
}

fn gen_acr_in(name: &str, worksite_values: &[&str]) -> String {
    generate_with(&ACRONYM_FIXTURE, name, &[], worksite_values)
}

#[test]
fn a_name_that_fits_is_kept_whole() {
    assert_eq!(gen("Kitchen"), "Kitchen");
    assert_eq!(gen("0123456789"), "0123456789");
    assert_eq!(gen("  padded  "), "padded");
}

#[test]
fn a_abbreviation_stated_in_the_name_is_taken_only_when_its_letters_are_the_initials() {
    assert_eq!(gen("Technical Advisory Board (TAB)"), "TAB");
    assert_eq!(gen("Ward 12 (W12)"), "W12");
    assert_eq!(gen("Department of Human Resources (DHR)"), "DHR");
    assert_eq!(gen("Technical Advisory Board (North)"), "Technical…");
}

#[test]
fn words_are_shortened_one_at_a_time_largest_saving_first_and_only_as_far_as_needed() {
    // customer saves 3, service saves 3: the first of the tie goes first, and one is not enough.
    assert_eq!(gen("Customer Service"), "Cust. Svc.");
    // maintenance saves 5 and goes first; it alone fits.
    assert_eq!(gen("Maintenance Hub"), "Maint. Hub");
    // night would save only 2, so service goes first and the name already fits.
    assert_eq!(gen("Night Service"), "Night Svc.");
}

#[test]
fn a_shortened_word_keeps_the_case_of_its_source() {
    assert_eq!(gen("MAINTENANCE"), "MAINT.");
    assert_eq!(gen("maintenance"), "maint.");
    assert_eq!(gen("Maintenance"), "Maint.");
    assert_eq!(gen("MAINTENANCE HUB"), "MAINT. HUB");
}

#[test]
fn a_word_is_matched_whole_and_separators_survive() {
    assert_eq!(gen("Customer/Service"), "Cust./Svc.");
    assert_eq!(gen("Customers Desk"), "Customers…");
}

#[test]
fn three_or_four_words_become_initials_skipping_connectors() {
    assert_eq!(gen("Department of Human Resources"), "DHR");
    assert_eq!(gen("Technical Advisory Board"), "TAB");
    assert_eq!(gen("Team of Top Rated Local"), "TTRL");
    assert_eq!(gen("Équipe Avancée Rapide"), "ÉAR");
    assert_eq!(gen("Alpha Beta Gamma Delta Epsilon"), "Alpha Bet…");
}

#[test]
fn digits_and_qualifier_words_never_become_initials() {
    assert_eq!(gen("Alpha Beta Gamma 2"), "Alpha Bet…");
    assert_eq!(gen("Alpha Beta Gamma North"), "Alpha Bet…");
    assert_eq!(gen("Alpha Beta Night Gamma"), "Alpha Bet…");
}

#[test]
fn a_name_nothing_shortens_is_cut_to_nine_graphemes_and_an_ellipsis() {
    assert_eq!(gen("01234567890"), "012345678…");
    assert_eq!(gen("Customer Service North"), "Customer …");
    assert_eq!(
        gen(&format!("{}x", "e\u{301}".repeat(10))),
        format!("{}…", "\u{e9}".repeat(9))
    );
}

#[test]
fn a_name_is_normalised_before_it_is_judged() {
    // decomposed "ó" in "Administración" still finds its entry; the result is NFC.
    assert_eq!(gen("Administracio\u{301}n"), "Admón.");
}

#[test]
fn a_collision_inside_the_attribute_moves_the_generated_form_to_its_next_step() {
    assert_eq!(
        generate_with(&FIXTURE, "Customer Service", &["Cust. Svc."], &[]),
        "Customer …"
    );
    assert_eq!(
        generate_with(&FIXTURE, "Technical Advisory Board", &["tab"], &[]),
        "Technical…"
    );
    assert_eq!(
        generate_with(&FIXTURE, "Kitchen", &["kitchen"], &[]),
        "Kitchen"
    );
}

#[test]
fn only_the_lists_of_the_locale_language_apply() {
    assert_eq!(generate("es-MX", "Administración", &[], &[]), "Admón.");
    assert_eq!(generate("es", "Departamento Sur", &[], &[]), "Depto. Sur");
    assert_eq!(
        generate("es", "Dirección de Recursos Humanos", &[], &[]),
        "DRH"
    );
    assert_eq!(generate("en", "Administración", &[], &[]), "Administr…");
    assert_eq!(
        generate("en-GB", "Customer Service", &[], &[]),
        "Cust. Svc."
    );
    assert_eq!(generate("es", "Customer Service", &[], &[]), "Customer …");
    assert_eq!(generate("es", "Mantenimiento", &[], &[]), "Mant.");
    assert_eq!(generate("fr", "Maintenance", &[], &[]), "Maint.");
}

#[test]
fn a_sourced_acronym_replaces_the_whole_name() {
    assert_eq!(gen_acr("Front of House"), "FOH");
    assert_eq!(gen_acr("Human Resources"), "HR");
}

#[test]
fn a_sourced_acronym_combines_with_word_shortening_for_a_sub_phrase_inside_the_name() {
    // "Back of House" is the sourced acronym, combined with step 4 for "Maintenance".
    assert_eq!(gen_acr("Back of House Maintenance"), "BOH Maint.");
}

#[test]
fn an_acronym_is_skipped_when_a_worksite_value_literally_is_it() {
    assert_eq!(gen_acr("Public Relations"), "PR");
    assert_eq!(gen_acr_in("Public Relations", &["PR"]), "Public Re…");
}

#[test]
fn an_acronym_is_skipped_when_a_worksite_value_matches_another_expansion_of_it() {
    // "Payroll" is the acronym list's other expansion of "PR".
    assert_eq!(gen_acr_in("Public Relations", &["Payroll"]), "Public Re…");
}

#[test]
fn an_acronym_is_skipped_when_a_worksite_value_states_it_explicitly_for_something_else() {
    // "Parking Reception" states "PR" for itself, validly (its initials).
    assert_eq!(
        gen_acr_in("Public Relations", &["Parking Reception (PR)"]),
        "Public Re…"
    );
}

#[test]
fn a_skipped_acronym_falls_back_to_word_shortening() {
    assert_eq!(gen_acr_in("Human Resources", &["HR"]), "Human Res.");
}

#[test]
fn validity_counts_graphemes_of_the_normalised_trimmed_form() {
    assert!(is_valid(" KS "));
    assert!(is_valid("0123456789"));
    assert!(!is_valid("01234567890"));
    assert!(!is_valid("   "));
    assert!(is_valid(&"e\u{301}".repeat(10)));
}

#[test]
fn an_edited_form_is_kept_normalised_and_trimmed_while_anything_else_is_generated() {
    assert_eq!(
        resolve(
            "en",
            "Customer Service",
            Some(" Ke\u{301} "),
            Some(ORIGIN_EDITED),
            &[],
            &[]
        ),
        ("K\u{e9}".to_owned(), ORIGIN_EDITED.to_owned())
    );
    assert_eq!(
        resolve(
            "en",
            "Customer Service",
            Some("stale"),
            Some(ORIGIN_GENERATED),
            &[],
            &[]
        ),
        ("Cust. Svc.".to_owned(), ORIGIN_GENERATED.to_owned())
    );
}

#[test]
fn apostrophes_and_hyphens_stay_inside_their_word() {
    assert_eq!(gen("Women's Health Group"), "WHG");
    assert_eq!(gen("Women\u{2019}s Health Group"), "WHG");
    assert_eq!(gen("Self-Help Group Leaders"), "SGL");
    assert_eq!(gen("Health & Safety Team"), "HST");
    assert_eq!(gen("Health and Safety Team"), "HAST");
}

#[test]
fn a_hyphenated_name_still_has_its_words_shortened() {
    assert_eq!(gen("Customer-Service"), "Cust.-Svc.");
}

#[test]
fn the_cut_keeps_the_ninth_grapheme_even_when_it_is_a_space() {
    // The spec rule is literal (9 graphemes, then the ellipsis), and the reviewed
    // Agitations header expectation pins "Rotating …": no trimming.
    assert_eq!(gen("Customer Service North"), "Customer …");
    assert_eq!(gen("Dispatch Crew Night Shift"), "Dispatch …");
}

#[test]
fn a_qualifier_of_the_locale_language_blocks_initials() {
    assert_eq!(
        generate("es", "Dirección de Recursos Humanos", &[], &[]),
        "DRH"
    );
    assert_eq!(
        generate("es", "Dirección de Recursos Norte", &[], &[]),
        "Dirección…"
    );
    // English has no "norte" qualifier and no "de" connector: four words, initials.
    assert_eq!(
        generate("en", "Dirección de Recursos Norte", &[], &[]),
        "DDRN"
    );
}

#[test]
fn connectors_do_not_count_toward_the_word_limit_but_a_fifth_word_does() {
    assert_eq!(gen("Department of the Human Resources"), "DHR");
    assert_eq!(gen("Department of the Human Resources Services"), "DHRS");
    assert_eq!(
        gen("Department of Human Resources Services Team"),
        "Departmen…"
    );
}

#[test]
fn an_odd_locale_falls_back_to_the_language_it_names_or_english() {
    for (locale, word, form) in [
        ("es_MX", "Mantenimiento", "Mant."),
        ("ES", "Mantenimiento", "Mant."),
        ("es-419", "Mantenimiento", "Mant."),
        ("", "Maintenance", "Maint."),
        ("fr", "Maintenance", "Maint."),
        ("-", "Maintenance", "Maint."),
    ] {
        assert_eq!(generate(locale, word, &[], &[]), form, "{locale:?}");
    }
}

fn entry<'a>(name: &'a str, stored: Option<(&'a str, &'a str)>) -> Entry<'a> {
    Entry {
        name,
        form: None,
        origin: None,
        stored: stored.map(|(old, form)| (old, form, ORIGIN_GENERATED)),
    }
}

#[test]
fn a_stored_generated_form_stays_while_its_name_is_unchanged() {
    // A stored form that the lists would no longer produce is not regenerated.
    let kept = resolve_attribute(
        "en",
        &[entry(
            "Customer Service",
            Some(("Customer Service", "Cust Serv")),
        )],
        &[],
        true,
    );
    assert_eq!(kept[0].0, "Cust Serv");
    let renamed = resolve_attribute(
        "en",
        &[entry(
            "Maintenance",
            Some(("Customer Service", "Cust Serv")),
        )],
        &[],
        true,
    );
    assert_eq!(renamed[0].0, "Maint.");
}

#[test]
fn a_kept_form_gives_way_when_it_now_collides_and_new_values_do_not_move_old_ones() {
    let both = resolve_attribute(
        "en",
        &[
            entry("Kitchen", None),
            entry("Customer Service", Some(("Customer Service", "Cust Serv"))),
            entry("Customer Svc.", Some(("Customer Svc.", "Cust Serv"))),
        ],
        &[],
        true,
    );
    assert_eq!(both[1].0, "Cust Serv");
    assert_eq!(both[2].0, "Cust. Svc.");
}

#[test]
fn a_stored_acronym_regenerates_only_once_a_worksite_value_makes_it_conflict() {
    let kept = resolve_attribute(
        "en",
        &[entry("Public Relations", Some(("Public Relations", "PR")))],
        &[],
        true,
    );
    assert_eq!(kept[0].0, "PR");
    let conflicting = resolve_attribute(
        "en",
        &[entry("Public Relations", Some(("Public Relations", "PR")))],
        &["Payroll"],
        true,
    );
    assert_ne!(conflicting[0].0, "PR");
}

/// An `Entry` carrying an edited form and origin, for the `lists_current` tests: an
/// edited value is never regenerated, with or without a stored history.
fn edited_entry<'a>(name: &'a str, form: &'a str) -> Entry<'a> {
    Entry {
        name,
        form: Some(form),
        origin: Some(ORIGIN_EDITED),
        stored: Some((name, "whatever the organizer replaced", ORIGIN_EDITED)),
    }
}

#[test]
fn a_list_revision_change_regenerates_a_stored_generated_form_with_an_unchanged_name() {
    // "Cust Serv" is a stale stored form the current lists would not themselves
    // produce for "Customer Service" (ADR 0046 ticket 05: `lists_for("en")` now
    // shortens to "Cust. Svc."). With the lists current it is kept exactly as the
    // earlier `a_stored_generated_form_stays_while_its_name_is_unchanged` test
    // proves; once the bundled lists' revision has moved on, the same stale stored
    // form is no longer treated as unchanged and is regenerated.
    let stale = entry("Customer Service", Some(("Customer Service", "Cust Serv")));
    let current = resolve_attribute("en", &[stale], &[], true);
    assert_eq!(current[0].0, "Cust Serv", "unaffected while lists_current");

    let stale_again = entry("Customer Service", Some(("Customer Service", "Cust Serv")));
    let regenerated = resolve_attribute("en", &[stale_again], &[], false);
    assert_eq!(regenerated[0].0, "Cust. Svc.");
    assert_ne!(
        regenerated[0].0, "Cust Serv",
        "a list revision change must actually move the stored form, not just revalidate it"
    );
}

#[test]
fn a_list_revision_change_never_touches_an_edited_form() {
    let edited = edited_entry("Customer Service", "Whatever I Want");
    let resolved = resolve_attribute("en", &[edited], &[], false);
    assert_eq!(
        resolved[0],
        ("Whatever I Want".to_owned(), ORIGIN_EDITED.to_owned())
    );
}

#[test]
fn a_list_revision_change_regenerates_every_generated_value_of_an_attribute_at_once() {
    let resolved = resolve_attribute(
        "en",
        &[
            entry("Customer Service", Some(("Customer Service", "Cust Serv"))),
            edited_entry("Maintenance", "My Maint"),
        ],
        &[],
        false,
    );
    assert_eq!(resolved[0].0, "Cust. Svc.");
    assert_eq!(
        resolved[1],
        ("My Maint".to_owned(), ORIGIN_EDITED.to_owned())
    );
}
