//! The restart rule: which policies start a stopped container again.

use super::policy_restarts;

#[test]
fn always_and_unless_stopped_restart_whatever_the_exit() {
	assert!(policy_restarts(Some("always"), Some(0)));
	assert!(policy_restarts(Some("always"), Some(1)));
	assert!(policy_restarts(Some("unless-stopped"), Some(0)));
	assert!(policy_restarts(Some("unless-stopped"), None));
}

#[test]
fn on_failure_restarts_only_after_a_non_zero_exit() {
	assert!(policy_restarts(Some("on-failure"), Some(1)));
	assert!(!policy_restarts(Some("on-failure"), Some(0)));
	assert!(!policy_restarts(Some("on-failure"), None));
}

#[test]
fn no_policy_and_no_is_never_a_restart() {
	assert!(!policy_restarts(None, Some(1)));
	assert!(!policy_restarts(Some("no"), Some(1)));
}
