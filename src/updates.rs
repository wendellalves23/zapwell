//! Self-update from GitHub releases, through fastframe-update.
//!
//! The crate checks for a newer release, refuses package-managed copies,
//! downloads and verifies the update, and hands it to a helper that installs
//! it and rolls back if it does not start. ZapWell keeps its names, its
//! proxy and its interface.
//!
//! This private build publishes no signed automatic updates, so it trusts no
//! publisher key: update checks stay off, and a release is downloaded and
//! installed by hand.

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
    // This private build publishes no signed automatic updates: releases are
    // downloaded and installed by hand. A future release that publishes an
    // updater feed must add a fresh key this project controls, never the
    // ZapFast key this project grew out of.
    publisher_key: None,
    additional_publisher_keys: &[],
    ..UpdateConfig::new(
        "wendellalves23/zapwell",
        "ZapWell",
        "zapwell",
        env!("CARGO_PKG_VERSION"),
    )
};

/// An updater on the proxy-aware reqwest client.
pub fn updater() -> anyhow::Result<Updater> {
    crate::proxy::https_ready();
    let mut builder = reqwest::blocking::Client::builder();
    if let Some(proxy) = crate::proxy::reqwest_proxy() {
        builder = builder.proxy(proxy);
    }
    Ok(Updater::new(CONFIG, ReqwestTransport::new(builder)?))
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

    /// This build publishes nothing signed, so it must not carry a key: a
    /// key here made the updater trust ZapFast's releases instead.
    #[test]
    fn no_upstream_publisher_key_is_trusted() {
        assert!(
            CONFIG.publisher_key.is_none(),
            "a private build must not ship a publisher key"
        );
        assert!(
            CONFIG.additional_publisher_keys.is_empty(),
            "a private build must not ship additional publisher keys"
        );
    }

    #[test]
    fn the_updater_starts_on_github() {
        assert!(updater().unwrap().source().is_github());
    }
}
