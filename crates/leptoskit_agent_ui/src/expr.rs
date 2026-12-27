//! Formulas: the small, pure expression language inside `{…}`.
//!
//! A formula reads variables and calls built-in functions. It cannot loop,
//! define functions, or reach anything outside the document, and every
//! evaluation runs on a fixed amount of fuel, so a formula the agent writes
//! always finishes quickly.

use std::fmt;

use crate::currency::Currency;
use crate::value::Value;
use crate::value::format_number;
use crate::value::group_thousands;

use crate::dates;

/// The longest formula, in bytes.
const MAX_SOURCE: usize = 2048;
/// How deeply a formula may nest.
const MAX_DEPTH: u32 = 32;

/// A parsed formula.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Expr {
	Literal(Value),
	Variable(String),
	List(Vec<Self>),
	Record(Vec<(String, Self)>),
	Unary(UnaryOp, Box<Self>),
	Binary(BinaryOp, Box<Self>, Box<Self>),
	And(Box<Self>, Box<Self>),
	Or(Box<Self>, Box<Self>),
	Conditional(Box<Self>, Box<Self>, Box<Self>),
	Field(Box<Self>, String),
	Index(Box<Self>, Box<Self>),
	Call(String, Vec<Self>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnaryOp {
	Negate,
	Not,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BinaryOp {
	Add,
	Subtract,
	Multiply,
	Divide,
	Remainder,
	Equal,
	NotEqual,
	Less,
	LessEqual,
	Greater,
	GreaterEqual,
}

/// Why a formula failed to parse or evaluate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormulaError(pub(crate) String);

impl fmt::Display for FormulaError {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str(&self.0)
	}
}

impl std::error::Error for FormulaError {}

fn error<T>(message: impl Into<String>) -> Result<T, FormulaError> {
	Err(FormulaError(message.into()))
}

impl Expr {
	/// Parses `source`.
	pub(crate) fn parse(source: &str) -> Result<Self, FormulaError> {
		if source.len() > MAX_SOURCE {
			return error(format!("a formula is limited to {MAX_SOURCE} bytes"));
		}

		let tokens = tokenize(source)?;
		let mut parser = Parser {
			tokens,
			position: 0,
			depth: 0,
		};
		let expr = parser.expression()?;

		match parser.peek() {
			None => Ok(expr),
			Some(token) => error(format!("unexpected `{token}`")),
		}
	}

	/// Whether the formula reads no variables, so its value never changes.
	#[cfg(test)]
	pub(crate) fn is_constant(&self) -> bool {
		self.is_fixed(&|_| false)
	}

	/// Whether every variable the formula reads is one `fixed` knows, such as
	/// the item an `<Each>` is on, so its value cannot change on its own.
	pub(crate) fn is_fixed(&self, fixed: &dyn Fn(&str) -> bool) -> bool {
		let mut all = true;
		self.visit(&mut |expr| {
			if let Self::Variable(name) = expr {
				all &= fixed(name);
			}
		});
		all
	}

	/// Calls `see` with this formula and every formula inside it.
	pub(crate) fn visit(&self, see: &mut dyn FnMut(&Self)) {
		see(self);

		match self {
			Self::Literal(_) | Self::Variable(_) => {}
			Self::List(items) | Self::Call(_, items) => {
				for item in items {
					item.visit(see);
				}
			}
			Self::Record(fields) => {
				for (_, field) in fields {
					field.visit(see);
				}
			}
			Self::Unary(_, inner) | Self::Field(inner, _) => inner.visit(see),
			Self::Binary(_, left, right)
			| Self::And(left, right)
			| Self::Or(left, right)
			| Self::Index(left, right) => {
				left.visit(see);
				right.visit(see);
			}
			Self::Conditional(condition, then, otherwise) => {
				condition.visit(see);
				then.visit(see);
				otherwise.visit(see);
			}
		}
	}

	/// The value of a formula that is nothing but a literal.
	pub(crate) const fn as_literal(&self) -> Option<&Value> {
		match self {
			Self::Literal(value) => Some(value),
			_ => None,
		}
	}

	/// The variable this formula names, when it is nothing but a name.
	pub(crate) fn as_variable(&self) -> Option<&str> {
		match self {
			Self::Variable(name) => Some(name),
			_ => None,
		}
	}
}

// --- Tokens ---------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Token {
	Number(f64),
	Text(String),
	Name(String),
	Symbol(&'static str),
}

impl fmt::Display for Token {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Number(number) => write!(formatter, "{number}"),
			Self::Text(text) => write!(formatter, "{text:?}"),
			Self::Name(name) => formatter.write_str(name),
			Self::Symbol(symbol) => formatter.write_str(symbol),
		}
	}
}

/// Symbols, longest first so `<=` wins over `<`.
const SYMBOLS: [&str; 24] = [
	"==", "!=", "<=", ">=", "&&", "||", "+", "-", "*", "/", "%", "<", ">", "!", "?", ":", "(", ")",
	"[", "]", "{", "}", ",", ".",
];

fn tokenize(source: &str) -> Result<Vec<Token>, FormulaError> {
	let mut tokens = Vec::new();
	let mut rest = source;

	while let Some(character) = rest.chars().next() {
		if character.is_whitespace() {
			rest = &rest[character.len_utf8()..];
		} else if character.is_ascii_digit()
			|| (character == '.' && rest[1..].starts_with(|next: char| next.is_ascii_digit()))
		{
			let end = rest
				.find(|next: char| !(next.is_ascii_digit() || next == '.' || next == '_'))
				.unwrap_or(rest.len());
			let digits = rest[..end].replace('_', "");
			let number = digits
				.parse()
				.map_err(|_| FormulaError(format!("`{}` is not a number", &rest[..end])))?;

			tokens.push(Token::Number(number));
			rest = &rest[end..];
		} else if character == '"' || character == '\'' {
			let (text, remaining) = string(rest, character)?;
			tokens.push(Token::Text(text));
			rest = remaining;
		} else if character.is_alphabetic() || character == '_' {
			let end = rest
				.find(|next: char| !(next.is_alphanumeric() || next == '_'))
				.unwrap_or(rest.len());

			tokens.push(Token::Name(rest[..end].to_owned()));
			rest = &rest[end..];
		} else if let Some(symbol) = SYMBOLS.iter().find(|symbol| rest.starts_with(**symbol)) {
			tokens.push(Token::Symbol(symbol));
			rest = &rest[symbol.len()..];
		} else {
			return error(format!("unexpected character `{character}`"));
		}
	}

	Ok(tokens)
}

/// Reads a quoted string at the start of `source`, returning its text and
/// what follows it.
fn string(source: &str, quote: char) -> Result<(String, &str), FormulaError> {
	let mut text = String::new();
	let mut characters = source.char_indices().skip(1);

	while let Some((index, character)) = characters.next() {
		if character == quote {
			return Ok((text, &source[index + character.len_utf8()..]));
		}

		if character == '\\' {
			match characters.next() {
				Some((_, 'n')) => text.push('\n'),
				Some((_, escaped)) => text.push(escaped),
				None => break,
			}
		} else {
			text.push(character);
		}
	}

	error("text is missing its closing quote")
}

// --- Parser ---------------------------------------------------------------

struct Parser {
	tokens: Vec<Token>,
	position: usize,
	depth: u32,
}

impl Parser {
	fn peek(&self) -> Option<&Token> {
		self.tokens.get(self.position)
	}

	fn next(&mut self) -> Option<Token> {
		let token = self.tokens.get(self.position).cloned();
		self.position += 1;
		token
	}

	fn eat(&mut self, symbol: &str) -> bool {
		if matches!(self.peek(), Some(Token::Symbol(found)) if *found == symbol) {
			self.position += 1;
			true
		} else {
			false
		}
	}

	fn expect(&mut self, symbol: &str) -> Result<(), FormulaError> {
		if self.eat(symbol) {
			Ok(())
		} else {
			match self.peek() {
				Some(token) => error(format!("expected `{symbol}`, found `{token}`")),
				None => error(format!("expected `{symbol}` at the end")),
			}
		}
	}

	fn nested<T>(
		&mut self,
		parse: impl FnOnce(&mut Self) -> Result<T, FormulaError>,
	) -> Result<T, FormulaError> {
		self.depth += 1;

		if self.depth > MAX_DEPTH {
			return error("the formula nests too deeply");
		}

		let result = parse(self);
		self.depth -= 1;
		result
	}

	fn expression(&mut self) -> Result<Expr, FormulaError> {
		self.nested(|parser| {
			let condition = parser.or()?;
			if !parser.eat("?") {
				return Ok(condition);
			}

			let then = parser.expression()?;
			parser.expect(":")?;
			let otherwise = parser.expression()?;
			Ok(Expr::Conditional(
				Box::new(condition),
				Box::new(then),
				Box::new(otherwise),
			))
		})
	}

	fn or(&mut self) -> Result<Expr, FormulaError> {
		let mut left = self.and()?;

		while self.eat("||") {
			left = Expr::Or(Box::new(left), Box::new(self.and()?));
		}

		Ok(left)
	}

	fn and(&mut self) -> Result<Expr, FormulaError> {
		let mut left = self.binary(0)?;

		while self.eat("&&") {
			left = Expr::And(Box::new(left), Box::new(self.binary(0)?));
		}

		Ok(left)
	}

	/// Binary operators by precedence level: equality, comparison, sums, and
	/// products.
	fn binary(&mut self, level: usize) -> Result<Expr, FormulaError> {
		const LEVELS: [&[(&str, BinaryOp)]; 4] = [
			&[("==", BinaryOp::Equal), ("!=", BinaryOp::NotEqual)],
			&[
				("<=", BinaryOp::LessEqual),
				(">=", BinaryOp::GreaterEqual),
				("<", BinaryOp::Less),
				(">", BinaryOp::Greater),
			],
			&[("+", BinaryOp::Add), ("-", BinaryOp::Subtract)],
			&[
				("*", BinaryOp::Multiply),
				("/", BinaryOp::Divide),
				("%", BinaryOp::Remainder),
			],
		];

		let Some(operators) = LEVELS.get(level) else {
			return self.unary();
		};

		let mut left = self.binary(level + 1)?;

		'operators: loop {
			for (symbol, op) in *operators {
				if self.eat(symbol) {
					let right = self.binary(level + 1)?;
					left = Expr::Binary(*op, Box::new(left), Box::new(right));
					continue 'operators;
				}
			}

			return Ok(left);
		}
	}

	fn unary(&mut self) -> Result<Expr, FormulaError> {
		if self.eat("-") {
			return self
				.nested(|parser| Ok(Expr::Unary(UnaryOp::Negate, Box::new(parser.unary()?))));
		}

		if self.eat("!") {
			return self.nested(|parser| Ok(Expr::Unary(UnaryOp::Not, Box::new(parser.unary()?))));
		}

		self.postfix()
	}

	fn postfix(&mut self) -> Result<Expr, FormulaError> {
		let mut expr = self.primary()?;

		loop {
			if self.eat(".") {
				match self.next() {
					Some(Token::Name(field)) => expr = Expr::Field(Box::new(expr), field),
					_ => return error("expected a field name after `.`"),
				}
			} else if self.eat("[") {
				let index = self.expression()?;
				self.expect("]")?;
				expr = Expr::Index(Box::new(expr), Box::new(index));
			} else {
				return Ok(expr);
			}
		}
	}

	fn primary(&mut self) -> Result<Expr, FormulaError> {
		match self.next() {
			Some(Token::Number(number)) => Ok(Expr::Literal(Value::Number(number))),
			Some(Token::Text(text)) => Ok(Expr::Literal(Value::Text(text))),
			Some(Token::Name(name)) => self.name(name),
			Some(Token::Symbol("(")) => {
				let expr = self.expression()?;
				self.expect(")")?;
				Ok(expr)
			}
			Some(Token::Symbol("[")) => Ok(Expr::List(self.items("]")?)),
			Some(Token::Symbol("{")) => self.record(),
			Some(token) => error(format!("unexpected `{token}`")),
			None => error("the formula ends too early"),
		}
	}

	fn name(&mut self, name: String) -> Result<Expr, FormulaError> {
		match name.as_str() {
			"true" => return Ok(Expr::Literal(Value::Bool(true))),
			"false" => return Ok(Expr::Literal(Value::Bool(false))),
			"null" => return Ok(Expr::Literal(Value::Null)),
			_ => {}
		}

		if !self.eat("(") {
			return Ok(Expr::Variable(name));
		}

		if !FUNCTIONS.iter().any(|function| function.name == name) {
			return error(format!("there is no function `{name}`"));
		}

		Ok(Expr::Call(name, self.items(")")?))
	}

	/// A record's fields up to its closing brace: `{from: rent, amount: 20}`.
	/// A field written alone, `{amount}`, takes the variable of its name.
	fn record(&mut self) -> Result<Expr, FormulaError> {
		let mut fields: Vec<(String, Expr)> = Vec::new();

		while !self.eat("}") {
			let (name, bare) = match self.next() {
				Some(Token::Name(name)) => (name, true),
				Some(Token::Text(name)) => (name, false),
				Some(token) => return error(format!("expected a field name, found `{token}`")),
				None => return error("expected `}` at the end"),
			};

			let value = if self.eat(":") {
				self.expression()?
			} else if bare {
				Expr::Variable(name.clone())
			} else {
				return error(format!("the field {name:?} needs a value after `:`"));
			};

			if fields.iter().any(|(field, _)| *field == name) {
				return error(format!("the field `{name}` is written twice"));
			}

			fields.push((name, value));

			if !self.eat(",") {
				self.expect("}")?;
				break;
			}
		}

		Ok(Expr::Record(fields))
	}

	/// Comma-separated expressions up to `close`, which may follow a trailing
	/// comma.
	fn items(&mut self, close: &str) -> Result<Vec<Expr>, FormulaError> {
		let mut items = Vec::new();

		while !self.eat(close) {
			items.push(self.expression()?);

			if !self.eat(",") {
				self.expect(close)?;
				break;
			}
		}

		Ok(items)
	}
}

// --- Evaluation -----------------------------------------------------------

/// Where a formula's variables come from.
pub(crate) trait Scope {
	/// The value of `name`, or `None` when nothing by that name exists.
	fn variable(&self, name: &str, budget: &mut Budget) -> Result<Option<Value>, FormulaError>;
}

/// The work one evaluation may do, so every formula finishes quickly.
#[derive(Debug)]
pub(crate) struct Budget {
	fuel: usize,
	max_list: usize,
	/// How many more bytes of values this evaluation may still build.
	max_bytes: usize,
	/// How many derived variables are being evaluated inside one another.
	pub(crate) depth: u32,
	/// How `money()` writes an amount.
	currency: Option<Currency>,
}

impl Budget {
	pub(crate) const fn new(fuel: usize, max_list: usize, max_bytes: usize) -> Self {
		Self {
			fuel,
			max_list,
			max_bytes,
			depth: 0,
			currency: None,
		}
	}

	/// Writes `money()` amounts in the application's currency.
	pub(crate) fn in_currency(mut self, currency: Option<&Currency>) -> Self {
		self.currency = currency.cloned();
		self
	}

	fn spend(&mut self, amount: usize) -> Result<(), FormulaError> {
		match self.fuel.checked_sub(amount.max(1)) {
			Some(left) => {
				self.fuel = left;
				Ok(())
			}
			None => error("the formula does too much work"),
		}
	}

	/// Sets aside the bytes the next value will occupy, before it is built.
	fn reserve_bytes(&mut self, bytes: usize) -> Result<(), FormulaError> {
		match self.max_bytes.checked_sub(bytes) {
			Some(left) => {
				self.max_bytes = left;
				Ok(())
			}
			None => error("the formula produces a value that is too large"),
		}
	}

	fn list(&mut self, items: Vec<Value>) -> Result<Value, FormulaError> {
		if items.len() > self.max_list {
			return error(format!("a list is limited to {} items", self.max_list));
		}

		self.spend(items.len())?;
		Ok(Value::List(items))
	}
}

impl Expr {
	/// The formula's value in `scope`.
	pub(crate) fn eval(
		&self,
		scope: &dyn Scope,
		budget: &mut Budget,
	) -> Result<Value, FormulaError> {
		budget.spend(1)?;

		match self {
			Self::Literal(value) => Ok(value.clone()),

			Self::Variable(name) => match scope.variable(name, budget)? {
				Some(value) => Ok(value),
				None => error(format!("there is no variable `{name}`")),
			},

			Self::List(items) => {
				budget.reserve_bytes(items.len() * 8 + 8)?;
				let values = items
					.iter()
					.map(|item| item.eval(scope, budget))
					.collect::<Result<Vec<_>, _>>()?;
				budget.list(values)
			}
			Self::Record(fields) => {
				budget.reserve_bytes(
					fields.iter().map(|(name, _)| name.len() + 8).sum::<usize>() + 8,
				)?;
				let fields = fields
					.iter()
					.map(|(name, field)| Ok((name.clone(), field.eval(scope, budget)?)))
					.collect::<Result<_, _>>()?;
				Ok(Value::Record(fields))
			}
			Self::Unary(op, inner) => unary(*op, &inner.eval(scope, budget)?),
			Self::Binary(op, left, right) => {
				let left = left.eval(scope, budget)?;
				let right = right.eval(scope, budget)?;
				binary(*op, &left, &right, budget)
			}
			Self::And(left, right) => {
				let left = left.eval(scope, budget)?;
				if left.truthy() {
					right.eval(scope, budget)
				} else {
					Ok(left)
				}
			}
			Self::Or(left, right) => {
				let left = left.eval(scope, budget)?;
				if left.truthy() {
					Ok(left)
				} else {
					right.eval(scope, budget)
				}
			}
			Self::Conditional(condition, then, otherwise) => {
				if condition.eval(scope, budget)?.truthy() {
					then.eval(scope, budget)
				} else {
					otherwise.eval(scope, budget)
				}
			}

			Self::Field(inner, field) => match inner.eval(scope, budget)? {
				Value::Record(mut fields) => Ok(fields.remove(field).unwrap_or_default()),

				Value::List(items) if field == "length" => Ok(Value::Number(items.len() as f64)),

				// Nothing has nothing in it: a list with no rows yet, or a
				// choice nobody has made.
				Value::Null => Ok(Value::Null),

				other => error(format!("a {} has no field `{field}`", other.kind())),
			},

			Self::Index(inner, index) => {
				let inner = inner.eval(scope, budget)?;
				let index = index.eval(scope, budget)?;
				get(&inner, &index)
			}
			Self::Call(name, arguments) => {
				let arguments = arguments
					.iter()
					.map(|argument| argument.eval(scope, budget))
					.collect::<Result<Vec<_>, _>>()?;
				call(name, arguments, budget)
			}
		}
	}
}

fn number(value: &Value, what: &str) -> Result<f64, FormulaError> {
	value
		.as_number()
		.ok_or_else(|| FormulaError(format!("{what} needs a number, not {}", describe(value))))
}

fn describe(value: &Value) -> String {
	match value {
		Value::Text(text) => format!("the text {text:?}"),
		Value::Null => "nothing".to_owned(),
		other => format!("a {}", other.kind()),
	}
}

fn unary(op: UnaryOp, value: &Value) -> Result<Value, FormulaError> {
	match op {
		UnaryOp::Not => Ok(Value::Bool(!value.truthy())),

		UnaryOp::Negate => match value {
			Value::List(items) => items
				.iter()
				.map(|item| unary(op, item))
				.collect::<Result<Vec<_>, _>>()
				.map(Value::List),
			other => Ok(Value::Number(-number(other, "`-`")?)),
		},
	}
}

fn binary(
	op: BinaryOp,
	left: &Value,
	right: &Value,
	budget: &mut Budget,
) -> Result<Value, FormulaError> {
	match op {
		BinaryOp::Equal => return Ok(Value::Bool(equal(left, right))),
		BinaryOp::NotEqual => return Ok(Value::Bool(!equal(left, right))),
		_ => {}
	}

	// Lists combine item by item, and with a single value as every item:
	// `[1, 2] * 12` is `[12, 24]`.
	match (left, right) {
		(Value::List(lefts), Value::List(rights)) => {
			if lefts.len() != rights.len() {
				return error(format!(
					"cannot combine lists of {} and {} items",
					lefts.len(),
					rights.len()
				));
			}

			let items = lefts
				.iter()
				.zip(rights)
				.map(|(left, right)| binary(op, left, right, budget))
				.collect::<Result<Vec<_>, _>>()?;
			return budget.list(items);
		}
		(Value::List(lefts), single) => {
			let items = lefts
				.iter()
				.map(|left| binary(op, left, single, budget))
				.collect::<Result<Vec<_>, _>>()?;
			return budget.list(items);
		}
		(single, Value::List(rights)) => {
			let items = rights
				.iter()
				.map(|right| binary(op, single, right, budget))
				.collect::<Result<Vec<_>, _>>()?;
			return budget.list(items);
		}
		_ => {}
	}

	if op == BinaryOp::Add
		&& (matches!(left, Value::Text(_)) || matches!(right, Value::Text(_)))
		&& (left.as_number().is_none() || right.as_number().is_none())
	{
		budget.reserve_bytes(left.weight() + right.weight())?;
		let joined = format!("{left}{right}");
		budget.spend(joined.len() / 64)?;

		return Ok(Value::Text(joined));
	}

	let compares = matches!(
		op,
		BinaryOp::Less | BinaryOp::LessEqual | BinaryOp::Greater | BinaryOp::GreaterEqual
	);

	// Nothing is neither below nor above a number, as in `where`.
	if compares && (matches!(left, Value::Null) || matches!(right, Value::Null)) {
		return Ok(Value::Bool(false));
	}

	let symbol = match op {
		BinaryOp::Add => "`+`",
		BinaryOp::Subtract => "`-`",
		BinaryOp::Multiply => "`*`",
		BinaryOp::Divide => "`/`",
		BinaryOp::Remainder => "`%`",
		_ => "a comparison",
	};

	let a = number(left, symbol)?;
	let b = number(right, symbol)?;

	Ok(match op {
		BinaryOp::Add => Value::Number(a + b),
		BinaryOp::Subtract => Value::Number(a - b),
		BinaryOp::Multiply => Value::Number(a * b),
		// Dividing by zero gives nothing rather than infinity, so a total that
		// is still zero shows as empty rather than as a broken number.
		BinaryOp::Divide | BinaryOp::Remainder if b == 0.0 => Value::Null,
		BinaryOp::Divide => Value::Number(a / b),
		BinaryOp::Remainder => Value::Number(a % b),
		BinaryOp::Less => Value::Bool(a < b),
		BinaryOp::LessEqual => Value::Bool(a <= b),
		BinaryOp::Greater => Value::Bool(a > b),
		BinaryOp::GreaterEqual => Value::Bool(a >= b),
		BinaryOp::Equal | BinaryOp::NotEqual => unreachable!("handled above"),
	})
}

/// Equality that treats `"5"` and `5` as different but `1800` and `1800.0` as
/// the same.
fn equal(left: &Value, right: &Value) -> bool {
	match (left, right) {
		(Value::Number(a), Value::Number(b)) => (a - b).abs() < f64::EPSILON,
		_ => left == right,
	}
}

fn get(container: &Value, index: &Value) -> Result<Value, FormulaError> {
	match (container, index) {
		(Value::List(items), index) => {
			let position = number(index, "a list index")?;
			if position < 0.0 || position.fract() != 0.0 {
				return Ok(Value::Null);
			}

			Ok(items.get(position as usize).cloned().unwrap_or_default())
		}
		(Value::Record(fields), Value::Text(key)) => {
			Ok(fields.get(key).cloned().unwrap_or_default())
		}
		(Value::Null, _) => Ok(Value::Null),
		(other, _) => error(format!("cannot index into {}", describe(other))),
	}
}

// --- Functions ------------------------------------------------------------

/// A built-in function, with what the language reference says about it.
pub(crate) struct Function {
	pub(crate) name: &'static str,
	#[cfg(feature = "reference")]
	pub(crate) signature: &'static str,
	#[cfg(feature = "reference")]
	pub(crate) summary: &'static str,
}

macro_rules! function {
	($name:expr, $signature:expr, $summary:expr $(,)?) => {
		Function {
			name: $name,
			#[cfg(feature = "reference")]
			signature: $signature,
			#[cfg(feature = "reference")]
			summary: $summary,
		}
	};
}

/// Every function a formula can call.
pub(crate) const FUNCTIONS: &[Function] = &[
	function!(
		"sum",
		"sum(list)",
		"The total of a list of numbers. Like the next three, it leaves out `null`."
	),
	function!("avg", "avg(list)", "The mean of a list of numbers."),
	function!("min", "min(list) or min(a, b, …)", "The smallest number."),
	function!("max", "max(list) or max(a, b, …)", "The largest number."),
	function!("len", "len(list or text)", "How many items, or characters."),
	function!(
		"round",
		"round(x, digits = 0)",
		"Rounds to a number of decimal places.",
	),
	function!("floor", "floor(x)", "Rounds down."),
	function!("ceil", "ceil(x)", "Rounds up."),
	function!("abs", "abs(x)", "The value without its sign."),
	function!(
		"clamp",
		"clamp(x, low, high)",
		"Keeps `x` between `low` and `high`.",
	),
	function!("pow", "pow(x, power)", "`x` raised to a power."),
	function!(
		"if",
		"if(condition, then, otherwise)",
		"`then` when the condition holds, else `otherwise`; the same as `condition ? then : \
		 otherwise`.",
	),
	function!(
		"money",
		"money(x, symbol = \"$\")",
		"Formats an amount: `money(1800)` is `$1,800`, `money(42.5, \"€\")` is `€42.50`.",
	),
	function!(
		"percent",
		"percent(fraction, digits = 0)",
		"Formats a fraction as a percentage: `percent(0.25)` is `25%`.",
	),
	function!(
		"format",
		"format(x, digits = 0)",
		"Formats a number with thousands separators: `format(1234.5, 1)` is `1,234.5`.",
	),
	function!("text", "text(value)", "The value as text."),
	function!(
		"number",
		"number(value)",
		"Reads a number from text such as `\"1,800\"`.",
	),
	function!(
		"range",
		"range(count) or range(start, end)",
		"Whole numbers: `range(3)` is `[0, 1, 2]`.",
	),
	function!(
		"repeat",
		"repeat(value, count)",
		"A list of `count` copies of `value`.",
	),
	function!(
		"cumsum",
		"cumsum(list)",
		"Running totals: `cumsum([1, 2, 3])` is `[1, 3, 6]`.",
	),
	function!(
		"growth",
		"growth(start, rate, count)",
		"Compounding values: `growth(1000, 0.05, 3)` is `[1000, 1050, 1102.5]`.",
	),
	function!(
		"get",
		"get(list or record, index or key)",
		"One item, the same as `list[index]` or `record.key`.",
	),
	function!(
		"pluck",
		"pluck(list of records, \"field\")",
		"One field from every record.",
	),
	function!(
		"contains",
		"contains(list or text, value)",
		"Whether the list holds the value, or the text includes it.",
	),
	function!(
		"join",
		"join(list, separator = \", \")",
		"The items as one text.",
	),
	function!("reverse", "reverse(list)", "The list back to front."),
	function!(
		"slice",
		"slice(list, start, end)",
		"The items from `start` up to, not including, `end`.",
	),
	function!("take", "take(list, count)", "The first `count` items.",),
	function!(
		"where",
		"where(list of records, \"field\", value) or where(list, \"field\", \"<\", value)",
		"The records whose field equals `value`, or compares to it with `==`, `!=`, `<`, `<=`, \
		 `>`, or `>=`.",
	),
	function!(
		"find",
		"find(list of records, \"field\", value)",
		"The first record whose field equals `value`, or `null`.",
	),
	function!(
		"sort_by",
		"sort_by(list of records, \"field\", descending = false)",
		"The records in order of a field; pass `true` for largest first.",
	),
	function!(
		"totals",
		"totals(list of records, \"by\", \"amount\")",
		"Adds up `amount` for each different `by`: a list of records with `name`, `total`, and \
		 `count`, largest total first.",
	),
	function!("keys", "keys(record)", "A record's field names.",),
	function!(
		"values",
		"values(record)",
		"A record's values, in the order of `keys`.",
	),
	function!(
		"date",
		"date(\"2027-03-09\", style = \"medium\")",
		"A date as people write it: `medium` is `9 Mar 2027`, `short` is `9 Mar`, `weekday` is \
		 `Tue 9 Mar`, `month` is `March 2027`, `month-short` is `Mar`, and `day` is `9`. A list of \
		 dates gives a list, for a chart's labels.",
	),
	function!(
		"days_between",
		"days_between(from, to)",
		"Whole days from one date to another; negative when `to` is earlier.",
	),
];

struct Arguments {
	name: &'static str,
	values: Vec<Value>,
}

impl Arguments {
	fn count(&self, min: usize, max: usize) -> Result<(), FormulaError> {
		let count = self.values.len();

		if count < min || count > max {
			let expected = if min == max {
				format!("{min}")
			} else {
				format!("{min} to {max}")
			};
			return error(format!(
				"`{}` takes {expected} arguments, not {count}",
				self.name
			));
		}

		Ok(())
	}

	fn value(&self, index: usize) -> &Value {
		self.values.get(index).unwrap_or(&Value::Null)
	}

	fn number(&self, index: usize) -> Result<f64, FormulaError> {
		number(self.value(index), &format!("`{}`", self.name))
	}

	fn number_or(&self, index: usize, default: f64) -> Result<f64, FormulaError> {
		if self.values.len() > index {
			self.number(index)
		} else {
			Ok(default)
		}
	}

	/// The numbers in a list argument, or the arguments themselves when there
	/// is more than one.
	fn numbers(&self) -> Result<Vec<f64>, FormulaError> {
		let items: Vec<&Value> = match self.values.as_slice() {
			[Value::List(items)] => items.iter().collect(),
			values => values.iter().collect(),
		};

		// An amount nobody knows is left out of a total, not counted as zero.
		items
			.into_iter()
			.filter(|item| !matches!(item, Value::Null))
			.map(|item| number(item, &format!("`{}`", self.name)))
			.collect()
	}

	fn list(&self, index: usize) -> Result<&[Value], FormulaError> {
		match self.value(index) {
			Value::List(items) => Ok(items),
			other => error(format!(
				"`{}` needs a list, not {}",
				self.name,
				describe(other)
			)),
		}
	}

	fn count_argument(&self, index: usize, budget: &Budget) -> Result<usize, FormulaError> {
		let count = self.number(index)?;

		if !(0.0..=budget.max_list as f64).contains(&count) {
			return error(format!(
				"`{}` makes at most {} items",
				self.name, budget.max_list
			));
		}

		Ok(count as usize)
	}
}

fn digits(value: f64) -> Result<usize, FormulaError> {
	if (0.0..=6.0).contains(&value) {
		Ok(value as usize)
	} else {
		error("digits must be between 0 and 6")
	}
}

fn call(name: &str, values: Vec<Value>, budget: &mut Budget) -> Result<Value, FormulaError> {
	let Some(function) = FUNCTIONS.iter().find(|function| function.name == name) else {
		return error(format!("there is no function `{name}`"));
	};
	let arguments = Arguments {
		name: function.name,
		values,
	};

	match function.name {
		"sum" | "avg" | "min" | "max" => aggregate(&arguments),
		"len" => {
			arguments.count(1, 1)?;
			match arguments.value(0) {
				Value::List(items) => Ok(Value::Number(items.len() as f64)),
				Value::Text(text) => Ok(Value::Number(text.chars().count() as f64)),
				other => error(format!(
					"`len` needs a list or text, not {}",
					describe(other)
				)),
			}
		}
		"round" | "floor" | "ceil" | "abs" | "clamp" | "pow" => math(&arguments),
		"if" => {
			arguments.count(3, 3)?;
			let index = if arguments.value(0).truthy() { 1 } else { 2 };
			Ok(arguments.value(index).clone())
		}
		"money" | "percent" | "format" | "text" | "number" => {
			formatting(&arguments, budget.currency.as_ref())
		}
		"date" => {
			arguments.count(1, 2)?;
			let style = arguments.value(1);

			match arguments.value(0) {
				// The labels of a chart, from the dates in its rows.
				Value::List(days) => {
					budget.spend(days.len())?;
					budget.reserve_bytes(days.len().saturating_mul(16))?;
					days.iter()
						.map(|day| dates::format(day, style))
						.collect::<Result<_, _>>()
						.map(Value::List)
				}
				day => dates::format(day, style),
			}
		}
		"days_between" => {
			arguments.count(2, 2)?;
			dates::between(arguments.value(0), arguments.value(1))
		}
		"take" | "where" | "find" | "sort_by" | "totals" | "keys" | "values" => {
			records(&arguments, budget)
		}
		_ => lists(&arguments, budget),
	}
}

fn aggregate(arguments: &Arguments) -> Result<Value, FormulaError> {
	let numbers = arguments.numbers()?;

	Ok(match arguments.name {
		"sum" => Value::Number(numbers.iter().sum()),
		"avg" if numbers.is_empty() => Value::Null,
		"avg" => Value::Number(numbers.iter().sum::<f64>() / numbers.len() as f64),
		"min" => numbers
			.into_iter()
			.reduce(f64::min)
			.map_or(Value::Null, Value::Number),
		_ => numbers
			.into_iter()
			.reduce(f64::max)
			.map_or(Value::Null, Value::Number),
	})
}

fn math(arguments: &Arguments) -> Result<Value, FormulaError> {
	let x = || arguments.number(0);

	let result = match arguments.name {
		"round" => {
			arguments.count(1, 2)?;
			let scale = 10_f64.powi(digits(arguments.number_or(1, 0.0)?)? as i32);
			(x()? * scale).round() / scale
		}
		"floor" => {
			arguments.count(1, 1)?;
			x()?.floor()
		}
		"ceil" => {
			arguments.count(1, 1)?;
			x()?.ceil()
		}
		"abs" => {
			arguments.count(1, 1)?;
			x()?.abs()
		}
		"clamp" => {
			arguments.count(3, 3)?;
			x()?.max(arguments.number(1)?).min(arguments.number(2)?)
		}
		_ => {
			arguments.count(2, 2)?;
			x()?.powf(arguments.number(1)?)
		}
	};

	Ok(if result.is_finite() {
		Value::Number(result)
	} else {
		Value::Null
	})
}

fn formatting(arguments: &Arguments, currency: Option<&Currency>) -> Result<Value, FormulaError> {
	match arguments.name {
		"money" => {
			arguments.count(1, 2)?;
			if let Some(currency) = currency {
				return Ok(Value::Text(currency.format(arguments.number(0)?)));
			}

			let symbol = match arguments.value(1) {
				Value::Null => "$".to_owned(),
				other => other.to_string(),
			};

			Ok(Value::Text(money(arguments.number(0)?, &symbol)))
		}
		"percent" => {
			arguments.count(1, 2)?;
			let places = digits(arguments.number_or(1, 0.0)?)?;
			Ok(Value::Text(format!(
				"{}%",
				grouped(arguments.number(0)? * 100.0, places)
			)))
		}
		"format" => {
			arguments.count(1, 2)?;
			let places = digits(arguments.number_or(1, 0.0)?)?;
			Ok(Value::Text(grouped(arguments.number(0)?, places)))
		}
		"text" => {
			arguments.count(1, 1)?;
			Ok(Value::Text(arguments.value(0).to_string()))
		}
		_ => {
			arguments.count(1, 1)?;
			Ok(arguments
				.value(0)
				.as_number()
				.map_or(Value::Null, Value::Number))
		}
	}
}

/// `number` with `places` decimals and thousands separators.
pub(crate) fn grouped(number: f64, places: usize) -> String {
	if !number.is_finite() {
		return "—".to_owned();
	}

	let fixed = format!("{:.*}", places, number.abs());
	let (whole, fraction) = fixed.split_once('.').unwrap_or((&fixed, ""));
	let sign = if number < 0.0
		&& fixed
			.chars()
			.any(|digit| digit.is_ascii_digit() && digit != '0')
	{
		"-"
	} else {
		""
	};

	if fraction.is_empty() {
		format!("{sign}{}", group_thousands(whole))
	} else {
		format!("{sign}{}.{fraction}", group_thousands(whole))
	}
}

/// An amount with a currency symbol, showing cents only when there are some.
pub(crate) fn money(amount: f64, symbol: &str) -> String {
	let cents = (amount * 100.0).round();
	let places = if cents % 100.0 == 0.0 { 0 } else { 2 };
	let text = grouped(cents.abs() / 100.0, places);

	if cents < 0.0 {
		format!("-{symbol}{text}")
	} else {
		format!("{symbol}{text}")
	}
}

fn lists(arguments: &Arguments, budget: &mut Budget) -> Result<Value, FormulaError> {
	match arguments.name {
		"range" => {
			arguments.count(1, 2)?;
			let (start, end) = if arguments.values.len() == 1 {
				(0.0, arguments.number(0)?)
			} else {
				(arguments.number(0)?, arguments.number(1)?)
			};

			let count = (end - start).max(0.0).ceil();
			if count > budget.max_list as f64 {
				return error(format!("`range` makes at most {} items", budget.max_list));
			}

			budget.reserve_bytes(count as usize * 8 + 8)?;
			budget.list(
				(0..count as usize)
					.map(|offset| Value::Number(start + offset as f64))
					.collect(),
			)
		}
		"repeat" => {
			arguments.count(2, 2)?;
			let count = arguments.count_argument(1, budget)?;
			let item = arguments.value(0);
			let bytes = item
				.weight()
				.checked_mul(count)
				.and_then(|bytes| bytes.checked_add(8));
			budget.reserve_bytes(bytes.unwrap_or(usize::MAX))?;
			budget.list(vec![item.clone(); count])
		}
		"cumsum" => {
			arguments.count(1, 1)?;
			let numbers = arguments.numbers()?;
			budget.reserve_bytes(numbers.len() * 8 + 8)?;
			let mut total = 0.0;
			let items = numbers
				.into_iter()
				.map(|number| {
					total += number;
					Value::Number(total)
				})
				.collect();
			budget.list(items)
		}
		"growth" => {
			arguments.count(3, 3)?;
			let start = arguments.number(0)?;
			let rate = arguments.number(1)?;
			let count = arguments.count_argument(2, budget)?;
			budget.reserve_bytes(count * 8 + 8)?;
			let mut value = start;
			let items = (0..count)
				.map(|_| {
					let current = value;
					value *= 1.0 + rate;
					Value::Number(current)
				})
				.collect();
			budget.list(items)
		}
		_ => more_lists(arguments, budget),
	}
}

fn more_lists(arguments: &Arguments, budget: &mut Budget) -> Result<Value, FormulaError> {
	match arguments.name {
		"get" => {
			arguments.count(2, 2)?;
			get(arguments.value(0), arguments.value(1))
		}
		"pluck" => {
			arguments.count(2, 2)?;
			let field = arguments.value(1).to_string();
			let rows = arguments.list(0)?;
			budget.reserve_bytes(rows.len() * 8 + 8)?;
			let items = rows
				.iter()
				.map(|item| match item {
					Value::Record(fields) => fields.get(&field).cloned().unwrap_or_default(),
					_ => Value::Null,
				})
				.collect();
			budget.list(items)
		}
		"contains" => {
			arguments.count(2, 2)?;
			Ok(Value::Bool(match arguments.value(0) {
				Value::List(items) => items.iter().any(|item| equal(item, arguments.value(1))),
				Value::Text(text) => text.contains(&arguments.value(1).to_string()),
				Value::Record(fields) => fields.contains_key(&arguments.value(1).to_string()),
				_ => false,
			}))
		}
		"join" => {
			arguments.count(1, 2)?;
			let separator = match arguments.value(1) {
				Value::Null => ", ".to_owned(),
				other => other.to_string(),
			};

			let mut joined = String::new();
			for (index, part) in arguments.list(0)?.iter().enumerate() {
				if index > 0 {
					budget.reserve_bytes(separator.len())?;
					joined.push_str(&separator);
				}

				let part = part.to_string();
				budget.reserve_bytes(part.len())?;
				joined.push_str(&part);
			}

			Ok(Value::Text(joined))
		}
		"reverse" => {
			arguments.count(1, 1)?;
			let items = arguments.list(0)?;
			budget.reserve_bytes(items.len() * 8 + 8)?;
			budget.list(items.iter().rev().cloned().collect())
		}
		_ => {
			arguments.count(2, 3)?;
			let items = arguments.list(0)?;
			let start = (arguments.number(1)?.max(0.0) as usize).min(items.len());
			let end = (arguments.number_or(2, items.len() as f64)?.max(0.0) as usize)
				.clamp(start, items.len());
			budget.reserve_bytes((end - start) * 8 + 8)?;
			budget.list(items[start..end].to_vec())
		}
	}
}

/// Orders two values of a record field: numbers by size, everything else by
/// its text, and missing values last whichever way the list runs.
fn order(left: &Value, right: &Value, descending: bool) -> std::cmp::Ordering {
	use std::cmp::Ordering;

	let sorted = match (left, right) {
		(Value::Null, Value::Null) => return Ordering::Equal,
		(Value::Null, _) => return Ordering::Greater,
		(_, Value::Null) => return Ordering::Less,
		(Value::Number(a), Value::Number(b)) => a.total_cmp(b),
		(a, b) => a.to_string().cmp(&b.to_string()),
	};

	if descending { sorted.reverse() } else { sorted }
}

/// Whether `value` compares to `wanted` the way `op` says.
fn compares(value: &Value, op: &str, wanted: &Value) -> Result<bool, FormulaError> {
	use std::cmp::Ordering;

	match op {
		"==" => return Ok(equal(value, wanted)),
		"!=" => return Ok(!equal(value, wanted)),
		"<" | "<=" | ">" | ">=" => {}
		other => {
			return error(format!(
				"`where` compares with ==, !=, <, <=, >, or >=, not {other:?}"
			));
		}
	}

	if matches!(value, Value::Null) {
		return Ok(false);
	}

	let ordering = order(value, wanted, false);
	Ok(match op {
		"<" => ordering == Ordering::Less,
		"<=" => ordering != Ordering::Greater,
		">" => ordering == Ordering::Greater,
		_ => ordering != Ordering::Less,
	})
}

fn field<'a>(item: &'a Value, name: &str) -> &'a Value {
	static NULL: Value = Value::Null;

	match item {
		Value::Record(fields) => fields.get(name).unwrap_or(&NULL),
		_ => &NULL,
	}
}

/// The functions that pick, order, and add up records.
fn records(arguments: &Arguments, budget: &mut Budget) -> Result<Value, FormulaError> {
	let keep = |items: Vec<Value>, budget: &mut Budget| {
		budget.reserve_bytes(items.iter().map(Value::weight).sum::<usize>() + 8)?;
		budget.list(items)
	};

	match arguments.name {
		"take" => {
			arguments.count(2, 2)?;
			let count = arguments.number(1)?.max(0.0) as usize;
			keep(
				arguments.list(0)?.iter().take(count).cloned().collect(),
				budget,
			)
		}
		"where" => {
			arguments.count(3, 4)?;
			let name = arguments.value(1).to_string();
			let (op, wanted) = if arguments.values.len() == 4 {
				(arguments.value(2).to_string(), arguments.value(3))
			} else {
				("==".to_owned(), arguments.value(2))
			};
			let rows = arguments.list(0)?;
			budget.spend(rows.len())?;
			let mut kept = Vec::new();
			for row in rows {
				if compares(field(row, &name), &op, wanted)? {
					kept.push(row.clone());
				}
			}
			keep(kept, budget)
		}
		"find" => {
			arguments.count(3, 3)?;
			let name = arguments.value(1).to_string();
			let rows = arguments.list(0)?;
			budget.spend(rows.len())?;
			Ok(rows
				.iter()
				.find(|row| equal(field(row, &name), arguments.value(2)))
				.cloned()
				.unwrap_or_default())
		}
		"sort_by" => {
			arguments.count(2, 3)?;
			let name = arguments.value(1).to_string();
			let descending = arguments.value(2).truthy();
			let mut rows = arguments.list(0)?.to_vec();
			budget.spend(rows.len() * 4)?;
			rows.sort_by(|a, b| order(field(a, &name), field(b, &name), descending));
			keep(rows, budget)
		}
		"totals" => {
			arguments.count(3, 3)?;
			let by = arguments.value(1).to_string();
			let amount = arguments.value(2).to_string();
			let rows = arguments.list(0)?;
			budget.spend(rows.len())?;
			let mut groups: std::collections::BTreeMap<String, (f64, usize)> =
				std::collections::BTreeMap::new();
			for row in rows {
				let entry = groups.entry(field(row, &by).to_string()).or_default();
				entry.0 += field(row, &amount).as_number().unwrap_or(0.0);
				entry.1 += 1;
			}
			let mut groups: Vec<_> = groups.into_iter().collect();
			groups.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
			keep(
				groups
					.into_iter()
					.map(|(name, (total, count))| {
						Value::Record(
							[
								("name".to_owned(), Value::Text(name)),
								("total".to_owned(), Value::Number(total)),
								("count".to_owned(), Value::Number(count as f64)),
							]
							.into(),
						)
					})
					.collect(),
				budget,
			)
		}
		name => {
			arguments.count(1, 1)?;
			let Value::Record(fields) = arguments.value(0) else {
				return error(format!(
					"`{name}` needs a record, not {}",
					describe(arguments.value(0))
				));
			};
			let items = if name == "keys" {
				fields.keys().cloned().map(Value::Text).collect()
			} else {
				fields.values().cloned().collect()
			};
			keep(items, budget)
		}
	}
}

/// A scope of fixed values, for tests.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct Fixed(pub(crate) std::collections::BTreeMap<String, Value>);

#[cfg(test)]
impl Scope for Fixed {
	fn variable(&self, name: &str, _budget: &mut Budget) -> Result<Option<Value>, FormulaError> {
		Ok(self.0.get(name).cloned())
	}
}

/// Formats a value for display inside prose.
pub(crate) fn display(value: &Value) -> String {
	match value {
		Value::Number(number) => format_number(*number),
		other => other.to_string(),
	}
}

#[cfg(test)]
mod tests {
	use std::collections::BTreeMap;

	use super::*;

	fn fixed() -> Fixed {
		let mut scope = Fixed::default();
		scope.0.insert("rent".to_owned(), Value::Number(1800.0));
		scope
			.0
			.insert("names".to_owned(), Value::from(vec!["a", "b"]));
		let mut fields = BTreeMap::new();
		fields.insert("groceries".to_owned(), Value::Number(600.0));
		scope.0.insert("budget".to_owned(), Value::Record(fields));
		let rows = vec![
			BTreeMap::from([
				("a".to_owned(), Value::Number(1.0)),
				("b".to_owned(), Value::Number(2.0)),
			]),
			BTreeMap::from([("a".to_owned(), Value::Number(3.0))]),
		];
		scope.0.insert("rows".to_owned(), Value::from(rows));

		scope
	}

	fn eval(source: &str) -> Result<Value, FormulaError> {
		eval_in(&fixed(), source, Budget::new(10_000, 1000, 100_000))
	}

	/// The default limits' byte budget, for tests about what a formula builds.
	fn eval_bounded(source: &str) -> Result<Value, FormulaError> {
		eval_in(&fixed(), source, Budget::new(10_000, 1000, 64 * 1024))
	}

	fn eval_in(scope: &Fixed, source: &str, mut budget: Budget) -> Result<Value, FormulaError> {
		Expr::parse(source)?.eval(scope, &mut budget)
	}

	fn error(source: &str) -> String {
		eval(source).unwrap_err().to_string()
	}

	#[test]
	fn evaluates_arithmetic_with_precedence() {
		assert_eq!(eval("1 + 2 * 3").unwrap(), Value::Number(7.0));
		assert_eq!(eval("(1 + 2) * 3").unwrap(), Value::Number(9.0));
		assert_eq!(eval("rent * 12").unwrap(), Value::Number(21600.0));
		assert_eq!(eval("-rent + 1").unwrap(), Value::Number(-1799.0));
		assert_eq!(eval("10 % 4").unwrap(), Value::Number(2.0));
		assert_eq!(eval("1 / 0").unwrap(), Value::Null);
	}

	#[test]
	fn evaluates_conditions() {
		assert_eq!(
			eval("rent > 1000 ? \"high\" : \"low\"").unwrap(),
			Value::from("high")
		);
		assert_eq!(
			eval("rent >= 1800 && rent <= 1800").unwrap(),
			Value::Bool(true)
		);
		assert_eq!(eval("!false || missing").unwrap(), Value::Bool(true));
		assert_eq!(eval("if(rent == 1800, 1, 2)").unwrap(), Value::Number(1.0));
	}

	#[test]
	fn reads_records_and_lists() {
		assert_eq!(eval("budget.groceries").unwrap(), Value::Number(600.0));
		assert_eq!(eval("names[1]").unwrap(), Value::from("b"));
		assert_eq!(eval("names.length").unwrap(), Value::Number(2.0));
		assert_eq!(eval("budget[\"groceries\"]").unwrap(), Value::Number(600.0));
		assert_eq!(eval("names[9]").unwrap(), Value::Null);
	}

	#[test]
	fn combines_lists_item_by_item() {
		assert_eq!(eval("[1, 2] * 12").unwrap(), Value::from(vec![12.0, 24.0]));
		assert_eq!(
			eval("[1, 2] + [3, 4]").unwrap(),
			Value::from(vec![4.0, 6.0])
		);
		assert_eq!(
			eval("cumsum(repeat(100, 3)) + 1000").unwrap(),
			Value::from(vec![1100.0, 1200.0, 1300.0])
		);
		assert!(eval("[1, 2] + [3]").is_err());
	}

	#[test]
	fn formats_amounts() {
		assert_eq!(eval("money(1800)").unwrap(), Value::from("$1,800"));
		assert_eq!(eval("money(42.5, \"€\")").unwrap(), Value::from("€42.50"));
		assert_eq!(
			eval("money(-1234567.891)").unwrap(),
			Value::from("-$1,234,567.89")
		);
		assert_eq!(eval("percent(0.256)").unwrap(), Value::from("26%"));
		assert_eq!(eval("percent(0.256, 1)").unwrap(), Value::from("25.6%"));
		assert_eq!(eval("format(1234.5, 1)").unwrap(), Value::from("1,234.5"));
		assert_eq!(
			eval("\"Rent: \" + money(rent)").unwrap(),
			Value::from("Rent: $1,800")
		);
	}

	#[test]
	fn aggregates() {
		assert_eq!(eval("sum([1, 2, 3])").unwrap(), Value::Number(6.0));
		assert_eq!(eval("avg([1, 2, 3])").unwrap(), Value::Number(2.0));
		assert_eq!(eval("max(1, 5, 3)").unwrap(), Value::Number(5.0));
		assert_eq!(eval("min([])").unwrap(), Value::Null);
		assert_eq!(
			eval("growth(1000, 0.05, 3)").unwrap(),
			Value::from(vec![1000.0, 1050.0, 1102.5])
		);
	}

	#[test]
	fn rejects_what_it_cannot_do() {
		assert!(eval("missing").is_err());
		assert!(eval("fetch(\"https://example.com\")").is_err());
		assert!(eval("rent = 3").is_err());
		assert!(eval("\"unterminated").is_err());
		assert!(eval(&"(".repeat(100)).is_err());
		assert!(eval("range(1000000)").is_err());
	}

	#[test]
	fn runs_out_of_fuel_instead_of_running_forever() {
		let scope = Fixed::default();
		let expr = Expr::parse("sum(range(1000)) + sum(range(1000))").unwrap();
		assert!(
			expr.eval(&scope, &mut Budget::new(500, 1000, 100_000))
				.is_err()
		);
		assert!(
			expr.eval(&scope, &mut Budget::new(10_000, 1000, 100_000))
				.is_ok()
		);
	}

	#[test]
	fn refuses_to_build_more_than_the_byte_budget() {
		// Nesting `repeat` multiplies the bytes a formula builds while
		// spending little fuel, so each level must be refused before any of
		// its clones are made.
		assert_eq!(
			eval_bounded("repeat(repeat(range(1000), 1000), 1000)")
				.unwrap_err()
				.to_string(),
			"the formula produces a value that is too large"
		);
		assert_eq!(
			eval_bounded("repeat(repeat(range(100), 100), 100)")
				.unwrap_err()
				.to_string(),
			"the formula produces a value that is too large"
		);
		assert_eq!(
			eval_bounded("repeat(range(1000), 1000)")
				.unwrap_err()
				.to_string(),
			"the formula produces a value that is too large"
		);

		// Formulas within the limits keep working.
		assert_eq!(
			eval_bounded("len(range(1000))").unwrap(),
			Value::Number(1000.0)
		);
		assert_eq!(
			eval_bounded("sum(range(1000)) + sum(range(1000))").unwrap(),
			Value::Number(999_000.0)
		);
	}

	#[test]
	fn charges_text_it_builds_against_the_byte_budget() {
		let mut scope = Fixed::default();
		scope
			.0
			.insert("blurb".to_owned(), Value::from("abcdefghij"));

		assert!(
			eval_in(
				&scope,
				"blurb + blurb + blurb + blurb + blurb",
				Budget::new(10_000, 1000, 40)
			)
			.is_err()
		);
		assert_eq!(
			eval_in(&scope, "blurb + blurb", Budget::new(10_000, 1000, 40)).unwrap(),
			Value::from("abcdefghijabcdefghij")
		);
		assert!(
			eval_in(
				&fixed(),
				"join(repeat(\"abcdefghij\", 10), \"-\")",
				Budget::new(10_000, 1000, 200)
			)
			.is_err()
		);
		assert!(
			eval_in(
				&fixed(),
				"growth(1000, 0.1, 1000)",
				Budget::new(10_000, 1000, 5_000)
			)
			.is_err()
		);
	}

	#[test]
	fn knows_constant_formulas() {
		assert!(Expr::parse("[1, 2] * 3").unwrap().is_constant());
		assert!(!Expr::parse("rent * 3").unwrap().is_constant());
		assert_eq!(Expr::parse("rent").unwrap().as_variable(), Some("rent"));
		assert_eq!(Expr::parse("1").unwrap().as_variable(), None);
	}

	// --- Parsing ------------------------------------------------------------

	#[test]
	fn rejects_formulas_over_the_byte_limit() {
		let long = "0".repeat(MAX_SOURCE + 1);
		assert_eq!(
			Expr::parse(&long).unwrap_err().to_string(),
			format!("a formula is limited to {MAX_SOURCE} bytes")
		);
	}

	#[test]
	fn names_the_unexpected_token_by_kind() {
		// Each branch of `Token`'s `Display`.
		assert_eq!(error("1 2"), "unexpected `2`");
		assert_eq!(error("\"a\" \"b\""), "unexpected `\"b\"`");
		assert_eq!(error("rent extra"), "unexpected `extra`");
		assert_eq!(error("1 )"), "unexpected `)`");
		assert_eq!(error(")"), "unexpected `)`");
	}

	#[test]
	fn reports_what_an_operator_or_group_is_missing() {
		assert_eq!(error("(1"), "expected `)` at the end");
		assert_eq!(error("(1 2"), "expected `)`, found `2`");
		assert_eq!(error("1 ? 2"), "expected `:` at the end");
		assert_eq!(error("1 ? 2 3"), "expected `:`, found `3`");
		assert_eq!(error("[1"), "expected `]` at the end");
		assert_eq!(error("if(1, 2"), "expected `)` at the end");
		assert_eq!(error("if(1, 2 3"), "expected `)`, found `3`");
	}

	#[test]
	fn reports_a_field_that_is_not_a_name() {
		assert_eq!(error("rent."), "expected a field name after `.`");
		assert_eq!(error("rent.)"), "expected a field name after `.`");
	}

	#[test]
	fn reports_an_empty_formula() {
		assert_eq!(error(""), "the formula ends too early");
		assert_eq!(error("[1,"), "the formula ends too early");
	}

	#[test]
	fn reads_numbers_with_underscores_and_rejects_dotted_ones() {
		assert_eq!(eval("1_000").unwrap(), Value::Number(1000.0));
		assert_eq!(error("1.2.3"), "`1.2.3` is not a number");
		assert_eq!(error("1..2"), "`1..2` is not a number");
	}

	#[test]
	fn reads_escapes_in_both_quote_styles() {
		assert_eq!(eval("\"a\\nb\"").unwrap(), Value::from("a\nb"));
		assert_eq!(eval("'a\\'b'").unwrap(), Value::from("a'b"));
		assert_eq!(eval("\"a\\tb\"").unwrap(), Value::from("atb"));
		assert_eq!(error("\"open\\"), "text is missing its closing quote");
		assert_eq!(error("'open"), "text is missing its closing quote");
	}

	#[test]
	fn reads_keywords_and_literals() {
		assert_eq!(eval("true").unwrap(), Value::Bool(true));
		assert_eq!(eval("false").unwrap(), Value::Bool(false));
		assert_eq!(eval("null").unwrap(), Value::Null);
	}

	#[test]
	fn reports_the_operator_that_needs_a_number() {
		assert_eq!(error("1 * \"a\""), "`*` needs a number, not the text \"a\"");
		assert_eq!(error("1 + null"), "`+` needs a number, not nothing");
		assert_eq!(error("(true)[0]"), "cannot index into a boolean");
		assert_eq!(error("sum([[1]])"), "`sum` needs a number, not a list");
		assert_eq!(error("-\"a\""), "`-` needs a number, not the text \"a\"");
	}

	// --- Evaluation ---------------------------------------------------------

	#[test]
	fn compares_and_negates() {
		assert_eq!(eval("1 != 2").unwrap(), Value::Bool(true));
		assert_eq!(eval("1 == 2").unwrap(), Value::Bool(false));
		assert_eq!(eval("1 < 2").unwrap(), Value::Bool(true));
		assert_eq!(eval("2 <= 2").unwrap(), Value::Bool(true));
		assert_eq!(eval("3 > 2").unwrap(), Value::Bool(true));
		assert_eq!(eval("3 >= 3").unwrap(), Value::Bool(true));
		assert_eq!(eval("5 % 0").unwrap(), Value::Null);
		assert_eq!(eval("-[1, 2]").unwrap(), Value::from(vec![-1.0, -2.0]));
	}

	#[test]
	fn short_circuits_conditions() {
		assert_eq!(eval("false && missing").unwrap(), Value::Bool(false));
		assert_eq!(eval("0 || 1").unwrap(), Value::Number(1.0));
		assert_eq!(eval("1 ? 2 : missing").unwrap(), Value::Number(2.0));
		assert_eq!(eval("0 ? missing : 3").unwrap(), Value::Number(3.0));
	}

	#[test]
	fn reads_fields_and_indexes_only_where_they_exist() {
		assert_eq!(eval("names.length").unwrap(), Value::Number(2.0));
		assert_eq!(eval("budget.missing").unwrap(), Value::Null);
		assert_eq!(error("(1).x"), "a number has no field `x`");
		assert_eq!(eval("names[-1]").unwrap(), Value::Null);
		assert_eq!(eval("names[0.5]").unwrap(), Value::Null);
		assert_eq!(error("1[0]"), "cannot index into a number");
		assert_eq!(eval("budget[\"groceries\"]").unwrap(), Value::Number(600.0));
	}

	#[test]
	fn a_field_of_nothing_is_nothing() {
		assert_eq!(eval("budget.missing.name").unwrap(), Value::Null);
		assert_eq!(eval("names[9].first").unwrap(), Value::Null);
		assert_eq!(eval("null[0]").unwrap(), Value::Null);
		assert_eq!(
			error("budget.missing.amount + 1"),
			"`+` needs a number, not nothing"
		);
	}

	#[test]
	fn nothing_is_left_out_of_totals_and_comparisons() {
		assert_eq!(eval("sum([1, null, 2])").unwrap(), Value::Number(3.0));
		assert_eq!(eval("avg([1, null, 3])").unwrap(), Value::Number(2.0));
		assert_eq!(eval("max([null, 4])").unwrap(), Value::Number(4.0));
		assert_eq!(eval("sum([null])").unwrap(), Value::Number(0.0));
		assert_eq!(eval("null < 1").unwrap(), Value::Bool(false));
		assert_eq!(eval("1 >= null").unwrap(), Value::Bool(false));
		assert_eq!(error("null + 1"), "`+` needs a number, not nothing");
	}

	#[test]
	fn fails_a_list_whose_item_fails() {
		assert_eq!(error("[1, missing]"), "there is no variable `missing`");
		assert!(eval_in(&fixed(), "[1, 2, 3]", Budget::new(100, 2, 10_000)).is_err());
		assert!(eval_in(&fixed(), "[1] + [2]", Budget::new(100, 0, 10_000)).is_err());
	}

	#[test]
	fn combines_lists_and_reports_item_failures() {
		assert!(eval("[1, \"a\"] * [1, 2]").is_err());
		assert!(eval("[1, \"a\"] * 1").is_err());
		assert!(eval("1 * [1, \"a\"]").is_err());
	}

	// --- Functions ----------------------------------------------------------

	#[test]
	fn checks_argument_counts() {
		assert_eq!(error("len()"), "`len` takes 1 arguments, not 0");
		assert_eq!(
			error("round(1, 2, 3)"),
			"`round` takes 1 to 2 arguments, not 3"
		);
		assert_eq!(error("floor(1, 2)"), "`floor` takes 1 arguments, not 2");
		assert_eq!(error("slice([1])"), "`slice` takes 2 to 3 arguments, not 1");
	}

	#[test]
	fn measures_lists_and_text() {
		assert_eq!(eval("len([1, 2, 3])").unwrap(), Value::Number(3.0));
		assert_eq!(eval("len(\"héllo\")").unwrap(), Value::Number(5.0));
		assert_eq!(error("len(1)"), "`len` needs a list or text, not a number");
		assert_eq!(
			error("len(null)"),
			"`len` needs a list or text, not nothing"
		);
	}

	#[test]
	fn does_math() {
		assert_eq!(eval("round(2.345, 2)").unwrap(), Value::Number(2.35));
		assert_eq!(eval("round(2.5)").unwrap(), Value::Number(3.0));
		assert_eq!(eval("floor(1.8)").unwrap(), Value::Number(1.0));
		assert_eq!(eval("ceil(1.2)").unwrap(), Value::Number(2.0));
		assert_eq!(eval("abs(-3)").unwrap(), Value::Number(3.0));
		assert_eq!(eval("clamp(5, 1, 3)").unwrap(), Value::Number(3.0));
		assert_eq!(eval("pow(2, 10)").unwrap(), Value::Number(1024.0));
		// A result that cannot be shown is nothing, not infinity.
		assert_eq!(eval("pow(10, 400)").unwrap(), Value::Null);

		assert_eq!(error("round(1, 9)"), "digits must be between 0 and 6");
		assert_eq!(error("pow(1)"), "`pow` takes 2 arguments, not 1");
		assert_eq!(
			error("abs(\"x\")"),
			"`abs` needs a number, not the text \"x\""
		);
	}

	#[test]
	fn formats_values() {
		assert_eq!(eval("text(1800)").unwrap(), Value::from("1800"));
		assert_eq!(eval("text(\"May\")").unwrap(), Value::from("May"));
		assert_eq!(eval("number(\"1,800\")").unwrap(), Value::Number(1800.0));
		assert_eq!(eval("number(42)").unwrap(), Value::Number(42.0));
		assert_eq!(eval("number(\"abc\")").unwrap(), Value::Null);
		assert_eq!(eval("money(1, \"€\")").unwrap(), Value::from("€1"));
		assert_eq!(eval("money(1, 2)").unwrap(), Value::from("21"));
		assert_eq!(eval("format(1234.5)").unwrap(), Value::from("1,234"));

		assert_eq!(error("percent(0.5, 9)"), "digits must be between 0 and 6");
		assert_eq!(error("text()"), "`text` takes 1 arguments, not 0");
	}

	#[test]
	fn builds_sequences() {
		assert_eq!(
			eval("range(2, 5)").unwrap(),
			Value::from(vec![2.0, 3.0, 4.0])
		);
		assert_eq!(eval("range(0)").unwrap(), Value::from(Vec::<f64>::new()));
		assert_eq!(eval("range(-3)").unwrap(), Value::from(Vec::<f64>::new()));
		assert_eq!(
			error("range(0, 100000)"),
			"`range` makes at most 1000 items"
		);
		assert_eq!(
			eval("repeat(\"x\", 2)").unwrap(),
			Value::from(vec!["x", "x"])
		);
		assert_eq!(error("repeat(1, -1)"), "`repeat` makes at most 1000 items");
		let Value::List(growth) = eval("growth(100, 0.1, 2)").unwrap() else {
			panic!("expected a list");
		};

		assert!((growth[0].as_number().unwrap() - 100.0).abs() < 1e-9);
		assert!((growth[1].as_number().unwrap() - 110.0).abs() < 1e-9);
		assert_eq!(
			eval("cumsum([1, 2, 3])").unwrap(),
			Value::from(vec![1.0, 3.0, 6.0])
		);
	}

	#[test]
	fn reads_lists_and_records() {
		assert_eq!(eval("get(names, 1)").unwrap(), Value::from("b"));
		assert_eq!(
			eval("get(budget, \"groceries\")").unwrap(),
			Value::Number(600.0)
		);
		assert_eq!(
			eval("pluck(rows, \"a\")").unwrap(),
			Value::from(vec![1.0, 3.0])
		);
		assert_eq!(
			eval("pluck([1], \"a\")").unwrap(),
			Value::from(vec![Value::Null])
		);
		assert_eq!(eval("contains(names, \"a\")").unwrap(), Value::Bool(true));
		assert_eq!(eval("contains(\"abc\", \"b\")").unwrap(), Value::Bool(true));
		assert_eq!(
			eval("contains(budget, \"groceries\")").unwrap(),
			Value::Bool(true)
		);
		assert_eq!(eval("contains(1, 2)").unwrap(), Value::Bool(false));

		assert_eq!(eval("join(names)").unwrap(), Value::from("a, b"));
		assert_eq!(eval("join(names, \"-\")").unwrap(), Value::from("a-b"));
		assert_eq!(eval("reverse(names)").unwrap(), Value::from(vec!["b", "a"]));
		assert_eq!(eval("slice(names, 1)").unwrap(), Value::from(vec!["b"]));
		assert_eq!(eval("slice(names, 1, 2)").unwrap(), Value::from(vec!["b"]));
		assert_eq!(
			eval("slice(names, -1, 9)").unwrap(),
			Value::from(vec!["a", "b"])
		);
		assert_eq!(error("slice(1, 0)"), "`slice` needs a list, not a number");
		assert_eq!(error("join(1)"), "`join` needs a list, not a number");

		assert_eq!(error("reverse(1)"), "`reverse` needs a list, not a number");
		assert_eq!(
			error("pluck(1, \"a\")"),
			"`pluck` needs a list, not a number"
		);
	}

	#[test]
	fn chooses_a_branch() {
		assert_eq!(eval("if(true, 1, 2)").unwrap(), Value::Number(1.0));
		assert_eq!(eval("if(false, 1, 2)").unwrap(), Value::Number(2.0));
		assert_eq!(error("if(1, 2)"), "`if` takes 3 arguments, not 2");
	}

	#[test]
	fn aggregates_edge_cases() {
		assert_eq!(eval("sum([])").unwrap(), Value::Number(0.0));
		assert_eq!(eval("avg([])").unwrap(), Value::Null);
		assert_eq!(eval("max([])").unwrap(), Value::Null);
		assert_eq!(eval("min(4, 2)").unwrap(), Value::Number(2.0));
		assert_eq!(eval("max([4, 2])").unwrap(), Value::Number(4.0));
		assert_eq!(
			error("sum([1, \"a\"])"),
			"`sum` needs a number, not the text \"a\""
		);
	}

	#[test]
	fn reports_an_unknown_function_when_one_is_built_directly() {
		let scope = Fixed::default();
		let expr = Expr::Call("nope".to_owned(), Vec::new());
		assert_eq!(
			expr.eval(&scope, &mut Budget::new(100, 10, 10_000))
				.unwrap_err()
				.to_string(),
			"there is no function `nope`"
		);
	}

	#[test]
	fn shows_an_unrepresentable_number_as_a_dash() {
		assert_eq!(grouped(f64::NAN, 0), "—");
		assert_eq!(grouped(f64::INFINITY, 2), "—");
		assert_eq!(grouped(0.0, 2), "0.00");
		assert_eq!(grouped(-0.004, 2), "0.00");
		assert_eq!(money(0.0, "$"), "$0");
	}

	#[test]
	fn knows_constants_through_every_operator() {
		for source in [
			"1",
			"[1, 2]",
			"sum([1])",
			"-1",
			"[1].length",
			"1 + 2",
			"true && false",
			"true || false",
			"[1][0]",
			"true ? 1 : 2",
		] {
			assert!(Expr::parse(source).unwrap().is_constant(), "{source}");
		}

		for source in [
			"rent",
			"[rent]",
			"sum([rent])",
			"-rent",
			"budget.rent",
			"1 + rent",
			"true && rent",
			"false || rent",
			"[1][rent]",
			"rent ? 1 : 2",
		] {
			assert!(!Expr::parse(source).unwrap().is_constant(), "{source}");
		}
	}
}
