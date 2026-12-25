//! Passing a body on: by length, by chunks, or until the end. Every wait has the idle limit.

use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::HEAD_CAP;
use tokio::time::timeout;

/// How many bytes one read takes at most.
const CHUNK: usize = 16 * 1024;

/// The longest chunk size line, extensions included.
const MAX_SIZE_LINE: usize = 4096;

/// Why a body did not get through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyError {
	/// The chunked framing is not valid.
	Malformed,
	/// It holds more bytes than the limit.
	TooLarge,
	/// No byte arrived within the idle limit.
	Stalled,
	/// The side being read failed or ended early.
	Source,
	/// The side being written failed.
	Sink,
	/// A line is longer than the most the caller reads; the caller decides what that means.
	LineTooLong,
	/// The trailer section is over the head limit, or has more lines than the header limit allows.
	SectionTooLarge,
}

async fn read_some<R: AsyncRead + Unpin>(
	from: &mut R,
	into: &mut [u8],
	idle: Option<Duration>,
) -> Result<usize, BodyError> {
	let reading = from.read(into);
	let read = match idle {
		Some(idle) => timeout(idle, reading)
			.await
			.map_err(|_| BodyError::Stalled)?,
		None => reading.await,
	};
	read.map_err(|_| BodyError::Source)
}

/// Writes `bytes` whole, within the idle limit.
pub(crate) async fn send<W: AsyncWrite + Unpin>(
	to: &mut W,
	bytes: &[u8],
	idle: Option<Duration>,
) -> Result<(), BodyError> {
	let writing = async {
		to.write_all(bytes).await?;
		to.flush().await
	};
	let written = match idle {
		Some(idle) => timeout(idle, writing).await.map_err(|_| BodyError::Sink)?,
		None => writing.await,
	};
	written.map_err(|_| BodyError::Sink)
}

/// Passes on exactly `length` bytes, the first of them from `already`.
///
/// # Errors
///
/// When a side fails, ends early or stalls.
pub async fn copy_length<R, W>(
	from: &mut R,
	to: &mut W,
	already: &[u8],
	length: u64,
	idle: Option<Duration>,
) -> Result<(), BodyError>
where
	R: AsyncRead + Unpin,
	W: AsyncWrite + Unpin,
{
	let held = usize::try_from(length).map_or(already.len(), |n| n.min(already.len()));
	let first = already.get(..held).unwrap_or(already);
	send(to, first, idle).await?;
	let mut left = length.saturating_sub(first.len() as u64);
	let mut chunk = vec![0u8; CHUNK];
	while left > 0 {
		let want = usize::try_from(left).map_or(CHUNK, |n| n.min(CHUNK));
		let space = chunk.get_mut(..want).unwrap_or_default();
		let read = read_some(from, space, idle).await?;
		if read == 0 {
			return Err(BodyError::Source);
		}
		send(to, chunk.get(..read).unwrap_or_default(), idle).await?;
		left = left.saturating_sub(read as u64);
	}
	Ok(())
}

/// Passes on `already` and then everything until the source ends.
///
/// # Errors
///
/// When a side fails or stalls.
pub async fn copy_rest<R, W>(
	from: &mut R,
	to: &mut W,
	already: &[u8],
	idle: Option<Duration>,
) -> Result<(), BodyError>
where
	R: AsyncRead + Unpin,
	W: AsyncWrite + Unpin,
{
	send(to, already, idle).await?;
	let mut chunk = vec![0u8; CHUNK];
	loop {
		let read = read_some(from, &mut chunk, idle).await?;
		if read == 0 {
			return Ok(());
		}
		send(to, chunk.get(..read).unwrap_or_default(), idle).await?;
	}
}

/// The source of a chunked body, with what has been read and not yet used.
struct Input<'a, R> {
	from: &'a mut R,
	held: Vec<u8>,
	at: usize,
	idle: Option<Duration>,
}

impl<R: AsyncRead + Unpin> Input<'_, R> {
	async fn fill(&mut self) -> Result<(), BodyError> {
		if self.at < self.held.len() {
			return Ok(());
		}
		self.held.resize(CHUNK, 0);
		let read = read_some(self.from, &mut self.held, self.idle).await?;
		// The source ended inside the framing: the body is not whole.
		if read == 0 {
			return Err(BodyError::Malformed);
		}
		self.held.truncate(read);
		self.at = 0;
		Ok(())
	}

	/// One line of at most `max` bytes, without its CR LF.
	async fn line(&mut self, max: usize) -> Result<Vec<u8>, BodyError> {
		let mut out = Vec::new();
		loop {
			self.fill().await?;
			let byte = self.held.get(self.at).copied().ok_or(BodyError::Source)?;
			self.at += 1;
			if byte == b'\n' {
				return match out.pop() {
					Some(b'\r') if !out.contains(&b'\r') => Ok(out),
					_ => Err(BodyError::Malformed),
				};
			}
			if byte == 0 {
				return Err(BodyError::Malformed);
			}
			if out.len() > max {
				return Err(BodyError::LineTooLong);
			}
			out.push(byte);
		}
	}
}

/// A line that was longer than a chunk line may be is malformed there; the caller maps the other lengths itself.
fn too_long_is_malformed(error: BodyError) -> BodyError {
	match error {
		BodyError::LineTooLong => BodyError::Malformed,
		other => other,
	}
}

/// A trailer line must be a field: a token name, then a colon right after it, then a value with no control character
/// but tab. A space before the colon is not a token, so it is refused with the rest.
fn trailer_field(line: &[u8]) -> Result<(), BodyError> {
	let at = line
		.iter()
		.position(|b| *b == b':')
		.ok_or(BodyError::Malformed)?;
	let (name, rest) = line.split_at_checked(at).ok_or(BodyError::Malformed)?;
	let name = std::str::from_utf8(name).map_err(|_| BodyError::Malformed)?;
	if !crate::policy::is_token(name) {
		return Err(BodyError::Malformed);
	}
	let value = rest.get(1..).unwrap_or_default();
	if value.iter().any(|b| b.is_ascii_control() && *b != b'\t') {
		return Err(BodyError::Malformed);
	}
	Ok(())
}

/// The size a chunk line names: 1 to 16 hex digits, then nothing or an extension.
fn chunk_size(line: &[u8]) -> Option<u64> {
	let at = line.iter().position(|b| *b == b';').unwrap_or(line.len());
	let (digits, extension) = line.split_at_checked(at)?;
	let fine = |b: &u8| b.is_ascii_graphic() || *b == b' ' || *b == b'\t';
	if digits.is_empty()
		|| digits.len() > 16
		|| !digits.iter().all(u8::is_ascii_hexdigit)
		|| !extension.iter().all(fine)
	{
		return None;
	}
	u64::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()
}

/// Decodes a chunked body and writes it again, without extensions or trailers. When it is refused, the closing chunk
/// is never written, so the receiver does not take it for a whole request.
///
/// # Errors
///
/// When the framing is not valid, the body is over `max`, or a side fails or stalls.
pub async fn copy_chunked<R, W>(
	from: &mut R,
	to: &mut W,
	already: &[u8],
	max: Option<u64>,
	max_trailers: Option<usize>,
	max_trailer_lines: Option<usize>,
	idle: Option<Duration>,
) -> Result<(), BodyError>
where
	R: AsyncRead + Unpin,
	W: AsyncWrite + Unpin,
{
	let mut input = Input {
		from,
		held: already.to_vec(),
		at: 0,
		idle,
	};
	let mut total = 0u64;
	loop {
		let line = input
			.line(MAX_SIZE_LINE)
			.await
			.map_err(too_long_is_malformed)?;
		let size = chunk_size(&line).ok_or(BodyError::Malformed)?;
		if size == 0 {
			break;
		}
		total = total.checked_add(size).ok_or(BodyError::TooLarge)?;
		if max.is_some_and(|max| total > max) {
			return Err(BodyError::TooLarge);
		}
		send(to, format!("{size:x}\r\n").as_bytes(), idle).await?;
		let mut left = size;
		while left > 0 {
			input.fill().await?;
			let have = input.held.get(input.at..).unwrap_or_default();
			let take = usize::try_from(left).map_or(have.len(), |n| n.min(have.len()));
			send(to, have.get(..take).unwrap_or_default(), idle).await?;
			input.at += take;
			left = left.saturating_sub(take as u64);
		}
		input.line(0).await.map_err(too_long_is_malformed)?;
		send(to, b"\r\n", idle).await?;
	}
	// The trailer section: every line counts with its CR LF, the blank line that ends the section included. Each line
	// is a field; the fields are read and dropped.
	// Without a budget of the policy the section is bounded by the same hard cap the head has.
	let mut left = max_trailers.unwrap_or(HEAD_CAP);
	let mut lines = 0usize;
	loop {
		if left < 2 {
			return Err(BodyError::SectionTooLarge);
		}
		let line = input.line(left - 2).await.map_err(|error| match error {
			BodyError::LineTooLong => BodyError::SectionTooLarge,
			other => other,
		})?;
		left -= line.len() + 2;
		if line.is_empty() {
			break;
		}
		lines += 1;
		if max_trailer_lines.is_some_and(|max| lines > max) {
			return Err(BodyError::SectionTooLarge);
		}
		trailer_field(&line)?;
	}
	send(to, b"0\r\n\r\n", idle).await
}

#[cfg(test)]
#[path = "body_tests.rs"]
mod tests;
