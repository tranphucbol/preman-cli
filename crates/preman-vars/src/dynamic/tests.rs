use super::*;

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

#[test]
fn given_a_typo_of_a_supported_name_when_detailed_then_it_suggests_the_name() -> Result<(), String>
{
    let details = unsupported_dynamic_variable_details("$randomEmial".to_owned())?; // recorded-literal: the typo test/dynamic.test.ts asks about
    assert_eq!(details.len(), 1);
    assert!(details[0].contains("{{$randomEmail}}"));
    Ok(())
}

#[test]
fn given_a_name_far_from_any_when_detailed_then_it_counts_the_supported_names() -> Result<(), String>
{
    let count = supported_dynamic_variables()?.len();
    let details = unsupported_dynamic_variable_details("$zzzzzzzzzzzzzzzz".to_owned())?; // recorded-literal: the far name test/dynamic.test.ts asks about
    assert_eq!(
        details,
        vec![format!("{count} dynamic variables are supported")]
    );
    Ok(())
}

#[test]
fn given_the_tables_when_listed_then_names_are_unique_and_sorted() -> Result<(), String> {
    let names = supported_dynamic_variables()?;
    assert!(names.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(
        names.len(),
        GENERATOR_TABLES
            .iter()
            .map(|table| table.len())
            .sum::<usize>()
    );
    assert!(
        names
            .iter()
            .all(|name| is_dynamic_variable(name.clone()).unwrap_or(false))
    );
    Ok(())
}

#[test]
fn given_every_listed_name_when_checked_then_each_is_supported() -> Result<(), String> {
    for name in supported_dynamic_variables()? {
        assert!(is_supported_dynamic_variable(name.clone())?);
        assert!(!is_supported_dynamic_variable(name.to_uppercase())?);
    }
    assert!(!is_supported_dynamic_variable("constructor".to_owned())?); // recorded-literal: an Object.prototype key hasOwn must not see
    Ok(())
}

#[test]
fn given_ties_when_ranked_then_collation_order_breaks_them() -> Result<(), String> {
    let ranked = nearest_names("x".to_owned(), strings(&["b", "B", "a", "á", "A"]))?;
    assert_eq!(ranked, strings(&["a", "A", "á", "b", "B"]));
    Ok(())
}

#[test]
fn given_more_than_five_matches_when_ranked_then_the_closest_five_remain() -> Result<(), String> {
    let ranked = nearest_names(
        "abc".to_owned(),
        strings(&["zzzz", "abd", "ab", "abc", "a", "xbc", "abcd"]),
    )?;
    assert_eq!(ranked.len(), MAX_SUGGESTIONS);
    assert_eq!(ranked[0], "abc");
    assert!(!ranked.contains(&"zzzz".to_owned()));
    Ok(())
}

#[test]
fn given_astral_characters_when_measured_then_each_code_unit_counts() {
    let emoji = units("\u{1F600}");
    assert_eq!(edit_distance(&emoji, &[]), 2);
    assert_eq!(edit_distance(&units("kitten"), &units("sitting")), 3);
}
