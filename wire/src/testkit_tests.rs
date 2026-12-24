use super::*;

#[test]
fn a_read_of_nothing_is_the_end() {
	assert_ended(Ok(0));
}

#[test]
#[should_panic(expected = "5 bytes arrived")]
fn a_read_that_still_delivers_is_not_the_end() {
	assert_ended(Ok(5));
}

#[test]
fn a_reset_is_the_end() {
	assert_ended(Err(ErrorKind::ConnectionReset.into()));
}

#[test]
fn an_abort_is_the_end() {
	assert_ended(Err(ErrorKind::ConnectionAborted.into()));
}

#[test]
#[should_panic(expected = "timed out")]
fn a_timeout_is_not_the_end() {
	assert_ended(Err(ErrorKind::TimedOut.into()));
}

#[test]
#[should_panic(expected = "boom")]
fn another_error_is_not_the_end() {
	assert_ended(Err(io::Error::other("boom")));
}

#[test]
#[should_panic(expected = "the stream did not end: 1 bytes arrived")]
fn a_read_of_one_byte_is_not_the_end() {
	assert_ended(Ok(1));
}

#[test]
#[should_panic(expected = "unexpected end of file")]
fn an_unexpected_eof_is_not_the_end() {
	assert_ended(Err(ErrorKind::UnexpectedEof.into()));
}

#[test]
#[should_panic(expected = "broken pipe")]
fn a_broken_pipe_is_not_the_end() {
	assert_ended(Err(ErrorKind::BrokenPipe.into()));
}
