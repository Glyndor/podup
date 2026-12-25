use super::*;

fn text(result: Result<(), Error>) -> String {
	match result {
		Ok(()) => "ok".to_string(),
		Err(e) => e.to_string(),
	}
}

#[test]
fn the_default_ceilings_are_those_of_the_old_library() {
	let limits = Limits::default();
	assert_eq!((limits.depth, limits.repetition_per_event), (128, 100));
	assert_eq!(limits.flow_depth, None);
	assert_eq!(limits.aliases, None);
	assert_eq!(limits.alias_document_bytes, None);
	assert_eq!(limits.expanded_nodes, None);
	assert_eq!(limits.expanded_bytes, None);
	assert_eq!((SIMPLE_KEY_BYTES, VERSION_DIGITS), (1024, 9));
}

#[test]
fn the_compose_ceilings_are_those_of_podup() {
	let limits = Limits::compose();
	assert_eq!((limits.depth, limits.repetition_per_event), (128, 100));
	assert_eq!(limits.flow_depth, Some(100));
	assert_eq!(limits.aliases, Some(1_000));
	assert_eq!(limits.alias_document_bytes, Some(524_288));
	assert_eq!(limits.expanded_nodes, Some(2_000_000));
	assert_eq!(limits.expanded_bytes, Some(16_777_216));
}

#[test]
fn the_128th_level_is_entered_and_the_129th_refused() {
	let mut depth = Depth::new(&Limits::default());
	for level in 0..128 {
		assert_eq!(text(depth.enter(Mark::default())), "ok", "level {level}");
	}
	let mark = Mark {
		index: 130,
		line: 0,
		column: 130,
	};
	assert_eq!(
		text(depth.enter(mark)),
		"recursion limit exceeded at line 1 column 131"
	);
	depth.leave();
	assert_eq!(text(depth.enter(mark)), "ok");
}

#[test]
fn a_document_of_two_events_allows_two_hundred_aliases() {
	let mut jumps = Jumps::new(&Limits::default(), 2);
	for n in 0..200 {
		assert_eq!(text(jumps.jump()), "ok", "jump {n}");
	}
	assert_eq!(text(jumps.jump()), "repetition limit exceeded");
}

#[test]
fn a_document_without_events_allows_no_alias() {
	let mut jumps = Jumps::new(&Limits::default(), 0);
	assert_eq!(text(jumps.jump()), "repetition limit exceeded");
}

#[test]
fn a_budget_passes_at_the_ceiling_and_fails_one_over() {
	let limits = Limits {
		expanded_nodes: Some(2),
		expanded_bytes: Some(5),
		..Limits::default()
	};
	let mut budget = Budget::new(&limits);
	assert_eq!(text(budget.node()), "ok");
	assert_eq!(budget.nodes_left(), Some(1));
	assert_eq!(text(budget.node()), "ok");
	assert_eq!(text(budget.node()), "alias expansion limit exceeded");
	assert_eq!(text(budget.bytes(5)), "ok");
	assert_eq!(text(budget.bytes(0)), "ok");
	assert_eq!(text(budget.bytes(1)), "alias expansion limit exceeded");
}

#[test]
fn a_budget_without_ceilings_never_fails() {
	let mut budget = Budget::new(&Limits::default());
	assert_eq!(text(budget.node()), "ok");
	assert_eq!(text(budget.bytes(usize::MAX)), "ok");
	assert_eq!(text(budget.bytes(usize::MAX)), "ok");
	assert_eq!(budget.nodes_left(), None);
}

#[test]
fn a_leave_without_an_enter_does_not_raise_the_ceiling() {
	let mut depth = Depth::new(&Limits::default());
	depth.leave();
	for level in 0..128 {
		assert_eq!(text(depth.enter(Mark::default())), "ok", "level {level}");
	}
	let mark = Mark {
		index: 130,
		line: 0,
		column: 130,
	};
	assert_eq!(
		text(depth.enter(mark)),
		"recursion limit exceeded at line 1 column 131"
	);
}

#[test]
fn a_zero_depth_refuses_the_first_level() {
	let limits = Limits {
		depth: 0,
		..Limits::default()
	};
	let mark = Mark {
		index: 3,
		line: 0,
		column: 5,
	};
	assert_eq!(
		text(Depth::new(&limits).enter(mark)),
		"recursion limit exceeded at line 1 column 6"
	);
}

#[test]
fn a_zero_byte_ceiling_refuses_the_first_byte() {
	let limits = Limits {
		expanded_bytes: Some(0),
		..Limits::default()
	};
	let mut budget = Budget::new(&limits);
	assert_eq!(text(budget.bytes(1)), "alias expansion limit exceeded");
}

#[test]
fn a_zero_node_ceiling_refuses_the_first_node() {
	let limits = Limits {
		expanded_nodes: Some(0),
		..Limits::default()
	};
	let mut budget = Budget::new(&limits);
	assert_eq!(text(budget.node()), "alias expansion limit exceeded");
	assert_eq!(budget.nodes_left(), Some(0));
}

#[test]
fn a_zero_repetition_ceiling_refuses_the_first_jump() {
	let limits = Limits {
		repetition_per_event: 0,
		..Limits::default()
	};
	let mut jumps = Jumps::new(&limits, 10);
	assert_eq!(text(jumps.jump()), "repetition limit exceeded");
}
