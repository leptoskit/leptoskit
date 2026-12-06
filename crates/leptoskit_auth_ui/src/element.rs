//! The parts of the screens an app can restyle, each with its default
//! classes.

/// A part of the sign-in and account screens. [`Appearance::element`]
/// gives one more classes, or different ones; the screens look each up with
/// [`Appearance::class`].
///
/// The keys are an enum rather than strings, so a misspelt key is a compile
/// error instead of a style that silently never applies.
///
/// Each part's default classes come in two halves. The structure (which way
/// a row runs, what stretches) is what the screen needs to work, and stays
/// under [`Appearance::unstyled`]. The look (colours, borders, spacing,
/// type) is what `unstyled` drops.
///
/// [`Appearance::element`]: crate::Appearance::element
/// [`Appearance::class`]: crate::Appearance::class
/// [`Appearance::unstyled`]: crate::Appearance::unstyled
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum Element {
	/// Around everything a component draws.
	Root,
	/// The panel a screen sits on.
	Card,
	/// The account page's panel: its navigation beside the page shown.
	Page,
	/// The page shown, beside the navigation.
	PageBody,
	/// The account page's side: its title and navigation.
	Sidebar,
	/// The account page's title and the line under it.
	SidebarHeader,
	/// What dims the screen behind a dialog, such as "Confirm it's you".
	Overlay,
	/// The top of a card: logo, title, and subtitle.
	Header,
	/// The app's logo.
	Logo,
	/// A screen's title, such as "Sign in to Acme".
	Title,
	/// The line under the title, such as "Welcome back! Please sign in to
	/// continue".
	Subtitle,
	/// A group of fields and the button that sends them.
	Form,
	/// A label, its field, and any hint or error.
	Field,
	/// A field's label.
	Label,
	/// A text field.
	Input,
	/// The field for a one-time code.
	CodeInput,
	/// Help under a field, such as "We'll email you a code".
	Hint,
	/// What's wrong with a field.
	FieldError,
	/// Something that went wrong with the whole screen.
	Alert,
	/// Something to know that isn't an error, such as "We sent a code to
	/// ada@example.com".
	Notice,
	/// The main action, such as "Continue".
	PrimaryButton,
	/// Any other action, such as "Add an email address".
	SecondaryButton,
	/// An action that can't be undone, such as "Delete account".
	DangerButton,
	/// An action shown as a link, such as "Use another method".
	LinkButton,
	/// "Continue with Google", and every other provider.
	ProviderButton,
	/// A provider's mark inside its button.
	ProviderIcon,
	/// The provider buttons together, one under another.
	Providers,
	/// The provider buttons in a row, when they show as marks.
	ProviderRow,
	/// "or", between the providers and the form.
	Divider,
	/// The lines either side of the divider's text.
	DividerLine,
	/// The divider's text.
	DividerText,
	/// Under the card, such as "Don't have an account? Sign up".
	Footer,
	/// A link in the footer.
	FooterLink,
	/// The account page's list of sections: Profile, Security, and the
	/// app's own.
	Navigation,
	/// One entry in the navigation.
	NavigationItem,
	/// The entry for the section shown now, in place of
	/// [`Element::NavigationItem`].
	NavigationItemActive,
	/// A part of the account page, such as "Email addresses" or "Passkeys".
	Section,
	/// A section's title and description.
	SectionHeader,
	/// A section's title.
	SectionTitle,
	/// A line about what a section is for.
	SectionDescription,
	/// A section's rows and buttons.
	SectionBody,
	/// One thing in a section, such as one address, passkey, or device.
	Row,
	/// A row's title and details, beside its actions.
	RowText,
	/// A row's title and its badges.
	RowHeading,
	/// What a row is, such as "1Password" or "Chrome 131 on macOS".
	RowTitle,
	/// More about a row, such as "Created 4 December · last used today".
	RowDetail,
	/// A row's buttons, such as "Make primary" and "Remove".
	RowActions,
	/// A small label on a row, such as "Primary" or "This device".
	Badge,
	/// One of a few choices, such as how to merge another account in.
	Choice,
	/// The choice made, in place of [`Element::Choice`].
	ChoiceSelected,
	/// A code to scan, such as the authenticator app's setup link.
	QrCode,
	/// A key or code to copy by hand, such as the authenticator app's setup
	/// key or one backup code.
	Secret,
	/// The backup codes, shown once.
	Codes,
	/// A person's picture, or their initials.
	Avatar,
	/// The button that opens the account menu.
	UserButton,
	/// The button that opens the organization menu.
	OrganizationButton,
	/// An organization's logo, or its initials.
	OrganizationLogo,
	/// The account menu.
	Menu,
	/// An entry in the menu, such as "Manage account".
	MenuItem,
	/// "Sign out", in place of [`Element::MenuItem`].
	MenuItemDanger,
	/// The top of the account menu: the person's picture, name, and
	/// address.
	MenuHeader,
	/// The person's name at the top of the account menu, or their address
	/// when the app gives no name.
	MenuTitle,
	/// The person's address under their name.
	MenuDetail,
	/// The panel a dialog opens with, such as the account page opened from
	/// the account menu.
	Dialog,
	/// The button that closes a dialog.
	DialogClose,
	/// While something loads.
	Loading,
	/// When a list is empty, such as "No passkeys yet".
	Empty,
	/// What another app asks to do, on the consent and device screens.
	Permissions,
	/// One thing it asks to do, such as "Read your notes".
	Permission,
}

impl Element {
	/// Every element, in order.
	pub const ALL: &'static [Self] = &[
		Self::Root,
		Self::Card,
		Self::Page,
		Self::PageBody,
		Self::Sidebar,
		Self::SidebarHeader,
		Self::Overlay,
		Self::Header,
		Self::Logo,
		Self::Title,
		Self::Subtitle,
		Self::Form,
		Self::Field,
		Self::Label,
		Self::Input,
		Self::CodeInput,
		Self::Hint,
		Self::FieldError,
		Self::Alert,
		Self::Notice,
		Self::PrimaryButton,
		Self::SecondaryButton,
		Self::DangerButton,
		Self::LinkButton,
		Self::ProviderButton,
		Self::ProviderIcon,
		Self::Providers,
		Self::ProviderRow,
		Self::Divider,
		Self::DividerLine,
		Self::DividerText,
		Self::Footer,
		Self::FooterLink,
		Self::Navigation,
		Self::NavigationItem,
		Self::NavigationItemActive,
		Self::Section,
		Self::SectionHeader,
		Self::SectionTitle,
		Self::SectionDescription,
		Self::SectionBody,
		Self::Row,
		Self::RowText,
		Self::RowHeading,
		Self::RowTitle,
		Self::RowDetail,
		Self::RowActions,
		Self::Badge,
		Self::Choice,
		Self::ChoiceSelected,
		Self::QrCode,
		Self::Secret,
		Self::Codes,
		Self::Avatar,
		Self::UserButton,
		Self::OrganizationButton,
		Self::OrganizationLogo,
		Self::Menu,
		Self::MenuItem,
		Self::MenuItemDanger,
		Self::MenuHeader,
		Self::MenuTitle,
		Self::MenuDetail,
		Self::Dialog,
		Self::DialogClose,
		Self::Loading,
		Self::Empty,
		Self::Permissions,
		Self::Permission,
	];

	/// The default classes that make the part work, kept by
	/// [`Appearance::unstyled`](crate::Appearance::unstyled).
	#[must_use]
	pub const fn structure(self) -> &'static str {
		match self {
			Self::Root => "w-full items-center",
			Self::Card => "w-full max-w-[400px] flex-col",
			Self::Page => "w-full max-w-[880px] flex-col md:flex-row",
			Self::Header
			| Self::Choice
			| Self::ChoiceSelected
			| Self::Sidebar
			| Self::SidebarHeader
			| Self::Field
			| Self::Form
			| Self::Providers
			| Self::SectionHeader
			| Self::Menu
			// A column, so a long message wraps inside its box.
			| Self::Alert
			| Self::Notice
			| Self::Permissions => "flex-col",
			Self::Section => "flex-col md:flex-row",
			// Beside the navigation or a section's title they take the rest
			// of the row; stacked under it, they're as tall as what they hold.
			Self::SectionBody | Self::PageBody => "flex-col md:flex-1",
			// A row's actions go under its words once the words would be
			// narrower than RowText's minimum, rather than squeeze them, and
			// onto another line once they don't fit on one.
			Self::Row | Self::RowHeading | Self::RowActions => "flex-row flex-wrap items-center",
			Self::RowText => "flex-col flex-1 min-w-[180px]",
			Self::Codes => "flex-row flex-wrap",
			Self::ProviderRow => "flex-row flex-wrap justify-center",
			Self::Input | Self::CodeInput => "w-full",
			Self::PrimaryButton
			| Self::SecondaryButton
			| Self::DangerButton
			| Self::ProviderButton
			| Self::Footer => "flex-row items-center justify-center",
			Self::LinkButton
			| Self::Divider
			| Self::Badge
			| Self::UserButton
			| Self::OrganizationButton
			| Self::MenuItem
			| Self::MenuItemDanger
			| Self::MenuHeader
			| Self::DialogClose
			| Self::NavigationItem
			| Self::NavigationItemActive => "flex-row items-center",
			Self::DividerLine => "flex-1",
			Self::Navigation => "flex-row md:flex-col",
			Self::Avatar | Self::OrganizationLogo => "items-center justify-center overflow-hidden",
			Self::Dialog => "w-full max-w-[960px] max-h-[90vh] flex-col items-end",
			Self::Overlay => "items-center justify-center",
			Self::Logo
			| Self::Title
			| Self::Subtitle
			| Self::Label
			| Self::Hint
			| Self::FieldError
			| Self::ProviderIcon
			| Self::DividerText
			| Self::FooterLink
			| Self::SectionTitle
			| Self::SectionDescription
			| Self::RowTitle
			| Self::RowDetail
			| Self::MenuTitle
			| Self::MenuDetail
			| Self::Loading
			| Self::Empty
			| Self::QrCode
			| Self::Secret
			| Self::Permission => "",
		}
	}

	/// The default classes that make the part look as it does, dropped by
	/// [`Appearance::unstyled`](crate::Appearance::unstyled). Colours name a
	/// [`Role`](crate::Role), and corners `rounded-control` or `rounded-card`,
	/// which the [`Variables`](crate::Variables) turn into classes.
	#[must_use]
	pub const fn look(self) -> &'static str {
		match self {
			Self::Root => "",
			Self::DividerLine => "h-px bg-border",
			Self::SectionBody
			| Self::PageBody
			| Self::RowActions
			| Self::RowHeading
			| Self::Providers
			| Self::ProviderRow
			| Self::Dialog => "gap-2",
			Self::RowText => "gap-0.5",
			Self::Card => {
				"gap-6 rounded-card border border-border bg-card p-8 text-card-foreground"
			}
			Self::Page => {
				"gap-6 rounded-card border border-border bg-card p-6 text-card-foreground md:p-8"
			}
			Self::Header => "items-center gap-2",
			Self::Sidebar => "gap-4 md:w-[200px]",
			Self::Overlay => "bg-black/50 p-4",
			Self::Logo => "h-10 w-10",
			Self::Title => "text-xl font-semibold leading-tight text-card-foreground",
			Self::Subtitle | Self::SectionDescription | Self::Loading | Self::Empty => {
				"text-sm text-muted-foreground"
			}
			Self::Form => "gap-4",
			Self::Field => "gap-1.5",
			Self::Label | Self::RowTitle | Self::MenuTitle => {
				"text-sm font-medium text-card-foreground"
			}
			Self::Input => {
				"rounded-control border border-input bg-card px-3 py-2 text-sm \
				 text-card-foreground"
			}
			Self::CodeInput => {
				"rounded-control border border-input bg-card px-3 py-2 text-center text-2xl \
				 font-semibold tracking-widest text-card-foreground"
			}
			Self::Hint | Self::RowDetail | Self::DividerText | Self::MenuDetail => {
				"text-xs text-muted-foreground"
			}
			Self::FieldError => "text-sm text-destructive",
			Self::Alert => {
				"gap-2 rounded-control border border-destructive/40 bg-destructive/10 px-3 \
				 py-2 text-sm text-destructive"
			}
			Self::Notice => {
				"gap-2 rounded-control border border-border bg-muted px-3 py-2 text-sm \
				 text-card-foreground"
			}
			Self::PrimaryButton => {
				"gap-2 rounded-control bg-primary px-4 py-2.5 text-sm font-medium \
				 text-primary-foreground cursor-pointer hover:bg-primary/90"
			}
			Self::SecondaryButton | Self::ProviderButton => {
				"gap-2 rounded-control border border-border bg-card px-4 py-2.5 text-sm \
				 font-medium text-card-foreground cursor-pointer hover:bg-muted"
			}
			Self::DangerButton => {
				"gap-2 rounded-control bg-destructive px-4 py-2.5 text-sm font-medium \
				 text-destructive-foreground cursor-pointer hover:bg-destructive/90"
			}
			Self::LinkButton => {
				"gap-1 text-sm font-medium text-card-foreground cursor-pointer hover:opacity-70"
			}
			Self::ProviderIcon => "h-5 w-5",
			Self::Divider => "gap-3",
			Self::Footer => "gap-4 text-sm text-muted-foreground",
			Self::FooterLink => {
				"text-sm font-medium text-card-foreground cursor-pointer hover:opacity-70"
			}
			Self::Navigation | Self::SidebarHeader => "gap-1",
			Self::NavigationItem => {
				"gap-2 rounded-control px-3 py-2 text-sm text-muted-foreground cursor-pointer \
				 hover:bg-muted"
			}
			Self::NavigationItemActive => {
				"gap-2 rounded-control bg-muted px-3 py-2 text-sm font-medium \
				 text-card-foreground cursor-pointer"
			}
			Self::Section => "gap-4 border-t border-border py-6",
			Self::SectionHeader => "gap-1 md:w-[200px]",
			Self::SectionTitle => "text-sm font-semibold text-card-foreground",
			Self::Row => "gap-3 py-2",
			Self::Badge => {
				"rounded-full border border-border px-2 py-0.5 text-xs font-medium \
				 text-muted-foreground"
			}
			Self::QrCode => "h-48 w-48 bg-white",
			Self::Choice => {
				"gap-0.5 rounded-control border border-border px-4 py-3 cursor-pointer \
				 hover:bg-muted"
			}
			Self::ChoiceSelected => {
				"gap-0.5 rounded-control border border-primary bg-muted px-4 py-3 cursor-pointer"
			}
			Self::Secret => "font-mono text-sm font-medium tracking-wider text-card-foreground",
			Self::Codes => "gap-x-6 gap-y-2 rounded-control border border-border bg-muted p-4",
			Self::Avatar => {
				"h-8 w-8 rounded-full bg-muted text-xs font-semibold text-muted-foreground"
			}
			Self::UserButton => {
				"gap-2 rounded-full text-sm font-medium text-foreground cursor-pointer hover:opacity-90"
			}
			Self::OrganizationButton => {
				"gap-2 rounded-control px-2 py-1.5 text-sm font-medium text-foreground \
				 cursor-pointer hover:bg-muted"
			}
			Self::OrganizationLogo => {
				"h-8 w-8 rounded-control bg-primary text-xs font-semibold text-primary-foreground"
			}
			Self::Menu => "min-w-[240px] gap-1 rounded-card border border-border bg-card p-1",
			Self::MenuItem => {
				"gap-2 rounded-control px-3 py-2 text-sm text-card-foreground cursor-pointer \
				 hover:bg-muted"
			}
			Self::MenuItemDanger => {
				"gap-2 rounded-control px-3 py-2 text-sm text-destructive cursor-pointer \
				 hover:bg-destructive/10"
			}
			Self::MenuHeader => "gap-3 px-3 py-2",
			Self::Permissions => "gap-2 rounded-control border border-border bg-muted px-4 py-3",
			Self::Permission => "text-sm text-card-foreground",
			Self::DialogClose => {
				"rounded-full border border-border bg-card px-3 py-1.5 text-sm font-medium \
				 text-card-foreground cursor-pointer hover:bg-muted"
			}
		}
	}
}
