//! The flow collections read as events: sequences, mappings, the single pairs
//! inside a sequence, nesting with block and properties, and the refusals.

use crate::limits::Limits;
use crate::parser::dump;

#[rustfmt::skip]
const FLOWS: &[(&str, &str, &[&str])] = &[
	("F01", "[]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "-SEQ 0:1:1-0:2:2", "-DOC 1:0:2-1:0:2", "-STR 1:0:2-1:0:2"]),
	("F02", "{}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "-MAP 0:1:1-0:2:2", "-DOC 1:0:2-1:0:2", "-STR 1:0:2-1:0:2"]),
	("F03", "[a]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "-SEQ 0:2:2-0:3:3", "-DOC 1:0:3-1:0:3", "-STR 1:0:3-1:0:3"]),
	("F04", "[a, b]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "=VAL Plain \"b\" p 0:4:4-0:5:5", "-SEQ 0:5:5-0:6:6", "-DOC 1:0:6-1:0:6", "-STR 1:0:6-1:0:6"]),
	("F05", "[a,]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "-SEQ 0:3:3-0:4:4", "-DOC 1:0:4-1:0:4", "-STR 1:0:4-1:0:4"]),
	("F06", "{a: b}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "=VAL Plain \"b\" p 0:4:4-0:5:5", "-MAP 0:5:5-0:6:6", "-DOC 1:0:6-1:0:6", "-STR 1:0:6-1:0:6"]),
	("F07", "{a: b,}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "=VAL Plain \"b\" p 0:4:4-0:5:5", "-MAP 0:6:6-0:7:7", "-DOC 1:0:7-1:0:7", "-STR 1:0:7-1:0:7"]),
	("F08", "{a}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "=VAL Plain \"\" p 0:2:2-0:2:2", "-MAP 0:2:2-0:3:3", "-DOC 1:0:3-1:0:3", "-STR 1:0:3-1:0:3"]),
	("F09", "{a, b: c}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "=VAL Plain \"\" p 0:2:2-0:2:2", "=VAL Plain \"b\" p 0:4:4-0:5:5", "=VAL Plain \"c\" p 0:7:7-0:8:8", "-MAP 0:8:8-0:9:9", "-DOC 1:0:9-1:0:9", "-STR 1:0:9-1:0:9"]),
	("F10", "{a: }", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "=VAL Plain \"\" p 0:4:4-0:4:4", "-MAP 0:4:4-0:5:5", "-DOC 1:0:5-1:0:5", "-STR 1:0:5-1:0:5"]),
	("F11", "{a: , b}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "=VAL Plain \"\" p 0:4:4-0:4:4", "=VAL Plain \"b\" p 0:6:6-0:7:7", "=VAL Plain \"\" p 0:7:7-0:7:7", "-MAP 0:7:7-0:8:8", "-DOC 1:0:8-1:0:8", "-STR 1:0:8-1:0:8"]),
	("F12", "{? a}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:3:3-0:4:4", "=VAL Plain \"\" p 0:4:4-0:4:4", "-MAP 0:4:4-0:5:5", "-DOC 1:0:5-1:0:5", "-STR 1:0:5-1:0:5"]),
	("F13", "{? a : b}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:3:3-0:4:4", "=VAL Plain \"b\" p 0:7:7-0:8:8", "-MAP 0:8:8-0:9:9", "-DOC 1:0:9-1:0:9", "-STR 1:0:9-1:0:9"]),
	("F14", "{? }", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL Plain \"\" p 0:3:3-0:3:3", "=VAL Plain \"\" p 0:3:3-0:3:3", "-MAP 0:3:3-0:4:4", "-DOC 1:0:4-1:0:4", "-STR 1:0:4-1:0:4"]),
	("F15", "{?, a}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL Plain \"\" p 0:2:2-0:2:2", "=VAL Plain \"\" p 0:2:2-0:2:2", "=VAL Plain \"a\" p 0:4:4-0:5:5", "=VAL Plain \"\" p 0:5:5-0:5:5", "-MAP 0:5:5-0:6:6", "-DOC 1:0:6-1:0:6", "-STR 1:0:6-1:0:6"]),
	("F16", "{? : x}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL Plain \"\" p 0:3:3-0:3:3", "=VAL Plain \"x\" p 0:5:5-0:6:6", "-MAP 0:6:6-0:7:7", "-DOC 1:0:7-1:0:7", "-STR 1:0:7-1:0:7"]),
	("F17", "{? a, b: c}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:3:3-0:4:4", "=VAL Plain \"\" p 0:4:4-0:4:4", "=VAL Plain \"b\" p 0:6:6-0:7:7", "=VAL Plain \"c\" p 0:9:9-0:10:10", "-MAP 0:10:10-0:11:11", "-DOC 1:0:11-1:0:11", "-STR 1:0:11-1:0:11"]),
	("F18", "[\n  a,\n  b\n]\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "=VAL Plain \"a\" p 1:2:4-1:3:5", "=VAL Plain \"b\" p 2:2:9-2:3:10", "-SEQ 3:0:11-3:1:12", "-DOC 4:0:13-4:0:13", "-STR 4:0:13-4:0:13"]),
	("F19", "{\"a\":1}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL DoubleQuoted \"a\" q 0:1:1-0:4:4", "=VAL Plain \"1\" p 0:5:5-0:6:6", "-MAP 0:6:6-0:7:7", "-DOC 1:0:7-1:0:7", "-STR 1:0:7-1:0:7"]),
];

#[rustfmt::skip]
const PAIRS: &[(&str, &str, &[&str])] = &[
	("S01", "[a: b]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "=VAL Plain \"b\" p 0:4:4-0:5:5", "-MAP 0:5:5-0:5:5", "-SEQ 0:5:5-0:6:6", "-DOC 1:0:6-1:0:6", "-STR 1:0:6-1:0:6"]),
	("S02", "[a: b, c: d]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "=VAL Plain \"b\" p 0:4:4-0:5:5", "-MAP 0:5:5-0:5:5", "+MAP {} 0:7:7-0:7:7", "=VAL Plain \"c\" p 0:7:7-0:8:8", "=VAL Plain \"d\" p 0:10:10-0:11:11", "-MAP 0:11:11-0:11:11", "-SEQ 0:11:11-0:12:12", "-DOC 1:0:12-1:0:12", "-STR 1:0:12-1:0:12"]),
	("S03", "[\"a\":b]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:1:1", "=VAL DoubleQuoted \"a\" q 0:1:1-0:4:4", "=VAL Plain \"b\" p 0:5:5-0:6:6", "-MAP 0:6:6-0:6:6", "-SEQ 0:6:6-0:7:7", "-DOC 1:0:7-1:0:7", "-STR 1:0:7-1:0:7"]),
	("S04", "[? a]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:2:2", "=VAL Plain \"a\" p 0:3:3-0:4:4", "=VAL Plain \"\" p 0:4:4-0:4:4", "-MAP 0:4:4-0:4:4", "-SEQ 0:4:4-0:5:5", "-DOC 1:0:5-1:0:5", "-STR 1:0:5-1:0:5"]),
	("S05", "[? a : b]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:2:2", "=VAL Plain \"a\" p 0:3:3-0:4:4", "=VAL Plain \"b\" p 0:7:7-0:8:8", "-MAP 0:8:8-0:8:8", "-SEQ 0:8:8-0:9:9", "-DOC 1:0:9-1:0:9", "-STR 1:0:9-1:0:9"]),
	("S06", "[? a, b]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:2:2", "=VAL Plain \"a\" p 0:3:3-0:4:4", "=VAL Plain \"\" p 0:4:4-0:4:4", "-MAP 0:4:4-0:4:4", "=VAL Plain \"b\" p 0:6:6-0:7:7", "-SEQ 0:7:7-0:8:8", "-DOC 1:0:8-1:0:8", "-STR 1:0:8-1:0:8"]),
	("S07", "[a: ]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "=VAL Plain \"\" p 0:4:4-0:4:4", "-MAP 0:4:4-0:4:4", "-SEQ 0:4:4-0:5:5", "-DOC 1:0:5-1:0:5", "-STR 1:0:5-1:0:5"]),
	("S08", "[a: , b]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "=VAL Plain \"\" p 0:4:4-0:4:4", "-MAP 0:4:4-0:4:4", "=VAL Plain \"b\" p 0:6:6-0:7:7", "-SEQ 0:7:7-0:8:8", "-DOC 1:0:8-1:0:8", "-STR 1:0:8-1:0:8"]),
	("S09", "[? [a] ]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:2:2", "+SEQ [] 0:3:3-0:4:4", "=VAL Plain \"a\" p 0:4:4-0:5:5", "-SEQ 0:5:5-0:6:6", "=VAL Plain \"\" p 0:7:7-0:7:7", "-MAP 0:7:7-0:7:7", "-SEQ 0:7:7-0:8:8", "-DOC 1:0:8-1:0:8", "-STR 1:0:8-1:0:8"]),
	("S10", "[?,]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:2:2", "=VAL Plain \"\" p 0:3:3-0:3:3", "=VAL Plain \"\" p 0:3:3-0:3:3", "-MAP 0:3:3-0:3:3", "-SEQ 0:3:3-0:4:4", "-DOC 1:0:4-1:0:4", "-STR 1:0:4-1:0:4"]),
	("S11", "[? ]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:2:2", "=VAL Plain \"\" p 0:4:4-0:4:4", "=VAL Plain \"\" p 1:0:4-1:0:4", "-MAP 1:0:4-1:0:4", "ERR did not find expected ',' or ']' at line 2 column 1, while parsing a flow sequence @4"]),
	("S12", "[?]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:2:2", "=VAL Plain \"\" p 0:3:3-0:3:3", "=VAL Plain \"\" p 1:0:3-1:0:3", "-MAP 1:0:3-1:0:3", "ERR did not find expected ',' or ']' at line 2 column 1, while parsing a flow sequence @3"]),
	("S13", "[?, a]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:2:2", "=VAL Plain \"\" p 0:3:3-0:3:3", "=VAL Plain \"\" p 0:4:4-0:4:4", "-MAP 0:4:4-0:4:4", "ERR did not find expected ',' or ']' at line 1 column 5, while parsing a flow sequence @4"]),
	("S14", "[? : x]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:2:2", "=VAL Plain \"\" p 0:4:4-0:4:4", "=VAL Plain \"\" p 0:5:5-0:5:5", "-MAP 0:5:5-0:5:5", "ERR did not find expected ',' or ']' at line 1 column 6, while parsing a flow sequence @5"]),
	("S15", "[? , a]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:2:2", "=VAL Plain \"\" p 0:4:4-0:4:4", "=VAL Plain \"\" p 0:5:5-0:5:5", "-MAP 0:5:5-0:5:5", "ERR did not find expected ',' or ']' at line 1 column 6, while parsing a flow sequence @5"]),
];

#[rustfmt::skip]
const NESTED: &[(&str, &str, &[&str])] = &[
	("M01", "[[a], {b: c}]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+SEQ [] 0:1:1-0:2:2", "=VAL Plain \"a\" p 0:2:2-0:3:3", "-SEQ 0:3:3-0:4:4", "+MAP {} 0:6:6-0:7:7", "=VAL Plain \"b\" p 0:7:7-0:8:8", "=VAL Plain \"c\" p 0:10:10-0:11:11", "-MAP 0:11:11-0:12:12", "-SEQ 0:12:12-0:13:13", "-DOC 1:0:13-1:0:13", "-STR 1:0:13-1:0:13"]),
	("M02", "{a: [b], c: {d: e}}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "+SEQ [] 0:4:4-0:5:5", "=VAL Plain \"b\" p 0:5:5-0:6:6", "-SEQ 0:6:6-0:7:7", "=VAL Plain \"c\" p 0:9:9-0:10:10", "+MAP {} 0:12:12-0:13:13", "=VAL Plain \"d\" p 0:13:13-0:14:14", "=VAL Plain \"e\" p 0:16:16-0:17:17", "-MAP 0:17:17-0:18:18", "-MAP 0:18:18-0:19:19", "-DOC 1:0:19-1:0:19", "-STR 1:0:19-1:0:19"]),
	("M03", "{[a]: b}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "+SEQ [] 0:1:1-0:2:2", "=VAL Plain \"a\" p 0:2:2-0:3:3", "-SEQ 0:3:3-0:4:4", "=VAL Plain \"b\" p 0:6:6-0:7:7", "-MAP 0:7:7-0:8:8", "-DOC 1:0:8-1:0:8", "-STR 1:0:8-1:0:8"]),
	("M04", "{{a: b}: c}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "+MAP {} 0:1:1-0:2:2", "=VAL Plain \"a\" p 0:2:2-0:3:3", "=VAL Plain \"b\" p 0:5:5-0:6:6", "-MAP 0:6:6-0:7:7", "=VAL Plain \"c\" p 0:9:9-0:10:10", "-MAP 0:10:10-0:11:11", "-DOC 1:0:11-1:0:11", "-STR 1:0:11-1:0:11"]),
	("M05", "[[a]: b]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:1:1", "+SEQ [] 0:1:1-0:2:2", "=VAL Plain \"a\" p 0:2:2-0:3:3", "-SEQ 0:3:3-0:4:4", "=VAL Plain \"b\" p 0:6:6-0:7:7", "-MAP 0:7:7-0:7:7", "-SEQ 0:7:7-0:8:8", "-DOC 1:0:8-1:0:8", "-STR 1:0:8-1:0:8"]),
	("M06", "[{a: b}: [c]]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:1:1", "+MAP {} 0:1:1-0:2:2", "=VAL Plain \"a\" p 0:2:2-0:3:3", "=VAL Plain \"b\" p 0:5:5-0:6:6", "-MAP 0:6:6-0:7:7", "+SEQ [] 0:9:9-0:10:10", "=VAL Plain \"c\" p 0:10:10-0:11:11", "-SEQ 0:11:11-0:12:12", "-MAP 0:12:12-0:12:12", "-SEQ 0:12:12-0:13:13", "-DOC 1:0:13-1:0:13", "-STR 1:0:13-1:0:13"]),
	("M07", "- [a]\n- {b: c}\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ 0:0:0-0:0:0", "+SEQ [] 0:2:2-0:3:3", "=VAL Plain \"a\" p 0:3:3-0:4:4", "-SEQ 0:4:4-0:5:5", "+MAP {} 1:2:8-1:3:9", "=VAL Plain \"b\" p 1:3:9-1:4:10", "=VAL Plain \"c\" p 1:6:12-1:7:13", "-MAP 1:7:13-1:8:14", "-SEQ 2:0:15-2:0:15", "-DOC 2:0:15-2:0:15", "-STR 2:0:15-2:0:15"]),
	("M08", "a: [b]\nc: {d: e}\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "+SEQ [] 0:3:3-0:4:4", "=VAL Plain \"b\" p 0:4:4-0:5:5", "-SEQ 0:5:5-0:6:6", "=VAL Plain \"c\" p 1:0:7-1:1:8", "+MAP {} 1:3:10-1:4:11", "=VAL Plain \"d\" p 1:4:11-1:5:12", "=VAL Plain \"e\" p 1:7:14-1:8:15", "-MAP 1:8:15-1:9:16", "-MAP 2:0:17-2:0:17", "-DOC 2:0:17-2:0:17", "-STR 2:0:17-2:0:17"]),
	("M09", "a:\n- [x]\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "+SEQ 1:0:3-1:1:4", "+SEQ [] 1:2:5-1:3:6", "=VAL Plain \"x\" p 1:3:6-1:4:7", "-SEQ 1:4:7-1:5:8", "-SEQ 2:0:9-2:0:9", "-MAP 2:0:9-2:0:9", "-DOC 2:0:9-2:0:9", "-STR 2:0:9-2:0:9"]),
	("M10", "? [a]\n: {b: c}\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "+SEQ [] 0:2:2-0:3:3", "=VAL Plain \"a\" p 0:3:3-0:4:4", "-SEQ 0:4:4-0:5:5", "+MAP {} 1:2:8-1:3:9", "=VAL Plain \"b\" p 1:3:9-1:4:10", "=VAL Plain \"c\" p 1:6:12-1:7:13", "-MAP 1:7:13-1:8:14", "-MAP 2:0:15-2:0:15", "-DOC 2:0:15-2:0:15", "-STR 2:0:15-2:0:15"]),
	("M11", "!t [a]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] <!t> explicit 0:0:0-0:4:4", "=VAL Plain \"a\" p 0:4:4-0:5:5", "-SEQ 0:5:5-0:6:6", "-DOC 1:0:6-1:0:6", "-STR 1:0:6-1:0:6"]),
	("M12", "&a {b: c}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} &a 0:0:0-0:4:4", "=VAL Plain \"b\" p 0:4:4-0:5:5", "=VAL Plain \"c\" p 0:7:7-0:8:8", "-MAP 0:8:8-0:9:9", "-DOC 1:0:9-1:0:9", "-STR 1:0:9-1:0:9"]),
	("M13", "[&a x, *a]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "=VAL &a Plain \"x\" p 0:1:1-0:5:5", "=ALI *a 0:7:7-0:9:9", "-SEQ 0:9:9-0:10:10", "-DOC 1:0:10-1:0:10", "-STR 1:0:10-1:0:10"]),
	("M14", "[!t x, !u [y], &b {z: w}]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "=VAL <!t> Plain \"x\" 0:1:1-0:5:5", "+SEQ [] <!u> explicit 0:7:7-0:11:11", "=VAL Plain \"y\" p 0:11:11-0:12:12", "-SEQ 0:12:12-0:13:13", "+MAP {} &b 0:15:15-0:19:19", "=VAL Plain \"z\" p 0:19:19-0:20:20", "=VAL Plain \"w\" p 0:22:22-0:23:23", "-MAP 0:23:23-0:24:24", "-SEQ 0:24:24-0:25:25", "-DOC 1:0:25-1:0:25", "-STR 1:0:25-1:0:25"]),
	("M15", "[&a , b]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "=VAL &a Plain \"\" p 0:1:1-0:3:3", "=VAL Plain \"b\" p 0:6:6-0:7:7", "-SEQ 0:7:7-0:8:8", "-DOC 1:0:8-1:0:8", "-STR 1:0:8-1:0:8"]),
	("M16", "[!t ]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "=VAL <!t> Plain \"\" 0:1:1-0:3:3", "-SEQ 0:4:4-0:5:5", "-DOC 1:0:5-1:0:5", "-STR 1:0:5-1:0:5"]),
	("M17", "{!t : &a }", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL <!t> Plain \"\" 0:1:1-0:3:3", "=VAL &a Plain \"\" p 0:6:6-0:8:8", "-MAP 0:9:9-0:10:10", "-DOC 1:0:10-1:0:10", "-STR 1:0:10-1:0:10"]),
	("M18", "[!t *a]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "=VAL <!t> Plain \"\" 0:1:1-0:3:3", "ERR did not find expected ',' or ']' at line 1 column 5, while parsing a flow sequence @4"]),
	("M19", "{k: !t *a}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL Plain \"k\" p 0:1:1-0:2:2", "=VAL <!t> Plain \"\" 0:4:4-0:6:6", "ERR did not find expected ',' or '}' at line 1 column 8, while parsing a flow mapping @7"]),
	("M20", "{a: *b}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "=ALI *b 0:4:4-0:6:6", "-MAP 0:6:6-0:7:7", "-DOC 1:0:7-1:0:7", "-STR 1:0:7-1:0:7"]),
];

#[rustfmt::skip]
const REFUSED: &[(&str, &str, &[&str])] = &[
	("X01", "[: a]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "ERR did not find expected node content at line 1 column 2, while parsing a flow node @1"]),
	("X02", "{: a}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "ERR did not find expected node content at line 1 column 2, while parsing a flow node @1"]),
	("X03", "{a: b, : c}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "=VAL Plain \"b\" p 0:4:4-0:5:5", "ERR did not find expected node content at line 1 column 8, while parsing a flow node @7"]),
	("X04", "[,]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "ERR did not find expected node content at line 1 column 2, while parsing a flow node @1"]),
	("X05", "{,}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "ERR did not find expected node content at line 1 column 2, while parsing a flow node @1"]),
	("X06", "[a,,]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "ERR did not find expected node content at line 1 column 4, while parsing a flow node @3"]),
	("X07", "[a", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "ERR did not find expected ',' or ']' at line 2 column 1, while parsing a flow sequence @2"]),
	("X08", "[\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "ERR did not find expected node content at line 2 column 1, while parsing a flow node @2"]),
	("X09", "{\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "ERR did not find expected node content at line 2 column 1, while parsing a flow node @2"]),
	("X10", "{a: b", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "=VAL Plain \"b\" p 0:4:4-0:5:5", "ERR did not find expected ',' or '}' at line 2 column 1, while parsing a flow mapping @5"]),
	("X11", "key: [a, b}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"key\" p 0:0:0-0:3:3", "+SEQ [] 0:5:5-0:6:6", "=VAL Plain \"a\" p 0:6:6-0:7:7", "=VAL Plain \"b\" p 0:9:9-0:10:10", "ERR did not find expected ',' or ']' at line 1 column 11, while parsing a flow sequence at line 1 column 6 @10"]),
	("X12", "{a: 1]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "=VAL Plain \"1\" p 0:4:4-0:5:5", "ERR did not find expected ',' or '}' at line 1 column 6, while parsing a flow mapping @5"]),
	("X13", "k: ['a' 'b']", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"k\" p 0:0:0-0:1:1", "+SEQ [] 0:3:3-0:4:4", "=VAL SingleQuoted \"a\" q 0:4:4-0:7:7", "ERR did not find expected ',' or ']' at line 1 column 9, while parsing a flow sequence at line 1 column 4 @8"]),
	("X14", "k: {'a': 'b' 'c'}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"k\" p 0:0:0-0:1:1", "+MAP {} 0:3:3-0:4:4", "=VAL SingleQuoted \"a\" q 0:4:4-0:7:7", "=VAL SingleQuoted \"b\" q 0:9:9-0:12:12", "ERR did not find expected ',' or '}' at line 1 column 14, while parsing a flow mapping at line 1 column 4 @13"]),
	("X15", "k:\n  [[a] 'x']\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"k\" p 0:0:0-0:1:1", "+SEQ [] 1:2:5-1:3:6", "+SEQ [] 1:3:6-1:4:7", "=VAL Plain \"a\" p 1:4:7-1:5:8", "-SEQ 1:5:8-1:6:9", "ERR did not find expected ',' or ']' at line 2 column 8, while parsing a flow sequence at line 2 column 3 @10"]),
	("X16", "k: {a: {b: c} 'd'}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"k\" p 0:0:0-0:1:1", "+MAP {} 0:3:3-0:4:4", "=VAL Plain \"a\" p 0:4:4-0:5:5", "+MAP {} 0:7:7-0:8:8", "=VAL Plain \"b\" p 0:8:8-0:9:9", "=VAL Plain \"c\" p 0:11:11-0:12:12", "-MAP 0:12:12-0:13:13", "ERR did not find expected ',' or '}' at line 1 column 15, while parsing a flow mapping at line 1 column 4 @14"]),
	("X17", "[a] b", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "-SEQ 0:2:2-0:3:3", "-DOC 0:4:4-0:4:4", "ERR did not find expected <document start> at line 1 column 5 @4"]),
];

#[test]
fn flows() {
	for (name, input, expected) in FLOWS {
		assert_eq!(dump(input, Limits::default()), *expected, "{name}");
	}
}

#[test]
fn pairs() {
	for (name, input, expected) in PAIRS {
		assert_eq!(dump(input, Limits::default()), *expected, "{name}");
	}
}

#[test]
fn nested() {
	for (name, input, expected) in NESTED {
		assert_eq!(dump(input, Limits::default()), *expected, "{name}");
	}
}

#[test]
fn refused() {
	for (name, input, expected) in REFUSED {
		assert_eq!(dump(input, Limits::default()), *expected, "{name}");
	}
}

/// Rows of the reviewers' list (flow collections). The expected values are the
/// reference's; the comments say where the reviewer's reading differed.
#[rustfmt::skip]
const CASES: &[(&str, &str, &[&str])] = &[
	// `b c` is one plain scalar, so there is no refusal: the reviewer expected the
	// pair to end at `c`. The library loads `[{a: "b c"}]`.
	("C11", "[a: b c]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "=VAL Plain \"b c\" p 0:4:4-0:7:7", "-MAP 0:7:7-0:7:7", "-SEQ 0:7:7-0:8:8", "-DOC 1:0:8-1:0:8", "-STR 1:0:8-1:0:8"]),
	// A key with no `:`, then a second scalar: the empty value sits at the start of
	// `b`, which is not consumed, and the mapping is refused there.
	("C12", "{'a' 'b'}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL SingleQuoted \"a\" q 0:1:1-0:4:4", "=VAL Plain \"\" p 0:5:5-0:5:5", "ERR did not find expected ',' or '}' at line 1 column 6, while parsing a flow mapping @5"]),
	// An alias as the only key: the library refuses an unknown anchor, which is a
	// value-level error (the parser does not resolve aliases), so the events are ours.
	("C13", "{*a}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=ALI *a 0:1:1-0:3:3", "=VAL Plain \"\" p 0:3:3-0:3:3", "-MAP 0:3:3-0:4:4", "-DOC 1:0:4-1:0:4", "-STR 1:0:4-1:0:4"]),
	// An alias as the key of a single pair: the scanner emits the key before the
	// alias, as the mapping start shows.
	("C14", "[*a: b]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:1:1", "=ALI *a 0:1:1-0:3:3", "=VAL Plain \"b\" p 0:5:5-0:6:6", "-MAP 0:6:6-0:6:6", "-SEQ 0:6:6-0:7:7", "-DOC 1:0:7-1:0:7", "-STR 1:0:7-1:0:7"]),
	// A pair inside a pair's value.
	("C15", "[a: [b: c]]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "+SEQ [] 0:4:4-0:5:5", "+MAP {} 0:5:5-0:5:5", "=VAL Plain \"b\" p 0:5:5-0:6:6", "=VAL Plain \"c\" p 0:8:8-0:9:9", "-MAP 0:9:9-0:9:9", "-SEQ 0:9:9-0:10:10", "-MAP 0:10:10-0:10:10", "-SEQ 0:10:10-0:11:11", "-DOC 1:0:11-1:0:11", "-STR 1:0:11-1:0:11"]),
];

#[test]
fn cases() {
	for (name, input, expected) in CASES {
		assert_eq!(dump(input, Limits::default()), *expected, "{name}");
	}
}

/// The library's refusal of C12, read from the library.
#[test]
fn c12_is_refused_where_the_library_refuses() {
	let error = yaml_serde::from_str::<yaml_serde::Value>("{'a' 'b'}")
		.expect_err("the library refuses the input");
	let at = error.location().expect("a place");
	assert_eq!(
		(error.to_string(), at.index()),
		(
			"did not find expected ',' or '}' at line 1 column 6, while parsing a flow mapping"
				.to_owned(),
			5
		)
	);
}

/// Rows of the reviewers' rounds 5 (deduplicated): each expected value is what
/// our parser gives and what the library in use gives, where it shows one.
#[rustfmt::skip]
const ROUND5: &[(&str, &str, &[&str])] = &[
	("R5-13", "{a: b, c}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "=VAL Plain \"b\" p 0:4:4-0:5:5", "=VAL Plain \"c\" p 0:7:7-0:8:8", "=VAL Plain \"\" p 0:8:8-0:8:8", "-MAP 0:8:8-0:9:9", "-DOC 1:0:9-1:0:9", "-STR 1:0:9-1:0:9"]),
	("R5-14", "[a: [b]]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "+SEQ [] 0:4:4-0:5:5", "=VAL Plain \"b\" p 0:5:5-0:6:6", "-SEQ 0:6:6-0:7:7", "-MAP 0:7:7-0:7:7", "-SEQ 0:7:7-0:8:8", "-DOC 1:0:8-1:0:8", "-STR 1:0:8-1:0:8"]),
	("R5-15", "{a: b, ? c: d}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "=VAL Plain \"b\" p 0:4:4-0:5:5", "=VAL Plain \"c\" p 0:9:9-0:10:10", "=VAL Plain \"d\" p 0:12:12-0:13:13", "-MAP 0:13:13-0:14:14", "-DOC 1:0:14-1:0:14", "-STR 1:0:14-1:0:14"]),
	("R5-16", "[a, ? b]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "+MAP {} 0:4:4-0:5:5", "=VAL Plain \"b\" p 0:6:6-0:7:7", "=VAL Plain \"\" p 0:7:7-0:7:7", "-MAP 0:7:7-0:7:7", "-SEQ 0:7:7-0:8:8", "-DOC 1:0:8-1:0:8", "-STR 1:0:8-1:0:8"]),
	("R5-17", "[&a x: y]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:1:1", "=VAL &a Plain \"x\" p 0:1:1-0:5:5", "=VAL Plain \"y\" p 0:7:7-0:8:8", "-MAP 0:8:8-0:8:8", "-SEQ 0:8:8-0:9:9", "-DOC 1:0:9-1:0:9", "-STR 1:0:9-1:0:9"]),
	("R5-20", "[? &a x]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:2:2", "=VAL &a Plain \"x\" p 0:3:3-0:7:7", "=VAL Plain \"\" p 0:7:7-0:7:7", "-MAP 0:7:7-0:7:7", "-SEQ 0:7:7-0:8:8", "-DOC 1:0:8-1:0:8", "-STR 1:0:8-1:0:8"]),
	("R5-28", "[!h!x a]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "ERR found undefined tag handle at line 1 column 2, while parsing a node @1"]),
	("R5-35", "[a: b, c]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "=VAL Plain \"b\" p 0:4:4-0:5:5", "-MAP 0:5:5-0:5:5", "=VAL Plain \"c\" p 0:7:7-0:8:8", "-SEQ 0:8:8-0:9:9", "-DOC 1:0:9-1:0:9", "-STR 1:0:9-1:0:9"]),
	("R5-36", "{a\n: b}", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "=VAL Plain \"\" p 1:0:3-1:0:3", "ERR did not find expected ',' or '}' at line 2 column 1, while parsing a flow mapping @3"]),
	("R5-41", "[? : x]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:2:2", "=VAL Plain \"\" p 0:4:4-0:4:4", "=VAL Plain \"\" p 0:5:5-0:5:5", "-MAP 0:5:5-0:5:5", "ERR did not find expected ',' or ']' at line 1 column 6, while parsing a flow sequence @5"]),
	("R5-42", "{? : x]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL Plain \"\" p 0:3:3-0:3:3", "=VAL Plain \"x\" p 0:5:5-0:6:6", "ERR did not find expected ',' or '}' at line 1 column 7, while parsing a flow mapping @6"]),
	("R5-43", "[? : ]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "+MAP {} 0:1:1-0:2:2", "=VAL Plain \"\" p 0:4:4-0:4:4", "=VAL Plain \"\" p 0:5:5-0:5:5", "-MAP 0:5:5-0:5:5", "-SEQ 0:5:5-0:6:6", "-DOC 1:0:6-1:0:6", "-STR 1:0:6-1:0:6"]),
	("R5-44", "[a, b: c]", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "+MAP {} 0:4:4-0:4:4", "=VAL Plain \"b\" p 0:4:4-0:5:5", "=VAL Plain \"c\" p 0:7:7-0:8:8", "-MAP 0:8:8-0:8:8", "-SEQ 0:8:8-0:9:9", "-DOC 1:0:9-1:0:9", "-STR 1:0:9-1:0:9"]),
	("R5-45", "{? a : }", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP {} 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:3:3-0:4:4", "=VAL Plain \"\" p 0:7:7-0:7:7", "-MAP 0:7:7-0:8:8", "-DOC 1:0:8-1:0:8", "-STR 1:0:8-1:0:8"]),
];

#[test]
fn round5() {
	for (name, input, expected) in ROUND5 {
		assert_eq!(dump(input, Limits::default()), *expected, "{name}");
	}
}
