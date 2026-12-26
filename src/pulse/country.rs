//! The country a report is filed under: what the host declares, or the region
//! of the operating system's locale. Nothing is looked up on the network.

use std::sync::OnceLock;

use super::flag_set;

/// The country for something recorded now. `declared` is what the host passed
/// to the engine; `ONDE_PULSE_COUNTRY` and then the OS locale stand in for it.
pub(crate) fn resolve(declared: Option<&str>) -> Option<String> {
    if flag_set(
        std::env::var("ONDE_DISABLE_PULSE_GEOGRAPHY")
            .ok()
            .as_deref(),
    ) {
        return None;
    }
    let declared = declared.map(str::to_string).or_else(|| {
        std::env::var("ONDE_PULSE_COUNTRY")
            .ok()
            .filter(|code| !code.is_empty())
    });
    match declared {
        // A code the host got wrong is dropped, not replaced by a guess.
        Some(code) => normalize(&code),
        None => from_system(),
    }
}

fn from_system() -> Option<String> {
    static REGION: OnceLock<Option<String>> = OnceLock::new();
    REGION
        .get_or_init(|| sys_locale::get_locale().and_then(|locale| region(&locale)))
        .clone()
}

/// The region of a locale such as `sv-SE`, `zh_Hans_CN.UTF-8` or
/// `en-US-u-ca-gregory`.
fn region(locale: &str) -> Option<String> {
    locale
        .split(['.', '@'])
        .next()?
        .split(['-', '_'])
        .skip(1)
        // A single character starts an extension, which holds no region.
        .take_while(|part| part.len() > 1)
        .find(|part| part.len() == 2)
        .and_then(normalize)
}

/// Accept exactly two ASCII letters and uppercase them. ISO 3166-1
/// user-assigned codes (`AA`, `QM`–`QZ`, `XA`–`XZ`, `ZZ`) name no country and
/// are rejected, except `XK`, which Apple and Android both report for Kosovo.
fn normalize(raw: &str) -> Option<String> {
    let code = raw.trim().to_ascii_uppercase();
    let [first, second] = code.as_bytes() else {
        return None;
    };
    if !first.is_ascii_uppercase() || !second.is_ascii_uppercase() {
        return None;
    }
    let user_assigned = code == "AA"
        || code == "ZZ"
        || (*first == b'Q' && *second >= b'M')
        || (*first == b'X' && code != "XK");
    (!user_assigned).then_some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn country_codes_are_two_letters_and_never_user_assigned() {
        assert_eq!(normalize("SE").as_deref(), Some("SE"));
        assert_eq!(normalize(" id ").as_deref(), Some("ID"));
        assert_eq!(normalize("XK").as_deref(), Some("XK"));
        for rejected in [
            "", "S", "SWE", "sv_SE", "001", "S1", "ÅÄ", "AA", "QM", "XX", "ZZ",
        ] {
            assert_eq!(normalize(rejected), None, "{rejected}");
        }
    }

    #[test]
    fn the_region_is_read_from_a_locale() {
        for (locale, expected) in [
            ("sv-SE", Some("SE")),
            ("sv_SE.UTF-8", Some("SE")),
            ("zh-Hans-CN", Some("CN")),
            ("en-US-u-ca-gregory", Some("US")),
            ("de_DE@euro", Some("DE")),
            ("en", None),
            ("en-u-ca-gregory", None),
            ("es-419", None),
            ("C", None),
        ] {
            assert_eq!(region(locale).as_deref(), expected, "{locale}");
        }
    }
}
