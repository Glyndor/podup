//! The products that report usage to their maker, and the switch that turns the
//! report off. Each entry was read on the vendor's own page on 2026-12-28; an
//! entry is added only when that page says the reporting is on unless turned
//! off. `reports_to` is set only when the page states the host.

/// How a product shows up in a service.
#[derive(Clone, Copy)]
pub(super) enum Seen {
	/// The image repository is one of these, with or without a registry in front.
	Image(&'static [&'static str]),
	/// The build context lists this package under `dependencies`.
	Dependency(&'static str),
	/// The Containerfile starts from an image whose repository is this one.
	BaseImage(&'static str),
}

/// One product that reports usage to its maker.
pub(super) struct Product {
	/// The name the product goes by in the report.
	pub(super) name: &'static str,
	/// How the product is recognised in a service.
	pub(super) seen: Seen,
	/// The environment variable that turns the report off.
	pub(super) variable: &'static str,
	/// The value of `variable` that turns the report off.
	pub(super) off: &'static str,
	/// The host the report goes to, when the vendor's page states it.
	pub(super) reports_to: Option<&'static str>,
	/// The vendor's page the entry was read from.
	pub(super) source: &'static str,
}

/// The products the check knows.
pub(super) const PRODUCTS: &[Product] = &[
	Product {
		name: "Grafana",
		seen: Seen::Image(&[
			"grafana/grafana",
			"grafana/grafana-oss",
			"grafana/grafana-enterprise",
		]),
		variable: "GF_ANALYTICS_REPORTING_ENABLED",
		off: "false",
		reports_to: Some("stats.grafana.org"),
		source: "https://grafana.com/docs/grafana/latest/setup-grafana/configure-grafana/",
	},
	Product {
		name: "Meilisearch",
		seen: Seen::Image(&["getmeili/meilisearch"]),
		variable: "MEILI_NO_ANALYTICS",
		off: "true",
		reports_to: None,
		source: "https://www.meilisearch.com/docs/learn/resources/telemetry",
	},
	Product {
		name: "Qdrant",
		seen: Seen::Image(&["qdrant/qdrant"]),
		variable: "QDRANT__TELEMETRY_DISABLED",
		off: "true",
		reports_to: None,
		source: "https://qdrant.tech/documentation/guides/telemetry/",
	},
	Product {
		name: "n8n",
		seen: Seen::Image(&["n8nio/n8n"]),
		variable: "N8N_DIAGNOSTICS_ENABLED",
		off: "false",
		reports_to: None,
		source: "https://docs.n8n.io/hosting/securing/telemetry-opt-out/",
	},
	Product {
		name: "Next.js",
		seen: Seen::Dependency("next"),
		variable: "NEXT_TELEMETRY_DISABLED",
		off: "1",
		reports_to: None,
		source: "https://nextjs.org/telemetry",
	},
	Product {
		name: "Astro",
		seen: Seen::Dependency("astro"),
		variable: "ASTRO_TELEMETRY_DISABLED",
		off: "1",
		reports_to: None,
		source: "https://astro.build/telemetry/",
	},
	Product {
		name: "Gatsby",
		seen: Seen::Dependency("gatsby"),
		variable: "GATSBY_TELEMETRY_DISABLED",
		off: "1",
		reports_to: None,
		source: "https://www.gatsbyjs.com/docs/telemetry/",
	},
	Product {
		name: ".NET SDK",
		seen: Seen::BaseImage("dotnet/sdk"),
		variable: "DOTNET_CLI_TELEMETRY_OPTOUT",
		off: "1",
		reports_to: None,
		source: "https://learn.microsoft.com/en-us/dotnet/core/tools/telemetry",
	},
];
// Nuxt asks for consent and Angular CLI is off unless turned on, so neither has an entry.
