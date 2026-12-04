//! Self-update from GitHub releases, through fastframe-update.
//!
//! The crate checks for a newer release, refuses package-managed copies,
//! downloads and verifies the update, and hands it to a helper that installs
//! it and rolls back if it does not start. ZapWell keeps its names, its
//! proxy and its interface.
//!
//! Releases are signed with ZapWell's Ed25519 publisher key, which is
//! embedded here; the private key never enters the repository. A release is
//! announced only after its `checksums.txt` verifies with that key and lists
//! a download for this platform, and a download is checked the same way.

pub use fastframe_update::{
    CHECK_INTERVAL, DownloadState, Installation, Kind, Prepared, Release, Source, Unsupported,
    Updater,
};
use fastframe_update::{MacConfig, ReqwestTransport, UpdateConfig};

/// ZapWell's releases and the names its installations have had.
pub const CONFIG: UpdateConfig = UpdateConfig {
    // Cask and bundle names from before the rename. This also accepts
    // fastsapp-* marker files and `fastsapp <version>` answers, which no
    // release produces.
    legacy_names: &["fastsapp"],
    macos: MacConfig {
        bundle_ids: &["app.zapwell.ZapWell"],
        executable_names: &[],
        legacy_bundle_names: &["FastsApp.app", "ZapFast.app"],
    },
    // ZapWell's publisher key, whose private half never enters this
    // repository. A release is announced and downloaded only when its
    // `checksums.txt` verifies with it.
    publisher_key: Some(include_str!("../assets/update-public-key.hex")),
    additional_publisher_keys: &[],
    ..UpdateConfig::new(
        "wendellalves23/zapwell",
        "ZapWell",
        "zapwell",
        env!("CARGO_PKG_VERSION"),
    )
};

/// Where a release link goes when its own page is not one this project
/// controls.
const RELEASES_URL: &str = "https://github.com/wendellalves23/zapwell/releases";

/// Refuses a configuration the updater must not run with: a build whose
/// publisher key was accidentally removed would otherwise accept an unsigned
/// `checksums.txt` as an update.
fn check_config(config: &UpdateConfig) -> anyhow::Result<()> {
    config.validate()?;
    anyhow::ensure!(
        config.publisher_key.is_some(),
        "An update feed without a publisher key would accept unsigned releases"
    );
    Ok(())
}

/// An updater on the proxy-aware reqwest client.
pub fn updater() -> anyhow::Result<Updater> {
    check_config(&CONFIG)?;
    crate::proxy::https_ready();
    let mut builder = reqwest::blocking::Client::builder();
    if let Some(proxy) = crate::proxy::reqwest_proxy() {
        builder = builder.proxy(proxy);
    }
    Ok(Updater::new(CONFIG, ReqwestTransport::new(builder)?))
}

/// The GitHub page a release's notes may open: its own URL when that is an
/// HTTPS page under ZapWell's releases, else the releases list. The release
/// comes from GitHub's API, but the dialog still opens only a page this
/// project controls.
pub fn release_notes_url(url: &str) -> &str {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return RELEASES_URL;
    };
    let path = parsed.path();
    let release = path
        .strip_prefix("/wendellalves23/zapwell/releases/tag/")
        .is_some_and(|tag| !tag.is_empty())
        || path == "/wendellalves23/zapwell/releases/latest";
    if parsed.scheme() == "https"
        && parsed.host_str() == Some("github.com")
        && parsed.port().is_none()
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.query().is_none()
        && parsed.fragment().is_none()
        && release
    {
        url
    } else {
        RELEASES_URL
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_config_is_valid() {
        CONFIG.validate().unwrap();
        assert_eq!(CONFIG.current_version, env!("CARGO_PKG_VERSION"));
        assert_eq!(CONFIG.slug, "zapwell");
    }

    /// This build trusts exactly the key ZapWell publishes with, and no
    /// other: an unsigned checksum file is never accepted as an update.
    #[test]
    fn the_zapwell_publisher_key_is_the_only_one_trusted() {
        let key = CONFIG
            .publisher_key
            .expect("a release build verifies its updates");
        assert_eq!(
            key.trim(),
            "f5426b164b2b89c8785c3e0679df3ec1ec93b4d7f5cc66deaaecc1a48cd0e83b"
        );
        assert_eq!(key.trim().len(), 64);
        assert!(
            key.trim().bytes().all(|byte| byte.is_ascii_hexdigit()),
            "the publisher key is 32 bytes of hex"
        );
        assert!(
            CONFIG.additional_publisher_keys.is_empty(),
            "no other publisher key is trusted"
        );
        CONFIG.validate().unwrap();
    }

    #[test]
    fn the_updater_starts_on_github() {
        assert!(updater().unwrap().source().is_github());
    }

    /// A build that lost its key must refuse to run the updater rather than
    /// fall back to trusting an unsigned checksum file.
    #[test]
    fn an_updater_without_a_publisher_key_is_refused() {
        let mut unsigned = CONFIG;
        unsigned.publisher_key = None;
        let error = check_config(&unsigned).unwrap_err();
        assert!(error.to_string().contains("publisher key"), "{error}");

        let mut invalid = CONFIG;
        invalid.publisher_key = Some("this is not a key");
        assert!(check_config(&invalid).is_err());
    }

    /// Only ZapWell's own release pages are opened from the update dialog.
    #[test]
    fn only_zapwells_release_pages_are_linked() {
        let tag = "https://github.com/wendellalves23/zapwell/releases/tag/v0.24.2";
        assert_eq!(release_notes_url(tag), tag);
        let latest = "https://github.com/wendellalves23/zapwell/releases/latest";
        assert_eq!(release_notes_url(latest), latest);
        let trailing = "https://github.com/wendellalves23/zapwell/releases/tag/v0.24.2/";
        assert_eq!(release_notes_url(trailing), trailing);
        for url in [
            "",
            "http://github.com/wendellalves23/zapwell/releases/tag/v0.24.2",
            "https://example.test/wendellalves23/zapwell/releases/tag/v0.24.2",
            "https://github.com.evil.test/wendellalves23/zapwell/releases/tag/v0.24.2",
            "https://github.com/wendellalves23/zapwell.evil/releases/tag/v0.24.2",
            "https://github.com/wendellalves23/zapwell/issues",
            "https://github.com/other/zapwell/releases/tag/v0.24.2",
            "https://github.com/wendellalves23/zapwell/releases/tag/",
            "https://github.com/wendellalves23/zapwell/releases/tag/v0.24.2?x=1",
            "https://github.com/wendellalves23/zapwell/releases/tag/v0.24.2#frag",
            "https://github.com:8443/wendellalves23/zapwell/releases/tag/v0.24.2",
            "https://user@github.com/wendellalves23/zapwell/releases/tag/v0.24.2",
            "https://user:pass@github.com/wendellalves23/zapwell/releases/tag/v0.24.2",
            "https://github.com@evil.test/wendellalves23/zapwell/releases/tag/v0.24.2",
            "javascript:alert(1)",
        ] {
            assert_eq!(release_notes_url(url), RELEASES_URL, "{url}");
        }
    }
}
