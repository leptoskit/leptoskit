//! SCIM users as JSON ([RFC 7643](https://www.rfc-editor.org/rfc/rfc7643)):
//! reading what an identity provider sends, applying its `PATCH`
//! operations, and reading its filters
//! ([RFC 7644](https://www.rfc-editor.org/rfc/rfc7644)), in the shapes Okta
//! and Entra ID send them.
//!
//! Attribute names match without case, as SCIM's do. Entra ID's quirks are
//! taken as it sends them: `Replace` and `Add` capitalised, `active` as the
//! string `"False"`, dotted names such as `name.givenName` as keys of a
//! value with no path, and a filtered path such as
//! `emails[type eq "work"].value` that adds the value when none matches.

use serde_json::Map;
use serde_json::Value;

/// The core user schema.
pub(crate) const USER_SCHEMA: &str = "urn:ietf:params:scim:schemas:core:2.0:User";
/// The enterprise user extension: department, manager, and the like.
pub(crate) const ENTERPRISE_SCHEMA: &str =
	"urn:ietf:params:scim:schemas:extension:enterprise:2.0:User";
/// The core group schema.
pub(crate) const GROUP_SCHEMA: &str = "urn:ietf:params:scim:schemas:core:2.0:Group";
/// A page of resources.
pub(crate) const LIST_SCHEMA: &str = "urn:ietf:params:scim:api:messages:2.0:ListResponse";
/// A `PATCH` request's body.
#[cfg(test)]
pub(crate) const PATCH_SCHEMA: &str = "urn:ietf:params:scim:api:messages:2.0:PatchOp";
/// An error.
pub(crate) const ERROR_SCHEMA: &str = "urn:ietf:params:scim:api:messages:2.0:Error";

/// The longest `userName` kept, in characters.
const USER_NAME_LENGTH: usize = 256;

/// The longest `externalId` kept, in characters.
const EXTERNAL_ID_LENGTH: usize = 512;

/// The most operations one `PATCH` may hold.
const MAX_OPERATIONS: usize = 100;

/// The core user's attributes that hold several values.
const MULTI_VALUED: &[&str] = &[
	"emails",
	"phoneNumbers",
	"ims",
	"photos",
	"addresses",
	"groups",
	"entitlements",
	"roles",
	"x509Certificates",
];

/// Attributes never kept: the server's own, and passwords, which SCIM
/// never returns and sign-in here doesn't take from a directory.
const NOT_KEPT: &[&str] = &["id", "meta", "schemas", "password"];

/// What's wrong with a request, as a SCIM error says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Problem {
	/// The HTTP status.
	pub status: u16,
	/// The SCIM error type, for a `400` or `409`.
	pub scim_type: Option<&'static str>,
	/// What went wrong, for the identity provider's log.
	pub detail: String,
}

impl Problem {
	pub(crate) fn new(
		status: u16,
		scim_type: Option<&'static str>,
		detail: impl Into<String>,
	) -> Self {
		Self {
			status,
			scim_type,
			detail: detail.into(),
		}
	}

	pub(crate) fn invalid_value(detail: impl Into<String>) -> Self {
		Self::new(400, Some("invalidValue"), detail)
	}

	pub(crate) fn invalid_filter(detail: impl Into<String>) -> Self {
		Self::new(400, Some("invalidFilter"), detail)
	}

	pub(crate) fn invalid_path(detail: impl Into<String>) -> Self {
		Self::new(400, Some("invalidPath"), detail)
	}

	pub(crate) fn invalid_syntax(detail: impl Into<String>) -> Self {
		Self::new(400, Some("invalidSyntax"), detail)
	}

	pub(crate) fn no_target(detail: impl Into<String>) -> Self {
		Self::new(400, Some("noTarget"), detail)
	}

	pub(crate) fn uniqueness(detail: impl Into<String>) -> Self {
		Self::new(409, Some("uniqueness"), detail)
	}

	pub(crate) fn not_found(detail: impl Into<String>) -> Self {
		Self::new(404, None, detail)
	}

	/// The error as SCIM sends it, whose `status` is a string.
	pub(crate) fn body(&self) -> Value {
		let mut body = Map::new();
		body.insert("schemas".into(), Value::from(vec![ERROR_SCHEMA]));
		body.insert("status".into(), Value::from(self.status.to_string()));

		if let Some(scim_type) = self.scim_type {
			body.insert("scimType".into(), Value::from(scim_type));
		}

		body.insert("detail".into(), Value::from(self.detail.clone()));
		Value::Object(body)
	}
}

/// What the server reads from a SCIM user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Fields {
	/// Its `userName`, trimmed.
	pub user_name: String,
	/// Its `externalId`, when it has one.
	pub external_id: Option<String>,
	/// Whether it's active: yes, unless it says otherwise.
	pub active: bool,
	/// Its addresses in the order to try them: the primary one, work
	/// ones, the rest, then its `userName` when that's an address.
	pub addresses: Vec<String>,
	/// What to call them, when it says.
	pub name: Option<String>,
}

/// Reads a user sent whole, by `POST` or `PUT`, as it's kept.
pub(crate) fn read_user(body: &[u8]) -> Result<Map<String, Value>, Problem> {
	match read_json(body)? {
		Value::Object(resource) => kept(resource),
		_ => Err(Problem::invalid_syntax("a user must be a JSON object")),
	}
}

/// Applies a `PATCH` request's operations to `resource`, in order: all of
/// them, or, when one fails, none.
pub(crate) fn patch(resource: &mut Map<String, Value>, body: &[u8]) -> Result<(), Problem> {
	let request = read_json(body)?;
	let operations = get(&request, "Operations")
		.and_then(Value::as_array)
		.ok_or_else(|| Problem::invalid_syntax("a PATCH needs its Operations"))?;

	if operations.len() > MAX_OPERATIONS {
		return Err(Problem::invalid_value(format!(
			"a PATCH may hold {MAX_OPERATIONS} operations at most"
		)));
	}

	let mut patched = resource.clone();

	for operation in operations {
		apply(&mut patched, operation)?;
	}

	*resource = kept(patched)?;
	Ok(())
}

/// Reads what the server needs from a kept user.
pub(crate) fn fields(resource: &Map<String, Value>) -> Result<Fields, Problem> {
	let user_name = text(resource, "userName")
		.ok_or_else(|| Problem::invalid_value("a user needs a userName"))?;

	// Lowercasing can lengthen a name, and the lowercased one is kept too.
	if user_name
		.chars()
		.count()
		.max(user_name.to_lowercase().chars().count())
		> USER_NAME_LENGTH
	{
		return Err(Problem::invalid_value(format!(
			"a userName may be {USER_NAME_LENGTH} characters at most"
		)));
	}

	let external_id = text(resource, "externalId");

	if external_id
		.as_ref()
		.is_some_and(|id| id.chars().count() > EXTERNAL_ID_LENGTH)
	{
		return Err(Problem::invalid_value(format!(
			"an externalId may be {EXTERNAL_ID_LENGTH} characters at most"
		)));
	}

	let active = match field(resource, "active") {
		None | Some(Value::Null) => true,
		Some(value) => boolean(value, "active")?,
	};

	Ok(Fields {
		addresses: addresses(resource, &user_name),
		name: name(resource),
		user_name,
		external_id,
		active,
	})
}

/// The kept user as SCIM sends it back: its schemas, its `id`, what the
/// identity provider sent, and `meta`.
pub(crate) fn render(id: &str, resource: &Map<String, Value>, meta: Value) -> Value {
	let extensions = resource
		.keys()
		.filter(|key| starts_with_ignoring_case(key, "urn:"))
		.cloned()
		.map(Value::from);
	let schemas: Vec<Value> = std::iter::once(Value::from(USER_SCHEMA))
		.chain(extensions)
		.collect();
	let mut user = Map::new();
	user.insert("schemas".into(), Value::from(schemas));
	user.insert("id".into(), Value::from(id));
	user.extend(resource.clone());

	if key_of(&user, "active").is_none() {
		user.insert("active".into(), Value::Bool(true));
	}

	user.insert("meta".into(), meta);
	Value::Object(user)
}

/// One comparison of a filter: an attribute equal to a value.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Equals {
	/// The attribute's path, such as `userName` or `emails.value`.
	pub attribute: String,
	/// What it must equal: a string, a boolean, a number, or `null`.
	pub value: Value,
}

/// Reads a filter ([RFC 7644 §3.4.2.2](https://www.rfc-editor.org/rfc/rfc7644#section-3.4.2.2)):
/// comparisons with `eq`, joined by `and`, as Okta and Entra ID send them.
/// Anything else is refused rather than read as something wider.
pub(crate) fn read_filter(text: &str) -> Result<Vec<Equals>, Problem> {
	let mut words = Words { rest: text };
	let mut comparisons = Vec::new();

	loop {
		let attribute = words
			.word()
			.ok_or_else(|| Problem::invalid_filter("the filter is empty"))?;

		if !is_attribute_path(attribute) {
			return Err(Problem::invalid_filter(format!(
				"`{attribute}` isn't an attribute"
			)));
		}

		match words.word() {
			Some(operator) if operator.eq_ignore_ascii_case("eq") => {}
			Some(operator) => {
				return Err(Problem::invalid_filter(format!(
					"only `eq` is supported, not `{operator}`"
				)));
			}
			None => {
				return Err(Problem::invalid_filter(
					"a comparison needs `eq` and a value",
				));
			}
		}

		comparisons.push(Equals {
			attribute: attribute.to_owned(),
			value: words.value()?,
		});

		match words.word() {
			None => return Ok(comparisons),

			Some(joiner) if joiner.eq_ignore_ascii_case("and") => {}
			Some(joiner) => {
				return Err(Problem::invalid_filter(format!(
					"only `and` joins comparisons, not `{joiner}`"
				)));
			}
		}
	}
}

/// What a `PATCH` operation's path names
/// ([RFC 7644 §3.5.2](https://www.rfc-editor.org/rfc/rfc7644#section-3.5.2)).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Path {
	/// The extension it's in, such as the enterprise user; `None` for the
	/// core user.
	pub schema: Option<String>,
	/// The attribute, such as `emails` or `active`.
	pub attribute: String,
	/// Which of a multi-valued attribute's values it names, such as
	/// `[type eq "work"]`.
	pub filter: Option<Vec<Equals>>,
	/// The sub-attribute, such as `givenName` in `name.givenName`.
	pub sub: Option<String>,
}

/// Reads a `PATCH` path, such as `active`, `name.familyName`,
/// `emails[type eq "work"].value`, or the enterprise extension's
/// `urn:ietf:params:scim:schemas:extension:enterprise:2.0:User:department`.
pub(crate) fn read_path(text: &str) -> Result<Path, Problem> {
	let text = text.trim();
	let (schema, rest) = split_schema(text);
	let name_end = rest.find(['[', '.']).unwrap_or(rest.len());
	let attribute = &rest[..name_end];

	if !is_name(attribute) {
		return Err(Problem::invalid_path(format!("`{text}` isn't a path")));
	}

	let mut tail = &rest[name_end..];

	let filter = match tail.strip_prefix('[') {
		Some(inner) => {
			let close = closing_bracket(inner)
				.ok_or_else(|| Problem::invalid_path(format!("`{text}` has an unclosed `[`")))?;
			let filter = read_filter(&inner[..close])?;
			tail = &inner[close + 1..];
			Some(filter)
		}
		None => None,
	};

	let sub = match tail.strip_prefix('.') {
		Some(sub) if is_name(sub) => Some(sub.to_owned()),

		None if tail.is_empty() => None,
		_ => return Err(Problem::invalid_path(format!("`{text}` isn't a path"))),
	};

	Ok(Path {
		schema,
		attribute: attribute.to_owned(),
		filter,
		sub,
	})
}

/// Whether `item`, one value of a multi-valued attribute, matches every
/// comparison: strings without case, as the core schema's sub-attributes
/// such as `type` and `value` compare.
pub(crate) fn matches(item: &Value, filter: &[Equals]) -> bool {
	filter.iter().all(|equals| {
		let found = match equals.attribute.split_once('.') {
			Some((attribute, sub)) => {
				field_of(item, attribute).and_then(|value| field_of(value, sub))
			}
			None => field_of(item, &equals.attribute),
		};

		found.is_some_and(|found| same(found, &equals.value))
	})
}

/// Whether two values are the same: strings without case, a boolean and
/// its spelling as a string, and anything else exactly.
pub(crate) fn same(found: &Value, wanted: &Value) -> bool {
	match (found, wanted) {
		(Value::String(found), Value::String(wanted)) => found.eq_ignore_ascii_case(wanted),
		(Value::Bool(found), Value::String(wanted))
		| (Value::String(wanted), Value::Bool(found)) => {
			wanted.eq_ignore_ascii_case(if *found { "true" } else { "false" })
		}
		_ => found == wanted,
	}
}

/// Reads a boolean that may come as a string, as Entra ID sends `active`.
pub(crate) fn boolean(value: &Value, name: &str) -> Result<bool, Problem> {
	match value {
		Value::Bool(value) => Ok(*value),

		Value::String(text) if text.eq_ignore_ascii_case("true") => Ok(true),

		Value::String(text) if text.eq_ignore_ascii_case("false") => Ok(false),
		_ => Err(Problem::invalid_value(format!(
			"`{name}` must be true or false"
		))),
	}
}

/// The key `name` is kept under in `map`, matched without case.
pub(crate) fn key_of(map: &Map<String, Value>, name: &str) -> Option<String> {
	map.keys()
		.find(|key| key.eq_ignore_ascii_case(name))
		.cloned()
}

/// Reads a request body as JSON.
fn read_json(body: &[u8]) -> Result<Value, Problem> {
	serde_json::from_slice(body).map_err(|_| Problem::invalid_syntax("the body isn't JSON"))
}

/// `resource` as it's kept: without the server's own attributes or a
/// password, and with the booleans that came as strings read.
fn kept(mut resource: Map<String, Value>) -> Result<Map<String, Value>, Problem> {
	resource.retain(|key, _| !NOT_KEPT.iter().any(|name| name.eq_ignore_ascii_case(key)));

	if let Some(key) = key_of(&resource, "active")
		&& let Some(value) = resource.get(&key)
		&& !value.is_null()
	{
		let active = boolean(value, "active")?;
		resource.insert(key, Value::Bool(active));
	}

	for attribute in MULTI_VALUED {
		let Some(key) = key_of(&resource, attribute) else {
			continue;
		};
		let Some(Value::Array(items)) = resource.get_mut(&key) else {
			continue;
		};

		for item in items.iter_mut().filter_map(Value::as_object_mut) {
			if let Some(key) = key_of(item, "primary")
				&& let Some(value) = item.get(&key)
			{
				let primary = boolean(value, "primary")?;
				item.insert(key, Value::Bool(primary));
			}
		}
	}

	Ok(resource)
}

/// Applies one `PATCH` operation.
fn apply(resource: &mut Map<String, Value>, operation: &Value) -> Result<(), Problem> {
	let op = match get(operation, "op").and_then(Value::as_str) {
		Some(op) if op.eq_ignore_ascii_case("add") => Op::Add,

		Some(op) if op.eq_ignore_ascii_case("replace") => Op::Replace,

		Some(op) if op.eq_ignore_ascii_case("remove") => Op::Remove,
		_ => {
			return Err(Problem::invalid_syntax(
				"each operation's op must be add, replace, or remove",
			));
		}
	};

	let value = get(operation, "value").cloned();

	if let Some(path) = get(operation, "path").and_then(Value::as_str) {
		return at_path(resource, op, &read_path(path)?, value);
	}

	if op == Op::Remove {
		return Err(Problem::no_target("a remove needs a path"));
	}

	let Some(Value::Object(values)) = value else {
		return Err(Problem::invalid_value(
			"an operation without a path needs an object as its value",
		));
	};

	for (key, value) in values {
		let schema = [USER_SCHEMA, ENTERPRISE_SCHEMA]
			.into_iter()
			.find(|schema| schema.eq_ignore_ascii_case(&key));

		match (schema, value) {
			// A whole extension, such as the enterprise user's attributes.
			(Some(schema), Value::Object(inner)) => {
				let schema = (schema != USER_SCHEMA).then(|| schema.to_owned());

				for (name, value) in inner {
					let path = Path {
						schema: schema.clone(),
						..read_path(&name)?
					};
					at_path(resource, op, &path, Some(value))?;
				}
			}
			(_, value) => at_path(resource, op, &read_path(&key)?, Some(value))?,
		}
	}

	Ok(())
}

/// What a `PATCH` operation does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
	Add,
	Replace,
	Remove,
}

/// Applies `op` at `path`.
fn at_path(
	resource: &mut Map<String, Value>,
	op: Op,
	path: &Path,
	value: Option<Value>,
) -> Result<(), Problem> {
	let container = match &path.schema {
		None => resource,
		Some(schema) => {
			if op == Op::Remove && key_of(resource, schema).is_none() {
				return Ok(());
			}

			let key = key_or_insert(resource, schema, || Value::Object(Map::new()));

			match resource.get_mut(&key) {
				Some(Value::Object(extension)) => extension,
				_ => {
					return Err(Problem::invalid_path(format!(
						"`{schema}` isn't an extension's attributes"
					)));
				}
			}
		}
	};

	if op == Op::Remove {
		remove(container, path, value.as_ref());

		return Ok(());
	}

	let value = value.ok_or_else(|| Problem::invalid_value("add and replace need a value"))?;

	match (&path.filter, &path.sub) {
		(None, None) => {
			set_attribute(container, op, &path.attribute, value);
			Ok(())
		}
		(None, Some(sub)) => set_sub(container, &path.attribute, sub, value),
		(Some(filter), sub) => {
			set_matching(container, &path.attribute, filter, sub.as_deref(), value)
		}
	}
}

/// Sets an attribute: adding to a multi-valued one appends, and a complex
/// one takes the sub-attributes given.
fn set_attribute(container: &mut Map<String, Value>, op: Op, name: &str, value: Value) {
	let multi = MULTI_VALUED
		.iter()
		.any(|multi| multi.eq_ignore_ascii_case(name));

	let value = match value {
		Value::Array(_) => value,

		value if multi => Value::Array(vec![value]),
		value => value,
	};

	let existing = key_of(container, name).and_then(|key| container.get_mut(&key));

	match (op, existing, value) {
		(Op::Add, Some(Value::Array(items)), Value::Array(added)) => append(items, added),
		(_, Some(Value::Object(object)), Value::Object(values)) => {
			for (key, value) in values {
				put(object, &key, value);
			}
		}
		(_, _, value) => put(container, name, value),
	}
}

/// Appends `added` to a multi-valued attribute's values. One with the same
/// `type` and `value` as a kept one replaces it, and a new primary value
/// makes the others not primary.
fn append(items: &mut Vec<Value>, added: Vec<Value>) {
	for item in added {
		if field_of(&item, "primary").is_some_and(|primary| same(primary, &Value::Bool(true))) {
			for other in items.iter_mut().filter_map(Value::as_object_mut) {
				if let Some(key) = key_of(other, "primary") {
					other.insert(key, Value::Bool(false));
				}
			}
		}

		let twin = items.iter().position(|kept| {
			["type", "value"]
				.iter()
				.all(|sub| match (field_of(kept, sub), field_of(&item, sub)) {
					(Some(kept), Some(new)) => same(kept, new),
					(None, None) => true,
					_ => false,
				})
		});

		match twin {
			Some(index) => items[index] = item,
			None => items.push(item),
		}
	}
}

/// Sets a sub-attribute of a complex attribute, such as `name.givenName`.
fn set_sub(
	container: &mut Map<String, Value>,
	name: &str,
	sub: &str,
	value: Value,
) -> Result<(), Problem> {
	let key = key_or_insert(container, name, || Value::Object(Map::new()));
	let slot = container
		.get_mut(&key)
		.expect("the key was just found or inserted");

	if slot.is_null() {
		*slot = Value::Object(Map::new());
	}

	match slot {
		Value::Object(object) => {
			put(object, sub, value);
			Ok(())
		}
		_ => Err(Problem::invalid_path(format!(
			"`{name}` has no sub-attributes; name one of its values with a filter"
		))),
	}
}

/// Sets the values of a multi-valued attribute that match `filter`, or
/// their `sub`; when none matches, adds one made from the filter, as Entra
/// ID expects of `emails[type eq "work"].value`.
fn set_matching(
	container: &mut Map<String, Value>,
	name: &str,
	filter: &[Equals],
	sub: Option<&str>,
	value: Value,
) -> Result<(), Problem> {
	if sub.is_none() && !value.is_object() {
		return Err(Problem::invalid_value(format!(
			"a value of `{name}` must be an object"
		)));
	}

	let key = key_or_insert(container, name, || Value::Array(Vec::new()));
	let Some(Value::Array(items)) = container.get_mut(&key) else {
		return Err(Problem::invalid_path(format!(
			"`{name}` isn't multi-valued"
		)));
	};
	let mut found = false;

	for item in items.iter_mut().filter(|item| matches(item, filter)) {
		found = true;

		if let Value::Object(object) = item {
			merge(object, sub, value.clone());
		}
	}

	if !found {
		let mut item = Map::new();

		for equals in filter.iter().filter(|equals| is_name(&equals.attribute)) {
			item.insert(equals.attribute.clone(), equals.value.clone());
		}

		merge(&mut item, sub, value);
		items.push(Value::Object(item));
	}

	Ok(())
}

/// Puts `value` in `object`: under `sub`, or, without one, each of its
/// sub-attributes.
fn merge(object: &mut Map<String, Value>, sub: Option<&str>, value: Value) {
	match (sub, value) {
		(Some(sub), value) => put(object, sub, value),
		(None, Value::Object(values)) => {
			for (key, value) in values {
				put(object, &key, value);
			}
		}
		(None, _) => {}
	}
}

/// Removes what `path` names. A value with no filter, such as Entra ID's
/// `members` with `[{"value": "…"}]`, removes only the values it lists.
fn remove(container: &mut Map<String, Value>, path: &Path, value: Option<&Value>) {
	let Some(key) = key_of(container, &path.attribute) else {
		return;
	};

	match (&path.filter, &path.sub, container.get_mut(&key)) {
		(None, None, Some(Value::Array(items))) if value.is_some_and(Value::is_array) => {
			let listed = value.and_then(Value::as_array).cloned().unwrap_or_default();
			items.retain(|item| {
				!listed.iter().any(|listed| match field_of(listed, "value") {
					Some(wanted) => {
						field_of(item, "value").is_some_and(|found| same(found, wanted))
					}
					None => same(item, listed),
				})
			});
		}

		(None, None, _) => {
			container.remove(&key);
		}
		(None, Some(sub), Some(Value::Object(object))) => {
			if let Some(key) = key_of(object, sub) {
				object.remove(&key);
			}
		}
		(Some(filter), None, Some(Value::Array(items))) => {
			items.retain(|item| !matches(item, filter));
		}
		(Some(filter), Some(sub), Some(Value::Array(items))) => {
			for object in items
				.iter_mut()
				.filter(|item| matches(item, filter))
				.filter_map(Value::as_object_mut)
			{
				if let Some(key) = key_of(object, sub) {
					object.remove(&key);
				}
			}
		}
		_ => {}
	}
}

/// Puts `value` under `name`, keeping the spelling of a key already there.
fn put(map: &mut Map<String, Value>, name: &str, value: Value) {
	let key = key_of(map, name).unwrap_or_else(|| name.to_owned());
	map.insert(key, value);
}

/// The key `name` is kept under, after putting `empty` there if it's not.
fn key_or_insert(
	map: &mut Map<String, Value>,
	name: &str,
	empty: impl FnOnce() -> Value,
) -> String {
	if let Some(key) = key_of(map, name) {
		return key;
	}

	map.insert(name.to_owned(), empty());
	name.to_owned()
}

/// `name` in `value`, when it's an object, matched without case.
fn get<'a>(value: &'a Value, name: &str) -> Option<&'a Value> {
	value.as_object().and_then(|map| field(map, name))
}

/// `name` in `map`, matched without case.
fn field<'a>(map: &'a Map<String, Value>, name: &str) -> Option<&'a Value> {
	key_of(map, name).and_then(|key| map.get(&key))
}

/// `name` in `value`, when it's an object, matched without case.
fn field_of<'a>(value: &'a Value, name: &str) -> Option<&'a Value> {
	get(value, name)
}

/// `name` in `map` when it's a string with something in it, trimmed.
fn text(map: &Map<String, Value>, name: &str) -> Option<String> {
	field(map, name)
		.and_then(Value::as_str)
		.map(str::trim)
		.filter(|text| !text.is_empty())
		.map(str::to_owned)
}

/// The user's addresses, in the order to try them.
fn addresses(resource: &Map<String, Value>, user_name: &str) -> Vec<String> {
	let emails = field(resource, "emails")
		.and_then(Value::as_array)
		.map(Vec::as_slice)
		.unwrap_or_default();
	let rank = |email: &Value| {
		let primary =
			field_of(email, "primary").is_some_and(|primary| same(primary, &Value::Bool(true)));
		let work = field_of(email, "type").is_some_and(|kind| same(kind, &Value::from("work")));

		match (primary, work) {
			(true, _) => 0,
			(false, true) => 1,
			(false, false) => 2,
		}
	};
	let mut ranked: Vec<(u8, &str)> = emails
		.iter()
		.filter_map(|email| {
			let address = field_of(email, "value")?.as_str()?.trim();
			(!address.is_empty()).then(|| (rank(email), address))
		})
		.collect();
	ranked.sort_by_key(|(rank, _)| *rank);
	let mut addresses: Vec<String> = Vec::new();

	for address in ranked
		.into_iter()
		.map(|(_, address)| address)
		.chain(user_name.contains('@').then_some(user_name))
	{
		if !addresses
			.iter()
			.any(|kept| kept.eq_ignore_ascii_case(address))
		{
			addresses.push(address.to_owned());
		}
	}

	addresses
}

/// What to call the user: its `displayName`, its formatted name, or its
/// given and family names.
fn name(resource: &Map<String, Value>) -> Option<String> {
	if let Some(name) = text(resource, "displayName") {
		return Some(name);
	}

	let parts = field(resource, "name").and_then(Value::as_object)?;

	if let Some(formatted) = text(parts, "formatted") {
		return Some(formatted);
	}

	let joined = [text(parts, "givenName"), text(parts, "familyName")]
		.into_iter()
		.flatten()
		.collect::<Vec<_>>()
		.join(" ");
	(!joined.is_empty()).then_some(joined)
}

/// Splits an extension's URN from the path inside it. The core user's URN
/// is dropped, as its attributes are kept at the top.
fn split_schema(text: &str) -> (Option<String>, &str) {
	if !starts_with_ignoring_case(text, "urn:") {
		return (None, text);
	}

	let head = &text[..text.find('[').unwrap_or(text.len())];

	match head.rfind(':') {
		Some(colon) => {
			let (schema, rest) = (&text[..colon], &text[colon + 1..]);

			if schema.eq_ignore_ascii_case(USER_SCHEMA) {
				(None, rest)
			} else {
				(Some(schema.to_owned()), rest)
			}
		}
		None => (None, text),
	}
}

/// Where the `]` closing a filter is, past any quoted strings.
fn closing_bracket(text: &str) -> Option<usize> {
	let mut quoted = false;
	let mut escaped = false;

	for (index, character) in text.char_indices() {
		match character {
			_ if escaped => escaped = false,
			'\\' if quoted => escaped = true,
			'"' => quoted = !quoted,
			']' if !quoted => return Some(index),
			_ => {}
		}
	}

	None
}

/// Whether `text` is an attribute's name.
fn is_name(text: &str) -> bool {
	!text.is_empty()
		&& text.chars().all(|character| {
			character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '$')
		})
}

/// Whether `text` is an attribute's path in a filter, such as `userName`,
/// `emails.value`, or one behind its schema's URN.
fn is_attribute_path(text: &str) -> bool {
	let (_, rest) = split_schema(text);
	!rest.is_empty() && rest.split('.').all(is_name)
}

fn starts_with_ignoring_case(text: &str, prefix: &str) -> bool {
	text.get(..prefix.len())
		.is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

/// The words of a filter, and its values.
struct Words<'a> {
	rest: &'a str,
}

impl<'a> Words<'a> {
	/// The next word, up to a space.
	fn word(&mut self) -> Option<&'a str> {
		self.rest = self.rest.trim_start();

		if self.rest.is_empty() {
			return None;
		}

		let end = self
			.rest
			.find(char::is_whitespace)
			.unwrap_or(self.rest.len());
		let (word, rest) = self.rest.split_at(end);
		self.rest = rest;
		Some(word)
	}

	/// The next value: a quoted JSON string, `true`, `false`, `null`, or a
	/// number.
	fn value(&mut self) -> Result<Value, Problem> {
		self.rest = self.rest.trim_start();

		if self.rest.starts_with('"') {
			let close = closing_quote(self.rest)
				.ok_or_else(|| Problem::invalid_filter("a string in the filter isn't closed"))?;
			let (quoted, rest) = self.rest.split_at(close + 1);
			self.rest = rest;

			return serde_json::from_str::<String>(quoted)
				.map(Value::from)
				.map_err(|_| Problem::invalid_filter("a string in the filter isn't valid"));
		}

		let word = self
			.word()
			.ok_or_else(|| Problem::invalid_filter("a comparison needs a value"))?;

		match word {
			"true" => Ok(Value::Bool(true)),
			"false" => Ok(Value::Bool(false)),
			"null" => Ok(Value::Null),
			_ => serde_json::from_str::<serde_json::Number>(word)
				.map(Value::Number)
				.map_err(|_| {
					Problem::invalid_filter(format!("`{word}` isn't a value: quote strings"))
				}),
		}
	}
}

/// Where the `"` closing the string `text` starts with is.
fn closing_quote(text: &str) -> Option<usize> {
	let mut escaped = false;

	for (index, character) in text.char_indices().skip(1) {
		match character {
			_ if escaped => escaped = false,
			'\\' => escaped = true,
			'"' => return Some(index),
			_ => {}
		}
	}

	None
}

#[cfg(test)]
mod tests {
	use serde_json::json;

	use super::*;

	fn patched(resource: Value, operations: Value) -> Result<Value, Problem> {
		let Value::Object(mut resource) = resource else {
			panic!("a resource is an object");
		};
		let mut body = Map::new();
		body.insert("schemas".into(), json!([PATCH_SCHEMA]));
		body.insert("Operations".into(), operations);
		patch(&mut resource, Value::Object(body).to_string().as_bytes())?;
		Ok(Value::Object(resource))
	}

	fn okta_user() -> Value {
		json!({
			"userName": "ada@acme.com",
			"name": { "givenName": "Ada", "familyName": "Lovelace" },
			"emails": [{ "primary": true, "value": "ada@acme.com", "type": "work" }],
			"active": true,
		})
	}

	#[test]
	fn filters_are_eq_joined_by_and() {
		assert_eq!(
			read_filter(r#"userName eq "ada@acme.com""#).unwrap(),
			vec![Equals {
				attribute: "userName".into(),
				value: json!("ada@acme.com"),
			}]
		);
		assert_eq!(
			read_filter(r#"externalId EQ "a \"b\" c" and active eq true"#).unwrap(),
			vec![
				Equals {
					attribute: "externalId".into(),
					value: json!("a \"b\" c"),
				},
				Equals {
					attribute: "active".into(),
					value: json!(true),
				},
			]
		);
		// Entra ID's connection test asks for a random GUID.
		assert_eq!(
			read_filter(r#"userName eq "5c6f3b6e-6b0e-4f5e-9a0e-2f6d2c5f1b3a""#)
				.unwrap()
				.len(),
			1
		);

		for refused in [
			"",
			r#"userName co "ada""#,
			r#"userName eq "ada" or userName eq "bob""#,
			r"userName eq ada",
			r#"userName eq "ada"#,
			r#"(userName eq "ada")"#,
			r"userName pr",
		] {
			let problem = read_filter(refused).expect_err(refused);
			assert_eq!(problem.scim_type, Some("invalidFilter"), "{refused}");
		}
	}

	#[test]
	fn paths_name_attributes_values_and_extensions() {
		assert_eq!(
			read_path("name.familyName").unwrap(),
			Path {
				schema: None,
				attribute: "name".into(),
				filter: None,
				sub: Some("familyName".into()),
			}
		);
		assert_eq!(
			read_path(r#"emails[type eq "work"].value"#).unwrap(),
			Path {
				schema: None,
				attribute: "emails".into(),
				filter: Some(vec![Equals {
					attribute: "type".into(),
					value: json!("work"),
				}]),
				sub: Some("value".into()),
			}
		);
		assert_eq!(
			read_path("urn:ietf:params:scim:schemas:extension:enterprise:2.0:User:department")
				.unwrap(),
			Path {
				schema: Some(ENTERPRISE_SCHEMA.into()),
				attribute: "department".into(),
				filter: None,
				sub: None,
			}
		);
		assert_eq!(
			read_path("urn:ietf:params:scim:schemas:core:2.0:User:userName").unwrap(),
			Path {
				schema: None,
				attribute: "userName".into(),
				filter: None,
				sub: None,
			}
		);
		assert_eq!(
			read_path(r#"emails[value eq "a]b@acme.com"]"#)
				.unwrap()
				.filter
				.unwrap()[0]
				.value,
			json!("a]b@acme.com")
		);

		for refused in [
			"",
			"name.",
			"emails[type eq \"work\"",
			"emails]",
			"a b",
			"name..x",
		] {
			assert!(read_path(refused).is_err(), "{refused}");
		}
	}

	#[test]
	fn okta_deactivates_with_a_value_and_no_path() {
		let user = patched(
			okta_user(),
			json!([{ "op": "replace", "value": { "active": false } }]),
		)
		.unwrap();
		assert_eq!(user["active"], json!(false));
		assert_eq!(user["userName"], json!("ada@acme.com"));
	}

	#[test]
	fn entra_id_sends_capitalised_ops_and_strings_for_booleans() {
		let user = patched(
			okta_user(),
			json!([
				{ "op": "Replace", "path": "active", "value": "False" },
				{ "op": "Replace", "path": "name.familyName", "value": "Byron" },
				{ "op": "Add", "value": { "displayName": "Ada Byron", "name.givenName": "Augusta" } },
			]),
		)
		.unwrap();
		assert_eq!(user["active"], json!(false));
		assert_eq!(
			user["name"],
			json!({ "givenName": "Augusta", "familyName": "Byron" })
		);
		assert_eq!(user["displayName"], json!("Ada Byron"));

		let problem = patched(
			okta_user(),
			json!([{ "op": "Replace", "path": "active", "value": "maybe" }]),
		)
		.unwrap_err();
		assert_eq!(problem.scim_type, Some("invalidValue"));
	}

	#[test]
	fn a_filtered_path_changes_or_adds_the_value() {
		let user = patched(
			okta_user(),
			json!([
				{ "op": "Replace", "path": "emails[type eq \"work\"].value", "value": "ada.l@acme.com" },
				{ "op": "Add", "path": "emails[type eq \"home\"].value", "value": "ada@example.com" },
			]),
		)
		.unwrap();
		assert_eq!(
			user["emails"],
			json!([
				{ "primary": true, "value": "ada.l@acme.com", "type": "work" },
				{ "type": "home", "value": "ada@example.com" },
			])
		);

		let user = patched(
			user,
			json!([{ "op": "Remove", "path": "emails[type eq \"home\"]" }]),
		)
		.unwrap();
		assert_eq!(user["emails"].as_array().unwrap().len(), 1);
	}

	#[test]
	fn adding_to_a_multi_valued_attribute_appends() {
		let user = patched(
			okta_user(),
			json!([{
				"op": "add",
				"path": "emails",
				"value": [{ "value": "ada@lab.acme.com", "type": "other", "primary": "True" }],
			}]),
		)
		.unwrap();
		assert_eq!(
			user["emails"],
			json!([
				{ "primary": false, "value": "ada@acme.com", "type": "work" },
				{ "value": "ada@lab.acme.com", "type": "other", "primary": true },
			])
		);

		// The same type and value replaces the one kept.
		let user = patched(
			user,
			json!([{ "op": "add", "path": "emails", "value": { "value": "ADA@lab.acme.com", "type": "other", "display": "Lab" } }]),
		)
		.unwrap();
		assert_eq!(user["emails"].as_array().unwrap().len(), 2);
		assert_eq!(user["emails"][1]["display"], json!("Lab"));
	}

	#[test]
	fn extensions_take_paths_and_whole_objects() {
		let user = patched(
			okta_user(),
			json!([
				{ "op": "Add", "path": "urn:ietf:params:scim:schemas:extension:enterprise:2.0:User:department", "value": "Engines" },
				{ "op": "Add", "value": { "urn:ietf:params:scim:schemas:extension:enterprise:2.0:User:employeeNumber": "42" } },
				{ "op": "replace", "value": { ENTERPRISE_SCHEMA: { "costCenter": "R&D" } } },
			]),
		)
		.unwrap();
		assert_eq!(
			user[ENTERPRISE_SCHEMA],
			json!({ "department": "Engines", "employeeNumber": "42", "costCenter": "R&D" })
		);

		let rendered = render("1", user.as_object().unwrap(), json!({}));
		assert_eq!(rendered["schemas"], json!([USER_SCHEMA, ENTERPRISE_SCHEMA]));

		let user = patched(
			user,
			json!([{ "op": "remove", "path": "urn:ietf:params:scim:schemas:extension:enterprise:2.0:User:department" }]),
		)
		.unwrap();
		assert_eq!(
			user[ENTERPRISE_SCHEMA],
			json!({ "employeeNumber": "42", "costCenter": "R&D" })
		);
	}

	#[test]
	fn removing_listed_values_keeps_the_rest() {
		let group = json!({
			"userName": "unused",
			"members": [{ "value": "a" }, { "value": "b" }, { "value": "c" }],
		});
		let group = patched(
			group,
			json!([{ "op": "Remove", "path": "members", "value": [{ "value": "b" }] }]),
		)
		.unwrap();
		assert_eq!(
			group["members"],
			json!([{ "value": "a" }, { "value": "c" }])
		);

		let group = patched(group, json!([{ "op": "Remove", "path": "members" }])).unwrap();
		assert!(group.get("members").is_none());
	}

	#[test]
	fn a_failed_operation_changes_nothing() {
		let Value::Object(mut user) = okta_user() else {
			unreachable!();
		};
		let before = user.clone();
		let body = json!({ "Operations": [
			{ "op": "replace", "path": "displayName", "value": "Ada" },
			{ "op": "remove" },
		] });
		let problem = patch(&mut user, body.to_string().as_bytes()).unwrap_err();
		assert_eq!(problem.scim_type, Some("noTarget"));
		assert_eq!(user, before);

		for body in [
			json!({}),
			json!({ "Operations": [{ "op": "move", "path": "active" }] }),
			json!({ "Operations": [{ "op": "add", "value": "x" }] }),
			json!({ "Operations": [{ "op": "add", "path": "name.familyName" }] }),
		] {
			assert!(
				patch(&mut user, body.to_string().as_bytes()).is_err(),
				"{body}"
			);
		}

		assert_eq!(user, before);
	}

	#[test]
	fn users_are_kept_without_the_servers_attributes_or_a_password() {
		let user = read_user(
			json!({
				"schemas": [USER_SCHEMA],
				"id": "not theirs to choose",
				"meta": { "resourceType": "User" },
				"password": "hunter2",
				"userName": " ada@acme.com ",
				"active": "true",
			})
			.to_string()
			.as_bytes(),
		)
		.unwrap();
		assert_eq!(
			Value::Object(user.clone()),
			json!({ "userName": " ada@acme.com ", "active": true })
		);
		assert_eq!(fields(&user).unwrap().user_name, "ada@acme.com");
		assert!(read_user(b"[]").is_err());
		assert!(read_user(b"{").is_err());
	}

	#[test]
	fn fields_order_addresses_primary_then_work() {
		let user = json!({
			"userName": "ada.lovelace@acme.com",
			"externalId": "00u1",
			"name": { "givenName": "Ada", "familyName": "Lovelace" },
			"emails": [
				{ "value": "ada@example.com", "type": "home" },
				{ "value": "ada@acme.com", "type": "work" },
				{ "value": "ada@lab.acme.com", "primary": true },
				{ "value": "ADA@acme.com", "type": "other" },
			],
		});
		let read = fields(user.as_object().unwrap()).unwrap();
		assert_eq!(
			read,
			Fields {
				user_name: "ada.lovelace@acme.com".into(),
				external_id: Some("00u1".into()),
				active: true,
				addresses: vec![
					"ada@lab.acme.com".into(),
					"ada@acme.com".into(),
					"ada@example.com".into(),
					"ada.lovelace@acme.com".into(),
				],
				name: Some("Ada Lovelace".into()),
			}
		);

		for refused in [
			json!({}),
			json!({ "userName": "  " }),
			json!({ "userName": "a".repeat(257) }),
			json!({ "userName": "ada", "active": "yes" }),
			json!({ "userName": "ada", "externalId": "x".repeat(513) }),
		] {
			assert!(fields(refused.as_object().unwrap()).is_err(), "{refused}");
		}
	}

	#[test]
	fn errors_say_their_status_as_a_string() {
		assert_eq!(
			Problem::uniqueness("taken").body(),
			json!({
				"schemas": [ERROR_SCHEMA],
				"status": "409",
				"scimType": "uniqueness",
				"detail": "taken",
			})
		);
	}
}
