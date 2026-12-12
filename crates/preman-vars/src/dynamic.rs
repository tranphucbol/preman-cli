//! The Rust port of `packages/core/src/vars/dynamic/`.
//!
//! The generators themselves stay in TypeScript: they are faker-js v9 calls whose output is random
//! and which no Rust crate reproduces. What is ported is the deterministic half: which names
//! exist, and what preman suggests for a name that does not.

#![forbid(unsafe_code)]

use std::cmp::Ordering;
use std::sync::LazyLock;

use icu_collator::options::CollatorOptions;
use icu_collator::{Collator, CollatorBorrowed};

const MAX_SUGGESTIONS: usize = 5;
const MAX_DISTANCE: usize = 4;
const DYNAMIC_PREFIX: &str = "$";

/// Every generator name, table by table in the order `index.ts` assembles them.
const GENERATOR_TABLES: &[&[&str]] = &[
    &[
        "$guid",
        "$randomUUID",
        "$timestamp",
        "$isoTimestamp",
        "$randomInt",
    ],
    &[
        "$randomWord",
        "$randomWords",
        "$randomPhrase",
        "$randomNoun",
        "$randomVerb",
        "$randomIngverb",
        "$randomAdjective",
        "$randomLoremWord",
        "$randomLoremWords",
        "$randomLoremSentence",
        "$randomLoremSentences",
        "$randomLoremParagraph",
        "$randomLoremParagraphs",
        "$randomLoremText",
        "$randomLoremSlug",
        "$randomLoremLines",
    ],
    &[
        "$randomFirstName",
        "$randomLastName",
        "$randomFullName",
        "$randomNamePrefix",
        "$randomNameSuffix",
        "$randomJobArea",
        "$randomJobDescriptor",
        "$randomJobTitle",
        "$randomJobType",
    ],
    &[
        "$randomStreetName",
        "$randomStreetAddress",
        "$randomCity",
        "$randomCountry",
        "$randomCountryCode",
        "$randomZipCode",
        "$randomLatitude",
        "$randomLongitude",
    ],
    &[
        "$randomPhoneNumber",
        "$randomPhoneNumberExt",
        "$randomPhoneFormats",
    ],
    &[
        "$randomEmail",
        "$randomExampleEmail",
        "$randomUserName",
        "$randomPassword",
        "$randomUrl",
        "$randomDomainName",
        "$randomDomainSuffix",
        "$randomDomainWord",
        "$randomIP",
        "$randomIPV6",
        "$randomMACAddress",
        "$randomUserAgent",
        "$randomLocale",
        "$randomProtocol",
        "$randomSemver",
    ],
    &[
        "$randomBankAccount",
        "$randomBankAccountName",
        "$randomCreditCardMask",
        "$randomBankAccountBic",
        "$randomBankAccountIban",
        "$randomTransactionType",
        "$randomCurrencyCode",
        "$randomCurrencyName",
        "$randomCurrencySymbol",
        "$randomBitcoin",
        "$randomPrice",
        "$randomProduct",
        "$randomProductAdjective",
        "$randomProductMaterial",
        "$randomProductName",
        "$randomDepartment",
        "$randomCompanyName",
        "$randomCompanySuffix",
        "$randomBs",
        "$randomBsAdjective",
        "$randomBsBuzz",
        "$randomBsNoun",
        "$randomCatchPhrase",
        "$randomCatchPhraseAdjective",
        "$randomCatchPhraseDescriptor",
        "$randomCatchPhraseNoun",
    ],
    &["$randomColor", "$randomHexColor", "$randomAbbreviation"],
    &[
        "$randomDatabaseColumn",
        "$randomDatabaseType",
        "$randomDatabaseCollation",
        "$randomDatabaseEngine",
    ],
    &[
        "$randomDatePast",
        "$randomDateFuture",
        "$randomDateRecent",
        "$randomMonth",
        "$randomWeekday",
    ],
    &[
        "$randomFileName",
        "$randomFileExt",
        "$randomFileType",
        "$randomCommonFileName",
        "$randomCommonFileExt",
        "$randomCommonFileType",
        "$randomMimeType",
        "$randomFilePath",
        "$randomDirectoryPath",
        "$randomImageUrl",
        "$randomAvatarImage",
        "$randomImageDataUri",
        "$randomAbstractImage",
        "$randomAnimalsImage",
        "$randomBusinessImage",
        "$randomCatsImage",
        "$randomCityImage",
        "$randomFashionImage",
        "$randomFoodImage",
        "$randomNatureImage",
        "$randomNightlifeImage",
        "$randomPeopleImage",
        "$randomSportsImage",
        "$randomTransportImage",
    ],
    &[
        "$randomBoolean",
        "$randomDigit",
        "$randomAlphaNumeric",
        "$randomIntFromInterval",
    ],
];

/// The names sorted as `Array#sort` sorts strings: by UTF-16 code unit. Built once, as the
/// original builds `supportedNames` once at import.
static SUPPORTED_NAMES: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    let mut names: Vec<&str> = GENERATOR_TABLES
        .iter()
        .flat_map(|table| table.iter().copied())
        .collect();
    names.sort_by_cached_key(|name| units(name));
    names
});

/// Every generator name, sorted. Infallible, unlike the ported `supported_dynamic_variables`, for a
/// caller that is not a port of anything.
pub fn supported_names() -> &'static [&'static str] {
    &SUPPORTED_NAMES
}

/// Port of `isDynamicVariable` (`packages/core/src/vars/dynamic/index.ts:37`).
pub fn is_dynamic_variable(name: String) -> Result<bool, String> {
    Ok(name.starts_with(DYNAMIC_PREFIX))
}

/// Port of `isSupportedDynamicVariable` (`packages/core/src/vars/dynamic/index.ts:41`).
pub fn is_supported_dynamic_variable(name: String) -> Result<bool, String> {
    Ok(GENERATOR_TABLES
        .iter()
        .any(|table| table.contains(&name.as_str())))
}

/// Port of `unsupportedDynamicVariableDetails` (`packages/core/src/vars/dynamic/index.ts:45`).
pub fn unsupported_dynamic_variable_details(name: String) -> Result<Vec<String>, String> {
    let names = supported_names();
    let suggestions = nearest(&name, names);
    Ok(if suggestions.is_empty() {
        vec![format!("{} dynamic variables are supported", names.len())]
    } else {
        let listed: Vec<String> = suggestions
            .iter()
            .map(|candidate| format!("{{{{{candidate}}}}}"))
            .collect();
        vec![format!("did you mean: {}", listed.join(", "))]
    })
}

/// Port of `supportedDynamicVariables` (`packages/core/src/vars/dynamic/index.ts:62`).
pub fn supported_dynamic_variables() -> Result<Vec<String>, String> {
    Ok(supported_names()
        .iter()
        .map(|name| (*name).to_owned())
        .collect())
}

/// Port of `nearestNames` (`packages/core/src/vars/dynamic/suggest.ts:23`).
pub fn nearest_names(name: String, candidates: Vec<String>) -> Result<Vec<String>, String> {
    Ok(nearest(&name, &candidates)
        .into_iter()
        .map(String::from)
        .collect())
}

fn nearest<'a, S: AsRef<str>>(name: &str, candidates: &'a [S]) -> Vec<&'a str> {
    let normalized = units(&name.to_lowercase());
    let mut scored: Vec<(&str, usize)> = candidates
        .iter()
        .map(|candidate| {
            let candidate = candidate.as_ref();
            (
                candidate,
                edit_distance(&normalized, &units(&candidate.to_lowercase())),
            )
        })
        .filter(|&(_, distance)| distance <= MAX_DISTANCE)
        .collect();
    scored.sort_by(|left, right| {
        left.1
            .cmp(&right.1)
            .then_with(|| locale_compare(left.0, right.0))
    });
    scored
        .into_iter()
        .take(MAX_SUGGESTIONS)
        .map(|(candidate, _)| candidate)
        .collect()
}

/// Levenshtein distance over UTF-16 code units, as the original indexes its strings.
fn edit_distance(left: &[u16], right: &[u16]) -> usize {
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    for (left_index, left_unit) in left.iter().enumerate() {
        let mut current = Vec::with_capacity(right.len() + 1);
        current.push(left_index + 1);
        for (right_index, right_unit) in right.iter().enumerate() {
            let substitution = usize::from(left_unit != right_unit);
            let best = (current[right_index] + 1)
                .min(previous[right_index + 1] + 1)
                .min(previous[right_index] + substitution);
            current.push(best);
        }
        previous = current;
    }
    previous[right.len()]
}

/// `String#localeCompare` with no locale: V8 asks ICU for the default collator, whose rules for
/// English are the CLDR root order at tertiary strength.
static COLLATOR: LazyLock<Option<CollatorBorrowed<'static>>> =
    LazyLock::new(|| Collator::try_new(Default::default(), CollatorOptions::default()).ok());

fn locale_compare(left: &str, right: &str) -> Ordering {
    match &*COLLATOR {
        Some(collator) => collator.compare(left, right),
        None => units(left).cmp(&units(right)),
    }
}

/// The UTF-16 code units of `s`, as JavaScript indexes the string.
fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

#[cfg(test)]
mod tests;
