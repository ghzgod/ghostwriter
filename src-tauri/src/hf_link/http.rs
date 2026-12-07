//! The network seam of the link check. [`HfHttp`] is the whole surface the
//! inspection needs, so tests can answer it from a table instead of the Hub.
//! [`ReqwestHttp`] is the real one: it only ever talks to huggingface.co, sends
//! the token to huggingface.co hosts only, and follows redirects only to
//! Hugging Face's own hosts.

use super::LinkError;
use crate::hf_auth::{is_huggingface_host, with_hf_auth};
use std::future::Future;
use std::time::Duration;

/// What came back. `body` is empty for a HEAD.
#[derive(Debug, Clone, Default)]
pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

pub trait HfHttp: Sync {
    /// GET `url`, reading at most `max_bytes` of the body.
    fn get(
        &self,
        url: &str,
        max_bytes: usize,
    ) -> impl Future<Output = Result<Reply, LinkError>> + Send;

    /// GET bytes `0..len` of `url`, following redirects to Hugging Face's CDN.
    fn get_prefix(
        &self,
        url: &str,
        len: usize,
    ) -> impl Future<Output = Result<Reply, LinkError>> + Send;

    /// HEAD `url` without following a redirect: HF answers 3xx when the file
    /// is readable and 401, 403 or 404 when it is not.
    fn head(&self, url: &str) -> impl Future<Output = Result<Reply, LinkError>> + Send;
}

/// Hosts a redirect from Hugging Face may land on.
pub fn is_hf_family_host(host: &str) -> bool {
    is_huggingface_host(host) || host == "hf.co" || host.ends_with(".hf.co")
}

const API_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_REDIRECTS: usize = 5;

pub struct ReqwestHttp {
    token: Option<String>,
    client: reqwest::Client,
    no_redirect: reqwest::Client,
}

impl ReqwestHttp {
    pub fn new(token: Option<String>) -> Result<Self, LinkError> {
        let policy = reqwest::redirect::Policy::custom(|attempt| {
            let allowed = attempt.url().scheme() == "https"
                && attempt.url().host_str().is_some_and(is_hf_family_host);
            if attempt.previous().len() >= MAX_REDIRECTS || !allowed {
                attempt.stop()
            } else {
                attempt.follow()
            }
        });
        let client = reqwest::Client::builder()
            .timeout(API_TIMEOUT)
            .redirect(policy)
            .build()
            .map_err(|_| LinkError::Network)?;
        let no_redirect = reqwest::Client::builder()
            .timeout(API_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| LinkError::Network)?;
        Ok(Self {
            token,
            client,
            no_redirect,
        })
    }

    fn map_err(e: reqwest::Error) -> LinkError {
        if e.is_timeout() {
            LinkError::Timeout
        } else {
            LinkError::Network
        }
    }

    async fn read(mut response: reqwest::Response, max_bytes: usize) -> Result<Reply, LinkError> {
        let status = response.status().as_u16();
        let mut body = Vec::new();
        // Stop at the cap even when the server ignores a Range header.
        while body.len() < max_bytes {
            match response.chunk().await.map_err(Self::map_err)? {
                Some(chunk) => body.extend_from_slice(&chunk),
                None => break,
            }
        }
        body.truncate(max_bytes);
        Ok(Reply { status, body })
    }
}

impl HfHttp for ReqwestHttp {
    fn get(
        &self,
        url: &str,
        max_bytes: usize,
    ) -> impl Future<Output = Result<Reply, LinkError>> + Send {
        let request = with_hf_auth(self.client.get(url), url, self.token.as_deref());
        async move {
            let response = request.send().await.map_err(Self::map_err)?;
            Self::read(response, max_bytes).await
        }
    }

    fn get_prefix(
        &self,
        url: &str,
        len: usize,
    ) -> impl Future<Output = Result<Reply, LinkError>> + Send {
        let request = with_hf_auth(self.client.get(url), url, self.token.as_deref()).header(
            reqwest::header::RANGE,
            format!("bytes=0-{}", len.max(1) - 1),
        );
        async move {
            let response = request.send().await.map_err(Self::map_err)?;
            Self::read(response, len).await
        }
    }

    fn head(&self, url: &str) -> impl Future<Output = Result<Reply, LinkError>> + Send {
        let request = with_hf_auth(self.no_redirect.head(url), url, self.token.as_deref());
        async move {
            let response = request.send().await.map_err(Self::map_err)?;
            Ok(Reply {
                status: response.status().as_u16(),
                body: Vec::new(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirects_stay_inside_hugging_face() {
        assert!(is_hf_family_host("huggingface.co"));
        assert!(is_hf_family_host("cdn-lfs.huggingface.co"));
        assert!(is_hf_family_host("cas-bridge.xethub.hf.co"));
        assert!(is_hf_family_host("hf.co"));
        assert!(!is_hf_family_host("evilhf.co"));
        assert!(!is_hf_family_host("huggingface.co.evil.org"));
        assert!(!is_hf_family_host("example.org"));
    }
}
