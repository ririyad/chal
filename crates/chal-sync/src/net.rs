// SPDX-License-Identifier: GPL-3.0-or-later
//! Requests to the two sites, and waiting when they ask for it.

use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use crate::{Halt, Job, SyncError, Update};

/// Both sites ask clients that get a 429 to wait; Lichess says a minute.
const PAUSE_SECONDS: u64 = 60;
/// Pauses in a row before giving up.
const MAX_PAUSES: usize = 5;
/// For one request. A page of Lichess games takes about 12 seconds.
const TIMEOUT: Duration = Duration::from_secs(300);

/// The network, so that tests can do without it.
pub trait Net {
    /// Fetches `url`. An error status is a [`Reply`], not an `Err`.
    fn get(&self, url: &str, accept: &str) -> Result<Reply, String>;

    fn sleep(&self, time: Duration);
}

pub struct Reply {
    pub status: u16,
    pub body: Box<dyn Read>,
}

/// The real network.
pub struct Web {
    agent: ureq::Agent,
}

impl Web {
    // See chal-engine's download for why ring is used although deprecated.
    #[allow(deprecated)]
    pub fn new() -> Self {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::Rustls)
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .unversioned_rustls_crypto_provider(provider)
            .build();
        let agent = ureq::Agent::config_builder()
            .tls_config(tls)
            .https_only(true)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(30)))
            .timeout_global(Some(TIMEOUT))
            .user_agent(concat!(
                "Chal/",
                env!("CARGO_PKG_VERSION"),
                " (+https://github.com/ririyad/chal)"
            ))
            .build()
            .new_agent();
        Self { agent }
    }
}

impl Default for Web {
    fn default() -> Self {
        Self::new()
    }
}

impl Net for Web {
    fn get(&self, url: &str, accept: &str) -> Result<Reply, String> {
        let response = self
            .agent
            .get(url)
            .header("Accept", accept)
            .call()
            .map_err(|error| error.to_string())?;
        Ok(Reply {
            status: response.status().as_u16(),
            body: Box::new(response.into_body().into_reader()),
        })
    }

    fn sleep(&self, time: Duration) {
        std::thread::sleep(time);
    }
}

impl Job<'_> {
    /// Fetches `url`, waiting and asking again while the site answers 429.
    pub(crate) fn get(&mut self, url: &str, accept: &str) -> Result<Reply, Halt> {
        for pause in 0..=MAX_PAUSES {
            let reply = self
                .net
                .get(url, accept)
                .map_err(|reason| SyncError::Unreachable {
                    site: self.site,
                    reason,
                })?;
            if reply.status != 429 {
                return Ok(reply);
            }
            if pause < MAX_PAUSES {
                self.wait()?;
            }
        }
        Err(SyncError::TooManyRequests(self.site).into())
    }

    /// Reports every second, so that the user can stop during a pause.
    fn wait(&mut self) -> Result<(), Halt> {
        for seconds in (1..=PAUSE_SECONDS).rev() {
            self.update(Update::Waiting { seconds })?;
            self.net.sleep(Duration::from_secs(1));
        }
        Ok(())
    }
}
