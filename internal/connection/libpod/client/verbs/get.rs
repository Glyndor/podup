use bytes::Bytes;
use hyper::Response;
use serde::de::DeserializeOwned;

use super::{full, read_timeout, Client, DrivenBody, Result};

impl Client {
	/// `GET` → deserialize JSON response.
	pub async fn get_json<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
		let req = Self::build_request(hyper::Method::GET, path, full(Bytes::new()), None)?;
		let resp = self.send(req, Some(read_timeout()?)).await?;
		let (status, body) = resp.read_body(Some(read_timeout()?)).await?;
		Self::check_status(status, &body)?;
		serde_json::from_slice(&body).map_err(super::PodmanError::Json)
	}

	/// `GET` → return raw `Response<DrivenBody>` for streaming.
	pub async fn get_stream(&self, path: &str) -> Result<Response<DrivenBody>> {
		let req = Self::build_request(hyper::Method::GET, path, full(Bytes::new()), None)?;
		Self::stream_or_err(self.send_streaming(req, Some(read_timeout()?)).await?).await
	}
}
