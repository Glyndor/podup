//! The image the generated ingress filter runs from.

// The one place the filter's image reference is written. The filter is named
// by digest, because a tag can be moved. The digest is the one the image's
// release workflow reports for the version it published. A new version of the
// image is a new digest here.
pub(super) const IMAGE: &str = "ghcr.io/glyndor/podup-ingress@sha256:c126f0c8d538688720e666eaa3836913073cc1db56e59e6e875cf84b9156cfb3";
