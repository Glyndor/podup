//! The image the generated ingress filter runs from.

// The one place the filter's image reference is written. The filter is named
// by digest, because a tag can be moved. The digest is the one the image's
// release workflow reports for the version it published. A new version of the
// image is a new digest here.
pub(super) const IMAGE: &str = "ghcr.io/glyndor/podup-ingress@sha256:9fc4125ae1f4b510fe974b9ec496df945eff88e9ff1d416ca8d6a122312f0aff";
