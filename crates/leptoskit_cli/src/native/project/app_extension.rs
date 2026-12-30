//! App extension targets in the generated Xcode projects.
use super::*;

/// The object ids one extension takes from its `first_id`.
pub(super) const IDS: usize = 10;
const PRODUCT: usize = 0;
const SOURCE_PHASE: usize = 1;
const RESOURCE_PHASE: usize = 2;
const TARGET: usize = 3;
const CONFIGURATIONS: usize = 4;
const DEBUG: usize = 5;
const RELEASE: usize = 6;
const EMBED: usize = 7;

const DEPENDENCY: usize = 8;
const PROXY: usize = 9;

/// An app extension Xcode builds from sources and resources.
pub(in crate::native) struct AppExtension<'a> {
	pub first_id: usize,
	/// Where the ids of its files start: two for each file.
	pub first_file_id: usize,
	/// Its name, which is also its executable's.
	pub name: &'a str,
	pub bundle_id: String,
	pub info_plist: std::path::PathBuf,
	pub entitlements: Option<std::path::PathBuf>,
	pub sources: Vec<std::path::PathBuf>,
	/// Files and folders copied into the bundle as they are.
	pub resources: Vec<std::path::PathBuf>,
	pub version: String,
	/// The platform's own build settings.
	pub settings: &'a str,
}

impl AppExtension<'_> {
	pub fn product(&self) -> String {
		id(self.first_id + PRODUCT)
	}

	pub fn target(&self) -> String {
		id(self.first_id + TARGET)
	}

	/// The build file that puts the product in an app, for the app's
	/// embedding phase.
	pub fn embedded(&self) -> String {
		id(self.first_id + EMBED)
	}

	/// The app's dependency on this target.
	pub fn dependency(&self) -> String {
		id(self.first_id + DEPENDENCY)
	}

	/// Writes the target and returns its files for the project's group.
	pub fn write(&self, objects: &mut String) -> Result<String> {
		let own = |offset| id(self.first_id + offset);
		let mut group = format!("{},", self.product());
		let mut next = self.first_file_id;
		let mut files = |paths: &[std::path::PathBuf], source: bool| -> Result<String> {
			let mut builds = String::new();

			for path in paths {
				let (reference, build) = (id(next), id(next + 1));
				next += 2;
				let kind = if source {
					"sourcecode.swift"
				} else if path.is_dir() {
					"folder"
				} else {
					"file"
				};

				writeln!(
					objects,
					"{reference} = {{isa = PBXFileReference; lastKnownFileType = {kind}; path = \
					 {}; sourceTree = \"<absolute>\"; }};\n{build} = {{isa = PBXBuildFile; \
					 fileRef = {reference}; }};",
					quote(path)?
				)?;
				write!(group, "{reference},")?;
				write!(builds, "{build},")?;
			}

			Ok(builds)
		};
		let sources = files(&self.sources, true)?;
		let resources = files(&self.resources, false)?;
		writeln!(
			objects,
			"{} = {{isa = PBXFileReference; explicitFileType = \"wrapper.app-extension\"; path = \
			 {}.appex; sourceTree = BUILT_PRODUCTS_DIR; }};",
			self.product(),
			self.name
		)?;
		writeln!(
			objects,
			"{} = {{isa = PBXSourcesBuildPhase; buildActionMask = 2147483647; files = \
			 ({sources}); runOnlyForDeploymentPostprocessing = 0; }};\n{} = {{isa = \
			 PBXResourcesBuildPhase; buildActionMask = 2147483647; files = ({resources}); \
			 runOnlyForDeploymentPostprocessing = 0; }};",
			own(SOURCE_PHASE),
			own(RESOURCE_PHASE)
		)?;

		let entitlements = match &self.entitlements {
			Some(path) => format!(" CODE_SIGN_ENTITLEMENTS = {};", quote(path)?),
			None => String::new(),
		};

		for (offset, name) in [(DEBUG, "Debug"), (RELEASE, "Release")] {
			writeln!(
				objects,
				"{} = {{isa = XCBuildConfiguration; name = {name}; buildSettings = {{ \
				 PRODUCT_NAME = {}; PRODUCT_BUNDLE_IDENTIFIER = {}; INFOPLIST_FILE = {}; \
				 SWIFT_VERSION = 6.0; {} CODE_SIGN_STYLE = Automatic; SKIP_INSTALL = YES; \
				 APPLICATION_EXTENSION_API_ONLY = YES; MARKETING_VERSION = {}; \
				 CURRENT_PROJECT_VERSION = 1;{entitlements} }}; }};",
				own(offset),
				self.name,
				self.bundle_id,
				quote(&self.info_plist)?,
				self.settings,
				self.version
			)?;
		}

		writeln!(
			objects,
			"{} = {{isa = XCConfigurationList; buildConfigurations = ({},{}); \
			 defaultConfigurationIsVisible = 0; defaultConfigurationName = Debug; }};\n{} = {{isa \
			 = PBXNativeTarget; buildConfigurationList = {}; buildPhases = ({},{}); buildRules = \
			 (); dependencies = (); name = {}; productName = {}; productReference = {}; \
			 productType = \"com.apple.product-type.app-extension\"; }};",
			own(CONFIGURATIONS),
			own(DEBUG),
			own(RELEASE),
			self.target(),
			own(CONFIGURATIONS),
			own(SOURCE_PHASE),
			own(RESOURCE_PHASE),
			self.name,
			self.name,
			self.product()
		)?;
		Ok(group)
	}

	/// Writes what has the app in the same project build and embed the target.
	pub fn write_embedding(&self, objects: &mut String) -> Result<()> {
		let proxy = id(self.first_id + PROXY);
		writeln!(
			objects,
			"{} = {{isa = PBXBuildFile; fileRef = {}; settings = {{ATTRIBUTES = \
			 (RemoveHeadersOnCopy, ); }}; }};\n{} = {{isa = PBXTargetDependency; target = {}; \
			 targetProxy = {proxy}; }};\n{proxy} = {{isa = PBXContainerItemProxy; containerPortal \
			 = {}; proxyType = 1; remoteGlobalIDString = {}; remoteInfo = {}; }};",
			self.embedded(),
			self.product(),
			self.dependency(),
			self.target(),
			id(PROJECT),
			self.target(),
			self.name
		)?;
		Ok(())
	}

	/// A project with this target alone, for a host Xcode doesn't build.
	pub fn standalone(&self) -> Result<String> {
		let mut objects = String::new();
		let group = self.write(&mut objects)?;

		for (offset, name) in [(DEBUG, "Debug"), (RELEASE, "Release")] {
			writeln!(
				objects,
				"{} = {{isa = XCBuildConfiguration; name = {name}; buildSettings = {{ \
				 CLANG_ENABLE_MODULES = YES; COMPILER_INDEX_STORE_ENABLE = NO; }}; }};",
				id(self.first_id + IDS + offset)
			)?;
		}

		writeln!(
			objects,
			"{} = {{isa = XCConfigurationList; buildConfigurations = ({},{}); \
			 defaultConfigurationIsVisible = 0; defaultConfigurationName = Debug; }};\n{} = {{isa \
			 = PBXGroup; children = ({group}); sourceTree = \"<group>\"; }};\n{} = {{isa = \
			 PBXProject; attributes = {{ LastUpgradeCheck = 1600; }}; buildConfigurationList = \
			 {}; compatibilityVersion = \"Xcode 14.0\"; developmentRegion = en; knownRegions = \
			 (en,Base); mainGroup = {}; projectDirPath = \"\"; projectRoot = \"\"; targets = \
			 ({}); }};",
			id(PROJECT_CONFIGURATIONS),
			id(self.first_id + IDS + DEBUG),
			id(self.first_id + IDS + RELEASE),
			id(ROOT_GROUP),
			id(PROJECT),
			id(PROJECT_CONFIGURATIONS),
			id(ROOT_GROUP),
			self.target()
		)?;
		Ok(project(&objects))
	}
}

/// A `project.pbxproj` holding `objects`.
pub(super) fn project(objects: &str) -> String {
	format!(
		"// !$*UTF8*$!\n{{ archiveVersion = 1; classes = {{}}; objectVersion = 56; objects = \
		 {{\n{objects}}}; rootObject = {}; }}\n",
		id(PROJECT)
	)
}

/// An Xcode object id.
pub(super) fn id(number: usize) -> String {
	format!("{number:024X}")
}

pub(super) const PROJECT: usize = 1;
pub(super) const ROOT_GROUP: usize = 2;
pub(super) const PROJECT_CONFIGURATIONS: usize = 7;
