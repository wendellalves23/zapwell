//! A shared country-aware phone number input (#28): a country picker, live
//! national grouping derived from the `phonenumber` metadata, and quiet
//! validation feedback. The New contact dialog uses it now; the New chat
//! typed-number row (#27) reuses [`parse_typed_number`].
//!
//! Typed digits only ever live in the caller's dialog state. Nothing here
//! logs a number, a name, or a country pick.

use std::collections::HashMap;
use std::str::FromStr;
use std::sync::{Arc, Mutex, OnceLock};

use phonenumber::country::Id;
use phonenumber::metadata::DATABASE;

use crate::i18n::{Locale, gettext};
use crate::theme::{self, Icon, Palette};
use crate::ui::widgets;

/// One selectable country or territory: its ISO id, its dial code, and the
/// English name a reader picks it by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Country {
    pub id: Id,
    pub dial: u16,
    pub name: &'static str,
}

/// English display names keyed by ISO id string, sorted by id for binary
/// search. Every region in the `phonenumber` database except the world
/// region `001` has one (a unit test holds that line); the fallback for a
/// missing row is the id string itself.
static COUNTRY_NAMES: &[(&str, &str)] = &[
    ("AC", "Ascension Island"),
    ("AD", "Andorra"),
    ("AE", "United Arab Emirates"),
    ("AF", "Afghanistan"),
    ("AG", "Antigua and Barbuda"),
    ("AI", "Anguilla"),
    ("AL", "Albania"),
    ("AM", "Armenia"),
    ("AO", "Angola"),
    ("AR", "Argentina"),
    ("AS", "American Samoa"),
    ("AT", "Austria"),
    ("AU", "Australia"),
    ("AW", "Aruba"),
    ("AX", "Åland Islands"),
    ("AZ", "Azerbaijan"),
    ("BA", "Bosnia and Herzegovina"),
    ("BB", "Barbados"),
    ("BD", "Bangladesh"),
    ("BE", "Belgium"),
    ("BF", "Burkina Faso"),
    ("BG", "Bulgaria"),
    ("BH", "Bahrain"),
    ("BI", "Burundi"),
    ("BJ", "Benin"),
    ("BL", "Saint Barthélemy"),
    ("BM", "Bermuda"),
    ("BN", "Brunei"),
    ("BO", "Bolivia"),
    ("BQ", "Bonaire, Sint Eustatius and Saba"),
    ("BR", "Brazil"),
    ("BS", "Bahamas"),
    ("BT", "Bhutan"),
    ("BW", "Botswana"),
    ("BY", "Belarus"),
    ("BZ", "Belize"),
    ("CA", "Canada"),
    ("CC", "Cocos (Keeling) Islands"),
    ("CD", "Democratic Republic of the Congo"),
    ("CF", "Central African Republic"),
    ("CG", "Congo"),
    ("CH", "Switzerland"),
    ("CI", "Côte d'Ivoire"),
    ("CK", "Cook Islands"),
    ("CL", "Chile"),
    ("CM", "Cameroon"),
    ("CN", "China"),
    ("CO", "Colombia"),
    ("CR", "Costa Rica"),
    ("CU", "Cuba"),
    ("CV", "Cabo Verde"),
    ("CW", "Curaçao"),
    ("CX", "Christmas Island"),
    ("CY", "Cyprus"),
    ("CZ", "Czechia"),
    ("DE", "Germany"),
    ("DJ", "Djibouti"),
    ("DK", "Denmark"),
    ("DM", "Dominica"),
    ("DO", "Dominican Republic"),
    ("DZ", "Algeria"),
    ("EC", "Ecuador"),
    ("EE", "Estonia"),
    ("EG", "Egypt"),
    ("EH", "Western Sahara"),
    ("ER", "Eritrea"),
    ("ES", "Spain"),
    ("ET", "Ethiopia"),
    ("FI", "Finland"),
    ("FJ", "Fiji"),
    ("FK", "Falkland Islands"),
    ("FM", "Micronesia"),
    ("FO", "Faroe Islands"),
    ("FR", "France"),
    ("GA", "Gabon"),
    ("GB", "United Kingdom"),
    ("GD", "Grenada"),
    ("GE", "Georgia"),
    ("GF", "French Guiana"),
    ("GG", "Guernsey"),
    ("GH", "Ghana"),
    ("GI", "Gibraltar"),
    ("GL", "Greenland"),
    ("GM", "Gambia"),
    ("GN", "Guinea"),
    ("GP", "Guadeloupe"),
    ("GQ", "Equatorial Guinea"),
    ("GR", "Greece"),
    ("GT", "Guatemala"),
    ("GU", "Guam"),
    ("GW", "Guinea-Bissau"),
    ("GY", "Guyana"),
    ("HK", "Hong Kong"),
    ("HN", "Honduras"),
    ("HR", "Croatia"),
    ("HT", "Haiti"),
    ("HU", "Hungary"),
    ("ID", "Indonesia"),
    ("IE", "Ireland"),
    ("IL", "Israel"),
    ("IM", "Isle of Man"),
    ("IN", "India"),
    ("IO", "British Indian Ocean Territory"),
    ("IQ", "Iraq"),
    ("IR", "Iran"),
    ("IS", "Iceland"),
    ("IT", "Italy"),
    ("JE", "Jersey"),
    ("JM", "Jamaica"),
    ("JO", "Jordan"),
    ("JP", "Japan"),
    ("KE", "Kenya"),
    ("KG", "Kyrgyzstan"),
    ("KH", "Cambodia"),
    ("KI", "Kiribati"),
    ("KM", "Comoros"),
    ("KN", "Saint Kitts and Nevis"),
    ("KP", "North Korea"),
    ("KR", "South Korea"),
    ("KW", "Kuwait"),
    ("KY", "Cayman Islands"),
    ("KZ", "Kazakhstan"),
    ("LA", "Laos"),
    ("LB", "Lebanon"),
    ("LC", "Saint Lucia"),
    ("LI", "Liechtenstein"),
    ("LK", "Sri Lanka"),
    ("LR", "Liberia"),
    ("LS", "Lesotho"),
    ("LT", "Lithuania"),
    ("LU", "Luxembourg"),
    ("LV", "Latvia"),
    ("LY", "Libya"),
    ("MA", "Morocco"),
    ("MC", "Monaco"),
    ("MD", "Moldova"),
    ("ME", "Montenegro"),
    ("MF", "Saint Martin"),
    ("MG", "Madagascar"),
    ("MH", "Marshall Islands"),
    ("MK", "North Macedonia"),
    ("ML", "Mali"),
    ("MM", "Myanmar"),
    ("MN", "Mongolia"),
    ("MO", "Macao"),
    ("MP", "Northern Mariana Islands"),
    ("MQ", "Martinique"),
    ("MR", "Mauritania"),
    ("MS", "Montserrat"),
    ("MT", "Malta"),
    ("MU", "Mauritius"),
    ("MV", "Maldives"),
    ("MW", "Malawi"),
    ("MX", "Mexico"),
    ("MY", "Malaysia"),
    ("MZ", "Mozambique"),
    ("NA", "Namibia"),
    ("NC", "New Caledonia"),
    ("NE", "Niger"),
    ("NF", "Norfolk Island"),
    ("NG", "Nigeria"),
    ("NI", "Nicaragua"),
    ("NL", "Netherlands"),
    ("NO", "Norway"),
    ("NP", "Nepal"),
    ("NR", "Nauru"),
    ("NU", "Niue"),
    ("NZ", "New Zealand"),
    ("OM", "Oman"),
    ("PA", "Panama"),
    ("PE", "Peru"),
    ("PF", "French Polynesia"),
    ("PG", "Papua New Guinea"),
    ("PH", "Philippines"),
    ("PK", "Pakistan"),
    ("PL", "Poland"),
    ("PM", "Saint Pierre and Miquelon"),
    ("PR", "Puerto Rico"),
    ("PS", "Palestine"),
    ("PT", "Portugal"),
    ("PW", "Palau"),
    ("PY", "Paraguay"),
    ("QA", "Qatar"),
    ("RE", "Réunion"),
    ("RO", "Romania"),
    ("RS", "Serbia"),
    ("RU", "Russia"),
    ("RW", "Rwanda"),
    ("SA", "Saudi Arabia"),
    ("SB", "Solomon Islands"),
    ("SC", "Seychelles"),
    ("SD", "Sudan"),
    ("SE", "Sweden"),
    ("SG", "Singapore"),
    ("SH", "Saint Helena, Ascension and Tristan da Cunha"),
    ("SI", "Slovenia"),
    ("SJ", "Svalbard and Jan Mayen"),
    ("SK", "Slovakia"),
    ("SL", "Sierra Leone"),
    ("SM", "San Marino"),
    ("SN", "Senegal"),
    ("SO", "Somalia"),
    ("SR", "Suriname"),
    ("SS", "South Sudan"),
    ("ST", "São Tomé and Príncipe"),
    ("SV", "El Salvador"),
    ("SX", "Sint Maarten"),
    ("SY", "Syria"),
    ("SZ", "Eswatini"),
    ("TA", "Tristan da Cunha"),
    ("TC", "Turks and Caicos Islands"),
    ("TD", "Chad"),
    ("TG", "Togo"),
    ("TH", "Thailand"),
    ("TJ", "Tajikistan"),
    ("TK", "Tokelau"),
    ("TL", "Timor-Leste"),
    ("TM", "Turkmenistan"),
    ("TN", "Tunisia"),
    ("TO", "Tonga"),
    ("TR", "Türkiye"),
    ("TT", "Trinidad and Tobago"),
    ("TV", "Tuvalu"),
    ("TW", "Taiwan"),
    ("TZ", "Tanzania"),
    ("UA", "Ukraine"),
    ("UG", "Uganda"),
    ("US", "United States"),
    ("UY", "Uruguay"),
    ("UZ", "Uzbekistan"),
    ("VA", "Vatican City"),
    ("VC", "Saint Vincent and the Grenadines"),
    ("VE", "Venezuela"),
    ("VG", "British Virgin Islands"),
    ("VI", "U.S. Virgin Islands"),
    ("VN", "Vietnam"),
    ("VU", "Vanuatu"),
    ("WF", "Wallis and Futuna"),
    ("WS", "Samoa"),
    ("XK", "Kosovo"),
    ("YE", "Yemen"),
    ("YT", "Mayotte"),
    ("ZA", "South Africa"),
    ("ZM", "Zambia"),
    ("ZW", "Zimbabwe"),
];

/// The display name for an ISO id string, or the id itself when the table
/// has no row for it.
fn country_name(id: &str) -> &'static str {
    match COUNTRY_NAMES.binary_search_by_key(&id, |(key, _)| *key) {
        Ok(at) => COUNTRY_NAMES[at].1,
        Err(_) => leaked_id(id),
    }
}

/// The id string for the fallback path, leaked once per missing id so the
/// returned name can stay `&'static str`. The table covers every region the
/// database ships, so this is unreachable in practice.
fn leaked_id(id: &str) -> &'static str {
    static LEAKED: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let cache = LEAKED.get_or_init(|| Mutex::new(HashMap::new()));
    let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(name) = cache.get(id) {
        return name;
    }
    let name: &'static str = Box::leak(id.to_owned().into_boxed_str());
    cache.insert(id.to_owned(), name);
    name
}

/// Every country and territory the `phonenumber` database knows, shared-dial
/// territories included (all of +1, +44, +47 and friends), sorted by
/// lowercased name, then dial code, then id. The world region `001` has no
/// ISO id and is dropped. Built once.
pub fn countries() -> &'static [Country] {
    static COUNTRIES: OnceLock<Vec<Country>> = OnceLock::new();
    COUNTRIES.get_or_init(|| {
        let mut list: Vec<Country> = DATABASE
            .iter()
            .filter_map(|meta| {
                let id = Id::from_str(meta.id()).ok()?;
                Some(Country {
                    id,
                    dial: meta.country_code(),
                    name: country_name(meta.id()),
                })
            })
            .collect();
        list.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then(a.dial.cmp(&b.dial))
                .then_with(|| a.id.as_ref().cmp(b.id.as_ref()))
        });
        list
    })
}

/// The country for an ISO id, when the database knows it.
pub fn country_by_id(id: Id) -> Option<&'static Country> {
    countries().iter().find(|country| country.id == id)
}

/// Whether the picker search `query` finds `country`: the folded name
/// contains it, the ISO id equals it, or the dial code starts with its
/// digits.
pub fn country_matches(country: &Country, query: &str) -> bool {
    let query = query.trim();
    if query.is_empty() {
        return true;
    }
    if crate::util::search_key(country.name).contains(&crate::util::search_key(query)) {
        return true;
    }
    if country.id.as_ref().eq_ignore_ascii_case(query) {
        return true;
    }
    let dial_query = query.strip_prefix('+').unwrap_or(query);
    !dial_query.is_empty()
        && dial_query.chars().all(|c| c.is_ascii_digit())
        && country.dial.to_string().starts_with(dial_query)
}

/// The countries the picker search `query` finds, in picker order.
pub fn filter_countries(query: &str) -> Vec<&'static Country> {
    countries()
        .iter()
        .filter(|country| country_matches(country, query))
        .collect()
}

/// Grouping templates for one country plus every national length its
/// descriptors allow. A template is the national format of an example
/// number with every digit replaced by `#`; separators stay.
struct CountryFormat {
    templates: Vec<String>,
    lengths: Vec<u16>,
}

fn metadata(country: &Country) -> Option<&'static phonenumber::metadata::Metadata> {
    DATABASE.by_id(country.id.as_ref())
}

/// The grouping templates and allowed lengths for `country`, derived once:
/// for the mobile, fixed-line and general descriptors in that order, the
/// descriptor's example number is parsed and formatted nationally, every
/// digit becomes a `#` slot, and a leading trunk the format carries but the
/// parsed national number does not (Ireland's `0`) loses its slots. Italy
/// keeps its significant zero: it has no national prefix to strip by.
/// Templates are deduped and stably sorted by capacity, so the mobile
/// template wins a tie. The crate's general descriptor ships no example or
/// lengths in 0.3.10, so lengths are the union over the three descriptors.
fn country_format(country: &Country) -> Arc<CountryFormat> {
    static FORMATS: OnceLock<Mutex<HashMap<Id, Arc<CountryFormat>>>> = OnceLock::new();
    let cache = FORMATS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(format) = cache.get(&country.id) {
        return format.clone();
    }
    let format = Arc::new(build_format(country));
    cache.insert(country.id, format.clone());
    format
}

fn build_format(country: &Country) -> CountryFormat {
    let mut templates: Vec<String> = Vec::new();
    let mut lengths: Vec<u16> = Vec::new();
    let Some(meta) = metadata(country) else {
        return CountryFormat { templates, lengths };
    };
    let descriptors = meta.descriptors();
    let examples = [
        descriptors.mobile(),
        descriptors.fixed_line(),
        Some(descriptors.general()),
    ];
    for descriptor in examples.into_iter().flatten() {
        lengths.extend(descriptor.possible_length());
        let Some(example) = descriptor.example() else {
            continue;
        };
        let Ok(parsed) = phonenumber::parse(Some(country.id), example) else {
            continue;
        };
        let formatted = parsed
            .format()
            .mode(phonenumber::Mode::National)
            .to_string();
        let national = parsed.national().to_string();
        // Separators outside the alphabet the submit gate accepts
        // (New Caledonia groups with `.`) become spaces, so every
        // formatted buffer stays submittable.
        let mut template: String = formatted
            .chars()
            .map(|c| {
                if c.is_ascii_digit() {
                    '#'
                } else if matches!(c, ' ' | '-' | '(' | ')') {
                    c
                } else {
                    ' '
                }
            })
            .collect();
        if let Some(prefix) = meta.national_prefix() {
            let formatted_digits: String =
                formatted.chars().filter(|c| c.is_ascii_digit()).collect();
            if formatted_digits.starts_with(prefix) && !national.starts_with(prefix) {
                template = strip_slots(&template, prefix.len());
            }
        }
        if template.contains('#') && !templates.contains(&template) {
            templates.push(template);
        }
    }
    templates.sort_by_key(|template| template.matches('#').count());
    lengths.sort_unstable();
    lengths.dedup();
    CountryFormat { templates, lengths }
}

/// A template with its first `count` digit slots (the trunk) removed, and
/// any separator that removal leaves leading dropped. A leading `(` stays:
/// it wraps the slots that remain.
fn strip_slots(template: &str, count: usize) -> String {
    let mut out = String::new();
    let mut removed = 0;
    for c in template.chars() {
        if c == '#' && removed < count {
            removed += 1;
            continue;
        }
        out.push(c);
    }
    while out.starts_with(|c: char| c != '#' && c != '(') {
        out.remove(0);
    }
    out
}

/// Whether `len` is a national length `phonenumber` allows for
/// `country`.
fn length_allowed(country: &Country, len: usize) -> bool {
    country_format(country).lengths.contains(&(len as u16))
}

/// Groups national `digits` by `country`'s templates: the smallest template
/// whose capacity fits, else the largest with the overflow appended to its
/// last group. A separator is emitted only while unconsumed digits remain,
/// so partial numbers group as they grow.
pub fn format_national(country: &Country, digits: &str) -> String {
    let digits: String = digits.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return String::new();
    }
    let format = country_format(country);
    let Some(template) = select_template(&format.templates, digits.len()) else {
        return generic_grouping(&digits);
    };
    let mut out = String::new();
    let mut index = 0;
    for c in template.chars() {
        if c == '#' {
            if index >= digits.len() {
                break;
            }
            out.push(digits.as_bytes()[index] as char);
            index += 1;
        } else if index < digits.len() {
            out.push(c);
        }
    }
    if index < digits.len() {
        out.push_str(&digits[index..]);
    }
    out
}

fn select_template(templates: &[String], len: usize) -> Option<&String> {
    templates
        .iter()
        .find(|template| template.matches('#').count() >= len)
        .or_else(|| templates.last())
}

/// Groups of three, for a country with no example to derive a template
/// from.
fn generic_grouping(digits: &str) -> String {
    let mut out = String::new();
    let mut start = 0;
    while start < digits.len() {
        let end = (start + 3).min(digits.len());
        if start > 0 {
            out.push(' ');
        }
        out.push_str(&digits[start..end]);
        start = end;
    }
    out
}

/// `+{dial} {national}`, or empty while there is no national number.
pub fn format_display(country: &Country, national: &str) -> String {
    if national.is_empty() {
        String::new()
    } else {
        format!("+{} {}", country.dial, format_national(country, national))
    }
}

/// The char offset just after the `digit_index`-th digit of `text` (0 for
/// the start, the end when the index runs past the last digit). Pairs with
/// [`digits_before`].
pub fn digit_offset(text: &str, digit_index: usize) -> usize {
    if digit_index == 0 {
        return 0;
    }
    let mut seen = 0;
    for (index, c) in text.chars().enumerate() {
        if c.is_ascii_digit() {
            seen += 1;
            if seen == digit_index {
                return index + 1;
            }
        }
    }
    text.chars().count()
}

/// How many digits sit in the first `char_offset` chars of `text`. An
/// offset on a separator counts the digits before it, so mapping it back
/// with [`digit_offset`] places the caret after the preceding digit.
pub fn digits_before(text: &str, char_offset: usize) -> usize {
    text.chars()
        .take(char_offset)
        .filter(|c| c.is_ascii_digit())
        .count()
}

/// How complete the current national digits look for their country. This
/// is feedback only: submission stays gated by
/// [`crate::util::international_phone`] exactly as before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhoneValidity {
    Empty,
    Incomplete,
    Valid,
    Invalid,
}

/// What a typed search field parsed as, for the New chat row (#27).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypedNumber {
    /// A complete number: its country and its E.164 digits.
    Valid {
        country: &'static Country,
        e164: String,
    },
    /// Mostly digits (at least seven, more than half the non-space
    /// characters) but not an acceptable number: the caller shows its
    /// country-code hint.
    MostlyDigits,
    /// Not a number at all: no row, no hint.
    NotNumber,
}

/// The country a parsed number belongs to: its region id when the crate
/// names one, else the main country for its dial code. The world region
/// `001` (+800) resolves to nothing.
fn country_of(parsed: &phonenumber::PhoneNumber) -> Option<&'static Country> {
    if let Some(id) = parsed.country().id() {
        return country_by_id(id);
    }
    let code = parsed.country().code();
    DATABASE.by_code(&code).and_then(|metas| {
        metas.iter().find_map(|meta| {
            Id::from_str(meta.id())
                .ok()
                .and_then(|id| country_by_id(id))
        })
    })
}

/// The country whose dial code `digits` starts with, longest match first,
/// and how many digits the match took. Shared codes resolve to their main
/// country, the first one the database lists for the code.
fn dial_match(digits: &str) -> Option<(&'static Country, usize)> {
    for len in (1..=3).rev() {
        if digits.len() < len {
            continue;
        }
        let Ok(code) = digits[..len].parse::<u16>() else {
            continue;
        };
        if let Some(metas) = DATABASE.by_code(&code) {
            for meta in metas {
                if let Ok(id) = Id::from_str(meta.id())
                    && let Some(country) = country_by_id(id)
                {
                    let take = country.dial.to_string().len();
                    if digits.starts_with(&country.dial.to_string()) {
                        return Some((country, take));
                    }
                }
            }
        }
    }
    None
}

/// `digits` with one trunk prefix removed, when the remainder is a length
/// the country allows for a national number.
fn strip_trunk(country: &Country, digits: &str) -> String {
    if let Some(prefix) = metadata(country).and_then(|meta| meta.national_prefix())
        && let Some(rest) = digits.strip_prefix(prefix)
        && length_allowed(country, rest.len())
    {
        return rest.to_owned();
    }
    digits.to_owned()
}

/// The ASCII digits of `text`, everything else dropped. Search code
/// compares these against stored numbers so a spaced or punctuated
/// number typed by the reader still finds its contact.
pub fn digits_only(text: &str) -> String {
    text.chars().filter(|c| c.is_ascii_digit()).collect()
}

/// The digits of a search needle, for comparing against stored numbers:
/// only when the needle carries no letters. A needle like `maria11`
/// must not phone-match every number containing `11`; spaced or
/// punctuated numbers and plain digit fragments (no letters) still do.
pub fn needle_digits(needle: &str) -> String {
    if needle.chars().any(char::is_alphabetic) {
        String::new()
    } else {
        digits_only(needle)
    }
}

/// Parses free text from the New chat search field (#27) into a number, a
/// mostly-digits near miss, or nothing. A leading `+` must pass the
/// `international_phone` gate and parse valid outside `001`; without one, a
/// bare international number (7 to 15 digits, gated the same way) wins
/// first, then a national number for `default` (trunk stripped by the
/// parser). Letters never make a number valid; when at least half the
/// non-space characters are digits (and there are seven of them) the
/// input still counts as mostly digits, so the hint shows.
pub fn parse_typed_number(text: &str, default: &'static Country) -> TypedNumber {
    let text = text.trim();
    let digits: String = text.chars().filter(|c| c.is_ascii_digit()).collect();
    let non_space = text.chars().filter(|c| !c.is_whitespace()).count();
    let mostly = digits.len() >= 7 && digits.len() * 2 >= non_space;
    let near_miss = || {
        if mostly {
            TypedNumber::MostlyDigits
        } else {
            TypedNumber::NotNumber
        }
    };
    if text.chars().any(|c| c.is_alphabetic()) {
        return near_miss();
    }
    if text.starts_with('+') {
        if crate::util::international_phone(text).is_some()
            && let Ok(parsed) = phonenumber::parse(None, text)
            && phonenumber::is_valid(&parsed)
            && let Some(country) = country_of(&parsed)
        {
            let e164 = format!("{}{}", country.dial, parsed.national());
            return TypedNumber::Valid { country, e164 };
        }
        return near_miss();
    }
    if crate::util::international_phone(text).is_some()
        && let Ok(parsed) = phonenumber::parse(None, format!("+{digits}"))
        && phonenumber::is_valid(&parsed)
        && let Some(country) = country_of(&parsed)
    {
        return TypedNumber::Valid {
            country,
            e164: digits,
        };
    }
    if let Ok(parsed) = phonenumber::parse(Some(default.id), text)
        && phonenumber::is_valid(&parsed)
    {
        return TypedNumber::Valid {
            country: default,
            e164: format!("{}{}", default.dial, parsed.national()),
        };
    }
    near_miss()
}

/// The country a new phone field starts on: the session's last picked
/// country, then the linked account's own number country, then the
/// interface locale's usual country, then the United States.
pub fn default_country(session: Option<Id>, me: Option<&str>, locale: Locale) -> &'static Country {
    if let Some(id) = session
        && let Some(country) = country_by_id(id)
    {
        return country;
    }
    if let Some(digits) = me.and_then(crate::model::phone_of)
        && let Ok(parsed) = phonenumber::parse(None, format!("+{digits}"))
        && let Some(country) = country_of(&parsed)
    {
        return country;
    }
    let id = match locale {
        Locale::PortugueseBrazil => Id::BR,
        Locale::PortuguesePortugal => Id::PT,
        Locale::German => Id::DE,
        Locale::Spanish => Id::ES,
        Locale::Italian => Id::IT,
        Locale::French => Id::FR,
        Locale::Russian => Id::RU,
        Locale::ChineseSimplified => Id::CN,
        Locale::ChineseTraditional => Id::TW,
        Locale::Turkish => Id::TR,
        Locale::Indonesian | Locale::Javanese => Id::ID,
        Locale::Dutch => Id::NL,
        Locale::Polish => Id::PL,
        Locale::English => Id::US,
    };
    country_by_id(id).unwrap_or_else(|| country_by_id(Id::US).expect("the US is listed"))
}

/// [`default_country`] memoized in the context's temp data under the
/// picked country, the own number and the locale, for callers that ask
/// every frame.
pub fn default_country_cached(
    ctx: &egui::Context,
    session: Option<Id>,
    me: Option<&str>,
    locale: Locale,
) -> &'static Country {
    let key = egui::Id::unique((
        "phone-input-default-country",
        me.unwrap_or_default().to_owned(),
        format!("{locale:?}"),
        session.map(|id| id.as_ref().to_owned()),
    ));
    if let Some(country) = ctx.data(|data| data.get_temp::<&'static Country>(key)) {
        return country;
    }
    let country = default_country(session, me, locale);
    ctx.data_mut(|data| data.insert_temp(key, country));
    country
}

/// The state of one phone field: its country, its national digits, the
/// formatted buffer the text field shows, and how complete it looks.
/// Validity is recomputed only when the country or the digits change, on
/// the edit that changes them, never per frame.
#[derive(Clone)]
pub struct PhoneInput {
    country: &'static Country,
    national: String,
    text: String,
    validity: PhoneValidity,
    /// The caret as a national digit index, where the last accepted edit
    /// left it.
    caret: usize,
    /// International digits typed after a hand-typed `+` and before they
    /// resolve to a dial code. While pending the buffer shows `+` plus
    /// those digits raw; the country and national number stay untouched
    /// until the completed dial code switches them.
    pending_plus: Option<String>,
    /// The last edit was refused, so the field shows the refusal instead
    /// of the text that caused it.
    rejected: bool,
    /// A country was picked in the picker since the caller last looked:
    /// the session's last-picked country to remember.
    picked: bool,
    /// Return keyboard focus to the phone field (set by a picker pick).
    focus_phone: bool,
    /// Ask for the picker popup to open on the next draw. The widget
    /// consumes it once, like the account switcher's menu flag.
    pub picker_open: bool,
    pub picker_query: String,
    pub picker_cursor: usize,
}

impl std::fmt::Debug for PhoneInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Digits never reach a log line, not even a debug one.
        f.debug_struct("PhoneInput")
            .field("country", &self.country.id.as_ref())
            .field("validity", &self.validity)
            .finish_non_exhaustive()
    }
}

impl PhoneInput {
    /// An empty field on `country`.
    pub fn new(country: &'static Country) -> Self {
        Self {
            country,
            national: String::new(),
            text: String::new(),
            validity: PhoneValidity::Empty,
            caret: 0,
            pending_plus: None,
            rejected: false,
            picked: false,
            focus_phone: false,
            picker_open: false,
            picker_query: String::new(),
            picker_cursor: 0,
        }
    }

    /// Clears the field onto `country`.
    pub fn reset(&mut self, country: &'static Country) {
        *self = Self::new(country);
    }

    /// Switches country, keeping the national digits typed so far:
    /// they are regrouped and revalidated for the new country.
    pub fn set_country(&mut self, country: &'static Country) {
        if self.country.id == country.id {
            return;
        }
        self.country = country;
        self.pending_plus = None;
        self.text = format_display(country, &self.national);
        self.caret = self.caret.min(self.national.len());
        self.rejected = false;
        self.validity = validity_of(country, &self.national);
    }

    /// Replaces the whole field with `text` as if pasted over an empty
    /// field on the current country. Returns whether it was accepted.
    pub fn replace_display(&mut self, text: &str) -> bool {
        let country = self.country;
        *self = Self::new(country);
        self.apply_edit(text, text.chars().count(), 0, true, true, None)
    }

    pub fn country(&self) -> &'static Country {
        self.country
    }

    pub fn national(&self) -> &str {
        &self.national
    }

    /// The formatted buffer the text field shows, `+dial` included.
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn validity(&self) -> PhoneValidity {
        self.validity
    }

    /// The caret as a national digit index.
    pub fn caret_digit(&self) -> usize {
        self.caret
    }

    pub fn rejected(&self) -> bool {
        self.rejected
    }

    /// Whether a hand-typed leading `+` is still collecting its dial
    /// code (see the `pending_plus` field).
    pub fn pending_plus(&self) -> bool {
        self.pending_plus.is_some()
    }

    /// The E.164 digits (`dial` plus national), while any national digit
    /// is present.
    pub fn e164(&self) -> Option<String> {
        if self.national.is_empty() {
            None
        } else {
            Some(format!("{}{}", self.country.dial, self.national))
        }
    }

    /// Whether the number may be submitted, by the same gate the plain
    /// field used: [`crate::util::international_phone`] over the buffer.
    pub fn digits_ready(&self) -> bool {
        crate::util::international_phone(&self.text).is_some()
    }

    /// The field's hint: the country's example number formatted for
    /// display, cached per country. Only a country with no example at
    /// all falls back to a United States placeholder.
    pub fn hint(&self) -> String {
        hint_for(self.country).to_owned()
    }

    /// The quiet line under the field: nothing while empty and unrefused,
    /// an incomplete note while the digits are still coming, and the
    /// country's name on a refusal or a number the metadata rejects.
    pub fn feedback(&self, locale: Locale) -> Option<String> {
        let invalid = || {
            gettext(locale, "This number does not look valid for {country}")
                .replace("{country}", self.country.name)
        };
        if self.rejected {
            return Some(invalid());
        }
        match self.validity {
            PhoneValidity::Incomplete => Some(gettext(locale, "Incomplete number").into_owned()),
            PhoneValidity::Invalid => Some(invalid()),
            PhoneValidity::Empty | PhoneValidity::Valid => None,
        }
    }

    /// Takes the picker-pick flag: true once since the last take, when
    /// the caller should remember the country for the session.
    pub fn take_country_pick(&mut self) -> bool {
        std::mem::take(&mut self.picked)
    }

    /// The one normalization entry for an edit in the text field.
    /// `new_text` is the raw buffer after the edit and `new_cursor_char`
    /// the caret in it; `prev_cursor_char` says where the caret was, which
    /// is how a backspace over a separator is told from a forward delete.
    /// `selection_digit_range` is the selection the edit replaced, as
    /// national digit indices in the previous number. Returns whether the
    /// edit was accepted; a refused edit changes nothing but the refusal
    /// flag the field shows.
    pub fn apply_edit(
        &mut self,
        new_text: &str,
        new_cursor_char: usize,
        prev_cursor_char: usize,
        was_paste: bool,
        whole_selected: bool,
        selection_digit_range: Option<(usize, usize)>,
    ) -> bool {
        // (1) Only digits and phone punctuation may enter, and a `+` only
        // as the first non-space character. Letters (an extension, among
        // others) would change the number, so they are refused whole
        // rather than filtered digit-wise. A pasted or whole replacement
        // must also balance its brackets, as the old submit gate did.
        let mut plus_at: Option<usize> = None;
        for (at, c) in new_text.char_indices() {
            match c {
                '+' => {
                    if plus_at.is_some() || !new_text[..at].chars().all(|c| c.is_whitespace()) {
                        return self.refuse();
                    }
                    plus_at = Some(at);
                }
                '0'..='9' | ' ' | '-' | '(' | ')' if c.is_ascii() => {}
                c if c.is_whitespace() => {}
                _ => return self.refuse(),
            }
        }
        if (was_paste || whole_selected) && !brackets_balanced(new_text) {
            return self.refuse();
        }
        let digits: String = new_text.chars().filter(|c| c.is_ascii_digit()).collect();
        let digits_before_caret = digits_before(new_text, new_cursor_char);
        let leading_plus = new_text.trim_start().starts_with('+');
        let prev_leading_plus = self.text.trim_start().starts_with('+');
        // A hand-typed `+` collects its dial code digit by digit in the
        // pending state, and a bare `+` typed into the empty field enters
        // it. Dial codes are prefix-free, so the state resolves the
        // moment the digits complete a code (+1, +55, +353) and refuses
        // the moment they can no longer be part of one (+80, say).
        // Pasting never enters pending: it resolves whole, as before.
        if self.pending_plus.is_some() && !was_paste && !whole_selected {
            return self.accept_pending(new_text, &digits, digits_before_caret);
        }
        if self.pending_plus.is_none()
            && !was_paste
            && !whole_selected
            && digits.is_empty()
            && new_text.trim() == "+"
            && self.text.is_empty()
            && new_cursor_char >= 1
        {
            return self.enter_pending();
        }
        // (2) A `+` this edit introduces (or a pasted whole replacement
        // carrying one) resolves internationally.
        if leading_plus && (!prev_leading_plus || was_paste || whole_selected) {
            let Some((country, national)) = resolve_plus(&digits) else {
                return self.refuse();
            };
            let caret = digits_before_caret
                .saturating_sub(country.dial.to_string().len())
                .min(national.len());
            return self.accept(country, national, caret);
        }
        // (3) A paste or a whole-field replacement.
        if was_paste || whole_selected {
            if whole_selected {
                return self.accept_whole(new_text, &digits, digits_before_caret);
            }
            return self.accept_paste_at(&digits, digits_before_caret, selection_digit_range);
        }
        // (4) Ordinary typing in the field's own formatted buffer.
        self.accept_typing(
            new_text,
            new_cursor_char,
            prev_cursor_char,
            &digits,
            digits_before_caret,
        )
    }

    fn refuse(&mut self) -> bool {
        self.rejected = true;
        false
    }

    /// Stores an accepted (country, national) pair: regroups the buffer,
    /// and revalidates only when the pair changed.
    fn accept(
        &mut self,
        country: &'static Country,
        national: String,
        caret_national: usize,
    ) -> bool {
        if country.dial.to_string().len() + national.len() > 15 {
            return self.refuse();
        }
        let changed = self.country.id != country.id || self.national != national;
        self.country = country;
        self.pending_plus = None;
        self.national = national;
        self.text = format_display(country, &self.national);
        self.caret = caret_national.min(self.national.len());
        self.rejected = false;
        if changed {
            self.validity = validity_of(country, &self.national);
        }
        true
    }

    /// Enters the pending-plus state on a bare typed `+`: the buffer
    /// shows the `+` alone until digits resolve a dial code.
    fn enter_pending(&mut self) -> bool {
        self.pending_plus = Some(String::new());
        self.text = "+".to_owned();
        self.validity = PhoneValidity::Empty;
        self.caret = 0;
        self.rejected = false;
        true
    }

    /// One ordinary edit while hand-typing an international number after
    /// `+`: digits accumulate raw in the buffer (ungrouped, so the
    /// pending text is stable) until they complete a dial code, then the
    /// field switches country and reformats normally. Backspace removes
    /// the last pending digit; deleting the `+` itself leaves pending
    /// for an empty field (any digits left become the national number
    /// on the current country). Digits that no dial code starts with
    /// refuse the edit, restoring the previous pending text.
    fn accept_pending(&mut self, new_text: &str, digits: &str, digits_before_caret: usize) -> bool {
        if !new_text.trim_start().starts_with('+') {
            // The `+` itself was deleted: pending ends here.
            let current = self.country;
            let caret = digits_before_caret.min(digits.len());
            return self.accept(current, digits.to_owned(), caret);
        }
        if digits.is_empty() {
            // Backspaced to a bare `+`: still pending.
            self.pending_plus = Some(String::new());
            self.text = "+".to_owned();
            self.validity = PhoneValidity::Empty;
            self.caret = 0;
            self.rejected = false;
            return true;
        }
        if let Some((country, national)) = resolve_pending(digits) {
            let caret = digits_before_caret
                .saturating_sub(country.dial.to_string().len())
                .min(national.len());
            return self.accept(country, national, caret);
        }
        if dial_prefix_possible(digits) {
            self.pending_plus = Some(digits.to_owned());
            self.text = format!("+{digits}");
            self.validity = PhoneValidity::Empty;
            self.caret = 0;
            self.rejected = false;
            return true;
        }
        self.refuse()
    }

    /// Case (3) for a whole replacement: a bare international number that
    /// parses valid switches country; anything else is read as a national
    /// number for the current country, trunk and all.
    fn accept_whole(&mut self, new_text: &str, digits: &str, digits_before_caret: usize) -> bool {
        if dial_match(digits).is_some()
            && let Ok(parsed) = phonenumber::parse(None, format!("+{digits}"))
            && phonenumber::is_valid(&parsed)
            && let Some(country) = country_of(&parsed)
        {
            let national = parsed.national().to_string();
            let caret = digits_before_caret
                .saturating_sub(country.dial.to_string().len())
                .min(national.len());
            return self.accept(country, national, caret);
        }
        let current = self.country;
        let national = match phonenumber::parse(Some(current.id), new_text) {
            Ok(parsed) => parsed.national().to_string(),
            Err(_) => strip_trunk(current, digits),
        };
        let caret = digits_before_caret.min(national.len());
        self.accept(current, national, caret)
    }

    /// Case (3) for a paste over a selection inside the number: the
    /// pasted digits splice into the national number at the selection.
    fn accept_paste_at(
        &mut self,
        digits: &str,
        digits_before_caret: usize,
        selection_digit_range: Option<(usize, usize)>,
    ) -> bool {
        let current = self.country;
        let dial = current.dial.to_string();
        if self.national.is_empty() {
            // Pasting into an empty field reads as a whole paste.
            return self.accept_whole(digits, digits, digits_before_caret);
        }
        let Some(new_national) = digits.strip_prefix(&dial) else {
            return self.refuse();
        };
        let Some((start, end)) = selection_digit_range else {
            let caret = digits_before_caret
                .saturating_sub(dial.len())
                .min(new_national.len());
            return self.accept(current, new_national.to_owned(), caret);
        };
        let prev = self.national.as_str();
        let start = start.min(prev.len());
        let end = end.clamp(start, prev.len());
        let inserted_len = (new_national.len() + end - start)
            .checked_sub(prev.len())
            .unwrap_or(usize::MAX);
        if inserted_len == usize::MAX || start + inserted_len > new_national.len() {
            return self.refuse();
        }
        let mut candidate = String::with_capacity(new_national.len());
        candidate.push_str(&prev[..start]);
        candidate.push_str(&new_national[start..start + inserted_len]);
        candidate.push_str(&prev[end..]);
        self.accept(current, candidate, start + inserted_len)
    }

    /// Case (4): typing, deleting and separator edits in the formatted
    /// buffer, whose `+dial` any accepted result keeps.
    fn accept_typing(
        &mut self,
        new_text: &str,
        new_cursor_char: usize,
        prev_cursor_char: usize,
        digits: &str,
        digits_before_caret: usize,
    ) -> bool {
        let current = self.country;
        let dial = current.dial.to_string();
        if self.national.is_empty() {
            // The buffer was empty, so there is no dial prefix in it yet:
            // the digits typed are the national number.
            let caret = digits_before_caret.min(digits.len());
            return self.accept(current, digits.to_owned(), caret);
        }
        if digits_before_caret < dial.len() {
            // The caret is inside the `+dial` prefix: not editable.
            return self.refuse();
        }
        let prev_digits = format!("{}{}", dial, self.national);
        let caret_national = digits_before_caret
            .saturating_sub(dial.len())
            .min(self.national.len());
        if digits == prev_digits {
            if new_text.chars().count() < self.text.chars().count() {
                // A separator was deleted: backspace takes the digit
                // before the caret, forward delete the digit after it.
                // Separators themselves are never the deleted thing.
                if new_cursor_char < prev_cursor_char {
                    let before =
                        digits_before(&self.text, prev_cursor_char).saturating_sub(dial.len());
                    if before == 0 {
                        return self.refuse();
                    }
                    let mut candidate = self.national.clone();
                    candidate.remove(before - 1);
                    return self.accept(current, candidate, before - 1);
                }
                if caret_national >= self.national.len() {
                    return self.refuse();
                }
                let mut candidate = self.national.clone();
                candidate.remove(caret_national);
                return self.accept(current, candidate, caret_national);
            }
            // A separator was typed, or nothing changed: the digits and
            // the caret's digit stay where they are.
            return self.accept(current, self.national.clone(), caret_national);
        }
        let Some(candidate) = digits.strip_prefix(&dial) else {
            return self.refuse();
        };
        let caret = digits_before_caret
            .saturating_sub(dial.len())
            .min(candidate.len());
        self.accept(current, candidate.to_owned(), caret)
    }
}

/// Whether the parentheses in `text` open and close in order.
fn brackets_balanced(text: &str) -> bool {
    let mut depth = 0i32;
    for c in text.chars() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0
}

/// Resolves pending hand-typed international `digits` once they start
/// with a complete dial code (prefix-free, so no longer code can still
/// extend it). A longer run resolves to the parsed region when the crate
/// names one — shared codes like +1 keep their main country only until
/// the national digits disambiguate in a later parse.
fn resolve_pending(digits: &str) -> Option<(&'static Country, String)> {
    let (main, len) = dial_match(digits)?;
    if digits.len() > len
        && let Ok(parsed) = phonenumber::parse(None, format!("+{digits}"))
        && let Some(country) = country_of(&parsed)
    {
        return Some((country, parsed.national().to_string()));
    }
    Some((main, digits[len..].to_owned()))
}

/// Whether some dial code starts with `digits`: still collectable.
fn dial_prefix_possible(digits: &str) -> bool {
    !digits.is_empty()
        && countries()
            .iter()
            .any(|country| country.dial.to_string().starts_with(digits))
}

/// Resolves the digits behind a leading `+`: the parsed country and its
/// national number when the crate parses them, else the longest dial-code
/// match's main country with one trunk stripped when the remainder is a
/// length that country allows. `None` (the `001` world region, or no dial
/// code at all) refuses the edit.
fn resolve_plus(digits: &str) -> Option<(&'static Country, String)> {
    if let Ok(parsed) = phonenumber::parse(None, format!("+{digits}")) {
        return country_of(&parsed).map(|country| (country, parsed.national().to_string()));
    }
    let (country, len) = dial_match(digits)?;
    Some((country, strip_trunk(country, &digits[len..])))
}

/// Empty while there are no digits; valid when the metadata accepts them
/// for the country; invalid at an allowed length or past the longest
/// allowed one; incomplete below every allowed length.
fn validity_of(country: &Country, national: &str) -> PhoneValidity {
    if national.is_empty() {
        return PhoneValidity::Empty;
    }
    let valid = phonenumber::parse(Some(country.id), national)
        .is_ok_and(|parsed| phonenumber::is_valid(&parsed));
    if valid {
        return PhoneValidity::Valid;
    }
    let longest = country_format(country).lengths.iter().max().copied();
    if length_allowed(country, national.len())
        || longest.is_some_and(|max| national.len() > max as usize)
    {
        PhoneValidity::Invalid
    } else {
        PhoneValidity::Incomplete
    }
}

/// The country's example number formatted for display, cached per
/// country. The general descriptor comes first, then mobile, then
/// fixed-line; only a country with none at all falls back to the United
/// States placeholder.
fn hint_for(country: &'static Country) -> &'static str {
    static HINTS: OnceLock<Mutex<HashMap<Id, &'static str>>> = OnceLock::new();
    let cache = HINTS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(hint) = cache.get(&country.id) {
        return hint;
    }
    let hint: &'static str = match metadata(country) {
        Some(meta) => {
            let descriptors = meta.descriptors();
            let example = descriptors
                .general()
                .example()
                .or_else(|| descriptors.mobile().and_then(|d| d.example()))
                .or_else(|| descriptors.fixed_line().and_then(|d| d.example()));
            match example {
                Some(example) => Box::leak(format_display(country, example).into_boxed_str()),
                None => "+1 555 123 4567",
            }
        }
        None => "+1 555 123 4567",
    };
    cache.insert(country.id, hint);
    hint
}

/// The country popup's id as last drawn, for tests and the demo.
pub fn current_popup_id(ctx: &egui::Context) -> Option<egui::Id> {
    ctx.data(|data| data.get_temp(egui::Id::unique("phone-input-popup")))
}

/// Draws the picker button, its popup and the phone field as one row, and
/// returns the field's response. The caller keeps its own bookkeeping
/// (initial focus, the Enter check) on that response. A country picked in
/// the popup is applied before the field is drawn that frame.
pub fn show(
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: Locale,
    input: &mut PhoneInput,
    salt: &str,
) -> egui::Response {
    let ctx = ui.ctx().clone();
    let field_id = egui::Id::unique(salt);
    let prev_text = input.text.clone();
    let prev_state = egui::TextEdit::load_state(&ctx, field_id);
    let prev_range = prev_state
        .as_ref()
        .and_then(|state| state.cursor.char_range());
    let prev_cursor_char =
        prev_range.map_or(prev_text.chars().count(), |range| range.primary.index.0);
    let prev_char_count = prev_text.chars().count();
    let whole_selected = prev_range.is_some_and(|range| {
        let (a, b) = (range.primary.index.0, range.secondary.index.0);
        a.min(b) == 0 && a.max(b) == prev_char_count
    });
    let dial_len = input.country.dial.to_string().len();
    let selection_digit_range = prev_range.map(|range| {
        let (a, b) = (range.primary.index.0, range.secondary.index.0);
        let national_len = input.national.len();
        let start = digits_before(&prev_text, a.min(b))
            .saturating_sub(dial_len)
            .min(national_len);
        let end = digits_before(&prev_text, a.max(b))
            .saturating_sub(dial_len)
            .min(national_len);
        (start, end.max(start))
    });

    let button = picker_button(ui, palette, input.country);
    let popup_id = button.id.with("country-popup");
    // Remembered for tests and the demo, which otherwise cannot name
    // the popup of a button laid out without a fixed id.
    ctx.data_mut(|data| {
        data.insert_temp(egui::Id::unique("phone-input-popup"), popup_id);
    });
    if input.picker_open {
        input.picker_open = false;
        egui::Popup::open_id(&ctx, popup_id);
    }
    let was_open = ctx
        .data(|data| data.get_temp::<bool>(popup_id.with("was-open")))
        .unwrap_or(false);
    let shown = egui::Popup::menu(&button)
        .id(popup_id)
        .width(320.0_f32.min((ctx.content_rect().width() - 48.0).max(1.0)))
        .frame(widgets::menu_frame(palette))
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            picker_popup(ui, palette, locale, input, popup_id, was_open);
        })
        .is_some();
    ctx.data_mut(|data| data.insert_temp(popup_id.with("was-open"), shown));
    let popup_open = shown || egui::Popup::is_id_open(&ctx, popup_id);
    ui.add_space(8.0);

    let mut buffer = input.text.clone();
    let output = egui::TextEdit::singleline(&mut buffer)
        .id(field_id)
        .hint_text(
            egui::RichText::new(input.hint())
                .color(palette.dim)
                .font(theme::regular(16.0)),
        )
        .font(theme::regular(16.0))
        .text_color(palette.text)
        .frame(egui::Frame::NONE)
        .desired_width(f32::INFINITY)
        .show(ui);
    let response = output.response.response;
    if input.focus_phone {
        input.focus_phone = false;
        response.request_focus();
    } else if !response.has_focus() && input.national.is_empty() && !popup_open {
        // The dialog's initial-focus rule: an empty field takes focus
        // until the reader types (or opens the picker).
        response.request_focus();
    }

    if buffer != prev_text {
        let composing = ui.input(|input| {
            input
                .events
                .iter()
                .any(|event| matches!(event, egui::Event::Ime(_)))
        });
        if !composing {
            let was_paste = ui.input(|input| {
                input
                    .events
                    .iter()
                    .any(|event| matches!(event, egui::Event::Paste(_)))
            });
            let caret_after = output
                .cursor_range
                .map_or(buffer.chars().count(), |range| range.primary.index.0);
            let accepted = input.apply_edit(
                &buffer,
                caret_after,
                prev_cursor_char,
                was_paste,
                whole_selected,
                selection_digit_range,
            );
            let mut state = output.state.clone();
            if accepted {
                // While pending, the buffer's digits are the pending
                // international digits alone; afterwards they are the
                // dial code plus the national caret.
                let caret_digits = match &input.pending_plus {
                    Some(pending) => pending.len(),
                    None => input.country.dial.to_string().len() + input.caret,
                };
                let caret_char = digit_offset(&input.text, caret_digits);
                state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::one(
                        egui::text::CCursor::new(caret_char),
                    )));
            } else {
                state.cursor.set_char_range(prev_range);
            }
            egui::TextEdit::store_state(&ctx, field_id, state);
            // The field painted the raw edit; the formatted buffer (or
            // the restored one) shows next frame.
            ctx.request_repaint();
        }
    }
    response
}

/// The picker button: `{name} +{dial}` cut to the room the row leaves,
/// with the chevron that says it opens. Its accessible name is the whole
/// choice.
fn picker_button(ui: &mut egui::Ui, palette: &Palette, country: &Country) -> egui::Response {
    let label = format!("{} +{}", country.name, country.dial);
    let font = theme::regular(16.0);
    let max_label = 150.0_f32.min((ui.available_width() / 2.0).max(0.0));
    let line = widgets::line(ui, &label, font.clone(), palette.text, max_label, 1);
    let chevron = 14.0;
    let pad_x = 6.0;
    let gap = 4.0;
    let width = pad_x + line.size().x + gap + chevron + pad_x;
    let height = ui.ctx().fonts_mut(|fonts| fonts.row_height(&font)) + 4.0;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    theme::reveal_focus(&response);
    let accessible = format!("{}, code +{}", country.name, country.dial);
    response.widget_info(|| {
        let mut info =
            egui::WidgetInfo::labeled(egui::Role::ComboBox, ui.is_enabled(), &accessible);
        info.current_text_value = Some(label.clone());
        info
    });
    if ui.is_rect_visible(rect) {
        if response.hovered() {
            ui.painter()
                .rect_filled(rect, egui::CornerRadius::same(6), palette.surface_hover);
        }
        line.paint(
            ui,
            egui::pos2(rect.left() + pad_x, rect.center().y - line.size().y / 2.0),
            palette.text,
        );
        let chevron_rect = egui::Rect::from_center_size(
            egui::pos2(rect.right() - pad_x - chevron / 2.0, rect.center().y),
            egui::Vec2::splat(chevron),
        );
        theme::paint_icon(
            ui,
            Icon::ChevronDown,
            chevron_rect,
            chevron,
            palette.secondary,
        );
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The inside of the country popup: a search field over the scrolling
/// list, with the keyboard on its highlighted row while it is open.
fn picker_popup(
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: Locale,
    input: &mut PhoneInput,
    popup_id: egui::Id,
    was_open: bool,
) {
    let just_opened = !was_open;
    let search_id = popup_id.with("search");
    if just_opened {
        // A reopened popup starts unfiltered, on the current country in
        // the full list, never on a stale query from last time.
        input.picker_query.clear();
        input.picker_cursor = 0;
    }
    let mut query = input.picker_query.clone();
    let search = ui.add(
        egui::TextEdit::singleline(&mut query)
            .id(search_id)
            .hint_text(
                egui::RichText::new(gettext(locale, "Search countries").into_owned())
                    .color(palette.dim)
                    .font(theme::regular(13.5)),
            )
            .font(theme::regular(13.5))
            .text_color(palette.text)
            .frame(egui::Frame::NONE)
            .desired_width(f32::INFINITY),
    );
    if query != input.picker_query {
        input.picker_query = query;
        let len = filter_countries(&input.picker_query).len();
        input.picker_cursor = input.picker_cursor.min(len.saturating_sub(1));
    }
    let filtered = filter_countries(&input.picker_query);
    if just_opened {
        search.request_focus();
        let current = filtered
            .iter()
            .position(|country| country.id == input.country.id)
            .unwrap_or(0);
        input.picker_cursor = current.min(filtered.len().saturating_sub(1));
    }

    // The keyboard rides the highlighted row while the popup is open.
    // Enter picks, Escape closes only the popup (consumed before the
    // dialog behind it can see it).
    let keys = ui.input(|input| {
        let mut found = (false, false, false, false);
        for event in &input.events {
            if let egui::Event::Key {
                key, pressed: true, ..
            } = event
            {
                match key {
                    egui::Key::ArrowDown => found.0 = true,
                    egui::Key::ArrowUp => found.1 = true,
                    egui::Key::Enter => found.2 = true,
                    egui::Key::Escape => found.3 = true,
                    _ => {}
                }
            }
        }
        found
    });
    let mut moved = false;
    let mut picked: Option<&'static Country> = None;
    if keys.3 {
        ui.input_mut(|input| {
            input.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
        });
        egui::Popup::close_id(ui.ctx(), popup_id);
    }
    if keys.0 && !filtered.is_empty() {
        ui.input_mut(|input| {
            input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown);
        });
        input.picker_cursor = (input.picker_cursor + 1).min(filtered.len() - 1);
        moved = true;
    }
    if keys.1 && !filtered.is_empty() {
        ui.input_mut(|input| {
            input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp);
        });
        input.picker_cursor = input.picker_cursor.saturating_sub(1);
        moved = true;
    }
    if keys.2
        && let Some(country) = filtered.get(input.picker_cursor)
    {
        ui.input_mut(|input| {
            input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
        });
        picked = Some(country);
    }

    let current_id = input.country.id;
    let font = theme::regular(13.5);
    egui::ScrollArea::vertical()
        .max_height(300.0)
        .show(ui, |ui| {
            for (index, country) in filtered.iter().enumerate() {
                let width = ui.available_width();
                let (rect, response) =
                    ui.allocate_exact_size(egui::vec2(width, 28.0), egui::Sense::click());
                let highlighted = index == input.picker_cursor;
                let current = country.id == current_id;
                let accessible = format!("{}, code +{}", country.name, country.dial);
                theme::reveal_focus(&response);
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &accessible)
                });
                response
                    .clone()
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if highlighted && moved {
                    response.scroll_to_me(Some(egui::Align::Center));
                }
                if ui.is_rect_visible(rect) {
                    if response.hovered() || highlighted {
                        ui.painter().rect_filled(
                            rect,
                            egui::CornerRadius::same(6),
                            palette.surface_hover,
                        );
                    }
                    let mut x = rect.left() + 8.0;
                    if current {
                        let check = egui::Rect::from_center_size(
                            egui::pos2(x + 8.0, rect.center().y),
                            egui::Vec2::splat(16.0),
                        );
                        theme::paint_icon(ui, Icon::Check, check, 16.0, palette.accent);
                        x += 24.0;
                    }
                    let dial_label = format!("+{}", country.dial);
                    let dial_line =
                        widgets::line(ui, &dial_label, font.clone(), palette.dim, 64.0, 1);
                    let name_width = (rect.right() - x - dial_line.size().x - 16.0).max(0.0);
                    let name =
                        widgets::line(ui, country.name, font.clone(), palette.text, name_width, 1);
                    name.paint(
                        ui,
                        egui::pos2(x, rect.center().y - name.size().y / 2.0),
                        palette.text,
                    );
                    dial_line.paint(
                        ui,
                        egui::pos2(
                            rect.right() - 8.0 - dial_line.size().x,
                            rect.center().y - dial_line.size().y / 2.0,
                        ),
                        palette.dim,
                    );
                }
                if response.clicked() {
                    picked = Some(country);
                }
            }
        });

    if let Some(country) = picked {
        input.set_country(country);
        input.picked = true;
        input.picker_open = false;
        input.picker_query.clear();
        input.picker_cursor = 0;
        input.focus_phone = true;
        egui::Popup::close_id(ui.ctx(), popup_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use phonenumber::country::Id;
    use std::collections::HashSet;

    fn country(id: Id) -> &'static Country {
        country_by_id(id).expect("the country is listed")
    }

    fn digits_of(text: &str) -> String {
        text.chars().filter(|c| c.is_ascii_digit()).collect()
    }

    #[test]
    fn templates_group_mobile_landline_us_pt_and_ie_numbers() {
        let br = country(Id::BR);
        assert_eq!(format_national(br, "11987654321"), "(11) 98765-4321");
        assert_eq!(format_national(br, "1131234567"), "(11) 3123-4567");
        assert_eq!(
            format_national(country(Id::US), "5550104477"),
            "(555) 010-4477"
        );
        assert_eq!(format_national(country(Id::PT), "912345678"), "912 345 678");
        assert_eq!(format_national(country(Id::IE), "871234567"), "87 123 4567");
        // Partial growth fills groups left to right.
        assert_eq!(format_national(br, "119"), "(11) 9");
        assert_eq!(format_display(br, "119"), "+55 (11) 9");
        assert_eq!(format_display(br, ""), "");
    }

    #[test]
    fn every_database_region_except_001_has_a_real_name() {
        let mut listed = 0;
        for meta in DATABASE.iter() {
            if meta.id() == "001" {
                continue;
            }
            listed += 1;
            let id = Id::from_str(meta.id()).expect("the id parses");
            let country = country(id);
            assert_ne!(country.name, meta.id(), "{} has only its id", meta.id());
            assert_eq!(country.dial, meta.country_code());
        }
        assert_eq!(countries().len(), listed);
        // Shared dial codes keep every territory.
        for dial in [1u16, 44, 47] {
            let count = countries().iter().filter(|c| c.dial == dial).count();
            assert!(count > 1, "+{dial} keeps its territories");
        }
        assert_eq!(
            countries()
                .iter()
                .filter(|c| c.dial == 44)
                .map(|c| c.id.as_ref())
                .collect::<HashSet<_>>(),
            HashSet::from(["GB", "GG", "IM", "JE"])
        );
        // Spot checks and uniqueness: no two rows share a display name.
        assert_eq!(country(Id::BR).name, "Brazil");
        assert_eq!(country(Id::US).name, "United States");
        assert_eq!(country(Id::PT).name, "Portugal");
        let names: HashSet<&str> = countries().iter().map(|c| c.name).collect();
        assert_eq!(names.len(), countries().len(), "every name is unique");
    }

    #[test]
    fn new_caledonia_groups_with_spaces_and_submits() {
        // The crate groups NC with `.`, which the submit gate refuses;
        // template derivation normalizes it to spaces.
        let nc = country(Id::NC);
        assert_eq!(format_national(nc, "912345"), "91 23 45");
        let mut input = PhoneInput::new(nc);
        assert!(input.replace_display("912345"));
        assert_eq!(input.text(), "+687 91 23 45");
        assert!(input.digits_ready());
    }

    /// Types one character at the end of the buffer, caret at the end.
    fn type_char(input: &mut PhoneInput, c: char) -> bool {
        let mut text = input.text().to_owned();
        let prev = text.chars().count();
        text.push(c);
        input.apply_edit(&text, prev + 1, prev, false, false, None)
    }

    /// Backspaces at the end of the buffer.
    fn backspace(input: &mut PhoneInput) -> bool {
        let text = input.text().to_owned();
        let prev = text.chars().count();
        let new_text: String = text.chars().take(prev - 1).collect();
        input.apply_edit(&new_text, prev - 1, prev, false, false, None)
    }

    #[test]
    fn hand_typed_plus_collects_until_the_dial_code_completes() {
        let mut input = PhoneInput::new(country(Id::US));
        assert!(type_char(&mut input, '+'));
        assert!(input.pending_plus());
        assert_eq!(input.text(), "+");
        assert_eq!(input.validity(), PhoneValidity::Empty);
        assert!(type_char(&mut input, '5'));
        assert!(input.pending_plus(), "5 alone is no dial code yet");
        assert_eq!(input.text(), "+5");
        assert_eq!(
            input.country().id,
            Id::US,
            "country unchanged while pending"
        );
        assert!(type_char(&mut input, '5'));
        assert!(!input.pending_plus(), "55 completes Brazil's code");
        assert_eq!(input.country().id, Id::BR);
        for c in "11987654321".chars() {
            assert!(type_char(&mut input, c), "typing {c}");
        }
        assert_eq!(input.text(), "+55 (11) 98765-4321");
        assert_eq!(input.e164().as_deref(), Some("5511987654321"));
        assert_eq!(input.validity(), PhoneValidity::Valid);
    }

    #[test]
    fn backspace_leaves_pending_plus_to_an_empty_field() {
        let mut input = PhoneInput::new(country(Id::US));
        assert!(type_char(&mut input, '+'));
        assert!(type_char(&mut input, '5'));
        assert_eq!(input.text(), "+5");
        assert!(backspace(&mut input));
        assert!(input.pending_plus(), "a bare + is still pending");
        assert_eq!(input.text(), "+");
        assert!(backspace(&mut input));
        assert!(!input.pending_plus(), "deleting the + exits pending");
        assert_eq!(input.text(), "");
        assert_eq!(input.country().id, Id::US);
        assert!(type_char(&mut input, '5'));
        assert_eq!(input.national(), "5", "digits are national again");
    }

    #[test]
    fn unresolvable_hand_typed_plus_is_refused_at_the_dead_end() {
        let mut input = PhoneInput::new(country(Id::US));
        assert!(type_char(&mut input, '+'));
        assert!(type_char(&mut input, '8'), "8 still prefixes 81, 82, …");
        assert_eq!(input.text(), "+8");
        assert!(!type_char(&mut input, '0'), "no dial code starts with 80");
        assert_eq!(input.text(), "+8", "the refused digit changed nothing");
        assert!(input.pending_plus());
        assert!(!type_char(&mut input, '+'), "a second + refuses");
        assert_eq!(input.text(), "+8");
    }

    #[test]
    fn exceeding_fifteen_digits_is_refused_unchanged() {
        let mut input = PhoneInput::new(country(Id::BR));
        input.replace_display("11987654321");
        let before = (
            input.national().to_owned(),
            input.text().to_owned(),
            input.caret_digit(),
        );
        let grown = format!("{}99999", input.text());
        let end = grown.chars().count();
        assert!(!input.apply_edit(&grown, end, end - 5, false, false, None));
        assert_eq!(input.national(), before.0);
        assert_eq!(input.text(), before.1);
        assert_eq!(input.caret_digit(), before.2);
    }

    #[test]
    fn brazil_area_55_digits_never_switch_a_foreign_field() {
        // 55 is Santa Maria's area code, and also Brazil's dial code.
        // Probing phonenumber 0.3.10 (candidates 55987654321,
        // 55912345678, 5531234567, 5521234567, 5541234567): BOTH readings
        // strip the 55 to the same national digits and neither parses
        // valid -- a national parse with a BR hint strips the country's
        // own dial code too. So no BR national number starting with its
        // dial code survives intact and valid; there is no both-readings
        // case to force. What accept_whole must still guarantee: when
        // the international parse is not valid, a field keeps its own
        // country and reads the digits as its national number.
        let mut input = PhoneInput::new(country(Id::PT));
        assert!(input.replace_display("55987654321"));
        assert_eq!(
            input.country().id,
            Id::PT,
            "no switch on an invalid international parse"
        );
        assert_eq!(input.national(), "55987654321");

        // On a BR field the same digits stay Brazilian, stripped by the
        // crate's own parse to the (invalid) 9-digit national either way.
        let mut input = PhoneInput::new(country(Id::BR));
        assert!(input.replace_display("55987654321"));
        assert_eq!(input.country().id, Id::BR);
        assert_eq!(input.national(), "987654321");
    }

    #[test]
    fn caret_mapping_round_trips_including_separators() {
        let text = "+55 (11) 98765-4321";
        for index in 0..=13 {
            assert_eq!(
                digits_before(text, digit_offset(text, index)),
                index,
                "{index}"
            );
        }
        assert_eq!(digit_offset(text, 0), 0);
        assert_eq!(digit_offset(text, 2), 3, "after the dial code");
        // A caret on the `(` counts the digits before it, and maps back
        // to just after the preceding digit.
        assert_eq!(digits_before(text, 4), 2);
        assert_eq!(digits_before(text, 8), 4);
        assert_eq!(digit_offset(text, 99), text.chars().count());
    }

    #[test]
    fn typing_grows_and_regroups_at_the_eleventh_digit() {
        let mut input = PhoneInput::new(country(Id::BR));
        assert!(input.replace_display("1131234567"));
        assert_eq!(input.text(), "+55 (11) 3123-4567");
        assert_eq!(input.validity(), PhoneValidity::Valid);
        let before = input.text().chars().count();
        let grown = format!("{}8", input.text());
        assert!(input.apply_edit(&grown, before + 1, before, false, false, None));
        assert_eq!(input.national(), "11312345678");
        assert_eq!(input.text(), "+55 (11) 31234-5678");
    }

    #[test]
    fn backspace_and_forward_delete_over_a_separator_take_a_digit() {
        // "+55 (11) 98765-4321": char 8 is the space after (11).
        let back = || {
            let mut input = PhoneInput::new(country(Id::BR));
            input.replace_display("11987654321");
            input
        };
        let mut input = back();
        let deleted: String = input
            .text()
            .chars()
            .enumerate()
            .filter(|(at, _)| *at != 8)
            .map(|(_, c)| c)
            .collect();
        assert!(input.apply_edit(&deleted, 8, 9, false, false, None));
        assert_eq!(
            input.national(),
            "1987654321",
            "backspace took the bracketed digit"
        );

        let mut input = back();
        assert!(input.apply_edit(&deleted, 8, 8, false, false, None));
        assert_eq!(
            input.national(),
            "1187654321",
            "forward delete took the next digit"
        );
    }

    #[test]
    fn mid_string_insertion_splices_digits() {
        let mut input = PhoneInput::new(country(Id::BR));
        input.replace_display("11987654321");
        let text = input.text().to_owned();
        let mut inserted = text.clone();
        inserted.insert(9, '3');
        assert!(input.apply_edit(&inserted, 10, 9, false, false, None));
        assert_eq!(input.national(), "113987654321");
        assert_eq!(input.caret_digit(), 3);
    }

    #[test]
    fn paste_with_country_code_switches_country() {
        let mut input = PhoneInput::new(country(Id::US));
        assert!(input.replace_display("+55 11 98765-4321"));
        assert_eq!(input.country().id, Id::BR);
        assert_eq!(input.national(), "11987654321");
        assert_eq!(input.validity(), PhoneValidity::Valid);

        // A bare international paste switches the same way.
        let mut input = PhoneInput::new(country(Id::US));
        assert!(input.replace_display("5511987654321"));
        assert_eq!(input.country().id, Id::BR);
    }

    #[test]
    fn paste_strips_a_trunk_prefix() {
        let mut input = PhoneInput::new(country(Id::GB));
        assert!(input.replace_display("020 7946 0018"));
        assert_eq!(input.country().id, Id::GB);
        assert_eq!(input.national(), "2079460018");
    }

    #[test]
    fn letters_and_unbalanced_pastes_are_refused_whole() {
        let mut input = PhoneInput::new(country(Id::BR));
        input.replace_display("11987654321");
        let before = (input.national().to_owned(), input.text().to_owned());
        let caret_before = input.caret_digit();
        assert!(!input.apply_edit("+55 11 98765-4321 ext. 89", 26, 19, true, true, None));
        assert_eq!(
            (input.national(), input.text()),
            (before.0.as_str(), before.1.as_str())
        );
        assert_eq!(
            input.caret_digit(),
            caret_before,
            "a refusal moves no caret"
        );
        assert!(input.rejected());

        let mut input = PhoneInput::new(country(Id::US));
        assert!(!input.replace_display("+1 (555 123-4567"));
        assert!(!input.digits_ready());
    }

    #[test]
    fn switching_country_keeps_digits_and_regroups() {
        let mut input = PhoneInput::new(country(Id::BR));
        input.replace_display("11987654321");
        input.set_country(country(Id::US));
        assert_eq!(input.national(), "11987654321");
        assert_eq!(input.text(), "+1 (119) 876-54321");
    }

    #[test]
    fn validity_and_feedback_follow_the_digits() {
        let mut input = PhoneInput::new(country(Id::BR));
        assert_eq!(input.validity(), PhoneValidity::Empty);
        assert_eq!(input.feedback(Locale::English), None);
        input.replace_display("119");
        assert_eq!(input.validity(), PhoneValidity::Incomplete);
        assert_eq!(
            input.feedback(Locale::English).as_deref(),
            Some("Incomplete number")
        );

        let mut input = PhoneInput::new(country(Id::US));
        input.replace_display("+1 (555) 010-4477");
        assert_eq!(input.validity(), PhoneValidity::Invalid);
        assert_eq!(
            input.feedback(Locale::English).as_deref(),
            Some("This number does not look valid for United States")
        );
        // Validity is feedback only: the old gate still passes these digits.
        assert!(input.digits_ready());
        assert_eq!(input.e164().as_deref(), Some("15550104477"));
        assert_eq!(input.hint(), "+1 (201) 555-0123");

        // Past the longest allowed length (11 for BR) is invalid, not
        // incomplete: twelve national digits still fit E.164 overall.
        let mut input = PhoneInput::new(country(Id::BR));
        input.replace_display("119876543210");
        assert_eq!(input.validity(), PhoneValidity::Invalid);
    }

    #[test]
    fn brazil_hint_comes_from_its_example() {
        let input = PhoneInput::new(country(Id::BR));
        assert_eq!(input.hint(), "+55 (11) 96123-4567");
    }

    #[test]
    fn picker_search_matches_name_id_and_dial() {
        let br = country(Id::BR);
        assert!(country_matches(br, "bra"));
        assert!(country_matches(br, "BR"));
        assert!(country_matches(br, "55"));
        assert!(
            country_matches(br, "+55"),
            "a leading + still finds the dial code"
        );
        assert!(!country_matches(br, "xyz"));
        assert!(country_matches(country(Id::CI), "cote"));
        assert!(filter_countries("55").iter().all(|c| c.dial == 55));
    }

    #[test]
    fn default_country_prefers_session_then_own_number_then_locale() {
        assert_eq!(
            default_country(
                Some(Id::PT),
                Some("5511987654321@s.whatsapp.net"),
                Locale::German
            )
            .id,
            Id::PT
        );
        assert_eq!(
            default_country(None, Some("5511987654321@s.whatsapp.net"), Locale::German).id,
            Id::BR
        );
        assert_eq!(
            default_country(None, Some("351912345678@s.whatsapp.net"), Locale::English).id,
            Id::PT
        );
        assert_eq!(
            default_country(None, None, Locale::PortugueseBrazil).id,
            Id::BR
        );
        assert_eq!(
            default_country(None, None, Locale::ChineseTraditional).id,
            Id::TW
        );
        assert_eq!(default_country(None, None, Locale::English).id, Id::US);
        assert_eq!(
            default_country(None, Some("not-a-number"), Locale::German).id,
            Id::DE
        );
    }

    #[test]
    fn digits_only_drops_everything_but_ascii_digits() {
        assert_eq!(digits_only("+55 11 98765-4321"), "5511987654321");
        assert_eq!(digits_only("(11) 9"), "119");
        assert_eq!(digits_only("ada"), "");
        assert_eq!(digits_only(""), "");
    }

    #[test]
    fn needle_digits_gate_on_letters() {
        assert_eq!(needle_digits("+55 11 98765-4321"), "5511987654321");
        assert_eq!(needle_digits("1199"), "1199");
        assert_eq!(needle_digits("maria11"), "", "letters stop phone matching");
        assert_eq!(needle_digits("ada"), "");
    }

    #[test]
    fn typed_numbers_parse_international_and_national() {
        let us = country(Id::US);
        let br = country(Id::BR);
        let valid = |text: &str, default: &'static Country| match parse_typed_number(text, default)
        {
            TypedNumber::Valid { country, e164 } => (country.id, e164.to_owned()),
            other => panic!("{text:?} is {other:?}"),
        };
        assert_eq!(
            valid("+55 11 98765-4321", us),
            (Id::BR, "5511987654321".to_owned())
        );
        assert_eq!(
            valid("5511987654321", us),
            (Id::BR, "5511987654321".to_owned())
        );
        assert_eq!(
            valid("11987654321", br),
            (Id::BR, "5511987654321".to_owned())
        );
        assert_eq!(
            valid("020 7946 0018", country(Id::GB)),
            (Id::GB, "442079460018".to_owned())
        );
        assert_eq!(parse_typed_number("119", br), TypedNumber::NotNumber);
        assert_eq!(
            parse_typed_number("call me maybe", br),
            TypedNumber::NotNumber
        );
        // Mostly digits but not acceptable: the hint case.
        assert_eq!(
            parse_typed_number("+1 (555) 010-4477", us),
            TypedNumber::MostlyDigits
        );
        assert_eq!(
            parse_typed_number("+800 1234 567", us),
            TypedNumber::MostlyDigits
        );
        assert_eq!(
            parse_typed_number("+55 11 98765-4321 ext. 89", us),
            TypedNumber::MostlyDigits
        );
        assert_eq!(digits_of("5511987654321").len(), 13);
    }
}
