//! Requests over https, with Windows' own TLS and certificates.

use std::time::Duration;

const AGENT: &str = "CodeDesignerStudio";

/// Gives up after 20 seconds; an answer that says something failed is an answer.
pub fn agent() -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    ureq::Agent::config_builder()
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(AGENT)
        .http_status_as_error(false)
        .build()
        .into()
}
