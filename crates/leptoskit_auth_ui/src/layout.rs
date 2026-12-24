//! What the screens show besides the form: the app's logo and name, where
//! the provider buttons go, and the links in the footer.

/// The app's mark at the top of the card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Logo {
	/// The image: a URL on the web, or an asset path in a native app.
	pub source: String,
	/// What the image says, for screen readers, such as "Acme".
	pub label: String,
	/// Where tapping it goes, such as `/`.
	pub href: Option<String>,
}

/// Where "Continue with Google" and the other providers go on the sign-in
/// screen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProviderPlacement {
	/// Above the email field, divided from it by "or".
	#[default]
	Above,
	/// Below the email field's button.
	Below,
}

/// How a provider button shows the provider.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProviderStyle {
	/// Full-width buttons with the mark and "Continue with …" until there
	/// are more than three, then a row of marks.
	#[default]
	Auto,
	/// Always full-width buttons with words.
	Buttons,
	/// Always a row of marks, each labelled for screen readers.
	Icons,
}

/// What the screens show besides their forms.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Layout {
	pub(crate) logo: Option<Logo>,
	pub(crate) app_name: Option<String>,
	pub(crate) providers: ProviderPlacement,
	pub(crate) provider_style: ProviderStyle,
	pub(crate) privacy_url: Option<String>,
	pub(crate) terms_url: Option<String>,
	pub(crate) help_url: Option<String>,
}

impl Layout {
	/// Shows `source` at the top of the card, labelled `label` for screen
	/// readers.
	#[must_use]
	pub fn logo(mut self, source: impl Into<String>, label: impl Into<String>) -> Self {
		self.logo = Some(Logo {
			source: source.into(),
			label: label.into(),
			href: self.logo.and_then(|logo| logo.href),
		});
		self
	}

	/// Makes the logo a link to `href`, such as the home page.
	#[must_use]
	pub fn logo_href(mut self, href: impl Into<String>) -> Self {
		if let Some(logo) = &mut self.logo {
			logo.href = Some(href.into());
		}

		self
	}

	/// The app's name in titles, such as "Sign in to Acme". Without it,
	/// titles leave the name out: "Sign in".
	#[must_use]
	pub fn app_name(mut self, name: impl Into<String>) -> Self {
		self.app_name = Some(name.into());
		self
	}

	/// Where the provider buttons go.
	#[must_use]
	pub const fn providers(mut self, placement: ProviderPlacement) -> Self {
		self.providers = placement;
		self
	}

	/// How the provider buttons show each provider.
	#[must_use]
	pub const fn provider_style(mut self, style: ProviderStyle) -> Self {
		self.provider_style = style;
		self
	}

	/// Links "Privacy" in the footer to `url`.
	#[must_use]
	pub fn privacy_url(mut self, url: impl Into<String>) -> Self {
		self.privacy_url = Some(url.into());
		self
	}

	/// Links "Terms" in the footer to `url`.
	#[must_use]
	pub fn terms_url(mut self, url: impl Into<String>) -> Self {
		self.terms_url = Some(url.into());
		self
	}

	/// Links "Help" in the footer to `url`.
	#[must_use]
	pub fn help_url(mut self, url: impl Into<String>) -> Self {
		self.help_url = Some(url.into());
		self
	}

	/// The logo, if there is one.
	#[must_use]
	pub const fn logo_image(&self) -> Option<&Logo> {
		self.logo.as_ref()
	}

	/// The app's name, if it was given.
	#[must_use]
	pub fn name(&self) -> Option<&str> {
		self.app_name.as_deref()
	}

	/// Where the provider buttons go.
	#[must_use]
	pub const fn provider_placement(&self) -> ProviderPlacement {
		self.providers
	}

	/// Whether `count` providers show as a row of marks rather than
	/// buttons with words.
	#[must_use]
	pub const fn providers_as_icons(&self, count: usize) -> bool {
		match self.provider_style {
			ProviderStyle::Auto => count > 3,
			ProviderStyle::Buttons => false,
			ProviderStyle::Icons => true,
		}
	}

	/// The footer's links that have a URL, in order.
	pub fn links(&self) -> impl Iterator<Item = (FooterLink, &str)> {
		[
			(FooterLink::Help, self.help_url.as_deref()),
			(FooterLink::Privacy, self.privacy_url.as_deref()),
			(FooterLink::Terms, self.terms_url.as_deref()),
		]
		.into_iter()
		.filter_map(|(link, url)| Some((link, url?)))
	}
}

/// A link in the footer, which the screens label in the person's language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FooterLink {
	/// Where to get help.
	Help,
	/// The privacy policy.
	Privacy,
	/// The terms of service.
	Terms,
}
