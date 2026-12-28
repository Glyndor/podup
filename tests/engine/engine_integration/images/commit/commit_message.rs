//! `commit` with a message: the image Podman stores carries the message as
//! written, spaces and non-ASCII letters included.
use std::process::Command;

use podup::CommitOptions;

use super::*;

const MESSAGE: &str = "café crème: fixed the cache";

#[tokio::test]
async fn commit_message_with_spaces_and_non_ascii_is_recorded() {
	let client = match podman().await {
		Some(c) => c,
		None => return,
	};
	let compose_body =
		"services:\n  app:\n    image: alpine:latest\n    command: [\"sleep\", \"infinity\"]\n";
	let down = DownGuard::new("cmtmsg", compose_body);
	let proj = down.name().to_owned();
	let engine = Engine::with_base_dir(client, proj.clone(), down.dir());
	let file = parse_str(compose_body).unwrap();
	// Unique per run, so a leftover from an earlier run cannot answer for this one.
	let image = format!("podup-test-cmtmsg-{}:latest", std::process::id());
	let _image = TestImage::new(image.clone());

	engine.up(&file).await.unwrap();
	let committed = engine
		.commit_with_options(
			&file,
			"app",
			&image,
			None,
			CommitOptions::new(Some(MESSAGE.to_owned()), None, None, Vec::new()),
		)
		.await;
	engine.down(&file).await.unwrap();
	committed.expect("commit with a message must succeed");

	// Docker format keeps the message in the image's comment field.
	let out = Command::new("podman")
		.args(["image", "inspect", "--format", "{{.Comment}}", &image])
		.output()
		.expect("run the podman CLI");
	assert!(out.status.success(), "image inspect failed: {out:?}");
	assert_eq!(String::from_utf8_lossy(&out.stdout).trim_end(), MESSAGE);
}
