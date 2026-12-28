//! The image the generated ingress filter runs from.

// The one place the filter's image reference is written. The filter is named
// by digest, because a tag can be moved. The digest is the one the image's
// release workflow reports for the version it published. A new version of the
// image is a new digest here.
pub(super) const IMAGE: &str = "ghcr.io/glyndor/podup-ingress@sha256:56e8a203b24bf7ccf2800f8d4e67731746ec04e9699d2164b99cd43207c51c73";
