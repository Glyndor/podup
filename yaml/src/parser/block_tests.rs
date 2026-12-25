//! The block collections read as events: sequences, indentless sequences and
//! mappings, their properties, and the refusals of a collection that breaks.

use crate::limits::Limits;
use crate::parser::dump;

#[rustfmt::skip]
const BLOCKS: &[(&str, &str, &[&str])] = &[
	("B01", "- a\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:2:2-0:3:3", "-SEQ 1:0:4-1:0:4", "-DOC 1:0:4-1:0:4", "-STR 1:0:4-1:0:4"]),
	("B02", "- a\n- b\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:2:2-0:3:3", "=VAL Plain \"b\" p 1:2:6-1:3:7", "-SEQ 2:0:8-2:0:8", "-DOC 2:0:8-2:0:8", "-STR 2:0:8-2:0:8"]),
	("B03", "-\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ 0:0:0-0:0:0", "=VAL Plain \"\" p 0:1:1-0:1:1", "-SEQ 1:0:2-1:0:2", "-DOC 1:0:2-1:0:2", "-STR 1:0:2-1:0:2"]),
	("B04", "- a\n-\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:2:2-0:3:3", "=VAL Plain \"\" p 1:1:5-1:1:5", "-SEQ 2:0:6-2:0:6", "-DOC 2:0:6-2:0:6", "-STR 2:0:6-2:0:6"]),
	("B05", "-\n- b\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ 0:0:0-0:0:0", "=VAL Plain \"\" p 0:1:1-0:1:1", "=VAL Plain \"b\" p 1:2:4-1:3:5", "-SEQ 2:0:6-2:0:6", "-DOC 2:0:6-2:0:6", "-STR 2:0:6-2:0:6"]),
	("B06", "- - a\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ 0:0:0-0:0:0", "+SEQ 0:2:2-0:2:2", "=VAL Plain \"a\" p 0:4:4-0:5:5", "-SEQ 1:0:6-1:0:6", "-SEQ 1:0:6-1:0:6", "-DOC 1:0:6-1:0:6", "-STR 1:0:6-1:0:6"]),
	("B07", "- - a\n  - b\n- c\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ 0:0:0-0:0:0", "+SEQ 0:2:2-0:2:2", "=VAL Plain \"a\" p 0:4:4-0:5:5", "=VAL Plain \"b\" p 1:4:10-1:5:11", "-SEQ 2:0:12-2:0:12", "=VAL Plain \"c\" p 2:2:14-2:3:15", "-SEQ 3:0:16-3:0:16", "-DOC 3:0:16-3:0:16", "-STR 3:0:16-3:0:16"]),
	("B08", "- a: 1\n  b: 2\n- c: 3\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ 0:0:0-0:0:0", "+MAP 0:2:2-0:2:2", "=VAL Plain \"a\" p 0:2:2-0:3:3", "=VAL Plain \"1\" p 0:5:5-0:6:6", "=VAL Plain \"b\" p 1:2:9-1:3:10", "=VAL Plain \"2\" p 1:5:12-1:6:13", "-MAP 2:0:14-2:0:14", "+MAP 2:2:16-2:2:16", "=VAL Plain \"c\" p 2:2:16-2:3:17", "=VAL Plain \"3\" p 2:5:19-2:6:20", "-MAP 3:0:21-3:0:21", "-SEQ 3:0:21-3:0:21", "-DOC 3:0:21-3:0:21", "-STR 3:0:21-3:0:21"]),
	("B09", "a: 1\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "=VAL Plain \"1\" p 0:3:3-0:4:4", "-MAP 1:0:5-1:0:5", "-DOC 1:0:5-1:0:5", "-STR 1:0:5-1:0:5"]),
	("B10", "a: 1\nb: 2\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "=VAL Plain \"1\" p 0:3:3-0:4:4", "=VAL Plain \"b\" p 1:0:5-1:1:6", "=VAL Plain \"2\" p 1:3:8-1:4:9", "-MAP 2:0:10-2:0:10", "-DOC 2:0:10-2:0:10", "-STR 2:0:10-2:0:10"]),
	("B11", "a:\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "=VAL Plain \"\" p 0:2:2-0:2:2", "-MAP 1:0:3-1:0:3", "-DOC 1:0:3-1:0:3", "-STR 1:0:3-1:0:3"]),
	("B12", "a:\nb: 1\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "=VAL Plain \"\" p 0:2:2-0:2:2", "=VAL Plain \"b\" p 1:0:3-1:1:4", "=VAL Plain \"1\" p 1:3:6-1:4:7", "-MAP 2:0:8-2:0:8", "-DOC 2:0:8-2:0:8", "-STR 2:0:8-2:0:8"]),
	("B13", "a: b\nc:\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "=VAL Plain \"b\" p 0:3:3-0:4:4", "=VAL Plain \"c\" p 1:0:5-1:1:6", "=VAL Plain \"\" p 1:2:7-1:2:7", "-MAP 2:0:8-2:0:8", "-DOC 2:0:8-2:0:8", "-STR 2:0:8-2:0:8"]),
	("B14", "? a\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:2:2-0:3:3", "=VAL Plain \"\" p 1:0:4-1:0:4", "-MAP 1:0:4-1:0:4", "-DOC 1:0:4-1:0:4", "-STR 1:0:4-1:0:4"]),
	("B15", "? a\n? b\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:2:2-0:3:3", "=VAL Plain \"\" p 1:0:4-1:0:4", "=VAL Plain \"b\" p 1:2:6-1:3:7", "=VAL Plain \"\" p 2:0:8-2:0:8", "-MAP 2:0:8-2:0:8", "-DOC 2:0:8-2:0:8", "-STR 2:0:8-2:0:8"]),
	("B16", "? a\n: b\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:2:2-0:3:3", "=VAL Plain \"b\" p 1:2:6-1:3:7", "-MAP 2:0:8-2:0:8", "-DOC 2:0:8-2:0:8", "-STR 2:0:8-2:0:8"]),
	("B17", "?\n: b\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"\" p 0:1:1-0:1:1", "=VAL Plain \"b\" p 1:2:4-1:3:5", "-MAP 2:0:6-2:0:6", "-DOC 2:0:6-2:0:6", "-STR 2:0:6-2:0:6"]),
	("B18", "? \n? \n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"\" p 0:1:1-0:1:1", "=VAL Plain \"\" p 1:0:3-1:0:3", "=VAL Plain \"\" p 1:1:4-1:1:4", "=VAL Plain \"\" p 2:0:6-2:0:6", "-MAP 2:0:6-2:0:6", "-DOC 2:0:6-2:0:6", "-STR 2:0:6-2:0:6"]),
	("B19", "- ? \n  : \n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ 0:0:0-0:0:0", "+MAP 0:2:2-0:2:2", "=VAL Plain \"\" p 0:3:3-0:3:3", "=VAL Plain \"\" p 1:3:8-1:3:8", "-MAP 2:0:10-2:0:10", "-SEQ 2:0:10-2:0:10", "-DOC 2:0:10-2:0:10", "-STR 2:0:10-2:0:10"]),
	("B20", "a: 1\n?\n: 2\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "=VAL Plain \"1\" p 0:3:3-0:4:4", "=VAL Plain \"\" p 1:1:6-1:1:6", "=VAL Plain \"2\" p 2:2:9-2:3:10", "-MAP 3:0:11-3:0:11", "-DOC 3:0:11-3:0:11", "-STR 3:0:11-3:0:11"]),
	("B21", "? - a\n: - b\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "+SEQ 0:2:2-0:2:2", "=VAL Plain \"a\" p 0:4:4-0:5:5", "-SEQ 1:0:6-1:0:6", "+SEQ 1:2:8-1:2:8", "=VAL Plain \"b\" p 1:4:10-1:5:11", "-SEQ 2:0:12-2:0:12", "-MAP 2:0:12-2:0:12", "-DOC 2:0:12-2:0:12", "-STR 2:0:12-2:0:12"]),
	("B22", "a:\n  b:\n    c: d\ne: f\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "+MAP 1:2:5-1:2:5", "=VAL Plain \"b\" p 1:2:5-1:3:6", "+MAP 2:4:12-2:4:12", "=VAL Plain \"c\" p 2:4:12-2:5:13", "=VAL Plain \"d\" p 2:7:15-2:8:16", "-MAP 3:0:17-3:0:17", "-MAP 3:0:17-3:0:17", "=VAL Plain \"e\" p 3:0:17-3:1:18", "=VAL Plain \"f\" p 3:3:20-3:4:21", "-MAP 4:0:22-4:0:22", "-DOC 4:0:22-4:0:22", "-STR 4:0:22-4:0:22"]),
];

#[rustfmt::skip]
const INDENTLESS: &[(&str, &str, &[&str])] = &[
	("I01", "a:\n- b\n- c\nd: e\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "+SEQ 1:0:3-1:1:4", "=VAL Plain \"b\" p 1:2:5-1:3:6", "=VAL Plain \"c\" p 2:2:9-2:3:10", "-SEQ 3:0:11-3:0:11", "=VAL Plain \"d\" p 3:0:11-3:1:12", "=VAL Plain \"e\" p 3:3:14-3:4:15", "-MAP 4:0:16-4:0:16", "-DOC 4:0:16-4:0:16", "-STR 4:0:16-4:0:16"]),
	("I02", "a:\n-\nb: 1\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "+SEQ 1:0:3-1:1:4", "=VAL Plain \"\" p 1:1:4-1:1:4", "-SEQ 2:0:5-2:0:5", "=VAL Plain \"b\" p 2:0:5-2:1:6", "=VAL Plain \"1\" p 2:3:8-2:4:9", "-MAP 3:0:10-3:0:10", "-DOC 3:0:10-3:0:10", "-STR 3:0:10-3:0:10"]),
	("I03", "a:\n- \n- ? x\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "+SEQ 1:0:3-1:1:4", "=VAL Plain \"\" p 1:1:4-1:1:4", "+MAP 2:2:8-2:2:8", "=VAL Plain \"x\" p 2:4:10-2:5:11", "=VAL Plain \"\" p 3:0:12-3:0:12", "-MAP 3:0:12-3:0:12", "-SEQ 3:0:12-3:0:12", "-MAP 3:0:12-3:0:12", "-DOC 3:0:12-3:0:12", "-STR 3:0:12-3:0:12"]),
	("I04", "a:\n-\n- b\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "+SEQ 1:0:3-1:1:4", "=VAL Plain \"\" p 1:1:4-1:1:4", "=VAL Plain \"b\" p 2:2:7-2:3:8", "-SEQ 3:0:9-3:0:9", "-MAP 3:0:9-3:0:9", "-DOC 3:0:9-3:0:9", "-STR 3:0:9-3:0:9"]),
	("I05", "a:\n- b\n? c\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "+SEQ 1:0:3-1:1:4", "=VAL Plain \"b\" p 1:2:5-1:3:6", "-SEQ 2:0:7-2:0:7", "=VAL Plain \"c\" p 2:2:9-2:3:10", "=VAL Plain \"\" p 3:0:11-3:0:11", "-MAP 3:0:11-3:0:11", "-DOC 3:0:11-3:0:11", "-STR 3:0:11-3:0:11"]),
	("I06", "?\n- a\n: b\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "+SEQ 1:0:2-1:1:3", "=VAL Plain \"a\" p 1:2:4-1:3:5", "-SEQ 2:0:6-2:0:6", "=VAL Plain \"b\" p 2:2:8-2:3:9", "-MAP 3:0:10-3:0:10", "-DOC 3:0:10-3:0:10", "-STR 3:0:10-3:0:10"]),
	("I07", "? a\n:\n- b\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:2:2-0:3:3", "+SEQ 2:0:6-2:1:7", "=VAL Plain \"b\" p 2:2:8-2:3:9", "-SEQ 3:0:10-3:0:10", "-MAP 3:0:10-3:0:10", "-DOC 3:0:10-3:0:10", "-STR 3:0:10-3:0:10"]),
	("I08", "- k:\n  - v\n  j: w\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ 0:0:0-0:0:0", "+MAP 0:2:2-0:2:2", "=VAL Plain \"k\" p 0:2:2-0:3:3", "+SEQ 1:2:7-1:3:8", "=VAL Plain \"v\" p 1:4:9-1:5:10", "-SEQ 2:2:13-2:2:13", "=VAL Plain \"j\" p 2:2:13-2:3:14", "=VAL Plain \"w\" p 2:5:16-2:6:17", "-MAP 3:0:18-3:0:18", "-SEQ 3:0:18-3:0:18", "-DOC 3:0:18-3:0:18", "-STR 3:0:18-3:0:18"]),
	("I09", "- a:\n  -\n- b\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ 0:0:0-0:0:0", "+MAP 0:2:2-0:2:2", "=VAL Plain \"a\" p 0:2:2-0:3:3", "+SEQ 1:2:7-1:3:8", "=VAL Plain \"\" p 1:3:8-1:3:8", "-SEQ 2:0:9-2:0:9", "-MAP 2:0:9-2:0:9", "=VAL Plain \"b\" p 2:2:11-2:3:12", "-SEQ 3:0:13-3:0:13", "-DOC 3:0:13-3:0:13", "-STR 3:0:13-3:0:13"]),
];

#[rustfmt::skip]
const PROPERTIES: &[(&str, &str, &[&str])] = &[
	("P01", "&a\n- b\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ &a 0:0:0-1:0:3", "=VAL Plain \"b\" p 1:2:5-1:3:6", "-SEQ 2:0:7-2:0:7", "-DOC 2:0:7-2:0:7", "-STR 2:0:7-2:0:7"]),
	("P02", "!t\na: b\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP <!t> explicit 0:0:0-1:0:3", "=VAL Plain \"a\" p 1:0:3-1:1:4", "=VAL Plain \"b\" p 1:3:6-1:4:7", "-MAP 2:0:8-2:0:8", "-DOC 2:0:8-2:0:8", "-STR 2:0:8-2:0:8"]),
	("P03", "k: &a\n- b\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"k\" p 0:0:0-0:1:1", "+SEQ &a 0:3:3-1:1:7", "=VAL Plain \"b\" p 1:2:8-1:3:9", "-SEQ 2:0:10-2:0:10", "-MAP 2:0:10-2:0:10", "-DOC 2:0:10-2:0:10", "-STR 2:0:10-2:0:10"]),
	("P04", "k: !t\n- b\nj: 1\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"k\" p 0:0:0-0:1:1", "+SEQ <!t> explicit 0:3:3-1:1:7", "=VAL Plain \"b\" p 1:2:8-1:3:9", "-SEQ 2:0:10-2:0:10", "=VAL Plain \"j\" p 2:0:10-2:1:11", "=VAL Plain \"1\" p 2:3:13-2:4:14", "-MAP 3:0:15-3:0:15", "-DOC 3:0:15-3:0:15", "-STR 3:0:15-3:0:15"]),
	("P05", "- &a\n- !t\n- &b !u\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ 0:0:0-0:0:0", "=VAL &a Plain \"\" p 0:2:2-0:4:4", "=VAL <!t> Plain \"\" 1:2:7-1:4:9", "=VAL &b <!u> Plain \"\" 2:2:12-2:7:17", "-SEQ 3:0:18-3:0:18", "-DOC 3:0:18-3:0:18", "-STR 3:0:18-3:0:18"]),
	("P06", "- &a x\n- *a\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ 0:0:0-0:0:0", "=VAL &a Plain \"x\" p 0:2:2-0:6:6", "=ALI *a 1:2:9-1:4:11", "-SEQ 2:0:12-2:0:12", "-DOC 2:0:12-2:0:12", "-STR 2:0:12-2:0:12"]),
	("P07", "? &k a\n: *k\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL &k Plain \"a\" p 0:2:2-0:6:6", "=ALI *k 1:2:9-1:4:11", "-MAP 2:0:12-2:0:12", "-DOC 2:0:12-2:0:12", "-STR 2:0:12-2:0:12"]),
	("P08", "- *a\n- &a\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ 0:0:0-0:0:0", "=ALI *a 0:2:2-0:4:4", "=VAL &a Plain \"\" p 1:2:7-1:4:9", "-SEQ 2:0:10-2:0:10", "-DOC 2:0:10-2:0:10", "-STR 2:0:10-2:0:10"]),
	("P09", "a: &x\n!y b: c\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "=VAL &x Plain \"\" p 0:3:3-0:5:5", "=VAL <!y> Plain \"b\" 1:0:6-1:4:10", "=VAL Plain \"c\" p 1:6:12-1:7:13", "-MAP 2:0:14-2:0:14", "-DOC 2:0:14-2:0:14", "-STR 2:0:14-2:0:14"]),
	("P10", "a: !t *a\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "=VAL <!t> Plain \"\" 0:3:3-0:5:5", "ERR did not find expected key at line 1 column 7, while parsing a block mapping @6"]),
	("P11", "- !t *a\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ 0:0:0-0:0:0", "=VAL <!t> Plain \"\" 0:2:2-0:4:4", "ERR did not find expected '-' indicator at line 1 column 6, while parsing a block collection @5"]),
	("P12", "a:\n- !t *a\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "+SEQ 1:0:3-1:1:4", "=VAL <!t> Plain \"\" 1:2:5-1:4:7", "-SEQ 1:5:8-1:5:8", "ERR did not find expected key at line 2 column 6, while parsing a block mapping @8"]),
	("P13", "- &x *y\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ 0:0:0-0:0:0", "=VAL &x Plain \"\" p 0:2:2-0:4:4", "ERR did not find expected '-' indicator at line 1 column 6, while parsing a block collection @5"]),
	("P14", "a: &x *y\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "=VAL &x Plain \"\" p 0:3:3-0:5:5", "ERR did not find expected key at line 1 column 7, while parsing a block mapping @6"]),
];

#[rustfmt::skip]
const REFUSED: &[(&str, &str, &[&str])] = &[
	("X01", "k:\n  - 'a'\n    b\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"k\" p 0:0:0-0:1:1", "+SEQ 1:2:5-1:2:5", "=VAL SingleQuoted \"a\" q 1:4:7-1:7:10", "ERR did not find expected '-' indicator at line 3 column 5, while parsing a block collection at line 2 column 3 @15"]),
	("X02", "- 'a' 'b'\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ 0:0:0-0:0:0", "=VAL SingleQuoted \"a\" q 0:2:2-0:5:5", "ERR did not find expected '-' indicator at line 1 column 7, while parsing a block collection @6"]),
	("X03", "a: 1\n- b\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "=VAL Plain \"1\" p 0:3:3-0:4:4", "ERR did not find expected key at line 2 column 1, while parsing a block mapping @5"]),
	("X04", ": x\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "ERR did not find expected key, while parsing a block mapping @0"]),
	("X05", "- a: 'x' 'y'\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ 0:0:0-0:0:0", "+MAP 0:2:2-0:2:2", "=VAL Plain \"a\" p 0:2:2-0:3:3", "=VAL SingleQuoted \"x\" q 0:5:5-0:8:8", "ERR did not find expected key at line 1 column 10, while parsing a block mapping at line 1 column 3 @9"]),
	("X06", "x:\n  a: 1\n  b: 'c' 'd'\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"x\" p 0:0:0-0:1:1", "+MAP 1:2:5-1:2:5", "=VAL Plain \"a\" p 1:2:5-1:3:6", "=VAL Plain \"1\" p 1:5:8-1:6:9", "=VAL Plain \"b\" p 2:2:12-2:3:13", "=VAL SingleQuoted \"c\" q 2:5:15-2:8:18", "ERR did not find expected key at line 3 column 10, while parsing a block mapping at line 2 column 3 @19"]),
	("X07", "a: 1\n]\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "=VAL Plain \"1\" p 0:3:3-0:4:4", "ERR did not find expected key at line 2 column 1, while parsing a block mapping @5"]),
	("X08", "k:\n  a:\n    b: 1\n  'c': 2\n  ]\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"k\" p 0:0:0-0:1:1", "+MAP 1:2:5-1:2:5", "=VAL Plain \"a\" p 1:2:5-1:3:6", "+MAP 2:4:12-2:4:12", "=VAL Plain \"b\" p 2:4:12-2:5:13", "=VAL Plain \"1\" p 2:7:15-2:8:16", "-MAP 3:2:19-3:2:19", "=VAL SingleQuoted \"c\" q 3:2:19-3:5:22", "=VAL Plain \"2\" p 3:7:24-3:8:25", "ERR did not find expected key at line 5 column 3, while parsing a block mapping at line 2 column 3 @28"]),
	("X09", "- }", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ 0:0:0-0:0:0", "ERR did not find expected node content at line 1 column 3, while parsing a block node @2"]),
	("X10", "a: }", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "ERR did not find expected node content at line 1 column 4, while parsing a block node @3"]),
	("X11", "a:\n: b\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "=VAL Plain \"\" p 0:2:2-0:2:2", "ERR did not find expected key at line 2 column 1, while parsing a block mapping @3"]),
	("X12", "a:\n-\n: x\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "+SEQ 1:0:3-1:1:4", "=VAL Plain \"\" p 1:1:4-1:1:4", "-SEQ 2:0:5-2:0:5", "ERR did not find expected key at line 3 column 1, while parsing a block mapping @5"]),
];

#[test]
fn blocks() {
	for (name, input, expected) in BLOCKS {
		assert_eq!(dump(input, Limits::default()), *expected, "{name}");
	}
}

#[test]
fn indentless() {
	for (name, input, expected) in INDENTLESS {
		assert_eq!(dump(input, Limits::default()), *expected, "{name}");
	}
}

#[test]
fn properties() {
	for (name, input, expected) in PROPERTIES {
		assert_eq!(dump(input, Limits::default()), *expected, "{name}");
	}
}

#[test]
fn refused() {
	for (name, input, expected) in REFUSED {
		assert_eq!(dump(input, Limits::default()), *expected, "{name}");
	}
}

/// Rows of the reviewers' list (block collections). The expected values are the
/// reference's; the comments say where the reviewer's reading differed.
#[rustfmt::skip]
const CASES: &[(&str, &str, &[&str])] = &[
	// A two-pair mapping as an indentless item, closed by a key of the outer
	// mapping. The library loads the same shape.
	("C05", "a:\n- b: 1\n  c: 2\nd: 3\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "+SEQ 1:0:3-1:1:4", "+MAP 1:2:5-1:2:5", "=VAL Plain \"b\" p 1:2:5-1:3:6", "=VAL Plain \"1\" p 1:5:8-1:6:9", "=VAL Plain \"c\" p 2:2:12-2:3:13", "=VAL Plain \"2\" p 2:5:15-2:6:16", "-MAP 3:0:17-3:0:17", "-SEQ 3:0:17-3:0:17", "=VAL Plain \"d\" p 3:0:17-3:1:18", "=VAL Plain \"3\" p 3:3:20-3:4:21", "-MAP 4:0:22-4:0:22", "-DOC 4:0:22-4:0:22", "-STR 4:0:22-4:0:22"]),
	// A block sequence nested in an indentless item. The library loads
	// `{a: [[b, c]], d: e}`.
	("C06", "a:\n- - b\n  - c\nd: e\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "+SEQ 1:0:3-1:1:4", "+SEQ 1:2:5-1:2:5", "=VAL Plain \"b\" p 1:4:7-1:5:8", "=VAL Plain \"c\" p 2:4:13-2:5:14", "-SEQ 3:0:15-3:0:15", "-SEQ 3:0:15-3:0:15", "=VAL Plain \"d\" p 3:0:15-3:1:16", "=VAL Plain \"e\" p 3:3:18-3:4:19", "-MAP 4:0:20-4:0:20", "-DOC 4:0:20-4:0:20", "-STR 4:0:20-4:0:20"]),
];

#[test]
fn cases() {
	for (name, input, expected) in CASES {
		assert_eq!(dump(input, Limits::default()), *expected, "{name}");
	}
}

/// Rows of the reviewers' rounds 5 (deduplicated): each expected value is what
/// our parser gives and what the library in use gives, where it shows one.
#[rustfmt::skip]
const ROUND5: &[(&str, &str, &[&str])] = &[
	("R5-04", "a:\n  1\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "=VAL Plain \"1\" p 1:2:5-1:3:6", "-MAP 2:0:7-2:0:7", "-DOC 2:0:7-2:0:7", "-STR 2:0:7-2:0:7"]),
	("R5-05", "- : b\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ 0:0:0-0:0:0", "+MAP 0:2:2-0:2:2", "ERR did not find expected key at line 1 column 3, while parsing a block mapping @2"]),
	("R5-06", "[a]: b\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "+SEQ [] 0:0:0-0:1:1", "=VAL Plain \"a\" p 0:1:1-0:2:2", "-SEQ 0:2:2-0:3:3", "=VAL Plain \"b\" p 0:5:5-0:6:6", "-MAP 1:0:7-1:0:7", "-DOC 1:0:7-1:0:7", "-STR 1:0:7-1:0:7"]),
	("R5-34", "a:\n-\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "+SEQ 1:0:3-1:1:4", "=VAL Plain \"\" p 1:1:4-1:1:4", "-SEQ 2:0:5-2:0:5", "-MAP 2:0:5-2:0:5", "-DOC 2:0:5-2:0:5", "-STR 2:0:5-2:0:5"]),
	("R5-40", "- a:\n- b\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ 0:0:0-0:0:0", "+MAP 0:2:2-0:2:2", "=VAL Plain \"a\" p 0:2:2-0:3:3", "=VAL Plain \"\" p 0:4:4-0:4:4", "-MAP 1:0:5-1:0:5", "=VAL Plain \"b\" p 1:2:7-1:3:8", "-SEQ 2:0:9-2:0:9", "-DOC 2:0:9-2:0:9", "-STR 2:0:9-2:0:9"]),
	("R5-46", "- -\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+SEQ 0:0:0-0:0:0", "+SEQ 0:2:2-0:2:2", "=VAL Plain \"\" p 0:3:3-0:3:3", "-SEQ 1:0:4-1:0:4", "-SEQ 1:0:4-1:0:4", "-DOC 1:0:4-1:0:4", "-STR 1:0:4-1:0:4"]),
	("R5-47", "a:\n- &x b\n- c\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "+SEQ 1:0:3-1:1:4", "=VAL &x Plain \"b\" p 1:2:5-1:6:9", "=VAL Plain \"c\" p 2:2:12-2:3:13", "-SEQ 3:0:14-3:0:14", "-MAP 3:0:14-3:0:14", "-DOC 3:0:14-3:0:14", "-STR 3:0:14-3:0:14"]),
];

#[test]
fn round5() {
	for (name, input, expected) in ROUND5 {
		assert_eq!(dump(input, Limits::default()), *expected, "{name}");
	}
}
