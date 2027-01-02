//! Native HTTP choke point for legacy OpenCode `/api/...` routes.
//!
//! Every supported tavcode call goes through [`crate::tavcode::Link`] and `tavcode-client-core`'s
//! `ApiClient`. Any remaining legacy OpenCode endpoint fails immediately with a typed 501
//! `UnsupportedError` without issuing any network traffic.

use std::time::Duration;

use super::super::Server;
use super::Answer;
use crate::wire_error::WireError;

impl Server {
    #[inline(never)]
    pub(super) fn exchange_with_limit_sync(
        &self,
        method: &'static str,
        path: &str,
        _body: Option<&[u8]>,
        _timeout: Option<Duration>,
        _headers: &[(&str, &str)],
        _limit: u64,
    ) -> Result<Answer, WireError> {
        Err(WireError::unsupported(method, path))
    }
}
